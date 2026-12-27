#![allow(clippy::manual_clamp)]

pub mod directory;
pub mod encoding;
// This file is the crate root, so the module of the same name cannot be `src/language.rs`.
#[path = "language/mod.rs"]
pub mod language;
pub mod lens;
pub mod meta;
pub mod rope_text_pos;
pub mod style;
pub mod syntax;
// This is primarily being re-exported to avoid changing every single usage
// in the `lapce` crate. We should probably remove this at some point.
pub use floem_editor_core::*;
