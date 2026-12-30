//! Files on the disk. It is the only way to them: clippy refuses `std::fs`.
//!
//! The functions and types of `std::fs` are those of the crate `fs-err`, whose errors say the path.
//! [`replace`] writes a whole file, [`watch`] tells what other programs have changed.

#![deny(missing_docs)]

mod watch;
mod whole;

pub use std::fs::{FileType, Metadata, Permissions, TryLockError};

pub use fs_err::os::unix::fs::{OpenOptionsExt, symlink};
pub use fs_err::{
    DirEntry, File, OpenOptions, ReadDir, canonicalize, copy, create_dir,
    create_dir_all, exists, hard_link, metadata, read, read_dir, read_link,
    read_to_string, remove_dir, remove_dir_all, remove_file, rename,
    set_permissions, symlink_metadata, write,
};

pub use watch::{Depth, Watch, watch};
pub use whole::{read_if_any, replace};
