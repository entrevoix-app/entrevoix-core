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
