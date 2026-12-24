//! A synthetic transparent edition, independent of local character artwork.
use nekos::components::adv::{Catalog, Installation, Portraits};
use std::{path::Path, sync::Arc};

pub fn install(dir: &Path, catalog: &Catalog) -> Arc<Portraits> {
    let mut data = vec![0; 1200 * 1800 * 4];
    for y in 220..1760 {
        for x in 440..760 {
            let i = (y * 1200 + x) * 4;
            data[i..i + 4].copy_from_slice(&[90, 136, 169, 255]);
        }
    }
    let mut buffer = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut buffer, 1200, 1800);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        encoder.set_compression(png::Compression::Fast);
        encoder
            .write_header()
            .unwrap()
            .write_image_data(&data)
            .unwrap();
    }
    std::fs::create_dir_all(dir).unwrap();
    for name in [
        "chocola", "vanilla", "shigure", "fraise", "azuki", "maple", "cinnamon", "coconut",
    ] {
        std::fs::write(dir.join(format!("{name}.png")), &buffer).unwrap();
    }
    Portraits::read(catalog, dir, Installation::Required)
        .unwrap()
        .unwrap()
}
