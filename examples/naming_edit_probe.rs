//! Replay frozen first drafts through the production stable_character audit with an extra
//! `local_edits` field, to measure whether naming fixes can be located exactly. No gameplay writes.
use futures::StreamExt;
use nekos::{
    components::review::{
        client::{CodexAppServerClient, CorrectorClient},
        inputs::*,
    },
    contracts::persistence::{ArchivedTurn, Session},
    domain::{
        narrative::TurnDraft,
        turns::{ContextDraft, TranscriptTurn},
    },
    inference::{
        Authority, ContextKind, InputBinding, LogicalContext,
        types::{CallInput, InputPart, ModelContent, StructuredRequest},
    },
    prompt_config::{PromptConfig, render_player_character},
};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
#[derive(Deserialize)]
struct Turn {
    turn: ArchivedTurn,
    narrative: String,
}
#[derive(Deserialize)]
struct Fixture {
    session: Session,
    transcript: Vec<Turn>,
    current_time: String,
    scene_context: String,
    character_canon: String,
    current_input: String,
    state: serde_json::Value,
    draft: TurnDraft,
}
#[derive(Deserialize)]
struct Entry {
    name: String,
}
#[derive(Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
struct LocalEdit {
    sentence: String,
    from: String,
    to: String,
}
#[derive(Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
struct ProbeWire {
    requires_revision: bool,
    review: String,
    voice_style: Option<nekos::domain::voice_monitor::Assessment>,
    local_edits: Vec<LocalEdit>,
}
const EDITS: &str = "\n\n## 局部称呼修正 local_edits\n仅当问题是固定称呼的措辞错误、只需在某一句台词里把一个称呼片段换成另一个就能修好时，在 local_edits 中逐项给出：sentence 是候选正文中包含该错误的那一句，逐字复制，不改动标点；from 是该句中要替换的片段，逐字复制，尽量只包含称呼本身，必要时带上相邻一两个字使它在该句中只出现一次；to 是替换后的片段。同一句有多处错误时分开列出。称呼以外的问题（声线、技术腔、外貌、人格等）不写入 local_edits，照常在 review 中说明。没有称呼问题时 local_edits=[]。requires_revision 与 review 仍按原规则报告全部问题。";
const EXCEPTION: &str = "\nException: Runtime voice classification data has its own independent speech window. Classify every supplied history entry, including entries outside the canonical turn ids above, only for voice_style; do not use them to expand the other audit checks.";
#[tokio::main]
async fn main() -> nekos::Result<()> {
    dotenvy::dotenv().ok();
    let dir = PathBuf::from(std::env::args().nth(1).expect("artifact directory"));
    let repeat: usize = std::env::args().nth(2).map_or(1, |r| r.parse().unwrap());
    let prompts = PromptConfig::load(std::path::Path::new("prompts.toml"))?;
    let audit = prompts
        .corrector
        .audits
        .iter()
        .find(|a| a.name == "stable_character")
        .expect("production audit");
    let manifest: Vec<Entry> =
        serde_json::from_str(&std::fs::read_to_string(dir.join("manifest.json"))?)?;
    let store = nekos::storage::Storage::open(dir.join("probe.sqlite3")).await?;
    let client = CodexAppServerClient::new(
        store,
        std::env::var("NEKOS_CODEX_BIN").unwrap_or_else(|_| "codex".into()),
        std::env::var("NEKOS_CORRECTOR_MODEL").unwrap_or_else(|_| "gpt-6.1-sol".into()),
        std::env::var("NEKOS_CORRECTOR_REASONING_EFFORT").unwrap_or_else(|_| "medium".into()),
    )?;
    let runtime = client.runtime().expect("managed runtime");
    let schema = serde_json::to_value(schemars::schema_for!(ProbeWire))?;
    let window = prompts.corrector.sliding_window_turns;
    let mut pending = Vec::new();
    for entry in &manifest {
        let fixture: Fixture = serde_json::from_str(&std::fs::read_to_string(
            dir.join(format!("fixture-{}.json", entry.name)),
        )?)?;
        let context = ContextDraft {
            session: fixture.session,
            transcript: fixture
                .transcript
                .into_iter()
                .map(|t| TranscriptTurn {
                    turn: t.turn,
                    narrative: t.narrative,
                })
                .collect(),
            current_time: fixture.current_time,
            scene_context: fixture.scene_context,
            character_canon: fixture.character_canon,
        };
        let player = context.session.player_character.clone();
        let instructions = render_player_character(&prompts.corrector.instructions, &player);
        let start = fixture.state["through_time"]
            .as_str()
            .map_or_else(|| context.current_time.clone(), str::to_owned);
        let world = format!(
            "\n\n## 世界状态（background 是已结算事实；drama 中方向、opening、proposed 伏笔及未来回收方向不是事实或玩家承诺；仅 actual events/终稿证据已成立。离屏事实不得因此让玩家或角色全知）\n{}\n\n## 本轮计时契约\n上一提交时间：{}。Planner 已结算至：{}。正文计时起点（narrative_start_time）：{}。此前的跳时及活动已结算，不重复计入 elapsed_minutes。连续性审校仅返回正文新增过程的分钟数，修订也使用同一起点。",
            serde_json::to_string(&fixture.state)?,
            context.current_time,
            start,
            start
        );
        let voice = prompts.corrector.voice_monitor.as_ref().and_then(|c| {
            nekos::domain::voice_monitor::Window::new(&context, &fixture.draft.narrative, c)
        });
        let mut shared =
            corrector_candidate_input(&context, &fixture.current_input, &fixture.draft) + &world;
        let mut question = render_player_character(&audit.question, &player);
        if prompts.corrector.voice_monitor.is_some() {
            question.push_str(nekos::domain::voice_monitor::INSTRUCTIONS);
        }
        if let Some(v) = &voice {
            shared.push_str(&v.input()?);
        }
        question.push_str(EDITS);
        question.push_str(EXCEPTION);
        let history = recent_transcript_input(&context, window);
        let committed: Vec<_> = context
            .transcript
            .iter()
            .skip(context.transcript.len().saturating_sub(window))
            .map(|t| t.turn.id.clone())
            .collect();
        for run in 1..=repeat {
            let out = dir.join(format!("run-{}-{run}.json", entry.name));
            if out.exists() {
                continue;
            }
            let attempt = format!("naming-{}-{run}", entry.name);
            let logical = LogicalContext {
                input_binding: InputBinding::Whole,
                kind: ContextKind::Snapshot,
                authority: Some(Authority {
                    session_id: context.session.id.clone(),
                    lane: format!("audit:stable_character:{run}"),
                    context_revision: context.session.context_revision,
                    parent_turn_id: context.session.last_turn_id.clone(),
                    attempt_id: Some(attempt.clone()),
                    request_id: attempt.clone(),
                    committed_turn_ids: committed.clone(),
                }),
                fixed: vec![ModelContent::user_text(context_cache_prefix(&context))],
                history: vec![ModelContent::user_text(history.clone())],
                input: CallInput::Parts(vec![
                    InputPart::cached(shared.clone()),
                    InputPart::text(audit_input()),
                ]),
            };
            let task = StructuredRequest {
                logical_context: None,
                name: "audit:stable_character".into(),
                instructions: instructions.clone(),
                developer_instructions: question.clone(),
                input: logical.input.clone(),
                schema: schema.clone(),
                options: Default::default(),
            };
            pending.push(async move {
                let result = tokio::time::timeout(
                    std::time::Duration::from_secs(300),
                    runtime.execute(&task, &logical),
                )
                .await;
                let record = match result {
                    Ok(Ok(r)) => match task.decode::<serde_json::Value>(r.output) {
                        Ok(v) => serde_json::json!({"ok":true,"value":v.value}),
                        Err(e) => serde_json::json!({"ok":false,"error":e.to_string()}),
                    },
                    Ok(Err(e)) => serde_json::json!({"ok":false,"error":e.to_string()}),
                    Err(e) => serde_json::json!({"ok":false,"error":e.to_string()}),
                };
                (out, record)
            });
        }
    }
    let mut results = futures::stream::iter(pending).buffer_unordered(8);
    while let Some((out, record)) = results.next().await {
        println!("{} ok={}", out.display(), record["ok"]);
        std::fs::write(&out, serde_json::to_string_pretty(&record)?)?;
    }
    Ok(())
}
