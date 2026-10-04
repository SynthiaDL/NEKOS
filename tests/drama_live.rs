//! Explicitly paid end-to-end acceptance; all artifacts live in a fresh temp directory.
use futures::{StreamExt, stream};
use nekos::{
    activities::{Activity, ActivityState, ActivityStatus, Participation},
    codex_app_server::CodexAppServerClient,
    drama::{Assessment, Eligibility},
    model_client::GeminiWriterClient,
    orchestrator::Orchestrator,
    prompt_config::PromptConfig,
    scene_file::SceneFile,
    storage::Storage,
};
use std::{path::Path, sync::Arc};

#[test]
#[ignore = "read-only replay of NEKOS_DRAMA_REPLAY_DIR live artifacts; no model calls"]
fn replay_drama_assessments() {
    use tokio_rusqlite::rusqlite::{Connection, OpenFlags};
    let root = std::env::var("NEKOS_DRAMA_REPLAY_DIR").expect("artifact directory");
    let mut config = PromptConfig::load(Path::new("prompts-v8.toml"))
        .unwrap()
        .drama_designer
        .unwrap();
    config.max_probability = 0.0;
    let mut count = 0;
    for entry in std::fs::read_dir(root).unwrap() {
        let path = entry.unwrap().path().join("game.sqlite");
        if !path.is_file() {
            continue;
        }
        let db = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
        let mut stmt = db
            .prepare("SELECT request_json, output_json FROM activity_planner_steps")
            .unwrap();
        let rows = stmt
            .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))
            .unwrap();
        for row in rows {
            let (request, output) = row.unwrap();
            let request: serde_json::Value = serde_json::from_str(&request).unwrap();
            let output: nekos::activity_planner::PlannerOutput =
                serde_json::from_str(&output).unwrap();
            if let Some(view) = output.view
                && let Some(assessment) = view.drama
            {
                let mut state: nekos::drama::DramaState =
                    serde_json::from_value(request["state"]["drama"].clone()).unwrap();
                let actors: Vec<String> =
                    serde_json::from_value(request["catalog"]["characters"].clone()).unwrap();
                state
                    .advance(
                        &config,
                        &assessment,
                        &actors,
                        request["player_character"].as_str().unwrap(),
                        "replay",
                        request["committed_turns"].as_array().unwrap().len() + 1,
                        &view.current_time,
                        0.0,
                    )
                    .unwrap();
                count += 1;
            }
        }
    }
    assert_eq!(count, 32, "expected all eight four-turn branches");
}

#[tokio::test]
#[ignore = "32 live gameplay turns with Gemini Writer and 6sol Planner/Corrector; uses model quota"]
async fn live_drama_acceptance() {
    dotenvy::dotenv().ok();
    let root = tempfile::tempdir().unwrap().keep();
    println!("DRAMA_ACCEPTANCE_DIR={}", root.display());
    let filter = std::env::var("NEKOS_DRAMA_EVAL_CASE").ok();
    let jobs: Vec<_> = ["breakfast", "direct", "reject", "jump"]
        .into_iter()
        .filter(|name| filter.as_deref().is_none_or(|f| f == *name))
        .flat_map(|name| [1, 2].map(|sample| (name, sample)))
        .collect();
    let results=stream::iter(jobs).map(|(name,sample)| {
        let root=&root;
        async move {
            let dir=root.join(format!("{name}-{sample}"));std::fs::create_dir(&dir).unwrap();
            let mut prompts=PromptConfig::load(Path::new("prompts-v8.toml")).unwrap();
            std::fs::write(dir.join("writer-instructions.txt"),&prompts.writer.instructions).unwrap();
            std::fs::write(dir.join("planner-instructions.txt"),&prompts.director.as_ref().unwrap().instructions).unwrap();
            let mut draw_config=prompts.drama_designer.clone().unwrap();
            draw_config.facets.retain(|f|["chocola_1","vanilla_2","coconut_1"].contains(&f.id.as_str()));
            draw_config.turn_pressure=10.0;draw_config.max_probability=1.0;draw_config.cast_weights=[0,0,1];
            // Fixed initial selection; no replacement draws muddy the interruption test.
            prompts.drama_designer.as_mut().unwrap().max_probability=0.0;
            let catalog=prompts.director.as_ref().unwrap().activity_catalog.as_ref().unwrap();
            let characters=catalog.characters.clone();
            let at="2026-09-06T08:00:00+09:00";
            let scene=if name=="jump" {
                "休息日早晨。嘉祥、巧克力、香草和椰子在起居室吃早餐，桌上有吐司、果酱、温汤。时雨在厨房收拾；红豆在自己房间休息；枫和桂在她们的房间休息。各人的确切下一步尚未决定。"
            } else {
                "休息日早晨。嘉祥、巧克力、香草、椰子、红豆、枫、桂与时雨在起居室早餐桌旁吃早餐。桌上有吐司、果酱和温汤。嘉祥坐在香草旁边。大家没有预先约定新的共同活动。"
            };
            let storage=Storage::open(dir.join("game.sqlite")).await.unwrap();
            let scene=storage.import_scene(SceneFile{version:1,id:"probe".into(),title:name.into(),character_canon:String::new(),current_time:at.into(),context:scene.into()}).await.unwrap();
            let session=storage.create_session_from_scene(&scene.id,"嘉祥").await.unwrap();
            let mut initial=ActivityState{through_time:Some(at.into()),..ActivityState::default()};
            for actor in &characters {
                let offscreen=name=="jump" && ["红豆","枫","桂","水无月时雨"].contains(&actor.as_str());
                initial.activities.push(Activity{id:format!("initial-{actor}"),participants:vec![Participation{actor:actor.clone(),draw_id:None,released_at:None}],status:ActivityStatus::Active,
                    location:if offscreen {if actor=="水无月时雨" {"厨房"}else{"自己房间"}}else{"起居室"}.into(),
                    goal:if offscreen {"完成自己的休息或收拾"}else{"享用早餐"}.into(),phase:if offscreen {if actor=="水无月时雨" {"收拾"}else{"休息"}}else{"吃早餐"}.into(),started_at:at.into(),next_check_at:"2026-09-06T08:15:00+09:00".into(),completion_condition:"当前事情自然完成".into(),interruption_condition:"本人改变安排或出现直接影响".into(),player_dependency:None,continuation:"按实际经过时间继续自己的事情".into()});
            }
            initial.drama.as_mut().unwrap().advance(&draw_config,&Assessment{review:None,eligibility:characters.iter().map(|a|Eligibility{actor:a.clone(),available:["巧克力","香草","椰子"].contains(&a.as_str()),perception_basis:"场景前情".into(),exclusions:vec![]}).collect(),block_new_reason:None},&characters,"嘉祥",&format!("drama-acceptance-v1-{name}-{sample}"),1,at,0.0).unwrap();
            std::fs::write(dir.join("initial.json"),serde_json::to_string_pretty(&initial).unwrap()).unwrap();
            {
                let db=tokio_rusqlite::rusqlite::Connection::open(dir.join("game.sqlite")).unwrap();
                db.execute("UPDATE activity_initial_states SET state_json=?1 WHERE session_id=?2",tokio_rusqlite::rusqlite::params![serde_json::to_string(&initial).unwrap(),session.id]).unwrap();
            }
            let writer=GeminiWriterClient::new_with_network(std::env::var("GEMINI_API_KEY").expect("GEMINI_API_KEY"),"https://generativelanguage.googleapis.com/v1beta","gemini-3.8-flash",1,std::env::var("NEKOS_GEMINI_PROXY").ok().as_deref(),std::env::var("NEKOS_GEMINI_BIND_ADDRESS").ok().map(|s|s.parse().unwrap())).unwrap();
            let client=||CodexAppServerClient::new(storage.clone(),"codex".into(),"gpt-6-sol".into(),"medium".into(),String::new()).unwrap();
            let runtime=Orchestrator::new(storage.clone(),writer,client(),prompts).with_activity_planner(Arc::new(client()));
            let inputs=match name {
                "direct"=>["嘉祥：*轻轻揉香草的猫耳*早餐好吃吗？","嘉祥：*继续轻揉香草的猫耳*","",""],
                "reject"=>["","嘉祥：今天先不要拉我参加新游戏，我想安静吃完。","嘉祥：*吃完早餐，独自走到走廊*",""],
                "jump"=>["","嘉祥：*在起居室度过两小时*","",""],
                _=>["","","",""],
            };
            let mut ok=true;
            for (n,input) in inputs.into_iter().enumerate() {
                let result=tokio::time::timeout(std::time::Duration::from_secs(600),runtime.run_turn(&session.id,input,Some(&format!("probe-{n}")))).await;
                let value=match result {Ok(Ok(t))=>serde_json::json!({"turn":n+1,"input":input,"narrative":t.narrative,"end_time":t.end_time}),Ok(Err(e))=>{ok=false;serde_json::json!({"turn":n+1,"error":e.to_string()})},Err(_)=>{ok=false;serde_json::json!({"turn":n+1,"error":"600s timeout"})}};
                std::fs::write(dir.join(format!("turn-{}.json",n+1)),serde_json::to_string_pretty(&value).unwrap()).unwrap();
                println!("DRAMA_ACCEPTANCE case={name} sample={sample} turn={} ok={ok}",n+1);
                if !ok {break;}
            }
            (name,sample,ok)
        }
    }).buffer_unordered(2).collect::<Vec<_>>().await;
    std::fs::write(
        root.join("results.json"),
        serde_json::to_string_pretty(&results).unwrap(),
    )
    .unwrap();
    assert!(
        results.iter().all(|(_, _, ok)| *ok),
        "see {}",
        root.display()
    );
}
