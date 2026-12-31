mod boundary;
mod transport;
mod view;

pub(crate) use transport::Bind;

use crate::session::{
    TurnInterrupt, command::Command, execute::Executor, prewarm, print_cancelling, report_worker,
    result::Event,
};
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
    collections::HashMap,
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

pub(crate) struct Service {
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
    let _ = writeln!(
        std::io::stderr(),
        "请用浏览器打开下方链接或扫描二维码配对（请勿分享）\n{qr}\n{url}"
    );
    Access::Waiting(token)
}
#[derive(Clone, Copy, strum::IntoStaticStr)]
#[strum(serialize_all = "lowercase")]
enum Receipt {
    Active,
    Completed { retry_of: Option<Uuid> },
    Failed,
    Cancelled,
}

struct Controller {
    host: String,
    access: Access,
    attempts: Vec<Instant>,
    receipts: HashMap<Uuid, Receipt>,
    roster: Vec<String>,
    updates: watch::Sender<&'static str>,
    busy: Option<Busy>,
    published: view::Published,
    image_scope: tokio_util::sync::CancellationToken,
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
                    error(Code::FORBIDDEN, "配对链接已失效或已有浏览器配对")
                }
            }
            Action::Logout => {
                self.image_scope.cancel();
                self.image_scope = tokio_util::sync::CancellationToken::new();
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
            Action::State(request_id) => {
                let receipt = request_id.and_then(|id| {
                    let receipt = *self.receipts.get(&id)?;
                    let status: &'static str = receipt.into();
                    Some(match receipt {
                        Receipt::Completed {
                            retry_of: Some(origin),
                        } => {
                            json!({"id": id, "status": status, "retryOf": origin})
                        }
                        _ => json!({"id": id, "status": status}),
                    })
                });
                let active = match &self.busy {
                    Some(Busy::Active(a)) => Some(json!({
                        "id": a.id,
                        "phase": a.phase,
                        "seconds": a.start.elapsed().as_secs(),
                        "cancel": matches!(a.interrupt, TurnInterrupt::Ready(_)),
                        "cancelling": matches!(a.interrupt, TurnInterrupt::Cancelling { .. })
                    })),
                    _ => None,
                };
                Json(json!({
                    "version": self.published.version,
                    "session": self.published.info,
                    "readyBackgrounds": self.published.ready_backgrounds(),
                    "pendingBackgrounds": self.published.pending_backgrounds(),
                    "last": self.last,
                    "active": active,
                    "receipt": receipt,
                    "retry": self.published.retry,
                    "roster": self.roster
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
            Action::IdleModel { id, accepts_gzip } => self
                .published
                .idle_asset(&id, view::IdleAsset::Model { accepts_gzip }),
            Action::IdleArchive(id) => self.published.idle_asset(&id, view::IdleAsset::Archive),
            Action::IdleDriver(id) => self.published.idle_asset(&id, view::IdleAsset::Driver),
            Action::Portrait(id) => match self.published.portrait(&id) {
                Some(bytes) => {
                    ([(header::CONTENT_TYPE, "image/png")], bytes.to_vec()).into_response()
                }
                None => Code::NOT_FOUND.into_response(),
            },
            Action::Image(id) => {
                if let Some(read) = self.published.image(id) {
                    let revoked = self.image_scope.clone();
                    let mut reply = reply;
                    tokio::spawn(async move {
                        let response = tokio::select! {
                            biased;
                            () = revoked.cancelled() => Code::FORBIDDEN.into_response(),
                            () = reply.closed() => return,
                            result = read => match result {
                                Ok(Some(bytes)) => ([(header::CONTENT_TYPE,"image/png")],bytes).into_response(),
                                _ => Code::NOT_FOUND.into_response(),
                            },
                        };
                        let _ = reply.send(response);
                    });
                    return None;
                }
                Code::NOT_FOUND.into_response()
            }
            Action::History(end, v) if v == self.published.version => self.published.page(end),
            Action::Export(v) if v == self.published.version => self.published.download(),
            Action::Help => Json(json!({"help": view::HELP})).into_response(),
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
            Action::Execute { id, .. } if self.receipts.contains_key(&id) => {
                Json(json!({"duplicate": true})).into_response()
            }
            Action::Execute {
                version,
                id,
                command,
                mode,
                review_turn,
            } if version == self.published.version => {
                if self.busy.is_some() {
                    error(Code::CONFLICT, "正在执行，请等待完成")
                } else if let Some(response) = self.published.review_response(&command, review_turn)
                {
                    response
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
    pub(crate) async fn run<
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
            receipts: HashMap::new(),
            roster: executor.player_choices(),
            updates: watch::channel("sync").0,
            busy: None,
            published: view::Published::read(executor, None).await?,
            image_scope: tokio_util::sync::CancellationToken::new(),
            last: json!({"notice": executor.initial_warning.take().map(|_| view::BUSY_SAVE)}),
        };
        let (tx, mut rx) = mpsc::channel(32);
        let idle = runtime.portraits().and_then(|p| p.idle_bottom());
        let server = self.listen(tx, runtime.catalog().clone(), idle);
        tokio::pin!(server);
        let mut ctrl_c_enabled = true;
        loop {
            if executor.current_session_id().is_some() {
                prewarm(runtime, executor, workers).await;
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
                    Some(result) = workers.next() => report_worker(result),
                    () = controller.published.wait_for_images() => {
                        controller.updates.send_replace("images");
                    }
                    Some(m) = rx.recv() => if let Some(job) = controller.receive(m) { break job }
                }
            };
            let (mutating, generate) = match mode {
                ExecutionMode::ReadOnly => (false, false),
                ExecutionMode::Mutating { generates } => (true, generates),
            };
            let previous = executor.foreground().cloned();
            let retry_of = controller.published.retry_origin(&command);
            let failure_hint = view::failure_hint(&command);
            let (cancel, stop) = oneshot::channel();
            let response = if mutating {
                controller.receipts.insert(id, Receipt::Active);
                let options = controller.published.requests_options(&command);
                let input = controller.published.player_input(&command);
                let _ = reply.send(
                    (
                        Code::ACCEPTED,
                        Json(json!({"accepted": id, "options": options, "playerInput": input})),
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
                                            print_cancelling();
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
                        () = controller.published.wait_for_images() => {
                            controller.updates.send_replace("images");
                        }
                        Some(result) = workers.next() => report_worker(result),
                    }
                }
            };
            if executor.current_session_id() != previous.as_ref().map(|o| o.session_id()) {
                while let Some(result) = workers.next().await {
                    report_worker(result);
                }
                runtime.wait_for_cleanup().await;
            }
            controller.busy = None;
            let result = if let Some(failure) = &execution.failure {
                let notice = view::failure_notice(failure, failure_hint);
                if let Some(reply) = response {
                    let _ = reply.send(error(Code::BAD_REQUEST, notice));
                    continue;
                }
                json!({"notice": notice})
            } else {
                view::output(&execution)?
            };
            if let Some(reply) = response {
                let _ = reply.send(Json(result).into_response());
            } else {
                let outcome = if execution.failure.is_some()
                    || execution
                        .events
                        .iter()
                        .any(|e| matches!(e, Event::SceneMissing(_) | Event::PlayerRequired))
                {
                    Receipt::Failed
                } else if execution
                    .events
                    .iter()
                    .any(|e| matches!(e, Event::TurnCancelled))
                {
                    Receipt::Cancelled
                } else {
                    Receipt::Completed { retry_of }
                };
                controller.receipts.insert(id, outcome);
                let status: &'static str = outcome.into();
                if executor.current_session_id() != previous.as_ref().map(|s| s.session_id()) {
                    controller.image_scope.cancel();
                    controller.image_scope = tokio_util::sync::CancellationToken::new();
                }
                controller.published =
                    view::Published::read(executor, Some((&controller.published, id))).await?;
                controller.last = json!({"id": id, "status": status, "notice": result["notice"]});
                controller.updates.send_replace(status);
            }
        }
    }
}

#[cfg(test)]
mod tests;
