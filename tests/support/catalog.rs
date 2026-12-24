use nekos::components::adv::Catalog;
use std::{path::Path, sync::Arc};

pub fn catalog() -> Arc<Catalog> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/config/assets");
    Catalog::load(
        &root.join("backgrounds/manifest.json"),
        &root.join("characters/v1-internal/manifest.json"),
        "fixture",
        "Offline fixture",
    )
    .unwrap()
}
