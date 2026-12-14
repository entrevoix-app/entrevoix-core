use uuid::Uuid;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SessionKind {
    Dictation,
    ConnectionTest,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct SessionLease {
    pub id: Uuid,
    pub kind: SessionKind,
}

impl SessionLease {
    pub fn new(kind: SessionKind) -> Self {
        Self {
            id: Uuid::new_v4(),
            kind,
        }
    }
}

pub trait SessionArbitrating: Send + Sync {
    fn acquire(&self, kind: SessionKind) -> Option<SessionLease>;
    fn release(&self, lease: &SessionLease);
}
