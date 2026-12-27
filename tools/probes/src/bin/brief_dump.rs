//! Print Writer directions from JSONL {key, turn, world} snapshots; invalid snapshots fail explicitly.
use nekos::components::planning::state::PlanningState;
use serde::Deserialize;
use std::io::BufRead;

#[derive(Deserialize)]
struct Row {
    key: serde_json::Value,
    turn: usize,
    world: serde_json::Value,
}
#[derive(Deserialize)]
struct Brief {
    #[serde(default)]
    directions_by_actor: Vec<Direction>,
}
#[derive(Deserialize)]
struct Direction {
    actor: String,
    facet: Facet,
    new: bool,
}
#[derive(Deserialize)]
struct Facet {
    description: String,
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    for (index, line) in std::io::stdin().lock().lines().enumerate() {
        let row: Row =
            serde_json::from_str(&line?).map_err(|e| format!("input line {}: {e}", index + 1))?;
        let world = PlanningState::decode(&row.world.to_string())
            .map_err(|e| format!("input line {}: {e}", index + 1))?;
        let directions = match world
            .drama
            .as_ref()
            // `repetition_projection` carries the same `directions_by_actor` without needing
            // externalized Writer contract strings.
            .and_then(|drama| drama.repetition_projection(row.turn))
        {
            Some(projection) => {
                let brief: Brief = serde_json::from_value(serde_json::to_value(projection)?)?;
                brief
                    .directions_by_actor
                    .into_iter()
                    .map(|d| {
                        serde_json::json!({"actor":d.actor,"facet":d.facet.description,"new":d.new})
                    })
                    .collect::<Vec<_>>()
            }
            None => vec![],
        };
        println!(
            "{}",
            serde_json::json!({"key": row.key, "directions": directions})
        );
    }
    Ok(())
}
