//! The one thing several tests can't share at once: the process's settings.

use std::sync::{Mutex, MutexGuard};

/// Settings belong to the whole process, and so do the CLI paths they name and the headless
/// flag. A test that sets or reads any of them holds this for its whole body: otherwise another
/// test's quick filter, review host or favourite reviewer draws its frames and its answers.
static SHARED: Mutex<()> = Mutex::new(());

/// Holds the process's shared settings until the returned guard is dropped.
pub(crate) fn serial() -> MutexGuard<'static, ()> {
    // A test that panicked while holding it leaves the state as it was: the next test sets what
    // it needs, so there's nothing to lose by carrying on.
    SHARED.lock().unwrap_or_else(|e| e.into_inner())
}

/// Puts each of my own requests at a commit, as a forge's queue does: a merge names it.
pub fn with_heads(accounts: &mut std::collections::BTreeMap<crate::data::forge::Forge, crate::data::store::Account>) {
    for item in accounts.values_mut().flat_map(|account| &mut account.mine) {
        item.head_sha = Some("a".repeat(40));
    }
}
