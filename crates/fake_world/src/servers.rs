//! A made-up language server of the files in Rust and TypeScript. It knows words, not the languages,
//! and only the files that were opened or written.

use std::ops::Range;

use lsp::{
    Abilities, ActionSteps, Asked, CodeAction, CodeDiagnostic, Coloured, Completion,
    Completions, CopyEnded, Definition, EditOfFile, Error, FilesEdit, Highlight,
    Hint, Hover, Indent, LanguageServers, Parameter, ParameterLabel, Relation,
    RenameTarget, RpcError, ServerItem, Signature, Signatures, Symbol, TextChange,
    Utf16Position,
};
use serde_json::{Value, json};

use crate::documents::{MockCopy, serves};

/// The number of the server among the others.
const SERVER: u64 = 1;

fn is_letter(it: char) -> bool {
    it.is_alphanumeric() || it == '_'
}

fn position(text: &str, offset: usize) -> Utf16Position {
    let before = &text[..offset];
    let line = before.rsplit('\n').next().unwrap_or_default();
    let small = |number: usize| u32::try_from(number).unwrap_or(u32::MAX);
    Utf16Position {
        line: small(before.matches('\n').count()),
        column: small(line.encode_utf16().count()),
    }
}

fn place(text: &str, range: Range<usize>) -> Range<Utf16Position> {
    position(text, range.start)..position(text, range.end)
}

fn offset(text: &str, at: Utf16Position) -> usize {
    let lines = text.split_inclusive('\n');
    let start: usize = lines.take(at.line as usize).map(str::len).sum();
    let mut left = at.column as usize;
    let rest = text[start..].char_indices();
    let mut rest = rest.skip_while(|(_, it)| {
        let is_before = left > 0 && *it != '\n';
        left = left.saturating_sub(it.len_utf16());
        is_before
    });
    rest.next().map_or(text.len(), |(at, _)| start + at)
}

/// The word that touches the place.
fn word_at(text: &str, at: Utf16Position) -> Option<Range<usize>> {
    let at = offset(text, at);
    let before = text[..at].chars().rev().take_while(|it| is_letter(*it));
    let after = text[at..].chars().take_while(|it| is_letter(*it));
    let start = at - before.map(char::len_utf8).sum::<usize>();
    let end = at + after.map(char::len_utf8).sum::<usize>();
    (start < end).then_some(start..end)
}

/// The places of the word, not as a part of another one.
fn uses(text: &str, word: &str) -> Vec<Range<usize>> {
    let found = text.match_indices(word).filter(|(at, _)| {
        let before = text[..*at].chars().next_back();
        let after = text[at + word.len()..].chars().next();
        !before.is_some_and(is_letter) && !after.is_some_and(is_letter)
    });
    found.map(|(at, _)| at..at + word.len()).collect()
}

fn defined(text: &str, word: &str) -> Option<Range<usize>> {
    uses(text, word).into_iter().find(|it| {
        let before = text[..it.start].trim_end();
        ["fn", "function", "struct", "const"]
            .iter()
            .any(|kind| before.ends_with(kind))
    })
}

/// The names that are defined in the text, with what they are.
fn symbols(text: &str) -> Vec<Symbol> {
    let kinds = [
        ("fn ", "function"),
        ("struct ", "struct"),
        ("trait ", "interface"),
    ];
    let mut found: Vec<_> = kinds
        .into_iter()
        .flat_map(|(before, kind)| {
            text.match_indices(before).filter_map(move |(at, _)| {
                let start = at + before.len();
                let rest = &text[start..];
                let end = rest.find(|it| !is_letter(it)).unwrap_or(rest.len());
                let name = rest[..end].to_string();
                (!name.is_empty()).then_some((start, name, kind))
            })
        })
        .collect();
    found.sort();
    let symbol = |(start, name, kind)| Symbol {
        name,
        kind,
        container: None,
        depth: 0,
        path: None,
        at: position(text, start),
    };
    found.into_iter().map(symbol).collect()
}

/// Each line with single spaces between its words and none at its end.
fn formatted(text: &str) -> String {
    let lines = text.split_inclusive('\n').map(|line| {
        let words = line.trim_start_matches(' ');
        let indent = &line[..line.len() - words.len()];
        let end = if words.ends_with('\n') { "\n" } else { "" };
        let words: Vec<_> = words.split_whitespace().collect();
        if words.is_empty() {
            end.to_string()
        } else {
            format!("{indent}{}{end}", words.join(" "))
        }
    });
    lines.collect()
}

#[expect(
    clippy::unnecessary_wraps,
    reason = "it is what all the questions return"
)]
fn ready<T: Send + 'static>(answer: T) -> Result<Asked<T>, CopyEnded> {
    Ok(Box::pin(async move { Ok(answer) }))
}

fn item(item: Value) -> ServerItem {
    ServerItem {
        server: SERVER,
        item,
    }
}

impl MockCopy {
    fn text(&self) -> Result<String, CopyEnded> {
        self.update(|copy| copy.text.clone())
    }

    /// The word at the place and the text around it.
    fn word(
        &self,
        at: Utf16Position,
    ) -> Result<(String, Option<Range<usize>>), CopyEnded> {
        let text = self.text()?;
        let word = word_at(&text, at).filter(|_| serves(&self.key.1));
        Ok((text, word))
    }
}

impl LanguageServers for MockCopy {
    fn abilities(&self) -> Result<Asked<Abilities>, CopyEnded> {
        self.update(|_| ())?;
        self.documents.greet();
        if !serves(&self.key.1) {
            return ready(Abilities::default());
        }
        ready(Abilities {
            completes: true,
            resolves_completions: true,
            completion_triggers: vec![".".into()],
            signature_triggers: vec!["(".into(), ",".into()],
            explains_calls: true,
            hovers: true,
            defines: true,
            highlights: true,
            acts: true,
            renames: true,
            prepares_rename: true,
            hints: true,
            colours: true,
            finds_references: true,
            finds_implementations: true,
            finds_types: true,
            lists_symbols: true,
            finds_symbols: true,
            formats: true,
            formats_ranges: true,
        })
    }

    fn related(
        &self,
        relation: Relation,
        at: Utf16Position,
    ) -> Result<Asked<Vec<Definition>>, CopyEnded> {
        let (text, word) = self.word(at)?;
        let Some(word) = word.map(|word| text[word].to_string()) else {
            return ready(Vec::new());
        };
        let files = self.documents.texts(&self.key.0).into_iter();
        let found = files.flat_map(|(path, _, other)| {
            let definition = defined(&other, &word);
            let mut places = uses(&other, &word);
            places.retain(|it| match relation {
                Relation::References => Some(it) != definition.as_ref(),
                Relation::Implementations => other[..it.start].ends_with("impl "),
                Relation::Types => other[..it.start].ends_with("struct "),
            });
            let places = places.into_iter().map(|range| Definition {
                path: path.clone(),
                range: place(&other, range),
                origin: None,
            });
            places.collect::<Vec<_>>()
        });
        ready(found.collect())
    }

    fn symbols(&self) -> Result<Asked<Vec<Symbol>>, CopyEnded> {
        ready(symbols(&self.text()?))
    }

    fn find_symbols(&self, query: &str) -> Result<Asked<Vec<Symbol>>, CopyEnded> {
        self.update(|_| ())?;
        let files = self.documents.texts(&self.key.0).into_iter();
        let mut all: Vec<_> = files
            .flat_map(|(path, _, text)| {
                let of_file = symbols(&text).into_iter();
                of_file.map(move |it| Symbol {
                    path: Some(path.clone()),
                    ..it
                })
            })
            .collect();
        all.retain(|it| it.name.contains(query));
        ready(all)
    }

    /// As one change of all the lines, as some servers do it.
    fn format(
        &self,
        range: Option<Range<Utf16Position>>,
        _: Indent,
    ) -> Result<Asked<Vec<TextChange>>, CopyEnded> {
        let text = self.text()?;
        if self.documents.never_formats() {
            return Ok(Box::pin(std::future::pending()));
        }
        let range = match range {
            Some(range) => {
                let (start, end) =
                    (offset(&text, range.start), offset(&text, range.end));
                let start = text[..start].rfind('\n').map_or(0, |it| it + 1);
                let end =
                    text[end..].find('\n').map_or(text.len(), |it| end + it + 1);
                start..end
            }
            None => 0..text.len(),
        };
        ready(vec![TextChange {
            text: formatted(&text[range.clone()]),
            range: place(&text, range),
        }])
    }

    /// The other words of the file, and one that needs an import and can be of two crates.
    fn complete(
        &self,
        at: Utf16Position,
        _: Option<String>,
    ) -> Result<Asked<Completions>, CopyEnded> {
        let (text, word) = self.word(at)?;
        let here = offset(&text, at);
        let start = word.map_or(here, |word| word.start);
        let mut words: Vec<_> = text
            .split(|it| !is_letter(it))
            .filter(|it| it.len() > 2 && !it.starts_with(char::is_numeric))
            .filter(|it| *it != &text[start..here])
            .collect();
        words.sort_unstable();
        words.dedup();
        let range = place(&text, start..here);
        let known = words.into_iter().map(|word| Completion {
            label: word.to_string(),
            text: word.to_string(),
            range: Some(range.clone()),
            additional: Some(Vec::new()),
            item: item(Value::Null),
            ..Completion::default()
        });
        let imported = ["std", "hashbrown"].map(|from| Completion {
            label: "HashMap".to_string(),
            detail: Some(from.to_string()),
            documentation: Some(format!("The `HashMap` of **{from}**.")),
            text: "HashMap".to_string(),
            range: Some(range.clone()),
            item: item(json!(format!("use {from}::HashMap;\n"))),
            ..Completion::default()
        });
        ready(Completions {
            items: known.chain(imported).collect(),
            is_incomplete: false,
        })
    }

    fn resolve_completion(
        &self,
        item: &ServerItem,
    ) -> Result<Asked<Vec<TextChange>>, CopyEnded> {
        self.update(|_| ())?;
        let start = Utf16Position::default();
        let import = item.item.as_str().map(|text| TextChange {
            range: start..start,
            text: text.to_string(),
        });
        ready(import.into_iter().collect())
    }

    fn hover(&self, at: Utf16Position) -> Result<Asked<Option<Hover>>, CopyEnded> {
        let (text, word) = self.word(at)?;
        ready(word.map(|word| Hover {
            markdown: format!("The word `{}`", &text[word.clone()]),
            range: Some(place(&text, word)),
        }))
    }

    fn definitions(
        &self,
        at: Utf16Position,
    ) -> Result<Asked<Vec<Definition>>, CopyEnded> {
        let (text, word) = self.word(at)?;
        let Some(origin) = word else {
            return ready(Vec::new());
        };
        let word = text[origin.clone()].to_string();
        let files = self.documents.texts(&self.key.0);
        let found = files.into_iter().filter_map(|(path, _, other)| {
            let range = defined(&other, &word)?;
            Some(Definition {
                path,
                range: place(&other, range),
                origin: Some(place(&text, origin.clone())),
            })
        });
        ready(found.collect())
    }

    fn signatures(
        &self,
        at: Utf16Position,
        _: Option<String>,
    ) -> Result<Asked<Option<Signatures>>, CopyEnded> {
        let text = self.text()?;
        let before = &text[..offset(&text, at)];
        let line = before.rsplit('\n').next().unwrap_or_default();
        let call = line.rsplit_once('(').filter(|(_, it)| !it.contains(')'));
        ready(call.map(|(name, arguments)| {
            let name = name.rsplit(|it| !is_letter(it)).next();
            let parameters = ["first", "second"].map(|it| Parameter {
                label: ParameterLabel::Text(it.to_string()),
                documentation: None,
            });
            let written = arguments.matches(',').count().min(1);
            Signatures {
                items: vec![Signature {
                    label: format!("{}(first, second)", name.unwrap_or_default()),
                    documentation: None,
                    parameters: parameters.into(),
                    active_parameter: u32::try_from(written).ok(),
                }],
                active: None,
                active_parameter: None,
            }
        }))
    }

    fn highlights(
        &self,
        at: Utf16Position,
    ) -> Result<Asked<Vec<Highlight>>, CopyEnded> {
        let (text, word) = self.word(at)?;
        let word = word.map(|word| text[word].to_string());
        let all = word.map_or_default(|it| uses(&text, &it));
        let all = all.into_iter().map(|range| Highlight {
            range: place(&text, range),
            is_write: false,
        });
        ready(all.collect())
    }

    fn actions(
        &self,
        range: Range<Utf16Position>,
        _: Vec<CodeDiagnostic>,
    ) -> Result<Asked<Vec<CodeAction>>, CopyEnded> {
        self.update(|_| ())?;
        ready(vec![
            CodeAction {
                title: "Comment the line above".to_string(),
                disabled: None,
                item: item(json!(range.start.line)),
            },
            CodeAction {
                title: "Move to another file".to_string(),
                disabled: Some("there is only one".to_string()),
                item: item(Value::Null),
            },
        ])
    }

    fn resolve_action(
        &self,
        action: &ServerItem,
    ) -> Result<Asked<ActionSteps>, CopyEnded> {
        self.update(|_| ())?;
        let line = action.item.as_u64().and_then(|it| u32::try_from(it).ok());
        let start = Utf16Position {
            line: line.unwrap_or_default(),
            column: 0,
        };
        let edit = FilesEdit {
            files: vec![EditOfFile {
                path: self.key.1.clone(),
                revision: None,
                changes: vec![TextChange {
                    range: start..start,
                    text: "// See above.\n".to_string(),
                }],
            }],
            has_file_operations: false,
        };
        ready(ActionSteps {
            edit: Some(edit),
            command: None,
        })
    }

    fn run_command(&self, _: &ServerItem) -> Result<Asked<()>, CopyEnded> {
        self.update(|_| ())?;
        ready(())
    }

    fn prepare_rename(
        &self,
        at: Utf16Position,
    ) -> Result<Asked<Option<RenameTarget>>, CopyEnded> {
        let (text, word) = self.word(at)?;
        ready(word.map(|word| RenameTarget {
            range: Some(place(&text, word)),
            name: None,
        }))
    }

    /// In all the files that are known, by the text of the window where there is one.
    fn rename(
        &self,
        at: Utf16Position,
        new_name: &str,
    ) -> Result<Asked<FilesEdit>, CopyEnded> {
        let (text, word) = self.word(at)?;
        let is_name = new_name.chars().all(is_letter);
        let Some(word) = word.filter(|_| is_name) else {
            let error = Error::Failed(RpcError {
                code: 0,
                message: format!("{new_name} is not a name"),
            });
            return Ok(Box::pin(async move { Err(error) }));
        };
        let files = self.documents.texts(&self.key.0).into_iter();
        let files = files.filter_map(|(path, revision, other)| {
            let changes = uses(&other, &text[word.clone()]).into_iter();
            let changes: Vec<_> = changes
                .map(|range| TextChange {
                    range: place(&other, range),
                    text: new_name.to_string(),
                })
                .collect();
            (!changes.is_empty()).then_some(EditOfFile {
                path,
                revision,
                changes,
            })
        });
        ready(FilesEdit {
            files: files.collect(),
            has_file_operations: false,
        })
    }

    /// The type of each `let` without one.
    fn hints(&self) -> Result<Asked<Vec<Hint>>, CopyEnded> {
        let text = self.text()?;
        let lets = text.match_indices("let ").filter_map(|(at, before)| {
            let start = at + before.len();
            let name = text[start..].find(|it| !is_letter(it))?;
            text[start + name..].starts_with(" =").then_some(Hint {
                at: position(&text, start + name),
                label: ": Type".to_string(),
                is_parameter: false,
                has_space_before: false,
                has_space_after: false,
            })
        });
        ready(lets.filter(|_| serves(&self.key.1)).collect())
    }

    /// The names of the functions.
    fn colours(&self) -> Result<Asked<Vec<Coloured>>, CopyEnded> {
        let text = self.text()?;
        let names = text.match_indices("fn ").filter_map(|(at, before)| {
            let start = at + before.len();
            let name = text[start..].find(|it| !is_letter(it))?;
            (name > 0).then_some(Coloured {
                range: start..start + name,
                kind: "function".to_string(),
            })
        });
        ready(names.collect())
    }
}
