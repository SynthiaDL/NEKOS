//! Shared workflow fixtures; scenario-specific doubles stay with their tests.
mod clients;
mod planning;
mod planning_client;
mod turn;
pub(super) use clients::{
    FakeReviewClient, FakeWriter, bakery_scene, database, draft, isolated_turn_prompts,
    isolated_turn_prompts_with_audit_count, output, rejected_context, review_wire,
};
pub(super) use planning::{
    EndpointClient, background_prompts, drama_prompts, endpoint_prompts, environment_endpoint,
    environment_prompts, event_prompts, warmup_drama,
};
pub(super) use planning_client::TestPlanningClient;
pub(super) use turn::{PlanningFixture, TurnFixture, fixture_runtime, fixture_runtime_with_adv};
