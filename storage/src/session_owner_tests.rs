use super::*;

#[tokio::test]
async fn cloned_memory_database_shares_occupancy_until_the_last_lease_drops() {
    let storage = Storage::open_in_memory().await.unwrap();
    let peer = storage.clone();
    let separate = Storage::open_in_memory().await.unwrap();
    let owner = storage.own_session("session").unwrap();
    let worker = owner.clone();
    drop(owner);
    assert!(matches!(
        peer.own_session("session"),
        Err(Error::SessionBusy(_))
    ));
    assert!(worker.check(&separate, "session").is_err());
    separate.own_session("session").unwrap();
    drop(worker);
    peer.own_session("session").unwrap();
}

#[cfg(unix)]
#[tokio::test]
async fn last_owner_unlocks_even_with_a_duplicated_descriptor() {
    let root = std::env::temp_dir().join(uuid::Uuid::now_v7().to_string());
    std::fs::create_dir(&root).unwrap();
    let storage = Storage::open(root.join("db")).await.unwrap();
    let owner = storage.own_session("test").unwrap();
    let DatabaseLease::File { lock, .. } = &owner.database else {
        unreachable!()
    };
    let duplicate = lock.try_clone().unwrap();
    assert!(matches!(
        storage.own_session("test"),
        Err(Error::SessionBusy(_))
    ));
    drop(owner);
    let next = storage.own_session("test").unwrap();
    drop((next, duplicate, storage));
    std::fs::remove_dir_all(root).unwrap();
}
