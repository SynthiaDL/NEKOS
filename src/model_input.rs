use std::fmt::Write as _;

use crate::runtime_types::{CanonicalTimelineEntry, ContextDraft, ResolvedTurn, TimelineEntry};

pub fn simulator_input(context: &ContextDraft, user_input: &str) -> String {
    let mut output = String::new();
    output.push_str("## Character Canon\n\n");
    output.push_str(if context.character_canon.trim().is_empty() {
        "(none)"
    } else {
        &context.character_canon
    });
    output.push_str("\n\n## Compacted State\n\n");
    output.push_str(if context.compacted_state.trim().is_empty() {
        "(none)"
    } else {
        &context.compacted_state
    });
    output.push_str("\n\n## Uncompacted Timeline\n\n");
    write_timeline(
        &mut output,
        &context.compacted_state_time,
        &context.timeline,
        &context.current_time,
    );
    let _ = write!(output, "\n## User Input\n\n{user_input}");
    output
}

pub fn renderer_input(resolved: &ResolvedTurn, style: &str) -> String {
    let plan = serde_json::to_string_pretty(resolved).expect("resolved turn is serializable");
    format!("## Style Context\n\n{style}\n\n## Resolved Turn\n\n```json\n{plan}\n```")
}

pub fn compaction_input(context: &ContextDraft) -> String {
    let mut output = format!(
        "## Compacted State\n\n{}\n\n## Uncompacted Timeline\n\n",
        context.compacted_state
    );
    write_timeline(
        &mut output,
        &context.compacted_state_time,
        &context.timeline,
        &context.current_time,
    );
    output
}

fn write_timeline(
    output: &mut String,
    start_time: &str,
    timeline: &[CanonicalTimelineEntry],
    end_time: &str,
) {
    let _ = writeln!(output, "### Time: {start_time}");
    let mut current_time = start_time;
    let mut has_events = false;
    for item in timeline {
        match &item.entry {
            TimelineEntry::Time { value } => {
                if current_time != value {
                    let _ = writeln!(output, "\n### Time: {value}");
                    current_time = value;
                    has_events = false;
                }
            }
            TimelineEntry::Event { text } => {
                if !has_events {
                    output.push('\n');
                    has_events = true;
                }
                let _ = writeln!(output, "- {text}");
            }
        }
    }
    if current_time != end_time {
        let _ = writeln!(output, "\n### Time: {end_time}");
    }
}

#[cfg(test)]
mod tests {
    use crate::runtime_types::{CanonicalTimelineEntry, TimelineEntry};

    use super::write_timeline;

    #[test]
    fn invariant_time_marker_applies_to_events_until_next_marker() {
        let timeline = vec![
            time(0, "2026-09-03T08:30:00Z"),
            event(1, "Mika opened the door."),
            event(2, "Mika entered the room."),
            time(3, "2026-09-03T08:35:00Z"),
            event(4, "Mika sat down."),
        ];
        let mut output = String::new();
        write_timeline(
            &mut output,
            "2026-09-03T08:00:00Z",
            &timeline,
            "2026-09-03T08:40:00Z",
        );
        assert_eq!(
            output,
            concat!(
                "### Time: 2026-09-03T08:00:00Z\n",
                "\n### Time: 2026-09-03T08:30:00Z\n\n",
                "- Mika opened the door.\n",
                "- Mika entered the room.\n",
                "\n### Time: 2026-09-03T08:35:00Z\n\n",
                "- Mika sat down.\n",
                "\n### Time: 2026-09-03T08:40:00Z\n",
            )
        );
    }

    #[test]
    fn invariant_timeline_may_end_with_time_without_event() {
        let mut output = String::new();
        write_timeline(
            &mut output,
            "2026-09-03T08:00:00Z",
            &[],
            "2026-09-03T08:05:00Z",
        );
        assert_eq!(
            output,
            "### Time: 2026-09-03T08:00:00Z\n\n### Time: 2026-09-03T08:05:00Z\n"
        );
    }

    fn event(entry_index: u64, text: &str) -> CanonicalTimelineEntry {
        CanonicalTimelineEntry {
            turn_id: "turn".into(),
            entry_index,
            entry: TimelineEntry::Event { text: text.into() },
        }
    }

    fn time(entry_index: u64, value: &str) -> CanonicalTimelineEntry {
        CanonicalTimelineEntry {
            turn_id: "turn".into(),
            entry_index,
            entry: TimelineEntry::Time {
                value: value.into(),
            },
        }
    }
}
