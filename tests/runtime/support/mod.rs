//! Shared workflow fixtures; scenario-specific doubles stay with their tests.
mod clients;
mod planning;
pub(super) use clients::{
    FakeCorrector, FakeWriter, bakery_scene, database, draft, expression_config, output, prompts,
    prompts_with_audit_count,
};
pub(super) use planning::{
    CreativeClient, EndpointClient, background_prompts, endpoint_prompts, event_prompts,
    warmup_drama,
};
