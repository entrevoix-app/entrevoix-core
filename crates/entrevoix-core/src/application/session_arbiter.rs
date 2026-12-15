use std::sync::Mutex;

use super::runtime::lock;
use crate::ports::{SessionArbitrating, SessionKind, SessionLease};

/// Grants at most one dictation or connection-test session at a time.
#[derive(Debug, Default)]
pub struct SessionArbiter {
    active_lease: Mutex<Option<SessionLease>>,
}

impl SessionArbiter {
    pub fn new() -> Self {
        Self::default()
    }
}

impl SessionArbitrating for SessionArbiter {
    fn acquire(&self, kind: SessionKind) -> Option<SessionLease> {
        let mut active = lock(&self.active_lease);
        if active.is_some() {
            return None;
        }
        let lease = SessionLease::new(kind);
        *active = Some(lease);
        Some(lease)
    }

    fn release(&self, lease: &SessionLease) {
        let mut active = lock(&self.active_lease);
        if active.as_ref() == Some(lease) {
            *active = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Swift: SessionArbiterTests.swift:7 testOnlyOneLeaseIsActiveAndStaleReleaseIsIgnored
    #[test]
    fn only_one_lease_is_active_and_stale_release_is_ignored() {
        let arbiter = SessionArbiter::new();
        let first = arbiter.acquire(SessionKind::Dictation).unwrap();
        assert!(arbiter.acquire(SessionKind::ConnectionTest).is_none());
        arbiter.release(&SessionLease::new(SessionKind::Dictation));
        assert!(arbiter.acquire(SessionKind::ConnectionTest).is_none());
        arbiter.release(&first);
        let second = arbiter.acquire(SessionKind::ConnectionTest).unwrap();
        assert_eq!(second.kind, SessionKind::ConnectionTest);
        arbiter.release(&first);
        assert!(
            arbiter.acquire(SessionKind::Dictation).is_none(),
            "releasing an old lease twice leaves the new one held"
        );
    }
}
