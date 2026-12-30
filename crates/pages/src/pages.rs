//! Pages: what is known of a workspace or a project, drawn by templates of the user.
//!
//! A [`Template`] is a file in MDX: Markdown with components, whose data are queries in SQL. There is
//! no JavaScript in it. For one owner it makes a page as plain data, from which the window makes its
//! views and an agent gets [`markdown()`]. How to write a template is in `docs/pages.md`.
//!
//! A [`Library`] has all templates of one kind, and knows which of their pages have something to show and
//! which may be others after a change.
//!
//! Nothing here needs GPUI, and the queries wait for the database, so they do not belong on the
//! thread of the UI.

mod component;
mod escape;
mod front_matter;
mod library;
mod markdown_form;
mod page;
mod template;
mod templates;

pub use escape::escape;
pub use library::{Changed, Library};
pub use markdown_form::markdown;
pub use page::{Answers, Reads};
pub use template::Template;
pub use templates::Templates;
