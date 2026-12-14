//! Runtime seams for the coordinators. The core owns no executor or timer: shells inject
//! them, as Swift injects `now` and `sleep`.

use std::future::Future;
use std::marker::PhantomData;
use std::pin::{Pin, pin};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::task::{Context, Poll, Waker};
use std::thread::{self, ThreadId};
use std::time::{Duration, Instant};

use async_trait::async_trait;

use crate::domain::PortError;

pub type BoxTask = Pin<Box<dyn Future<Output = ()> + Send + 'static>>;

/// Runs a detached coordinator task to completion (Swift `Task { }`).
///
/// Tasks call synchronous ports and presenter callbacks while isolated, so a shell whose ports
/// are main-thread bound must run them on that thread, as Swift's `@MainActor` tasks do.
pub trait TaskSpawning: Send + Sync {
    fn spawn(&self, task: BoxTask);
}

/// Swift's injected `now: () -> Date`.
pub trait Clock: Send + Sync {
    fn now(&self) -> Instant;
}

#[derive(Clone, Copy, Debug, Default)]
pub struct SystemClock;

impl Clock for SystemClock {
    fn now(&self) -> Instant {
        Instant::now()
    }
}

/// Swift's injected `sleep`. A coordinator drops the future to cancel it.
#[async_trait]
pub trait Sleeping: Send + Sync {
    async fn sleep(&self, duration: Duration);
}

#[derive(Clone)]
pub struct CoordinatorRuntime {
    pub spawner: Arc<dyn TaskSpawning>,
    pub clock: Arc<dyn Clock>,
    pub sleeper: Arc<dyn Sleeping>,
}

pub(crate) fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Cooperative cancellation for a spawned task, like Swift's `Task.cancel()`: the task keeps
/// running, `is_cancelled` reports it, and awaits wrapped in `run` resolve as cancelled.
#[derive(Clone, Default)]
pub(crate) struct TaskHandle(Arc<HandleState>);

#[derive(Default)]
struct HandleState {
    cancelled: AtomicBool,
    waker: Mutex<Option<Waker>>,
}

impl TaskHandle {
    pub(crate) fn cancel(&self) {
        self.0.cancelled.store(true, Ordering::SeqCst);
        let waker = lock(&self.0.waker).take();
        if let Some(waker) = waker {
            waker.wake();
        }
    }

    pub(crate) fn is_cancelled(&self) -> bool {
        self.0.cancelled.load(Ordering::SeqCst)
    }

    /// `None` when the task is cancelled before `future` completes; `future` is then dropped.
    pub(crate) async fn run<F: Future>(&self, future: F) -> Option<F::Output> {
        UntilCancelled {
            handle: self,
            future: pin!(future),
        }
        .await
    }

    /// Mirrors a port call that honours Swift task cancellation by throwing `CancellationError`.
    pub(crate) async fn run_port<T>(
        &self,
        future: impl Future<Output = Result<T, PortError>>,
    ) -> Result<T, PortError> {
        self.run(future).await.unwrap_or(Err(PortError::Cancelled))
    }
}

struct UntilCancelled<'a, F> {
    handle: &'a TaskHandle,
    future: Pin<&'a mut F>,
}

impl<F: Future> Future for UntilCancelled<'_, F> {
    type Output = Option<F::Output>;

    fn poll(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        // Register before checking so a concurrent `cancel` either is seen or wakes us.
        *lock(&self.handle.0.waker) = Some(cx.waker().clone());
        if self.handle.is_cancelled() {
            return Poll::Ready(None);
        }
        self.future.as_mut().poll(cx).map(Some)
    }
}

/// A reentrant lock standing in for Swift's `@MainActor`: each synchronous stretch of a
/// coordinator (between awaits, callbacks included) runs atomically with respect to other
/// threads, while callbacks may reenter the coordinator on the same thread.
#[derive(Default)]
pub(crate) struct Isolation {
    owner: Mutex<Owner>,
    released: Condvar,
}

#[derive(Default)]
struct Owner {
    thread: Option<ThreadId>,
    depth: usize,
}

impl Isolation {
    pub(crate) fn enter(&self) -> IsolationGuard<'_> {
        let current = thread::current().id();
        let mut owner = lock(&self.owner);
        while owner.thread.is_some_and(|thread| thread != current) {
            owner = self
                .released
                .wait(owner)
                .unwrap_or_else(PoisonError::into_inner);
        }
        owner.thread = Some(current);
        owner.depth += 1;
        IsolationGuard {
            isolation: self,
            _not_send: PhantomData,
        }
    }
}

/// Not `Send`, so holding it across an `.await` fails to compile.
pub(crate) struct IsolationGuard<'a> {
    isolation: &'a Isolation,
    _not_send: PhantomData<*const ()>,
}

impl Drop for IsolationGuard<'_> {
    fn drop(&mut self) {
        let mut owner = lock(&self.isolation.owner);
        owner.depth -= 1;
        if owner.depth == 0 {
            owner.thread = None;
            self.isolation.released.notify_one();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn isolation_is_reentrant_and_exclusive() {
        let isolation = Arc::new(Isolation::default());
        let outer = isolation.enter();
        let inner = isolation.enter();
        let other = {
            let isolation = isolation.clone();
            thread::spawn(move || {
                let _guard = isolation.enter();
            })
        };
        drop(inner);
        thread::sleep(Duration::from_millis(20));
        assert!(!other.is_finished());
        drop(outer);
        other.join().unwrap();
    }
}
