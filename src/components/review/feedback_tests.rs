use super::*;
fn context() -> ReviewWorldContext {
    let prompts = crate::components::test_config::review_prompts();
    ReviewWorldContext::new(
        None,
        1,
        "draft-boundary".into(),
        "revision-boundary".into(),
        prompts,
    )
    .unwrap()
}
#[test]
fn checked_feedback_cannot_cross_catalogs_even_when_their_contents_match() {
    let mut first = context();
    let mut second = context();
    let checked = Rejections::new(vec![])
        .check(first.proposals(), false)
        .unwrap();
    first.merge("audit", &checked).unwrap();
    assert!(second.merge("audit", &checked).is_err());
    assert!(second.rejections().is_empty());
}

#[test]
fn empty_proposal_feedback_section_is_omitted_for_both_writer_and_review() {
    let ctx = context();
    assert!(
        !ctx.writer_world_input
            .contains("## 创作提案审查引用与否决反馈")
    );
    assert!(!ctx.writer_world_input.contains("proposal_catalog"));
    assert!(
        !ctx.revision_world_input
            .contains("## 创作提案审查引用与否决反馈")
    );
    assert!(!ctx.revision_world_input.contains("proposal_catalog"));
    assert!(
        !ctx.review_world_input
            .contains("## 创作提案审查引用与否决反馈")
    );
    assert!(!ctx.review_world_input.contains("proposal_catalog"));
}
