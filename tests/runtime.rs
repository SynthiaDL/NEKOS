//! End-to-end workflow contracts, grouped by behavior.
#[path = "runtime/audits.rs"]
mod audits;
#[path = "runtime/balance.rs"]
mod balance;
#[path = "runtime/commit.rs"]
mod commit;
mod common;
#[path = "runtime/creative.rs"]
mod creative;
#[path = "runtime/drama.rs"]
mod drama;
#[path = "runtime/expression.rs"]
mod expression;
#[path = "runtime/history.rs"]
mod history;
#[path = "runtime/migration.rs"]
mod migration;
#[path = "runtime/opening_review.rs"]
mod opening_review;
#[path = "runtime/planning.rs"]
mod planning;
#[path = "runtime/proposal_feedback.rs"]
mod proposal_feedback;
#[path = "runtime/revision.rs"]
mod revision;
#[path = "runtime/routing.rs"]
mod routing;
#[path = "runtime/sessions.rs"]
mod sessions;
#[path = "runtime/support/mod.rs"]
mod support;
#[path = "runtime/voice.rs"]
mod voice;
#[path = "runtime/writer_context.rs"]
mod writer_context;

#[path = "support/typestate.rs"]
mod typestate;
