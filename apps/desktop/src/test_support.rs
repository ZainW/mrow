use std::sync::{Mutex, MutexGuard};

static SHARED: Mutex<()> = Mutex::new(());

/// A test that reads or changes the settings, the CLI paths they name or the headless flag holds
/// this for its whole body: they belong to the process, which other tests share.
pub(crate) fn serial() -> MutexGuard<'static, ()> {
    SHARED.lock().unwrap_or_else(|e| e.into_inner())
}

pub fn with_heads(accounts: &mut std::collections::BTreeMap<crate::data::forge::Forge, crate::data::store::Account>) {
    for item in accounts.values_mut().flat_map(|account| &mut account.mine) {
        item.head_sha = Some("a".repeat(40));
    }
}

pub fn read_at_their_heads(store: &mut crate::data::store::Store) {
    let zero = "0".repeat(40);
    for id in store.diffs.keys().cloned().collect::<Vec<_>>() {
        if let Some(head_sha) = store.item(&id).and_then(|m| m.head_sha.clone()) {
            store.diff_refs.insert(id, crate::data::models::DiffRefs { base_sha: zero.clone(), start_sha: zero.clone(), head_sha });
        }
    }
}

/// The processor time this thread has had. A clock on the wall also counts the wait for a
/// processor, and other tests run beside this one.
#[cfg(target_pointer_width = "64")]
pub fn worked() -> std::time::Duration {
    #[repr(C)]
    struct Timespec {
        sec: i64,
        nsec: i64,
    }
    unsafe extern "C" {
        fn clock_gettime(clock: i32, at: *mut Timespec) -> i32;
    }
    // CLOCK_THREAD_CPUTIME_ID
    let clock = if cfg!(target_os = "macos") { 16 } else { 3 };
    let mut at = Timespec { sec: 0, nsec: 0 };
    // SAFETY: the C library std links, writing one timespec, which is two 64-bit numbers here.
    assert_eq!(unsafe { clock_gettime(clock, &mut at) }, 0);
    std::time::Duration::new(at.sec as u64, at.nsec as u32)
}
