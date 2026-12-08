use super::clients::{FakeReviewClient, FakeWriter, isolated_turn_prompts, output};
use crate::common::StartupFixture;
use crate::common::{PlanningFixture, fixture_runtime};
use nekos::components::planning::persistence::planning_state;

use nekos_inference::types::ModelOutput;
use nekos_storage::Storage;
use std::{
    future::Future,
    sync::{Arc, Mutex},
};
use time::{Duration, format_description::well_known::Rfc3339};
use tokio::sync::Barrier;

fn instruction_json_section(instructions: &str, heading: &str) -> Option<serde_json::Value> {
    let marker = format!("## {heading}\n");
    let rest = instructions.split_once(&marker)?.1;
    let line = rest.lines().next()?;
    serde_json::from_str(line).ok()
}

#[derive(Clone, Default)]
#[allow(clippy::struct_excessive_bools)]
pub(crate) struct EndpointClient {
    pub(crate) model: Option<&'static str>,
    pub(crate) ready: Option<Arc<Barrier>>,
    pub(crate) calls: Arc<Mutex<Vec<String>>>,
    pub(crate) call_names: Arc<Mutex<Vec<String>>>,
    pub(crate) invalid: bool,
    pub(crate) malformed: bool,
    pub(crate) invalid_component: Option<&'static str>,
    pub(crate) persistent_invalid: bool,
    pub(crate) turn_tone: Option<&'static str>,
    pub(crate) facts: Arc<Mutex<nekos::components::planning::drama::events::FactReview>>,
}

impl EndpointClient {
    fn dynamic_facts(
        &self,
        state: &serde_json::Value,
        input: &serde_json::Value,
    ) -> nekos::components::planning::drama::events::FactReview {
        let mut facts = self.facts.lock().unwrap().clone();
        if facts.reactive_performed.is_none()
            && state["creative"]
                .get("pending_reactive_beat")
                .is_some_and(|v| !v.is_null())
        {
            facts.reactive_performed = Some(true);
        }
        if facts.environment_performed.is_none()
            && state["creative"]
                .get("pending_environment_beat")
                .is_some_and(|v| !v.is_null())
        {
            facts.environment_performed = Some(true);
        }
        if facts.wish_performed.is_none()
            && state["creative"]
                .get("pending_wish_beat")
                .is_some_and(|v| !v.is_null())
        {
            facts.wish_performed = Some(true);
        }
        if facts.running_gag.is_none()
            && let Some(gag) = state["creative"]
                .get("pending_running_gag")
                .filter(|g| !g.is_null())
        {
            let turn = input["drama"]["event_turns"]
                .as_array()
                .and_then(|turns| turns.last())
                .and_then(serde_json::Value::as_u64)
                .and_then(|t| usize::try_from(t).ok())
                .unwrap_or(1);
            let pending_resolution = gag["pending_resolution"].as_bool().unwrap_or(false);
            facts.running_gag = Some(
                nekos::components::planning::drama::events::RunningGagReview {
                    id: gag["id"].as_str().unwrap().to_owned(),
                    performed: true,
                    beat_summary: Some(format!(
                        "beat {}",
                        gag["prior_beats"].as_array().map_or(0, Vec::len) + 1
                    )),
                    closed_in_narrative: pending_resolution,
                    evidence: vec![nekos::components::planning::drama::events::Citation { turn }],
                },
            );
        }
        facts
    }
}

impl nekos_inference::types::StructuredClient for EndpointClient {
    fn cache_identity(&self) -> Option<String> {
        Some(format!("endpoint-fixture:{}", self.model_name()))
    }
    fn model_name(&self) -> &'static str {
        self.model.unwrap_or("endpoint-fixture")
    }
    fn backend_name(&self) -> &'static str {
        "fixture"
    }
    fn complete(
        &self,
        r: nekos_inference::types::StructuredRequest,
    ) -> std::pin::Pin<
        Box<
            dyn Future<Output = nekos_inference::Result<ModelOutput<serde_json::Value>>>
                + Send
                + '_,
        >,
    > {
        Box::pin(async move {
            if !r.input.text().contains("protocol_correction")
                && r.name != "drama_characterizations"
                && let Some(ready) = &self.ready
            {
                ready.wait().await;
            }
            let mut calls = self.calls.lock().unwrap();
            calls.push(r.input.text().into_owned());
            self.call_names.lock().unwrap().push(r.name.clone());
            let input: serde_json::Value = serde_json::from_str(&r.input.text())?;
            if (self.malformed || self.invalid_component == Some(r.name.as_str()))
                && (self.persistent_invalid || input.get("protocol_correction").is_none())
            {
                return Ok(output(serde_json::json!({"background_pipeline":{}})));
            }
            if r.name == "drama_turn_tone" {
                return Ok(output(serde_json::json!({
                    "tone_category": self.turn_tone.unwrap_or("routine_neutral")
                })));
            }
            if matches!(r.name.as_str(), "drama_persona" | "drama_characterizations") {
                assert!(
                    input.get("current_input").is_none(),
                    "committed recognition must not use the uncommitted turn, including at the first boundary"
                );
            }
            let chars = instruction_json_section(&r.instructions, "固定 NPC 名单（characters）")
                .and_then(|v| v.as_array().cloned())
                .expect("planning instructions include static characters roster");
            let mut foreground = chars.clone();
            if self.invalid
                && (self.persistent_invalid || input.get("protocol_correction").is_none())
            {
                foreground.clear();
            }
            let time = if input["current_input"] == "跳时" {
                let at = nekos::components::turns::time::timestamp(
                    input["committed_time"].as_str().unwrap(),
                )
                .unwrap();
                (at + Duration::hours(2)).format(&Rfc3339).unwrap()
            } else {
                input["committed_time"].as_str().unwrap().into()
            };
            if r.name == "background_update" {
                return Ok(output(
                    serde_json::json!({"target_time":time,"foreground":foreground,"updates":[],"visible":[],"offscreen_exits":[]}),
                ));
            }
            if r.name == "relationship_characterizations" {
                return Ok(output(serde_json::json!({
                    "opportunities": [],
                    "realizations": input["drama"]["realization_turns"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .map(|t| serde_json::json!({"turn": t, "groups": []}))
                        .collect::<Vec<_>>()
                })));
            }
            let state = &input["drama"]["state"];
            let reviews = state["directions"].as_array().into_iter().flatten().filter_map(|d| d.get("direction")).map(|e| {
                serde_json::json!({"direction_id":e["id"],"status":"pending","evidence":e["selections"].as_array().unwrap().iter().map(|s| serde_json::json!({"actor":s["actor"],"facet_id":s["facet"]["id"],"realized":false,"turn":null})).collect::<Vec<_>>()})
            }).collect::<Vec<_>>();
            let facts = self.dynamic_facts(state, &input);
            let assessment = serde_json::json!({"reviews":reviews,
                "characterizations":input["drama"]["characterization_candidates"].as_array().into_iter().flatten().map(|c|c["id"].clone()).collect::<Vec<_>>(),
                "eligibility":chars.iter().map(|a|serde_json::json!({"actor":a,"available":true,"exclusions":[],"active_facets":[]})).collect::<Vec<_>>(),
                "block_new_reason":null,"facts":facts,"required_actors":[],"pending_requests":[],"activity_turns":input["drama"]["activity_turns"].as_array().into_iter().flatten().map(|t|serde_json::json!({"turn":t,"scenes":[],"activities":[]})).collect::<Vec<_>>()});
            let mut fields = assessment.as_object().unwrap().clone();
            fields.insert(
                "appearances".into(),
                serde_json::json!(
                    input["drama"]["appearance_turns"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .map(|t| serde_json::json!({"turn":t,"facets":[]}))
                        .collect::<Vec<_>>()
                ),
            );
            fields.retain(|key, _| r.schema["properties"].get(key).is_some());
            Ok(output(serde_json::Value::Object(fields)))
        })
    }
}

/// Background-only workflow configuration with no drama catalogs or policies loaded.
pub(crate) fn background_prompts(
    runtime_fixture: &crate::common::RuntimeFixture,
) -> StartupFixture {
    let mut p = isolated_turn_prompts(runtime_fixture);
    p.planner = nekos::components::planning::config::file::load_planning_config(
        std::path::Path::new("planning.toml"),
    )
    .unwrap()
    .map(|checked| checked.into_unchecked().0);
    p.planner.as_mut().unwrap().relationships.enabled = false;
    p
}

pub(crate) fn endpoint_prompts(runtime_fixture: &crate::common::RuntimeFixture) -> StartupFixture {
    let mut p = isolated_turn_prompts(runtime_fixture);
    let production =
        crate::common::load_config(std::path::Path::new("runtime.toml"), runtime_fixture).unwrap();
    p.planner = production.planner;
    p.drama_designer = production.drama_designer;
    p.planner.as_mut().unwrap().relationships.enabled = false;
    crate::typestate::edit_drama(&mut p, |drama| {
        drama.intervention_mut().activity_coupling.enabled = false;
        // Existing fixtures exercise the pre-review pipeline; review regressions opt in below.
        drama.event_designer_mut().comedy_review_enabled = false;
        drama.event_designer_mut().facet_comedy.enabled = false;
        drama.event_designer_mut().reactive_comedy.enabled = false;
        drama.event_designer_mut().comedy_escalation.enabled = false;
        drama.event_designer_mut().environment.enabled = false;
        drama.event_designer_mut().wish.enabled = false;
        *drama.turn_pressure_mut() = 12.0;
        // Most endpoint fixtures do not exercise characterization applicability.
        drama.characterizations_mut().enabled = false;
        // These endpoint-only regressions deliberately avoid the opt-in creative call.
        for f in drama.facets_mut() {
            f.impact = nekos::components::planning::drama::Impact::SingleOrMultiBeat;
            f.profiles.retain(|p| {
                p.scale == nekos::components::planning::drama::realization::Scale::SingleBeat
            });
        }
        drama.facets_mut().retain(|f| !f.profiles.is_empty());
    });
    p
}

/// Seed committed comparison turns without allocating drama during fixture setup.
pub(crate) async fn warmup_drama(
    runtime_fixture: &crate::common::RuntimeFixture,
    storage: &Storage,
    session: &nekos_contracts::persistence::Session,
) -> nekos_contracts::persistence::Session {
    let mut warmup = endpoint_prompts(runtime_fixture);
    crate::typestate::edit_drama(&mut warmup, |config| {
        *config.turn_pressure_mut() = 0.0;
        *config.minute_cap_mut() = 0.0;
    });
    let runtime = fixture_runtime(
        storage.clone(),
        FakeWriter::successful(3),
        FakeReviewClient::passing(3),
        warmup,
    )
    .unwrap()
    .with_fixture_recognition(Arc::new(EndpointClient::default()));
    for turn in 0..3 {
        runtime
            .run_turn(&session.id, "", &format!("warmup-{turn}"))
            .await
            .unwrap();
    }
    let current = storage.get_session(&session.id).await.unwrap();
    assert!(
        planning_state(storage, &current.boundary())
            .await
            .unwrap()
            .drama
            .as_ref()
            .unwrap()
            .directions
            .is_empty()
    );
    current
}

#[derive(Clone, Default)]
pub(crate) struct CreativeClient {
    pub(crate) ready: Option<Arc<Barrier>>,
    pub(crate) calls: Arc<Mutex<Vec<serde_json::Value>>>,
    pub(crate) call_names: Arc<Mutex<Vec<String>>>,
    pub(crate) empty: bool,
    pub(crate) slow: bool,
    pub(crate) gag_premise: Option<&'static str>,
    pub(crate) escalation_decision:
        Option<nekos::components::planning::designer::EscalationDecision>,
}

impl nekos_inference::types::StructuredClient for CreativeClient {
    fn cache_identity(&self) -> Option<String> {
        Some("creative-fixture-v1".into())
    }
    fn model_name(&self) -> &'static str {
        "creative-fixture"
    }
    fn backend_name(&self) -> &'static str {
        "fixture"
    }
    fn complete(
        &self,
        r: nekos_inference::types::StructuredRequest,
    ) -> std::pin::Pin<
        Box<
            dyn Future<Output = nekos_inference::Result<ModelOutput<serde_json::Value>>>
                + Send
                + '_,
        >,
    > {
        Box::pin(async move {
            let input: serde_json::Value = serde_json::from_str(&r.input.text())?;
            self.calls.lock().unwrap().push(input.clone());
            self.call_names.lock().unwrap().push(r.name.clone());
            if let Some(ready) = &self.ready {
                ready.wait().await;
            }
            if self.slow {
                tokio::time::sleep(std::time::Duration::from_secs(5)).await;
            }
            let value = if r.name == "drama_setups" {
                let target_turn = input["target_turns"][0].as_u64().unwrap_or(1);
                serde_json::json!({"candidates": if self.empty { vec![] } else { vec![serde_json::json!({
                    "detail":"巧克力收好贝壳挂件", "evidence":{"turn": target_turn}, "earliest_time":null
                })] }})
            } else if r.name == "drama_comedy_escalation" {
                let decision = self
                    .escalation_decision
                    .unwrap_or(nekos::components::planning::designer::EscalationDecision::Resolve);
                match decision {
                    nekos::components::planning::designer::EscalationDecision::Drop => {
                        serde_json::json!({
                            "decision": "drop",
                            "opening": null
                        })
                    }
                    nekos::components::planning::designer::EscalationDecision::Escalate
                    | nekos::components::planning::designer::EscalationDecision::Resolve => {
                        let mode = match decision {
                            nekos::components::planning::designer::EscalationDecision::Escalate => {
                                "volley"
                            }
                            nekos::components::planning::designer::EscalationDecision::Resolve => {
                                "closing"
                            }
                            nekos::components::planning::designer::EscalationDecision::Drop => {
                                unreachable!()
                            }
                        };
                        serde_json::json!({
                            "decision": decision,
                            "opening": {
                                "mode": mode,
                                "buildup": "升级开端：巧克力继续把小物当成重要线索",
                                "punch": "巧克力坚定宣布这次绝对不会看错",
                                "aftershock": "香草无奈拆台",
                                "actors": input["foreground"],
                                "selection_actors": [],
                                "unresolved": if mode == "volley" { serde_json::json!("收尾反应") } else { serde_json::Value::Null },
                                "gag_premise": null
                            }
                        })
                    }
                }
            } else {
                let mut selected: Vec<_> = input["task"]["selections"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(|s| s["actor"].clone())
                    .collect();
                if r.name == "drama_payoff" {
                    selected = vec![serde_json::json!("巧克力")];
                }
                let count = usize::try_from(
                    instruction_json_section(&r.instructions, "候选数量上限（candidate_count）")
                        .and_then(|v| v.as_u64())
                        .unwrap_or(3),
                )
                .expect("candidate_count fits in usize");
                serde_json::json!({"candidates": if self.empty { vec![] } else if r.name == "drama_payoff" {
                    (0..count).map(|n| serde_json::json!({"cue":format!("切入{n}：巧克力开始寻找一件喜欢的小物"),
                        "actors":input["foreground"],"selection_actors":selected})).collect::<Vec<_>>()
                } else {
                    let mode = if self.gag_premise.is_some() {
                        "volley"
                    } else {
                        "closing"
                    };
                    (0..count).map(|n| serde_json::json!({
                        "mode": mode,
                        "buildup":format!("开端{n}：巧克力开始寻找一件喜欢的小物"),
                        "punch":"巧克力郑重宣告这是今天最重要的发现",
                        "aftershock":"香草冷静吐槽她根本没收好东西",
                        "actors":input["foreground"],
                        "selection_actors":selected,
                        "unresolved": if mode == "volley" { serde_json::json!("尚待展开的行动") } else { serde_json::Value::Null },
                        "gag_premise": self.gag_premise
                    })).collect::<Vec<_>>()
                }})
            };
            Ok(output(value))
        })
    }
}

pub(crate) fn event_prompts(runtime_fixture: &crate::common::RuntimeFixture) -> StartupFixture {
    let mut p = endpoint_prompts(runtime_fixture);
    let original =
        crate::common::load_config(std::path::Path::new("runtime.toml"), runtime_fixture).unwrap();
    crate::typestate::edit_drama(&mut p, |drama| {
        drama.event_designer_mut().facet_comedy.enabled = true;
        drama.event_designer_mut().facet_comedy.probability = 1.0;
        drama
            .facets_mut()
            .clone_from(original.drama_designer.unwrap().facets());
        for f in drama.facets_mut() {
            f.comedy_eligible = true;
            f.profiles.retain(|p| {
                p.scale == nekos::components::planning::drama::realization::Scale::MultiBeat
            });
        }
    });
    p
}
