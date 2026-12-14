use super::*;

fn opt(input: &str, note: Option<&str>) -> SuggestedOption {
    SuggestedOption {
        input: input.into(),
        note: note.map(str::to_owned),
    }
}

#[test]
fn accepts_valid_player_dialogue_action_block_and_optional_note() {
    let set = OptionSet::new(vec![
        opt(
            "嘉祥：*伸手探了探烤盘边沿的热度*先把炉温降十度，免得外层提前上色。",
            Some("海绵蛋糕烤制初期炉温过高会导致表面结皮而内部未熟。"),
        ),
        opt("嘉祥：香草，帮我拿一下温度计。", None),
        opt("[走进厨房查看发酵箱湿度表]", None),
    ]);
    set.clone().check(3, "嘉祥").unwrap();
    set.check(3, "  嘉祥  ").unwrap();
}

#[test]
fn rejects_wrong_count_duplicates_multiline_command_prefix_and_blank_notes() {
    let valid = vec![
        opt("嘉祥：第一句。", None),
        opt("嘉祥：第二句。", Some("说明")),
    ];
    assert!(OptionSet::new(valid.clone()).check(3, "嘉祥").is_err());

    let dup = OptionSet::new(vec![
        opt("嘉祥：第一句。", None),
        opt("  嘉祥：第一句。  ", None),
    ]);
    assert!(dup.check(2, "嘉祥").is_err());

    for bad_input in [
        "",
        "   ",
        ":choose 1",
        "  :help",
        "嘉祥：第一行\n第二行",
        "嘉祥：第一行\r第二行",
        "嘉祥：单行\n",
        "巧克力：主人早安！",
        "  巧克力 ：主人早安！",
        "嘉祥:用半角冒号",
        "嘉祥 ：冒号前有空格",
        "嘉祥：",
        "嘉祥：   ",
        "随便说句话",
        "[]",
        "[   ]",
        "[嘉祥：括在方括号里的对白]",
        "[巧克力：对白]",
        "[动作一] 巧克力：你好 [动作二]",
        "[第一个动作][第二个动作]",
    ] {
        let set = OptionSet::new(vec![opt(bad_input, None)]);
        assert!(
            set.check(1, "嘉祥").is_err(),
            "expected rejection for input {bad_input:?}"
        );
    }

    for bad_note in ["", "   ", "第一行\n第二行", "第一行\r\n第二行"] {
        let set = OptionSet::new(vec![opt("嘉祥：你好。", Some(bad_note))]);
        assert!(
            set.check(1, "嘉祥").is_err(),
            "expected rejection for note {bad_note:?}"
        );
    }
}

#[test]
fn wire_rejects_unknown_fields() {
    for extra in ["label", "situation", "kind"] {
        assert!(
            serde_json::from_value::<SuggestedOption>(serde_json::json!({
                extra: "旧字段",
                "input": "嘉祥：你好。",
                "note": null
            }))
            .is_err(),
            "expected rejection for unknown field {extra}"
        );
    }
}
