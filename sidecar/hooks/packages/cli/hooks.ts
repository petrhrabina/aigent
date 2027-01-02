import path from 'node:path';
import { createAskHook } from '@claude-hooks/ask';
import { createCommitHook } from '@claude-hooks/commit';
import { guardHook } from '@claude-hooks/guard';
import type { Exec, Hook } from '@claude-hooks/hook';
import { createPlanHook } from '@claude-hooks/plan';
import { createWorktreeHook } from '@claude-hooks/worktree';

interface HooksOptions {
  readonly exec: Exec;
  readonly isInZed: boolean;
  readonly readText: (file: string) => Promise<string>;
}

/**
 * All hooks of the project, in the order in which the router asks them. The block `hooks` of `.claude/settings.json` is made from their events.
 *
 * `guard` is before `commit`: a command that may not run at all needs no right message.
 */
export const createHooks = ({ exec, isInZed, readText }: HooksOptions): Readonly<Record<string, Hook>> => ({
  ask: createAskHook({ isInZed }),
  plan: createPlanHook({
    draft: async (file, cwd) => {
      const { code, err, out } = await exec(['task', 'draft', `PLAN=${file}`], { cwd });

      return { code, out: code === 0 ? out : `${out}${err}` };
    },
  }),
  guard: guardHook,
  commit: createCommitHook({ readText, resolvePath: (cwd, file) => (path.isAbsolute(file) ? file : path.join(cwd, file)) }),
  worktree: createWorktreeHook({ exec }),
});
