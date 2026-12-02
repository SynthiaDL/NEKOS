//! Advisory player options generation, validation, configuration, and boundary persistence.
pub mod config;
pub mod persistence;
pub mod types;

pub use config::{CheckedOptionsConfig, OptionsConfig};
pub use persistence::{
    CheckedStoredOptions, OPTIONS_DOCUMENT_KIND, OPTIONS_DOCUMENT_VERSION, OPTIONS_NAMESPACE,
    StoredOptions, StoredOptionsData, load_options, save_options,
};
pub use types::{CheckedOptionSet, OptionSet, SuggestedOption};

use crate::components::{
    context::{SnapshotIsolation, TurnContext},
    error::Error as ComponentError,
    planning::OptionsWorldView,
    prompt::render_player_character,
};
use nekos_inference::types::{
    CallInput, CallOptions, ModelOutput, SchemaValue, StructuredClient, StructuredRequest,
};
use serde::Serialize;
use serde_json::Value;

#[derive(Debug, Clone)]
pub struct GeneratedOptions {
    pub option_set: CheckedOptionSet,
    pub stages: Vec<(String, ModelOutput<Value>)>,
}

#[derive(Debug)]
pub struct GenerateOptionsError {
    pub source: crate::Error,
    pub stages: Vec<(String, ModelOutput<Value>)>,
}

impl std::fmt::Display for GenerateOptionsError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        std::fmt::Display::fmt(&self.source, f)
    }
}

impl std::error::Error for GenerateOptionsError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        Some(self.source.as_ref())
    }
}

impl GenerateOptionsError {
    pub fn into_error(self) -> crate::Error {
        self.source
    }
}

#[derive(Serialize)]
struct OptionsInput<'a> {
    #[serde(skip_serializing_if = "Option::is_none")]
    world: Option<&'a OptionsWorldView<'a>>,
    current_time: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    player_hint: Option<&'a str>,
}

fn render_options_instructions(
    template: &str,
    player_character: &str,
    option_count: usize,
) -> String {
    let rendered = render_player_character(template, player_character);
    if rendered.contains("{{OPTION_COUNT}}") {
        rendered.replace("{{OPTION_COUNT}}", &option_count.to_string())
    } else {
        let trimmed = rendered.trim_end_matches('\n');
        format!("{trimmed}\n\n本任务固定生成 {option_count} 条候选选项。")
    }
}

#[derive(Serialize)]
struct ProtocolCorrection<'a> {
    error: String,
    rejected_output: &'a Value,
    instruction: &'static str,
}

fn parse_and_validate_options(
    value: Value,
    schema: &Value,
    option_count: usize,
    player_character: &str,
) -> crate::Result<CheckedOptionSet> {
    let checked = SchemaValue::new(value).check(schema, "options")?;
    let option_set: OptionSet = checked.decode()?;
    Ok(option_set.check(option_count, player_character)?)
}

pub async fn generate_options(
    client: &(impl StructuredClient + ?Sized),
    config: &CheckedOptionsConfig,
    turn: &TurnContext<'_>,
    world: Option<&OptionsWorldView<'_>>,
    player_hint: Option<&str>,
) -> std::result::Result<GeneratedOptions, GenerateOptionsError> {
    let mut stages = Vec::new();
    let fail = |source: crate::Error, stages| Err(GenerateOptionsError { source, stages });

    if !config.enabled {
        return fail(
            ComponentError::InvalidConfiguration("options generation is disabled".into()).into(),
            stages,
        );
    }
    if let Err(error) = turn.context.require_player() {
        return fail(error.into(), stages);
    }

    let player_character = turn.context.session.player_character.trim();
    let player_hint = player_hint.map(str::trim).filter(|s| !s.is_empty());
    let instructions =
        render_options_instructions(&config.instructions, player_character, config.option_count);

    let schema = match serde_json::to_value(schemars::schema_for!(OptionSet)) {
        Ok(schema) => schema,
        Err(error) => return fail(error.into(), stages),
    };

    let base_input = OptionsInput {
        current_time: &turn.context.current_time,
        player_hint,
        world,
    };
    let base_input_value = match serde_json::to_value(&base_input) {
        Ok(value) => value,
        Err(error) => return fail(error.into(), stages),
    };
    let mut input_text = match serde_json::to_string(&base_input_value) {
        Ok(text) => text,
        Err(error) => return fail(error.into(), stages),
    };

    let options = CallOptions {
        thinking_enabled: client
            .effective_options(CallOptions::default())
            .thinking_enabled
            .or(Some(config.thinking_enabled)),
        ..Default::default()
    };

    for attempt in 0..=config.protocol_repair_attempts {
        let stage_name = if attempt == 0 {
            "options_generation".to_owned()
        } else {
            format!("options_repair_{attempt}")
        };
        let request = StructuredRequest {
            logical_context: Some(turn.snapshot(
                "options_generation",
                config.history,
                SnapshotIsolation::Linear,
                CallInput::Text(input_text.clone()),
            )),
            name: "options".into(),
            instructions: instructions.clone(),
            input: CallInput::Text(input_text.clone()),
            schema: schema.clone(),
            options: options.clone(),
        };

        let mut raw = match client.complete_native(request).await {
            Ok(output) => output.into_completion(),
            Err(error) => return fail(error.into(), stages),
        };
        raw.input = Some(input_text);
        stages.push((stage_name, raw));

        let recorded_value = stages
            .last()
            .expect("stage was just pushed")
            .1
            .value
            .clone();
        match parse_and_validate_options(
            recorded_value.clone(),
            &schema,
            config.option_count,
            player_character,
        ) {
            Ok(option_set) => {
                return Ok(GeneratedOptions { option_set, stages });
            }
            Err(error) => {
                if attempt == config.protocol_repair_attempts {
                    return fail(error, stages);
                }
                let mut repair_payload = base_input_value.clone();
                repair_payload["protocol_correction"] = match serde_json::to_value(
                    ProtocolCorrection {
                        error: format!("{error:#}"),
                        rejected_output: &recorded_value,
                        instruction: "Repair only the option count, format, uniqueness, single-line, or player-speaker boundary violation reported in `error`. Keep valid in-character content.",
                    },
                ) {
                    Ok(value) => value,
                    Err(ser_err) => return fail(ser_err.into(), stages),
                };
                input_text = match serde_json::to_string(&repair_payload) {
                    Ok(text) => text,
                    Err(ser_err) => return fail(ser_err.into(), stages),
                };
            }
        }
    }

    unreachable!()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::components::{
        context::{HistoryPolicy, StoryContext, TranscriptTurn},
        planning::state::PlanningState,
    };
    use nekos_contracts::{
        Usage,
        persistence::{ArchivedTurn, Session},
    };
    use nekos_inference::{
        CompactionPolicy, ContextKind, PrefixScope,
        types::{CacheFuture, ConfiguredClient, ModelMetrics, NativeOutput},
    };
    use std::sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
    };

    struct MockOptionsClient {
        responses: Vec<Value>,
        recorded_requests: Arc<Mutex<Vec<StructuredRequest>>>,
        call_index: AtomicUsize,
    }

    impl MockOptionsClient {
        fn new(responses: Vec<Value>) -> Self {
            Self {
                responses,
                recorded_requests: Arc::new(Mutex::new(Vec::new())),
                call_index: AtomicUsize::new(0),
            }
        }

        fn requests(&self) -> Vec<StructuredRequest> {
            self.recorded_requests.lock().unwrap().clone()
        }
    }

    impl StructuredClient for MockOptionsClient {
        fn model_name(&self) -> &'static str {
            "mock-options-model"
        }

        fn backend_name(&self) -> &'static str {
            "mock-backend"
        }

        fn complete(&self, request: StructuredRequest) -> CacheFuture<'_, ModelOutput<Value>> {
            let idx = self.call_index.fetch_add(1, Ordering::Relaxed);
            self.recorded_requests.lock().unwrap().push(request);
            let value = self.responses[idx].clone();
            Box::pin(async move {
                Ok(ModelOutput {
                    value,
                    usage: Usage {
                        input_tokens: 10 + u64::try_from(idx).unwrap(),
                        output_tokens: 5,
                        total_tokens: 15 + u64::try_from(idx).unwrap(),
                        ..Usage::ZERO
                    },
                    metrics: ModelMetrics {
                        duration_ms: 20,
                        request_attempts: 1,
                        retry_wait_ms: 0,
                        ..ModelMetrics::default()
                    },
                    input: None,
                    context: (),
                })
            })
        }

        fn complete_native(
            &self,
            request: StructuredRequest,
        ) -> CacheFuture<'_, NativeOutput<Value>> {
            Box::pin(async move { Ok(self.complete(request).await?.with_context(None)) })
        }
    }

    fn checked_config(
        protocol_repair_attempts: usize,
        thinking_enabled: bool,
    ) -> CheckedOptionsConfig {
        OptionsConfig::new(config::OptionsConfigData {
            enabled: true,
            option_count: 3,
            history: HistoryPolicy::Compact {
                compaction_limit: 60000,
                retain_turns: 2,
            },
            thinking_enabled,
            protocol_repair_attempts,
            instructions: "扮演 {{PLAYER_CHARACTER}} 的参谋。".into(),
        })
        .check()
        .unwrap()
    }

    fn story_context() -> StoryContext {
        StoryContext {
            session: Session {
                id: "sess-1".into(),
                player_character: "嘉祥".into(),
                scene_id: None,
                fork_origin: None,
                last_turn_id: Some("turn-1".into()),
                context_revision: 0,
            },
            current_time: "2026-09-03T12:05:00+09:00".into(),
            scene_context: "早晨的 La Soleil 店面。".into(),
            transcript: vec![TranscriptTurn {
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
            }],
        }
    }

    fn valid_response_json() -> Value {
        serde_json::json!({
            "options": [
                {
                    "input": "  嘉祥：*检查温度计*今天湿度偏高，蛋白霜再多打十秒。 ",
                    "note": "  高湿度下蛋白霜稳定性下降。 "
                },
                {
                    "input": "嘉祥：香草，红茶水烧好了吗？",
                    "note": null
                },
                {
                    "input": "[拉开店门的风铃检查门锁]",
                    "note": null
                }
            ]
        })
    }

    #[tokio::test]
    async fn generate_options_builds_snapshot_request_respects_options_and_trims_valid_output() {
        let mock = MockOptionsClient::new(vec![valid_response_json()]);
        let recorded = Arc::clone(&mock.recorded_requests);
        let client = ConfiguredClient::new(
            mock,
            CallOptions {
                thinking_enabled: Some(false),
                ..Default::default()
            },
        );
        let config = checked_config(1, true);
        let ctx = story_context();
        let turn = TurnContext::new(&ctx, "", "req-opt", "att-opt");
        let mut planning = PlanningState::default();
        planning.background.foreground = vec!["香草".into()];
        let world = planning.options_view();

        let result = generate_options(
            &client,
            &config,
            &turn,
            Some(&world),
            Some("  问问店里的准备情况  "),
        )
        .await
        .unwrap();

        assert_eq!(result.stages.len(), 1);
        assert_eq!(result.stages[0].0, "options_generation");
        assert!(result.stages[0].1.input.is_some());
        assert_eq!(
            result.option_set.options[0].input,
            "嘉祥：*检查温度计*今天湿度偏高，蛋白霜再多打十秒。"
        );
        assert_eq!(
            result.option_set.options[0].note.as_deref(),
            Some("高湿度下蛋白霜稳定性下降。")
        );

        let reqs = recorded.lock().unwrap().clone();
        assert_eq!(reqs.len(), 1);
        let req = &reqs[0];
        assert_eq!(
            req.instructions,
            "扮演 嘉祥 的参谋。\n\n本任务固定生成 3 条候选选项。"
        );
        assert_eq!(req.options.thinking_enabled, Some(false));
        let lc = req.logical_context.as_ref().unwrap();
        assert_eq!(
            lc.kind,
            ContextKind::Snapshot {
                isolation: SnapshotIsolation::Linear,
            }
        );
        assert_eq!(lc.prefix_scope, PrefixScope::Private);
        assert_eq!(
            lc.compaction,
            CompactionPolicy::Compact {
                limit_tokens: 60000,
                retain_turns: 2,
            }
        );
        assert_eq!(lc.authority.as_ref().unwrap().lane, "options_generation");
        let input_json: Value = serde_json::from_str(&req.input.text()).unwrap();
        assert_eq!(input_json["current_time"], "2026-09-03T12:05:00+09:00");
        assert!(input_json.get("player_character").is_none());
        assert!(input_json.get("option_count").is_none());
        assert_eq!(input_json["player_hint"], "问问店里的准备情况");
        assert_eq!(
            input_json["world"]["foreground"],
            serde_json::json!(["香草"])
        );
        assert_eq!(
            render_options_instructions(
                "为 {{PLAYER_CHARACTER}} 生成 {{OPTION_COUNT}} 条选项。",
                "嘉祥",
                3
            ),
            "为 嘉祥 生成 3 条选项。"
        );
    }

    #[tokio::test]
    async fn generate_options_repairs_invalid_output_and_records_every_stage() {
        let bad_npc = serde_json::json!({
            "options": [
                {"input": "巧克力：主人早安！", "note": null},
                {"input": "嘉祥：嗯。", "note": null},
                {"input": "[点头]", "note": null}
            ]
        });
        let client = MockOptionsClient::new(vec![bad_npc.clone(), valid_response_json()]);
        let config = checked_config(1, true);
        let ctx = story_context();
        let turn = TurnContext::new(&ctx, "", "req-opt", "att-opt");

        let result = generate_options(&client, &config, &turn, None, None)
            .await
            .unwrap();
        assert_eq!(result.stages.len(), 2);
        assert_eq!(result.stages[0].0, "options_generation");
        assert_eq!(result.stages[0].1.value, bad_npc);
        assert_eq!(result.stages[1].0, "options_repair_1");

        let reqs = client.requests();
        assert_eq!(reqs.len(), 2);
        assert_eq!(reqs[1].options.thinking_enabled, Some(true));
        let repair_json: Value = serde_json::from_str(&reqs[1].input.text()).unwrap();
        assert!(repair_json.get("player_hint").is_none());
        assert!(repair_json.get("world").is_none());
        assert!(repair_json.get("player_character").is_none());
        assert_eq!(
            repair_json["protocol_correction"]["rejected_output"],
            bad_npc
        );
        assert!(
            repair_json["protocol_correction"]["error"]
                .as_str()
                .unwrap()
                .contains("巧克力")
        );
    }

    #[tokio::test]
    async fn generate_options_preserves_recorded_stages_when_repair_exhausts() {
        let bad_schema = serde_json::json!({
            "options": [
                {"label": "extra", "input": "嘉祥：你好。", "note": null}
            ]
        });
        let bad_count = serde_json::json!({
            "options": [
                {"input": "嘉祥：只有一条。", "note": null}
            ]
        });
        let client = MockOptionsClient::new(vec![bad_schema, bad_count]);
        let config = checked_config(1, true);
        let ctx = story_context();
        let turn = TurnContext::new(&ctx, "", "req-opt", "att-opt");

        let err = generate_options(&client, &config, &turn, None, None)
            .await
            .unwrap_err();
        assert_eq!(err.stages.len(), 2);
        assert_eq!(err.stages[0].0, "options_generation");
        assert_eq!(err.stages[1].0, "options_repair_1");
        assert!(err.source.to_string().contains("options count mismatch"));
    }
}
