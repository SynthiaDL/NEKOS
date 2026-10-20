use nekos::{
    inference::{ContextKind, LogicalContext},
    llm::ModelContent,
};

pub fn history_context(history: &[ModelContent], input: &str) -> LogicalContext {
    LogicalContext {
        kind: ContextKind::History,
        history: history.to_vec(),
        ..LogicalContext::snapshot(input.into(), None)
    }
}
