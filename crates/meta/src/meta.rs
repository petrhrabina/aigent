//! The name, version and target of this build. The version names the commit that is built, so
//! this crate, and what depends on it, is built again when `HEAD` moves. What does not depend on
//! the commit is in `release_channel`.

pub use release_channel::{NAME, RELEASE, ReleaseType};

include!(concat!(env!("OUT_DIR"), "/meta.rs"));
