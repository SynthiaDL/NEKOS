use super::support::{FakeCorrector, FakeWriter, database, draft, expression_config, prompts};
use crate::common::fixture_runtime;
use nekos::components::error::Error as ComponentError;
use nekos::repository::Repository;

#[tokio::test]
async fn expression_draw_reaches_writer_without_planner_and_replays_after_failure() {
    let (_directory, storage) = database().await;
    let session = Repository::new(&storage)
        .create_session("2026-09-03T12:00:00+09:00", "", "桂")
        .await
        .unwrap();
    let mut config = prompts();
    config.writer.expression_styles = Some(expression_config());
    let writer = FakeWriter::new(vec![
        Err(ComponentError::InvalidModelOutput("writer failed".into()).into()),
        Ok(draft(1, "草莓：我想尝尝。")),
    ]);
    let inputs = writer.writes.clone();
    let runtime =
        fixture_runtime(storage.clone(), writer, FakeCorrector::passing(1), config).unwrap();
    assert!(
        runtime
            .run_turn(&session.id, "大家想吃什么？", Some("expression-failure"))
            .await
            .is_err()
    );
    assert!(storage.history(&session.id).await.unwrap().is_empty());
    runtime
        .run_turn(&session.id, "大家想吃什么？", Some("expression-retry"))
        .await
        .unwrap();
    let stages = storage.attempts(&session.id).await.unwrap();
    let mut saved_draws = Vec::new();
    for attempt in stages {
        let stages = storage.stages(&attempt.id).await.unwrap();
        assert!(!stages.iter().any(|s| s.stage == "drama_draw"));
        let draws = stages
            .iter()
            .filter(|s| s.stage == "expression_draw")
            .collect::<Vec<_>>();
        assert_eq!(draws.len(), 1);
        let value: serde_json::Value = serde_json::from_str(&draws[0].output).unwrap();
        assert_eq!(value.as_array().unwrap().len(), 6);
        assert!(!value.as_array().unwrap().iter().any(|v| v["actor"] == "桂"));
        assert!(
            value
                .as_array()
                .unwrap()
                .iter()
                .any(|v| v["actor"] == "草莓")
        );
        saved_draws.push(value);
    }
    assert_eq!(saved_draws.len(), 2);
    assert_eq!(saved_draws[0], saved_draws[1]);
    let inputs = inputs.lock().unwrap();
    assert_eq!(inputs[0], inputs[1]);
    assert!(inputs[0].contains("## 本轮独立表达签"));
    assert!(inputs[0].contains("omit 与玩家控制边界优先"));
}
