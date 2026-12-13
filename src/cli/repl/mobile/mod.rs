mod boundary;
mod transport;
mod view;

use super::{TurnInterrupt, command::Command, execute::Executor, result::Event};
use axum::{
    Json,
    http::{StatusCode as Code, header},
    response::{IntoResponse, Response, Sse, sse},
};
use boundary::{Action, ExecutionMode, WireRequest, error};
use futures::{StreamExt, stream::FuturesUnordered};
use nekos::{
    Result,
    orchestrator::{Orchestrator, PrewarmWorker, TurnProgress},
};
use nekos_inference::types::StructuredClient;
use serde_json::{Value, json};
use std::{
    collections::HashSet,
    convert::Infallible,
    fmt::Write as _,
    io::Write as _,
    sync::Arc,
    time::{Duration, Instant},
};
use tokio::{
    net::TcpListener,
    sync::{mpsc, oneshot, watch},
};
use tokio_rustls::TlsAcceptor;
use uuid::Uuid;

pub(in crate::cli) struct Service {
    listener: TcpListener,
    tls: TlsAcceptor,
    host: String,
}
struct Message {
    wire: WireRequest,
    reply: oneshot::Sender<Response>,
}
struct Job {
    id: Uuid,
    command: Command,
    mode: ExecutionMode,
    reply: oneshot::Sender<Response>,
}
struct Active {
    id: Uuid,
    start: Instant,
    phase: String,
    interrupt: TurnInterrupt,
}
enum Busy {
    ReadOnly,
    Active(Active),
}
enum Access {
    Waiting(String),
    Paired(String),
}
fn secret() -> String {
    use rand::{TryRngCore, rngs::OsRng};
    let mut data = [0u8; 32];
    OsRng.try_fill_bytes(&mut data).expect("系统随机数不可用");
    let mut hex = String::with_capacity(64);
    for byte in data {
        write!(hex, "{byte:02x}").expect("format into a string");
    }
    hex
}
fn constant_time_eq(a: &str, b: &str) -> bool {
    let (a, b) = (a.as_bytes(), b.as_bytes());
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (&x, &y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    std::hint::black_box(diff) == 0
}
fn invite(host: &str) -> Access {
    let token = secret();
    let url = format!("https://{host}/#{token}");
    let code = qrcode::QrCode::new(url.as_bytes()).expect("fixed length pairing URL");
    let qr = code
        .render::<qrcode::render::unicode::Dense1x2>()
        .dark_color(qrcode::render::unicode::Dense1x2::Light)
        .light_color(qrcode::render::unicode::Dense1x2::Dark)
        .build();
    let _ = writeln!(std::io::stderr(), "手机扫码配对（请勿分享）\n{qr}\n{url}");
    Access::Waiting(token)
}
struct Controller {
    host: String,
    access: Access,
    attempts: Vec<Instant>,
    seen: HashSet<Uuid>,
    updates: watch::Sender<&'static str>,
    busy: Option<Busy>,
    published: view::Published,
    last: Value,
}
fn stale() -> Response {
    error(Code::CONFLICT, "页面已过期，请同步后再操作")
}
impl Controller {
    fn is_paired(&self, cookie: Option<&str>) -> bool {
        matches!(
            (&self.access, cookie),
            (Access::Paired(key), Some(presented)) if constant_time_eq(key, presented)
        )
    }

    fn active_mut(&mut self) -> Option<&mut Active> {
        match self.busy.as_mut() {
            Some(Busy::Active(active)) => Some(active),
            _ => None,
        }
    }

    fn receive(&mut self, m: Message) -> Option<Job> {
        let Message { wire, reply } = m;
        let request = match boundary::decode(&wire, &self.host, |cookie| self.is_paired(cookie)) {
            Ok(request) => request,
            Err(response) => {
                let _ = reply.send(response);
                return None;
            }
        };
        let response = match request.into_action() {
            Action::Pair(token) => {
                self.attempts
                    .retain(|t| t.elapsed() < Duration::from_secs(60));
                if self.attempts.len() >= 8 {
                    error(Code::TOO_MANY_REQUESTS, "请稍后再试")
                } else if matches!(
                    &self.access,
                    Access::Waiting(expected) if constant_time_eq(expected, &token)
                ) {
                    let key = secret();
                    self.access = Access::Paired(key.clone());
                    (
                        [(
                            header::SET_COOKIE,
                            format!(
                                "__Host-nekos={key}; Secure; HttpOnly; SameSite=Strict; Path=/"
                            ),
                        )],
                        Json(json!({})),
                    )
                        .into_response()
                } else {
                    self.attempts.push(Instant::now());
                    error(Code::FORBIDDEN, "二维码失效或已有手机配对")
                }
            }
            Action::Logout => {
                self.access = invite(&self.host);
                self.updates = watch::channel("sync").0;
                (
                    [(
                        header::SET_COOKIE,
                        "__Host-nekos=; Secure; HttpOnly; SameSite=Strict; Path=/; Max-Age=0",
                    )],
                    Json(json!({})),
                )
                    .into_response()
            }
            Action::State => {
                let active = match &self.busy {
                    Some(Busy::Active(a)) => Some(json!({
                        "id": a.id,
                        "phase": a.phase,
                        "seconds": a.start.elapsed().as_secs(),
                        "cancel": matches!(a.interrupt, TurnInterrupt::Ready(_))
                    })),
                    _ => None,
                };
                Json(json!({
                    "version": self.published.version,
                    "session": self.published.info,
                    "last": self.last,
                    "active": active
                }))
                .into_response()
            }
            Action::Events => {
                let events =
                    tokio_stream::wrappers::WatchStream::from_changes(self.updates.subscribe())
                        .map(|kind| Ok::<_, Infallible>(sse::Event::default().data(kind)));
                Sse::new(events)
                    .keep_alive(sse::KeepAlive::default())
                    .into_response()
            }
            Action::History(end, v) if v == self.published.version => self.published.page(end),
            Action::Export(v) if v == self.published.version => self.published.download(),
            Action::Help(text) => Json(json!({"text": text})).into_response(),
            Action::Cancel(id) => {
                if self
                    .active_mut()
                    .filter(|a| a.id == id)
                    .is_some_and(|a| a.interrupt.request_cancel())
                {
                    self.updates.send_replace("cancelling");
                    Json(json!({})).into_response()
                } else {
                    stale()
                }
            }
            Action::Execute { id, .. } if self.seen.contains(&id) => {
                Json(json!({"duplicate": true})).into_response()
            }
            Action::Execute {
                version,
                id,
                command,
                mode,
            } if version == self.published.version => {
                if self.busy.is_some() {
                    error(Code::CONFLICT, "正在执行，请等待完成")
                } else {
                    return Some(Job {
                        id,
                        command,
                        mode,
                        reply,
                    });
                }
            }
            _ => stale(),
        };
        let _ = reply.send(response);
        None
    }
}

impl Service {
    pub(super) async fn run<
        W: StructuredClient + 'static,
        C: StructuredClient + 'static,
        P: StructuredClient + 'static,
    >(
        self,
        runtime: &Arc<Orchestrator<W, C, P>>,
        executor: &mut Executor<'_, W, C, P>,
        workers: &mut FuturesUnordered<PrewarmWorker>,
    ) -> Result<std::process::ExitCode> {
        let mut controller = Controller {
            access: invite(&self.host),
            host: self.host.clone(),
            attempts: vec![],
            seen: HashSet::new(),
            updates: watch::channel("sync").0,
            busy: None,
            published: view::Published::read(executor).await?,
            last: json!({"notice": executor.initial_warning.take()}),
        };
        let (tx, mut rx) = mpsc::channel(32);
        let server = self.listen(tx);
        tokio::pin!(server);
        let mut ctrl_c_enabled = true;
        loop {
            if executor.current_session_id().is_some() {
                super::prewarm(runtime, executor, workers).await;
            }
            let Job {
                id,
                command,
                mode,
                reply,
            } = loop {
                tokio::select! {
                    res = &mut server => { res?; anyhow::bail!("监听已停止") }
                    signal = tokio::signal::ctrl_c(), if ctrl_c_enabled => {
                        match signal {
                            Ok(()) => return Ok(std::process::ExitCode::SUCCESS),
                            Err(error) => {
                                tracing::warn!(%error, "Ctrl+C 监听不可用");
                                ctrl_c_enabled = false;
                            }
                        }
                    }
                    Some(result) = workers.next() => super::report_worker(result),
                    Some(m) = rx.recv() => if let Some(job) = controller.receive(m) { break job }
                }
            };
            let (mutating, generate) = match mode {
                ExecutionMode::ReadOnly => (false, false),
                ExecutionMode::Mutating { generates } => (true, generates),
            };
            let previous = executor.foreground().cloned();
            let (cancel, stop) = oneshot::channel();
            let response = if mutating {
                controller.seen.insert(id);
                let _ = reply.send(
                    (
                        Code::ACCEPTED,
                        Json(
                            json!({"accepted": id, "options": matches!(command, Command::Options(_))}),
                        ),
                    )
                        .into_response(),
                );
                controller.busy = Some(Busy::Active(Active {
                    id,
                    start: Instant::now(),
                    phase: "处理中".into(),
                    interrupt: if generate {
                        TurnInterrupt::Ready(cancel)
                    } else {
                        TurnInterrupt::Unavailable
                    },
                }));
                controller.updates.send_replace("start");
                None
            } else {
                controller.busy = Some(Busy::ReadOnly);
                Some(reply)
            };
            let (progress, mut stages) = watch::channel(String::new());
            let report = |stage: TurnProgress| {
                progress.send_replace(stage.description());
            };
            let execution = {
                let mut running =
                    Box::pin(executor.execute_with(command, &report, generate.then_some(stop)));
                loop {
                    tokio::select! {
                        result = &mut running => break result,
                        res = &mut server => { res?; anyhow::bail!("监听已停止") }
                        signal = tokio::signal::ctrl_c(), if ctrl_c_enabled => {
                            match signal {
                                Ok(()) => {
                                    let updates = &controller.updates;
                                    let force_exit = match controller.busy.as_mut() {
                                        Some(Busy::Active(active)) => active.interrupt.ctrl_c(|| {
                                            super::terminal::Terminal::print_cancelling();
                                            updates.send_replace("cancelling");
                                        }),
                                        _ => false,
                                    };
                                    if force_exit {
                                        std::process::exit(130);
                                    }
                                }
                                Err(error) => {
                                    tracing::warn!(%error, "Ctrl+C 监听不可用");
                                    ctrl_c_enabled = false;
                                }
                            }
                        }
                        Ok(()) = stages.changed() => {
                            if let Some(active) = controller.active_mut() {
                                active.phase.clone_from(&stages.borrow_and_update());
                                controller.updates.send_replace("progress");
                            }
                        }
                        Some(m) = rx.recv() => { controller.receive(m); }
                        Some(result) = workers.next() => super::report_worker(result),
                    }
                }
            };
            if executor.current_session_id() != previous.as_ref().map(|o| o.session_id()) {
                while let Some(result) = workers.next().await {
                    super::report_worker(result);
                }
                runtime.wait_for_cleanup().await;
            }
            controller.busy = None;
            let result = view::output(&execution)?;
            let status = if execution.failure.is_some()
                || execution
                    .events
                    .iter()
                    .any(|e| matches!(e, Event::SceneMissing(_) | Event::PlayerRequired))
            {
                "failed"
            } else if execution
                .events
                .iter()
                .any(|e| matches!(e, Event::TurnCancelled))
            {
                "cancelled"
            } else {
                "completed"
            };
            if let Some(reply) = response {
                let _ = reply.send(Json(result).into_response());
            } else {
                controller.published = view::Published::read(executor).await?;
                controller.last = json!({"id": id, "status": status, "notice": result["notice"]});
                controller.updates.send_replace(status);
            }
        }
    }
}

#[cfg(test)]
mod tests {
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
}
