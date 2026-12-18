use super::*;
use axum::{
    body::{Bytes, to_bytes},
    http::{HeaderMap, Method},
};

fn test_controller() -> (Controller, String) {
    let token = "a".repeat(64);
    let controller = Controller {
        host: "127.0.0.1:8443".into(),
        access: Access::Waiting(token.clone()),
        attempts: vec![],
        seen: HashSet::new(),
        updates: watch::channel("sync").0,
        busy: None,
        published: view::Published::empty(),
        image_scope: tokio_util::sync::CancellationToken::new(),
        last: json!({"notice": null}),
    };
    (controller, token)
}

fn request_headers(host: &str, cookie: Option<&str>, post: bool) -> HeaderMap {
    let mut h = HeaderMap::new();
    h.insert("host", host.parse().unwrap());
    if post {
        h.insert("origin", format!("https://{host}").parse().unwrap());
        h.insert("content-type", "application/json".parse().unwrap());
    }
    if let Some(cookie) = cookie {
        h.insert(
            header::COOKIE,
            format!("__Host-nekos={cookie}").parse().unwrap(),
        );
    }
    h
}

fn send(
    controller: &mut Controller,
    method: Method,
    path: &str,
    cookie: Option<&str>,
    body: &[u8],
) -> (Option<Job>, Option<Response>) {
    let wire = WireRequest {
        headers: request_headers(&controller.host, cookie, method == Method::POST),
        method,
        path: path.to_owned(),
        body: Bytes::copy_from_slice(body),
    };
    let (reply, mut rx) = oneshot::channel();
    let job = controller.receive(Message { wire, reply });
    let response = rx.try_recv().ok();
    (job, response)
}

#[test]
fn constant_time_eq_compares_values_accurately() {
    assert!(constant_time_eq("abcdef", "abcdef"));
    assert!(!constant_time_eq("abcdef", "abcdeg"));
    assert!(!constant_time_eq("abcdef", "abcde"));
}

#[tokio::test]
async fn pairing_rate_limit_logout_dedup_and_cancel_state_machine() {
    let (mut controller, _token) = test_controller();

    // 8 failed attempts rate-limit subsequent pair requests.
    let bad = json!({"token": "wrong"}).to_string();
    for _ in 0..8 {
        let (_, resp) = send(
            &mut controller,
            Method::POST,
            "/api/pair",
            None,
            bad.as_bytes(),
        );
        assert_eq!(resp.unwrap().status(), Code::FORBIDDEN);
    }
    let (_, limited) = send(
        &mut controller,
        Method::POST,
        "/api/pair",
        None,
        bad.as_bytes(),
    );
    assert_eq!(limited.unwrap().status(), Code::TOO_MANY_REQUESTS);

    // Fresh controller pairs once and rejects token reuse.
    let (mut controller, token) = test_controller();
    let good = json!({"token": token}).to_string();
    let (_, paired) = send(
        &mut controller,
        Method::POST,
        "/api/pair",
        None,
        good.as_bytes(),
    );
    let paired = paired.unwrap();
    assert_eq!(paired.status(), Code::OK);
    let cookie_header = paired
        .headers()
        .get(header::SET_COOKIE)
        .unwrap()
        .to_str()
        .unwrap();
    let cookie = cookie_header
        .strip_prefix("__Host-nekos=")
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .to_owned();
    let (_, reused) = send(
        &mut controller,
        Method::POST,
        "/api/pair",
        None,
        good.as_bytes(),
    );
    assert_eq!(reused.unwrap().status(), Code::FORBIDDEN);

    // Dedup works even after published version advances; stale version is rejected.
    let op_id = Uuid::now_v7();
    controller.seen.insert(op_id);
    let stale_version = Uuid::now_v7();
    let dup_body =
        json!({"id": op_id, "version": stale_version, "input": ":continue"}).to_string();
    let (job, resp) = send(
        &mut controller,
        Method::POST,
        "/api/command",
        Some(&cookie),
        dup_body.as_bytes(),
    );
    assert!(job.is_none());
    let dup_json: Value =
        serde_json::from_slice(&to_bytes(resp.unwrap().into_body(), 65536).await.unwrap())
            .unwrap();
    assert_eq!(dup_json["duplicate"], json!(true));

    let stale_body =
        json!({"id": Uuid::now_v7(), "version": stale_version, "input": ":continue"})
            .to_string();
    let (_, stale_resp) = send(
        &mut controller,
        Method::POST,
        "/api/command",
        Some(&cookie),
        stale_body.as_bytes(),
    );
    assert_eq!(stale_resp.unwrap().status(), Code::CONFLICT);

    // Cancel matches only active job ID and signals cancellation once.
    let active_id = Uuid::now_v7();
    let (tx, mut rx) = oneshot::channel();
    controller.busy = Some(Busy::Active(Active {
        id: active_id,
        start: Instant::now(),
        phase: "生成中".into(),
        interrupt: TurnInterrupt::Ready(tx),
    }));
    let wrong_cancel = json!({"id": Uuid::now_v7()}).to_string();
    let (_, wrong_resp) = send(
        &mut controller,
        Method::POST,
        "/api/cancel",
        Some(&cookie),
        wrong_cancel.as_bytes(),
    );
    assert_eq!(wrong_resp.unwrap().status(), Code::CONFLICT);

    let right_cancel = json!({"id": active_id}).to_string();
    let (_, ok_resp) = send(
        &mut controller,
        Method::POST,
        "/api/cancel",
        Some(&cookie),
        right_cancel.as_bytes(),
    );
    assert_eq!(ok_resp.unwrap().status(), Code::OK);
    assert!(rx.try_recv().is_ok());

    // Logout revokes cookie and closes old SSE subscribers.
    let mut watcher = controller.updates.subscribe();
    let (_, logout_resp) = send(
        &mut controller,
        Method::POST,
        "/api/logout",
        Some(&cookie),
        b"{}",
    );
    assert_eq!(logout_resp.unwrap().status(), Code::OK);
    assert!(watcher.changed().await.is_err());

    let (_, after_logout) = send(
        &mut controller,
        Method::GET,
        "/api/state",
        Some(&cookie),
        b"",
    );
    assert_eq!(after_logout.unwrap().status(), Code::UNAUTHORIZED);
}
