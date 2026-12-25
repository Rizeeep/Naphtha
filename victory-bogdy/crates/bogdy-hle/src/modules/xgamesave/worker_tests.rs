//! `BOGDY_ASYNC_SAVES` (V2.7, A5): the asynchronous reads, quota queries and
//! deletes on the save worker. The switch is read once per process, so these
//! tests call the worker paths directly instead of turning it on.

use std::ptr::null;
use std::time::Duration;

use super::async_tests::{block, block_commits, update};
use super::*;
use xasync::{E_ABORT, E_PENDING, XAsyncCancel, XAsyncGetResultSize, XAsyncGetStatus};

const TIMEOUT: Duration = Duration::from_secs(10);

/// The data of blob `i` of a result `read_result` fixed up in `buffer`.
fn blob_data(buffer: &[u8], i: usize) -> Vec<u8> {
    let entry = &buffer[i * BLOB..(i + 1) * BLOB];
    let size = u32::from_le_bytes(entry[8..12].try_into().unwrap()) as usize;
    let at = usize::from_le_bytes(entry[16..24].try_into().unwrap());
    let start = at - buffer.as_ptr() as usize;
    buffer[start..start + size].to_vec()
}

#[test]
fn worker_calls_wait_behind_an_earlier_save_without_holding_the_caller() {
    let fixture = legacy_tests::Fixture::new();
    let provider = Provider {
        root: fixture.0.clone(),
    };
    let slot = provider.container("slot");
    let release = block_commits();
    let a = update(&slot, b"new");
    let mut save = block();
    assert_eq!(submit_async(null(), a, &mut save), S_OK);
    close_update(null(), a);

    // Each call returns while the commit before it is still held back.
    let mut reading = block();
    let mut quota = block();
    let copy = Container {
        name: slot.name.clone(),
        dir: slot.dir.clone(),
    };
    assert_eq!(read_on_worker(copy, None, &mut reading), S_OK);
    assert_eq!(quota_on_worker(provider.root.clone(), &mut quota), S_OK);
    assert_eq!(XAsyncGetStatus(&mut reading, false), E_PENDING);
    assert_eq!(XAsyncGetStatus(&mut quota, false), E_PENDING);
    assert_eq!(XAsyncGetStatus(&mut save, false), E_PENDING);
    release.send(()).unwrap();

    // The read sees the save submitted before it, and lands after it.
    assert_eq!(XAsyncGetStatus(&mut reading, true), S_OK);
    assert_eq!(XAsyncGetStatus(&mut save, false), S_OK);
    let mut size = 0;
    assert_eq!(XAsyncGetResultSize(&mut reading, &mut size), S_OK);
    let mut buffer = vec![0u8; size];
    let mut count = 0;
    assert_eq!(
        read_result(null(), &mut reading, size, buffer.as_mut_ptr(), &mut count),
        S_OK
    );
    assert_eq!(count, 1);
    assert_eq!(blob_data(&buffer, 0), b"new");

    assert_eq!(XAsyncGetStatus(&mut quota, true), S_OK);
    let mut left = 0i64;
    assert_eq!(quota_result(null(), &mut quota, &mut left), S_OK);
    if disk_free(&fixture.0) >= QUOTA {
        assert_eq!(left as u64, QUOTA - 3);
    }

    let mut gone = block();
    assert_eq!(
        delete_on_worker(provider.root.clone(), slot.name.clone(), &mut gone),
        S_OK
    );
    assert_eq!(XAsyncGetStatus(&mut gone, true), S_OK);
    assert_eq!(delete_result(null(), &mut gone), S_OK);
    assert!(!container_dir(&fixture.0, "slot").exists());
}

#[test]
fn a_worker_read_of_a_missing_container_fails_as_on_the_calling_thread() {
    let fixture = legacy_tests::Fixture::new();
    let slot = Provider {
        root: fixture.0.clone(),
    }
    .container("missing");
    let expected = read(&slot, None).unwrap_err();
    let mut reading = block();
    assert_eq!(read_on_worker(slot, None, &mut reading), S_OK);
    assert_eq!(XAsyncGetStatus(&mut reading, true), expected);
    let mut count = 7;
    assert_eq!(
        read_result(null(), &mut reading, 0, std::ptr::null_mut(), &mut count),
        expected
    );
}

#[test]
fn a_canceled_worker_call_ignores_its_late_result() {
    let mut reading = block();
    let finish = xasync::pending_bytes(&mut reading, (&raw const READ).cast()).unwrap();
    XAsyncCancel(&mut reading);
    assert_eq!(XAsyncGetStatus(&mut reading, false), E_ABORT);
    assert!(finish(Ok(vec![1, 2, 3])).is_none());
    assert_eq!(XAsyncGetStatus(&mut reading, false), E_ABORT);
    // The block is free for the next call.
    let again = xasync::pending_bytes(&mut reading, (&raw const READ).cast()).unwrap();
    assert!(again(Ok(xasync::bytes(5i64))).is_none());
    let mut value = 0i64;
    assert_eq!(
        xasync::result(&mut reading, (&raw const READ).cast(), &mut value),
        S_OK
    );
    assert_eq!(value, 5);
}

#[test]
fn a_sealed_order_refuses_a_worker_call_with_e_abort() {
    let order = Arc::new(order::Order::default());
    assert!(order.shutdown(Duration::ZERO));
    let mut quota = block();
    assert_eq!(
        order.schedule(
            || xasync::pending_bytes(&mut quota, (&raw const QUOTA_CALL).cast()),
            |_turn| -> Result<Vec<u8>, HRESULT> { unreachable!("refused before any turn") },
        ),
        S_OK
    );
    let started = Instant::now();
    assert_eq!(XAsyncGetStatus(&mut quota, true), E_ABORT);
    assert!(started.elapsed() < TIMEOUT);
}

#[test]
fn the_written_size_counts_new_blobs_only() {
    let update = Update {
        name: "slot".into(),
        dir: PathBuf::new(),
        display: None,
        changes: vec![
            ("a".into(), Some(vec![0; 1000])),
            ("b".into(), None),
            ("c".into(), Some(vec![0; 25])),
        ],
    };
    assert_eq!(update.written(), (2, 1025));
}
