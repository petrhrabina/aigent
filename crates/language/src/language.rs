#![allow(clippy::manual_clamp)]

// This file is the crate root, so the module of the same name cannot be `src/language.rs`.
#[path = "language/mod.rs"]
pub mod language;
pub mod lens;
pub mod style;
pub mod syntax;
