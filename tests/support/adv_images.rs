use nekos::components::adv::{Binding, Painting, Policy, Repair, Settings};
use nekos_inference::{backends::environment::CliEnvironment, types::StructuredClient};
use nekos_test_fakes::{ControlSpec, FakeBackend, FakeCliFixture, sidecar_path};
use std::path::Path;

pub fn binding(
    root: &Path,
    png: &[u8],
    selector: impl StructuredClient + 'static,
    control: &ControlSpec,
    policy: toml::Value,
) -> (FakeCliFixture, Binding<Box<dyn StructuredClient>>) {
    binding_with_limit(
        root,
        png,
        selector,
        control,
        policy,
        nekos_inference::ContextLimitPolicy::new(128_000, 0.8, 0.9).unwrap(),
    )
}

pub fn binding_with_limit(
    root: &Path,
    png: &[u8],
    selector: impl StructuredClient + 'static,
    control: &ControlSpec,
    policy: toml::Value,
    limit: nekos_inference::ContextLimitPolicy,
) -> (FakeCliFixture, Binding<Box<dyn StructuredClient>>) {
    let fake = FakeCliFixture::new(FakeBackend::Codex, control);
    std::fs::write(sidecar_path(fake.binary_path(), "image.png"), png).unwrap();
    let env = CliEnvironment::new(root.join("profile"), root.join("work"), vec![])
        .resolve(root, "codex-app-server")
        .unwrap();
    let paint = Painting::new(
        "fixture-image".into(),
        "medium".into(),
        "fixture illustration".into(),
        policy.try_into::<Policy>().unwrap().check().unwrap(),
    )
    .check()
    .unwrap();
    let binding = Settings::new(
        "fixture discover".into(),
        Repair::new(std::num::NonZeroUsize::MIN, "repair discovery".into())
            .check()
            .unwrap(),
    )
    .with_painting(paint)
    .bind(Box::new(selector) as Box<dyn StructuredClient>)
    .unwrap()
    .prepare_images(
        env.prepare(&fake.binary_string(), "codex-app-server")
            .unwrap(),
        limit,
    )
    .unwrap();
    (fake, binding)
}

pub fn policy() -> toml::Value {
    toml::from_str(
        r"
predict=true
max_places=15
max_new=3
concurrency=1
capacity=4
budget=4
forecast_budget=2
max_attempts=2
retry_seconds=1
timeout_seconds=30
wait_seconds=10
",
    )
    .unwrap()
}
