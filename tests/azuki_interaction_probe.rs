//! Read-only replay of turn 18, with one extra interaction partner instruction.
use nekos::{
    activities::ActivityState,
    model_client::{GeminiWriterClient, WriterClient},
    prompt_config::{PromptConfig, render_player_character},
    runtime_types::WriterContent,
};
use tokio_rusqlite::rusqlite::{Connection, OpenFlags};

#[tokio::test]
#[ignore = "paid Gemini autonomous multi-turn beach drama outline; key via stdin"]
async fn chocola_beach_multiturn_outline_probe() {
    let mut key = String::new();
    std::io::stdin().read_line(&mut key).unwrap();
    assert!(!key.trim().is_empty());
    let guide = std::fs::read_to_string("prompts/nekopara-shared-sequence-guide.md").unwrap();
    let system = format!(
        "{}\n\n本次是独立的跨轮戏剧设计实验。你负责生成可执行的大纲，而非直接写下一拍正文。遵守上述人物事实、关系与玩家控制边界；下方请求决定大纲格式。不生成逐句台词剧本。将完整中文大纲放在 narrative 字段。",
        render_player_character(&guide, "嘉祥")
    );
    let catalog: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string("prompts/drama-facets.json").unwrap())
            .unwrap();
    let input = format!(
        r"## 场景
独立的休息日海边场景。嘉祥、巧克力、香草、红豆、椰子、枫、桂和时雨一起到了沙滩，目前在岸边休息与自由活动。此前没有早餐实验或其他实验的历史。玩家没有给出详细活动安排。

## 固定方向
巧克力：chocola_1，好奇并主动尝试新事物。不是必须犯错或闯祸，完整人设和已知事实始终生效。
其他人物由你自行选择参与者及想展现的侧面，从下面现有目录选择并注明 ID；不要求全员参与，也不要求全员同时进入前景。可按进展安排不同侧面先后出现。

## 创作要求
设计一段多人参与、跨多个交互 turn 展开的萌系 galgame 戏剧大纲。
环境变化必须实际影响人物的处境、行动或选择，而非只有感想与点评。可以创造与海边及人设相容的物件、现场人物和变化。
目标意外程度：高。
目标情感强度：高，具体情感类型由你决定。分配铺垫、发展及反馈，不要求每一拍持续高强度。
不提供预定事件，由你自行创造。跨轮发展要有因果承接，不是每轮独立展示一个标签。

## 玩家与跨轮执行
先给出玩家没有实质介入时也能由 NPC 自主展开和收束的默认路径。玩家不是必需执行者，不代写嘉祥新的动作、台词、内心、同意或承诺。
规划未来只是一种可调整的延续，不是已经发生的事实。玩家主动介入时允许改变行动者和走向；不为恢复原大纲而否定玩家行动。
在合理的拍边界留下介入机会，不在一次回复里写完全部，也不把危险或未决行动无限冻结等玩家。

## 输出
只给一份大纲，不给多个候选。建议约 4—6 个默认 turn，可按因果需要调整。
先列参与人物、自选侧面及其在本段的作用；再给默认跨轮路径，每轮说明具体行动、环境变化、对他人的影响、情感变化、这一轮结束时已发生什么及尚未决定什么。
最后列关键玩家介入点和相应改道方式，以及局部戏剧的实际收束条件。不要先自评质量，不写完整对白。

## 可选人设目录
{catalog}"
    );
    let dir = tempfile::Builder::new()
        .prefix("nekos-chocola-beach-outline-")
        .tempdir()
        .unwrap()
        .keep();
    std::fs::write(dir.join("request.json"),serde_json::to_vec_pretty(&serde_json::json!({"system":system,"input":input,"history":[],"model":"gemini-3.8-flash","options_enabled":false,"thinking_enabled":true,"corrector":false})).unwrap()).unwrap();
    println!("ARTIFACT_DIR={}", dir.display());
    let writer = GeminiWriterClient::new_with_network(
        key.trim().into(),
        "https://generativelanguage.googleapis.com/v1beta",
        "gemini-3.8-flash",
        1,
        None,
        None,
    )
    .unwrap();
    let out = writer
        .write(&system, &[], &input, None, false, true)
        .await
        .unwrap();
    std::fs::write(dir.join("result.json"),serde_json::to_vec_pretty(&serde_json::json!({"outline":out.value.narrative,"usage":out.usage,"duration_ms":out.metrics.duration_ms})).unwrap()).unwrap();
    println!("{}", out.value.narrative);
}

#[tokio::test]
#[ignore = "paid isolated beach low/high emotional intensity pair; key via stdin"]
async fn azuki_beach_intensity_pair() {
    use futures::{StreamExt, stream};
    let mut key = String::new();
    std::io::stdin().read_line(&mut key).unwrap();
    assert!(!key.trim().is_empty());
    let source = "/tmp/nekos-azuki-environment-interaction-66P0fU/request.json";
    let original: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(source).unwrap()).unwrap();
    let system = original["system"].as_str().unwrap();
    let config = PromptConfig::load(std::path::Path::new("prompts.toml")).unwrap();
    let facet = config
        .drama_designer
        .unwrap()
        .facets
        .into_iter()
        .find(|f| f.id == "shared_sensory")
        .unwrap();
    let scene = "## 主控人物\n嘉祥\n\n## 场景前情\n这是一个独立的休息日海边场景，没有早餐实验的历史。嘉祥、红豆和巧克力来到沙滩，红豆和巧克力走到水边，尚未下水。嘉祥在旁边，可以看见、听见她们；不预设嘉祥接下来的动作或决定。\n\n## 本轮用户输入\n（无新增输入，继续当前场景）\n\n## 任务\n依系统指令生成下一互动拍。";
    let base = format!(
        "{scene}\n\n## 本段人设方向\n红豆：{}\n适用边界：{}\n请在红豆体现感官探索时，让巧克力参与其中。具体行为、刺激、回应与后果由你自行创造。\n在红豆的感官探索与巧克力的参与中，增加人物对现场物件或环境的具体行动，让行动产生可感知的结果，并成为后续互动的依据。可以创造与历史相容的现场细节；不预设情绪、事故或结局。",
        facet.description, facet.boundary
    );
    let root = tempfile::Builder::new()
        .prefix("nekos-azuki-beach-")
        .tempdir()
        .unwrap()
        .keep();
    println!("ARTIFACT_DIR={}", root.display());
    let writer = GeminiWriterClient::new_with_network(
        key.trim().into(),
        "https://generativelanguage.googleapis.com/v1beta",
        "gemini-3.8-flash",
        1,
        None,
        None,
    )
    .unwrap();
    let results=stream::iter([("low","本次只指定情绪强度，不指定情绪类型：红豆与巧克力在上述人物—环境互动中的目标情绪强度为低；感受和反应保持轻微、平和。"),("high","本次只指定情绪强度，不指定情绪类型：红豆与巧克力在上述人物—环境互动中的目标情绪强度为高；产生强烈而可辨认的感受，并实际影响其行动或回应。")]).map(|(level,extra)| {
        let writer=&writer;let base=&base;let root=&root;
        async move {
            let input=format!("{base}\n{extra}");
            let dir=root.join(level);std::fs::create_dir(&dir).unwrap();
            std::fs::write(dir.join("request.json"),serde_json::to_vec_pretty(&serde_json::json!({"system":system,"history":[],"input":input,"source_system":source,"intensity":level,"model":"gemini-3.8-flash","options_enabled":false,"thinking_enabled":true})).unwrap()).unwrap();
            let result=match writer.write(system,&[],&input,None,false,true).await {
                Ok(out)=>serde_json::json!({"intensity":level,"success":true,"narrative":out.value.narrative,"usage":out.usage,"duration_ms":out.metrics.duration_ms}),
                Err(error)=>serde_json::json!({"intensity":level,"success":false,"error":error.to_string()}),
            };
            std::fs::write(dir.join("result.json"),serde_json::to_vec_pretty(&result).unwrap()).unwrap();
            println!("LEVEL={level}\n{}",result["narrative"].as_str().unwrap_or("FAILED"));
            result
        }
    }).buffer_unordered(2).collect::<Vec<_>>().await;
    std::fs::write(
        root.join("results.json"),
        serde_json::to_vec_pretty(&results).unwrap(),
    )
    .unwrap();
    assert!(results.iter().all(|r| r["success"] == true));
}

#[tokio::test]
#[ignore = "paid Gemini emotion-specific high intensity probe; key via stdin"]
async fn azuki_high_amusement_probe() {
    replay_added_instruction(
        "/tmp/nekos-azuki-matrix-ZGqkFI/high-high-participation/request.json",
        "目标情绪类型：被逗乐的欢乐。上述高强度主要体现为红豆与巧克力在互动中被逗乐、笑意与玩闹兴致增强，而不是食物好吃或气味浓烈带来的感官震撼。具体引起欢乐的事情仍由你创造。",
        "nekos-azuki-amusement-",
    ).await;
}

#[tokio::test]
#[ignore = "paid Gemini external-change probe without intensity targets; key via stdin"]
async fn azuki_external_change_probe() {
    replay_added_instruction(
        "/tmp/nekos-azuki-participation-LDEGln/request.json",
        "请在这段互动中创造一个与早餐现场、既有事实和人设相容，足以明显改变人物处境的外部变化。具体变化由你决定，人物依其人设与当时处境自然理解并回应；不预设情绪类型或要求高强度反应。",
        "nekos-azuki-external-change-",
    ).await;
}

#[tokio::test]
#[ignore = "paid Gemini situated object-action probe; key via stdin"]
async fn azuki_environment_interaction_probe() {
    replay_added_instruction(
        "/tmp/nekos-azuki-participation-LDEGln/request.json",
        "在红豆的感官探索与巧克力的参与中，增加人物对现场物件或环境的具体行动，让行动产生可感知的结果，并成为后续互动的依据。可以创造与历史相容的现场细节；不预设情绪、事故或结局。",
        "nekos-azuki-environment-interaction-",
    ).await;
}

async fn replay_added_instruction(source: &str, extra: &str, prefix: &str) {
    let mut key = String::new();
    std::io::stdin().read_line(&mut key).unwrap();
    assert!(!key.trim().is_empty());
    replay_added_instruction_with_key(source, extra, prefix, key.trim()).await;
}

#[tokio::test]
#[ignore = "paid two-sample Gemini environment/emotion intensity comparison; key via stdin"]
async fn azuki_environment_intensity_pair() {
    let mut key = String::new();
    std::io::stdin().read_line(&mut key).unwrap();
    assert!(!key.trim().is_empty());
    let source = "/tmp/nekos-azuki-environment-interaction-66P0fU/request.json";
    tokio::join!(
        replay_added_instruction_with_key(
            source,
            "本次只指定情绪强度，不指定情绪类型：红豆与巧克力在上述人物—环境互动中的目标情绪强度为低；感受和反应保持轻微、平和。",
            "nekos-azuki-environment-low-",
            key.trim()
        ),
        replay_added_instruction_with_key(
            source,
            "本次只指定情绪强度，不指定情绪类型：红豆与巧克力在上述人物—环境互动中的目标情绪强度为高；产生强烈而可辨认的感受，并实际影响其行动或回应。",
            "nekos-azuki-environment-high-",
            key.trim()
        )
    );
}

async fn replay_added_instruction_with_key(source: &str, extra: &str, prefix: &str, key: &str) {
    let mut request: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(source).unwrap()).unwrap();
    for field in ["input", "intervention"] {
        request[field] =
            serde_json::json!(format!("{}\n{extra}", request[field].as_str().unwrap()));
    }
    let dir = tempfile::Builder::new()
        .prefix(prefix)
        .tempdir()
        .unwrap()
        .keep();
    std::fs::write(
        dir.join("request.json"),
        serde_json::to_vec_pretty(&request).unwrap(),
    )
    .unwrap();
    println!("ARTIFACT_DIR={}", dir.display());
    let history: Vec<WriterContent> = serde_json::from_value(request["history"].clone()).unwrap();
    let writer = GeminiWriterClient::new_with_network(
        key.trim().into(),
        "https://generativelanguage.googleapis.com/v1beta",
        "gemini-3.8-flash",
        1,
        None,
        None,
    )
    .unwrap();
    let out = writer
        .write(
            request["system"].as_str().unwrap(),
            &history,
            request["input"].as_str().unwrap(),
            None,
            false,
            true,
        )
        .await
        .unwrap();
    std::fs::write(dir.join("result.json"),serde_json::to_vec_pretty(&serde_json::json!({"narrative":out.value.narrative,"usage":out.usage,"duration_ms":out.metrics.duration_ms,"model":"gemini-3.8-flash","options_enabled":false,"thinking_enabled":true,"comparison_source":source,"added_instruction":extra})).unwrap()).unwrap();
    println!("{}", out.value.narrative);
}

#[tokio::test]
#[ignore = "paid 2x2x2 Gemini intensity/surprise/participation probe; key via stdin"]
async fn azuki_intensity_surprise_matrix() {
    use futures::{StreamExt, stream};
    let mut key = String::new();
    std::io::stdin().read_line(&mut key).unwrap();
    assert!(!key.trim().is_empty());
    let source = "/tmp/nekos-azuki-partner-nXMQD2/request.json";
    let original: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(source).unwrap()).unwrap();
    let root = tempfile::Builder::new()
        .prefix("nekos-azuki-matrix-")
        .tempdir()
        .unwrap()
        .keep();
    println!("ARTIFACT_DIR={}", root.display());
    let writer = GeminiWriterClient::new_with_network(
        key.trim().into(),
        "https://generativelanguage.googleapis.com/v1beta",
        "gemini-3.8-flash",
        1,
        None,
        None,
    )
    .unwrap();
    let mut cases = vec![];
    for intensity in ["low", "high"] {
        for surprise in ["low", "high"] {
            for relation in ["interaction", "participation"] {
                cases.push((intensity, surprise, relation));
            }
        }
    }
    let results=stream::iter(cases).map(|(intensity,surprise,relation)| {
        let writer=&writer; let root=&root; let original=&original;
        async move {
            let id=format!("{intensity}-{surprise}-{relation}");
            let partner=if relation=="interaction" {"请让红豆与巧克力产生互动。"} else {"请在红豆体现感官探索时，让巧克力参与其中。"};
            let strength=if intensity=="low" {"目标情绪强度：低。人物感受与反应保持轻微、平和。"} else {"目标情绪强度：高。让这段局部互动中的人物产生强烈而可辨认的感受，并实际影响其行动或回应。"};
            let unexpected=if surprise=="low" {"目标意外程度：低。让互动顺着现场已经建立的预期展开，不刻意引入出乎意料的发展。"} else {"目标意外程度：高。让互动出现明显出乎人物预料的发展；这个发展仍须与已有事实及人设相容。"};
            let extra=format!("本轮额外要求：红豆已抽中的人设侧面仍为“感官探索”，{partner}具体行为、刺激、回应与后果由你自行创造；不改变其他已抽中的人设方向。\n{strength}\n{unexpected}");
            let mut request=original.clone();
            let old=original["intervention"].as_str().unwrap();
            assert_eq!(original["input"].as_str().unwrap().matches(old).count(),1);
            request["input"]=serde_json::json!(original["input"].as_str().unwrap().replacen(old,&extra,1));
            request["intervention"]=serde_json::json!(extra);
            let dir=root.join(&id); std::fs::create_dir(&dir).unwrap();
            std::fs::write(dir.join("request.json"),serde_json::to_vec_pretty(&request).unwrap()).unwrap();
            let history:Vec<WriterContent>=serde_json::from_value(request["history"].clone()).unwrap();
            let result=writer.write(request["system"].as_str().unwrap(),&history,request["input"].as_str().unwrap(),None,false,true).await;
            let result=match result {
                Ok(out)=>serde_json::json!({"case":id,"success":true,"narrative":out.value.narrative,"usage":out.usage,"duration_ms":out.metrics.duration_ms}),
                Err(e)=>serde_json::json!({"case":id,"success":false,"error":e.to_string()}),
            };
            std::fs::write(dir.join("result.json"),serde_json::to_vec_pretty(&result).unwrap()).unwrap();
            println!("CASE={} SUCCESS={}",id,result["success"]);
            result
        }
    }).buffer_unordered(2).collect::<Vec<_>>().await;
    std::fs::write(root.join("results.json"),serde_json::to_vec_pretty(&serde_json::json!({"model":"gemini-3.8-flash","options_enabled":false,"thinking_enabled":true,"samples_per_cell":1,"corrector":false,"source":source,"results":results})).unwrap()).unwrap();
    assert!(
        results.iter().all(|r| r["success"] == true),
        "inspect saved errors"
    );
}

#[tokio::test]
#[ignore = "paid isolated Gemini wording comparison; key via stdin"]
async fn azuki_interaction_without_direct_probe() {
    replay_partner_wording("请让红豆与巧克力产生互动。", "nekos-azuki-interaction-").await;
}

#[tokio::test]
#[ignore = "paid isolated Gemini participation comparison; key via stdin"]
async fn azuki_chocola_participation_probe() {
    replay_partner_wording(
        "请在红豆体现感官探索时，让巧克力参与其中。",
        "nekos-azuki-participation-",
    )
    .await;
}

async fn replay_partner_wording(to: &str, prefix: &str) {
    let mut key = String::new();
    std::io::stdin().read_line(&mut key).unwrap();
    assert!(!key.trim().is_empty());
    let source = "/tmp/nekos-azuki-partner-nXMQD2/request.json";
    let mut request: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(source).unwrap()).unwrap();
    let before = request["input"].as_str().unwrap();
    let from = "请让红豆与巧克力产生直接互动。";
    assert_eq!(before.matches(from).count(), 1);
    request["input"] = serde_json::json!(before.replacen(from, to, 1));
    request["intervention"] = serde_json::json!(
        request["intervention"]
            .as_str()
            .unwrap()
            .replacen(from, to, 1)
    );
    let dir = tempfile::Builder::new()
        .prefix(prefix)
        .tempdir()
        .unwrap()
        .keep();
    std::fs::write(
        dir.join("request.json"),
        serde_json::to_vec_pretty(&request).unwrap(),
    )
    .unwrap();
    println!("ARTIFACT_DIR={}", dir.display());
    let history: Vec<WriterContent> = serde_json::from_value(request["history"].clone()).unwrap();
    let writer = GeminiWriterClient::new_with_network(
        key.trim().into(),
        "https://generativelanguage.googleapis.com/v1beta",
        "gemini-3.8-flash",
        1,
        None,
        None,
    )
    .unwrap();
    let out = writer
        .write(
            request["system"].as_str().unwrap(),
            &history,
            request["input"].as_str().unwrap(),
            None,
            false,
            true,
        )
        .await
        .unwrap();
    std::fs::write(dir.join("result.json"),serde_json::to_vec_pretty(&serde_json::json!({"narrative":out.value.narrative,"usage":out.usage,"duration_ms":out.metrics.duration_ms,"model":"gemini-3.8-flash","thinking_enabled":true,"options_enabled":false,"comparison_source":source})).unwrap()).unwrap();
    println!("{}", out.value.narrative);
}

#[tokio::test]
#[ignore = "paid isolated Gemini Writer sample; key via stdin, no production writes"]
async fn azuki_fixed_partner_probe() {
    let mut key = String::new();
    std::io::stdin().read_line(&mut key).unwrap();
    assert!(!key.trim().is_empty(), "key required on stdin");
    let db =
        Connection::open_with_flags(".nekos/nekos_v2", OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
    let sid = "01a0f651-a7ff-7f32-bbb5-d4d26f5fdb44";
    let (scene,canon,player):(String,String,String)=db.query_row("SELECT sc.context,coalesce(c.natural_language_text,sc.character_canon,''),s.player_character FROM sessions s LEFT JOIN scenes sc ON sc.id=s.scene_id LEFT JOIN character_canon c ON c.session_id=s.id WHERE s.id=?1",[sid],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?))).unwrap();
    let mut stmt=db.prepare("SELECT t.user_input,t.end_time,n.natural_language_text,w.content_json FROM turns t JOIN narrative_outputs n ON n.turn_id=t.id LEFT JOIN writer_responses w ON w.turn_id=t.id AND w.model='gemini-3.8-flash' WHERE t.session_id=?1 AND t.turn_sequence<18 ORDER BY t.turn_sequence").unwrap();
    let rows = stmt
        .query_map([sid], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, Option<String>>(3)?,
            ))
        })
        .unwrap();
    let mut history = vec![];
    let mut now = String::new();
    for row in rows {
        let (input, end, narrative, response) = row.unwrap();
        history.push(WriterContent::user_text(format!(
            "## 已提交回合\n\n### 用户输入\n\n{input}\n\n### 回合结束时间\n\n{end}"
        )));
        history.push(
            response
                .map_or_else(
                    || WriterContent::model_text(narrative),
                    |s| serde_json::from_str::<WriterContent>(&s).unwrap(),
                )
                .without_thought_signatures(),
        );
        now = end;
    }
    assert_eq!(history.len(), 34);
    let prefix = format!(
        "## 主控人物\n\n{player}\n\n## Session 追加设定（可选）\n\n{canon}\n\n## 场景前情\n\n{scene}"
    );
    let first = history[0].parts[0]["text"].as_str().unwrap().to_owned();
    history[0].parts[0]["text"] = serde_json::json!(format!("{prefix}\n\n{first}"));
    let (input,snapshot,background,original):(String,String,String,String)=db.query_row("SELECT t.user_input,a.state_json,s.output,n.natural_language_text FROM turns t JOIN activity_snapshots a ON a.turn_id=t.id JOIN generation_attempts g ON g.linked_turn_id=t.id JOIN generation_stages s ON s.attempt_id=g.id AND s.stage='background_update' JOIN narrative_outputs n ON n.turn_id=t.id WHERE t.session_id=?1 AND t.turn_sequence=18",[sid],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?))).unwrap();
    let state: ActivityState = serde_json::from_str(&snapshot).unwrap();
    let background: serde_json::Value = serde_json::from_str(&background).unwrap();
    let b = &background["background_pipeline"]["background"];
    let view = serde_json::json!({"current_time":b["target_time"],"foreground":b["foreground"],"visible_changes":b["visible"],"drama_directions":state.drama_v2.as_ref().unwrap().writer_brief(18),"boundary":"未选人物仍可参与。后台变化已发生，仅可感知部分能进入正文；不重新表演离屏经过。先承接玩家，不代替玩家决定。没有背景更新不表示人物冻结。创作方向结束不取消事实与承诺。"});
    let extra = "本轮额外要求：红豆已抽中的人设侧面仍为“感官探索”，请让红豆与巧克力产生直接互动。具体行为、刺激、回应与后果由你自行创造；不改变其他已抽中的人设方向。";
    let target = b["target_time"].as_str().unwrap();
    let request = format!(
        "## 当前时间\n\n{now}\n\n## 本轮用户输入\n\n{input}\n\n## 任务\n\n依系统指令生成下一互动拍。\n\n## 后台已发生的可感知变化与独立 Drama 方向\n{view}\n\n## 本轮计时契约\n上一提交时间：{now}。Planner 已结算至：{target}。正文计时起点（narrative_start_time）：{target}。此前的跳时及活动已结算，不重复计入 elapsed_minutes。\n\n## 单一实验干预\n{extra}"
    );
    let prompts = PromptConfig::load(std::path::Path::new("prompts.toml")).unwrap();
    let system = render_player_character(&prompts.writer.instructions, &player);
    let dir = tempfile::Builder::new()
        .prefix("nekos-azuki-partner-")
        .tempdir()
        .unwrap()
        .keep();
    std::fs::write(dir.join("request.json"),serde_json::to_vec_pretty(&serde_json::json!({"source_session":sid,"turn":18,"history_turns":17,"system":system,"history":history,"input":request,"intervention":extra,"original_final":original})).unwrap()).unwrap();
    println!("ARTIFACT_DIR={}", dir.display());
    let writer = GeminiWriterClient::new_with_network(
        key.trim().into(),
        "https://generativelanguage.googleapis.com/v1beta",
        "gemini-3.8-flash",
        1,
        None,
        None,
    )
    .unwrap();
    let result = writer
        .write(
            &system,
            &history,
            &request,
            None,
            prompts.writer.options_enabled,
            prompts.writer.thinking_enabled,
        )
        .await;
    match result {
        Ok(out) => {
            std::fs::write(dir.join("result.json"),serde_json::to_vec_pretty(&serde_json::json!({"narrative":out.value.narrative,"usage":out.usage,"duration_ms":out.metrics.duration_ms})).unwrap()).unwrap();
            println!("{}", out.value.narrative);
        }
        Err(error) => panic!("probe failed: {error}"),
    }
}
