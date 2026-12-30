//! What the language servers answer. No type of the protocol is here: a place is a [`Utf16Position`], and
//! what only the server understands is a [`ServerItem`].

use std::ops::Range;

use serde_json::Value;

use crate::Utf16Position;

/// What the servers of a document can be asked for. All is `false` while it has none.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "a server can do any of them without the others"
)]
pub struct Abilities {
    /// It offers what a word can go on as.
    pub completes: bool,
    /// Whether [`crate::LanguageServers::resolve_completion`] can say more than what came with the list.
    pub resolves_completions: bool,
    /// The texts besides letters after which the server wants to be asked.
    pub completion_triggers: Vec<String>,
    /// The same for the call that the caret is in.
    pub signature_triggers: Vec<String>,
    /// It knows the parameters of a call.
    pub explains_calls: bool,
    /// It says what a name is.
    pub hovers: bool,
    /// It knows where a name is defined.
    pub defines: bool,
    /// It knows where the document uses a name.
    pub highlights: bool,
    /// It offers actions, such as a quick fix.
    pub acts: bool,
    /// It can rename in all files.
    pub renames: bool,
    /// It can say what would be renamed.
    pub prepares_rename: bool,
    /// It has short texts to be drawn in the lines.
    pub hints: bool,
    /// It knows the meaning of the names for their colours.
    pub colours: bool,
    /// It knows where a name is used.
    pub finds_references: bool,
    /// And where it is implemented.
    pub finds_implementations: bool,
    /// And where its type is defined.
    pub finds_types: bool,
    /// It knows the symbols of the document, and those of the whole project.
    pub lists_symbols: bool,
    /// It finds symbols in the whole project.
    pub finds_symbols: bool,
    /// It formats a whole document.
    pub formats: bool,
    /// Or only a range of one.
    pub formats_ranges: bool,
}

impl Abilities {
    /// Whether it knows the places with this relation.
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
    /// What the name declares is implemented there.
    Implementations,
    /// The type of what has the name is defined there.
    Types,
}

/// Something in the code that has a name.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Symbol {
    /// As it is in the code.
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
    /// Where its name is.
    pub at: Utf16Position,
}

/// What the document is indented with.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Indent {
    /// In columns.
    pub width: u32,
    /// A step is one tab.
    pub is_by_tabs: bool,
}

/// Something of one server that it gets back later as it was.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ServerItem {
    /// The number of the server.
    pub server: u64,
    /// What only it understands.
    pub item: Value,
}

/// `text` in place of a range of a document.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TextChange {
    /// What goes away.
    pub range: Range<Utf16Position>,
    /// What comes there.
    pub text: String,
}

/// What a word can go on as.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Completions {
    /// In no order, see [`Completion::sort`].
    pub items: Vec<Completion>,
    /// There are more, so the server has to be asked again when the word goes on.
    pub is_incomplete: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "a server says each of them of an item apart from the others"
)]
/// One of the ways a word can go on.
pub struct Completion {
    /// What is shown.
    pub label: String,
    /// What is shown beside it, such as its type or where it is imported from.
    pub detail: Option<String>,
    /// In Markdown.
    pub documentation: Option<String>,
    /// What the written word is compared with, if not with the label.
    pub filter: Option<String>,
    /// The order by the server.
    pub sort: Option<String>,
    /// It should not be used any more.
    pub is_deprecated: bool,
    /// The text that comes in place of `range`, or of the word at the caret.
    pub text: String,
    /// What the text comes in place of. `None` is the word at the caret.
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
    /// For [`crate::LanguageServers::resolve_completion`].
    pub item: ServerItem,
}

/// What a server knows of a name.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hover {
    /// The text.
    pub markdown: String,
    /// The name that it is about.
    pub range: Option<Range<Utf16Position>>,
}

/// A place that has to do with a name.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Definition {
    /// The path from the folder of the document, or the whole one of a file outside of it.
    pub path: String,
    /// The name in that file.
    pub range: Range<Utf16Position>,
    /// The name in the document that was asked about.
    pub origin: Option<Range<Utf16Position>>,
}

/// The ways to write a call.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Signatures {
    /// At least one.
    pub items: Vec<Signature>,
    /// The index of the one that fits what is written.
    pub active: Option<u32>,
    /// The index of the parameter at the caret.
    pub active_parameter: Option<u32>,
}

/// One way to write a call.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Signature {
    /// The whole of it, such as `open(path: &str)`.
    pub label: String,
    /// In Markdown.
    pub documentation: Option<String>,
    /// In their order.
    pub parameters: Vec<Parameter>,
    /// The index of the parameter at the caret, before that of [`Signatures`].
    pub active_parameter: Option<u32>,
}

/// One parameter of a call.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Parameter {
    /// Which part of the signature it is.
    pub label: ParameterLabel,
    /// In Markdown.
    pub documentation: Option<String>,
}

/// Where the parameter is in the label of its signature.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ParameterLabel {
    /// The first place with this text.
    Text(String),
    /// In units of UTF-16.
    Range(Range<u32>),
}

/// A use of a name in the document.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Highlight {
    /// Where it is.
    pub range: Range<Utf16Position>,
    /// The name gets a value there, it is not only read.
    pub is_write: bool,
}

/// What a server can do with the code at a place.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CodeAction {
    /// In words for the user.
    pub title: String,
    /// Why it cannot be done now.
    pub disabled: Option<String>,
    /// For [`crate::LanguageServers::resolve_action`].
    pub item: ServerItem,
}

/// What an action does: the edit, and then the command.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ActionSteps {
    /// What is edited.
    pub edit: Option<FilesEdit>,
    /// What the server carries out by [`crate::LanguageServers::run_command`].
    pub command: Option<ServerItem>,
}

/// What a rename at a place would be about.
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
    /// Each only once, by their paths.
    pub files: Vec<EditOfFile>,
    /// It also creates, renames or deletes files.
    pub has_file_operations: bool,
}

/// The edits of one file.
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
    /// It is drawn before this place.
    pub at: Utf16Position,
    /// The text.
    pub label: String,
    /// It names the argument after it. The others say something of what is before them.
    pub is_parameter: bool,
    /// A space is drawn before it.
    pub has_space_before: bool,
    /// A space is drawn after it.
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
