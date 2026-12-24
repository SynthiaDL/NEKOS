use std::{collections::BTreeSet, env, fmt::Write, fs, path::PathBuf, process::Command};

const PORTRAITS: &str = "assets/la-soleil/characters/v1-internal/manifest.json";

fn main() {
    bundle_backgrounds();
    for input in [
        "src/cli/repl/web/frontend",
        "scripts/build-web.mjs",
        "scripts/adv-portraits.mjs",
        PORTRAITS,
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
        "Web build failed. Run npm ci and npm run build"
    );
    actor_catalog();
}

// Generate the selection catalog and public route allowlist together. Only the
// Web binary embeds PNGs. Neither a save nor a request supplies a filename.
fn bundle_backgrounds() {
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    let path = "assets/la-soleil/manifest.json";
    println!("cargo:rerun-if-changed={path}");
    let manifest: serde_json::Value = serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
    let mut ids = BTreeSet::new();
    let mut catalog = String::from("const CATALOG: &[Image] = &[\n");
    let mut routes = String::from("&[\n");
    for item in manifest["backgrounds"].as_array().unwrap() {
        let id = item["id"].as_str().unwrap();
        assert!(
            !id.is_empty()
                && id != "unlisted"
                && !id.starts_with("local-")
                && ids.insert(id)
                && id
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-'),
            "invalid ADV image ID {id}"
        );
        let space = manifest["spaces"][item["place"].as_str().unwrap()]
            .as_str()
            .unwrap();
        let title = item["title"].as_str().unwrap();
        let condition = item["condition"].as_str().unwrap();
        let url = format!("/adv/{id}.png");
        writeln!(catalog, "Image {{ id: {id:?}, title: {title:?}, space: {space:?}, condition: {condition:?}, url: {url:?} }},").unwrap();
        writeln!(routes, r#"({url:?}, include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/assets/la-soleil/{id}.png")) as &[u8]),"#).unwrap();
    }
    catalog.push_str("];\nconst OPENINGS: &[(&str, &str)] = &[\n");
    for (scene, value) in manifest["scenes"].as_object().unwrap() {
        let id = value.as_str().unwrap();
        assert!(ids.contains(id), "unknown ADV opening {scene}");
        writeln!(catalog, "({scene:?}, {id:?}),").unwrap();
    }
    fs::write(out.join("adv_catalog.rs"), catalog + "];").unwrap();
    fs::write(out.join("adv_routes.rs"), routes + "]").unwrap();
}

// The Web build checks the shared manifest before we project the Rust fields.
// No private artwork is read by either build.
fn actor_catalog() {
    let manifest: serde_json::Value =
        serde_json::from_slice(&fs::read(PORTRAITS).unwrap()).unwrap();
    let canvas = &manifest["canvas"];
    let mut catalog = format!(
        "const CANVAS: (u32, u32) = ({}, {});\n",
        canvas["width"].as_u64().unwrap(),
        canvas["height"].as_u64().unwrap()
    );
    catalog.push_str("pub(super) const LAYOUTS: &[Layout] = &[\n");
    for layout in manifest["layouts"].as_array().unwrap() {
        let xs: Vec<u8> = serde_json::from_value(layout["positions"].clone()).unwrap();
        let lens = layout["lens"].as_str().unwrap();
        writeln!(catalog, "Layout {{ positions: &{xs:?}, lens: {lens:?} }},").unwrap();
    }
    catalog.push_str("];\npub(super) const CAST: &[Actor] = &[\n");
    for row in manifest["actors"].as_array().unwrap() {
        let id = row["id"].as_str().unwrap();
        let name = row["name"].as_str().unwrap();
        let pair: Option<[u8; 2]> =
            serde_json::from_value(row["pairLeftPositions"].clone()).unwrap();
        let aliases: Vec<_> = row["aliases"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap())
            .collect();
        writeln!(
            catalog,
            "Actor {{id:{id:?}, name:{name:?}, aliases:&{aliases:?}, pair_left:{pair:?}}},"
        )
        .unwrap();
    }
    fs::write(
        PathBuf::from(env::var_os("OUT_DIR").unwrap()).join("adv_cast.rs"),
        catalog + "];",
    )
    .unwrap();
}
