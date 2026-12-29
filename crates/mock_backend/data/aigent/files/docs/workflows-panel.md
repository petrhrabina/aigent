# The Workflows panel

The panel starts, watches and stops the workflows of the project
[builders](https://github.com/petrhrabina/builders): runs of agents over a task of the board and its
merge request. The runs live in the server of Builders and go on when Aigent is closed. Aigent talks
to that server through the bridge, see [bridge-protocol.md](bridge-protocol.md), service `workflow`.

## How the pieces connect

| Piece | Crate | Job |
| --- | --- | --- |
| The state and the requests | `workflow_ui` (`model.rs`, `model/`) | `Workflows`: tasks, runs, steps, drafts, and what came of each action. Has no views and reaches the bridge through the trait `Host`. |
| The editors of the panel | `workflow_ui` (`panel.rs`) | `WorkflowsPanel`: the filter and the text of a draft. It takes the keys while the panel has the focus. |
| The views | `workflow_ui` (`view.rs`, `view/`) | The header, tasks, runs, the choice of what to start, drafts. |
| The panel in the window tab | `workbench` (`workflows.rs`) | Implements `Host` over `BridgeData`, hands over the notifications, opens pages. |
| The process | `proxy`, `bridge` | One bridge per window tab, started by the first request. |

## Showing it

The panel is on the right side and hidden by default. Its button is in the switcher of the right
panels, and these commands are in the palette:

| Command | What it does |
| --- | --- |
| Toggle Workflows Focus | Shows the panel and focuses the filter, or hides it when it has the focus. |
| Toggle Workflows Visual | Shows or hides the panel. |

Showing it for the first time starts the bridge. The button is there when the settings name a bridge
(`[bridge]`), and goes away once the bridge has said that it has no workflows for this project. They
are offered in the folder of Builders and in the repository its workflows work on. The bridge knows
that repository only when the server runs at the time the bridge starts.

## What it shows

- **Current, Backlog, Archive:** the tasks of that view of the board under their states, with the
  preparation, the merge request and the last run of each workflow that is not archived. The arrow
  opens the actions and the runs of a task.
- **History:** the runs of all tasks, archived ones too, 30 at a time.
- **Running now:** above any list, each run that goes on with its steps. Their state, time, cost and
  error change as the bridge tells them. The time is counted each second while the panel is shown.
- The filter takes tasks with all the words in the key, title or state. In the history it takes the
  key, the workflow and the title, among the runs that have been read.
- Tab goes from the filter through all buttons of the panel and back, Enter or Space presses the one it
  is at. In a question Escape is Cancel.
- A click on the name of a task or of a run opens its page in the centre, see [pages.md](pages.md). A
  project without pages of its own, such as the repository the workflows work on, cannot show it: the
  click says so at the task or run.

## What it does

| Action | Asks first | Note |
| --- | --- | --- |
| Sync | no | Reads the tasks and merge requests anew |
| Prepare | no | Checks out the merge request, which some workflows need |
| Start | yes, it costs money | The workflow, and for all its agents the model and the effort. *Default* leaves both to the workflow |
| Stop | yes | Says "Stopping" until the run has really ended |
| Archive a run | no | It stays in the history and lets a new one start |
| Archive a task | yes | It cannot be taken back |
| Approve, edit a draft | no | *Agent's Text* brings back what the agent wrote |
| Send to GitLab | yes, with the number of drafts | The number goes with the request. When the approved drafts have changed, nothing is sent |

An error is shown where the action was, until the next action there. One run goes at a time and a task
has one run of each workflow until it is archived, so a start can be refused; the form then says so
and keeps the choice. Drafts are offered for each run that is done, and only some workflows write
them. There is one editor of drafts: another draft can be edited, and drafts sent, after the text is
saved or discarded.

## When something does not run

- **The server of Builders does not answer.** The bridge tells it (`workflow/connection`). A notice
  says what to run (`task start`, or `task restart` for an older version), what was read stays, and
  actions fail where they are. The bridge tries to connect again by itself, and then everything that
  is shown is read again.
- **The bridge has ended or cannot be started.** The panel says why and has a button to try again.

## Tests

- `cargo test -p workflow_ui`: the model over a host that answers when the test says so.
- `cargo test -p lapce --features test-support --test app -- workflows_`: the panel in the headless
  app. The fake bridge has a small world of runs and drafts (`bridge::fake_workflow`, argument
  `--workflow FOLDER`): the test appends notifications to a file, reads the requests from another and
  can write the answers to a third.
  Nothing is sent outside.
