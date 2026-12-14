//! entrevoix-core: domain values, application value types and port traits. No I/O, no runtime.

pub mod application;
pub mod domain;
pub mod ports;
pub mod sync;
#[cfg(feature = "test-support")]
pub mod test_support;
