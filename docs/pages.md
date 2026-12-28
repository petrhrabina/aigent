# Pages

A project can have pages: MDX files in `assets/docs`, which the [bridge](bridge-protocol.md) runs and
sends as blocks. Aigent shows them in a tab, live: when a source or a module it imports is saved, the
page changes. The program and its settings are described with the bridge.

The route of a page is the path of its source: `assets/docs/server/storage.mdx` is
`/server/storage`. One source can make many pages: `assets/docs/tasks/[key].mdx`.

## Opening a page

- The command "Open Page" (`open_page`) lists all pages. They are found by title, route and
  description. The page gets a tab of its own.
- The panel "Pages" (`toggle_pages_focus`, `toggle_pages_visual`), next to the File Explorer, has the
  tree of routes. A click shows the page in the page tab in front, if there is one; with Cmd (Ctrl) it
  gets a tab of its own. A route whose pages are made from a template starts folded. The panel asks for
  the list, which starts the bridge, when it shows for the first time. Its button is hidden without a
  bridge and when the bridge offers no pages.
- In an editor with the source of a page, the preview button and the commands of the
  [Markdown preview](markdown-preview.md) open the page instead of a preview of the MDX text. A
  template has no page of its own and keeps the preview of its text, and so does every source without
  a bridge.
- A page that has a tab is brought to the front, not opened again.

Links, back and forward work [as in any preview](markdown-preview.md#finding-the-way). A link can be a
route (`/server#ports`), the path of another source, the file made for agents, or a file of the
project, also from its root. A route that does not exist is asked for, and the tab says so.

## In the tab

- The bar has back, forward, the title and the route, the switch between what people read and what
  agents get (the tab keeps it for the pages its links lead to), a button to load the page again, and one that opens the source in an editor beside it.
- The page starts with its title and description. The rest of the front matter is a table folded
  under "Metadata"; for agents all of it is a table above the title, as in the file made for them.
- When the page changes, only the blocks that differ are built again and the place stays: the block at
  the top of the view is still there when what is above it has another height. At its start the page
  stays at the start.
- A page with problems lists them. A click on one opens the source at its line. When the page could not
  be built at all, the last version that could stays under them.
- When the bridge cannot be started, refuses or has ended, the tab says why and what to do.
- An action asks its question first, sends its request and is busy until the answer. An error is shown
  under the button. Only methods of `workflow/` and `docs/` are sent: a page is content and must not
  reach the agent.

Icons are names of Lucide or Tabler in the front matter. `workbench::pages::icon` picks the nearest
icon Aigent has, by the first word of the name, and the one of a file for the others.

## How it is wired

| Piece | Job |
| --- | --- |
| `workbench::pages` | `PagesData`: the list, the titles and the requests of the service `docs`. One per window tab, in its main split. |
| `pages::blocks` | The document of a page: the blocks of the protocol as `markdown::PageBlock`. |
| `pages::link`, `pages::tree`, `pages::icon` | Where a link leads, the tree of routes, the icons. |
| `workbench::page_view` | The view of a page: asks for it, shows it and what went wrong. |
| `workbench::preview_bar` | The bar above it. |
| `panel::pages_view` | The panel. |

A page is asked for again when `docs/changed` names its route, when the audience or the settings of
the bridge change, and on request. An answer to an earlier question is dropped. What a tab has shown
is kept until it closes, so that going back shows it at once.

## Tests

- `cargo test -p workbench --lib page`: the parts without views.
- `task test:ui -- pages_`: the pages in the headless app, over the fake bridge
  (`crates/lapce/tests/app/pages.rs`).
- Against the real bridge, which only makes pages and starts no agent:
  `PAGES_PROJECT=~/builders cargo test -p workbench --lib -- --ignored --nocapture real_bridge`.
  It asks for every page for both audiences and fails for a block Aigent does not know. With
  `PAGES_EDIT=/route` it measures the time from saving a source to the new document instead; that writes
  files, so give it a copy of the project.

## What is not there

- The page does not scroll with the editor of its source: blocks do not say their lines.
- The change shows when the source is saved, not while it is typed.
- The panel has no keys of its own and no search; "Open Page" has.
- A search in a page.
- A page that changed while the bridge did not run is loaded again only on request.
