use super::*;
use tokio::sync::oneshot::error::TryRecvError;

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

fn running(forecast: bool) -> Running {
    Running {
        session: "fixture".to_owned(),
        stop: CancellationToken::new(),
        forecast,
        permit: Permit::CheckingCache,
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
