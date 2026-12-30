# Markdown preview

A Markdown document can be shown rendered in an editor tab, beside or in place of its source.
The same views render the hover popup and the README of a plugin page. Pages of a project, which
the bridge makes of MDX sources, have the same tab: see [pages.md](pages.md).

## Commands

| Command | Id | What it does |
| --- | --- | --- |
| Open Markdown Preview | `open_markdown_preview` | Opens the preview as a tab of the active editor's group, in front. |
| Open Markdown Preview to the Side | `open_markdown_preview_to_the_side` | Opens the preview in the group after the active one, or in a new split to the right; the focus stays in the source. |
| Toggle Markdown Preview | `toggle_markdown_preview` | Does what the button described below does. |

None has a default key binding. They act on the active editor when it shows a Markdown
document: a file whose extension is `md`, `markdown` or `mdx`, or any file or untitled document
whose language is Markdown. For another document they do nothing and log one line at DEBUG. A
document has one preview: asking again brings the one it has to the front and focuses it.

`extra/markdown-example.md` has all of CommonMark, the extensions and the HTML the preview knows, to
see by eye how it renders them.

## The button and the setting

A tab group with a Markdown document or a preview in front has a button for the preview in its
header, next to those that split and close the group. In a document it shows the preview beside it,
or closes the one that shows. In a preview it closes it and goes back to the document, which is
opened if it has no editor.

With `show-markdown-preview = true` in `[editor]` (off by default) the preview shows on its own:

- One preview goes from document to document with the active editor. Previews opened with the
  commands stay as they are.
- It closes when its document has no editor any more.
- A preview the user closes does not come back on its own until the document is closed and opened
  again, or its preview is asked for with the button or a command.

## Finding the way

A preview tab works as one of a browser.

- A link to another Markdown document, and one to a page, shows it in the same tab. A link to an
  anchor scrolls. With Cmd held (Ctrl elsewhere than on macOS) it opens in a tab of its own. Links in
  pictures do not tell the key.
- Back and forward are the buttons above the document, Cmd+[ and Cmd+] (Alt+Left and Alt+Right
  elsewhere), the commands `jump_location_backward` and `jump_location_forward`, and the buttons of
  the mouse. They return to where the document was scrolled. With nowhere to go in the tab the
  commands go through the places in the editors, as anywhere else.
- A document has the bar with the buttons once a link was followed.
- The keymap condition `markdown_preview_focus` holds while a preview or a page is the active tab.
- After a restart a tab shows what it showed last, without its history.

## How it is wired

- `app_types::markdown_preview::MarkdownPreviewSource` names the document: `File(path)`,
  `Scratch(name)` or `Page(route)`. The tab is `EditorTabChild::MarkdownPreview(id)`; what it shows
  is in `workbench::preview_state`, with its history (`preview_history`). It is stored in a session
  as `EditorTabChildInfo::MarkdownPreview(source)` and restored like any other tab. A session
  stored before the preview existed has no such entry and restores as before.
- `workbench::markdown_preview`:
  - `MainSplitData::open_markdown_preview(to_the_side)` is what the commands run. It adds the
    tab itself and does not go through `get_editor_tab_child`, so a preview never takes the
    place of an unconfirmed tab.
  - `workbench::preview_toggle` (with its signals in `preview_state`) has the button's and the setting's part: `toggle_markdown_preview`,
    and `follow_with_preview`, an effect on the active editor that changes the tabs from a timer,
    after what changed the active editor is done.
  - `markdown_preview_view` builds the tab's view. It takes the document from the main split
    (`get_doc` for a file, which reads it if no editor has it; `scratch_docs` for an untitled
    one) and keeps it, so the preview goes on when the source's editors close.
  - `workbench::preview_navigation` follows links, steps in the history and opens pages.
    `workbench::pages::link` says where a link leads.
  - The text is parsed at once when the tab opens and when the file has been read, and
    `REPARSE_DEBOUNCE` (120 ms, a `floem::Timer`) after an edit. `markdown_view` keeps the views
    of the blocks that did not change.
  - Scrolling: the preview follows the first visible line of the editor that shows the document
    in front of its group (the active one first) with `MarkdownScroll::scroll_to_line`; when the
    user scrolls the preview, `MarkdownScroll::user_scrolled_line` scrolls that editor. For
    250 ms after the preview scrolled the editor, the editor's scrolling is not sent back.
- `workbench::markdown_host` is what all Markdown views of the application share:
  - `markdown_theme` / `hover_theme` make a `MarkdownTheme` from the configuration: the
    editor's background, foreground, dim, link and selection colours, `lapce.border`,
    `markdown.blockquote`, `lapce.error` and `lapce.warn`, `source_control.added` and
    `terminal.magenta` for alerts; prose in the UI font and size, code in the editor's font and
    size. The preview paints the editor background itself.
  - `markdown_callbacks`: links (`resolve_link`), code highlighting with the tree-sitter
    grammars and the theme's syntax colours (`highlight_code`), images, and the system clipboard.
- Links: `http`, `https` and `mailto` go to `InternalCommand::OpenWebUri`, as other web links
  do. A file link is resolved in the folder of the document. One to a Markdown file shows its
  preview in the tab, any other is opened in an editor with `InternalCommand::JumpToLocation`;
  `#L10`, `#L10-L20` and `#L10C4` go to the line, another fragment to the heading with that anchor.
  In the hover popup and the plugin page a link to a Markdown file opens its source. Links to anchors of the same document are followed by the
  view. Other schemes are not opened.
- Bare addresses (`https://…`, `http://…`, `www.…`, `me@example.com`) are links by the rules of the
  autolink extension of GFM, in documents, pages, hovers and the messages of the agent. `autolink` in
  `markdown` makes them of the text after parsing, so code, links and math have none. Punctuation at
  the end and a bracket without its other half are not part of the address. Unlike in GFM, closing
  typographic quotes are left out too, `www.rs`, `icon@2x.png` and `git@host.example:project` are no
  addresses, and neither are `ftp://` and `xmpp:`, which the preview does not open.
- Images: a path is resolved in the folder of the document. An `http` or `https` image is
  downloaded on a thread of its own through `proxy::get_url`, the application's HTTP client, and
  shown when it has arrived; a failure is logged by `log_network_error` (DEBUG when Aigent runs
  offline, WARN otherwise) and the alternative text stays.
- The hover popup (`app.rs`) and the plugin page (`workbench::plugin`) use `markdown_snippet`.
  `app_types::hover::hover_markdown` turns a language server's answer into Markdown source:
  plain text is escaped, a piece of code becomes a fenced block.

## Code blocks

After the language of a fenced block can be, in any order:

- `[src/main.ts]`: the name of the file the code is from, shown above it. A backslash escapes a
  bracket: `[tasks/[key\].mdx]`. Without a language the extension of the file gives it.
- `{3}`, `{1-5}` or `{1-3,7}`: lines to highlight, counted from 1. Their background reaches over
  the whole block. Lines the code does not have are ignored.

Other words, `{.class}` and `{5-3}` have no meaning, and `[slug]/page.tsx` stays a path. The copy
button copies the code alone. `markdown::CodeBlock` has the parts, read by `code_info`.

A Mermaid diagram has a switch between the picture and its source, and a copy button for the source.

## Front matter

YAML and TOML front matter is a table of the top-level keys and their values. A value over several
lines with a structure of its own is a code block in the table. When a line cannot be read as part
of a list of keys, all of it is shown as its source. `front_matter` in `markdown` reads the common
forms line by line, it is no parser of either language.

## Math

`$..$` and `$$..$$` are typeset by the crate `math` with [RaTeX](https://github.com/erweixin/RaTeX),
a port of KaTeX in Rust (MIT) with the KaTeX fonts (OFL) built in. The result is an SVG with outlines
in the colour of the text.

- A formula in a line of text is drawn over no-break spaces that keep its place (`drawing`), as a
  text layout of floem has no place for a picture. Copied text has the TeX source in it.
- What KaTeX does not know is shown as its source, with the reason in the log at DEBUG.
- Chemistry (`\ce`) is left out of the build.

## HTML

`markdown::parse` turns the HTML in a document into the blocks and inlines Markdown syntax gives, so
it looks the same and Markdown between the tags is rendered:

| Elements | Shown as |
| --- | --- |
| `details`, `summary` | A section that a click on the summary folds and unfolds; `open` starts it unfolded. |
| `div`, `p`, `center`, `section`, … | Their content, with `align="center"` or `"right"` applied. |
| `h1`–`h6`, `ul`, `ol`, `li`, `blockquote`, `pre`, `hr`, `table` | The same as in Markdown. A table cell can hold any blocks and span columns and rows. |
| `b`, `i`, `s`, `u`, `mark`, `small`, `code`, `kbd`, `a`, `br` and their synonyms | Formatted text. `sub` and `sup` are only smaller, not lowered or raised. |
| `img` | A picture; `width` in pixels or percent, `height` in pixels. |
| `script`, `style`, `svg`, comments | Nothing, and neither is what is inside. |
| Other HTML elements | Their content. |

A tag that HTML does not have (`Vec<String>`) stays as text. An `id` or `name` can be the target of a
link. An element without a closing tag ends with the Markdown block it is in.

## Pages made of components

A page can also be given as a tree of blocks with Markdown in their texts, the blocks of
`docs/render` in the bridge protocol. `markdown::page(&[PageBlock])` makes the same `Document` of
it as `markdown::parse` does of source, so `markdown_view_with_scroll` shows it, and headings,
anchors and links work across its blocks. The application shows [pages](pages.md) with it;
`cargo run -p markdown_view --example preview -- --page` shows one alone.

| `PageBlock` | Shown as |
| --- | --- |
| `Markdown` | What the Markdown says. |
| `Table` | A table with a header and a footer; a cell can span columns and have an alignment of its own. |
| `List` | A list whose items can have blocks under their text. |
| `Tree` | Folders and files, with the notes in a column of their own. |
| `Details` | A section that folds, as `<details>`. |
| `Chart` | Bars or lines with an axis, labels and a legend. Pointing at a label writes its values out above the plot. |
| `Action` | A button. |
| `Unknown` | A note with the name of the block. |

- A cell, a summary, a note and the text of an item are a line: `# 1` in one is no heading.
- A value of a chart that is not finite is missing. Bars start at zero. Lines do too, unless the
  values are far from it and close to each other.
- `MarkdownTheme::series` has the colours of eight series, chosen for light and dark surfaces so that
  neighbours differ also for the colour blind. Further series are grey.
- A click on an action calls `MarkdownCallbacks::on_action` with the `Action` and an `ActionReply`.
  The button is busy until the host calls `ActionReply::finish`, whose error is shown under it, or
  drops the reply, as when the user says no to `Action::confirm`. The host asks that question.
- The state of an action outlives a change of the page around it.

## What is not supported

- `style` and `class` attributes, and links inside a `summary`: a click on
  them folds the section. A link to a heading inside a folded section does not unfold it.
- A formula in a line of text that is wider than the view is cut at the edge. One in a block scrolls.
- Key bindings for the commands that open a preview, and a palette that hides them for other documents.
- Following the cursor's line on its own: the preview follows the editor's scrolling.
- The preview of a renamed file keeps rendering it, but its tab keeps the old name, and after a
  restart it looks for the old path.
- An untitled document's preview is restored only together with an editor of that document.
- Relative links and images in a document that has no folder (an untitled one, a hover, a
  plugin's README), and `data:` images.
- A selection across several blocks, as `markdown_view` documents.
- Remote images are not cached between tabs or sessions, and nothing is fetched when Aigent runs
  offline.
