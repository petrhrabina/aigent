//! Pages: what is known of a workspace or a project, drawn by templates of the user.
//!
//! A [`Template`] is a file in MDX: Markdown with components, whose data are queries in SQL. There is
//! no JavaScript in it. For one owner it makes a [`Page`]: plain data, from which the window makes its
//! views and an agent gets Markdown. How to write a template is in `docs/pages.md`.
//!
//! Nothing here needs GPUI, and the queries wait for the database, so they do not belong on the
//! thread of the UI.

mod component;
mod escape;
mod front_matter;
mod markdown_form;
mod page;
mod problem;
mod template;

pub use escape::escape;
pub use page::{Block, Page};
pub use problem::Problem;
pub use template::Template;
