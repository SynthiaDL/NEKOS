//! Only this module accepts wire inputs. File and process commands never cross it.
use super::super::command::{Command, SessionSceneSource};
use axum::{
    Json,
    body::Bytes,
    http::{HeaderMap, Method, StatusCode, header},
    response::{IntoResponse, Response},
};
use nekos_contracts::state::Unchecked;
use serde::Deserialize;
use serde_json::json;
use uuid::Uuid;

pub(super) struct Checked;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ExecutionMode {
    ReadOnly,
    Mutating { generates: bool },
}

pub(super) struct WireRequest {
    pub method: Method,
    pub path: String,
    pub headers: HeaderMap,
    pub body: Bytes,
}

pub(super) enum Action {
    Portrait(String),
    Pair(String),
    Logout,
    State(Option<Uuid>),
    Events,
    History(usize, Uuid),
    Image(Uuid),
    Export(Uuid),
    Cancel(Uuid),
    Help,
    Execute {
        id: Uuid,
        version: Uuid,
        command: Command,
        mode: ExecutionMode,
        review_turn: Option<usize>,
    },
}

enum UncheckedAction {
    Portrait(String),
    Pair(String),
    Logout,
    State(Option<Uuid>),
    Events,
    History(usize, Uuid),
    Image(Uuid),
    Export(Uuid),
    Cancel(Uuid),
    Help,
    Execute {
        id: Uuid,
        version: Uuid,
        command: Command,
        review_turn: Option<usize>,
    },
}

pub(super) struct Request<S, A = Action> {
    action: A,
    state: std::marker::PhantomData<S>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Submission {
    id: Uuid,
    version: Uuid,
    input: String,
    #[serde(rename = "reviewTurn")]
    review_turn: Option<usize>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Pair {
    token: String,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Cancel {
    id: Uuid,
}

pub(super) fn error(status: StatusCode, message: &str) -> Response {
    (status, Json(json!({"error":message}))).into_response()
}

fn classify(command: &Command, debug: bool) -> Option<ExecutionMode> {
    match command {
        Command::Quit
        | Command::Export { .. }
        | Command::SessionNew(Some(SessionSceneSource::File(_))) => None,
        Command::DebugState
        | Command::DebugContext
        | Command::DebugConfig
        | Command::DebugLanes
        | Command::DebugAdv { .. }
        | Command::DebugOptions { .. }
        | Command::DebugPlanning(_)
        | Command::DebugDrama(_)
        | Command::DebugHistory { .. }
        | Command::DebugAttempts { .. }
        | Command::DebugAttempt { .. } => Some(ExecutionMode::ReadOnly),
        Command::SceneList
        | Command::SessionList
        | Command::PlayerShow
        | Command::Choose { edit: true, .. } => (!debug).then_some(ExecutionMode::ReadOnly),
        Command::SessionNew(None | Some(SessionSceneSource::Id(_)))
        | Command::SessionLoad(_)
        | Command::PlayerSet(_)
        | Command::AdvRetry(_)
        | Command::Fork { .. } => (!debug).then_some(ExecutionMode::Mutating { generates: false }),
        Command::Turn(_)
        | Command::Continue
        | Command::Options(_)
        | Command::Choose { edit: false, .. }
        | Command::Retry => (!debug).then_some(ExecutionMode::Mutating { generates: true }),
    }
}

impl Request<Unchecked, UncheckedAction> {
    fn check(self, debug: bool) -> Result<Request<Checked>, Response> {
        let action = match self.action {
            UncheckedAction::Pair(token) => Action::Pair(token),
            UncheckedAction::Logout => Action::Logout,
            UncheckedAction::State(id) => Action::State(id),
            UncheckedAction::Events => Action::Events,
            UncheckedAction::Image(id) => Action::Image(id),
            UncheckedAction::Portrait(id) => Action::Portrait(id),
            UncheckedAction::History(end, version) => Action::History(end, version),
            UncheckedAction::Export(version) => Action::Export(version),
            UncheckedAction::Cancel(id) => Action::Cancel(id),
            UncheckedAction::Help => Action::Help,
            UncheckedAction::Execute {
                id,
                version,
                command,
                review_turn,
            } => {
                let Some(mode) = classify(&command, debug) else {
                    return Err(error(
                        StatusCode::FORBIDDEN,
                        "此操作不支持远程执行。导出请使用下载按钮。",
                    ));
                };
                Action::Execute {
                    id,
                    version,
                    command,
                    mode,
                    review_turn,
                }
            }
        };
        Ok(Request {
            action,
            state: std::marker::PhantomData,
        })
    }
}

fn extract_cookie(headers: &HeaderMap) -> Option<&str> {
    let mut cookies = headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|s| s.split(';'))
        .filter_map(|part| part.trim().strip_prefix("__Host-nekos="));
    match (cookies.next(), cookies.next()) {
        (Some(value), None) => Some(value),
        _ => None,
    }
}

pub(super) fn decode(
    wire: &WireRequest,
    host: &str,
    is_paired: impl FnOnce(Option<&str>) -> bool,
) -> Result<Request<Checked>, Response> {
    let headers = &wire.headers;
    let invalid = || error(StatusCode::BAD_REQUEST, "无效请求");
    let single_header = |key: &str| {
        (headers.get_all(key).iter().count() == 1)
            .then(|| headers.get(key).and_then(|h| h.to_str().ok()))
            .flatten()
    };
    let expected = format!("https://{host}");
    if single_header("host") != Some(host)
        || headers.get_all("origin").iter().count() > 1
        || headers.contains_key("origin") && single_header("origin") != Some(expected.as_str())
        || headers.get_all("sec-fetch-site").iter().count() > 1
        || headers.contains_key("sec-fetch-site")
            && single_header("sec-fetch-site") != Some("same-origin")
        || (wire.method == Method::POST
            && (single_header("origin") != Some(expected.as_str())
                || single_header("content-type") != Some("application/json")))
    {
        return Err(error(StatusCode::FORBIDDEN, "仅接受同源请求"));
    }
    if wire.method == Method::POST && wire.path == "/api/pair" {
        let pair = serde_json::from_slice::<Pair>(&wire.body).map_err(|_| invalid())?;
        return Request::<Unchecked, UncheckedAction> {
            action: UncheckedAction::Pair(pair.token),
            state: std::marker::PhantomData,
        }
        .check(false);
    }
    if !is_paired(extract_cookie(headers)) {
        return Err(error(
            StatusCode::UNAUTHORIZED,
            "请打开终端中的配对链接或扫描二维码",
        ));
    }
    let action = match (wire.method.clone(), wire.path.as_str()) {
        (Method::POST, "/api/logout") => UncheckedAction::Logout,
        (Method::GET, "/api/state") => {
            let id = if headers.contains_key("x-request") {
                Some(
                    single_header("x-request")
                        .and_then(|v| v.parse().ok())
                        .ok_or_else(invalid)?,
                )
            } else {
                None
            };
            UncheckedAction::State(id)
        }
        (Method::GET, "/api/events") => UncheckedAction::Events,
        (Method::GET, path) if path.starts_with("/api/adv/actors/") => {
            let id = path
                .strip_prefix("/api/adv/actors/v1-internal/")
                .and_then(|file| file.strip_suffix(".png"))
                .filter(|id| !id.is_empty() && id.bytes().all(|b| b.is_ascii_lowercase()))
                .ok_or_else(invalid)?;
            UncheckedAction::Portrait(id.to_owned())
        }
        (Method::GET, path) if path.starts_with("/api/adv/") => {
            let id = path
                .strip_prefix("/api/adv/")
                .and_then(|s| Uuid::parse_str(s).ok())
                .ok_or_else(invalid)?;
            UncheckedAction::Image(id)
        }
        (Method::GET, "/api/history") => UncheckedAction::History(
            single_header("x-before")
                .and_then(|v| v.parse().ok())
                .ok_or_else(invalid)?,
            single_header("x-version")
                .and_then(|v| v.parse().ok())
                .ok_or_else(invalid)?,
        ),
        (Method::GET, "/api/export") => UncheckedAction::Export(
            single_header("x-version")
                .and_then(|v| v.parse().ok())
                .ok_or_else(invalid)?,
        ),
        (Method::POST, "/api/cancel") => UncheckedAction::Cancel(
            serde_json::from_slice::<Cancel>(&wire.body)
                .map_err(|_| invalid())?
                .id,
        ),
        (Method::POST, "/api/command" | "/api/debug") => {
            let Submission {
                id,
                version,
                input,
                review_turn,
            } = serde_json::from_slice(&wire.body).map_err(|_| invalid())?;
            if input.trim().is_empty() || (review_turn.is_some() && wire.path == "/api/debug") {
                return Err(invalid());
            }
            match Command::parse(input.trim()) {
                Ok(command) => UncheckedAction::Execute {
                    id,
                    version,
                    command,
                    review_turn,
                },
                Err(feedback) if !feedback.use_stderr() => UncheckedAction::Help,
                Err(_) => {
                    return Err(error(
                        StatusCode::BAD_REQUEST,
                        "命令或参数有误。输入 :help 查看网页用法。台词以英文冒号开头时，请连写两个冒号。",
                    ));
                }
            }
        }
        _ => return Err(error(StatusCode::NOT_FOUND, "接口不存在")),
    };
    Request::<Unchecked, UncheckedAction> {
        action,
        state: std::marker::PhantomData,
    }
    .check(wire.path == "/api/debug")
}

impl Request<Checked> {
    pub(super) fn into_action(self) -> Action {
        self.action
    }
}

#[cfg(test)]
#[path = "boundary_tests.rs"]
mod tests;
