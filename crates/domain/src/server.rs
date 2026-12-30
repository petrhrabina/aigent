//! What the language servers of an open document can be asked, and what they answer. No type of the
//! protocol leaves the backend: a place is a [`Utf16Position`], and what only the server
//! understands is a [`ServerItem`].

use std::ops::Range;

use futures::future::BoxFuture;
use serde_json::Value;

use crate::{CodeDiagnostic, CopyEnded, CopyError, Utf16Position};

/// An answer on its way. Whoever drops it before it comes gives the question up, and the servers are
/// told not to go on with it.
///
/// It can never come: a server need not answer. The limit is up to who waits.
pub type Asked<T> = BoxFuture<'static, Result<T, CopyError>>;

/// The questions stand in the order of the changes, so a server answers about the text that the copy
/// had when it was asked. They never wait, as all calls of [`crate::DocumentCopy`]. Without a server
/// that knows the answer it is an empty one, and one about a text that is no more is
/// [`CopyError::OutOfStep`].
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
    /// [`crate::BackendEvent::EditAsked`]. A command that no server has does nothing.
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

/// What the servers of a document can be asked for. All is `false` while it has none.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "a server can do any of them without the others"
)]
pub struct Abilities {
    pub completes: bool,
    /// Whether [`LanguageServers::resolve_completion`] can say more than what came with the list.
    pub resolves_completions: bool,
    /// The texts besides letters after which the server wants to be asked.
    pub completion_triggers: Vec<String>,
    pub signature_triggers: Vec<String>,
    pub explains_calls: bool,
    pub hovers: bool,
    pub defines: bool,
    pub highlights: bool,
    pub acts: bool,
    pub renames: bool,
    pub prepares_rename: bool,
    pub hints: bool,
    pub colours: bool,
    pub finds_references: bool,
    pub finds_implementations: bool,
    pub finds_types: bool,
    /// It knows the symbols of the document, and those of the whole project.
    pub lists_symbols: bool,
    pub finds_symbols: bool,
    pub formats: bool,
    pub formats_ranges: bool,
}

impl Abilities {
    #[must_use]
    pub fn finds(&self, relation: Relation) -> bool {
        match relation {
            Relation::References => self.finds_references,
            Relation::Implementations => self.finds_implementations,
            Relation::Types => self.finds_types,
        }
    }
}

/// What a place has to do with a name.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Relation {
    /// The name is used there. Where it is defined is not among them.
    References,
    Implementations,
    /// The type of what has the name is defined there.
    Types,
}

/// Something in the code that has a name.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Symbol {
    pub name: String,
    /// In one word, such as "function".
    pub kind: &'static str,
    /// The name of what it is in.
    pub container: Option<String>,
    /// In how many others it is, as far as the server says it.
    pub depth: usize,
    /// The path of its file, as in [`Definition::path`]. `None` for the document that was asked
    /// about.
    pub path: Option<String>,
    pub at: Utf16Position,
}

/// What the document is indented with.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Indent {
    pub width: u32,
    pub is_by_tabs: bool,
}

/// Something of one server that it gets back later as it was.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ServerItem {
    pub server: u64,
    pub item: Value,
}

/// `text` in place of a range of a document.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TextChange {
    pub range: Range<Utf16Position>,
    pub text: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Completions {
    pub items: Vec<Completion>,
    /// There are more, so the server has to be asked again when the word goes on.
    pub is_incomplete: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "a server says each of them of an item apart from the others"
)]
pub struct Completion {
    pub label: String,
    /// What is shown beside it, such as its type or where it is imported from.
    pub detail: Option<String>,
    /// In Markdown.
    pub documentation: Option<String>,
    /// What the written word is compared with, if not with the label.
    pub filter: Option<String>,
    /// The order by the server.
    pub sort: Option<String>,
    pub is_deprecated: bool,
    /// The text that comes in place of `range`, or of the word at the caret.
    pub text: String,
    pub range: Option<Range<Utf16Position>>,
    /// The text has places to go through by the key Tab, in the syntax of the protocol.
    pub is_snippet: bool,
    /// The server has put the indent of the further lines to the text already.
    pub is_indented: bool,
    /// The edits that come with it, `None` when the server has not said whether there are some.
    pub additional: Option<Vec<TextChange>>,
    /// The server keeps something with it for a later question, so it is worth one even when the
    /// server has not said that it answers.
    pub has_more: bool,
    pub item: ServerItem,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hover {
    pub markdown: String,
    pub range: Option<Range<Utf16Position>>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Definition {
    /// The path from the folder of the document, or the whole one of a file outside of it.
    pub path: String,
    /// The name in that file.
    pub range: Range<Utf16Position>,
    /// The name in the document that was asked about.
    pub origin: Option<Range<Utf16Position>>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Signatures {
    pub items: Vec<Signature>,
    pub active: Option<u32>,
    pub active_parameter: Option<u32>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Signature {
    pub label: String,
    /// In Markdown.
    pub documentation: Option<String>,
    pub parameters: Vec<Parameter>,
    pub active_parameter: Option<u32>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Parameter {
    pub label: ParameterLabel,
    pub documentation: Option<String>,
}

/// Where the parameter is in the label of its signature.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ParameterLabel {
    Text(String),
    /// In units of UTF-16.
    Range(Range<u32>),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Highlight {
    pub range: Range<Utf16Position>,
    /// The name gets a value there, it is not only read.
    pub is_write: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CodeAction {
    pub title: String,
    /// Why it cannot be done now.
    pub disabled: Option<String>,
    pub item: ServerItem,
}

/// What an action does: the edit, and then the command.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ActionSteps {
    pub edit: Option<FilesEdit>,
    pub command: Option<ServerItem>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RenameTarget {
    /// `None` for the word at the place.
    pub range: Option<Range<Utf16Position>>,
    /// The name to begin with, if it is not the text of the range.
    pub name: Option<String>,
}

/// An edit of one or more files. All of it is done, or nothing.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FilesEdit {
    pub files: Vec<EditOfFile>,
    /// It also creates, renames or deletes files.
    pub has_file_operations: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EditOfFile {
    /// As in [`Definition::path`].
    pub path: String,
    /// The number of the text that the ranges are in, if the server says it.
    pub revision: Option<u64>,
    /// Apart from each other and all for the same text.
    pub changes: Vec<TextChange>,
}

/// A short text that is drawn in the line and is not a part of it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hint {
    pub at: Utf16Position,
    pub label: String,
    /// It names the argument after it. The others say something of what is before them.
    pub is_parameter: bool,
    pub has_space_before: bool,
    pub has_space_after: bool,
}

/// A name in the text by its meaning.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Coloured {
    /// In bytes of the text that the server was asked about.
    pub range: Range<usize>,
    /// The kind of the token by the protocol, such as `enumMember`. Servers have their own too.
    pub kind: String,
}
