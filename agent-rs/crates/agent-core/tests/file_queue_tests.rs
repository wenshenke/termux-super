//! U08: per-file mutation queue serializes same-path read-modify-write without
//! lost updates, while different paths stay concurrent.

mod common;

use agent_core::file_queue::FileMutationQueue;
use futures::future::join_all;
use std::path::PathBuf;
use std::sync::Arc;

#[tokio::test]
async fn u08_concurrent_increments_same_file_no_lost_update() {
    let tmp = tempfile::tempdir().unwrap();
    let counter = tmp.path().join("counter.txt");
    std::fs::write(&counter, "0").unwrap();

    let queue = Arc::new(FileMutationQueue::new());
    let mut tasks = Vec::new();
    for _ in 0..10 {
        let q = queue.clone();
        let path = counter.clone();
        tasks.push(tokio::spawn(async move {
            q.with_lock(&path, || async {
                let current = std::fs::read_to_string(&path).unwrap();
                let n: i64 = current.trim().parse().unwrap();
                // Small delay inside the critical section exercises serialization.
                tokio::task::yield_now().await;
                std::fs::write(&path, (n + 1).to_string()).unwrap();
            })
            .await;
        }));
    }
    join_all(tasks).await;

    let final_value = std::fs::read_to_string(&counter).unwrap();
    assert_eq!(
        final_value.trim(),
        "10",
        "no lost update across 10 increments"
    );
}

#[tokio::test]
async fn different_paths_do_not_serialize() {
    let tmp = tempfile::tempdir().unwrap();
    let a = tmp.path().join("a.txt");
    let b = tmp.path().join("b.txt");
    std::fs::write(&a, "a0").unwrap();
    std::fs::write(&b, "b0").unwrap();

    let queue = Arc::new(FileMutationQueue::new());
    let qa = queue.clone();
    let pa = a.clone();
    let ta = tokio::spawn(async move {
        qa.with_lock(&pa, || async {
            tokio::task::yield_now().await;
            std::fs::write(&pa, "a1").unwrap();
        })
        .await;
    });
    let qb = queue.clone();
    let pb = b.clone();
    let tb = tokio::spawn(async move {
        qb.with_lock(&pb, || async {
            tokio::task::yield_now().await;
            std::fs::write(&pb, "b1").unwrap();
        })
        .await;
    });
    let _ = tokio::join!(ta, tb);

    assert_eq!(std::fs::read_to_string(&a).unwrap(), "a1");
    assert_eq!(std::fs::read_to_string(&b).unwrap(), "b1");
}

#[test]
fn lock_key_normalizes_parent_dirs() {
    let p = PathBuf::from("/tmp/dir/./x/../y.txt");
    let key = FileMutationQueue::lock_key(&p);
    assert_eq!(key, PathBuf::from("/tmp/dir/y.txt"));
}
