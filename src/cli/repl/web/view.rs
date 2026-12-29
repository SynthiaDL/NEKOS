use super::super::command::{DramaAction, PlanningAction};
use super::super::{
    execute::RetryableAction,
    files,
    result::{Event, Execution, Failure},
    selector::short_id,
    terminal,
};
use super::{
    Arc, Code, Command, Executor, IntoResponse, Json, Response, Result, StructuredClient, Uuid,
    Value, error, header, json,
};
use nekos::components::{adv::CheckedTrack, context::StoryContext};
use std::io::Write as _;

#[derive(Clone, Copy)]
pub(super) enum IdleAsset {
    Model { accepts_gzip: bool },
    Archive,
    Driver,
}

#[derive(Clone)]
struct IdlePayload {
    frame_json: String,
    model: Arc<[u8]>,
    driver: Arc<[u8]>,
}

enum PortraitAssets {
    Loaded(Arc<nekos::components::adv::Portraits>),
    #[cfg(test)]
    Synthetic {
        static_actors: std::collections::BTreeMap<String, Vec<u8>>,
        idle: std::collections::BTreeMap<String, IdlePayload>,
    },
}

impl PortraitAssets {
    fn get(&self, id: &str) -> Option<&[u8]> {
        match self {
            Self::Loaded(portraits) => portraits.get(id),
            #[cfg(test)]
            Self::Synthetic { static_actors, .. } => static_actors.get(id).map(Vec::as_slice),
        }
    }

    fn idle_for_actor(&self, id: &str) -> Option<IdlePayload> {
        match self {
            Self::Loaded(portraits) => portraits.idle_for_actor(id).map(|idle| IdlePayload {
                frame_json: idle.frame().header_json(),
                model: idle.model(),
                driver: idle.driver(),
            }),
            #[cfg(test)]
            Self::Synthetic { idle, .. } => idle.get(id).cloned(),
        }
    }
}

pub(super) const BUSY_SAVE: &str =
    "这个存档正在另一处使用。请选择其他存档，或关闭那边的故事后再试。";

#[derive(serde::Serialize)]
pub(super) struct HelpGroup {
    title: &'static str,
    entries: &'static [HelpEntry],
}

#[derive(serde::Serialize)]
struct HelpEntry {
    command: &'static str,
    description: &'static str,
}

const fn entry(command: &'static str, description: &'static str) -> HelpEntry {
    HelpEntry {
        command,
        description,
    }
}

pub(super) const HELP: &[HelpGroup] = &[
    HelpGroup {
        title: "故事与建议",
        entries: &[
            entry(":continue", "旁观一轮，不发送草稿。"),
            entry(":options", "生成建议。可在命令后加空格和故事方向。"),
            entry(":choose 1", "直接发送第 1 条建议。"),
            entry(":choose --edit 1", "把第 1 条建议放到输入框里编辑。"),
            entry(":retry", "用原来的内容重试上次失败或取消的请求。"),
        ],
    },
    HelpGroup {
        title: "存档与角色",
        entries: &[
            entry(
                ":session list",
                "查看存档。要下载当前分支，请打开「设置」。",
            ),
            entry(
                ":session load 存档编号",
                "切换存档。请换成存档卡上的短编号。",
            ),
            entry(":scene list", "查看可用的开场。"),
            entry(":session new", "新建空白故事。可在命令后加空格和场景编号。"),
            entry(
                ":fork 3",
                "保留前 3 个回合并切换到新分支，原档不变。填 0 可回到开场。",
            ),
            entry(
                ":player",
                "查看当前主控。可在命令后加空格和角色全名来切换。",
            ),
        ],
    },
    HelpGroup {
        title: "背景与调试",
        entries: &[
            entry(
                ":adv-retry",
                "重试最新回合的缺图，可能再次计费。可在命令后指定回合数。",
            ),
            entry(
                ":debug state",
                "查看当前状态。更多只读查询见「调试」，可能含剧透。",
            ),
        ],
    },
];

#[derive(Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "lowercase")]
enum RetryKind {
    Turn,
    Options,
}

#[derive(serde::Serialize)]
pub(super) struct Retry {
    kind: RetryKind,
    input: String,
    #[serde(skip)]
    request_id: String,
    origin: Option<Uuid>,
}

impl Retry {
    fn new(action: &RetryableAction, update: Option<(&Published, Uuid)>) -> Self {
        let (kind, input, request_id) = match action {
            RetryableAction::Turn {
                input, request_id, ..
            } => (RetryKind::Turn, input.as_str(), request_id),
            RetryableAction::Options {
                hint, request_id, ..
            } => (
                RetryKind::Options,
                hint.as_deref().unwrap_or_default(),
                request_id,
            ),
        };
        // Only a new runtime request gets a new Web origin. An unrelated
        // command or another failed retry can leave the same request in place.
        let origin = update.and_then(|(previous, operation)| match &previous.retry {
            Some(retry) if retry.request_id == *request_id => retry.origin,
            _ => Some(operation),
        });
        Self {
            kind,
            input: input.to_owned(),
            request_id: request_id.clone(),
            origin,
        }
    }
}

pub(super) struct Published {
    pub version: Uuid,
    pub info: Value,
    pub retry: Option<Retry>,
    story: Option<Arc<StoryContext>>,
    choices: Option<nekos::components::options::CheckedStoredOptions>,
    opening_time: Option<String>,
    adv: Arc<nekos::components::adv::Timeline>,
    portraits: Option<PortraitAssets>,
    images: Option<nekos::orchestrator::BranchImages>,
}
impl Published {
    pub(super) fn empty(catalog: Arc<nekos::components::adv::Catalog>) -> Self {
        Self {
            version: Uuid::now_v7(),
            info: Value::Null,
            retry: None,
            story: None,
            choices: None,
            opening_time: None,
            adv: Arc::new(nekos::components::adv::Timeline::new(catalog)),
            portraits: None,
            images: None,
        }
    }

    pub async fn read<
        W: StructuredClient + 'static,
        C: StructuredClient + 'static,
        P: StructuredClient + 'static,
    >(
        executor: &Executor<'_, W, C, P>,
        update: Option<(&Self, Uuid)>,
    ) -> Result<Self> {
        let Some(id) = executor.current_session_id() else {
            return Ok(Self {
                portraits: executor.portraits().map(PortraitAssets::Loaded),
                ..Self::empty(executor.catalog())
            });
        };
        let version = Uuid::now_v7();
        let snapshot = executor.snapshot(id).await?;
        let images = executor.image_access().for_branch(&snapshot.adv).await?;
        let echo = executor.session_echo(id).await?;
        let info = json!({"id":id,"scene":echo.scene_title.or(echo.scene_id),"player":echo.player_character,"count":echo.turn_count,"time":echo.world_time,"options":echo.options.as_ref().map(|o|&o.options)});
        Ok(Self {
            version,
            info,
            retry: executor
                .retryable()
                .map(|action| Retry::new(action, update)),
            story: Some(snapshot.story),
            choices: snapshot.options,
            opening_time: snapshot.opening_time,
            adv: snapshot.adv,
            portraits: executor.portraits().map(PortraitAssets::Loaded),
            images: Some(images),
        })
    }

    pub fn retry_origin(&self, command: &Command) -> Option<Uuid> {
        match command {
            Command::Retry => self.retry.as_ref()?.origin,
            _ => None,
        }
    }

    fn retry_for(&self, kind: RetryKind) -> Option<&Retry> {
        self.retry.as_ref().filter(|retry| retry.kind == kind)
    }

    pub fn requests_options(&self, command: &Command) -> bool {
        matches!(command, Command::Options(_))
            || matches!(command, Command::Retry) && self.retry_for(RetryKind::Options).is_some()
    }

    // Only the submitting client receives the literal line in its acceptance
    // response. Do not put uncommitted input in shared status or history.
    pub fn player_input<'a>(&'a self, command: &'a Command) -> Option<&'a str> {
        let text = match command {
            Command::Turn(input) => input,
            Command::Choose { index, edit: false } => &self.choices.as_ref()?.choice(*index)?.input,
            Command::Retry => &self.retry_for(RetryKind::Turn)?.input,
            _ => return None,
        };
        (!text.trim().is_empty()).then_some(text.as_str())
    }

    // This check runs after deduplication, version and busy checks but before a job
    // or receipt exists. A confirmed request still has to pass all of those checks.
    pub fn review_response(
        &self,
        command: &Command,
        review_turn: Option<usize>,
    ) -> Option<Response> {
        let turn = review_turn?;
        let advances = match command {
            Command::Turn(_) | Command::Continue | Command::Choose { edit: false, .. } => true,
            Command::Retry => self.retry_for(RetryKind::Turn).is_some(),
            _ => false,
        };
        if !advances {
            return None;
        }
        match &self.story {
            Some(story) if turn < story.transcript.len() => {
                Some(Json(json!({"confirmTurn":true})).into_response())
            }
            Some(story) if turn == story.transcript.len() => None,
            _ => Some(super::stale()),
        }
    }

    // Pairing covers the installed pack, independently of the selected save.
    pub fn idle_asset(&self, id: &str, kind: IdleAsset) -> Response {
        let Some(assets) = self.portraits.as_ref().filter(|p| p.get(id).is_some()) else {
            return Code::NOT_FOUND.into_response();
        };
        let Some(IdlePayload {
            frame_json,
            model,
            driver,
        }) = assets.idle_for_actor(id)
        else {
            return Code::NO_CONTENT.into_response();
        };
        match kind {
            IdleAsset::Model {
                accepts_gzip: false,
            } => (Code::NOT_ACCEPTABLE, [(header::VARY, "accept-encoding")]).into_response(),
            IdleAsset::Model { accepts_gzip: true } => (
                [
                    (header::CONTENT_TYPE, "application/octet-stream"),
                    (header::CONTENT_ENCODING, "gzip"),
                    (header::VARY, "accept-encoding"),
                    (
                        header::HeaderName::from_static("x-nekos-idle-frame"),
                        frame_json.as_str(),
                    ),
                ],
                axum::body::Bytes::from_owner(model),
            )
                .into_response(),
            IdleAsset::Archive => (
                [
                    (header::CONTENT_TYPE, "application/gzip"),
                    (
                        header::HeaderName::from_static("x-nekos-idle-frame"),
                        frame_json.as_str(),
                    ),
                ],
                axum::body::Bytes::from_owner(model),
            )
                .into_response(),
            IdleAsset::Driver => (
                [(header::CONTENT_TYPE, "text/javascript; charset=utf-8")],
                axum::body::Bytes::from_owner(driver),
            )
                .into_response(),
        }
    }
    pub fn portrait(&self, id: &str) -> Option<&[u8]> {
        self.portraits.as_ref()?.get(id)
    }
    pub fn image(
        &self,
        id: Uuid,
    ) -> Option<impl Future<Output = Result<Option<Vec<u8>>>> + Send + use<>> {
        self.images.as_ref()?.read(id)
    }
    pub fn ready_backgrounds(&self) -> Vec<Value> {
        self.images.iter().flat_map(|images| images.ready().rev()).map(|id| {
            json!({"src":nekos::components::adv::Job::image_url(id),"predicted":!self.adv.arrived(id)})
        }).collect()
    }
    pub fn pending_backgrounds(&self) -> Vec<String> {
        self.images
            .iter()
            .flat_map(nekos::orchestrator::BranchImages::pending)
            .map(nekos::components::adv::Job::image_url)
            .collect()
    }
    pub async fn wait_for_images(&mut self) {
        match &mut self.images {
            Some(images) => images.wait_for_images().await,
            None => std::future::pending().await,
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
                let track = self.adv.get(&row.turn.id);
                json!({
                    "turn":row.turn.turn_sequence, "input":row.turn.user_input,
                    "time":row.turn.end_time, "body":row.narrative,
                    "backgrounds":track.and_then(CheckedTrack::backgrounds),
                    "transitions":track.and_then(CheckedTrack::transitions),
                    "direction":self.portraits.as_ref().and(track).and_then(CheckedTrack::frames)
                })
            })
            .collect();
        let opening_background = if start == 0 {
            self.adv
                .opening_background(story.session.scene_id.as_deref())
        } else {
            None
        };
        Json(json!({
            "assets": {
                "backgrounds": self.adv.background_urls().collect::<Vec<_>>(),
                "portraits": self.portraits.is_some(),
            },
            "before":start,
            "opening":(start==0).then_some(&story.scene_context),
            "openingTime":(start==0).then_some(&self.opening_time),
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

pub(super) fn failure_hint(command: &Command) -> &'static str {
    match command {
        Command::SceneList => "场景无法加载。请检查主机上的场景目录后重试。",
        Command::SessionList => "存档列表无法加载。请检查主机上的存档后重试。",
        Command::SessionNew(_) => "无法创建存档。请检查主机上的场景和存档设置。",
        Command::SessionLoad(_) => "找不到可用的存档。请重新打开存档列表选择。",
        Command::Fork { .. } => "分叉失败。请核对要保留的回合数，填 0 可从开场重新开始。",
        Command::Retry => "当前没有可重试的请求。请核对最新进度后再操作。",
        Command::Choose { .. } => "这条建议已不可用。请打开「建议」重新选择。",
        Command::PlayerSet(_) => "无法切换主控。请核对角色名后再试。",
        Command::AdvRetry(_) => "无法重试背景。请核对回合、出图设置和可用额度。",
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
        | Command::DebugAttempt { .. } => "查询失败。请核对当前存档和查询条件。",
        _ => "操作未完成。请核对存档后重试。",
    }
}

pub(super) fn failure_notice(failure: &Failure, hint: &'static str) -> &'static str {
    match failure {
        Failure::Command(error)
            if matches!(
                error.downcast_ref::<crate::cli::error::Error>(),
                Some(crate::cli::error::Error::NoCurrentSession)
            ) =>
        {
            "请先打开「存档」，选择场景或已有进度。"
        }
        Failure::Command(error)
            if matches!(
                error.downcast_ref::<nekos_storage::Error>(),
                Some(nekos_storage::Error::SessionBusy(_))
            ) =>
        {
            BUSY_SAVE
        }
        Failure::Command(_) => hint,
        Failure::Turn(error) if nekos::orchestrator::find_context_limit_error(error).is_some() => {
            "故事内容超过模型可处理的长度。请在主机调整模型设置，或从较早的回合分叉。"
        }
        Failure::Turn(_) => "生成失败，故事没有推进。可重试原请求，或在「调试」里查看尝试记录。",
    }
}

fn scene_summary(context: &str) -> String {
    let mut chars = context
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty() && !line.starts_with("### 时间："))
        .unwrap_or(context.trim())
        .trim_matches(['[', ']'])
        .chars();
    let mut summary: String = chars.by_ref().take(72).collect();
    if chars.next().is_some() {
        summary.push('…');
    }
    summary
}

pub(super) fn output(execution: &Execution) -> Result<Value> {
    let mut out = vec![];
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
            Event::State(context) => {
                let session = &context.session;
                let latest = session
                    .last_turn_id
                    .as_deref()
                    .map_or("尚未提交回合", short_id);
                writeln!(
                    out,
                    "当前主控 · {}\n最近提交 · {latest}\n",
                    session.player_character
                )?;
            }
            Event::SceneWarning(_) => {
                notice = Some("部分场景未能加载。请在主机上检查场景文件。".into());
                render = false;
            }
            Event::Scenes(files) => {
                data["scenes"] = json!(
                    files
                        .iter()
                        .map(|(_, s)| json!({"id":s.id(),"title":s.title(),"summary":scene_summary(s.context())}))
                        .collect::<Vec<_>>()
                );
                render = false;
            }
            Event::Sessions(rows) => {
                data["saves"] = json!(
                    rows.iter()
                        .map(|r| json!({
                            "id":r.session.id, "scene":r.scene_title.as_ref().or(r.session.scene_id.as_ref()), "player":r.session.player_character,
                            "parent":r.session.fork_origin.as_ref().map(|origin| &origin.session_id), "forkTurn":r.fork_turn,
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
            Event::SessionCreated { .. } => {
                let mut message = String::from("已创建新存档。");
                if let Some(warning) = notice.take() {
                    message.push_str(&warning);
                }
                notice = Some(message);
                render = false;
            }
            Event::Forked { .. } => {
                notice = Some("已切换到新分支，原存档不变。".into());
                render = false;
            }
            Event::SessionLoaded { .. } => {
                notice = Some("已切换存档。".into());
                render = false;
            }
            Event::PlayerSet(player) => {
                notice = Some(format!("当前主控 · {player}"));
                render = false;
            }
            Event::Options(_) => {
                notice = Some("新建议已准备好。".into());
                render = false;
            }
            Event::Turn(_) | Event::OptionChosen { .. } => render = false,
            Event::ContextWarnings(warnings) => {
                if let Some(max) = warnings
                    .iter()
                    .map(nekos::orchestrator::ContextWarningNotice::utilization_percent)
                    .reduce(f64::max)
                {
                    let prefix = notice.take().unwrap_or_default();
                    notice = Some(format!(
                        "{prefix}模型上下文接近上限（{max:.0}%），请在主机检查配置。"
                    ));
                }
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
    if render {
        terminal::render(execution, &mut out, &mut std::io::sink())?;
        data["text"] = json!(String::from_utf8(out)?);
    }
    if let Some(message) = notice {
        data["notice"] = json!(message);
    }
    Ok(data)
}

#[cfg(test)]
#[path = "view_tests.rs"]
mod tests;
