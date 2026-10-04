use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::time::Instant;

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct RepetitionDimension {
    status: String,
    recurring_patterns: Vec<String>,
    changes: Vec<String>,
    limits: String,
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct FourDimensionCase {
    case_id: String,
    expression: RepetitionDimension,
    persona_facets: RepetitionDimension,
    interaction_topology: RepetitionDimension,
    scene_focus: RepetitionDimension,
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct FourDimensionReview {
    cases: Vec<FourDimensionCase>,
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct StatusOnlyDimension {
    status: String,
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct StatusOnlyCase {
    case_id: String,
    expression: StatusOnlyDimension,
    persona_facets: StatusOnlyDimension,
    interaction_topology: StatusOnlyDimension,
    scene_focus: StatusOnlyDimension,
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct StatusOnlyReview {
    cases: Vec<StatusOnlyCase>,
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
enum BinaryStatus {
    MostlyRepeating,
    MostlyChanging,
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct BinaryDimension {
    status: BinaryStatus,
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct BinaryCase {
    case_id: String,
    expression: BinaryDimension,
    persona_facets: BinaryDimension,
    interaction_topology: BinaryDimension,
    scene_focus: BinaryDimension,
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct BinaryReview {
    cases: Vec<BinaryCase>,
}

#[tokio::test]
#[ignore = "live 6sol binary repetition judgments; five calls, seven cases"]
async fn live_binary_repetition_probe() {
    use futures::{StreamExt, stream};
    let source = std::path::Path::new("/tmp/.tmp66Pn7J");
    let frozen = std::fs::read_to_string(source.join("instructions.txt")).unwrap();
    let instructions = frozen
        .replace(
            "，mixed表示固定与转换均有实质证据，insufficient_evidence表示不足以比较",
            "",
        )
        .replace(
            "mostly_repeating/mixed/mostly_changing/insufficient_evidence",
            "mostly_repeating/mostly_changing",
        );
    let instructions = format!(
        "{instructions}\n\n本次四个维度都必须二选一，只输出mostly_repeating或mostly_changing。mostly_repeating表示该维度主要延续此前模式，局部变化不足以改变主导模式；mostly_changing表示该维度的主导模式已有实质变化，保留部分惯常表现不妨碍这一判断。综合比较整个目标区间的跨轮表现，重视末尾趋势，但不能因最后一轮的小变化就覆盖此前模式。不要仅因同时有重复和变化证据就回避选择，应判断哪一方占主导。四维独立，不评价剧情好坏，不输出理由或额外字段。"
    );
    let dir = tempfile::tempdir().unwrap().keep();
    std::fs::write(dir.join("instructions.txt"), &instructions).unwrap();
    std::fs::write(dir.join("previous-instructions.txt"), &frozen).unwrap();
    std::fs::copy(
        source.join("persona-guide.md"),
        dir.join("persona-guide.md"),
    )
    .unwrap();
    let mut jobs = Vec::new();
    for name in ["batch-kmr", "case-a", "case-b", "case-c", "case-d"] {
        let request = std::fs::read_to_string(source.join(format!("{name}-request.json"))).unwrap();
        std::fs::write(dir.join(format!("{name}-request.json")), &request).unwrap();
        jobs.push((name, request));
    }
    println!("BINARY_REPETITION_DIR={}", dir.display());
    let client = crate::codex_app_server::CodexAppServerClient::new(
        crate::storage::Storage::open(dir.join("probe.sqlite"))
            .await
            .unwrap(),
        "codex".into(),
        "gpt-6-sol".into(),
        "medium".into(),
        String::new(),
    )
    .unwrap();
    let outcomes:Vec<bool>=stream::iter(jobs).map(|(name,request)|{
        let (client,dir,instructions)=(&client,&dir,&instructions);
        async move {
            let at=Instant::now();
            let result=client.direct_structured::<BinaryReview>(instructions,&request).await;
            let record=match result {
                Ok(out)=>json!({"model":"gpt-6-sol","effort":"medium","elapsed_ms":at.elapsed().as_millis(),"result":out.value,"usage":out.usage}),
                Err(e)=>json!({"error":e.to_string(),"elapsed_ms":at.elapsed().as_millis()}),
            };
            std::fs::write(dir.join(format!("{name}-result.json")),serde_json::to_string_pretty(&record).unwrap()).unwrap();
            println!("BINARY_REPETITION_RESULT={record}");
            record.get("error").is_none()
        }
    }).buffer_unordered(4).collect().await;
    assert!(outcomes.into_iter().all(|ok| ok));
}

#[tokio::test]
#[ignore = "live 6sol cross-turn functional topology definition; five calls, seven cases"]
async fn live_functional_topology_probe() {
    use futures::{StreamExt, stream};
    let old = "3. interaction_topology 人物互动拓扑：谁对谁发起什么，谁承接、阻碍、协助或点评；观察人物之间的主动权、作用和对象是否变化，不仅统计说话人数或顺序。";
    let new = "3. interaction_topology 人物互动拓扑：专指跨轮功能分配，不是单轮谁向谁说话的连接图。比较各人物在目标区间及临近末尾持续承担什么功能：谁提出并追求自己的欲望、发起或实施行动、制造局面，谁参与共同实践或竞争，谁主要承接、协助、阻碍、解释或点评；角色可同时有多个功能。判断这些功能是否长期固定分配给同一批人物，或已有正文中的实际功能转移、扩展与互换。换话题、换说话对象、发言先后改变、玩家插入问题或触碰，本身不算功能分配改变；应检查这些变化是否真的改变了人物承担的功能。玩家引导产生的真实功能改变同样计入，不要求必须NPC自发。不要把所有有台词者都算作主动者，也不要把不同的实际角色功能压成笼统的‘大家互动’。以跨轮反复承担的功能及末尾趋势为主，不用一次短暂例外自动抵消长期固定；也不要因关系或共同活动没变就否认已发生的功能转换。mostly_repeating表示主要人物的跨轮功能分配大体固定，mostly_changing表示主要功能分配明显转换，mixed表示固定与转换均有实质证据，insufficient_evidence表示不足以比较。";
    let frozen = std::fs::read_to_string("/tmp/.tmpYe2fTV/instructions.txt").unwrap();
    assert_eq!(frozen.matches(old).count(), 1);
    let instructions = frozen.replace(old, new);
    let dir = tempfile::tempdir().unwrap().keep();
    std::fs::write(dir.join("instructions.txt"), &instructions).unwrap();
    std::fs::write(dir.join("previous-instructions.txt"), &frozen).unwrap();
    std::fs::copy(
        "/tmp/.tmpYe2fTV/persona-guide.md",
        dir.join("persona-guide.md"),
    )
    .unwrap();
    let mut jobs = Vec::new();
    for (name, path) in [
        ("batch-kmr", "/tmp/.tmpYe2fTV/request.json"),
        ("case-a", "/tmp/.tmpYc57hh/case-a-request.json"),
        ("case-b", "/tmp/.tmpYc57hh/case-b-request.json"),
        ("case-c", "/tmp/.tmpYc57hh/case-c-request.json"),
        ("case-d", "/tmp/.tmpYc57hh/case-d-request.json"),
    ] {
        let request = std::fs::read_to_string(path).unwrap();
        std::fs::write(dir.join(format!("{name}-request.json")), &request).unwrap();
        jobs.push((name, request));
    }
    println!("FUNCTIONAL_TOPOLOGY_DIR={}", dir.display());
    let client = crate::codex_app_server::CodexAppServerClient::new(
        crate::storage::Storage::open(dir.join("probe.sqlite"))
            .await
            .unwrap(),
        "codex".into(),
        "gpt-6-sol".into(),
        "medium".into(),
        String::new(),
    )
    .unwrap();
    let outcomes:Vec<bool>=stream::iter(jobs).map(|(name,request)|{
        let (client,dir,instructions)=(&client,&dir,&instructions);
        async move {
            let at=Instant::now();
            let result=client.direct_structured::<StatusOnlyReview>(instructions,&request).await;
            let record=match result {
                Ok(out)=>json!({"model":"gpt-6-sol","effort":"medium","elapsed_ms":at.elapsed().as_millis(),"result":out.value,"usage":out.usage}),
                Err(e)=>json!({"error":e.to_string(),"elapsed_ms":at.elapsed().as_millis()}),
            };
            std::fs::write(dir.join(format!("{name}-result.json")),serde_json::to_string_pretty(&record).unwrap()).unwrap();
            println!("FUNCTIONAL_TOPOLOGY_RESULT={record}");
            record.get("error").is_none()
        }
    }).buffer_unordered(4).collect().await;
    assert!(outcomes.into_iter().all(|ok| ok));
}

const MORE_CASE_SOURCES: [(&str, &str, &str, i32, i32, i32); 4] = [
    (
        "case-a",
        ".nekos/nekos.sqlite3",
        "01a0b82e-6bf6-7d10-a7f3-2152e1ef82a2",
        96,
        98,
        106,
    ),
    (
        "case-b",
        ".nekos/nekos_v2",
        "01a0e6d7-17b4-7f53-9696-bec5ecc7eba9",
        14,
        16,
        24,
    ),
    (
        "case-c",
        ".nekos/nekos.sqlite3",
        "01a0b82e-6bf6-7d10-a7f3-2152e1ef82a2",
        127,
        129,
        134,
    ),
    (
        "case-d",
        ".nekos/nekos_v2",
        "01a0f43a-6604-7cb2-87b2-bad5a3055bf7",
        21,
        23,
        32,
    ),
];

#[tokio::test]
#[ignore = "live 6sol paired output ablation on four new excerpts; eight calls"]
async fn live_more_cases_repetition_probe() {
    use futures::{StreamExt, stream};
    use tokio_rusqlite::rusqlite::{self, Connection, OpenFlags};
    let full = std::fs::read_to_string("/tmp/.tmpWDualS/instructions.txt").unwrap();
    let short = std::fs::read_to_string("/tmp/.tmpYe2fTV/instructions.txt").unwrap();
    let dir = tempfile::tempdir().unwrap().keep();
    std::fs::write(dir.join("full-instructions.txt"), &full).unwrap();
    std::fs::write(dir.join("status-instructions.txt"), &short).unwrap();
    std::fs::copy(
        "/tmp/.tmpWDualS/persona-guide.md",
        dir.join("persona-guide.md"),
    )
    .unwrap();
    let sources = MORE_CASE_SOURCES;
    std::fs::write(
        dir.join("sources.json"),
        serde_json::to_string_pretty(&sources).unwrap(),
    )
    .unwrap();
    let mut jobs = Vec::new();
    for (id, db, session, start, target_start, end) in sources {
        let conn = Connection::open_with_flags(db, OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
        let history: Vec<serde_json::Value> = conn.prepare("SELECT t.turn_sequence,t.user_input,n.natural_language_text FROM turns t JOIN narrative_outputs n ON n.turn_id=t.id WHERE t.session_id=?1 AND t.turn_sequence BETWEEN ?2 AND ?3 ORDER BY t.turn_sequence").unwrap()
            .query_map(rusqlite::params![session, start, end], |r| Ok(json!({"turn":r.get::<_,i64>(0)?,"user_input":r.get::<_,String>(1)?,"narrative":r.get::<_,String>(2)?}))).unwrap().collect::<std::result::Result<_,_>>().unwrap();
        assert_eq!(history.len(), (end - start + 1) as usize);
        let request=serde_json::to_string_pretty(&json!({"cases":[{"case_id":id,"target_start":target_start,"target_end":end,"history":history}]})).unwrap();
        std::fs::write(dir.join(format!("{id}-request.json")), &request).unwrap();
        for mode in ["full", "status"] {
            jobs.push((id, mode, request.clone()));
        }
    }
    println!("MORE_CASES_DIR={}", dir.display());
    let client = crate::codex_app_server::CodexAppServerClient::new(
        crate::storage::Storage::open(dir.join("probe.sqlite"))
            .await
            .unwrap(),
        "codex".into(),
        "gpt-6-sol".into(),
        "medium".into(),
        String::new(),
    )
    .unwrap();
    let started = Instant::now();
    let outcomes: Vec<bool> = stream::iter(jobs).map(|(id, mode, request)| {
        let (client, dir, full, short) = (&client, &dir, &full, &short);
        async move {
            let at=Instant::now();
            let record = if mode == "full" {
                match client.direct_structured::<FourDimensionReview>(full, &request).await {
                    Ok(out) => json!({"result":out.value,"usage":out.usage}),
                    Err(e) => json!({"error":e.to_string()}),
                }
            } else {
                match client.direct_structured::<StatusOnlyReview>(short, &request).await {
                    Ok(out) => json!({"result":out.value,"usage":out.usage}),
                    Err(e) => json!({"error":e.to_string()}),
                }
            };
            let record=json!({"case_id":id,"mode":mode,"model":"gpt-6-sol","effort":"medium","elapsed_ms":at.elapsed().as_millis(),"output":record});
            std::fs::write(dir.join(format!("{id}-{mode}-result.json")), serde_json::to_string_pretty(&record).unwrap()).unwrap();
            println!("MORE_CASE_RESULT={record}");
            record["output"].get("error").is_none()
        }
    }).buffer_unordered(4).collect().await;
    std::fs::write(
        dir.join("summary.json"),
        serde_json::to_string_pretty(
            &json!({"elapsed_ms":started.elapsed().as_millis(),"success":outcomes}),
        )
        .unwrap(),
    )
    .unwrap();
    assert!(outcomes.into_iter().all(|ok| ok));
}

#[tokio::test]
#[ignore = "live 6sol status-only ablation against a frozen guided review"]
async fn live_status_only_repetition_probe() {
    let source = std::path::PathBuf::from(std::env::var("NEKOS_STATUS_SOURCE").unwrap());
    let request = std::fs::read_to_string(source.join("request.json")).unwrap();
    let frozen = std::fs::read_to_string(source.join("instructions.txt")).unwrap();
    let old = "每项独立填写 status（mostly_repeating/mixed/mostly_changing/insufficient_evidence）、recurring_patterns、changes、limits。";
    assert_eq!(frozen.matches(old).count(), 1);
    let instructions = format!("{}\n\n本次仅改变输出形式：每个维度只输出 status，删除 changes、limits、recurring_patterns，不输出解释或证据。前文关于引用轮号、指南条目、比较变化与重复、说明层级和局限的要求保留为判断依据，不再要求写到输出中。判断标准、人物指南、目标区间不变。", frozen.replace(old, "每项独立填写 status（mostly_repeating/mixed/mostly_changing/insufficient_evidence），不包含其他字段。"));
    let dir = tempfile::tempdir().unwrap().keep();
    std::fs::write(dir.join("request.json"), &request).unwrap();
    std::fs::write(dir.join("instructions.txt"), &instructions).unwrap();
    std::fs::copy(
        source.join("persona-guide.md"),
        dir.join("persona-guide.md"),
    )
    .unwrap();
    println!("STATUS_ONLY_DIR={}", dir.display());
    let client = crate::codex_app_server::CodexAppServerClient::new(
        crate::storage::Storage::open(dir.join("probe.sqlite"))
            .await
            .unwrap(),
        "codex".into(),
        "gpt-6-sol".into(),
        "medium".into(),
        String::new(),
    )
    .unwrap();
    let at = Instant::now();
    let result = client
        .direct_structured::<StatusOnlyReview>(&instructions, &request)
        .await;
    let record = match result {
        Ok(out) => {
            json!({"model":"gpt-6-sol","effort":"medium","elapsed_ms":at.elapsed().as_millis(),"result":out.value,"usage":out.usage})
        }
        Err(e) => json!({"error":e.to_string(),"elapsed_ms":at.elapsed().as_millis()}),
    };
    std::fs::write(
        dir.join("result.json"),
        serde_json::to_string_pretty(&record).unwrap(),
    )
    .unwrap();
    println!("STATUS_ONLY_RESULT={record}");
    assert!(record.get("error").is_none());
}

#[tokio::test]
#[ignore = "live 6sol four-dimensional repetition analysis; one call"]
async fn live_four_dimension_repetition_probe() {
    let request =
        std::fs::read_to_string(std::env::var("NEKOS_REPETITION_SOURCE").unwrap()).unwrap();
    let input: serde_json::Value = serde_json::from_str(&request).unwrap();
    assert_eq!(input["cases"].as_array().unwrap().len(), 3);
    let instructions = "你是互动视觉小说的文本分析者，不是编剧或调度器。仅依据各案例给出的玩家输入和已提交正文，分析目标区间，前置轮仅作背景。各案例相互独立，未提供的后续未知。分别分析四个维度：1. expression 人物表达方式：措辞、句式、语气、动作姿态、笑话或修辞手法是否重复；换了表达内容不自动意味着表达方式变化。2. persona_facets 人物展现的人设侧面：文本实际展现的欲望、兴趣、性格侧面、认知倾向是否重复；分析展现而非原作人设真伪，不从未提供的指南推断，也不把同一愿望的不同措辞当成新侧面。3. interaction_topology 人物互动拓扑：谁对谁发起什么，谁承接、阻碍、协助或点评；观察人物之间的主动权、作用和对象是否变化，不仅统计说话人数或顺序。4. scene_focus 当前场景焦点：文本注意力持续集中在哪个对象、问题或共同活动；不是场景地点，也不只是发言人物，区分较大活动与局部注意对象，说明你采用的层级。每项独立填写 status（mostly_repeating/mixed/mostly_changing/insufficient_evidence）、recurring_patterns、changes、limits。人物层面的维度请在证据中点名人物，避免把所有人概括成同一趋势。每条重复或变化证据注明实际轮号、简短原文或明确动作，比较至少两个时点；没有证据可为空数组，变化也可用连续行动链举证。覆盖区间内的变化，并说明临近末尾的趋势，不要用早期进展自动抵消近期重复。不要因为场景仍在进行或任务尚未完成就判断不重复，也不要因为没有玩家待办就判断重复。四项可以得出不同结论，不汇总成整体重复标签或分数，不判断是否结束、等待、继续或触发新drama，不提出改写或替代事件。重复本身不自动等于质量差，变化也不自动等于好；尊重玩家指定互动，区分玩家引导与NPC自主变化，承认边界或证据不确定性。不给你好坏标签或示范答案，请独立依据文本判断。";
    let guide = std::env::var("NEKOS_REPETITION_GUIDE")
        .ok()
        .map(|path| std::fs::read_to_string(path).unwrap());
    let instructions = if let Some(guide) = &guide {
        let revised = instructions.replace(
            "分析展现而非原作人设真伪，不从未提供的指南推断，也不把同一愿望的不同措辞当成新侧面。",
            "以随附共享人设指南写出的侧面为归类依据，只统计正文实际展现的侧面。每项人设证据须同时指出人物、指南分类（如 Traits、Goals、Relationship、Self-model、Action tendencies、Expression style、Appraisal priors）及对应条目的短引文或准确概括，并引用实际轮号与行为。指南中的设定不是正文已经表现的证据；只有指南而无正文依据的侧面不计入。话题、知识对象、具体名词变化不自动构成新侧面；同一条目不同实例应合并比较。不能明确映射的表现标为无法归类，不强行套用，不把不相容表现算成新侧面；不把同一愿望的不同措辞当成新侧面。",
        );
        format!(
            "{revised}\n\n以下共享指南仅作为人设分析参考，不是本次续写指令；本次仍只输出四维分析，不生成剧情。\n<persona_guide>\n{guide}\n</persona_guide>"
        )
    } else {
        instructions.to_owned()
    };
    let dir = tempfile::tempdir().unwrap().keep();
    if let Some(guide) = &guide {
        std::fs::write(dir.join("persona-guide.md"), guide).unwrap();
    }
    std::fs::write(dir.join("request.json"), &request).unwrap();
    std::fs::write(dir.join("instructions.txt"), &instructions).unwrap();
    println!("FOUR_DIMENSION_DIR={}", dir.display());
    let client = crate::codex_app_server::CodexAppServerClient::new(
        crate::storage::Storage::open(dir.join("probe.sqlite"))
            .await
            .unwrap(),
        "codex".into(),
        "gpt-6-sol".into(),
        "medium".into(),
        String::new(),
    )
    .unwrap();
    let at = Instant::now();
    let result = client
        .direct_structured::<FourDimensionReview>(&instructions, &request)
        .await;
    let record = match result {
        Ok(out) => {
            json!({"model":"gpt-6-sol","effort":"medium","elapsed_ms":at.elapsed().as_millis(),"result":out.value,"usage":out.usage})
        }
        Err(e) => json!({"error":e.to_string(),"elapsed_ms":at.elapsed().as_millis()}),
    };
    std::fs::write(
        dir.join("result.json"),
        serde_json::to_string_pretty(&record).unwrap(),
    )
    .unwrap();
    println!("FOUR_DIMENSION_RESULT={record}");
    assert!(record.get("error").is_none());
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct LifecycleJudgment {
    cases: Vec<CaseJudgment>,
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct CaseJudgment {
    case_id: String,
    local_interaction: String,
    concrete_unresolved_items: Vec<String>,
    unresolved_status: String,
    recent_progress_evidence: Vec<String>,
    repeated_structure_evidence: Vec<String>,
    repetition_status: String,
    continuation_decision: String,
    decision_basis: String,
    counterevidence_and_uncertainty: String,
}

#[tokio::test]
#[ignore = "live Opus and 6sol lifecycle judgments; one call per model"]
async fn live_drama_lifecycle_judgment_probe() {
    let instructions = "你是互动视觉小说的局部互动生命周期核查者，不是编剧。仅依据各案例给出的玩家输入和已提交正文，在最后一轮这个边界判断，不假设未来剧情。三个案例相互独立。不给你先前好坏评价、导演计划、人设抽签或原模型信息。不要续写、设计替代剧情或作原作考据。任务是区分：是否仍有尚未解决的具体互动，以及近期是否只是同一种互动结构继续生成内容。这是两个独立问题，可能同时成立；长期愿望尚在不自动表示局部互动未结束，新话题或新措辞也不自动表示推进。反之，安静、等待、稳定分工、重复笑点不自动等于无效；尊重玩家明确指定或持续维持的互动，不把空输入当同意或拒绝。具体未决事项应指出谁在等谁的什么行动或哪件已发生事件的哪项后果未处理；没有则空数组。区分正在实现的后果、可保留的余波、未来可能性，不能把随口玩笑变成必须兑现的承诺。为每案分别填写 unresolved_status（open/closed/uncertain），repetition_status（progressing/mixed/repeating/uncertain），continuation_decision（continue/wait/allow_new_direction/uncertain）。allow_new_direction只表示本段不必继续占据创作方向，不撤销既有愿望、承诺或玩家边界；wait不要求反复描写等待。说明决策依据和反证，每条证据给出实际轮号及短引用或动作。可以不同意某段重复，不为满足测试而强行找问题。不做数值评分。";
    let source_dir = std::env::var("NEKOS_REVIEW_SOURCE").unwrap();
    let mut cases = Vec::new();
    for (id, end) in [("case-k", 174), ("case-m", 32), ("case-r", 149)] {
        let mut case: serde_json::Value = serde_json::from_str(
            &std::fs::read_to_string(format!("{source_dir}/{id}-request.json")).unwrap(),
        )
        .unwrap();
        case["history"]
            .as_array_mut()
            .unwrap()
            .retain(|t| t["turn"].as_i64().unwrap() <= end);
        case["target_end"] = json!(end);
        cases.push(case);
    }
    let request = serde_json::to_string_pretty(&json!({"cases":cases})).unwrap();
    let dir = tempfile::tempdir().unwrap().keep();
    std::fs::write(dir.join("instructions.txt"), instructions).unwrap();
    std::fs::write(dir.join("request.json"), &request).unwrap();
    println!("LIFECYCLE_PROBE_DIR={}", dir.display());
    let key = std::env::var("OPENROUTER_API_KEY")
        .ok()
        .filter(|s| !s.is_empty())
        .or_else(|| {
            dotenvy::from_path_iter(".env")
                .ok()?
                .filter_map(Result::ok)
                .find(|(k, _)| k == "OPENROUTER_API_KEY")
                .map(|(_, v)| v)
        })
        .expect("OPENROUTER_API_KEY required");
    let opus = super::OpenRouterWriterClient::new(
        key,
        "https://openrouter.ai/api/v1",
        "anthropic/claude-opus-4.6".into(),
        "anthropic".into(),
        "medium".into(),
        1,
    )
    .unwrap();
    let sol = crate::codex_app_server::CodexAppServerClient::new(
        crate::storage::Storage::open(dir.join("probe.sqlite"))
            .await
            .unwrap(),
        "codex".into(),
        "gpt-6-sol".into(),
        "medium".into(),
        String::new(),
    )
    .unwrap();
    let started = Instant::now();
    let (a, b) = tokio::join!(
        async {
            let at = Instant::now();
            (
                opus.generate::<LifecycleJudgment>(
                    instructions,
                    &[],
                    &request,
                    true,
                    "lifecycle_judgment",
                )
                .await,
                at.elapsed().as_millis(),
            )
        },
        async {
            let at = Instant::now();
            (
                sol.direct_structured::<LifecycleJudgment>(instructions, &request)
                    .await,
                at.elapsed().as_millis(),
            )
        }
    );
    let mut ok = true;
    for (name, (result, ms)) in [("opus", a), ("sol", b)] {
        let record = match result {
            Ok(out) => json!({"model":name,"elapsed_ms":ms,"result":out.value,"usage":out.usage}),
            Err(e) => {
                ok = false;
                json!({"model":name,"elapsed_ms":ms,"error":e.to_string()})
            }
        };
        std::fs::write(
            dir.join(format!("{name}-result.json")),
            serde_json::to_string_pretty(&record).unwrap(),
        )
        .unwrap();
        println!("LIFECYCLE_RESULT={record}");
    }
    println!("LIFECYCLE_ELAPSED_MS={}", started.elapsed().as_millis());
    assert!(ok);
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct DramaOutlineBeat {
    persona_basis: String,
    action: String,
    interaction_outline: Vec<String>,
    carry_forward: String,
}

#[tokio::test]
#[ignore = "live Opus breakfast design; two independent four-turn outline branches"]
async fn live_opus_breakfast_outline_probe() {
    let source_dir = std::path::PathBuf::from(std::env::var("NEKOS_PROBE_SOURCE").unwrap());
    let source_text = std::fs::read_to_string(source_dir.join("source.json")).unwrap();
    let source: serde_json::Value = serde_json::from_str(&source_text).unwrap();
    assert_eq!(source["history"].as_array().unwrap().len(), 6);
    assert_eq!(source["history"][5]["turn"], 6);
    let frozen = std::fs::read_to_string(source_dir.join("instructions.txt")).unwrap();
    assert!(frozen.contains("自行从在场人物的既有人设中选择"));
    let instructions = format!(
        "{}\n\n本实验的输出形式调整：这是戏剧设计实验，只输出当前一轮的互动大纲，不写长篇演出正文。前文涉及 narrative、逐句对白和动作块格式的要求在本实验中不适用。persona_basis 先说明自行选用的人设侧面，action 写具体行动入口，interaction_outline 按发生顺序列出当前一轮的具体互动与反应，carry_forward 仅记录本轮大纲中已实际展开的结果和未决事项。每次只设计当前一轮，不提前列完四轮剧情；下一次将承接本分支此前的大纲，相当于这些 NPC 行动在实验中已经发生。玩家四轮均没有新增实质输入，不是同意、拒绝或新增动作。不要把未来可能性当成已经发生。无需评分、无需多个备选，不提供人物组合或桥段示例。",
        frozen.replace(
            "然后用 narrative 演出",
            "然后用 interaction_outline 列出当前一轮的具体互动过程"
        )
    );
    let model = "anthropic/claude-opus-4.6";
    let client = super::OpenRouterWriterClient::new(
        std::env::var("OPENROUTER_API_KEY").expect("OPENROUTER_API_KEY required"),
        "https://openrouter.ai/api/v1",
        model.into(),
        "anthropic".into(),
        "medium".into(),
        1,
    )
    .unwrap();
    let dir = tempfile::tempdir().unwrap().keep();
    std::fs::write(dir.join("instructions.txt"), &instructions).unwrap();
    std::fs::write(dir.join("source.json"), &source_text).unwrap();
    std::fs::write(dir.join("frozen-instructions.txt"), &frozen).unwrap();
    println!("OPUS_OUTLINE_DIR={}", dir.display());
    let started = Instant::now();
    let runs = ["branch-a", "branch-b"].map(|branch| {
        let (client, dir, instructions, source) = (&client, &dir, &instructions, &source);
        async move {
            let mut generated = Vec::new();
            for turn in 1..=4 {
                let request = serde_json::to_string_pretty(&json!({
                    "scene":source["scene"], "committed_history":source["history"],
                    "experiment_history":generated,"current_input":"","experiment_turn":turn
                })).unwrap();
                std::fs::write(dir.join(format!("{branch}-{turn}-request.json")), &request).unwrap();
                let at = Instant::now();
                let result = tokio::time::timeout(std::time::Duration::from_secs(240),
                    client.generate::<DramaOutlineBeat>(instructions, &[], &request, true, "drama_outline_beat")
                ).await;
                let record = match result {
                    Ok(Ok(out)) => json!({"branch":branch,"turn":turn,"model":model,"effort":"medium","elapsed_ms":at.elapsed().as_millis(),"result":out.value,"usage":out.usage}),
                    Ok(Err(e)) => json!({"branch":branch,"turn":turn,"error":e.to_string()}),
                    Err(_) => json!({"branch":branch,"turn":turn,"error":"240 second timeout"}),
                };
                std::fs::write(dir.join(format!("{branch}-{turn}-result.json")), serde_json::to_string_pretty(&record).unwrap()).unwrap();
                println!("OPUS_OUTLINE_RESULT={record}");
                if record.get("error").is_some() { return false; }
                generated.push(json!({"turn":turn,"user_input":"","result":record["result"]}));
            }
            true
        }
    });
    let results = futures::future::join_all(runs).await;
    std::fs::write(
        dir.join("summary.json"),
        serde_json::to_string_pretty(
            &json!({"elapsed_ms":started.elapsed().as_millis(),"success":results}),
        )
        .unwrap(),
    )
    .unwrap();
    assert!(results.into_iter().all(|v| v));
}
