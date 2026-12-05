//! Publish immutable snapshots without making readers wait for discovery or I/O.
use std::sync::{Arc, Mutex, mpsc};
use std::time::Duration;

pub(crate) struct BackgroundCache<T> {
    value: Arc<Mutex<Arc<T>>>,
    refresh: mpsc::SyncSender<()>,
}

impl<T: Send + Sync + 'static> BackgroundCache<T> {
    pub(crate) fn new(
        name: &str,
        initial: T,
        interval: Duration,
        mut load: impl FnMut(bool) -> Option<T> + Send + 'static,
    ) -> Self {
        let value = Arc::new(Mutex::new(Arc::new(initial)));
        let (refresh, requests) = mpsc::sync_channel(1);
        let published = Arc::clone(&value);
        std::thread::Builder::new()
            .name(name.into())
            .spawn(move || {
                let mut force = true;
                loop {
                    // Discovery, decoding and filesystem work must stay outside the lock.
                    if let Some(next) = load(force) {
                        let previous = std::mem::replace(
                            &mut *published.lock().unwrap_or_else(|e| e.into_inner()),
                            Arc::new(next),
                        );
                        drop(previous);
                    }
                    force = match requests.recv_timeout(interval) {
                        Ok(()) => true,
                        Err(mpsc::RecvTimeoutError::Timeout) => false,
                        Err(mpsc::RecvTimeoutError::Disconnected) => break,
                    };
                }
            })
            .expect("failed to spawn background cache worker");
        Self { value, refresh }
    }

    pub(crate) fn snapshot(&self) -> Arc<T> {
        Arc::clone(&self.value.lock().unwrap_or_else(|e| e.into_inner()))
    }

    pub(crate) fn refresh(&self) {
        // Coalesce repeated invalidations; a UI reader must never wait for a worker.
        let _ = self.refresh.try_send(());
    }
}
