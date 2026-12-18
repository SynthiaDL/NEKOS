use super::*;
use axum::body::to_bytes;
use nekos::components::context::TranscriptTurn;
use nekos_contracts::persistence::{ArchivedTurn, Session};

impl Published {
    fn from_story(story: Option<Arc<StoryContext>>) -> Self {
        Self {
            version: Uuid::now_v7(),
            info: Value::Null,
            story,
            adv: Arc::default(),
            images: None,
        }
    }
}

fn empty_execution(events: Vec<Event>) -> Execution {
    Execution {
        events,
        quit: false,
        failure: None,
    }
}

#[test]
fn web_notices_are_not_overwritten_by_terminal_render() {
    let cancelled = output(&empty_execution(vec![Event::TurnCancelled])).unwrap();
    assert_eq!(cancelled["notice"], json!("已取消生成"));
    assert!(cancelled.get("text").is_none());

    let missing = output(&empty_execution(vec![Event::SceneMissing("ghost".into())])).unwrap();
    let notice = missing["notice"].as_str().unwrap();
    assert!(notice.contains("ghost"), "{notice}");
    assert!(!notice.contains("--file"), "{notice}");

    let player = output(&empty_execution(vec![Event::PlayerRequired])).unwrap();
    assert_eq!(player["notice"], json!("请在电脑上设置默认角色"));
}

#[tokio::test]
async fn published_page_handles_bounds_and_opening() {
    let mut transcript = Vec::new();
    for seq in 1..=16u64 {
        transcript.push(TranscriptTurn {
            turn: ArchivedTurn {
                id: format!("t-{seq}"),
                session_id: "s-1".into(),
                parent_turn_id: (seq > 1).then(|| format!("t-{}", seq - 1)),
                request_id: format!("req-{seq}"),
                turn_sequence: seq,
                user_input: format!("in-{seq}"),
                end_time: "2026-01-01T00:00:00Z".into(),
            },
            narrative: format!("body-{seq}"),
        });
    }
    let story = Arc::new(StoryContext {
        session: Session {
            id: "s-1".into(),
            scene_id: Some("la-soleil-friday".into()),
            player_character: "嘉祥".into(),
            last_turn_id: Some("t-16".into()),
            context_revision: 0,
            fork_origin: None,
        },
        scene_context: "开场前情".into(),
        current_time: "2026-01-01T00:00:00Z".into(),
        transcript,
    });
    let published = Published::from_story(Some(story));

    assert_eq!(published.page(17).status(), Code::CONFLICT);

    let latest = published.page(16);
    assert_eq!(latest.status(), Code::OK);
    let latest_json: Value =
        serde_json::from_slice(&to_bytes(latest.into_body(), 65536).await.unwrap()).unwrap();
    assert_eq!(latest_json["before"], json!(1));
    assert!(latest_json["opening"].is_null());
    assert!(latest_json["openingBackground"].is_null());
    assert_eq!(latest_json["turns"].as_array().unwrap().len(), 15);

    let first = published.page(1);
    assert_eq!(first.status(), Code::OK);
    let first_json: Value =
        serde_json::from_slice(&to_bytes(first.into_body(), 65536).await.unwrap()).unwrap();
    assert_eq!(first_json["before"], json!(0));
    assert_eq!(first_json["opening"], json!("开场前情"));
    assert_eq!(first_json["openingBackground"], "/adv/living-morning.png");
    assert_eq!(first_json["turns"].as_array().unwrap().len(), 1);
}
