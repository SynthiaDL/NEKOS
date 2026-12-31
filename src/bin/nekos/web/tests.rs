use super::*;
use axum::{
    body::{Bytes, to_bytes},
    http::{HeaderMap, Method, Version},
};

fn test_controller() -> (Controller, String) {
    let token = "a".repeat(64);
    let controller = Controller {
        host: "127.0.0.1:8443".into(),
        access: Access::Waiting(token.clone()),
        attempts: vec![],
        receipts: HashMap::new(),
        roster: vec!["嘉祥".into()],
        updates: watch::channel("sync").0,
        busy: None,
        published: view::Published::empty(crate::catalog_fixture::catalog()),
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
        version: Version::HTTP_11,
        uri: path.parse().unwrap(),
        body: Bytes::copy_from_slice(body),
    };
    let (reply, mut rx) = oneshot::channel();
    let job = controller.receive(Message { wire, reply });
    let response = rx.try_recv().ok();
    (job, response)
}

async fn state_for(controller: &mut Controller, cookie: &str, id: Option<Uuid>) -> Value {
    let mut headers = request_headers(&controller.host, Some(cookie), false);
    if let Some(id) = id {
        headers.insert("x-request", id.to_string().parse().unwrap());
    }
    let wire = WireRequest {
        method: Method::GET,
        version: Version::HTTP_11,
        uri: "/api/state".parse().unwrap(),
        headers,
        body: Bytes::new(),
    };
    let (reply, rx) = oneshot::channel();
    assert!(controller.receive(Message { wire, reply }).is_none());
    let response = rx.await.unwrap();
    assert_eq!(response.status(), Code::OK);
    serde_json::from_slice(&to_bytes(response.into_body(), 65_536).await.unwrap()).unwrap()
}

#[tokio::test]
async fn receipt_tracks_only_requested_action_across_later_updates() {
    let (mut controller, _) = test_controller();
    let cookie = "paired";
    controller.access = Access::Paired(cookie.into());
    let initial = Uuid::now_v7();
    let origin = Uuid::now_v7();
    controller.receipts.insert(
        initial,
        Receipt::Completed {
            retry_of: Some(origin),
        },
    );
    let second = Uuid::now_v7();
    controller.receipts.insert(second, Receipt::Cancelled);
    controller.last = json!({"id":second, "status":"cancelled"});

    let first = state_for(&mut controller, cookie, Some(initial)).await;
    assert_eq!(
        first["receipt"],
        json!({"id": initial, "status": "completed", "retryOf":origin})
    );
    assert_eq!(first["last"]["id"], json!(second));
    for query in [None, Some(Uuid::now_v7())] {
        let state = state_for(&mut controller, cookie, query).await;
        assert_eq!(state["receipt"], Value::Null);
    }
}

#[tokio::test]
async fn review_only_guards_commands_that_advance_the_current_branch() {
    let (mut controller, _) = test_controller();
    let cookie = "paired";
    controller.access = Access::Paired(cookie.into());
    controller.published = view::Published::fixture();
    let version = controller.published.version;
    let id = Uuid::now_v7();
    let submit = |controller: &mut Controller, body: Value| {
        send(
            controller,
            Method::POST,
            "/api/command",
            Some(cookie),
            body.to_string().as_bytes(),
        )
    };
    let reviewing =
        |input: &str| json!({"id":id, "version":version, "input":input, "reviewTurn":0});
    controller.published.set_retry("", false);
    for input in ["普通台词", "::help", ":continue", ":choose 1", ":retry"] {
        let (job, response) = submit(&mut controller, reviewing(input));
        assert!(job.is_none(), "{input}");
        let response = response.unwrap();
        assert_eq!(response.status(), Code::OK);
        let response: Value =
            serde_json::from_slice(&to_bytes(response.into_body(), 65_536).await.unwrap()).unwrap();
        assert_eq!(response, json!({"confirmTurn":true}));
        assert!(controller.receipts.is_empty());
        assert!(controller.busy.is_none());
        assert_eq!(controller.published.version, version);
    }
    let (_, help) = submit(&mut controller, reviewing(":help"));
    let help: Value =
        serde_json::from_slice(&to_bytes(help.unwrap().into_body(), 65_536).await.unwrap())
            .unwrap();
    assert_eq!(help, json!({"help":view::HELP}));
    controller.published.set_retry("方向", true);
    for input in [
        ":retry",
        ":options",
        ":choose --edit 1",
        ":debug state",
        ":session list",
        ":session load x",
        ":session new",
        ":player",
        ":player 香草",
        ":fork 2",
        ":adv-retry",
    ] {
        assert!(
            submit(&mut controller, reviewing(input)).0.is_some(),
            "{input}"
        );
    }
    let confirmed = json!({"id":id, "version":version, "input":":continue"});
    assert!(submit(&mut controller, confirmed.clone()).0.is_some());
    assert!(
        submit(
            &mut controller,
            json!({"id":id, "version":version, "input":":continue", "reviewTurn":16})
        )
        .0
        .is_some()
    );
    let beyond = json!({"id":id, "version":version, "input":":continue", "reviewTurn":17});
    assert_eq!(
        submit(&mut controller, beyond).1.unwrap().status(),
        Code::CONFLICT
    );
    assert_eq!(
        submit(&mut controller, reviewing(":quit"))
            .1
            .unwrap()
            .status(),
        Code::FORBIDDEN
    );
    controller.busy = Some(Busy::ReadOnly);
    assert_eq!(
        submit(&mut controller, reviewing(":continue"))
            .1
            .unwrap()
            .status(),
        Code::CONFLICT
    );
    controller.busy = None;
    controller.published.version = Uuid::now_v7();
    for request in [reviewing(":continue"), confirmed] {
        assert_eq!(
            submit(&mut controller, request).1.unwrap().status(),
            Code::CONFLICT
        );
    }
    controller
        .receipts
        .insert(id, Receipt::Completed { retry_of: None });
    let (_, duplicate) = submit(&mut controller, reviewing(":continue"));
    let duplicate: Value = serde_json::from_slice(
        &to_bytes(duplicate.unwrap().into_body(), 65_536)
            .await
            .unwrap(),
    )
    .unwrap();
    assert_eq!(duplicate, json!({"duplicate":true}));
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
    controller
        .receipts
        .insert(op_id, Receipt::Completed { retry_of: None });
    let stale_version = Uuid::now_v7();
    let dup_body = json!({"id": op_id, "version": stale_version, "input": ":continue"}).to_string();
    let (job, resp) = send(
        &mut controller,
        Method::POST,
        "/api/command",
        Some(&cookie),
        dup_body.as_bytes(),
    );
    assert!(job.is_none());
    let dup_json: Value =
        serde_json::from_slice(&to_bytes(resp.unwrap().into_body(), 65536).await.unwrap()).unwrap();
    assert_eq!(dup_json["duplicate"], json!(true));

    let stale_body =
        json!({"id": Uuid::now_v7(), "version": stale_version, "input": ":continue"}).to_string();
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
    controller.receipts.insert(active_id, Receipt::Active);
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

    let state = state_for(&mut controller, &cookie, Some(active_id)).await;
    assert_eq!(state["active"]["cancelling"], true);
    assert_eq!(state["active"]["cancel"], false);
    assert_eq!(
        state["receipt"],
        json!({"id": active_id, "status": "active"})
    );
    assert_eq!(state["roster"], json!(["嘉祥"]));

    // Logout revokes pending private reads as well as old SSE subscribers.
    let pending_images = controller.image_scope.clone();
    let mut watcher = controller.updates.subscribe();
    let (_, logout_resp) = send(
        &mut controller,
        Method::POST,
        "/api/logout",
        Some(&cookie),
        b"{}",
    );
    assert_eq!(logout_resp.unwrap().status(), Code::OK);
    assert!(pending_images.is_cancelled());
    assert!(!controller.image_scope.is_cancelled());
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
