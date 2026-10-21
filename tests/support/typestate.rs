#![allow(dead_code)]
use crate::common::StartupFixture;
use nekos::components::planning::WorldPlanningSession;
use nekos::components::planning::drama::DramaConfig;
use nekos::components::planning::output::WorldPlanningUpdate;
pub fn edit_drama<R>(prompts: &mut StartupFixture, edit: impl FnOnce(&mut DramaConfig) -> R) -> R {
    let mut data = prompts.drama_designer.take().unwrap().into_unchecked();
    let result = edit(&mut data);
    prompts.drama_designer = Some(
        data.check(&prompts.planner.as_ref().unwrap().characters)
            .unwrap(),
    );
    result
}
pub fn accept_world(
    planner: &mut WorldPlanningSession,
    value: WorldPlanningUpdate,
) -> nekos::Result<()> {
    nekos::components::planning::WorldUpdate::new(value)
        .prepare(planner)?
        .apply(planner)
}
