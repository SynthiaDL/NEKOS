use super::*;

#[test]
fn linux_wifi_uses_wireless_interfaces_with_current_addresses_only() {
    let sysfs = tempfile::tempdir().unwrap();
    for entry in [
        "other/phy80211",
        "offline/wireless",
        "wlan0",
        "station/wireless",
    ] {
        std::fs::create_dir_all(sysfs.path().join(entry)).unwrap();
    }
    let rows = br#"[
        {"ifname":"other","operstate":"UP","addr_info":[
            {"local":"192.168.1.5","preferred_life_time":0},
            {"local":"192.168.1.6","preferred_life_time":300}]},
        {"ifname":"offline","operstate":"DOWN","addr_info":[{"local":"10.0.0.5","preferred_life_time":90}]},
        {"ifname":"wlan0","operstate":"UP","addr_info":[{"local":"10.0.0.6","preferred_life_time":90}]},
        {"ifname":"station","operstate":"UP","addr_info":[{"local":"10.0.0.8","preferred_life_time":4294967295}]}
    ]"#;
    assert_eq!(
        linux_wifi_ips(rows, sysfs.path()).unwrap(),
        [Ipv4Addr::new(192, 168, 1, 6), Ipv4Addr::new(10, 0, 0, 8)]
    );
}

#[test]
fn linux_wifi_tolerates_incomplete_entries_deprecated_addresses_and_invalid_ifnames() {
    let root = tempfile::tempdir().unwrap();
    let net = root.path().join("net");
    for path in [
        root.path().join("wireless"),
        net.join("wireless"),
        net.join("a/b/wireless"),
        net.join("a\\b").join("wireless"),
        net.join("wlan0/wireless"),
        net.join("wlan1/phy80211"),
        net.join("wlan2/phy80211"),
    ] {
        std::fs::create_dir_all(path).unwrap();
    }
    let rows = br#"[
        {"ifname":"..","operstate":"UP","addr_info":[{"local":"10.0.0.1","preferred_life_time":300}]},
        {"ifname":".","operstate":"UP","addr_info":[{"local":"10.0.0.2","preferred_life_time":300}]},
        {"ifname":"","operstate":"UP","addr_info":[{"local":"10.0.0.3","preferred_life_time":300}]},
        {"ifname":"a/b","operstate":"UP","addr_info":[{"local":"10.0.0.4","preferred_life_time":300}]},
        {"ifname":"a\\b","operstate":"UP","addr_info":[{"local":"10.0.0.5","preferred_life_time":300}]},
        {"ifname":"lo"},
        {"ifname":"wg0","addr_info":[{"local":"10.9.0.1"}]},
        {"ifname":"wlan1","operstate":"UP"},
        {"ifname":"wlan2","addr_info":[{"local":"192.168.1.14","preferred_life_time":120}]},
        {"ifname":"wlan0","operstate":"UP","addr_info":[
            {"local":"192.168.1.10","preferred_life_time":-12,"deprecated":true},
            {"local":"192.168.1.11","preferred_life_time":120,"deprecated":true},
            {"local":"192.168.1.12"},
            {"preferred_life_time":120},
            {"local":"192.168.1.13","preferred_life_time":120,"deprecated":false}]}
    ]"#;
    assert_eq!(
        linux_wifi_ips(rows, &net).unwrap(),
        [Ipv4Addr::new(192, 168, 1, 13)]
    );
    for invalid in ["", ".", "..", "a/b", "a\\b", "/wlan0", "\\wlan0"] {
        assert!(!is_single_normal_component(invalid), "{invalid:?}");
    }
    for valid in ["wlan0", "wlp2s0", "wlan0.10"] {
        assert!(is_single_normal_component(valid), "{valid:?}");
    }
}

#[test]
fn only_unique_private_addresses_are_candidates() {
    let mut output = Vec::new();
    let mut addresses = vec![
        Ipv4Addr::LOCALHOST,
        Ipv4Addr::UNSPECIFIED,
        Ipv4Addr::new(169, 254, 0, 3),
        Ipv4Addr::new(8, 8, 8, 8),
    ];
    assert!(
        choose(addresses.clone(), false, io::empty(), &mut output)
            .unwrap_err()
            .to_string()
            .contains("未找到")
    );
    let ip = Ipv4Addr::new(10, 0, 0, 7);
    addresses.extend([ip, ip]);
    assert_eq!(
        choose(addresses, false, io::empty(), &mut output).unwrap(),
        ip
    );
    assert!(output.is_empty());
}

#[test]
fn multiple_ips_require_an_explicit_interactive_choice() {
    let addresses = vec![Ipv4Addr::new(192, 168, 1, 2), Ipv4Addr::new(10, 0, 0, 7)];
    let mut output = Vec::new();
    let error = choose(addresses.clone(), false, &b"1\n"[..], &mut output).unwrap_err();
    assert!(error.to_string().contains("--bind"));
    assert!(output.is_empty());
    let ip = choose(addresses.clone(), true, &b"0\n3\nx\n2\n"[..], &mut output).unwrap();
    assert_eq!(ip, addresses[0]);
    assert!(
        String::from_utf8(output)
            .unwrap()
            .contains("2. 192.168.1.2")
    );
    for input in ["", "\n"] {
        assert!(
            choose(addresses.clone(), true, input.as_bytes(), io::sink())
                .unwrap_err()
                .to_string()
                .contains("取消")
        );
    }
}
