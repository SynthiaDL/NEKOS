use super::*;

#[tokio::test]
async fn discovery_preserves_valid_scenes_and_renders_warnings_even_on_later_failure() {
    let directory = tempfile::tempdir().unwrap();
    let source = Path::new("tests/fixtures/scenes/cafe.toml");
    let expected = SceneFile::load(source).unwrap();
    std::fs::copy(source, directory.path().join("a-valid.toml")).unwrap();
    let broken = directory.path().join("z-broken.toml");
    std::fs::write(&broken, "invalid = [").unwrap();
    let mut execution = Execution {
        events: vec![],
        quit: false,
        failure: None,
    };
    let scenes = discover_scenes(directory.path(), &mut execution.events)
        .await
        .unwrap();
    assert_eq!(scenes[0].1.id(), expected.id());
    execution.events.push(Event::Scenes(scenes));
    let (mut out, mut err) = (Vec::new(), Vec::new());
    crate::cli::repl::terminal::render(&execution, &mut out, &mut err).unwrap();
    assert!(String::from_utf8(out).unwrap().contains(expected.id()));
    assert!(
        String::from_utf8(err)
            .unwrap()
            .contains(broken.to_str().unwrap())
    );
    execution.failure = Some(Failure::Command(anyhow::anyhow!("later failure")));
    let (mut out, mut err) = (Vec::new(), Vec::new());
    crate::cli::repl::terminal::render(&execution, &mut out, &mut err).unwrap();
    let errors = String::from_utf8(err).unwrap();
    assert!(errors.contains(broken.to_str().unwrap()));
    assert!(errors.contains("later failure"));
}
