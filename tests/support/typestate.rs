use nekos::components::planning::WorldPlanningSession;
use nekos::components::planning::output::WorldPlanningUpdate;
pub fn accept_world(
    planner: &mut WorldPlanningSession,
    value: WorldPlanningUpdate,
) -> nekos::Result<()> {
    nekos::components::planning::WorldUpdate::new(value)
        .prepare(planner)?
        .apply(planner)
}
