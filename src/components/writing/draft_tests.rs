use super::TurnDraft;

#[test]
fn player_dialogue_prefix_is_rejected_even_with_whitespace_before_colon() {
    for forbidden in ["嘉祥：我来说。", "  嘉祥 ：我来说。", "嘉祥 : 我来说。"]
    {
        let draft = TurnDraft::new(0, forbidden.into());
        assert!(draft.check("嘉祥").is_err(), "{forbidden}");
    }
    let allowed = TurnDraft::new(
        0,
        "巧克力：嘉祥，欢迎回来！\n嘉祥身边的空气暖烘烘的。".into(),
    );
    assert!(allowed.check("嘉祥").is_ok());
}

#[test]
fn player_dialogue_rejects_both_colons_and_preserves_npc_blocks() {
    for narrative in [
        "嘉祥：代替玩家发言。",
        "  嘉祥:代替玩家发言。",
        "香草：正常。\n嘉祥:越界。",
    ] {
        let draft = TurnDraft::new(0, narrative.into());
        assert!(draft.check("嘉祥").is_err());
    }
    let draft = TurnDraft::new(0, "香草:正常。\n巧克力：正常。".into());
    draft.check("嘉祥").unwrap();
}

#[test]
fn writer_rejects_player_blocks() {
    let mut result = TurnDraft::new(1, "巧克力：主人，欢迎回来！".into());
    result.clone().check("嘉祥").unwrap();
    result.narrative = "嘉祥：我回来了。".into();
    assert!(result.check("嘉祥").is_err());
}
