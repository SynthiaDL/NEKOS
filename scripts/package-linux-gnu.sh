#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd)"
TARGET="x86_64-unknown-linux-gnu"
SKIP_BUILD=0
ENGINE_ONLY=0

usage() {
    cat <<'EOF'
Usage: scripts/package-linux-gnu.sh [--target x86_64-unknown-linux-gnu] [--skip-build] [--engine-only]

Build and package NEKOS for Linux GNU (x86_64-unknown-linux-gnu only).
EOF
}

while [ "$#" -gt 0 ]; do
    case "$1" in
        --target)
            [ "$#" -ge 2 ] || { echo "error: --target requires a value" >&2; exit 2; }
            TARGET="$2"
            shift 2
            ;;
        --engine-only)
            ENGINE_ONLY=1
            shift
            ;;
        --skip-build)
            SKIP_BUILD=1
            shift
            ;;
        -h|--help)
            usage
            exit 0
            ;;
        *)
            echo "error: unknown argument: $1" >&2
            usage >&2
            exit 2
            ;;
    esac
done

if [ "$(uname -s)" != "Linux" ]; then
    echo "error: packaging is only supported on Linux (got $(uname -s))" >&2
    exit 1
fi

if [ "$TARGET" != "x86_64-unknown-linux-gnu" ]; then
    echo "error: only x86_64-unknown-linux-gnu is supported (got $TARGET)" >&2
    exit 1
fi

cd "$ROOT_DIR"

VERSION="$(grep -m1 '^version = ' Cargo.toml | sed -E 's/^version = "([^"]+)"/\1/')"
[ -n "$VERSION" ] || { echo "error: failed to read package version from Cargo.toml" >&2; exit 1; }

PKG_NAME="nekos-${VERSION}-${TARGET}"
DIST_DIR="$ROOT_DIR/dist"
STAGE_DIR="$DIST_DIR/$PKG_NAME"
ARCHIVE_PATH="$DIST_DIR/${PKG_NAME}.tar.gz"
SHA_PATH="${ARCHIVE_PATH}.sha256"

if [ "$SKIP_BUILD" -eq 0 ]; then
    echo "==> Building release binaries for $TARGET..."
    cargo build --release --locked --target "$TARGET" \
        -p nekos --bin nekos --bin nekos-acp-helper \
        -p nekos-storage-migrate --bin nekos-storage-migrate
fi

BIN_NEKOS="$ROOT_DIR/target/$TARGET/release/nekos"
BIN_ACP_HELPER="$ROOT_DIR/target/$TARGET/release/nekos-acp-helper"
BIN_MIGRATE="$ROOT_DIR/target/$TARGET/release/nekos-storage-migrate"

for bin in "$BIN_NEKOS" "$BIN_ACP_HELPER" "$BIN_MIGRATE"; do
    [ -x "$bin" ] || { echo "error: missing release binary: $bin" >&2; exit 1; }
done

echo "==> Checking dynamic library dependencies..."
for bin in "$BIN_NEKOS" "$BIN_ACP_HELPER" "$BIN_MIGRATE"; do
    ldd_out="$(ldd "$bin")"
    echo "--- ldd $(basename "$bin") ---"
    echo "$ldd_out"
    if echo "$ldd_out" | grep -qE 'libssl|libcrypto|libsqlite3'; then
        echo "error: unexpected external dynamic library dependency in $bin" >&2
        exit 1
    fi
    if command -v readelf >/dev/null 2>&1; then
        max_glibc="$(readelf --version-info "$bin" 2>/dev/null | grep -oE 'GLIBC_[0-9]+\.[0-9]+(\.[0-9]+)?' | sort -V | tail -n1 || true)"
        [ -n "$max_glibc" ] && echo "max GLIBC symbol for $(basename "$bin"): $max_glibc"
    fi
done

echo "==> Assembling staging directory: $STAGE_DIR"
rm -rf "$STAGE_DIR"
mkdir -p "$STAGE_DIR/bin"

install -m 0755 "$BIN_NEKOS" "$STAGE_DIR/bin/nekos"
install -m 0755 "$BIN_ACP_HELPER" "$STAGE_DIR/bin/nekos-acp-helper"
install -m 0755 "$BIN_MIGRATE" "$STAGE_DIR/bin/nekos-storage-migrate"
install -m 0755 "$ROOT_DIR/scripts/templates/run.sh" "$STAGE_DIR/run.sh"

install -m 0644 "$ROOT_DIR/scripts/templates/README.engine.md" "$STAGE_DIR/README.md"
install -m 0644 "$ROOT_DIR/LICENSE" "$STAGE_DIR/LICENSE"
install -Dm755 "$ROOT_DIR/scripts/web-cert.sh" "$STAGE_DIR/scripts/web-cert.sh"
git ls-files -z -- prompts | while IFS= read -r -d '' file; do
    install -Dm644 "$ROOT_DIR/$file" "$STAGE_DIR/$file"
done

echo "==> Creating archive and SHA-256 checksum..."
rm -f "$ARCHIVE_PATH" "$SHA_PATH"
tar -C "$DIST_DIR" --numeric-owner -czf "$ARCHIVE_PATH" "$PKG_NAME"
archives=("$(basename "$ARCHIVE_PATH")")

echo "==> Smoke-testing extracted archive in isolated temp directory..."
SMOKE_DIR="$(mktemp -d)"
trap 'rm -rf "$SMOKE_DIR"' EXIT
tar -xzf "$ARCHIVE_PATH" -C "$SMOKE_DIR"
ENGINE="$SMOKE_DIR/$PKG_NAME"
test ! -e "$ENGINE/content"
test ! -e "$ENGINE/runtime.toml"
"$ENGINE/run.sh" --help >/dev/null
if [ "$ENGINE_ONLY" -eq 0 ]; then
    CONTENT="nekos-content-nekopara-$VERSION.zip"
    python3 "$ROOT_DIR/scripts/scene_assets.py" "$DIST_DIR/$CONTENT"
    python3 -m zipfile -e "$DIST_DIR/$CONTENT" "$ENGINE"
    archives+=("$CONTENT")
fi
(cd "$DIST_DIR" && sha256sum "${archives[@]}" > "$(basename "$SHA_PATH")")
if [ "$ENGINE_ONLY" -eq 1 ]; then exit 0; fi
la_soleil_scenes=("$ENGINE"/content/nekopara/scenes/la-soleil-*.toml)
SMOKE_BIN="$SMOKE_DIR/fake-bin"
mkdir -p "$SMOKE_BIN"
for cli in agy codex; do
    cat >"$SMOKE_BIN/$cli" <<EOF
#!/bin/sh
if [ "\${1:-}" = "--version" ]; then
    echo "smoke-stub-${cli} 0.0.0"
    exit 0
fi
exit 0
EOF
    chmod 0755 "$SMOKE_BIN/$cli"
done
SMOKE_CFG="$SMOKE_DIR/$PKG_NAME/smoke-runtime.toml"
sed -E \
    -e "s|work_dir = \"[^\"]+/([^\"/]+)\"|work_dir = \"${SMOKE_DIR}/work-\\1\"|g" \
    "$SMOKE_DIR/$PKG_NAME/runtime.toml" >"$SMOKE_CFG"
(
    export PATH="$SMOKE_BIN:$PATH"
    cd "$SMOKE_DIR/$PKG_NAME"
    ./run.sh --help >/dev/null
    ./run.sh serve --help >/dev/null
    [ -x "$SMOKE_DIR/$PKG_NAME/scripts/web-cert.sh" ] || {
        echo "error: missing executable scripts/web-cert.sh in package" >&2
        exit 1
    }
    inspect_agy="$(./bin/nekos --config "$SMOKE_CFG" backend inspect antigravity)"
    grep -Fq "smoke-stub-agy 0.0.0" <<<"$inspect_agy" || {
        echo "error: antigravity inspect smoke test did not return expected stub version" >&2
        exit 1
    }
    inspect_codex="$(./bin/nekos --config "$SMOKE_CFG" backend inspect codex-app-server)"
    grep -Fq "smoke-stub-codex 0.0.0" <<<"$inspect_codex" || {
        echo "error: codex inspect smoke test did not return expected stub version" >&2
        exit 1
    }
    ./bin/nekos-storage-migrate --help >/dev/null
    scene_stderr="$SMOKE_DIR/smoke-scene.stderr"
    scene_out="$(printf ':scene list\n:quit\n' | ./bin/nekos --config "$SMOKE_CFG" 2>"$scene_stderr")"
    if grep -Fq "场景扫描警告" "$scene_stderr"; then
        echo "error: scene scan warning reported during REPL smoke test:" >&2
        cat "$scene_stderr" >&2
        exit 1
    fi
    for scene in "${la_soleil_scenes[@]}"; do
        scene_id="$(grep -m1 '^id = ' "$scene" | sed -E 's/^id = "([^"]+)"/\1/')"
        [ -n "$scene_id" ] || { echo "error: failed to read scene id from $scene" >&2; exit 1; }
        if ! awk -v expected="$scene_id" '$1 == expected { found = 1 } END { exit !found }' <<<"$scene_out"; then
            echo "error: expected packaged scene '$scene_id' ($scene) missing from :scene list output" >&2
            echo "$scene_out" >&2
            exit 1
        fi
    done
)

echo "==> Done:"
echo "  Engine:   $ARCHIVE_PATH"
echo "  Content:  $DIST_DIR/$CONTENT"
echo "  Checksum: $SHA_PATH"
