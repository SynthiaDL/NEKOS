//! End-to-end workflow contracts, grouped by behavior.
#[path = "support/planning_config.rs"]
mod planning_config;

#[path = "runtime/adv.rs"]
mod adv;
#[path = "runtime/audits.rs"]
mod audits;
#[path = "runtime/commit.rs"]
mod commit;
mod common;
#[path = "runtime/creative.rs"]
mod creative;
#[path = "runtime/drama.rs"]
mod drama;
#[path = "runtime/environment.rs"]
mod environment;
#[path = "runtime/expression_tasks.rs"]
mod expression_tasks;
#[path = "runtime/history.rs"]
mod history;
#[path = "runtime/migration.rs"]
mod migration;
#[path = "runtime/options.rs"]
mod options;
#[path = "runtime/planning.rs"]
mod planning;
#[path = "runtime/proposal_feedback.rs"]
mod proposal_feedback;
#[path = "runtime/relationship.rs"]
mod relationship;
#[path = "runtime/repetition.rs"]
mod repetition;
#[path = "runtime/revision.rs"]
mod revision;
#[path = "runtime/routing.rs"]
mod routing;
#[path = "runtime/sessions.rs"]
mod sessions;
#[path = "runtime/settlement.rs"]
mod settlement;
#[path = "runtime/support/mod.rs"]
mod support;
#[path = "runtime/wish.rs"]
mod wish;
#[path = "runtime/writer_context.rs"]
mod writer_context;
