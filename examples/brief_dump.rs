//! Print the drama directions each committed turn handed to the Writer, using production
//! `writer_projection`. Reads JSON lines `{"key":..,"turn":<turn_sequence>,"world":<WorldState>}` on
//! stdin; writes `{"key":..,"directions":[{"actor","facet","new"}]}` lines. No gameplay access.
use nekos::domain::world::WorldState;
use std::io::BufRead;

fn main() {
    for line in std::io::stdin().lock().lines() {
        let row: serde_json::Value = serde_json::from_str(&line.unwrap()).unwrap();
        let world: Result<WorldState, _> = WorldState::decode(&row["world"].to_string());
        let directions = match world.ok().and_then(|w| w.drama) {
            Some(drama) => {
                let brief = serde_json::to_value(
                    drama.writer_projection(row["turn"].as_u64().unwrap() as usize),
                )
                .unwrap();
                brief["directions_by_actor"]
                    .as_array()
                    .cloned()
                    .unwrap_or_default()
                    .into_iter()
                    .map(|d| serde_json::json!({"actor":d["actor"],"facet":d["facet"]["id"],"new":d["new"]}))
                    .collect::<Vec<_>>()
            }
            None => vec![],
        };
        println!(
            "{}",
            serde_json::json!({"key": row["key"], "directions": directions})
        );
    }
}
