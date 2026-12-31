use super::*;

#[test]
fn opening_images_use_the_bundled_scene_ids_only() {
    let catalog = crate::catalog_fixture::catalog();
    assert_eq!(
        catalog.opening_background(Some("la-soleil-friday")),
        Some("/adv/living-morning.png")
    );
    assert_eq!(
        catalog.opening_background(Some("la-soleil-sunday")),
        Some("/adv/living-dawn.png")
    );
    for scene in [None, Some("cafe"), Some("../la-soleil-friday")] {
        assert_eq!(catalog.opening_background(scene), None);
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
        version: Version::HTTP_11,
        uri: path.parse().unwrap(),
        headers,
        body: Bytes::copy_from_slice(body),
    }
}

#[test]
fn http2_requires_the_https_authority_and_preserves_pairing_and_origin_checks() {
    let mut request = wire(headers(), Method::GET, "https://localhost/api/state", &[]);
    request.version = Version::HTTP_2;
    request.headers.remove(header::HOST);
    let status = |request: &WireRequest, paired| {
        decode(request, "localhost", |_| paired)
            .map_or_else(|response| response.status(), |_| StatusCode::OK)
    };
    assert_eq!(status(&request, false), StatusCode::UNAUTHORIZED);
    assert_eq!(status(&request, true), StatusCode::OK);
    request
        .headers
        .insert(header::HOST, "localhost".parse().unwrap());
    assert_eq!(status(&request, true), StatusCode::OK);
    for uri in [
        "/api/state",
        "http://localhost/api/state",
        "https://localhost:8443/api/state",
    ] {
        request.uri = uri.parse().unwrap();
        assert_eq!(status(&request, true), StatusCode::FORBIDDEN, "{uri}");
    }
    request.uri = "https://localhost/api/state".parse().unwrap();
    request
        .headers
        .append(header::HOST, "localhost".parse().unwrap());
    assert_eq!(status(&request, true), StatusCode::FORBIDDEN);
    request
        .headers
        .insert(header::HOST, "other".parse().unwrap());
    assert_eq!(status(&request, true), StatusCode::FORBIDDEN);
    request.headers.remove(header::HOST);
    request
        .headers
        .insert(header::ORIGIN, "https://other".parse().unwrap());
    assert_eq!(status(&request, true), StatusCode::FORBIDDEN);
    request.headers.remove(header::ORIGIN);
    request.version = Version::HTTP_11;
    assert_eq!(status(&request, true), StatusCode::FORBIDDEN);
}

#[test]
fn idle_paths_require_pairing_and_never_accept_model_names_or_paths() {
    for extension in ["psb", "psb.gz", "js"] {
        let path = format!("/api/adv/idle/v1/shigure.{extension}");
        let request = wire(headers(), Method::GET, &path, &[]);
        assert_eq!(
            decode(&request, "localhost", |_| false)
                .err()
                .unwrap()
                .status(),
            StatusCode::UNAUTHORIZED
        );
        match decode(&request, "localhost", |_| true)
            .unwrap()
            .into_action()
        {
            Action::IdleModel { id, accepts_gzip } if extension == "psb" => {
                assert_eq!(id, "shigure");
                assert!(!accepts_gzip);
            }
            Action::IdleArchive(id) if extension == "psb.gz" => assert_eq!(id, "shigure"),
            Action::IdleDriver(id) if extension == "js" => assert_eq!(id, "shigure"),
            _ => panic!("wrong idle asset"),
        }
    }
    for bad in [
        "../s.js",
        "Shigure.psb",
        "shigure-maid-a.psb",
        "%2e.js",
        "a.js.js",
        "a.png",
        "a.psb.gz.gz",
        "s/a.js",
    ] {
        let req = wire(
            headers(),
            Method::GET,
            &format!("/api/adv/idle/v1/{bad}"),
            &[],
        );
        assert_eq!(
            decode(&req, "localhost", |_| true).err().unwrap().status(),
            StatusCode::BAD_REQUEST
        );
    }
}

#[test]
fn idle_model_parses_accept_encoding_for_gzip() {
    for (accept_values, expected) in [
        (&[][..], false),
        (&["gzip"][..], true),
        (&["GZIP"][..], true),
        (&["x-gzip"][..], true),
        (&["br, gzip;q=0.8"][..], true),
        (&["*"][..], true),
        (&["gzip;q=0"][..], false),
        (&["gzip; q=0.0"][..], false),
        (&["gzip; q=0.000"][..], false),
        (&["*, gzip;q=0"][..], false),
        (&["*;q=0"][..], false),
        (&["br, deflate"][..], false),
        (&["gzip;q=invalid"][..], false),
        (&["br", "gzip;q=0.5"][..], true),
    ] {
        let mut h = headers();
        for value in accept_values {
            h.append(header::ACCEPT_ENCODING, value.parse().unwrap());
        }
        let req = wire(h, Method::GET, "/api/adv/idle/v1/chocola.psb", &[]);
        match decode(&req, "localhost", |_| true).unwrap().into_action() {
            Action::IdleModel { id, accepts_gzip } => {
                assert_eq!(id, "chocola");
                assert_eq!(accepts_gzip, expected, "accept={accept_values:?}");
            }
            _ => panic!("expected IdleModel"),
        }
    }
}

#[test]
fn portrait_paths_are_paired_and_restrict_the_edition_and_actor_key() {
    let path = "/api/adv/actors/v1/vanilla.png";
    let request = wire(headers(), Method::GET, path, &[]);
    assert_eq!(
        decode(&request, "localhost", |_| false)
            .err()
            .unwrap()
            .status(),
        StatusCode::UNAUTHORIZED
    );
    assert!(
        matches!(decode(&request,"localhost",|_|true).unwrap().into_action(),Action::Portrait(s) if s=="vanilla")
    );
    for bad in [
        "../vanilla.png",
        "VANILLA.png",
        "vanilla.png/other",
        "%2e%2e.png",
        ".png",
    ] {
        let req = wire(
            headers(),
            Method::GET,
            &path.replace("vanilla.png", bad),
            &[],
        );
        assert_eq!(
            decode(&req, "localhost", |_| true).err().unwrap().status(),
            StatusCode::BAD_REQUEST
        );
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
    assert!(matches!(ok.unwrap().into_action(), Action::State(None)));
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
    assert!(matches!(checked.into_action(), Action::Help));
}

#[test]
fn review_position_must_be_a_nonnegative_integer_on_a_command() {
    for (path, position) in [
        ("/api/command", json!(-1)),
        ("/api/command", json!(1.1)),
        ("/api/command", json!("2")),
        ("/api/command", json!(true)),
        ("/api/debug", json!(0)),
    ] {
        let body = json!({"id":Uuid::now_v7(), "version":Uuid::now_v7(), "input":":debug state", "reviewTurn":position});
        let response = decode(
            &wire(headers(), Method::POST, path, body.to_string().as_bytes()),
            "localhost",
            |_| true,
        )
        .err()
        .unwrap();
        assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    }
}

#[test]
fn receipt_header_must_contain_a_single_uuid() {
    let mut invalid = headers();
    invalid.insert("x-request", "not-a-uuid".parse().unwrap());
    let mut repeated = headers();
    let id = Uuid::now_v7().to_string();
    repeated.append("x-request", id.parse().unwrap());
    repeated.append("x-request", id.parse().unwrap());
    for h in [invalid, repeated] {
        let response = decode(
            &wire(h, Method::GET, "/api/state", &[]),
            "localhost",
            |_| true,
        )
        .err()
        .unwrap();
        assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    }
}

#[test]
fn quoted_fork_numbers_reach_the_selector_as_explicit_turns() {
    let body = json!({"version": Uuid::now_v7(), "id": Uuid::now_v7(), "input": ":fork '#1'"});
    let decoded = decode(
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
    assert!(matches!(decoded.into_action(), Action::Execute {
        command: Command::Fork { turn: Some(n), before: None }, ..
    } if n == "#1"));
}

#[test]
fn unquoted_turn_numbers_survive_web_command_parsing() {
    for (input, expected) in [
        (":adv-retry #1", Command::AdvRetry(Some("#1".into()))),
        (
            ":fork #0",
            Command::Fork {
                turn: Some("#0".into()),
                before: None,
            },
        ),
    ] {
        let body = json!({"version": Uuid::now_v7(), "id": Uuid::now_v7(), "input": input});
        let decoded = decode(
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
        assert!(
            matches!(decoded.into_action(), Action::Execute { command, .. } if command == expected)
        );
    }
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
