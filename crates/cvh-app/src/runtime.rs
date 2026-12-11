use std::{future::Future, io, time::Duration};

use tokio::runtime::{Builder, Handle, Runtime};

const SHUTDOWN_TIMEOUT: Duration = Duration::from_secs(5);

/// Owns Tokio on the main thread; GPUI views get only a clone of its handle.
pub(crate) struct AppRuntime(Runtime);

impl AppRuntime {
    pub(crate) fn new() -> io::Result<Self> {
        Builder::new_multi_thread()
            .thread_name("cvh-runtime")
            .enable_all()
            .build()
            .map(Self)
    }

    pub(crate) fn handle(&self) -> Handle {
        self.0.handle().clone()
    }

    /// Call only after the GPUI run loop returns, so flushing disk state does
    /// not block the UI or depend on GPUI's brief quit-observer grace period.
    pub(crate) fn shutdown(self, cleanup: impl Future<Output = anyhow::Result<()>>) {
        let result = self
            .0
            .block_on(async { tokio::time::timeout(SHUTDOWN_TIMEOUT, cleanup).await });
        match result {
            Ok(Ok(())) => {}
            Ok(Err(error)) => eprintln!("CVH shutdown failed: {error:#}"),
            Err(_) => eprintln!("CVH shutdown exceeded {SHUTDOWN_TIMEOUT:?}"),
        }
        self.0.shutdown_timeout(SHUTDOWN_TIMEOUT);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicBool, Ordering};

    #[test]
    fn runtime_executes_async_cleanup_before_returning() {
        let runtime = AppRuntime::new().unwrap();
        let ran = AtomicBool::new(false);
        let task = runtime.handle().spawn(async { 42 });
        runtime.shutdown(async {
            assert_eq!(task.await?, 42);
            ran.store(true, Ordering::Relaxed);
            Ok(())
        });
        assert!(ran.load(Ordering::Relaxed));
    }
}
