//! Locking that survives a panic on another thread.

use std::sync::{Mutex, MutexGuard, PoisonError};

pub trait LockExt<T> {
    /// Locks the mutex even if a thread panicked while holding it.
    ///
    /// `lock().unwrap()` turns one panic into a panic on every later lock, which takes the
    /// whole app down along with the user's chance to keep working. The data behind our
    /// mutexes stays usable after a panic (the session applies commands atomically and the
    /// caches are rebuilt on demand), so carrying on is the better outcome.
    fn locked(&self) -> MutexGuard<'_, T>;
}

impl<T> LockExt<T> for Mutex<T> {
    fn locked(&self) -> MutexGuard<'_, T> {
        self.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    #[test]
    fn locks_after_a_panic_in_another_thread() {
        let m = Arc::new(Mutex::new(1));
        let m2 = m.clone();
        let _ = std::thread::spawn(move || {
            let _guard = m2.lock().unwrap();
            panic!("poison");
        })
        .join();
        assert!(m.lock().is_err());
        *m.locked() += 1;
        assert_eq!(*m.locked(), 2);
    }
}
