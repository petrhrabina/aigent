//! What the language servers say of the code: the page Problems, which has those of the application itself
//! too, and the list of places in the sidebar.

#![deny(missing_docs)]

mod code_list;
mod places;
mod problems;

pub use places::PlacesPanel;
pub use problems::ProblemsView;
