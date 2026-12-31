//! Only this module accepts wire inputs. File and process commands never cross it.
use crate::session::command::{Command, SessionSceneSource};
use axum::{
    Json,
    body::Bytes,
    http::{HeaderMap, Method, StatusCode, Uri, Version, header},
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
    pub version: Version,
    pub uri: Uri,
    pub headers: HeaderMap,
    pub body: Bytes,
}

pub(super) enum Action {
    IdleModel {
        id: String,
        accepts_gzip: bool,
    },
    IdleArchive(String),
    IdleDriver(String),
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
    IdleModel {
        id: String,
        accepts_gzip: bool,
    },
    IdleArchive(String),
    IdleDriver(String),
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
            UncheckedAction::IdleArchive(id) => Action::IdleArchive(id),
            UncheckedAction::IdleModel { id, accepts_gzip } => {
                Action::IdleModel { id, accepts_gzip }
            }
            UncheckedAction::IdleDriver(id) => Action::IdleDriver(id),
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

fn parse_qvalue(raw: &str) -> Option<f64> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let (whole, frac) = match trimmed.split_once('.') {
        Some((w, f)) => (w, Some(f)),
        None => (trimmed, None),
    };
    match whole {
        "0" => {
            if let Some(f) = frac
                && (f.len() > 3 || !f.bytes().all(|b| b.is_ascii_digit()))
            {
                return None;
            }
        }
        "1" => {
            if let Some(f) = frac
                && (f.len() > 3 || !f.bytes().all(|b| b == b'0'))
            {
                return None;
            }
        }
        _ => return None,
    }
    trimmed.parse::<f64>().ok()
}

fn accepts_gzip(headers: &HeaderMap) -> bool {
    let mut explicit_gzip: Option<bool> = None;
    let mut wildcard: Option<bool> = None;
    for value in headers.get_all(header::ACCEPT_ENCODING) {
        let Ok(text) = value.to_str() else {
            continue;
        };
        for item in text.split(',') {
            let mut parts = item.split(';');
            let coding = parts.next().map_or("", str::trim);
            let is_gzip =
                coding.eq_ignore_ascii_case("gzip") || coding.eq_ignore_ascii_case("x-gzip");
            let is_wildcard = coding == "*";
            if !is_gzip && !is_wildcard {
                continue;
            }
            let mut q = 1.0_f64;
            let mut valid = true;
            let mut saw_q = false;
            for param in parts {
                let Some((k, v)) = param.split_once('=') else {
                    valid = false;
                    break;
                };
                if k.trim().eq_ignore_ascii_case("q") {
                    if saw_q {
                        valid = false;
                        break;
                    }
                    saw_q = true;
                    let Some(parsed) = parse_qvalue(v) else {
                        valid = false;
                        break;
                    };
                    q = parsed;
                } else {
                    valid = false;
                    break;
                }
            }
            if !valid {
                continue;
            }
            let allowed = q > 0.0;
            if is_gzip {
                explicit_gzip = Some(explicit_gzip.map_or(allowed, |prev| prev && allowed));
            } else if is_wildcard {
                wildcard = Some(wildcard.map_or(allowed, |prev| prev && allowed));
            }
        }
    }
    explicit_gzip.or(wildcard).unwrap_or(false)
}

// Hyper exposes HTTP/2 :authority on the URI. A regular Host header
// cannot override it, even for requests for public assets.
pub(super) fn targets_host(version: Version, uri: &Uri, headers: &HeaderMap, host: &str) -> bool {
    let mut values = headers.get_all(header::HOST).iter();
    let supplied = values.next();
    if values.next().is_some() || supplied.is_some_and(|value| value != host) {
        return false;
    }
    match version {
        Version::HTTP_2 => {
            uri.scheme_str() == Some("https")
                && uri
                    .authority()
                    .is_some_and(|authority| authority.as_str() == host)
        }
        Version::HTTP_10 | Version::HTTP_11 => supplied.is_some(),
        _ => false,
    }
}

pub(super) fn decode(
    wire: &WireRequest,
    host: &str,
    is_paired: impl FnOnce(Option<&str>) -> bool,
) -> Result<Request<Checked>, Response> {
    let headers = &wire.headers;
    let path = wire.uri.path();
    let invalid = || error(StatusCode::BAD_REQUEST, "无效请求");
    let single_header = |key: &str| {
        (headers.get_all(key).iter().count() == 1)
            .then(|| headers.get(key).and_then(|h| h.to_str().ok()))
            .flatten()
    };
    let expected = format!("https://{host}");
    if !targets_host(wire.version, &wire.uri, headers, host)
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
    if wire.method == Method::POST && path == "/api/pair" {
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
    let action = match (wire.method.clone(), path) {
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
        (Method::GET, path)
            if path.starts_with("/api/adv/actors/") || path.starts_with("/api/adv/idle/") =>
        {
            let (prefix, file) = path.rsplit_once('/').ok_or_else(invalid)?;
            let (id, ext) = file.split_once('.').ok_or_else(invalid)?;
            if id.is_empty() || !id.bytes().all(|b| b.is_ascii_lowercase()) {
                return Err(invalid());
            }
            match (prefix, ext) {
                ("/api/adv/actors/v1", "png") => UncheckedAction::Portrait(id.to_owned()),
                ("/api/adv/idle/v1", "psb") => UncheckedAction::IdleModel {
                    id: id.to_owned(),
                    accepts_gzip: accepts_gzip(headers),
                },
                ("/api/adv/idle/v1", "psb.gz") => UncheckedAction::IdleArchive(id.to_owned()),
                ("/api/adv/idle/v1", "js") => UncheckedAction::IdleDriver(id.to_owned()),
                _ => return Err(invalid()),
            }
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
            if input.trim().is_empty() || (review_turn.is_some() && path == "/api/debug") {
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
    .check(path == "/api/debug")
}

impl Request<Checked> {
    pub(super) fn into_action(self) -> Action {
        self.action
    }
}

#[cfg(test)]
#[path = "boundary_tests.rs"]
mod tests;
