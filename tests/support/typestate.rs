#![allow(dead_code)]
use nekos::components::planning::WorldPlanningSession;
use nekos::components::planning::drama::DramaConfig;
use nekos::components::planning::drama::DramaConfigData;
use nekos::components::planning::output::WorldPlanningUpdate;
use nekos::config::StartupData;
pub fn edit_drama<R>(prompts: &mut StartupData, edit: impl FnOnce(&mut DramaConfigData) -> R) -> R {
    let mut data = prompts.drama_designer.take().unwrap().into_data();
    let result = edit(&mut data);
    prompts.drama_designer = Some(
        DramaConfig::from(data)
            .check(&prompts.planner.as_ref().unwrap().characters)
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
