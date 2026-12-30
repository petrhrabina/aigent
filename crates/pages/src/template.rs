//! A template: a file in MDX read to a tree, whose text is still Markdown.
//!
//! MDX is read by the crate `markdown`, the parser of the kit. The components are found in its tree and
//! only the text between them goes to the kit, as a piece of the source: the kit would draw a component
//! by a plugin that gets neither its data nor what is inside of it.

use std::{cell::RefCell, collections::BTreeSet, ops::Range};

use domain::PageProblem;
use markdown::{
    Constructs, MdxSignal, ParseOptions,
    mdast::{AttributeContent, Node as Mdast},
    message::{Message, Place},
    to_mdast,
    unist::Position,
};

use crate::{
    component::{Component, is_comment, no_script},
    front_matter::{self, FrontMatter},
};

/// A template, also one with mistakes: they are shown at their places in the page.
#[derive(Clone, Debug, PartialEq)]
pub struct Template {
    /// The name of its file, when it does not say another.
    pub title: String,
    /// The name of an icon.
    pub icon: Option<String>,
    /// Its place among the others, from the lowest. One without it comes after them.
    pub order: Option<i64>,
    pub(crate) nodes: Vec<Node>,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Node {
    /// One block of Markdown.
    Text(Vec<Part>),
    Section {
        /// The name by which others point to it.
        id: Option<String>,
        title: String,
        nodes: Vec<Node>,
    },
    Details {
        title: String,
        is_open: bool,
        nodes: Vec<Node>,
    },
    Table(Query),
    List {
        query: Query,
        is_ordered: bool,
    },
    Problem(PageProblem),
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Part {
    Markdown(String),
    Value(Query),
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Query {
    pub(crate) sql: String,
    /// That of its component.
    pub(crate) line: usize,
}

impl Template {
    /// Reads the text of a template from the file `<name>.mdx`.
    pub fn parse(name: &str, source: &str) -> Self {
        let source = source.strip_prefix('\u{feff}').unwrap_or(source);
        let (tree, failure) = match to_mdast(source, &options()) {
            Ok(tree) => (tree, None),
            Err(message) => (only_head(source), Some(syntax(&message))),
        };
        let blocks = tree.children().map_or(&[][..], Vec::as_slice);
        let mut nodes = Vec::new();
        let head = match blocks.first() {
            Some(Mdast::Yaml(yaml)) => front_matter::read(yaml),
            _ => Ok(FrontMatter::default()),
        };
        let head = head.unwrap_or_else(|problem| {
            nodes.push(Node::Problem(problem));
            FrontMatter::default()
        });
        match failure {
            Some(problem) => nodes.push(Node::Problem(problem)),
            None => Reader {
                source,
                ids: RefCell::default(),
            }
            .blocks(blocks, &mut nodes),
        }
        Self {
            title: head.title.unwrap_or_else(|| name.to_string()),
            icon: head.icon,
            order: head.order,
            nodes,
        }
    }

    /// The page with nothing but the section `id`, whose queries are then the only ones that are asked.
    /// `None` when there is no such section.
    #[must_use]
    pub fn section(&self, id: &str) -> Option<Self> {
        Some(Self {
            nodes: vec![find_section(&self.nodes, id)?.clone()],
            ..self.clone()
        })
    }
}

fn find_section<'a>(nodes: &'a [Node], id: &str) -> Option<&'a Node> {
    nodes.iter().find_map(|node| match node {
        Node::Section { id: Some(own), .. } if own == id => Some(node),
        Node::Section { nodes, .. } | Node::Details { nodes, .. } => {
            find_section(nodes, id)
        }
        _ => None,
    })
}

fn options() -> ParseOptions {
    ParseOptions {
        constructs: Constructs {
            frontmatter: true,
            // As in MDX: indented text is what is inside of a component, and `<` begins one.
            autolink: false,
            code_indented: false,
            html_flow: false,
            html_text: false,
            mdx_esm: true,
            mdx_expression_flow: true,
            mdx_expression_text: true,
            mdx_jsx_flow: true,
            mdx_jsx_text: true,
            // A bracket in a formula is no script.
            math_flow: true,
            math_text: true,
            ..Constructs::gfm()
        },
        // Whatever it is, it is only told that it cannot be there.
        mdx_esm_parse: Some(Box::new(|_| MdxSignal::Ok)),
        // Two prices in a line would take the component between them for a formula.
        math_text_single_dollar: false,
        ..ParseOptions::gfm()
    }
}

/// The tree of a source that is no MDX, for what the template says about itself.
fn only_head(source: &str) -> Mdast {
    let options = ParseOptions {
        constructs: Constructs {
            frontmatter: true,
            ..Constructs::default()
        },
        ..ParseOptions::default()
    };
    to_mdast(source, &options).expect("Markdown without MDX has no errors")
}

fn syntax(message: &Message) -> PageProblem {
    let line = match message.place.as_deref() {
        Some(Place::Position(position)) => position.start.line,
        Some(Place::Point(point)) => point.line,
        None => 1,
    };
    PageProblem {
        line,
        message: message.reason.clone(),
        query: None,
    }
}

struct Reader<'a> {
    source: &'a str,
    /// Those of the sections so far.
    ids: RefCell<BTreeSet<String>>,
}

/// An element of MDX, one between blocks or one in a text.
struct Element<'a> {
    name: Option<&'a str>,
    attributes: &'a [AttributeContent],
    children: &'a [Mdast],
    position: Option<&'a Position>,
    is_in_text: bool,
}

fn element(node: &Mdast) -> Option<Element<'_>> {
    match node {
        Mdast::MdxJsxFlowElement(it) => Some(Element {
            name: it.name.as_deref(),
            attributes: &it.attributes,
            children: &it.children,
            position: it.position.as_ref(),
            is_in_text: false,
        }),
        Mdast::MdxJsxTextElement(it) => Some(Element {
            name: it.name.as_deref(),
            attributes: &it.attributes,
            children: &it.children,
            position: it.position.as_ref(),
            is_in_text: true,
        }),
        _ => None,
    }
}

/// The component that is a block by itself, unlike a value in a text.
fn block_component(node: &Mdast) -> Option<(Component, Element<'_>)> {
    let element = element(node)?;
    let component = Component::find(element.name).ok()?;
    (component != Component::Value).then_some((component, element))
}

fn line(position: Option<&Position>) -> usize {
    position.map_or(1, |it| it.start.line)
}

fn range(position: Option<&Position>) -> Range<usize> {
    position.map_or(0..0, |it| it.start.offset..it.end.offset)
}

/// What takes the place of a piece of the source.
struct Hole {
    range: Range<usize>,
    value: Option<Query>,
}

impl Reader<'_> {
    fn blocks(&self, blocks: &[Mdast], nodes: &mut Vec<Node>) {
        for block in blocks {
            match block {
                Mdast::Yaml(_) => {}
                Mdast::Paragraph(paragraph) => {
                    let position = range(paragraph.position.as_ref());
                    self.line_of_text(&paragraph.children, position, nodes);
                }
                _ => self.component_or_text(block, nodes),
            }
        }
    }

    /// Components can also be on one line, `<Section title="A">text</Section>`, and then they are in a
    /// text by MDX. `place` is that of the whole text.
    fn line_of_text(
        &self,
        parts: &[Mdast],
        place: Range<usize>,
        nodes: &mut Vec<Node>,
    ) {
        let is_space =
            |it: &Mdast| matches!(it, Mdast::Text(it) if it.value.trim().is_empty());
        let has_component = parts.iter().any(|it| block_component(it).is_some());
        let is_alone = parts.iter().all(|it| is_space(it) || element(it).is_some());
        if !(has_component && is_alone) {
            return self.text(parts, place, nodes);
        }
        for part in parts.iter().filter(|it| !is_space(it)) {
            self.component_or_text(part, nodes);
        }
    }

    fn component_or_text(&self, node: &Mdast, nodes: &mut Vec<Node>) {
        match block_component(node) {
            Some((component, element)) => self.component(component, &element, nodes),
            None => {
                self.text(std::slice::from_ref(node), range(node.position()), nodes);
            }
        }
    }

    fn component(
        &self,
        component: Component,
        element: &Element<'_>,
        nodes: &mut Vec<Node>,
    ) {
        let line = line(element.position);
        let (attributes, problems) = component.attributes(element.attributes);
        let is_right = problems.is_empty();
        nodes.extend(problems.into_iter().map(|it| problem(line, it)));

        let mut inside = Vec::new();
        if !component.has_children() {
            if !element.children.is_empty() {
                nodes.push(problem(line, has_nothing_inside(component)));
            }
        } else if element.is_in_text {
            let first = range(element.children.first().and_then(Mdast::position));
            let last = range(element.children.last().and_then(Mdast::position));
            let place = first.start..last.end;
            self.line_of_text(element.children, place, &mut inside);
        } else {
            self.blocks(element.children, &mut inside);
        }

        let query = || attributes.query().map(|sql| Query { sql, line });
        let title = attributes.title();
        let id = attributes.id();
        if let Some(id) = &id
            && !self.ids.borrow_mut().insert(id.clone())
        {
            nodes.push(problem(line, format!("there are more sections {id}")));
        }
        let read = match component {
            Component::Section => title.map(|title| Node::Section {
                id,
                title,
                nodes: std::mem::take(&mut inside),
            }),
            Component::Details => title.map(|title| Node::Details {
                title,
                is_open: attributes.has("open"),
                nodes: std::mem::take(&mut inside),
            }),
            Component::Table => query().map(Node::Table),
            Component::List => query().map(|query| Node::List {
                query,
                is_ordered: attributes.has("ordered"),
            }),
            // It is a part of a text, see `value`.
            Component::Value => None,
        };
        match read {
            Some(node) if is_right || component.has_children() => nodes.push(node),
            // Without a title, what is inside is shown all the same.
            _ => nodes.append(&mut inside),
        }
    }

    /// Text with values in it. `place` is where it is in the source.
    fn text(&self, parts: &[Mdast], place: Range<usize>, nodes: &mut Vec<Node>) {
        let mut holes = Vec::new();
        let mut problems = Vec::new();
        for part in parts {
            holes_in(part, &mut holes, &mut problems);
        }

        // The spaces before its first line are those of the component it is in.
        let start = self.source[..place.start]
            .rfind('\n')
            .map_or(0, |it| it + 1);
        let line = &self.source[start..place.end];
        let indent =
            &line[..line.len() - line.trim_start_matches([' ', '\t']).len()];
        let mut written = Vec::new();
        let mut at = place.start;
        for hole in holes {
            written.push(Part::Markdown(without(
                indent,
                &self.source[at..hole.range.start],
            )));
            written.extend(hole.value.map(Part::Value));
            at = hole.range.end;
        }
        written.push(Part::Markdown(without(indent, &self.source[at..place.end])));
        if let Some(Part::Markdown(first)) = written.first_mut() {
            *first = first.trim_start().to_string();
        }
        if let Some(Part::Markdown(last)) = written.last_mut() {
            last.truncate(last.trim_end().len());
        }
        written.retain(|it| !matches!(it, Part::Markdown(it) if it.is_empty()));

        let is_empty = written
            .iter()
            .all(|it| matches!(it, Part::Markdown(it) if it.trim().is_empty()));
        if !is_empty {
            nodes.push(Node::Text(written));
        }
        nodes.extend(problems.into_iter().map(Node::Problem));
    }
}

/// `text` whose lines, but the first, do not begin with `indent`.
fn without(indent: &str, text: &str) -> String {
    let mut lines = text.split('\n');
    let mut written = lines.next().unwrap_or_default().to_string();
    for line in lines {
        let common = line
            .bytes()
            .zip(indent.bytes())
            .take_while(|(line, indent)| line == indent)
            .count();
        written.push('\n');
        written.push_str(&line[common..]);
    }
    written
}

/// Finds what is not Markdown in a text, in the order in which it is there.
fn holes_in(node: &Mdast, holes: &mut Vec<Hole>, problems: &mut Vec<PageProblem>) {
    let mut hole = |position: Option<&Position>, value| {
        holes.push(Hole {
            range: range(position),
            value,
        });
        line(position)
    };
    match node {
        Mdast::MdxTextExpression(it) => {
            let line = hole(it.position.as_ref(), None);
            if !is_comment(&it.value) {
                problems.push(found(line, no_script(&it.value)));
            }
        }
        Mdast::MdxFlowExpression(it) => {
            let line = hole(it.position.as_ref(), None);
            if !is_comment(&it.value) {
                problems.push(found(line, no_script(&it.value)));
            }
        }
        Mdast::MdxjsEsm(it) => {
            let line = hole(it.position.as_ref(), None);
            problems.push(found(
                line,
                "a template has no JavaScript, so a line cannot begin with import or export"
                    .to_string(),
            ));
        }
        _ => match element(node) {
            Some(element) => {
                let line = line(element.position);
                let (value, wrong) = value(&element, line);
                hole(element.position, value);
                problems.extend(wrong.into_iter().map(|it| found(line, it)));
            }
            None => {
                for child in node.children().into_iter().flatten() {
                    holes_in(child, holes, problems);
                }
            }
        },
    }
}

/// The query of a value in a text, or why the element is none.
fn value(element: &Element<'_>, line: usize) -> (Option<Query>, Vec<String>) {
    let component = match Component::find(element.name) {
        Ok(component) => component,
        Err(message) => return (None, vec![message]),
    };
    if component != Component::Value {
        let name = component.name();
        return (
            None,
            vec![format!(
                "<{name}> is a block, it cannot be in a text, a list or a table. Put it between empty \
                 lines"
            )],
        );
    }
    let (attributes, mut problems) = component.attributes(element.attributes);
    if !element.children.is_empty() {
        problems.push(has_nothing_inside(component));
    }
    let query = attributes.query().filter(|_| problems.is_empty());
    (query.map(|sql| Query { sql, line }), problems)
}

fn has_nothing_inside(component: Component) -> String {
    let name = component.name();
    format!("<{name}> has nothing inside, it is written as <{name} … />")
}

fn found(line: usize, message: String) -> PageProblem {
    PageProblem {
        line,
        message,
        query: None,
    }
}

fn problem(line: usize, message: String) -> Node {
    Node::Problem(found(line, message))
}
