//! Shared workflow fixtures; scenario-specific doubles stay with their tests.
mod clients;
mod planning;
pub(super) use clients::{
    FakeReviewClient, FakeWriter, bakery_scene, database, draft, isolated_turn_prompts,
    isolated_turn_prompts_with_audit_count, output, rejected_context, review_wire,
};
pub(super) use planning::{
    CreativeClient, EndpointClient, background_prompts, endpoint_prompts, event_prompts,
    warmup_drama,
};
