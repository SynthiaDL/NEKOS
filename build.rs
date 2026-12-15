use std::{env, process::Command};

fn main() {
    for input in [
        "src/cli/repl/mobile/web",
        "scripts/build-web.mjs",
        "package.json",
        "package-lock.json",
        "tsconfig.json",
    ] {
        println!("cargo:rerun-if-changed={input}");
    }
    let status = Command::new("node")
        .arg("scripts/build-web.mjs")
        .arg(env::var_os("OUT_DIR").expect("Cargo OUT_DIR"))
        .status()
        .expect("Install Node.js and run npm ci before building NEKOS");
    assert!(
        status.success(),
        "Mobile build failed. Run npm ci and npm run build"
    );
}
