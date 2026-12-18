use super::*;

#[test]
fn opening_images_use_the_bundled_scene_ids_only() {
    use nekos::components::adv::opening_background;
    assert_eq!(
        opening_background(Some("la-soleil-friday")),
        Some("/adv/living-morning.png")
    );
    assert_eq!(
        opening_background(Some("la-soleil-sunday")),
        Some("/adv/living-dawn.png")
    );
    for scene in [None, Some("cafe"), Some("../la-soleil-friday")] {
        assert_eq!(opening_background(scene), None);
    }
}

fn headers() -> HeaderMap {
    let mut h = HeaderMap::new();
    h.insert("host", "localhost".parse().unwrap());
    h.insert("origin", "https://localhost".parse().unwrap());
    h.insert("content-type", "application/json".parse().unwrap());
    h
}

fn wire(headers: HeaderMap, method: Method, path: &str, body: &[u8]) -> WireRequest {
    WireRequest {
        method,
        path: path.to_owned(),
        headers,
        body: Bytes::copy_from_slice(body),
    }
}

#[test]
fn web_permissions_and_modes_are_checked_after_cli_parsing() {
    for (path, input) in [
        ("/api/command", ":quit"),
        ("/api/command", ":export --force secret"),
        ("/api/command", ":session new -f secret"),
        ("/api/debug", ":continue"),
        ("/api/debug", ":session load 123"),
        ("/api/debug", "ordinary text"),
    ] {
        let body = json!({"version": Uuid::now_v7(), "id": Uuid::now_v7(), "input": input});
        let result = decode(
            &wire(headers(), Method::POST, path, body.to_string().as_bytes()),
            "localhost",
            |_| true,
        );
        assert_eq!(result.err().unwrap().status(), StatusCode::FORBIDDEN);
    }

    for (path, input, expected_mode) in [
        ("/api/command", ":debug state", ExecutionMode::ReadOnly),
        ("/api/debug", ":debug state", ExecutionMode::ReadOnly),
        ("/api/command", ":session list", ExecutionMode::ReadOnly),
        ("/api/command", ":choose --edit 1", ExecutionMode::ReadOnly),
        (
            "/api/command",
            ":session new",
            ExecutionMode::Mutating { generates: false },
        ),
        (
            "/api/command",
            ":player -- '-角色'",
            ExecutionMode::Mutating { generates: false },
        ),
        (
            "/api/command",
            ":options -- '--help'",
            ExecutionMode::Mutating { generates: true },
        ),
        (
            "/api/command",
            ":choose 1",
            ExecutionMode::Mutating { generates: true },
        ),
    ] {
        let body = json!({"version": Uuid::now_v7(), "id": Uuid::now_v7(), "input": input});
        let checked = decode(
            &wire(headers(), Method::POST, path, body.to_string().as_bytes()),
            "localhost",
            |_| true,
        )
        .unwrap();
        match checked.into_action() {
            Action::Execute { mode, .. } => assert_eq!(mode, expected_mode, "{input}"),
            _ => panic!("expected execute action for {input}"),
        }
    }
}

#[test]
fn authentication_runs_before_command_parsing_and_rejects_duplicate_cookies() {
    let body = json!({"version": Uuid::now_v7(), "id": Uuid::now_v7(), "input": ":quit"});
    let unauth = decode(
        &wire(
            headers(),
            Method::POST,
            "/api/command",
            body.to_string().as_bytes(),
        ),
        "localhost",
        |_| false,
    );
    assert_eq!(unauth.err().unwrap().status(), StatusCode::UNAUTHORIZED);

    let mut dup_headers = headers();
    dup_headers.append(header::COOKIE, "__Host-nekos=secret".parse().unwrap());
    dup_headers.append(header::COOKIE, "__Host-nekos=other".parse().unwrap());
    let dup = decode(
        &wire(dup_headers, Method::GET, "/api/state", &[]),
        "localhost",
        |cookie| cookie == Some("secret"),
    );
    assert_eq!(dup.err().unwrap().status(), StatusCode::UNAUTHORIZED);

    let mut split_headers = headers();
    split_headers.append(header::COOKIE, "theme=dark".parse().unwrap());
    split_headers.append(header::COOKIE, "__Host-nekos=secret".parse().unwrap());
    let ok = decode(
        &wire(split_headers, Method::GET, "/api/state", &[]),
        "localhost",
        |cookie| cookie == Some("secret"),
    );
    assert!(matches!(ok.unwrap().into_action(), Action::State));
}

#[test]
fn help_command_decodes_as_help_action_when_authenticated() {
    let body = json!({"version": Uuid::now_v7(), "id": Uuid::now_v7(), "input": ":help"});
    let checked = decode(
        &wire(
            headers(),
            Method::POST,
            "/api/command",
            body.to_string().as_bytes(),
        ),
        "localhost",
        |_| true,
    )
    .unwrap();
    assert!(matches!(checked.into_action(), Action::Help(text) if !text.is_empty()));
}

#[test]
fn rejects_wrong_origin_host_and_invalid_bodies() {
    for key in ["origin", "host", "sec-fetch-site"] {
        let mut h = headers();
        h.insert(key, "cross-site".parse().unwrap());
        assert!(
            decode(
                &wire(h, Method::GET, "/api/state", &[]),
                "localhost",
                |_| true,
            )
            .is_err()
        );
    }
    for body in [r#"{"token":"test","extra":1}"#, "{}", "null"] {
        assert!(
            decode(
                &wire(headers(), Method::POST, "/api/pair", body.as_bytes()),
                "localhost",
                |_| false,
            )
            .is_err()
        );
    }
}
