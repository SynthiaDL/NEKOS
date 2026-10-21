//! Independent audit request construction, also used by explicit component replay.
use super::{
    client::AuditTask,
    config::AuditConfig,
    inputs::{corrector_candidate_input, corrector_shared_input},
};
use crate::components::context::CommittedContext;
use crate::components::context::HistorySelection;
use crate::components::context::TurnContext;
use crate::components::prompt::render_player_character;
use crate::components::writing::TurnDraft;
use crate::inference::LogicalContext;
use crate::inference::types::CallInput;
use crate::inference::types::InputPart;
#[derive(Clone, Copy)]
pub struct AuditInput<'a> {
    pub context: &'a CommittedContext,
    pub user_input: &'a str,
    pub draft: &'a TurnDraft,
    pub world_context_text: &'a str,
    pub attempt_id: &'a str,
    pub request_id: &'a str,
}
pub struct AuditRequest {
    pub task: AuditTask,
    pub instructions: String,
    pub question: String,
    pub context: LogicalContext,
}
pub fn audit_request(audit: &AuditConfig, input: AuditInput<'_>) -> AuditRequest {
    let turn = TurnContext::new(
        input.context,
        input.user_input,
        input.request_id,
        input.attempt_id,
    );
    let shared = if audit.history == HistorySelection::Full {
        corrector_shared_input(
            input.context,
            input.context.transcript.len(),
            input.user_input,
            input.draft,
        ) + input.world_context_text
    } else {
        candidate_input(&turn, input.world_context_text, input.draft)
    };
    request_with_shared(audit, input, &format!("audit:{}", audit.id), shared)
}
pub(crate) fn continuity_request(audit: &AuditConfig, input: AuditInput<'_>) -> AuditRequest {
    let shared = corrector_shared_input(
        input.context,
        input.context.transcript.len(),
        input.user_input,
        input.draft,
    ) + input.world_context_text;
    request_with_shared(audit, input, "revision_continuity", shared)
}
fn request_with_shared(
    audit: &AuditConfig,
    input: AuditInput<'_>,
    lane: &str,
    shared: String,
) -> AuditRequest {
    let turn = TurnContext::new(
        input.context,
        input.user_input,
        input.request_id,
        input.attempt_id,
    );
    AuditRequest {
        task: audit.task,
        instructions: render_player_character(
            &audit.instructions,
            &input.context.session.player_character,
        ),
        question: render_player_character(&audit.question, &input.context.session.player_character),
        context: turn.snapshot(
            lane,
            audit.history,
            CallInput::Parts(vec![InputPart::cached(shared)]),
        ),
    }
}
fn candidate_input(turn: &TurnContext<'_>, world: &str, draft: &TurnDraft) -> String {
    corrector_candidate_input(turn.context, turn.input, draft) + world
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::components::context::TranscriptTurn;
    use crate::components::review::AuditId;
    use crate::contracts::persistence::ArchivedTurn;
    use crate::contracts::persistence::Session;
    fn context() -> CommittedContext {
        CommittedContext {
            session: Session {
                id: "session".into(),
                player_character: "player".into(),
                scene_id: None,
                fork_origin: None,
                last_turn_id: Some("t2".into()),
                context_revision: 0,
            },
            current_time: "2026-10-20T00:00:00Z".into(),
            scene_context: "scene".into(),
            character_canon: "canon".into(),
            transcript: (1..=2)
                .map(|n| TranscriptTurn {
                    turn: ArchivedTurn {
                        id: format!("t{n}"),
                        session_id: "session".into(),
                        parent_turn_id: None,
                        request_id: format!("r{n}"),
                        turn_sequence: n,
                        user_input: format!("old-input-{n}"),
                        end_time: "2026-10-20T00:00:00Z".into(),
                    },
                    narrative: format!("old-narrative-{n}"),
                })
                .collect(),
        }
    }
    #[test]
    fn isolated_audit_selects_its_own_history_without_other_capability_configuration() {
        let context = context();
        let draft = TurnDraft {
            elapsed_minutes: 77,
            narrative: "candidate".into(),
            options: vec![],
        };
        let config = AuditConfig {
            id: AuditId::new("arbitrary-name").unwrap(),
            task: AuditTask::Continuity,
            instructions: "for {{PLAYER_CHARACTER}}".into(),
            question: "check".into(),
            history: HistorySelection::Recent { turns: 1 },
        };
        let request = audit_request(
            &config,
            AuditInput {
                context: &context,
                user_input: "new-input",
                draft: &draft,
                world_context_text: "world",
                attempt_id: "a",
                request_id: "r",
            },
        );
        assert_eq!(request.task, AuditTask::Continuity);
        assert_eq!(request.instructions, "for player");
        assert_eq!(
            request.context.authority.unwrap().committed_turn_ids,
            ["t2"]
        );
        let history = request.context.history[0].parts[0]["text"]
            .as_str()
            .unwrap();
        assert!(history.contains("old-narrative-2"));
        assert!(!history.contains("old-narrative-1"));
        let input = request.context.input.text();
        assert!(input.contains("candidate"));
        assert!(input.contains("world"));
        assert!(!input.contains("elapsed_minutes"));
    }
    #[test]
    fn revision_continuity_keeps_boundary_prefix_even_with_recent_history() {
        let context = context();
        let draft = TurnDraft {
            elapsed_minutes: 77,
            narrative: "candidate".into(),
            options: vec![],
        };
        let config = AuditConfig {
            id: AuditId::new("arbitrary-name").unwrap(),
            task: AuditTask::Continuity,
            instructions: "check".into(),
            question: "check".into(),
            history: HistorySelection::Recent { turns: 1 },
        };
        let request = continuity_request(
            &config,
            AuditInput {
                context: &context,
                user_input: "new-input",
                draft: &draft,
                world_context_text: "world",
                attempt_id: "a",
                request_id: "r",
            },
        );
        assert!(
            request
                .context
                .input
                .text()
                .starts_with("## 缓存锚点后的对话记录\n\n（无）\n")
        );
        assert_eq!(
            request.context.authority.unwrap().committed_turn_ids,
            ["t2"]
        );
    }
}
