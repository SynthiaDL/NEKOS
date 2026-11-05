use super::clients::{FakeCorrector, FakeWriter, output, prompts};
use crate::common::StartupFixture;
use crate::common::{PlanningFixture, fixture_runtime};
use nekos::components::planning::persistence::planning_state;
use nekos::{inference::types::ModelOutput, storage::Storage};
use std::{
    future::Future,
    sync::{Arc, Mutex},
};
use time::{Duration, format_description::well_known::Rfc3339};
use tokio::sync::Barrier;

#[derive(Clone, Default)]
#[allow(clippy::struct_excessive_bools)]
pub(crate) struct EndpointClient {
    pub(crate) model: Option<&'static str>,
    pub(crate) ready: Option<Arc<Barrier>>,
    pub(crate) calls: Arc<Mutex<Vec<String>>>,
    pub(crate) invalid: bool,
    pub(crate) malformed: bool,
    pub(crate) invalid_component: Option<&'static str>,
    pub(crate) persistent_invalid: bool,
    pub(crate) facts: Arc<Mutex<nekos::components::planning::drama::events::FactReview>>,
}

impl nekos::inference::types::StructuredClient for EndpointClient {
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
        r: nekos::inference::types::StructuredRequest,
    ) -> std::pin::Pin<
        Box<
            dyn Future<Output = nekos::inference::Result<ModelOutput<serde_json::Value>>>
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
            let input: serde_json::Value = serde_json::from_str(&r.input.text())?;
            if (self.malformed || self.invalid_component == Some(r.name.as_str()))
                && (self.persistent_invalid || input.get("protocol_correction").is_none())
            {
                return Ok(output(serde_json::json!({"background_pipeline":{}})));
            }
            if matches!(
                r.name.as_str(),
                "drama_persona" | "drama_metrics" | "drama_characterizations"
            ) {
                assert!(
                    input.get("current_input").is_none(),
                    "committed recognition must not use the uncommitted turn, including at the first boundary"
                );
            }
            let chars = input["characters"].as_array().unwrap();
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
                    serde_json::json!({"target_time":time,"foreground":foreground,"updates":[],"visible":[]}),
                ));
            }
            if r.name == "relationship_characterizations" {
                return Ok(output(serde_json::json!({
                    "opportunities": [],
                    "block_new_reason": null,
                    "realizations": input["drama"]["realization_turns"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .map(|t| serde_json::json!({"turn":t["turn"],"groups":[]}))
                        .collect::<Vec<_>>()
                })));
            }
            let state = &input["drama"]["state"];
            let reviews = state["directions"].as_array().into_iter().flatten().filter_map(|d| d.get("episode")).map(|e| {
                serde_json::json!({"episode_id":e["id"],"status":"pending","evidence":e["selections"].as_array().unwrap().iter().map(|s| serde_json::json!({"actor":s["actor"],"facet_id":s["facet"]["id"],"realized":false,"turn":null})).collect::<Vec<_>>()})
            }).collect::<Vec<_>>();
            let metrics = if input["drama"]["metrics_ready"] == true {
                let evidence: Vec<_> = input["drama"]["metric_window"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .take(2)
                    .map(|t| serde_json::json!({"turn":t["turn"]}))
                    .collect();
                serde_json::json!({"actors":chars.iter().map(|a|serde_json::json!({"actor":a,
                    "persona_facets":"mostly_repeating","evidence":evidence})).collect::<Vec<_>>()})
            } else {
                serde_json::Value::Null
            };
            let assessment = serde_json::json!({"metrics":metrics,"reviews":reviews,
                "characterizations":input["drama"]["characterization_candidates"].as_array().into_iter().flatten().map(|c|c["id"].clone()).collect::<Vec<_>>(),
                "eligibility":chars.iter().map(|a|serde_json::json!({"actor":a,"available":true,"exclusions":[],"active_facets":[]})).collect::<Vec<_>>(),
                "block_new_reason":null,"facts":*self.facts.lock().unwrap(),"required_actors":[],"pending_requests":[],"activity_recheck":null,"activity_turns":input["drama"]["activity_turns"].as_array().into_iter().flatten().map(|t|serde_json::json!({"turn":t["turn"],"scenes":[],"activities":[]})).collect::<Vec<_>>()});
            let mut fields = assessment.as_object().unwrap().clone();
            fields.insert(
                "appearances".into(),
                serde_json::json!(
                    input["drama"]["appearance_turns"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .map(|t| serde_json::json!({"turn":t["turn"],"facets":[]}))
                        .collect::<Vec<_>>()
                ),
            );
            fields.retain(|key, _| r.schema["properties"].get(key).is_some());
            Ok(output(serde_json::Value::Object(fields)))
        })
    }
}

/// Background-only workflow configuration with no drama catalogs or policies loaded.
pub(crate) fn background_prompts() -> StartupFixture {
    let mut p = prompts();
    p.planner = nekos::components::planning::config::file::load_planning_config(
        std::path::Path::new("planning.toml"),
    )
    .unwrap();
    p.planner.as_mut().unwrap().relationships.enabled = false;
    p
}

pub(crate) fn endpoint_prompts() -> StartupFixture {
    let mut p = prompts();
    let production = crate::common::load_config(std::path::Path::new("runtime.toml")).unwrap();
    p.planner = production.planner;
    p.drama_designer = production.drama_designer;
    p.planner.as_mut().unwrap().relationships.enabled = false;
    crate::typestate::edit_drama(&mut p, |drama| {
        drama.intervention_mut().activity_coupling.enabled = false;
        // Existing fixtures exercise the pre-review pipeline; review regressions opt in below.
        drama.event_designer_mut().opening_review_enabled = false;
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
    storage: &Storage,
    session: &nekos::contracts::persistence::Session,
) -> nekos::contracts::persistence::Session {
    let mut warmup = endpoint_prompts();
    crate::typestate::edit_drama(&mut warmup, |config| {
        *config.turn_pressure_mut() = 0.0;
        *config.minute_cap_mut() = 0.0;
        config.intervention_mut().persona_pressure = 0.0;
    });
    let runtime = fixture_runtime(
        storage.clone(),
        FakeWriter::successful(3),
        FakeCorrector::passing(3),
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
        planning_state(storage, &current)
            .await
            .unwrap()
            .drama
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
    pub(crate) empty: bool,
    pub(crate) slow: bool,
}

impl nekos::inference::types::StructuredClient for CreativeClient {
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
        r: nekos::inference::types::StructuredRequest,
    ) -> std::pin::Pin<
        Box<
            dyn Future<Output = nekos::inference::Result<ModelOutput<serde_json::Value>>>
                + Send
                + '_,
        >,
    > {
        Box::pin(async move {
            let input: serde_json::Value = serde_json::from_str(&r.input.text())?;
            self.calls.lock().unwrap().push(input.clone());
            if let Some(ready) = &self.ready {
                ready.wait().await;
            }
            if self.slow {
                tokio::time::sleep(std::time::Duration::from_secs(5)).await;
            }
            let value = if input["phase"] == "setups" {
                serde_json::json!({"events": input["task"].as_array().unwrap().iter().map(|e| serde_json::json!({"event_id":e["id"],"candidates":[{
                    "detail":"巧克力收好贝壳挂件", "existing_evidence":null, "future_direction":"向大家展示挂件", "earliest_time":null,
                    "required_conditions":["挂件已收好"], "invalidating_conditions":["挂件丢失"]
                }]})).collect::<Vec<_>>()})
            } else {
                let mut selected: Vec<_> = input["task"]["episode"]["selections"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter(|s| s["realization"]["scale"] == "multi_beat")
                    .map(|s| s["actor"].clone())
                    .collect();
                if input["phase"] == "payoff" {
                    selected = vec![serde_json::json!("巧克力")];
                }
                serde_json::json!({"candidates": if self.empty { vec![] } else {
                    (0..5).map(|n| serde_json::json!({"beginning":format!("开端{n}：巧克力开始寻找一件喜欢的小物"),"new_details":[format!("相容细节{n}")],
                        "actors":input["foreground"],"selection_actors":selected,"unresolved":"尚待展开的行动"})).collect::<Vec<_>>()
                }})
            };
            Ok(output(value))
        })
    }
}

pub(crate) fn event_prompts() -> StartupFixture {
    let mut p = endpoint_prompts();
    let original = crate::common::load_config(std::path::Path::new("runtime.toml")).unwrap();
    crate::typestate::edit_drama(&mut p, |drama| {
        drama
            .facets_mut()
            .clone_from(original.drama_designer.unwrap().facets());
        for f in drama.facets_mut() {
            f.profiles.retain(|p| {
                p.scale == nekos::components::planning::drama::realization::Scale::MultiBeat
            });
        }
    });
    p
}
