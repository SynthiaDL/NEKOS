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
    adv: Arc<nekos::components::adv::Timeline>,
    images: Option<nekos::orchestrator::ImageAccess>,
}
impl Published {
    pub(super) fn empty() -> Self {
        Self {
            version: Uuid::now_v7(),
            info: Value::Null,
            story: None,
            adv: Arc::default(),
            images: None,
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
        let snapshot = executor.snapshot(id).await?;
        let echo = executor.session_echo(id).await?;
        let info = json!({"id":id,"scene":echo.scene_title.or(echo.scene_id),"player":echo.player_character,"count":echo.turn_count,"time":echo.world_time,"options":echo.options.as_ref().map(|o|&o.options)});
        Ok(Self {
            version,
            info,
            story: Some(snapshot.story),
            adv: snapshot.adv,
            images: Some(executor.image_access()),
        })
    }

    pub fn image(&self, id: Uuid) -> Option<nekos::orchestrator::ImageAccess> {
        self.images.clone().filter(|_| self.adv.permits(id))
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
                    "time":row.turn.end_time, "body":row.narrative,
                    "backgrounds":self.adv.get(&row.turn.id).and_then(nekos::components::adv::CheckedTrack::backgrounds)
                })
            })
            .collect();
        let opening_background = if start == 0 {
            nekos::components::adv::opening_background(story.session.scene_id.as_deref())
        } else {
            None
        };
        Json(json!({
            "before":start,
            "opening":(start==0).then_some(&story.scene_context),
            "openingBackground":opening_background,
            "turns":turns
        }))
        .into_response()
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
            Event::DebugAdv { json: true, .. }
            | Event::DebugOptions { json: true, .. }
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
            Event::AdvRetry => {
                notice = Some("已请求重试缺图，稍后可重播该页。".into());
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
#[path = "view_tests.rs"]
mod tests;
