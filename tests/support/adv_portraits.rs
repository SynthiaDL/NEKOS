//! A synthetic transparent edition, independent of local character artwork.
use nekos::components::adv::{Catalog, Installation, Portraits};
use std::{path::Path, sync::Arc};

pub fn install(dir: &Path, catalog: &Catalog) -> Arc<Portraits> {
    let layout = serde_json::to_value(catalog.portrait_layout()).unwrap();
    let dimension = |key: &str| usize::try_from(layout["canvas"][key].as_u64().unwrap()).unwrap();
    let (width, height) = (dimension("width"), dimension("height"));
    let mut data = vec![0; width * height * 4];
    for y in height / 8..height - height / 40 {
        for x in width * 3 / 8..width * 5 / 8 {
            let i = (y * width + x) * 4;
            data[i..i + 4].copy_from_slice(&[90, 136, 169, 255]);
        }
    }
    let mut buffer = Vec::new();
    {
        let mut encoder = png::Encoder::new(
            &mut buffer,
            width.try_into().unwrap(),
            height.try_into().unwrap(),
        );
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
    for actor in layout["actors"].as_array().unwrap() {
        let name = actor["id"].as_str().unwrap();
        std::fs::write(dir.join(format!("{name}.png")), &buffer).unwrap();
    }
    Arc::new(
        Portraits::read(catalog, dir, Installation::Required)
            .unwrap()
            .unwrap(),
    )
}
