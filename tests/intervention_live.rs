//! Paid, isolated v9 acceptance. Uses the deployed Writer settings; never a production DB.
use futures::{StreamExt, stream};
use nekos::{
    activities::{Activity, ActivityState, ActivityStatus, Participation},
    codex_app_server::CodexAppServerClient,
    model_client::{GeminiWriterClient, OpenRouterWriterClient, WriterClient},
    orchestrator::Orchestrator,
    prompt_config::PromptConfig,
    storage::Storage,
};
use std::{path::Path, sync::Arc};

fn setting(name: &str, fallback: &str) -> String {
    std::env::var(name).unwrap_or_else(|_| fallback.into())
}

#[tokio::test]
#[ignore = "paid full Writer/Corrector + 6sol state planner; isolated five four-turn scenarios"]
async fn live_intervention_acceptance() {
    dotenvy::dotenv().ok();
    let key_name = if setting("NEKOS_WRITER_BACKEND", "gemini") == "gemini" {
        "GEMINI_API_KEY"
    } else {
        "OPENROUTER_API_KEY"
    };
    assert!(
        !setting(key_name, "").trim().is_empty(),
        "{key_name} must be configured before live acceptance"
    );
    let root = tempfile::tempdir().unwrap().keep();
    println!("INTERVENTION_ACCEPTANCE_DIR={}", root.display());
    let filter = std::env::var("NEKOS_INTERVENTION_CASE").ok();
    let cases: Vec<_> = [
        "branch",
        "insert",
        "interrupt",
        "natural_transition",
        "default",
    ]
    .into_iter()
    .filter(|c| filter.as_deref().is_none_or(|f| f == *c))
    .collect();
    let results = stream::iter(cases)
        .map(|case| {
            let root = &root;
            async move {
                let dir = root.join(case);
                std::fs::create_dir(&dir).unwrap();
                if setting("NEKOS_WRITER_BACKEND", "gemini") == "gemini" {
                    let writer = GeminiWriterClient::new_with_network(
                        setting("GEMINI_API_KEY", ""),
                        &setting(
                            "NEKOS_GEMINI_API_BASE",
                            "https://generativelanguage.googleapis.com/v1beta",
                        ),
                        &setting("NEKOS_WRITER_MODEL", "gemini-3.8-flash"),
                        1,
                        std::env::var("NEKOS_GEMINI_PROXY").ok().as_deref(),
                        std::env::var("NEKOS_GEMINI_BIND_ADDRESS")
                            .ok()
                            .map(|s| s.parse().unwrap()),
                    )
                    .unwrap();
                    Box::pin(run_case(&dir, case, writer)).await
                } else {
                    let provider = setting("NEKOS_WRITER_OPENROUTER_PROVIDER", "");
                    let provider = if provider.is_empty() {
                        setting("NEKOS_OPENROUTER_PROVIDER", "io-net")
                    } else {
                        provider
                    };
                    let writer = OpenRouterWriterClient::new(
                        setting("OPENROUTER_API_KEY", ""),
                        &setting("NEKOS_OPENROUTER_API_BASE", "https://openrouter.ai/api/v1"),
                        setting("NEKOS_WRITER_MODEL", "anthropic/claude-opus-4.6"),
                        provider,
                        setting("NEKOS_WRITER_REASONING_EFFORT", "none"),
                        1,
                    )
                    .unwrap();
                    Box::pin(run_case(&dir, case, writer)).await
                }
            }
        })
        .buffer_unordered(2)
        .collect::<Vec<_>>()
        .await;
    std::fs::write(
        root.join("results.json"),
        serde_json::to_string_pretty(&results).unwrap(),
    )
    .unwrap();
    assert!(
        results.iter().all(|r| r["success"] == true),
        "inspect {}",
        root.display()
    );
}

#[allow(clippy::too_many_lines)]
async fn run_case<W: WriterClient>(dir: &Path, case: &str, writer: W) -> serde_json::Value {
    let mut prompts = PromptConfig::load(Path::new("prompts-v9.toml")).unwrap();
    let config = prompts.drama_designer.as_mut().unwrap();
    let v = config.intervention.as_mut().unwrap();
    v.sampling_seed = Some(format!("v9-acceptance-{case}"));
    if case != "default" {
        config.turn_pressure = 12.0;
        v.mode_weights = match case {
            "branch" => [1, 0, 0, 0],
            "insert" => [0, 1, 0, 0],
            "interrupt" => [0, 0, 1, 0],
            _ => [0, 0, 0, 1],
        };
    }
    let scene = match case {
        "branch" => {
            "嘉祥、巧克力、香草、红豆和椰子在公园的烤肉摊前。巧克力选好了想吃的肉串，摊主正在烤，但还没有烤好，也没有付款。红豆和椰子也在看菜单，尚未决定各自吃什么。枫、桂与时雨在摊旁的公共长椅休息。没有新的团体安排。"
        }
        "insert" => {
            "休息日，大家在起居室。嘉祥坐在向阳沙发上轻揉香草的猫耳，香草很享受，想继续晒太阳。巧克力在旁边玩毛线球，红豆和椰子看杂志，枫、桂与时雨在餐桌喝茶。没有排他陪伴约定，也没有其他共同安排。"
        }
        "interrupt" => {
            "公园草坪，嘉祥和所有猫娘及时雨在一起。巧克力正在把地上的球推着玩，红豆与椰子在旁边看；香草坐在野餐垫上，枫、桂及时雨在附近休息。大家还没有决定下一项活动；嘉祥没有答应跟随任何人去别处。允许出现与普通公园相容的客观刺激，不预先指定具体事件。"
        }
        "natural_transition" => {
            "休息日早餐刚结束，碗碟已经洗好，桌面收拾干净。嘉祥和所有猫娘及时雨都还在起居室，原来的早餐事项自然完成。没人约定接下来做什么，没有待回答的邀请或选择。人物可以表达个人打算或走向自己想做的事，但嘉祥尚未决定去哪里。"
        }
        _ => {
            "休息日早餐刚开始。嘉祥、巧克力、香草、红豆、椰子、枫、桂与时雨在起居室餐桌旁。桌上有吐司、煎蛋、果酱和茶，大家各自取用，没有新的共同活动约定。"
        }
    };
    let location = if matches!(case, "branch" | "interrupt") {
        "公园"
    } else {
        "起居室"
    };
    let at = "2026-09-06T08:00:00+09:00";
    let storage = Storage::open(dir.join("game.sqlite")).await.unwrap();
    let session = storage.create_session(at, scene, "嘉祥").await.unwrap();
    let characters = &prompts
        .director
        .as_ref()
        .unwrap()
        .activity_catalog
        .as_ref()
        .unwrap()
        .characters;
    let mut initial = ActivityState {
        drama: None,
        through_time: Some(at.into()),
        ..Default::default()
    };
    for actor in characters {
        let goal = match case {
            "branch" => "在肉摊旁选择、等待食物或休息，购买尚未完成",
            "insert" => "按场景继续晒太阳、玩球、看杂志或喝茶",
            "interrupt" => "在草坪上继续各自玩耍或休息",
            "natural_transition" => "早餐已完成，暂在起居室休息",
            _ => "享用早餐",
        };
        initial.activities.push(Activity {
            id: format!("initial-{actor}"),
            participants: vec![Participation {
                actor: actor.clone(),
                draw_id: None,
                released_at: None,
            }],
            status: ActivityStatus::Active,
            location: location.into(),
            goal: goal.into(),
            phase: goal.into(),
            started_at: at.into(),
            next_check_at: "2026-09-06T08:20:00+09:00".into(),
            completion_condition: "当前自己的事情结束或本人改变打算".into(),
            interruption_condition: "本人改变行动或受到实际新刺激".into(),
            player_dependency: None,
            continuation: "按已发生事实维护，不预定新事件".into(),
        });
    }
    let db = tokio_rusqlite::rusqlite::Connection::open(dir.join("game.sqlite")).unwrap();
    db.execute(
        "UPDATE activity_initial_states SET state_json=?1 WHERE session_id=?2",
        tokio_rusqlite::rusqlite::params![serde_json::to_string(&initial).unwrap(), session.id],
    )
    .unwrap();
    drop(db);
    std::fs::write(
        dir.join("initial.json"),
        serde_json::to_string_pretty(&initial).unwrap(),
    )
    .unwrap();
    std::fs::write(
        dir.join("config.json"),
        serde_json::to_string_pretty(&prompts.drama_designer).unwrap(),
    )
    .unwrap();
    std::fs::write(
        dir.join("planner-prompt.txt"),
        &prompts.director.as_ref().unwrap().instructions,
    )
    .unwrap();
    std::fs::write(dir.join("writer-prompt.txt"), &prompts.writer.instructions).unwrap();
    let client = || {
        CodexAppServerClient::new(
            storage.clone(),
            setting("NEKOS_CODEX_BIN", "codex"),
            "gpt-6-sol".into(),
            "medium".into(),
            String::new(),
        )
        .unwrap()
    };
    let model = writer.model_name().to_owned();
    let runtime = Orchestrator::new(storage.clone(), writer, client(), prompts)
        .with_activity_planner(Arc::new(client()));
    for n in 1..=4 {
        let input = if case == "insert" {
            "嘉祥：*继续轻揉香草的猫耳*"
        } else {
            ""
        };
        let result = tokio::time::timeout(
            std::time::Duration::from_secs(600),
            runtime.run_turn(&session.id, input, Some(&format!("v9-{n}"))),
        )
        .await;
        let value = match result {
            Ok(Ok(t)) => {
                serde_json::json!({"turn":n,"input":input,"narrative":t.narrative,"end_time":t.end_time})
            }
            Ok(Err(e)) => serde_json::json!({"turn":n,"error":e.to_string()}),
            Err(_) => serde_json::json!({"turn":n,"error":"600s timeout"}),
        };
        std::fs::write(
            dir.join(format!("turn-{n}.json")),
            serde_json::to_string_pretty(&value).unwrap(),
        )
        .unwrap();
        let state = storage
            .activity_state(&storage.get_session(&session.id).await.unwrap())
            .await
            .unwrap();
        std::fs::write(
            dir.join(format!("state-{n}.json")),
            serde_json::to_string_pretty(&state).unwrap(),
        )
        .unwrap();
        println!(
            "INTERVENTION_ACCEPTANCE case={case} turn={n} ok={}",
            value.get("error").is_none()
        );
        if value.get("error").is_some() {
            return serde_json::json!({"case":case,"success":false,"result":value,"writer_model":model});
        }
    }
    serde_json::json!({"case":case,"success":true,"writer_model":model})
}
