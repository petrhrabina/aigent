// Before a tool makes a worktree: refuses it when there are as many as there may be. Those of
// merged pull requests are removed first, so only unfinished work counts.
//
// `git worktree add` is denied in .claude/settings.json, so no worktree is made past this.
import { $ } from "bun";

const LIMIT = 2;

const { tool_name, tool_input } = await Bun.stdin.json();
const makesWorktree =
  tool_name === "EnterWorktree"
    ? !tool_input.path // With a path it enters one that exists.
    : tool_input.isolation === "worktree";
if (!makesWorktree) process.exit(0);

// The first one is the main folder.
const worktrees = async () =>
  (await $`git worktree list --porcelain`.text())
    .split("\n")
    .filter((line) => line.startsWith("worktree "))
    .map((line) => line.slice("worktree ".length));

const [main] = await worktrees();
await $`sh .github/scripts/prune-merged.sh`.cwd(main).nothrow().quiet();
const [, ...open] = await worktrees();
if (open.length < LIMIT) process.exit(0);

console.log(
  JSON.stringify({
    hookSpecificOutput: {
      hookEventName: "PreToolUse",
      permissionDecision: "deny",
      permissionDecisionReason:
        `There may be ${LIMIT} worktrees at once and there are ${open.length}, none of them merged:\n` +
        `${open.join("\n")}\n` +
        "Work in one of them, or ask the user which one may go. Do not remove one on your own.",
    },
  }),
);
