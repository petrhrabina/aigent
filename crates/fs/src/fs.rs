//! Files on the disk. It is the only way to them: clippy refuses `std::fs`.
//!
//! The functions and types of `std::fs` are those of the crate `fs-err`, whose errors say the path.
//! [`replace`] writes a whole file, [`Watches`] tell what other programs have changed, with one watch of
//! the system for all who ask for a folder, and [`Quiet`] joins the reports of one thing. [`LeftOut`]
//! says which files the user wants to see in no list, [`plain`] and [`without_links`] give a place one
//! name.

#![deny(missing_docs)]

mod left_out;
mod place;
mod quiet;
mod watch;
mod whole;

pub use std::fs::{Metadata, Permissions, TryLockError};

pub use fs_err::os::unix::fs::{OpenOptionsExt, symlink};
pub use fs_err::{
    DirEntry, File, OpenOptions, canonicalize, copy, create_dir, create_dir_all,
    exists, metadata, read, read_dir, read_link, read_to_string, remove_dir,
    remove_dir_all, remove_file, rename, set_permissions, symlink_metadata, write,
};

pub use left_out::LeftOut;
pub use place::{plain, without_links};
pub use quiet::Quiet;
pub use watch::{Depth, Event, Report, Subscription, Watch, Watches, watch};
pub use whole::{read_if_any, replace};
