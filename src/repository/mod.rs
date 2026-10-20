//! Business codecs and convenience repositories. No SQL or provider protocols belong here.
//! Inherent compatibility methods keep existing callers working while storage stays neutral.
mod balance;
mod sessions;
mod turns;
use crate::{Result, contracts::persistence::Document, world::WorldState};
pub const WORLD: &str = "nekos.world";
pub const NARRATIVE: &str = "nekos.narrative";
pub const WRITER_RESPONSE: &str = "nekos.response.writer";
fn world_document(state: &WorldState) -> Result<Document> {
    Document::encode(WORLD, state.version, state)
}
