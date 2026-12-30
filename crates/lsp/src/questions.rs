//! What the language servers of an open document can be asked.

use std::ops::Range;

use futures::future::BoxFuture;

use crate::{
    Abilities, ActionSteps, CodeAction, CodeDiagnostic, Coloured, Completions,
    CopyEnded, Definition, Error, FilesEdit, Highlight, Hint, Hover, Indent,
    Relation, RenameTarget, ServerItem, Signatures, Symbol, TextChange,
    Utf16Position,
};

/// An answer on its way. Whoever drops it before it comes gives the question up, and the servers are
/// told not to go on with it.
///
/// It can never come: a server need not answer. The limit is up to who waits.
pub type Asked<T> = BoxFuture<'static, Result<T, Error>>;

/// The questions stand in the order of the changes, so a server answers about the text that the copy
/// had when it was asked. They never wait, so they can be made on the thread of the window. Without a server
/// that knows the answer it is an empty one, and one about a text that is no more is
/// [`Error::OutOfStep`].
pub trait LanguageServers {
    /// What the others below are good for with this file.
    ///
    /// # Errors
    ///
    /// [`CopyEnded`] when the copy of the document has ended.
    fn abilities(&self) -> Result<Asked<Abilities>, CopyEnded>;

    /// `typed` is the character after which the server wants to be asked, `None` when it was
    /// another one or the user asked.
    ///
    /// # Errors
    ///
    /// [`CopyEnded`] when the copy of the document has ended.
    fn complete(
        &self,
        at: Utf16Position,
        typed: Option<String>,
    ) -> Result<Asked<Completions>, CopyEnded>;

    /// The edits besides its own that a completion needs, such as an import. For the text as it is
    /// now.
    ///
    /// # Errors
    ///
    /// [`CopyEnded`] when the copy of the document has ended.
    fn resolve_completion(
        &self,
        item: &ServerItem,
    ) -> Result<Asked<Vec<TextChange>>, CopyEnded>;

    /// What the servers know of the name at the place.
    ///
    /// # Errors
    ///
    /// [`CopyEnded`] when the copy of the document has ended.
    fn hover(&self, at: Utf16Position) -> Result<Asked<Option<Hover>>, CopyEnded>;

    /// The best one is the first.
    ///
    /// # Errors
    ///
    /// [`CopyEnded`] when the copy of the document has ended.
    fn definitions(
        &self,
        at: Utf16Position,
    ) -> Result<Asked<Vec<Definition>>, CopyEnded>;

    /// The call that the place is in.
    ///
    /// # Errors
    ///
    /// [`CopyEnded`] when the copy of the document has ended.
    fn signatures(
        &self,
        at: Utf16Position,
        typed: Option<String>,
    ) -> Result<Asked<Option<Signatures>>, CopyEnded>;

    /// Where the document uses the name at the place.
    ///
    /// # Errors
    ///
    /// [`CopyEnded`] when the copy of the document has ended.
    fn highlights(
        &self,
        at: Utf16Position,
    ) -> Result<Asked<Vec<Highlight>>, CopyEnded>;

    /// What can be done with the range. `diagnostics` are those in it, with their places of now.
    ///
    /// # Errors
    ///
    /// [`CopyEnded`] when the copy of the document has ended.
    fn actions(
        &self,
        range: Range<Utf16Position>,
        diagnostics: Vec<CodeDiagnostic>,
    ) -> Result<Asked<Vec<CodeAction>>, CopyEnded>;

    /// What the action does, for the text as it is now.
    ///
    /// # Errors
    ///
    /// [`CopyEnded`] when the copy of the document has ended.
    fn resolve_action(
        &self,
        action: &ServerItem,
    ) -> Result<Asked<ActionSteps>, CopyEnded>;

    /// Has the server carry out a command of its own. The edits it wants meanwhile come as
    /// [`crate::News::EditAsked`]. A command that no server has does nothing.
    ///
    /// # Errors
    ///
    /// [`CopyEnded`] when the copy of the document has ended.
    fn run_command(&self, command: &ServerItem) -> Result<Asked<()>, CopyEnded>;

    /// What is renamed at the place, `None` when nothing can be.
    ///
    /// # Errors
    ///
    /// [`CopyEnded`] when the copy of the document has ended.
    fn prepare_rename(
        &self,
        at: Utf16Position,
    ) -> Result<Asked<Option<RenameTarget>>, CopyEnded>;

    /// The edits that give the name at the place another one, in all files.
    ///
    /// # Errors
    ///
    /// [`CopyEnded`] when the copy of the document has ended.
    fn rename(
        &self,
        at: Utf16Position,
        new_name: &str,
    ) -> Result<Asked<FilesEdit>, CopyEnded>;

    /// The places that have to do with the name at the place.
    ///
    /// # Errors
    ///
    /// [`CopyEnded`] when the copy of the document has ended.
    fn related(
        &self,
        relation: Relation,
        at: Utf16Position,
    ) -> Result<Asked<Vec<Definition>>, CopyEnded>;

    /// The symbols of the document, in the order of its text.
    ///
    /// # Errors
    ///
    /// [`CopyEnded`] when the copy of the document has ended.
    fn symbols(&self) -> Result<Asked<Vec<Symbol>>, CopyEnded>;

    /// The symbols of the whole project that fit the query, by the servers of this document.
    ///
    /// # Errors
    ///
    /// [`CopyEnded`] when the copy of the document has ended.
    fn find_symbols(&self, query: &str) -> Result<Asked<Vec<Symbol>>, CopyEnded>;

    /// What makes the text well formatted, or only a range of it.
    ///
    /// # Errors
    ///
    /// [`CopyEnded`] when the copy of the document has ended.
    fn format(
        &self,
        range: Option<Range<Utf16Position>>,
        indent: Indent,
    ) -> Result<Asked<Vec<TextChange>>, CopyEnded>;

    /// The hints of the whole document.
    ///
    /// # Errors
    ///
    /// [`CopyEnded`] when the copy of the document has ended.
    fn hints(&self) -> Result<Asked<Vec<Hint>>, CopyEnded>;

    /// The meaning of the names in the text, for their colours.
    ///
    /// # Errors
    ///
    /// [`CopyEnded`] when the copy of the document has ended.
    fn colours(&self) -> Result<Asked<Vec<Coloured>>, CopyEnded>;
}
