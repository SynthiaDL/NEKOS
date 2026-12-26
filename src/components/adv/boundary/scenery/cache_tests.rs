use super::*;

#[test]
fn references_retain_pixels_but_never_send_private_metadata() {
    let dir = tempfile::tempdir().unwrap();
    let cache = Cache::for_database(&dir.path().join("game")).unwrap();
    let id = Uuid::now_v7();
    let local = ImageReference::Local(id);
    assert!(cache.reference(&local).unwrap().is_none());
    let pixels = vec![97; 1024 * 576 * 3];
    let mut raw = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut raw, 1024, 576);
        encoder.set_color(png::ColorType::Rgb);
        encoder
            .add_text_chunk("Comment".into(), "private".into())
            .unwrap();
        let mut writer = encoder.write_header().unwrap();
        writer.write_image_data(&pixels).unwrap();
        writer.finish().unwrap();
    }
    raw.extend_from_slice(b"private");
    fs::create_dir(&cache.0).unwrap();
    fs::write(cache.path(id), &raw).unwrap();
    for source in [ImageReference::Builtin(raw.clone().into()), local] {
        let bytes = cache.reference(&source).unwrap().unwrap();
        assert!(!bytes.windows(7).any(|part| part == b"private"));
        assert_eq!(decode(&bytes).unwrap().1, pixels);
    }
    assert_eq!(fs::read(cache.path(id)).unwrap(), raw);
    raw.truncate(32);
    fs::write(cache.path(id), &raw).unwrap();
    assert!(cache.reference(&ImageReference::Local(id)).is_err());
    assert!(
        cache
            .reference(&ImageReference::Builtin(raw.into()))
            .is_err()
    );
}
