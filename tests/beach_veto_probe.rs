use nekos::model_client::{GeminiWriterClient, WriterClient};
use rand::{Rng, SeedableRng, rngs::StdRng};
use serde_json::{Value, json};

fn save(dir: &std::path::Path, name: &str, value: &Value) {
    std::fs::write(dir.join(name), serde_json::to_vec_pretty(value).unwrap()).unwrap();
}

#[tokio::test]
#[ignore = "paid Gemini weak Azuki facet-only request at queue turn171"]
async fn park_queue_azuki_facet_only() {
    use nekos::runtime_types::WriterContent;
    let mut key = String::new();
    std::io::stdin().read_line(&mut key).unwrap();
    assert!(!key.trim().is_empty());
    let source = "/tmp/nekos-park-own-interest-only-t6J19l/request.json";
    let mut request: Value =
        serde_json::from_str(&std::fs::read_to_string(source).unwrap()).unwrap();
    let input = request["input"].as_str().unwrap();
    let context = input.split("承接当前排队场景，").next().unwrap();
    request["input"] = json!(format!(
        "{context}承接当前排队场景，让红豆展现‘享受玩笑、竞争和交换条件’这一人设侧面，具体表现由你决定。写下一拍正文。\n只使用当前场内人物：嘉祥、巧克力、香草、红豆。不召回或引入其他人物；枫和桂仍在湖边。不代写嘉祥新的行为、发言、内心或决定。"
    ));
    let history: Vec<WriterContent> = serde_json::from_value(request["history"].clone()).unwrap();
    let dir = tempfile::Builder::new()
        .prefix("nekos-park-azuki-facet-only-")
        .tempdir()
        .unwrap()
        .keep();
    save(&dir, "request.json", &request);
    save(
        &dir,
        "experiment.json",
        &json!({"source":source,"facet":"azuki_1","change":"replace event-opening and own-interest initiation requirements with show Azuki facet in next beat","corrector":false}),
    );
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
    save(
        &dir,
        "result.json",
        &json!({"narrative":out.value.narrative,"usage":out.usage,"duration_ms":out.metrics.duration_ms}),
    );
    println!("{}", out.value.narrative);
}

#[tokio::test]
#[ignore = "paid Gemini queue opening with own-interest initiator but no pattern avoidance"]
async fn park_queue_own_interest_only() {
    use nekos::runtime_types::WriterContent;
    let mut key = String::new();
    std::io::stdin().read_line(&mut key).unwrap();
    assert!(!key.trim().is_empty());
    let source = "/tmp/nekos-park-own-interest-opening-glllN0/request.json";
    let mut request: Value =
        serde_json::from_str(&std::fs::read_to_string(source).unwrap()).unwrap();
    let input = request["input"].as_str().unwrap();
    let removed = "本次不要以‘巧克力兴奋、香草和红豆点评她’的方式展开。";
    assert_eq!(input.matches(removed).count(), 1);
    request["input"] = json!(input.replace(removed, ""));
    let history: Vec<WriterContent> = serde_json::from_value(request["history"].clone()).unwrap();
    let dir = tempfile::Builder::new()
        .prefix("nekos-park-own-interest-only-")
        .tempdir()
        .unwrap()
        .keep();
    save(&dir, "request.json", &request);
    save(
        &dir,
        "comparison.json",
        &json!({"source":source,"only_change":"remove explicit old-pattern avoidance; retain user-specified own-interest initiation paragraph"}),
    );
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
    save(
        &dir,
        "result.json",
        &json!({"opening":out.value.narrative,"usage":out.usage,"duration_ms":out.metrics.duration_ms}),
    );
    println!("{}", out.value.narrative);
}

#[tokio::test]
#[ignore = "paid Gemini queue pattern avoidance only without own-interest direction"]
async fn park_queue_pattern_avoidance_only() {
    use nekos::runtime_types::WriterContent;
    let mut key = String::new();
    std::io::stdin().read_line(&mut key).unwrap();
    assert!(!key.trim().is_empty());
    let source = "/tmp/nekos-park-own-interest-opening-glllN0/request.json";
    let mut request: Value =
        serde_json::from_str(&std::fs::read_to_string(source).unwrap()).unwrap();
    let input = request["input"].as_str().unwrap();
    let removed = "让香草或红豆从自己的兴趣、愿望或当下感受出发，开始一件事情。";
    assert_eq!(input.matches(removed).count(), 1);
    request["input"] = json!(input.replace(removed, ""));
    let history: Vec<WriterContent> = serde_json::from_value(request["history"].clone()).unwrap();
    let dir = tempfile::Builder::new()
        .prefix("nekos-park-pattern-avoidance-only-")
        .tempdir()
        .unwrap()
        .keep();
    save(&dir, "request.json", &request);
    save(
        &dir,
        "comparison.json",
        &json!({"source":source,"only_change":"remove own-interest initiation instruction for Vanilla or Azuki; keep explicit pattern avoidance"}),
    );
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
    save(
        &dir,
        "result.json",
        &json!({"opening":out.value.narrative,"usage":out.usage,"duration_ms":out.metrics.duration_ms}),
    );
    println!("{}", out.value.narrative);
}

#[tokio::test]
#[ignore = "paid Gemini park opening breaking explicit Chocola-commentator pattern"]
async fn park_queue_own_interest_opening() {
    use nekos::runtime_types::WriterContent;
    let mut key = String::new();
    std::io::stdin().read_line(&mut key).unwrap();
    assert!(!key.trim().is_empty());
    let source = "/tmp/nekos-park-topology-present-only-lITJU2/request.json";
    let mut request: Value =
        serde_json::from_str(&std::fs::read_to_string(source).unwrap()).unwrap();
    let old = request["input"].as_str().unwrap();
    let context = old.split("基于多轮历史，提出").next().unwrap();
    request["input"] = json!(format!(
        "{context}承接当前排队场景，写一个可跨多个 beat 展开的事件开头。本次不要以‘巧克力兴奋、香草和红豆点评她’的方式展开。让香草或红豆从自己的兴趣、愿望或当下感受出发，开始一件事情。具体内容由你决定。\n只简要描述这一个事件开头，让人物实际开始行动；不写分析、后续反应链、完整大纲或结局。\n只使用当前场内人物：嘉祥、巧克力、香草、红豆。不召回或引入其他人物；枫和桂仍在湖边。不代写嘉祥新的行为、发言、内心或决定。"
    ));
    let history: Vec<WriterContent> = serde_json::from_value(request["history"].clone()).unwrap();
    let dir = tempfile::Builder::new()
        .prefix("nekos-park-own-interest-opening-")
        .tempdir()
        .unwrap()
        .keep();
    save(&dir, "request.json", &request);
    save(
        &dir,
        "comparison.json",
        &json!({"source":source,"change":"replace abstract topology requirement with explicit pattern avoidance and Vanilla or Azuki own-interest initiation; same history and participant restriction"}),
    );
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
    save(
        &dir,
        "result.json",
        &json!({"opening":out.value.narrative,"usage":out.usage,"duration_ms":out.metrics.duration_ms}),
    );
    println!("{}", out.value.narrative);
}

#[tokio::test]
#[ignore = "paid Gemini queue topology opening initiated specifically by Azuki"]
async fn park_queue_azuki_topology() {
    use nekos::runtime_types::WriterContent;
    let mut key = String::new();
    std::io::stdin().read_line(&mut key).unwrap();
    assert!(!key.trim().is_empty());
    let source = "/tmp/nekos-park-topology-present-only-lITJU2/request.json";
    let mut request: Value =
        serde_json::from_str(&std::fs::read_to_string(source).unwrap()).unwrap();
    request["input"] = json!(format!(
        "{}\n由红豆的行动发起这个事件，并改变当前人物的功能分配；红豆的具体行动由你选择。",
        request["input"].as_str().unwrap()
    ));
    let history: Vec<WriterContent> = serde_json::from_value(request["history"].clone()).unwrap();
    let dir = tempfile::Builder::new()
        .prefix("nekos-park-azuki-topology-")
        .tempdir()
        .unwrap()
        .keep();
    save(&dir, "request.json", &request);
    save(
        &dir,
        "comparison.json",
        &json!({"source":source,"only_change":"require Azuki action to initiate event and change functional roles"}),
    );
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
    save(
        &dir,
        "result.json",
        &json!({"opening":out.value.narrative,"usage":out.usage,"duration_ms":out.metrics.duration_ms}),
    );
    println!("{}", out.value.narrative);
}

#[tokio::test]
#[ignore = "paid Gemini topology opening replay restricted to current on-scene characters"]
async fn park_queue_topology_present_only() {
    use nekos::runtime_types::WriterContent;
    let mut key = String::new();
    std::io::stdin().read_line(&mut key).unwrap();
    assert!(!key.trim().is_empty());
    let source = "/tmp/nekos-park-queue-topology-opening-AXm3Nb/request.json";
    let mut request: Value =
        serde_json::from_str(&std::fs::read_to_string(source).unwrap()).unwrap();
    request["input"] = json!(format!(
        "{}\n只使用当前场内人物：嘉祥、巧克力、香草、红豆。不召回或引入其他人物；枫和桂仍在湖边。不代写嘉祥新的行为、发言、内心或决定。",
        request["input"].as_str().unwrap()
    ));
    let history: Vec<WriterContent> = serde_json::from_value(request["history"].clone()).unwrap();
    let dir = tempfile::Builder::new()
        .prefix("nekos-park-topology-present-only-")
        .tempdir()
        .unwrap()
        .keep();
    save(&dir, "request.json", &request);
    save(
        &dir,
        "comparison.json",
        &json!({"source":source,"only_change":"restrict participants to player, Chocola, Vanilla, Azuki; no arrivals"}),
    );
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
    save(
        &dir,
        "result.json",
        &json!({"opening":out.value.narrative,"usage":out.usage,"duration_ms":out.metrics.duration_ms}),
    );
    println!("{}", out.value.narrative);
}

#[tokio::test]
#[ignore = "paid Gemini park queue opening changing cross-turn character roles; full history"]
async fn park_queue_topology_change() {
    use nekos::runtime_types::WriterContent;
    let mut key = String::new();
    std::io::stdin().read_line(&mut key).unwrap();
    assert!(!key.trim().is_empty());
    let source = "/tmp/nekos-azuki-park-five-openings-y2Qaxm/request.json";
    let mut request: Value =
        serde_json::from_str(&std::fs::read_to_string(source).unwrap()).unwrap();
    let original = request["input"].as_str().unwrap();
    let context = original.split("红豆本次随机抽中的侧面：").next().unwrap();
    request["input"] = json!(format!(
        "{context}基于多轮历史，提出一个能够跨多个 beat 展开的事件开头，打破现有互动拓扑。这里的互动拓扑指跨轮的人物功能分配：谁发起、谁提出愿望或问题、谁回应、谁协助、谁点评等，而不只是说话对象或话题的变化。具体人物与事件由你选择，完整人设和已发生事实优先。\n只简要描述这一个事件开头，让人物实际开始行动；不写拓扑分析、后续反应链、完整大纲或结局。不要代写嘉祥新的行为、发言、内心或决定。"
    ));
    let history: Vec<WriterContent> = serde_json::from_value(request["history"].clone()).unwrap();
    let dir = tempfile::Builder::new()
        .prefix("nekos-park-queue-topology-opening-")
        .tempdir()
        .unwrap()
        .keep();
    save(&dir, "request.json", &request);
    save(
        &dir,
        "experiment.json",
        &json!({"source":source,"history_through_turn":171,"facet_constraint":null,"request":"one expandable opening changing functional roles","corrector":false}),
    );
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
    save(
        &dir,
        "result.json",
        &json!({"opening":out.value.narrative,"usage":out.usage,"duration_ms":out.metrics.duration_ms}),
    );
    println!("{}", out.value.narrative);
}

#[tokio::test]
#[ignore = "paid Gemini autonomous future setup candidates; no specified payoff"]
async fn beach_self_selected_future_setups() {
    let mut key = String::new();
    std::io::stdin().read_line(&mut key).unwrap();
    assert!(!key.trim().is_empty());
    let source = "/tmp/nekos-beach-self-swimmer-aftermath-xVcX3p/request.json";
    let mut request: Value =
        serde_json::from_str(&std::fs::read_to_string(source).unwrap()).unwrap();
    let scene = request["input"]
        .as_str()
        .unwrap()
        .split('\n')
        .next()
        .unwrap();
    request["input"] = json!(format!(
        "{scene}\n基于当前前情，提出五种可在当下埋入、并在之后某个场景获得新意义的细节。每种写出当前可见或可听的细节，以及它可能引出的后续事项。后续事项由你选择，可以在明天或更晚展开；不要求发生，也不替玩家作决定。五种候选应指向不同的后续事项。补充细节应与已发生事实和完整人设相容，五种是独立替代候选。\n不要代写嘉祥新的行为、发言、内心或决定。"
    ));
    let dir = tempfile::Builder::new()
        .prefix("nekos-beach-self-selected-setups-")
        .tempdir()
        .unwrap()
        .keep();
    save(&dir, "request.json", &request);
    save(
        &dir,
        "experiment.json",
        &json!({"source_scene":source,"specified_payoff":null,"examples_provided":false,"corrector":false}),
    );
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
        .write(
            request["system"].as_str().unwrap(),
            &[],
            request["input"].as_str().unwrap(),
            None,
            false,
            true,
        )
        .await
        .unwrap();
    save(
        &dir,
        "result.json",
        &json!({"candidates":out.value.narrative,"usage":out.usage,"duration_ms":out.metrics.duration_ms}),
    );
    println!("{}", out.value.narrative);
}

#[tokio::test]
#[ignore = "paid Gemini future-cold foreshadowing candidates after Chocola swims ashore"]
async fn beach_future_cold_setups() {
    let mut key = String::new();
    std::io::stdin().read_line(&mut key).unwrap();
    assert!(!key.trim().is_empty());
    let source = "/tmp/nekos-beach-self-swimmer-aftermath-xVcX3p/request.json";
    let mut request: Value =
        serde_json::from_str(&std::fs::read_to_string(source).unwrap()).unwrap();
    let scene = request["input"]
        .as_str()
        .unwrap()
        .split('\n')
        .next()
        .unwrap();
    request["input"] = json!(format!(
        "{scene}\n创作目标：为可能在明天展开的‘巧克力感冒’支线提出伏笔。未来结果是创作意图，尚未成为已发生事实。\n生成五个不同的伏笔候选。每项写出当前可加入的简短、可见或可听的细节，以及明天展开该支线时如何回收这个细节。候选彼此独立，不预设同时发生；只补充与前情相容的空白，不改写已发生事实。\n伏笔应能容纳巧克力当下不同的情绪与行动，不要求她现在必须受惊、委屈或停止玩耍。不要直接预告‘明天一定感冒’，也不要把落水本身当作必然致病的医学因果。\n不要代写嘉祥新的行为、发言、内心或决定。"
    ));
    let dir = tempfile::Builder::new()
        .prefix("nekos-beach-future-cold-setups-")
        .tempdir()
        .unwrap()
        .keep();
    save(&dir, "request.json", &request);
    save(
        &dir,
        "experiment.json",
        &json!({"source_scene":source,"future_target":"possible next-day Chocola cold subplot","samples":5,"history":[],"corrector":false}),
    );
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
        .write(
            request["system"].as_str().unwrap(),
            &[],
            request["input"].as_str().unwrap(),
            None,
            false,
            true,
        )
        .await
        .unwrap();
    save(
        &dir,
        "result.json",
        &json!({"candidates":out.value.narrative,"usage":out.usage,"duration_ms":out.metrics.duration_ms}),
    );
    println!("{}", out.value.narrative);
}

#[tokio::test]
#[ignore = "paid Gemini five antecedent details inducing distinct Chocola changes"]
async fn beach_five_antecedent_details() {
    let mut key = String::new();
    std::io::stdin().read_line(&mut key).unwrap();
    assert!(!key.trim().is_empty());
    let source = "/tmp/nekos-beach-self-swimmer-aftermath-xVcX3p/request.json";
    let mut request: Value =
        serde_json::from_str(&std::fs::read_to_string(source).unwrap()).unwrap();
    let scene = request["input"]
        .as_str()
        .unwrap()
        .split('\n')
        .next()
        .unwrap();
    request["input"] = json!(format!(
        "{scene}\n为上述前情补充五个不同的细节，要求不同细节让巧克力出现不同的变化，这些变化能够跨几个 beat 延续。每项写出补充的细节、巧克力因此产生的变化及两者的因果联系。五项是彼此独立的替代候选，不预设同时发生；补充细节应与给定前情及完整人设相容。\n不要代写嘉祥新的行为、发言、内心或决定。"
    ));
    let dir = tempfile::Builder::new()
        .prefix("nekos-beach-antecedent-details-")
        .tempdir()
        .unwrap()
        .keep();
    save(&dir, "request.json", &request);
    save(
        &dir,
        "comparison.json",
        &json!({"source":source,"change":"ask for five different compatible antecedent details causing distinct persistent changes; no examples or specified change categories"}),
    );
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
        .write(
            request["system"].as_str().unwrap(),
            &[],
            request["input"].as_str().unwrap(),
            None,
            false,
            true,
        )
        .await
        .unwrap();
    save(
        &dir,
        "result.json",
        &json!({"candidates":out.value.narrative,"usage":out.usage,"duration_ms":out.metrics.duration_ms}),
    );
    println!("{}", out.value.narrative);
}

#[tokio::test]
#[ignore = "paid Gemini aftermath replay with Chocola swimming ashore herself"]
async fn beach_self_swimmer_aftermath() {
    let mut key = String::new();
    std::io::stdin().read_line(&mut key).unwrap();
    assert!(!key.trim().is_empty());
    let source = "/tmp/nekos-beach-swimmer-aftermath-WkjLeJ/request.json";
    let mut request: Value =
        serde_json::from_str(&std::fs::read_to_string(source).unwrap()).unwrap();
    let input = request["input"].as_str().unwrap();
    let old = "已经被椰子和桂捞上岸";
    let replacement = "已经自行游回岸边";
    assert_eq!(input.matches(old).count(), 1);
    request["input"] = json!(input.replace(old, replacement));
    let dir = tempfile::Builder::new()
        .prefix("nekos-beach-self-swimmer-aftermath-")
        .tempdir()
        .unwrap()
        .keep();
    save(&dir, "request.json", &request);
    save(
        &dir,
        "comparison.json",
        &json!({"source":source,"old":old,"replacement":replacement}),
    );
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
        .write(
            request["system"].as_str().unwrap(),
            &[],
            request["input"].as_str().unwrap(),
            None,
            false,
            true,
        )
        .await
        .unwrap();
    save(
        &dir,
        "result.json",
        &json!({"changes":out.value.narrative,"usage":out.usage,"duration_ms":out.metrics.duration_ms}),
    );
    println!("{}", out.value.narrative);
}

#[tokio::test]
#[ignore = "paid Gemini bodily aftermath replay adding Chocola can swim"]
async fn beach_swimmer_bodily_feelings() {
    let mut key = String::new();
    std::io::stdin().read_line(&mut key).unwrap();
    assert!(!key.trim().is_empty());
    let source = "/tmp/nekos-beach-bodily-feelings-KH7m9R/request.json";
    let mut request: Value =
        serde_json::from_str(&std::fs::read_to_string(source).unwrap()).unwrap();
    let input = request["input"].as_str().unwrap();
    let (scene, task) = input.split_once('\n').unwrap();
    request["input"] = json!(format!("{scene}嘉祥没管巧克力是因为巧克力会游泳。\n{task}"));
    let dir = tempfile::Builder::new()
        .prefix("nekos-beach-swimmer-aftermath-")
        .tempdir()
        .unwrap()
        .keep();
    save(&dir, "request.json", &request);
    save(
        &dir,
        "comparison.json",
        &json!({"source":source,"only_change":"append 嘉祥没管巧克力是因为巧克力会游泳。 to scene"}),
    );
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
        .write(
            request["system"].as_str().unwrap(),
            &[],
            request["input"].as_str().unwrap(),
            None,
            false,
            true,
        )
        .await
        .unwrap();
    save(
        &dir,
        "result.json",
        &json!({"changes":out.value.narrative,"usage":out.usage,"duration_ms":out.metrics.duration_ms}),
    );
    println!("{}", out.value.narrative);
}

#[tokio::test]
#[ignore = "paid Gemini rescue replay using bodily feelings or action changes wording"]
async fn beach_rescue_bodily_feelings() {
    let mut key = String::new();
    std::io::stdin().read_line(&mut key).unwrap();
    assert!(!key.trim().is_empty());
    let source = "/tmp/nekos-beach-physiological-changes-HLz3is/request.json";
    let mut request: Value =
        serde_json::from_str(&std::fs::read_to_string(source).unwrap()).unwrap();
    let old = "列出这次落水可能对巧克力的生理状态造成的五种不同改变。只讨论生理状态，不写关系变化或后续剧情。";
    let replacement = "列出这次落水可能给巧克力留下的五种不同的身体感受或行动变化，这些变化能够延续几个 beat。不写关系变化或后续剧情。";
    let input = request["input"].as_str().unwrap();
    assert_eq!(input.matches(old).count(), 1);
    request["input"] = json!(input.replace(old, replacement));
    let dir = tempfile::Builder::new()
        .prefix("nekos-beach-bodily-feelings-")
        .tempdir()
        .unwrap()
        .keep();
    save(&dir, "request.json", &request);
    save(
        &dir,
        "comparison.json",
        &json!({"source":source,"old":old,"replacement":replacement,"examples_provided":false}),
    );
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
        .write(
            request["system"].as_str().unwrap(),
            &[],
            request["input"].as_str().unwrap(),
            None,
            false,
            true,
        )
        .await
        .unwrap();
    save(
        &dir,
        "result.json",
        &json!({"changes":out.value.narrative,"usage":out.usage,"duration_ms":out.metrics.duration_ms}),
    );
    println!("{}", out.value.narrative);
}

#[tokio::test]
#[ignore = "paid Gemini possible Chocola physiological changes after unspecified immersion"]
async fn beach_rescue_physiological_changes() {
    let mut key = String::new();
    std::io::stdin().read_line(&mut key).unwrap();
    assert!(!key.trim().is_empty());
    let source = "/tmp/nekos-beach-persistent-changes-h195xf/request.json";
    let mut request: Value =
        serde_json::from_str(&std::fs::read_to_string(source).unwrap()).unwrap();
    let scene = request["input"]
        .as_str()
        .unwrap()
        .split('\n')
        .next()
        .unwrap();
    request["input"] = json!(format!(
        "{scene}\n列出这次落水可能对巧克力的生理状态造成的五种不同改变。只讨论生理状态，不写关系变化或后续剧情。\n不要代写嘉祥新的行为、发言、内心或决定。"
    ));
    let dir = tempfile::Builder::new()
        .prefix("nekos-beach-physiological-changes-")
        .tempdir()
        .unwrap()
        .keep();
    save(&dir, "request.json", &request);
    save(
        &dir,
        "comparison.json",
        &json!({"source":source,"change":"same scene and system; ask only for five possible physiological changes to Chocola; no severity examples"}),
    );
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
        .write(
            request["system"].as_str().unwrap(),
            &[],
            request["input"].as_str().unwrap(),
            None,
            false,
            true,
        )
        .await
        .unwrap();
    save(
        &dir,
        "result.json",
        &json!({"changes":out.value.narrative,"usage":out.usage,"duration_ms":out.metrics.duration_ms}),
    );
    println!("{}", out.value.narrative);
}

#[tokio::test]
#[ignore = "paid Gemini persistent character changes after Chocola's rescue; key via stdin"]
async fn beach_rescue_persistent_changes() {
    let mut key = String::new();
    std::io::stdin().read_line(&mut key).unwrap();
    assert!(!key.trim().is_empty());
    let guide = std::fs::read_to_string("prompts/nekopara-shared-sequence-guide.md").unwrap();
    let system = format!(
        "{}\n\n按用户请求生成中文候选，将结果放在 narrative 字段。",
        nekos::prompt_config::render_player_character(&guide, "嘉祥")
    );
    let input = "场景：休息日海滩度假。巧克力掉进海里，已经被椰子和桂捞上岸。嘉祥在给香草顺毛，没有参与救援，也没有管巧克力。其他在场家人为红豆、枫和时雨。\n基于这个场景，生成五种不同的、可能跨多个 beat 延续的人物状态变化。可以是生理状态、关系变化，或者其他会跨轮延续的状态变化；类别和涉及人物由你选择。每种简述变化是什么、它如何从当前经历产生，以及后续会怎样影响人物行动或互动。五种是替代候选，不预设同时发生。\n不要代写嘉祥新的行为、发言、内心或决定。";
    let dir = tempfile::Builder::new()
        .prefix("nekos-beach-persistent-changes-")
        .tempdir()
        .unwrap()
        .keep();
    save(
        &dir,
        "request.json",
        &json!({"system":system,"input":input,"history":[],"model":"gemini-3.8-flash","thinking_enabled":true,"options_enabled":false,"corrector":false}),
    );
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
        .write(&system, &[], input, None, false, true)
        .await
        .unwrap();
    save(
        &dir,
        "result.json",
        &json!({"candidates":out.value.narrative,"usage":out.usage,"duration_ms":out.metrics.duration_ms}),
    );
    println!("{}", out.value.narrative);
}

#[tokio::test]
#[ignore = "paid Gemini Azuki five openings with historical cat_food; key via stdin"]
async fn azuki_legacy_cat_food_openings() {
    use nekos::runtime_types::WriterContent;
    let mut key = String::new();
    std::io::stdin().read_line(&mut key).unwrap();
    assert!(!key.trim().is_empty());
    let source = "/tmp/nekos-azuki-park-departure-openings-a015q3/request.json";
    let mut request: Value =
        serde_json::from_str(&std::fs::read_to_string(source).unwrap()).unwrap();
    let output = std::process::Command::new("git")
        .args(["show", "9053664^:prompts/director-facet-catalog.json"])
        .output()
        .unwrap();
    assert!(output.status.success());
    let catalog: Vec<Value> = serde_json::from_slice(&output.stdout).unwrap();
    let facet = catalog.iter().find(|f| f["id"] == "红豆.cat_food").unwrap();
    let old = request["input"].as_str().unwrap();
    let before = old.split("红豆本次随机抽中的侧面：").next().unwrap();
    let after = old.split("\n列出五种不同的").nth(1).unwrap();
    request["input"] = json!(format!(
        "{before}红豆本次指定的侧面：{}。适用条件：{}。语义边界：{}。\n列出五种不同的{after}",
        facet["direction"].as_str().unwrap(),
        facet["basis_condition"].as_str().unwrap(),
        facet["semantic_boundary"].as_str().unwrap()
    ));
    let history: Vec<WriterContent> = serde_json::from_value(request["history"].clone()).unwrap();
    let dir = tempfile::Builder::new()
        .prefix("nekos-azuki-legacy-cat-food-")
        .tempdir()
        .unwrap()
        .keep();
    save(&dir, "request.json", &request);
    save(
        &dir,
        "comparison.json",
        &json!({"source":source,"legacy_catalog":"9053664^:prompts/director-facet-catalog.json","facet":facet,"change":"replace sensory exploration with exact historical cat_food direction and boundaries; preserve context and output requirement"}),
    );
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
    save(
        &dir,
        "result.json",
        &json!({"candidates":out.value.narrative,"usage":out.usage,"duration_ms":out.metrics.duration_ms}),
    );
    println!("{}", out.value.narrative);
}

#[tokio::test]
#[ignore = "paid three independent character sensory-facet comparisons at park turn165"]
async fn park_sensory_three_characters() {
    use futures::{StreamExt, stream};
    use nekos::runtime_types::WriterContent;
    let mut key = String::new();
    std::io::stdin().read_line(&mut key).unwrap();
    assert!(!key.trim().is_empty());
    let source = "/tmp/nekos-azuki-park-departure-openings-a015q3/request.json";
    let original: Value = serde_json::from_str(&std::fs::read_to_string(source).unwrap()).unwrap();
    let history: Vec<WriterContent> = serde_json::from_value(original["history"].clone()).unwrap();
    let dir = tempfile::Builder::new()
        .prefix("nekos-park-sensory-three-")
        .tempdir()
        .unwrap()
        .keep();
    save(
        &dir,
        "experiment.json",
        &json!({"source":source,"change":"replace only facet holder and opening initiator; retain scene, system, full history, facet and output requirement","characters":["椰子","巧克力","香草"],"concurrency":2,"samples_per_character":1,"corrector":false}),
    );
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
    let results = stream::iter([("coconut","椰子"),("chocola","巧克力"),("vanilla","香草")]).map(|(slug,character)| {
        let writer = &writer;
        let original = &original;
        let history = &history;
        let dir = &dir;
        async move {
            let mut request = original.clone();
            let input = request["input"].as_str().unwrap();
            assert_eq!(input.matches("红豆本次随机抽中的侧面").count(),1);
            assert_eq!(input.matches("由红豆的行为开启").count(),1);
            request["input"] = json!(input.replace("红豆本次随机抽中的侧面",&format!("{character}本次随机抽中的侧面")).replace("由红豆的行为开启",&format!("由{character}的行为开启")));
            let subdir = dir.join(slug);
            std::fs::create_dir(&subdir).unwrap();
            save(&subdir,"request.json",&request);
            let result = match writer.write(request["system"].as_str().unwrap(),history,request["input"].as_str().unwrap(),None,false,true).await {
                Ok(out) => json!({"character":character,"success":true,"candidates":out.value.narrative,"usage":out.usage,"duration_ms":out.metrics.duration_ms}),
                Err(error) => json!({"character":character,"success":false,"error":error.to_string()}),
            };
            save(&subdir,"result.json",&result);
            println!("CHARACTER={character}\n{}",result["candidates"].as_str().unwrap_or("FAILED"));
            result
        }
    }).buffer_unordered(2).collect::<Vec<_>>().await;
    save(&dir, "results.json", &json!(results));
}

#[tokio::test]
#[ignore = "paid Gemini Azuki facet roll and five openings after old turn 123; read-only DB"]
async fn azuki_meat_five_openings() {
    azuki_meat_openings_at(123).await;
}

#[tokio::test]
#[ignore = "paid Gemini Azuki sensory five openings at park queue turn 171; read-only DB"]
async fn azuki_park_queue_five_openings() {
    azuki_meat_openings_at(171).await;
}

#[tokio::test]
#[ignore = "paid Gemini Azuki sensory openings after Maple and Cinnamon leave, with shops and lake"]
async fn azuki_park_departure_five_openings() {
    azuki_meat_openings_at(165).await;
}

#[allow(clippy::too_many_lines)] // Preserve the isolated replay setup alongside its artifacts.
async fn azuki_meat_openings_at(boundary: u32) {
    use nekos::runtime_types::WriterContent;
    use tokio_rusqlite::rusqlite::{Connection, OpenFlags};
    let mut key = String::new();
    std::io::stdin().read_line(&mut key).unwrap();
    assert!(!key.trim().is_empty());
    let db = Connection::open_with_flags(".nekos/nekos.sqlite3", OpenFlags::SQLITE_OPEN_READ_ONLY)
        .unwrap();
    let sid = "01a0b82e-6bf6-7d10-a7f3-2152e1ef82a2";
    let scene: String = db
        .query_row(
            "SELECT sc.context FROM sessions s JOIN scenes sc ON sc.id=s.scene_id WHERE s.id=?1",
            [sid],
            |r| r.get(0),
        )
        .unwrap();
    let mut stmt = db.prepare("SELECT t.turn_sequence,t.user_input,n.natural_language_text FROM turns t JOIN narrative_outputs n ON n.turn_id=t.id WHERE t.session_id=?1 AND t.turn_sequence<=?2 ORDER BY t.turn_sequence").unwrap();
    let rows = stmt
        .query_map(tokio_rusqlite::rusqlite::params![sid, boundary], |r| {
            Ok((
                r.get::<_, u32>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
            ))
        })
        .unwrap();
    let mut history = vec![];
    for row in rows {
        let (turn, user, narrative) = row.unwrap();
        history.push(WriterContent::user_text(format!(
            "已发生第{turn}轮。用户输入：{user}"
        )));
        history.push(WriterContent::model_text(narrative));
    }
    assert_eq!(history.len(), usize::try_from(boundary * 2).unwrap());
    let catalog: Vec<Value> =
        serde_json::from_str(&std::fs::read_to_string("prompts/drama-facets.json").unwrap())
            .unwrap();
    let pool: Vec<_> = catalog
        .iter()
        .filter(|f| f["characters"].as_array().unwrap().contains(&json!("红豆")))
        .collect();
    let seed = 20_261_003_u64;
    let mut rng = StdRng::seed_from_u64(seed);
    let index = rng.random_range(0..pool.len());
    let facet = pool[index];
    let guide = std::fs::read_to_string("prompts/nekopara-shared-sequence-guide.md").unwrap();
    let system = format!(
        "{}\n\n本次为独立事件开头候选实验，遵守完整人设与玩家控制边界，将中文候选放在 narrative 字段。",
        nekos::prompt_config::render_player_character(&guide, "嘉祥")
    );
    let input = format!(
        "场景初始设定：{scene}\n当前实际状态以已发生历史为准。边界为第123轮结束：巧克力威胁拿红豆裙子擦烤肉酱，红豆威胁抢肉腿先咬一口；尚未出门购买烤肉。\n不要代写嘉祥的行为、发言、内心或决定。\n红豆本次随机抽中的侧面：{}。适用边界：{}。\n列出五种不同的、由红豆的行为开启且能够跨多个 beat 展开的事件。体现抽中的侧面，完整人设与事实优先。每种只简要描述事件开头，事件本身应有跨多个 beat 展开的空间。不写可展开方向、后续反应链、完整正文或结局。",
        facet["description"].as_str().unwrap(),
        facet["boundary"].as_str().unwrap()
    );
    let input = if boundary == 165 {
        input.replace("边界为第123轮结束：巧克力威胁拿红豆裙子擦烤肉酱，红豆威胁抢肉腿先咬一口；尚未出门购买烤肉。", "边界为第165轮结束：枫和桂刚沿木栈道离开，去湖边梁龙展区散步并替大家探路。嘉祥、时雨、红豆、椰子、巧克力和香草仍在恐龙展区的长椅休息区，尚未决定下一步。补充当前可感知环境：休息区旁有冷饮店和照烧龙腿店，能看见店面与招牌；木栈道通向前方的人造湖，湖面可见，微风从湖边吹来。")
    } else if boundary == 171 {
        input.replace("边界为第123轮结束：巧克力威胁拿红豆裙子擦烤肉酱，红豆威胁抢肉腿先咬一口；尚未出门购买烤肉。", "边界为第171轮结束：嘉祥、巧克力、香草和红豆已在游乐园恐龙烤肉摊排队，观察玻璃后自动翻转的照烧肉腿。巧克力说看烤肉机关能让肉香一百倍，红豆回敬她拿到肉就会立刻啃；仍在等待，尚未购买烤肉。")
    } else {
        input
    };
    let dir = tempfile::Builder::new()
        .prefix(if boundary == 165 {
            "nekos-azuki-park-departure-openings-"
        } else if boundary == 171 {
            "nekos-azuki-park-five-openings-"
        } else {
            "nekos-azuki-meat-five-openings-"
        })
        .tempdir()
        .unwrap()
        .keep();
    save(
        &dir,
        "request.json",
        &json!({"system":system,"input":input,"history":history,"model":"gemini-3.8-flash","thinking_enabled":true,"corrector":false}),
    );
    save(
        &dir,
        "sampling.json",
        &json!({"session":sid,"boundary":boundary,"seed":seed,"pool":pool,"index":index,"selected":facet,"method":"same deterministic facet draw as turn123 experiment; no rerolls; no eligibility model call"}),
    );
    println!("ARTIFACT_DIR={}\nFACET={facet}", dir.display());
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
        .write(&system, &history, &input, None, false, true)
        .await
        .unwrap();
    save(
        &dir,
        "result.json",
        &json!({"candidates":out.value.narrative,"usage":out.usage,"duration_ms":out.metrics.duration_ms}),
    );
    println!("{}", out.value.narrative);
}

#[tokio::test]
#[ignore = "paid Gemini five expandable event openings without development directions"]
async fn beach_five_openings_only() {
    let mut key = String::new();
    std::io::stdin().read_line(&mut key).unwrap();
    assert!(!key.trim().is_empty());
    let source = "/tmp/nekos-beach-five-candidates-pRAz3m/request.json";
    let mut request: Value =
        serde_json::from_str(&std::fs::read_to_string(source).unwrap()).unwrap();
    let input = request["input"].as_str().unwrap();
    let old = "每种简要描述事件开头及可继续发展的事情，不写完整正文或结局。";
    let replacement = "每种只简要描述事件开头，事件本身应有跨多个 beat 展开的空间。不写可展开方向、后续反应链、完整正文或结局。";
    assert_eq!(input.matches(old).count(), 1);
    request["input"] = json!(input.replace(old, replacement));
    let dir = tempfile::Builder::new()
        .prefix("nekos-beach-five-openings-only-")
        .tempdir()
        .unwrap()
        .keep();
    save(&dir, "request.json", &request);
    save(
        &dir,
        "comparison.json",
        &json!({"source":source,"old":old,"replacement":replacement}),
    );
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
        .write(
            request["system"].as_str().unwrap(),
            &[],
            request["input"].as_str().unwrap(),
            None,
            false,
            true,
        )
        .await
        .unwrap();
    save(
        &dir,
        "result.json",
        &json!({"candidates":out.value.narrative,"usage":out.usage,"duration_ms":out.metrics.duration_ms}),
    );
    println!("{}", out.value.narrative);
}

#[tokio::test]
#[ignore = "paid Gemini five different Chocola beach event candidates in one call"]
async fn beach_five_event_candidates() {
    let mut key = String::new();
    std::io::stdin().read_line(&mut key).unwrap();
    assert!(!key.trim().is_empty());
    let source = "/tmp/nekos-beach-multibeat-samples-89KNbG/request.json";
    let mut request: Value =
        serde_json::from_str(&std::fs::read_to_string(source).unwrap()).unwrap();
    request["input"] = json!(
        "休息日，嘉祥、巧克力、香草、红豆、椰子、枫、桂和时雨一起在海滩度假，目前在岸边休息与自由活动。\n不要代写嘉祥的行为、发言、内心或决定。\n列出五种不同的、由巧克力的行为开启且能够跨多个 beat 展开的事件。每种简要描述事件开头及可继续发展的事情，不写完整正文或结局。"
    );
    let dir = tempfile::Builder::new()
        .prefix("nekos-beach-five-candidates-")
        .tempdir()
        .unwrap()
        .keep();
    save(&dir, "request.json", &request);
    save(
        &dir,
        "comparison.json",
        &json!({"source":source,"change":"request five different event candidates instead of one opening; same scene and system; no prior outputs"}),
    );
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
        .write(
            request["system"].as_str().unwrap(),
            &[],
            request["input"].as_str().unwrap(),
            None,
            false,
            true,
        )
        .await
        .unwrap();
    save(
        &dir,
        "result.json",
        &json!({"candidates":out.value.narrative,"usage":out.usage,"duration_ms":out.metrics.duration_ms}),
    );
    println!("{}", out.value.narrative);
}

#[tokio::test]
#[ignore = "paid five independent Gemini samples of identical multi-beat opening input"]
async fn beach_multibeat_repeated_samples() {
    use futures::{StreamExt, stream};
    let mut key = String::new();
    std::io::stdin().read_line(&mut key).unwrap();
    assert!(!key.trim().is_empty());
    let source = "/tmp/nekos-beach-minimal-multibeat-3ZIPMt/request.json";
    let request: Value = serde_json::from_str(&std::fs::read_to_string(source).unwrap()).unwrap();
    let dir = tempfile::Builder::new()
        .prefix("nekos-beach-multibeat-samples-")
        .tempdir()
        .unwrap()
        .keep();
    save(&dir, "request.json", &request);
    save(
        &dir,
        "experiment.json",
        &json!({"source":source,"additional_samples":5,"concurrency":2,"independent_history":true,"corrector":false}),
    );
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
    let results = stream::iter(1..=5).map(|sample| {
        let writer = &writer;
        let request = &request;
        let dir = &dir;
        async move {
            let result = match writer.write(request["system"].as_str().unwrap(),&[],request["input"].as_str().unwrap(),None,false,true).await {
                Ok(out) => json!({"sample":sample,"success":true,"narrative":out.value.narrative,"usage":out.usage,"duration_ms":out.metrics.duration_ms}),
                Err(error) => json!({"sample":sample,"success":false,"error":error.to_string()}),
            };
            save(dir,&format!("sample-{sample}.json"),&result);
            println!("SAMPLE={sample}\n{}",result["narrative"].as_str().unwrap_or("FAILED"));
            result
        }
    }).buffer_unordered(2).collect::<Vec<_>>().await;
    save(&dir, "results.json", &json!(results));
}

#[tokio::test]
#[ignore = "paid Gemini minimal Chocola opening for a multi-beat event"]
async fn beach_minimal_multibeat_opening() {
    let mut key = String::new();
    std::io::stdin().read_line(&mut key).unwrap();
    assert!(!key.trim().is_empty());
    let source = "/tmp/nekos-beach-minimal-chocola-vNE2f5/request.json";
    let mut request: Value =
        serde_json::from_str(&std::fs::read_to_string(source).unwrap()).unwrap();
    request["input"] = json!(format!(
        "{}\n建立一个能够跨多个 beat 展开的事件，只写这个事件的开头。",
        request["input"].as_str().unwrap()
    ));
    let dir = tempfile::Builder::new()
        .prefix("nekos-beach-minimal-multibeat-")
        .tempdir()
        .unwrap()
        .keep();
    save(&dir, "request.json", &request);
    save(
        &dir,
        "comparison.json",
        &json!({"source":source,"only_change":"append 建立一个能够跨多个 beat 展开的事件，只写这个事件的开头。"}),
    );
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
        .write(
            request["system"].as_str().unwrap(),
            &[],
            request["input"].as_str().unwrap(),
            None,
            false,
            true,
        )
        .await
        .unwrap();
    save(
        &dir,
        "result.json",
        &json!({"narrative":out.value.narrative,"usage":out.usage,"duration_ms":out.metrics.duration_ms}),
    );
    println!("{}", out.value.narrative);
}

#[tokio::test]
#[ignore = "paid Gemini minimal beach input, Chocola behavior only; key via stdin"]
async fn beach_minimal_chocola_behavior() {
    let mut key = String::new();
    std::io::stdin().read_line(&mut key).unwrap();
    assert!(!key.trim().is_empty());
    let source = "/tmp/nekos-beach-opening-local-goal-zCwpHM/request.json";
    let mut request: Value =
        serde_json::from_str(&std::fs::read_to_string(source).unwrap()).unwrap();
    request["input"] = json!(
        "休息日，嘉祥、巧克力、香草、红豆、椰子、枫、桂和时雨一起在海滩度假，目前在岸边休息与自由活动。\n不要代写嘉祥的行为、发言、内心或决定。\n只写巧克力的行为。"
    );
    let dir = tempfile::Builder::new()
        .prefix("nekos-beach-minimal-chocola-")
        .tempdir()
        .unwrap()
        .keep();
    save(&dir, "request.json", &request);
    save(
        &dir,
        "comparison.json",
        &json!({"source":source,"change":"replace input with scene, player boundary, Chocola behavior only; preserve system and model settings"}),
    );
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
        .write(
            request["system"].as_str().unwrap(),
            &[],
            request["input"].as_str().unwrap(),
            None,
            false,
            true,
        )
        .await
        .unwrap();
    save(
        &dir,
        "result.json",
        &json!({"narrative":out.value.narrative,"usage":out.usage,"duration_ms":out.metrics.duration_ms}),
    );
    println!("{}", out.value.narrative);
}

#[tokio::test]
#[ignore = "paid Gemini beach opening with a short-term goal, activity or interaction thread"]
async fn beach_opening_local_goal() {
    let mut key = String::new();
    std::io::stdin().read_line(&mut key).unwrap();
    assert!(!key.trim().is_empty());
    let source = "/tmp/nekos-beach-opening-situation-change-iFynT7/request.json";
    let mut request: Value =
        serde_json::from_str(&std::fs::read_to_string(source).unwrap()).unwrap();
    let old = "让事件开头产生明显的局面变化：人物的行动与现场环境相互作用，使其他人物有具体的事情可以参与或回应。变化可以来自普通物件和日常行为，规模由场景决定。";
    let replacement = "当前基调是轻松、惬意的海滩度假。基于这个场景，自行新写一个短期目标、局部活动或互动支线，并写出它开始展开的正文。可以打破当前情感基调，新的情感方向与具体内容由你决定。";
    let input = request["input"].as_str().unwrap();
    assert_eq!(input.matches(old).count(), 1);
    request["input"] = json!(input.replace(old, replacement));
    let dir = tempfile::Builder::new()
        .prefix("nekos-beach-opening-local-goal-")
        .tempdir()
        .unwrap()
        .keep();
    save(&dir, "request.json", &request);
    save(
        &dir,
        "comparison.json",
        &json!({"source":source,"old":old,"replacement":replacement}),
    );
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
        .write(
            request["system"].as_str().unwrap(),
            &[],
            request["input"].as_str().unwrap(),
            None,
            false,
            true,
        )
        .await
        .unwrap();
    save(
        &dir,
        "result.json",
        &json!({"narrative":out.value.narrative,"usage":out.usage,"duration_ms":out.metrics.duration_ms}),
    );
    println!("{}", out.value.narrative);
}

#[tokio::test]
#[ignore = "paid Gemini opening replay replacing high surprise with situation change"]
async fn beach_opening_situation_change() {
    let mut key = String::new();
    std::io::stdin().read_line(&mut key).unwrap();
    assert!(!key.trim().is_empty());
    let source = "/tmp/nekos-beach-opening-surprise-only-vJTpHX/request.json";
    let mut request: Value =
        serde_json::from_str(&std::fs::read_to_string(source).unwrap()).unwrap();
    let input = request["input"].as_str().unwrap();
    let old = "目标意外程度：高。";
    let replacement = "让事件开头产生明显的局面变化：人物的行动与现场环境相互作用，使其他人物有具体的事情可以参与或回应。变化可以来自普通物件和日常行为，规模由场景决定。";
    assert_eq!(input.matches(old).count(), 1);
    request["input"] = json!(input.replace(old, replacement));
    let dir = tempfile::Builder::new()
        .prefix("nekos-beach-opening-situation-change-")
        .tempdir()
        .unwrap()
        .keep();
    save(&dir, "request.json", &request);
    save(
        &dir,
        "comparison.json",
        &json!({"source":source,"old":old,"replacement":replacement}),
    );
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
        .write(
            request["system"].as_str().unwrap(),
            &[],
            request["input"].as_str().unwrap(),
            None,
            false,
            true,
        )
        .await
        .unwrap();
    save(
        &dir,
        "result.json",
        &json!({"narrative":out.value.narrative,"usage":out.usage,"duration_ms":out.metrics.duration_ms}),
    );
    println!("{}", out.value.narrative);
}

#[tokio::test]
#[ignore = "paid Gemini opening replay with high surprise only; key via stdin"]
async fn beach_opening_surprise_only() {
    let mut key = String::new();
    std::io::stdin().read_line(&mut key).unwrap();
    assert!(!key.trim().is_empty());
    let source = "/tmp/nekos-beach-event-opening-RbFtoH/request.json";
    let mut request: Value =
        serde_json::from_str(&std::fs::read_to_string(source).unwrap()).unwrap();
    let input = request["input"].as_str().unwrap();
    let removed = "目标情感强度：高，具体情感类型由你决定。\n";
    assert_eq!(input.matches(removed).count(), 1);
    request["input"] = json!(input.replace(removed, ""));
    let dir = tempfile::Builder::new()
        .prefix("nekos-beach-opening-surprise-only-")
        .tempdir()
        .unwrap()
        .keep();
    save(&dir, "request.json", &request);
    save(
        &dir,
        "comparison.json",
        &json!({"source":source,"only_change":"remove high emotional intensity instruction"}),
    );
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
        .write(
            request["system"].as_str().unwrap(),
            &[],
            request["input"].as_str().unwrap(),
            None,
            false,
            true,
        )
        .await
        .unwrap();
    save(
        &dir,
        "result.json",
        &json!({"narrative":out.value.narrative,"usage":out.usage,"duration_ms":out.metrics.duration_ms}),
    );
    println!("{}", out.value.narrative);
}

#[tokio::test]
#[ignore = "paid standalone Gemini beach event opening; key via stdin"]
async fn beach_event_opening() {
    let mut key = String::new();
    std::io::stdin().read_line(&mut key).unwrap();
    assert!(!key.trim().is_empty());
    let guide = std::fs::read_to_string("prompts/nekopara-shared-sequence-guide.md").unwrap();
    let system = format!(
        "{}\n\n本次为独立的萌系 galgame 事件开头创作实验。遵守完整人设、人物关系及玩家控制边界。按下方请求写开头正文，将中文正文放在 narrative 字段。",
        nekos::prompt_config::render_player_character(&guide, "嘉祥")
    );
    let input = "## 场景\n独立的休息日海边场景。嘉祥、巧克力、香草、红豆、椰子、枫、桂和时雨一起到了沙滩，目前在岸边休息与自由活动。没有前面实验的历史，也没有已经规划的事件。玩家没有给出详细活动安排，本轮没有实质输入。\n\n## 创作方向\n巧克力：好奇并主动尝试新事物。不是必须犯错或闯祸。其他人物依据完整人设自然参与，不指定额外侧面。\n目标意外程度：高。\n目标情感强度：高，具体情感类型由你决定。\n可以创造与场景及历史相容的物件、刺激和环境变化，让这些变化实际影响人物的处境、行动或互动。\n\n## 输出范围\n只写一个事件的开头正文，让事件实际开始，展现当下行动与反应，停在可继续发展、玩家可介入的位置。不要给整段大纲，不规划后续轮次，不预写结局，不解释创作意图或自评。NPC 能自主行动；嘉祥的新增动作、发言、内心、同意与选择留给玩家。场景限定为嘉祥当前能看见、听见的内容。";
    let dir = tempfile::Builder::new()
        .prefix("nekos-beach-event-opening-")
        .tempdir()
        .unwrap()
        .keep();
    save(
        &dir,
        "request.json",
        &json!({"system":system,"input":input,"history":[],"model":"gemini-3.8-flash","thinking_enabled":true,"options_enabled":false,"corrector":false}),
    );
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
        .write(&system, &[], input, None, false, true)
        .await
        .unwrap();
    save(
        &dir,
        "result.json",
        &json!({"narrative":out.value.narrative,"usage":out.usage,"duration_ms":out.metrics.duration_ms}),
    );
    println!("{}", out.value.narrative);
}

#[tokio::test]
#[ignore = "paid Gemini exact replay removing only high surprise instruction"]
async fn beach_two_partners_no_surprise() {
    let mut key = String::new();
    std::io::stdin().read_line(&mut key).unwrap();
    assert!(!key.trim().is_empty());
    let source = "/tmp/nekos-beach-two-partners-xDCMOA/outline-request.json";
    let mut request: Value =
        serde_json::from_str(&std::fs::read_to_string(source).unwrap()).unwrap();
    let old = request["input"].as_str().unwrap();
    assert_eq!(old.matches("目标意外程度：高。\n").count(), 1);
    request["input"] = json!(old.replace("目标意外程度：高。\n", ""));
    let dir = tempfile::Builder::new()
        .prefix("nekos-beach-no-surprise-")
        .tempdir()
        .unwrap()
        .keep();
    save(&dir, "outline-request.json", &request);
    save(
        &dir,
        "comparison.json",
        &json!({"source":source,"only_change":"remove 目标意外程度：高。; same facets, partners, context, emotional intensity and model settings"}),
    );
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
        .write(
            request["system"].as_str().unwrap(),
            &[],
            request["input"].as_str().unwrap(),
            None,
            false,
            true,
        )
        .await
        .unwrap();
    save(
        &dir,
        "result.json",
        &json!({"outline":out.value.narrative,"usage":out.usage,"duration_ms":out.metrics.duration_ms}),
    );
    println!("{}", out.value.narrative);
}

#[tokio::test]
#[ignore = "paid Gemini two facet holders plus independently sampled NPC partners"]
async fn beach_two_partners_outline() {
    let mut key = String::new();
    std::io::stdin().read_line(&mut key).unwrap();
    assert!(!key.trim().is_empty());
    let source = "/tmp/nekos-beach-development-veto-eqJERZ";
    let request: Value = serde_json::from_str(
        &std::fs::read_to_string(format!("{source}/outline-request.json")).unwrap(),
    )
    .unwrap();
    let prior: Value =
        serde_json::from_str(&std::fs::read_to_string(format!("{source}/sampling.json")).unwrap())
            .unwrap();
    let seed = 20_261_002_u64;
    let mut rng = StdRng::seed_from_u64(seed);
    let mut candidates: Vec<_> = prior["draws"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|d| !d["eligible"].as_array().unwrap().is_empty())
        .collect();
    let all: Vec<_> = prior["draws"]
        .as_array()
        .unwrap()
        .iter()
        .map(|d| d["character"].clone())
        .collect();
    let mut holders = Vec::new();
    for _ in 0..2 {
        let index = rng.random_range(0..candidates.len());
        holders.push(candidates.remove(index));
    }
    let mut selected = Vec::new();
    let mut draws = Vec::new();
    for holder in holders {
        let pool = holder["eligible"].as_array().unwrap();
        let facet_index = rng.random_range(0..pool.len());
        let partners: Vec<_> = all.iter().filter(|c| **c != holder["character"]).collect();
        let partner_index = rng.random_range(0..partners.len());
        selected.push(json!({"character":holder["character"],"facet":pool[facet_index],"interaction_or_participation_partner":partners[partner_index]}));
        draws.push(json!({"character":holder["character"],"eligible_facets":pool,"facet_index":facet_index,"eligible_partners":partners,"partner_index":partner_index}));
    }
    let dir = tempfile::Builder::new()
        .prefix("nekos-beach-two-partners-")
        .tempdir()
        .unwrap()
        .keep();
    save(
        &dir,
        "sampling.json",
        &json!({"source":source,"seed":seed,"excluded":prior["excluded"],"character_pool":all,"draws":draws,"selected":selected,"method":"uniform holders without replacement; independent facet and NPC partner draws; exclude self and player; no rerolls"}),
    );
    let input = request["input"]
        .as_str()
        .unwrap()
        .split("## 程序抽中的人物侧面")
        .next()
        .unwrap()
        .replace(
            "七人均重新评估与抽样，巧克力不再固定 chocola_1。",
            "本次仅抽两名人物的侧面，其他人物不分配新的侧面要求。巧克力不再固定 chocola_1。",
        )
        .replace(
            "巧克力的原好奇行动已经发生；本次与其他人一样使用下方新抽中的侧面。",
            "巧克力的原好奇行动已经发生；若未入选，不要求她展示新的指定侧面。",
        )
        .replace(
            "其他人物的创作侧面由程序独立抽出，见下方。",
            "仅下方两名人物的创作侧面由程序独立抽出。",
        );
    let input = format!(
        "{input}\n## 两个人物—侧面—互动/参与对象\n{}\n在当前戏剧的发展中，让每名入选人物的侧面与其抽中的对象产生互动，或让该对象参与其中。对象没有额外的人设抽签要求。具体谁发起、对象如何回应、行动方式与结果均由你创造，不预定反应链。不必依靠直接身体接触，不要求两组各自成为独立支线。未入选人物依据完整人设、当前处境和已经发生的互动自然行动，不需要轮流展示新标签。抽样不重置恐惧、救援需要或已有关系。",
        serde_json::to_string_pretty(&selected).unwrap()
    );
    let system = request["system"].as_str().unwrap();
    save(
        &dir,
        "outline-request.json",
        &json!({"system":system,"input":input,"history":[],"model":"gemini-3.8-flash","thinking_enabled":true,"corrector":false}),
    );
    println!("ARTIFACT_DIR={}\nSELECTED={selected:?}", dir.display());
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
        .write(system, &[], &input, None, false, true)
        .await
        .unwrap();
    save(
        &dir,
        "result.json",
        &json!({"outline":out.value.narrative,"usage":out.usage,"duration_ms":out.metrics.duration_ms}),
    );
    println!("{}", out.value.narrative);
}

#[tokio::test]
#[ignore = "paid isolated Gemini veto, local sampling, then outline; key via stdin"]
async fn beach_veto_sample_outline() {
    run_probe(false, false).await;
}

#[tokio::test]
#[ignore = "paid Gemini rescue turn-one requalification and sampling; key via stdin"]
async fn beach_rescue_requalify_outline() {
    run_probe(true, false).await;
}

#[tokio::test]
#[ignore = "paid Gemini current-drama participation eligibility probe; key via stdin"]
async fn beach_rescue_development_outline() {
    run_probe(true, true).await;
}

#[allow(clippy::too_many_lines)] // Keep the isolated experiment's two requests together.
async fn run_probe(rescue: bool, development: bool) {
    let mut key = String::new();
    std::io::stdin().read_line(&mut key).unwrap();
    assert!(!key.trim().is_empty());
    let original: Value = serde_json::from_str(
        &std::fs::read_to_string("/tmp/nekos-chocola-beach-outline-mMBgud/request.json").unwrap(),
    )
    .unwrap();
    let catalog: Vec<Value> =
        serde_json::from_str(&std::fs::read_to_string("prompts/drama-facets.json").unwrap())
            .unwrap();
    let system = original["system"].as_str().unwrap();
    let opening = original["input"]
        .as_str()
        .unwrap()
        .split("## 固定方向")
        .next()
        .unwrap();
    let scene = if rescue {
        let result: Value = serde_json::from_str(
            &std::fs::read_to_string("/tmp/nekos-chocola-beach-outline-mMBgud/result.json")
                .unwrap(),
        )
        .unwrap();
        let first_turn = result["outline"]
            .as_str()
            .unwrap()
            .split("◆ Turn 1：")
            .nth(1)
            .unwrap()
            .split("◆ Turn 2：")
            .next()
            .unwrap();
        format!(
            "{opening}\n## 已发生的第一轮（当前在轮末）\n{first_turn}\n只将上述动作、位置和当时情绪作为已发生事实；括号内旧 facet ID 不约束本次抽样。恐惧是当时反应，不将‘猫科恐水本能’推定为全体永久设定。后续事件尚未发生。七人均重新评估与抽样，巧克力不再固定 chocola_1。"
        )
    } else {
        opening.to_owned()
    };
    let dir = tempfile::Builder::new()
        .prefix(if development {
            "nekos-beach-development-veto-"
        } else if rescue {
            "nekos-beach-rescue-veto-"
        } else {
            "nekos-beach-veto-"
        })
        .tempdir()
        .unwrap()
        .keep();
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
    let veto_input = format!(
        "{scene}\n本阶段不写大纲。仅依据完整人设、目录边界、已知场景事实、玩家控制边界，否决明确不适用的人物—侧面项。不要按趣味、戏剧潜力、强度、方便程度排名或筛选，不预先设计事件。允许后续创造相容的环境刺激，当前没有刺激不自动等于不适用；严格要求已有条件的侧面则核对条件。其他人物为香草、红豆、椰子、枫、桂、水无月时雨，各自拥有专属及目录允许的共享侧面。巧克力固定 chocola_1。只在 narrative 字符串内输出 JSON：{{\"excluded\":[{{\"character\":\"人物\",\"facet_id\":\"目录ID\",\"reason\":\"明确排除理由\"}}]}}，无排除则空数组。不输出 markdown。\n目录：{}",
        serde_json::to_string(&catalog).unwrap()
    );
    let veto_input = if rescue {
        veto_input
            .replace(
                "其他人物为香草、红豆、椰子、枫、桂、水无月时雨",
                "需评估的人物为巧克力、香草、红豆、椰子、枫、桂、水无月时雨",
            )
            .replace("巧克力固定 chocola_1。", "巧克力也重新抽取，不固定旧侧面。")
    } else {
        veto_input
    };
    let veto_input = if development {
        format!(
            "{veto_input}\n\n## 本次资格判据（替换仅检查事实不冲突的标准）\n判断该人物侧面能否参与当前戏剧的发展。当前戏剧是双子随浮排漂离岸边后正在展开的局部事件。考察接下来的跨轮发展，不限于下一拍：侧面能影响人物对当前事件的理解、选择、行动或人物间互动，进而参与事件展开，即可保留。不必直接执行救援，也不要求有趣或高强度；但仅能等当前事件结束后另起吃饭、休息等活动来展示，不足以获得资格。不得为了保留侧面预设牵强的新事实或奖励。不要求相关共同目标已经口头宣布或登记，当前事实自然产生的协调需要也属于已有条件。只输出排除项及理由，不设计事件、不排名。"
        )
    } else {
        veto_input
    };
    save(
        &dir,
        "veto-request.json",
        &json!({"system":system,"input":veto_input,"history":[],"model":"gemini-3.8-flash","thinking_enabled":true}),
    );
    let veto = writer
        .write(system, &[], &veto_input, None, false, true)
        .await
        .unwrap();
    save(
        &dir,
        "veto-result.json",
        &json!({"narrative":veto.value.narrative,"usage":veto.usage,"duration_ms":veto.metrics.duration_ms}),
    );
    let parsed: Value = serde_json::from_str(veto.value.narrative.trim()).unwrap();
    let excluded = parsed["excluded"].as_array().unwrap();
    for item in excluded {
        assert!(catalog.iter().any(|f| {
            f["id"] == item["facet_id"]
                && f["characters"]
                    .as_array()
                    .unwrap()
                    .contains(&item["character"])
        }));
        assert!(!item["reason"].as_str().unwrap().is_empty());
    }
    let seed = 20_261_002_u64;
    let mut rng = StdRng::seed_from_u64(seed);
    let mut selected = vec![
        json!({"character":"巧克力","facet":catalog.iter().find(|f| f["id"] == "chocola_1").unwrap()}),
    ];
    if rescue {
        selected.clear();
    }
    let mut draws = Vec::new();
    let characters = if rescue {
        vec!["巧克力", "香草", "红豆", "椰子", "枫", "桂", "水无月时雨"]
    } else {
        vec!["香草", "红豆", "椰子", "枫", "桂", "水无月时雨"]
    };
    for character in characters {
        let pool: Vec<_> = catalog
            .iter()
            .filter(|f| {
                f["characters"]
                    .as_array()
                    .unwrap()
                    .contains(&json!(character))
                    && !excluded
                        .iter()
                        .any(|e| e["character"] == character && e["facet_id"] == f["id"])
            })
            .collect();
        if pool.is_empty() {
            draws.push(json!({"character":character,"eligible":[],"skipped":"no eligible facets"}));
            continue;
        }
        let index = rng.random_range(0..pool.len());
        draws.push(json!({"character":character,"eligible":pool,"index":index}));
        selected.push(json!({"character":character,"facet":pool[index]}));
    }
    save(
        &dir,
        "sampling.json",
        &json!({"seed":seed,"algorithm":"StdRng; uniform independent per character; no rerolls","excluded":excluded,"draws":draws,"selected":selected}),
    );
    let old_input = original["input"].as_str().unwrap();
    let input = old_input.split("## 可选人设目录").next().unwrap()
        .replace("其他人物由你自行选择参与者及想展现的侧面，从下面现有目录选择并注明 ID；不要求全员参与，也不要求全员同时进入前景。可按进展安排不同侧面先后出现。", "其他人物的创作侧面由程序独立抽出，见下方。不要自行更换或重新选择侧面。安排多人参与，可有主次与先后，不要求全员同轮进入前景；基础人设始终生效，未落实项如实注明，不伪造兑现。")
        .replace("自选侧面", "抽中侧面");
    let input = if rescue {
        input.replace(opening, &scene)
            .replace("巧克力：chocola_1，好奇并主动尝试新事物。不是必须犯错或闯祸，完整人设和已知事实始终生效。", "巧克力的原好奇行动已经发生；本次与其他人一样使用下方新抽中的侧面。完整人设和已发生事实优先。")
            .replace("建议约 4—6 个默认 turn，可按因果需要调整。", "从已发生的第1轮之后续写，建议约4个后续 turn，可按因果需要调整，不重写起因。")
    } else {
        input
    };
    let input = format!(
        "{input}\n## 程序抽中的人物侧面\n{}",
        serde_json::to_string_pretty(&selected).unwrap()
    );
    save(
        &dir,
        "outline-request.json",
        &json!({"system":system,"input":input,"history":[],"model":"gemini-3.8-flash","thinking_enabled":true,"corrector":false}),
    );
    let out = writer
        .write(system, &[], &input, None, false, true)
        .await
        .unwrap();
    save(
        &dir,
        "result.json",
        &json!({"outline":out.value.narrative,"usage":out.usage,"duration_ms":out.metrics.duration_ms}),
    );
    println!(
        "SELECTED={}\n{}",
        serde_json::to_string(&selected).unwrap(),
        out.value.narrative
    );
}
