use super::*;
use tokio::sync::oneshot::error::TryRecvError;

#[tokio::test]
async fn branch_detects_external_image_publication_and_writer_exit() {
    use std::process::Stdio;
    use tokio::io::AsyncWriteExt as _;

    const DB: &str = "NEKOS_TEST_EXTERNAL_IMAGE_DB";
    const ASSET: &str = "NEKOS_TEST_EXTERNAL_IMAGE_ID";
    if let Some(path) = std::env::var_os(DB) {
        let cache = Cache::for_database(std::path::Path::new(&path)).unwrap();
        let id = std::env::var(ASSET).unwrap().parse().unwrap();
        let lease = cache.claim(id).unwrap().unwrap();
        lease.mark_submitted().unwrap();
        let mut command = String::new();
        std::io::stdin().read_line(&mut command).unwrap();
        if command.trim() == "publish" {
            let mut image = Vec::new();
            {
                let mut encoder = png::Encoder::new(&mut image, 1024, 576);
                encoder.set_color(png::ColorType::Rgb);
                let mut writer = encoder.write_header().unwrap();
                writer.write_image_data(&vec![0; 1024 * 576 * 3]).unwrap();
            }
            cache.install(id, &image).unwrap();
        }
        return;
    }

    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("external.sqlite3");
    let id = Uuid::now_v7();
    let mut images = BranchImages {
        access: ImageAccess {
            cache: Cache::for_database(&db),
            states: None,
            predictions: false,
            wait: Duration::ZERO,
        },
        allowed: BTreeSet::from([id]),
        files: CacheSnapshot::default(),
        pending: BTreeSet::new(),
        handoff: BTreeSet::new(),
        recheck_delay: CACHE_RECHECK,
        scan_epoch: 0,
        recheck: None,
    };
    // Simulate a busy Web controller repeatedly selecting another message.
    // Restarting the cache timer on every call would starve this reader.
    let mut requests = tokio::time::interval(CACHE_RECHECK / 4);
    // Start with a published branch and no queue, then lose the first writer
    // and observe a second one without changing sessions or rebuilding it.
    for crash in [true, false] {
        let mut child = tokio::process::Command::new(std::env::current_exe().unwrap())
            .arg("branch_detects_external_image_publication_and_writer_exit")
            .env(DB, &db)
            .env(ASSET, id.to_string())
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .kill_on_drop(true)
            .spawn()
            .unwrap();
        tokio::time::timeout(Duration::from_secs(10), async {
            loop {
                tokio::select! {
                    () = images.wait_for_images() => break,
                    _ = requests.tick() => {}
                }
            }
            assert_eq!(images.pending().collect::<Vec<_>>(), [id]);
            assert_eq!(images.access.state(id).await, ImageState::AnotherProcess);
            if crash {
                child.kill().await.unwrap();
            } else {
                child
                    .stdin
                    .take()
                    .unwrap()
                    .write_all(b"publish\n")
                    .await
                    .unwrap();
                assert!(child.wait().await.unwrap().success());
            }
            images.wait_for_images().await;
        })
        .await
        .unwrap();
        assert!(images.pending().next().is_none());
        assert_eq!(images.ready().next(), (!crash).then_some(id));
        assert_eq!(
            images.access.state(id).await,
            if crash {
                ImageState::Failed
            } else {
                ImageState::Ready
            }
        );
    }
    assert!(images.read(id).unwrap().await.unwrap().is_some());
    assert!(images.recheck.is_none());
}

#[tokio::test]
async fn image_notifications_follow_active_jobs_through_failure_retry_and_completion() {
    let [id, cached, other] = std::array::from_fn(|_| Uuid::now_v7());
    let (tx, states) = watch::channel(States::from([
        (id, ImageState::Queued),
        (cached, ImageState::Queued),
        (other, ImageState::Generating),
    ]));
    let mut images = BranchImages {
        access: ImageAccess {
            cache: None,
            states: Some(states),
            predictions: false,
            wait: Duration::ZERO,
        },
        allowed: BTreeSet::from([id, cached]),
        files: CacheSnapshot {
            ready: BTreeSet::from([cached]),
            busy: BTreeSet::new(),
        },
        pending: BTreeSet::new(),
        handoff: BTreeSet::new(),
        recheck_delay: CACHE_RECHECK,
        scan_epoch: 0,
        recheck: None,
    };
    assert!(images.refresh(None));
    assert_eq!(images.pending().collect::<Vec<_>>(), [id]);
    tx.send_modify(|map| {
        map.insert(other, ImageState::Ready);
        map.insert(id, ImageState::Generating);
    });
    assert!(!images.refresh(None));
    assert_eq!(images.ready().collect::<Vec<_>>(), [cached]);
    for state in [
        ImageState::Failed,
        ImageState::Queued,
        ImageState::Cancelled,
        ImageState::Generating,
        ImageState::Limited,
        ImageState::Queued,
        ImageState::Ready,
    ] {
        tx.send_modify(|map| {
            map.insert(id, state);
        });
        tokio::time::timeout(Duration::from_secs(1), images.wait_for_images())
            .await
            .unwrap();
        assert_eq!(images.pending().next(), state.active().then_some(id));
        assert_eq!(
            images.ready().any(|item| item == id),
            state == ImageState::Ready
        );
    }
}

#[tokio::test(start_paused = true)]
async fn idle_cache_recheck_backs_off_and_resets_when_activity_resumes() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("backoff.sqlite3");
    let id = Uuid::now_v7();
    let (tx, states) = watch::channel(States::new());
    let mut images = BranchImages {
        access: ImageAccess {
            cache: Cache::for_database(&db),
            states: Some(states),
            predictions: false,
            wait: Duration::ZERO,
        },
        allowed: BTreeSet::from([id]),
        files: CacheSnapshot::default(),
        pending: BTreeSet::new(),
        handoff: BTreeSet::new(),
        recheck_delay: CACHE_RECHECK,
        scan_epoch: 0,
        recheck: None,
    };

    for expected in [2, 4, 8, 16, 16] {
        assert!(!images.refresh(Some(CacheSnapshot::default())));
        assert_eq!(images.recheck_delay, Duration::from_secs(expected));
    }

    // A slow idle recheck is cancelled and reset to 1s as soon as activity starts.
    images.recheck = Some(Box::pin(async {
        tokio::time::sleep(IDLE_RECHECK_MAX).await;
        (0, Ok(CacheSnapshot::default()))
    }));
    let started = tokio::time::Instant::now();
    tx.send_modify(|map| {
        map.insert(id, ImageState::Queued);
    });
    images.wait_for_images().await;
    assert!(started.elapsed() < CACHE_RECHECK);
    assert_eq!(images.pending().collect::<Vec<_>>(), [id]);
    assert_eq!(images.recheck_delay, CACHE_RECHECK);
    assert!(images.recheck.is_none());

    // Active pending work stays at 1s polling without backing off.
    assert!(!images.refresh(Some(CacheSnapshot::default())));
    assert_eq!(images.recheck_delay, CACHE_RECHECK);
}

#[tokio::test(start_paused = true)]
async fn another_process_handoff_discards_stale_scan_without_starving_post_handoff_scan() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("handoff.sqlite3");
    let [id, other] = std::array::from_fn(|_| Uuid::now_v7());
    let (tx, states) = watch::channel(States::from([
        (id, ImageState::Queued),
        (other, ImageState::Queued),
    ]));
    let mut images = BranchImages {
        access: ImageAccess {
            cache: Cache::for_database(&db),
            states: Some(states),
            predictions: false,
            wait: Duration::ZERO,
        },
        allowed: BTreeSet::from([id, other]),
        files: CacheSnapshot::default(),
        pending: BTreeSet::new(),
        handoff: BTreeSet::new(),
        recheck_delay: CACHE_RECHECK,
        scan_epoch: 0,
        recheck: None,
    };
    assert!(images.refresh(None));
    assert_eq!(images.pending().collect::<Vec<_>>(), [id, other]);

    // Entering AnotherProcess invalidates any pre-handoff scan without dropping pending.
    images.recheck = Some(Box::pin(async { (0, Ok(CacheSnapshot::default())) }));
    tx.send_modify(|map| {
        map.insert(id, ImageState::AnotherProcess);
    });
    assert!(!images.refresh(None));
    assert!(images.pending.contains(&id));
    assert!(images.handoff.contains(&id));
    assert_eq!(images.scan_epoch, 1);
    assert!(images.recheck.is_none());

    // Unrelated state updates must not bump the epoch or starve the post-handoff scan.
    images.recheck = Some(Box::pin(async {
        tokio::time::sleep(CACHE_RECHECK).await;
        (1, Ok(CacheSnapshot::default()))
    }));
    tx.send_modify(|map| {
        map.insert(other, ImageState::Generating);
    });
    assert!(!images.refresh(None));
    assert_eq!(images.scan_epoch, 1);
    assert!(images.recheck.is_some());

    // Confirming the external lease clears handoff; later unrelated updates stay quiet.
    assert!(!images.refresh(Some(CacheSnapshot {
        ready: BTreeSet::new(),
        busy: BTreeSet::from([id]),
    })));
    assert!(images.handoff.is_empty());
    assert!(images.pending.contains(&id));
    images.recheck = Some(Box::pin(async {
        tokio::time::sleep(CACHE_RECHECK).await;
        (1, Ok(CacheSnapshot::default()))
    }));
    tx.send_modify(|map| {
        map.insert(other, ImageState::Queued);
    });
    assert!(!images.refresh(None));
    assert_eq!(images.scan_epoch, 1);
    assert!(images.recheck.is_some());

    // Inside wait_for_images, a completed scan from an older epoch is ignored;
    // only a fresh post-handoff scan drops id once the external writer is gone.
    images.files.busy.clear();
    images.handoff.insert(id);
    images.recheck = Some(Box::pin(async { (0, Ok(CacheSnapshot::default())) }));
    let started = tokio::time::Instant::now();
    images.wait_for_images().await;
    assert!(started.elapsed() >= CACHE_RECHECK);
    assert!(!images.pending.contains(&id));
    assert!(images.handoff.is_empty());
}

fn policy() -> Policy<Checked> {
    toml::from_str::<Policy>(
        r"
predict=true
max_places=4
max_new=2
concurrency=2
capacity=4
budget=2
forecast_budget=1
max_attempts=2
retry_seconds=1
timeout_seconds=30
wait_seconds=10
",
    )
    .unwrap()
    .check()
    .unwrap()
}

fn dependent_jobs() -> (Job, Job, Job) {
    use crate::components::{
        adv::{Repair, Selection, Settings},
        context::{StoryContext, TurnContext},
        writing::TurnDraft,
    };
    use nekos_contracts::persistence::Session;
    use serde_json::json;

    let mut timeline = Timeline::new(crate::catalog_fixture::catalog());
    let context = StoryContext {
        session: Session {
            id: "session".into(),
            player_character: "主控".into(),
            scene_id: Some("la-soleil-sunday".into()),
            fork_origin: None,
            last_turn_id: None,
            context_revision: 0,
        },
        current_time: "2026-12-26T00:00:00+09:00".into(),
        scene_context: "测试".into(),
        transcript: vec![],
    };
    let binding = Settings::new(
        "fixture".into(),
        Repair::new(std::num::NonZeroUsize::new(2).unwrap(), "repair".into())
            .check()
            .unwrap(),
    )
    .with_painting(
        Painting::new("model".into(), "low".into(), "art".into(), policy())
            .check()
            .unwrap(),
    )
    .bind(())
    .unwrap();
    let turn = TurnContext::new(&context, "", "request", "attempt");
    let draft = TurnDraft::new(1, "窗外".into()).check("主控").unwrap();
    let accept = |timeline: &Timeline, answer| {
        let (selection, req) = Selection::prepare(timeline, &turn, &draft, &binding)
            .unwrap()
            .unwrap();
        selection.accept(answer, &req.schema).unwrap().0
    };
    let base = accept(
        &timeline,
        json!({
            "changes":[], "predictions":["local-park", "local-shop"],
            "additions":[
                {"id":"local-park","title":"park","mode":"new_place","space":"林间小道","condition":"白天","reference":null},
                {"id":"local-shop","title":"shop","mode":"new_place","space":"店门","condition":"白天","reference":null}
            ]
        }),
    );
    let park = base.jobs().find(|j| j.title() == "park").unwrap().clone();
    let shop = base.jobs().find(|j| j.title() == "shop").unwrap().clone();
    timeline.insert("first".into(), base);
    let arrival = accept(
        &timeline,
        json!({
            "changes":[{"background":"local-shop-night","page":1,"narrative":"continuous"}],
            "predictions":[],
            "additions":[{"id":"local-shop-night","title":"shop-night","mode":"variation","reference":"local-shop","space":null,"condition":"夜晚"}]
        }),
    );
    (park, shop, arrival.jobs().next().unwrap().clone())
}

fn forecast_and_arrival_pair() -> (Job, Job) {
    use crate::components::{
        adv::{Repair, Selection, Settings},
        context::{StoryContext, TurnContext},
        writing::TurnDraft,
    };
    use nekos_contracts::persistence::Session;
    use serde_json::json;

    let mut timeline = Timeline::new(crate::catalog_fixture::catalog());
    let context = StoryContext {
        session: Session {
            id: "session".into(),
            player_character: "主控".into(),
            scene_id: Some("la-soleil-sunday".into()),
            fork_origin: None,
            last_turn_id: None,
            context_revision: 0,
        },
        current_time: "2026-12-26T00:00:00+09:00".into(),
        scene_context: "测试".into(),
        transcript: vec![],
    };
    let binding = Settings::new(
        "fixture".into(),
        Repair::new(std::num::NonZeroUsize::new(2).unwrap(), "repair".into())
            .check()
            .unwrap(),
    )
    .with_painting(
        Painting::new("model".into(), "low".into(), "art".into(), policy())
            .check()
            .unwrap(),
    )
    .bind(())
    .unwrap();
    let turn = TurnContext::new(&context, "", "request", "attempt");
    let draft = TurnDraft::new(1, "窗外".into()).check("主控").unwrap();
    let accept = |timeline: &Timeline, answer| {
        let (selection, req) = Selection::prepare(timeline, &turn, &draft, &binding)
            .unwrap()
            .unwrap();
        selection.accept(answer, &req.schema).unwrap().0
    };
    let first = accept(
        &timeline,
        json!({
            "changes":[], "predictions":["local-shop"],
            "additions":[{"id":"local-shop","title":"shop","mode":"new_place","space":"店门","condition":"白天","reference":null}]
        }),
    );
    let forecast = first.jobs().next().unwrap().clone();
    timeline.insert("first".into(), first);
    let second = accept(
        &timeline,
        json!({
            "changes":[{"background":"local-shop","page":1,"narrative":"continuous"}],
            "predictions":[], "additions":[]
        }),
    );
    let arrival = second.jobs().next().unwrap().clone();
    assert_eq!(forecast.id(), arrival.id());
    assert!(forecast.predicted() && !arrival.predicted());
    (forecast, arrival)
}

#[tokio::test(start_paused = true)]
async fn requeue_waiting_preserves_arrival_promotion_and_retry_while_running() {
    let (forecast, arrival) = forecast_and_arrival_pair();
    let storage = Storage::open_in_memory().await.unwrap();
    let owner = storage.own_session("session").unwrap();
    let make = |job: &Job, retry: bool, head: &str| Request {
        owner: owner.clone(),
        retry,
        head: head.into(),
        job: job.clone(),
        external: None,
    };
    let policy = policy();
    let mut status = States::new();
    let mut scheduler = Scheduler {
        pending: VecDeque::new(),
        running: BTreeMap::new(),
        spent: 0,
        forecasts: 0,
    };
    let id = forecast.id();
    let now = Instant::now();
    let deadline = now + Duration::from_secs(policy.timeout_seconds().get());
    let mut inflight = make(&forecast, false, "turn-1");
    inflight.external = Some(ReferenceWait {
        recheck: now,
        deadline,
    });
    scheduler.running.insert(
        id,
        Running {
            session: "session".into(),
            stop: CancellationToken::new(),
            forecast: true,
            permit: Permit::CheckingCache,
            deferred_upgrade: None,
        },
    );
    // Arrival promotion followed by explicit retry while checking external writer;
    // a subsequent non-retry arrival must not downgrade the retry flag.
    scheduler.enqueue(make(&arrival, false, "turn-2"), &policy, &mut status);
    scheduler.enqueue(make(&arrival, true, "turn-2-retry"), &policy, &mut status);
    scheduler.enqueue(make(&arrival, false, "turn-3"), &policy, &mut status);
    let active = scheduler.running.remove(&id).unwrap();
    scheduler.requeue_waiting(inflight, active, &policy, &mut status, now);
    assert_eq!(scheduler.pending.len(), 1);
    let queued = scheduler.pending.pop_front().unwrap();
    assert!(!queued.job.predicted());
    assert!(queued.retry);
    assert_eq!(queued.head, "turn-2-retry");
    assert_eq!(queued.external.as_ref().unwrap().deadline, deadline);

    // Cancellation still drops any pending deferred upgrade.
    scheduler.running.insert(
        id,
        Running {
            session: "session".into(),
            stop: CancellationToken::new(),
            forecast: true,
            permit: Permit::CheckingCache,
            deferred_upgrade: None,
        },
    );
    scheduler.enqueue(make(&arrival, true, "turn-4"), &policy, &mut status);
    scheduler.clear(Some("session"), &mut status);
    let cancelled = scheduler.running.remove(&id).unwrap();
    scheduler.requeue_waiting(
        make(&forecast, false, "turn-1"),
        cancelled,
        &policy,
        &mut status,
        now,
    );
    assert!(scheduler.pending.is_empty());
    assert_eq!(status[&id], ImageState::Cancelled);
}

#[tokio::test(start_paused = true)]
async fn pending_base_precedes_variation_and_forecasts_and_waits_are_bounded() {
    let (other, base, arrival) = dependent_jobs();
    let storage = Storage::open_in_memory().await.unwrap();
    let owner = storage.own_session("session").unwrap();
    let request = |job: &Job| Request {
        owner: owner.clone(),
        retry: false,
        head: "head".into(),
        job: job.clone(),
        external: None,
    };
    let policy = policy();
    let mut status = States::new();
    let mut scheduler = Scheduler {
        pending: VecDeque::new(),
        running: BTreeMap::new(),
        spent: 0,
        forecasts: 0,
    };
    for job in [&other, &arrival, &base] {
        scheduler.enqueue(request(job), &policy, &mut status);
    }
    let now = Instant::now();
    assert_eq!(scheduler.next(&status, now).unwrap().job.id(), base.id());
    status.insert(base.id(), ImageState::Generating);
    assert_eq!(scheduler.next(&status, now).unwrap().job.id(), other.id());
    assert!(scheduler.next(&status, now).is_none());
    status.insert(base.id(), ImageState::AnotherProcess);
    let child = scheduler.next(&status, now).unwrap();
    assert_eq!(child.job.id(), arrival.id());
    scheduler.defer_external(child, &policy, &mut status, now);
    assert!(scheduler.next(&status, now).is_none());
    let retry = scheduler.next(&status, now + CACHE_RECHECK).unwrap();
    scheduler.defer_external(retry, &policy, &mut status, now + CACHE_RECHECK);
    scheduler.enqueue(request(&arrival), &policy, &mut status);
    let deadline = now + Duration::from_secs(policy.timeout_seconds().get());
    let retry = scheduler.next(&status, deadline).unwrap();
    scheduler.defer_external(retry, &policy, &mut status, deadline);
    assert!(scheduler.pending.is_empty());
    assert_eq!(status[&arrival.id()], ImageState::ReferenceUnavailable);
    assert_eq!((scheduler.spent, scheduler.forecasts), (0, 0));

    // No submission happened. A new committed arrival can check again.
    scheduler.enqueue(request(&arrival), &policy, &mut status);
    assert_eq!(status[&arrival.id()], ImageState::Queued);
    scheduler.clear(Some("session"), &mut status);
    assert_eq!(status[&arrival.id()], ImageState::Cancelled);
    assert!(scheduler.pending.is_empty());
}

#[test]
fn waiting_for_external_reference_releases_target_and_never_submits_without_pixels() {
    let dir = tempfile::tempdir().unwrap();
    let cache = Cache::for_database(&dir.path().join("pictures.db")).unwrap();
    let base = Uuid::now_v7();
    let target = Uuid::now_v7();
    let source = ImageReference::Local(base);
    let prepare = || prepare_image(&cache, target, false, Some(&source)).unwrap();
    let writer = cache.claim(base).unwrap().unwrap();
    assert!(matches!(prepare(), Preparation::WaitingForWriter));
    assert!(!cache.claim(target).unwrap().unwrap().submitted().unwrap());
    drop(writer);
    assert!(matches!(
        prepare(),
        Preparation::Finished(ImageState::ReferenceUnavailable)
    ));
    assert!(!cache.claim(target).unwrap().unwrap().submitted().unwrap());
    let pixels = vec![33; 1024 * 576 * 3];
    let mut png = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut png, 1024, 576);
        encoder.set_color(png::ColorType::Rgb);
        encoder
            .write_header()
            .unwrap()
            .write_image_data(&pixels)
            .unwrap();
    }
    cache.install(base, &png).unwrap();
    let Preparation::Generate(lease, Some(image)) = prepare() else {
        panic!("missing PNG")
    };
    assert_eq!(image, cache.read(base).unwrap().unwrap());
    lease.mark_submitted().unwrap();
    drop(lease);
    assert!(matches!(
        prepare(),
        Preparation::Finished(ImageState::Failed)
    ));

    // Existing targets need neither a usable source nor another generation.
    cache.install(target, &png).unwrap();
    let invalid = ImageReference::Builtin(Arc::from([0]));
    assert!(matches!(
        prepare_image(&cache, target, false, Some(&invalid)).unwrap(),
        Preparation::Finished(ImageState::Ready)
    ));
    assert!(matches!(
        prepare_image(&cache, Uuid::now_v7(), false, Some(&invalid)).unwrap(),
        Preparation::Finished(ImageState::ReferenceUnavailable)
    ));
}

fn running(forecast: bool) -> Running {
    Running {
        session: "fixture".to_owned(),
        stop: CancellationToken::new(),
        forecast,
        permit: Permit::CheckingCache,
        deferred_upgrade: None,
    }
}

fn checking_pair(spent: usize) -> (Scheduler, Uuid, Uuid) {
    let arrival = Uuid::now_v7();
    let prediction = Uuid::now_v7();
    let scheduler = Scheduler {
        pending: VecDeque::new(),
        running: BTreeMap::from([(arrival, running(false)), (prediction, running(true))]),
        spent,
        forecasts: 0,
    };
    (scheduler, arrival, prediction)
}

fn request(scheduler: &mut Scheduler, id: Uuid) -> oneshot::Receiver<bool> {
    let (tx, rx) = oneshot::channel();
    scheduler.running.get_mut(&id).unwrap().permit = Permit::Waiting(tx);
    rx
}

#[test]
fn forecast_finishing_cache_check_first_cannot_take_last_arrival_permit() {
    let policy = policy();
    let (mut queue, arrival, forecast) = checking_pair(1);
    let mut early = request(&mut queue, forecast);
    queue.grant_permits(&policy);
    assert_eq!(early.try_recv(), Err(TryRecvError::Empty));
    assert_eq!(queue.spent, 1);
    let mut actual = request(&mut queue, arrival);
    queue.grant_permits(&policy);
    assert!(actual.try_recv().unwrap());
    assert!(!early.try_recv().unwrap());
    assert_eq!((queue.spent, queue.forecasts), (2, 0));
}

#[test]
fn unneeded_arrival_permit_returns_to_forecast_without_a_charge() {
    let policy = policy();
    let (mut queue, arrival, forecast) = checking_pair(1);
    let mut early = request(&mut queue, forecast);
    queue.grant_permits(&policy);
    assert_eq!(early.try_recv(), Err(TryRecvError::Empty));
    // Cache hits and lease contention both finish without a reservation.
    queue.running.remove(&arrival);
    queue.grant_permits(&policy);
    assert!(early.try_recv().unwrap());
    assert_eq!((queue.spent, queue.forecasts), (2, 1));
}

#[test]
fn forecast_can_use_spare_capacity_and_waiting_requests_can_be_cancelled() {
    let policy = policy();
    let (mut queue, arrival, forecast) = checking_pair(0);
    let mut early = request(&mut queue, forecast);
    queue.grant_permits(&policy);
    assert!(early.try_recv().unwrap());
    let mut retry = request(&mut queue, forecast);
    queue.grant_permits(&policy);
    assert!(!retry.try_recv().unwrap(), "forecast budget exhausted");
    let mut actual = request(&mut queue, arrival);
    queue.grant_permits(&policy);
    assert!(actual.try_recv().unwrap());

    let (mut queue, _, forecast) = checking_pair(1);
    let mut waiting = request(&mut queue, forecast);
    queue.grant_permits(&policy);
    assert_eq!(waiting.try_recv(), Err(TryRecvError::Empty));
    queue.clear(None, &mut States::new());
    queue.grant_permits(&policy);
    assert!(!waiting.try_recv().unwrap());
    assert_eq!((queue.spent, queue.forecasts), (1, 0));
}
