//! Business codecs and convenience repositories. No SQL or provider protocols belong here.
//! Business operations compose the neutral store through an explicit repository.
mod balance;
mod sessions;
mod turns;
use crate::components::planning::world::WorldState;
use crate::contracts::persistence::Document;
pub const WORLD: &str = "nekos.world";
pub const NARRATIVE: &str = "nekos.narrative";
pub const WRITER_RESPONSE: &str = "nekos.response.writer";
fn world_document(state: &WorldState) -> Result<Document> {
    Ok(Document::encode(WORLD, state.version, state)?)
}

#[derive(Clone, Copy)]
pub struct Repository<'a> {
    storage: &'a crate::storage::Storage,
}
impl<'a> Repository<'a> {
    pub fn new(storage: &'a crate::storage::Storage) -> Self {
        Self { storage }
    }
}

mod error;
pub use error::{Error, Result};
