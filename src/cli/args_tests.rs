use super::*;

#[test]
fn serve_accepts_literal_and_wifi_binds_only() {
    let parse =
        |bind| Args::try_parse_from(["nekos", "--config", "chosen.toml", "serve", "--bind", bind]);
    for (value, expected) in [
        ("wifi:8445", Bind::Wifi(NonZeroU16::new(8445).unwrap())),
        (
            "10.0.0.253:8445",
            Bind::Address(LocalSocketAddrV4("10.0.0.253:8445".parse().unwrap())),
        ),
        (
            "127.0.0.1:8443",
            Bind::Address(LocalSocketAddrV4("127.0.0.1:8443".parse().unwrap())),
        ),
    ] {
        let Some(Entry::Serve { bind, .. }) = parse(value).unwrap().command else {
            panic!("expected serve");
        };
        assert_eq!(bind, expected);
    }
    for value in [
        "wifi",
        "wifi:",
        "wifi:+8445",
        "wifi:0",
        "wifi:65536",
        "wifi:443:1",
        "localhost:443",
        "8.8.8.8:8443",
        "127.0.0.1:0",
    ] {
        assert!(parse(value).is_err(), "{value}");
    }
}

#[test]
fn file_selection_is_explicit_and_old_role_flags_are_rejected() {
    assert_eq!(
        Args::try_parse_from(["nekos", "--config", "chosen.toml"])
            .unwrap()
            .config,
        PathBuf::from("chosen.toml")
    );
    assert!(
        Args::try_parse_from(["nekos", "--config", "chosen.toml", "--writer-model", "old"])
            .is_err()
    );
}
