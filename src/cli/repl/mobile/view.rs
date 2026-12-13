use super::super::command::{DramaAction, PlanningAction};
use super::super::{
    files,
    result::{Event, Execution},
    terminal,
};
use super::{
    Arc, Code, Executor, IntoResponse, Json, Response, Result, StructuredClient, Uuid, Value,
    error, header, json,
};
use nekos::components::context::StoryContext;

pub(super) struct Published {
    pub version: Uuid,
    pub info: Value,
    story: Option<Arc<StoryContext>>,
}
impl Published {
    pub(super) fn empty() -> Self {
        Self {
            version: Uuid::now_v7(),
            info: Value::Null,
            story: None,
        }
    }

    pub async fn read<
        W: StructuredClient + 'static,
        C: StructuredClient + 'static,
        P: StructuredClient + 'static,
    >(
        executor: &Executor<'_, W, C, P>,
    ) -> Result<Self> {
        let Some(id) = executor.current_session_id() else {
            return Ok(Self::empty());
        };
        let version = Uuid::now_v7();
        let story = executor.context().await?;
        let echo = executor.session_echo(id).await?;
        let info = json!({"id":id,"scene":echo.scene_title.or(echo.scene_id),"player":echo.player_character,"count":echo.turn_count,"time":echo.world_time,"options":echo.options.as_ref().map(|o|&o.options)});
        Ok(Self {
            version,
            info,
            story: Some(story),
        })
    }

    #[cfg(test)]
    fn from_story(story: Option<Arc<StoryContext>>) -> Self {
        Self {
            version: Uuid::now_v7(),
            info: Value::Null,
            story,
        }
    }
    pub fn page(&self, end: usize) -> Response {
        let Some(story) = &self.story else {
            return super::stale();
        };
        let start = end.saturating_sub(15);
        let Some(rows) = story.transcript.get(start..end) else {
            return super::stale();
        };
        let turns: Vec<_> = rows
            .iter()
            .map(|row| {
                json!({
                    "turn":row.turn.turn_sequence, "input":row.turn.user_input,
                    "time":row.turn.end_time, "body":row.narrative
                })
            })
            .collect();
        Json(json!({"before":start,"opening":(start==0).then_some(&story.scene_context),"turns":turns})).into_response()
    }
    pub fn download(&self) -> Response {
        let Some(story) = &self.story else {
            return super::stale();
        };
        match files::export_markdown(&story.session.id, &story.transcript) {
            Ok(data) => (
                [
                    (header::CONTENT_TYPE, "text/markdown; charset=utf-8"),
                    (header::CONTENT_DISPOSITION, "attachment; filename=nekos.md"),
                ],
                data,
            )
                .into_response(),
            Err(_) => error(Code::INTERNAL_SERVER_ERROR, "导出失败"),
        }
    }
}
pub(super) fn output(execution: &Execution) -> Result<Value> {
    let mut out = vec![];
    let mut err = vec![];
    let mut data = json!({});
    let mut render = true;
    let mut notice: Option<String> = None;
    for event in &execution.events {
        match event {
            Event::DebugOptions { json: true, .. }
            | Event::Drama {
                view: Some(DramaAction::Json),
                ..
            }
            | Event::Planning {
                action: Some(PlanningAction::Json),
                ..
            }
            | Event::Attempt {
                show_input: true, ..
            } => data["raw"] = json!(true),
            Event::Scenes(files) => {
                data["scenes"] = json!(
                    files
                        .iter()
                        .map(|(_, s)| json!({"id":s.id(),"title":s.title()}))
                        .collect::<Vec<_>>()
                );
                render = false;
            }
            Event::Sessions(rows) => {
                data["saves"] = json!(
                    rows.iter()
                        .map(|r| json!({
                            "id":r.session.id, "scene":r.session.scene_id, "player":r.session.player_character,
                            "count":r.turn_count, "time":r.time
                        }))
                        .collect::<Vec<_>>()
                );
                render = false;
            }
            Event::OptionPrefill { input, .. } => {
                data["prefill"] = json!(input);
                render = false;
            }
            Event::TurnCancelled => {
                notice = Some("已取消生成".into());
                render = false;
            }
            Event::SceneMissing(id) => {
                notice = Some(format!("未找到场景 {id}"));
                render = false;
            }
            Event::PlayerRequired => {
                notice = Some("请在电脑上设置默认角色".into());
                render = false;
            }
            _ => {}
        }
    }
    if render || execution.failure.is_some() {
        terminal::render(execution, &mut out, &mut err)?;
        data["text"] = json!(String::from_utf8(out)?);
        if !err.is_empty() {
            notice = Some(String::from_utf8(err)?);
        }
    }
    if let Some(message) = notice {
        data["notice"] = json!(message);
    }
    Ok(data)
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::to_bytes;
    use nekos::components::context::TranscriptTurn;
    use nekos_contracts::persistence::{ArchivedTurn, Session};

    fn empty_execution(events: Vec<Event>) -> Execution {
        Execution {
            events,
            quit: false,
            failure: None,
        }
    }

    #[test]
    fn mobile_notices_are_not_overwritten_by_terminal_render() {
        let cancelled = output(&empty_execution(vec![Event::TurnCancelled])).unwrap();
        assert_eq!(cancelled["notice"], json!("已取消生成"));
        assert!(cancelled.get("text").is_none());

        let missing = output(&empty_execution(vec![Event::SceneMissing("ghost".into())])).unwrap();
        let notice = missing["notice"].as_str().unwrap();
        assert!(notice.contains("ghost"), "{notice}");
        assert!(!notice.contains("--file"), "{notice}");

        let player = output(&empty_execution(vec![Event::PlayerRequired])).unwrap();
        assert_eq!(player["notice"], json!("请在电脑上设置默认角色"));
    }

    #[tokio::test]
    async fn published_page_handles_bounds_and_opening() {
        let mut transcript = Vec::new();
        for seq in 1..=16u64 {
            transcript.push(TranscriptTurn {
                turn: ArchivedTurn {
                    id: format!("t-{seq}"),
                    session_id: "s-1".into(),
                    parent_turn_id: (seq > 1).then(|| format!("t-{}", seq - 1)),
                    request_id: format!("req-{seq}"),
                    turn_sequence: seq,
                    user_input: format!("in-{seq}"),
                    end_time: "2026-01-01T00:00:00Z".into(),
                },
                narrative: format!("body-{seq}"),
            });
        }
        let story = Arc::new(StoryContext {
            session: Session {
                id: "s-1".into(),
                scene_id: None,
                player_character: "嘉祥".into(),
                last_turn_id: Some("t-16".into()),
                context_revision: 0,
                fork_origin: None,
            },
            scene_context: "开场前情".into(),
            current_time: "2026-01-01T00:00:00Z".into(),
            transcript,
        });
        let published = Published::from_story(Some(story));

        assert_eq!(published.page(17).status(), Code::CONFLICT);

        let latest = published.page(16);
        assert_eq!(latest.status(), Code::OK);
        let latest_json: Value =
            serde_json::from_slice(&to_bytes(latest.into_body(), 65536).await.unwrap()).unwrap();
        assert_eq!(latest_json["before"], json!(1));
        assert!(latest_json["opening"].is_null());
        assert_eq!(latest_json["turns"].as_array().unwrap().len(), 15);

        let first = published.page(1);
        assert_eq!(first.status(), Code::OK);
        let first_json: Value =
            serde_json::from_slice(&to_bytes(first.into_body(), 65536).await.unwrap()).unwrap();
        assert_eq!(first_json["before"], json!(0));
        assert_eq!(first_json["opening"], json!("开场前情"));
        assert_eq!(first_json["turns"].as_array().unwrap().len(), 1);
    }
}
