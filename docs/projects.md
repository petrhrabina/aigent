# The Projects panel

The section Projects is over the file explorer. It lists the projects the user works on, and under
each the threads of its agents, so an agent that waits or is done is seen from any project. The file
explorer below it shows the files of the project of the window tab.

## Projects and window tabs

A project is a folder.

- **One that runs has a window tab.** Its files, terminals, proxy, bridge and agents live in the tab
  and go on while another one is shown. A click on a project shows its tab, or makes one. When its tab
  is in another window, that window comes to the front.
- **The others are only names in the list.** They cost nothing: no proxy, no bridge, no watcher.
- **After a restart only the project that was shown runs.** The others are in the list and start,
  with the files they had open, when they are shown.
- Open Folder, a recent workspace and a folder given on the command line do the same as a click on a
  project. They take the place of a tab without a folder, never that of a project.
- Closing a tab ends the project, and it stays in the list. Remove takes it off the list too. Both ask
  only when an agent works or waits there. Files and threads are never deleted.

The list begins with the recent workspaces that are still there, folded. A project whose folder is not
there is dim and says so. The folders are looked for at the start, by Refresh and by a click.

## Threads

The five newest threads of a project are shown, and any that needs the user. Show More shows more.
The state of a project is that of the thread that needs the user most:

| State | Sign | Window tab |
| --- | --- | --- |
| Failed | A red cross | A red line and tint |
| Waiting for the user | A yellow question mark | A yellow line and tint |
| Working | A circle that turns | The same circle before the name |
| Ended while the user did not look | A green dot, the title is bold | A green line and tint |

A thread is seen when it is shown in the active tab of a window that has the focus. Which ones are
unseen is stored (see [agent-panel.md](agent-panel.md)).

- A click opens the thread in the agent's column, in the tab of its project. This only reads its
  history; Claude is started by the next message. The button + starts a new thread.
- The context menu of a thread renames and archives it. That of a project moves, closes and removes
  it, and copies its path. A project is moved by dragging too.
- The filter shows the threads whose title it is in, and all of a project whose name it is in. It looks
  into folded projects, but only through the threads that were listed.
- Refresh lists everything anew, which shows threads that were started in a terminal.

## Keys

"Projects: Focus" gives the keys to the list.

| Key | What it does |
| --- | --- |
| Up, Down, Home, End | Go through the rows |
| Left, Right | Fold and unfold the project |
| Enter | Shows the project or opens the thread |
| Alt+Up, Alt+Down | Move the project |
| F2 | Renames the thread |
| Delete | Archives the thread, or takes the project off the list |
| Shift+F10, Menu | The context menu |

In the filter, Down goes to the list, Enter opens the first thread and Escape empties it.

## The title bar

`+10 -23` are the lines that the uncommitted changes of the project add and remove, new files
included. A click shows Source Control. A file that was only moved counts for nothing. Files over
4 MB, and more than 2000 changed files, are not counted.

## How it works

| Piece | Where | Job |
| --- | --- | --- |
| `ProjectsData` | `workbench::projects` | The list, which projects run and in which window, whose bridge lists the threads. One for the application. |
| `rows` | `workbench::projects::rows` | Which rows are shown, without views. |
| The section | `workbench::projects::view` | `ProjectsPanel` is the part of a window tab: the selected row and the focus. |
| `Threads` | `agent_ui` | The threads of all projects. All panels share one (`AgentPanelOptions::threads`). |
| `WindowCommand::ShowProject` | `lapce::window` | Shows a project with its last, a new or a stored thread (`ShowThread`). |
| `LineCounts` | `rpc`, counted in `proxy` | Come with `DiffInfo`, or alone as `DiffLines` when only they have changed. |

- **One bridge lists the threads of all projects**, one project after another: one that runs, or that
  of the window tab when none does yet. This starts the bridge, but no agent, and not while the
  section is folded or hidden.
- **What an agent does is known only by the bridge it runs in.** What it told goes before what another
  bridge lists.
- **Nothing is polled.** The threads are listed once, when the section is shown first, and by Refresh.
  After that the bridges tell what changes.
- An agent that speaks the Agent Client Protocol knows only its own threads. With one, only projects
  that run have threads here.
- The list, its order, what is folded and the height of the section are in the file `projects` of the
  database, for all windows.

## What it does not do

- **No notification of the system.** Aigent has no way to send one yet.
- **The profile of a new thread is not chosen here**, only in the agent's column.
- **Threads started in a terminal** are not seen until Refresh.

## Tests

- `cargo test -p workbench projects`: the rows, the order and the height.
- `cargo test -p lapce --features test-support --test app -- projects_`: the panel over the fake bridge.
