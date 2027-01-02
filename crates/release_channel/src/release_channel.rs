//! Which kind of Aigent this build is. Nothing here depends on the commit that is built, so a new
//! commit does not build this crate, or what depends on it, again. The version, which names the
//! commit, is in `meta`.

include!(concat!(env!("OUT_DIR"), "/release_channel.rs"));
