import type { Exec, Hook, HookInput } from '@claude-hooks/hook';
import { defineHook, deny, toolInputText } from '@claude-hooks/hook';

/**
 * How many worktrees there may be at once, next to the main folder.
 */
export const LIMIT = 2;

/**
 * The worktrees with work that is not merged, without the main folder. Those of merged branches are removed first, so only unfinished work counts.
 */
export const openWorktrees = async (exec: Exec, cwd: string): Promise<readonly string[]> => {
  const list = async (): Promise<readonly string[]> => {
    const { out } = await exec(['git', 'worktree', 'list', '--porcelain'], { cwd });

    return out
      .split('\n')
      .filter((line) => line.startsWith('worktree '))
      .map((line) => line.slice('worktree '.length));
  };

  const [main] = await list();

  if (main !== undefined) {
    await exec(['sh', '.githooks/scripts/prune-merged.sh'], { cwd: main });
  }

  const all = await list();

  return all.slice(1);
};

/**
 * The text for the one who wants another worktree when there are `LIMIT` of them.
 */
export const limitReason = (open: readonly string[]): string =>
  [
    `There may be ${String(LIMIT)} worktrees at once and there are ${String(open.length)}, none of them merged:`,
    ...open,
    'Work in one of them, or ask the user which one may go. Do not remove one on your own.',
  ].join('\n');

/**
 * The hook for the worktrees that Claude Code makes, by `EnterWorktree` or for an agent.
 *
 * Before one is made it refuses it when there are `LIMIT` already. After one is made, and when an agent starts, it gives the worktree the build of the main folder, the git hooks of its own branch and the packages of these hooks: Claude Code makes a worktree without the hooks of git and points `core.hooksPath` at the main folder.
 */
export const createWorktreeHook = ({ exec }: { readonly exec: Exec }): Hook => {
  const isMaking = (input: HookInput): boolean =>
    input.tool_name === 'EnterWorktree' ? toolInputText(input, 'path') === undefined : toolInputText(input, 'isolation') === 'worktree';

  const prepare = async (cwd: string): Promise<undefined> => {
    await exec(['sh', '.githooks/scripts/clone-build.sh'], { cwd });
    await exec(['git', 'config', 'core.hooksPath', '.githooks'], { cwd });
    await exec(['bun', 'install', '--cwd=sidecar/hooks', '--production', '--frozen-lockfile'], { cwd });
  };

  return defineHook({
    PreToolUse: { 'EnterWorktree|Agent': { timeout: 60 } },
    PostToolUse: { EnterWorktree: { timeout: 300 } },
    SubagentStart: { timeout: 300 },
    command: async (input) => {
      const cwd = input.cwd ?? '.';

      if (input.hook_event_name !== 'PreToolUse') {
        return prepare(cwd);
      }

      const open = isMaking(input) ? await openWorktrees(exec, cwd) : [];

      return open.length < LIMIT ? undefined : deny(limitReason(open));
    },
  });
};
