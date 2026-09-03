use std::fmt::Write as _;

use crate::domain::{ContextDraft, ResolvedTurn};

pub const SIMULATOR_INSTRUCTIONS: &str = r"You are the World Simulator for a persistent role-playing world.
You are the authority for reality, character cognition, in-world time, NPC policy, and action resolution.
Preserve continuity conservatively. Characters may act only on what they know, believe, suspect, or perceive.
An input marked as an ABSOLUTE WORLD OVERRIDE must be accepted as canonical reality, including time changes.
Return canonical natural-language events, a non-negative tick advance (one tick is 15 minutes), and a resolved
presentation plan. The plan must include at least one character dialogue meaning. It may include narration and
suggested user intents. Events must include every durable reality or cognition change, but not prose decoration.
Do not rewrite character canon. Do not put presentation wording into canonical state unless its meaning matters.";

pub const RENDERER_INSTRUCTIONS: &str = r"You are the presentation renderer for a persistent role-playing world.
Express only the supplied resolved turn as polished natural-language prose. You own wording, voice, rhythm,
narration, scene presentation, and option labels, but you do not own reality. Do not invent objects, actions,
causes, knowledge, or state changes absent from the plan. Preserve every option's intent byte-for-byte and return
exactly the same number of options. The narrative must be complete and non-empty.";

pub const COMPACTION_INSTRUCTIONS: &str = r"Compact the supplied simulator snapshot and subsequent canonical
events into the minimal sufficient current simulator state. Preserve all still-valid reality and character
cognition. This is state reconstruction, not a story summary. Do not change character canon. Return the supplied
through_turn_id and in_world_tick exactly.";

pub fn simulator_input(context: &ContextDraft, user_input: &str, world_override: bool) -> String {
    let mut output = String::new();
    let _ = writeln!(output, "TIME ORIGIN: {}", context.session.time_origin);
    let _ = writeln!(
        output,
        "CURRENT IN-WORLD TICK: {}",
        context.session.in_world_tick
    );
    output.push_str("\nCHARACTER CANON (immutable to you):\n");
    output.push_str(if context.character_canon.trim().is_empty() {
        "(none)"
    } else {
        &context.character_canon
    });
    output.push_str("\n\nCURRENT SIMULATOR SNAPSHOT:\n");
    output.push_str(if context.snapshot.trim().is_empty() {
        "(empty world)"
    } else {
        &context.snapshot
    });
    output.push_str("\n\nCANONICAL EVENTS SINCE SNAPSHOT:\n");
    if context.events.is_empty() {
        output.push_str("(none)\n");
    } else {
        for event in &context.events {
            let _ = writeln!(output, "[tick {}] {}", event.in_world_tick, event.text);
        }
    }
    let kind = if world_override {
        "ABSOLUTE WORLD OVERRIDE"
    } else {
        "CHARACTER DIALOGUE OR ACTION INTENT"
    };
    let _ = write!(
        output,
        "\nUSER INPUT KIND: {kind}\nUSER INPUT:\n{user_input}"
    );
    output
}

pub fn renderer_input(turn_id: &str, resolved: &ResolvedTurn, style: Option<&str>) -> String {
    let plan = serde_json::to_string_pretty(resolved).expect("resolved turn is serializable");
    format!(
        "TURN ID: {turn_id}\n\nSTYLE CONTEXT:\n{}\n\nRESOLVED TURN:\n{plan}",
        style
            .filter(|value| !value.trim().is_empty())
            .unwrap_or("Natural, immersive light-novel dialogue and narration.")
    )
}

pub fn compaction_input(context: &ContextDraft, through_turn_id: &str) -> String {
    let mut output = format!(
        "THROUGH TURN ID: {through_turn_id}\nIN-WORLD TICK: {}\n\nOLD SNAPSHOT:\n{}\n\nEVENTS:\n",
        context.session.in_world_tick, context.snapshot
    );
    for event in &context.events {
        let _ = writeln!(output, "[tick {}] {}", event.in_world_tick, event.text);
    }
    output
}

pub fn is_world_override(input: &str) -> bool {
    let trimmed = input.trim();
    trimmed.len() >= 2 && trimmed.starts_with('*') && trimmed.ends_with('*')
}
