use super::*;

use nekos_contracts::Usage;
use nekos_inference::types::ModelMetrics;
#[test]
fn model_handoff_keeps_visible_text_only_and_rejects_opaque_history() {
    let mut history = vec![ModelContent {
        role: "model".into(),
        parts: vec![
            serde_json::json!({"thought":true,"text":"private","thoughtSignature":"signed"}),
            serde_json::json!({"text":"visible","thoughtSignature":"signed","provider_metadata":{}}),
            serde_json::json!({"text":"next"}),
        ],
    }];
    transfer_history(&mut history).unwrap();
    assert_eq!(history, vec![ModelContent::model_text("visible\nnext")]);
    let mut opaque = vec![ModelContent {
        role: "model".into(),
        parts: vec![serde_json::json!({"thought":true,"text":"private"})],
    }];
    assert!(transfer_history(&mut opaque).is_err());
}
#[test]
fn same_attempt_native_parts_are_preserved_and_missing_context_falls_back_to_json() {
    let mut native = ModelContent::model_text("visible");
    native.parts.insert(
        0,
        serde_json::json!({"thought": true, "text": "reason", "thoughtSignature": "signed"}),
    );
    let output = WriterOutput {
        value: serde_json::json!({"narrative":"visible"}),
        usage: Usage::ZERO,
        metrics: ModelMetrics::default(),
        input: None,
        context: Some(native.clone()),
    };
    let (consumed, preserved) = extract_native_response(output).unwrap();
    assert_eq!(preserved, native);
    assert!(consumed.context.is_none());
    let (_, fallback) = extract_native_response(consumed).unwrap();
    assert_eq!(
        fallback,
        ModelContent::model_text(r#"{"narrative":"visible"}"#)
    );
}

#[test]
fn writer_logical_context_groups_committed_and_revision_pairs_with_compaction() {
    use crate::components::context::{HistoryPolicy, StoryContext, TranscriptTurn};
    use crate::components::writing::config::{
        WritingConfig, WritingConfigData, WritingStagePrompts,
    };
    use nekos_contracts::persistence::{ArchivedTurn, Session};
    use nekos_inference::CompactionPolicy;

    let ctx = StoryContext {
        session: Session {
            id: "sess-1".into(),
            player_character: "嘉祥".into(),
            scene_id: None,
            fork_origin: None,
            last_turn_id: Some("turn-2".into()),
            context_revision: 3,
        },
        current_time: "2026-09-03T12:10:00+09:00".into(),
        scene_context: "店内很安静。".into(),
        transcript: vec![
            TranscriptTurn {
                turn: ArchivedTurn {
                    id: "turn-1".into(),
                    session_id: "sess-1".into(),
                    parent_turn_id: None,
                    request_id: "req-1".into(),
                    turn_sequence: 1,
                    user_input: "嘉祥：早安。".into(),
                    end_time: "2026-09-03T12:05:00+09:00".into(),
                },
                narrative: "香草：主人早安。".into(),
            },
            TranscriptTurn {
                turn: ArchivedTurn {
                    id: "turn-2".into(),
                    session_id: "sess-1".into(),
                    parent_turn_id: Some("turn-1".into()),
                    request_id: "req-2".into(),
                    turn_sequence: 2,
                    user_input: "嘉祥：准备开店。".into(),
                    end_time: "2026-09-03T12:10:00+09:00".into(),
                },
                narrative: "巧克力：好耶！".into(),
            },
        ],
    };
    let scope = TurnContext::new(&ctx, "嘉祥：检查烤箱。", "req-3", "att-3");
    let cfg = WritingConfig::new(WritingConfigData {
        instructions: "writer prompt".into(),
        history: HistoryPolicy::compact(50000, 4).unwrap(),
        turn_reminder: None,
        world_boundary: "boundary".into(),
        stage_prompts: WritingStagePrompts::Draft {
            task: "draft task".into(),
        },
    })
    .check()
    .unwrap();

    let mut draft_resp = ModelContent::model_text("draft reply");
    draft_resp.parts[0]["thoughtSignature"] = "sig-draft".into();
    let history = vec![
        ModelContent::user_text("u1"),
        ModelContent::model_text("a1"),
        ModelContent::user_text("u2"),
        ModelContent::model_text("a2"),
        ModelContent::user_text("draft-in"),
        draft_resp.clone(),
        ModelContent::user_text("rev1-in"),
        ModelContent::model_text("rev1-out"),
    ];

    let logical = writer_logical_context(&scope, &cfg, &history, "rev2-in");
    assert_eq!(logical.kind, ContextKind::History);
    assert_eq!(logical.prefix_scope, PrefixScope::Private);
    assert_eq!(
        logical.compaction,
        CompactionPolicy::compact(50000, 4).unwrap()
    );
    assert!(logical.required_from_entry_id.is_none());
    let auth = logical.authority.as_ref().unwrap();
    assert_eq!(auth.lane, "writer");
    assert_eq!(auth.committed_turn_ids, vec!["turn-1", "turn-2"]);
    assert_eq!(logical.fixed.len(), 1);
    assert_eq!(logical.history.len(), 4);
    assert_eq!(logical.history[0].id, "turn-1");
    assert_eq!(logical.history[0].messages, vec![history[0].clone(), history[1].clone()]);
    assert_eq!(logical.history[1].id, "turn-2");
    assert_eq!(logical.history[1].messages, vec![history[2].clone(), history[3].clone()]);
    assert_eq!(logical.history[2].id, "revision:att-3:0");
    assert_eq!(logical.history[2].messages, vec![history[4].clone(), draft_resp]);
    assert_eq!(logical.history[3].id, "revision:att-3:1");
    assert_eq!(logical.history[3].messages, vec![history[6].clone(), history[7].clone()]);
    assert_eq!(logical.input.text(), "rev2-in");
}

#[test]
fn history_lane_outcome_uses_writer_lane_for_reconcile_and_invalidate() {
    let messages = vec![ModelContent::user_text("u")];
    assert!(matches!(
        history_lane_outcome(Some(&messages)),
        HistoryLaneOutcome::Reconcile {
            lane: WRITER_LANE,
            committed_messages,
        } if committed_messages == messages.as_slice()
    ));
    assert!(matches!(
        history_lane_outcome(None),
        HistoryLaneOutcome::Invalidate { lane: WRITER_LANE }
    ));
}

#[tokio::test]
async fn draft_exposes_unrevised_prefix_and_preserves_telemetry_on_validation_failure() {
    use crate::components::context::{HistoryPolicy, StoryContext};
    use crate::components::writing::config::{
        WritingConfig, WritingConfigData, WritingStagePrompts,
    };
    use nekos_contracts::persistence::Session;
    use nekos_inference::types::{CacheFuture, NativeOutput, StructuredRequest};

    struct StubWriter {
        narrative: &'static str,
    }
    impl StructuredClient for StubWriter {
        fn model_name(&self) -> &'static str {
            "stub-writer-model"
        }
        fn backend_name(&self) -> &'static str {
            "stub-backend"
        }
        fn complete(
            &self,
            _: StructuredRequest,
        ) -> CacheFuture<'_, ModelOutput<serde_json::Value>> {
            Box::pin(async { unreachable!("Writing uses native completions") })
        }
        fn complete_native(
            &self,
            _: StructuredRequest,
        ) -> CacheFuture<'_, NativeOutput<serde_json::Value>> {
            let narrative = self.narrative;
            Box::pin(async move {
                Ok(ModelOutput {
                    value: serde_json::json!({ "narrative": narrative }),
                    usage: Usage {
                        input_tokens: 17,
                        ..Usage::ZERO
                    },
                    metrics: ModelMetrics::default(),
                    input: Some("rendered draft".into()),
                    context: Some(ModelContent::model_text(narrative)),
                })
            })
        }
    }

    let ctx = StoryContext {
        session: Session {
            id: "sess-1".into(),
            player_character: "嘉祥".into(),
            scene_id: None,
            fork_origin: None,
            last_turn_id: None,
            context_revision: 0,
        },
        current_time: "2026-09-03T12:10:00+09:00".into(),
        scene_context: "店内很安静。".into(),
        transcript: Vec::new(),
    };
    let scope = TurnContext::new(&ctx, "嘉祥：早安。", "req-1", "att-1");
    let cfg = WritingConfig::new(WritingConfigData {
        instructions: "writer prompt".into(),
        history: HistoryPolicy::compact(50000, 4).unwrap(),
        turn_reminder: None,
        world_boundary: "boundary".into(),
        stage_prompts: WritingStagePrompts::Draft {
            task: "draft task".into(),
        },
    })
    .check()
    .unwrap();
    let committed_history = vec![
        ModelContent::user_text("u1"),
        ModelContent::model_text("a1"),
    ];

    let ok_client = StubWriter {
        narrative: "香草：主人早安。",
    };
    let writing = Writing {
        client: &ok_client,
        config: &cfg,
        history: &committed_history,
    };
    let mut session = writing
        .prepare(&WritingInput {
            turn: scope,
            world_input: "",
            timing: None,
        })
        .unwrap();
    let mut recorded_ok = None;
    let written = writing
        .draft(&scope, &mut session, |raw| async {
            recorded_ok = Some(raw);
            Ok(())
        })
        .await
        .unwrap();
    assert_eq!(written.output.value.narrative, "香草：主人早安。");
    assert_eq!(recorded_ok.unwrap().usage.input_tokens, 17);
    assert_eq!(session.history.len(), 4);
    assert_eq!(
        session.unrevised_committed_prefix(&ctx),
        vec![
            ModelContent::user_text(context_cache_prefix(&ctx)),
            committed_history[0].clone(),
            committed_history[1].clone(),
        ]
    );
    assert_eq!(session.into_history_model(), "stub-writer-model");

    let bad_client = StubWriter {
        narrative: "嘉祥：越界了。",
    };
    let bad_writing = Writing {
        client: &bad_client,
        config: &cfg,
        history: &committed_history,
    };
    let mut bad_session = bad_writing
        .prepare(&WritingInput {
            turn: scope,
            world_input: "",
            timing: None,
        })
        .unwrap();
    let mut recorded_bad = None;
    let err = bad_writing
        .draft(&scope, &mut bad_session, |raw| async {
            recorded_bad = Some(raw);
            Ok(())
        })
        .await
        .err()
        .expect("invalid draft must fail validation");
    assert!(err.to_string().contains("嘉祥："));
    assert_eq!(
        recorded_bad
            .expect("raw stage must be recorded before validation failure")
            .value["narrative"],
        "嘉祥：越界了。"
    );
    assert_eq!(bad_session.history, committed_history);

    let rev_cfg = WritingConfig::new(WritingConfigData {
        instructions: "revision prompt".into(),
        history: HistoryPolicy::compact(50000, 4).unwrap(),
        turn_reminder: None,
        world_boundary: "boundary".into(),
        stage_prompts: WritingStagePrompts::Revision(
            crate::components::writing::config::RevisionPrompts {
                section_intro: "section intro".into(),
                continuation_intro: "continuation intro".into(),
                rules: "rules".into(),
            },
        ),
    })
    .check()
    .unwrap();
    let rev_writing = Writing {
        client: &bad_client,
        config: &rev_cfg,
        history: &committed_history,
    };
    let mut rev_session = writing
        .prepare(&WritingInput {
            turn: scope,
            world_input: "",
            timing: None,
        })
        .unwrap();
    let draft_written = writing
        .draft(&scope, &mut rev_session, |_| async { Ok(()) })
        .await
        .unwrap();
    let history_before_rev = rev_session.history.clone();
    let mut recorded_rev_bad = None;
    let rev_err = rev_writing
        .revise(
            &WritingInput {
                turn: scope,
                world_input: "",
                timing: None,
            },
            &RevisionInput {
                candidate: &draft_written.output.value,
                repair: "fix tone",
            },
            &mut rev_session,
            |raw| async {
                recorded_rev_bad = Some(raw);
                Ok(())
            },
        )
        .await
        .err()
        .expect("invalid revision must fail validation");
    assert!(rev_err.to_string().contains("嘉祥："));
    assert_eq!(
        recorded_rev_bad
            .expect("raw revision stage must be recorded before validation failure")
            .value["narrative"],
        "嘉祥：越界了。"
    );
    assert_eq!(rev_session.history, history_before_rev);
}
