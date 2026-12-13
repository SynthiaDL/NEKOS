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
    Pair(String),
    Logout,
    State,
    Events,
    History(usize, Uuid),
    Export(Uuid),
    Cancel(Uuid),
    Help(String),
    Execute {
        id: Uuid,
        version: Uuid,
        command: Command,
        mode: ExecutionMode,
    },
}

enum UncheckedAction {
    Pair(String),
    Logout,
    State,
    Events,
    History(usize, Uuid),
    Export(Uuid),
    Cancel(Uuid),
    Help(String),
    Execute {
        id: Uuid,
        version: Uuid,
        command: Command,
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
            UncheckedAction::State => Action::State,
            UncheckedAction::Events => Action::Events,
            UncheckedAction::History(end, version) => Action::History(end, version),
            UncheckedAction::Export(version) => Action::Export(version),
            UncheckedAction::Cancel(id) => Action::Cancel(id),
            UncheckedAction::Help(text) => Action::Help(text),
            UncheckedAction::Execute {
                id,
                version,
                command,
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
        return Err(error(StatusCode::UNAUTHORIZED, "请扫描电脑上的二维码配对"));
    }
    let action = match (wire.method.clone(), wire.path.as_str()) {
        (Method::POST, "/api/logout") => UncheckedAction::Logout,
        (Method::GET, "/api/state") => UncheckedAction::State,
        (Method::GET, "/api/events") => UncheckedAction::Events,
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
            let Submission { id, version, input } =
                serde_json::from_slice(&wire.body).map_err(|_| invalid())?;
            if input.trim().is_empty() {
                return Err(invalid());
            }
            match Command::parse(input.trim()) {
                Ok(command) => UncheckedAction::Execute {
                    id,
                    version,
                    command,
                },
                Err(feedback) if !feedback.use_stderr() => {
                    UncheckedAction::Help(feedback.to_string())
                }
                Err(feedback) => return Err(error(StatusCode::BAD_REQUEST, &feedback.to_string())),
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
mod tests {
    use super::*;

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
    fn phone_permissions_and_modes_are_checked_after_cli_parsing() {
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
}
