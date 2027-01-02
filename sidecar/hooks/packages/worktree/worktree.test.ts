import { expect, test } from 'bun:test';
import type { Exec, HookInput } from '@claude-hooks/hook';
import { createWorktreeHook, limitReason, openWorktrees } from '#worktree';

const listOf = (...folders: readonly string[]): string => folders.map((folder) => `worktree ${folder}\nHEAD 1\n`).join('\n');

const gitWith = (before: readonly string[], after = before) => {
  const calls: string[] = [];
  let isPruned = false;

  const exec: Exec = (argv, { cwd }) => {
    calls.push(`${cwd}: ${argv.join(' ')}`);
    isPruned ||= argv.includes('.githooks/scripts/prune-merged.sh');

    return Promise.resolve({ code: 0, err: '', out: argv.includes('list') ? listOf(...(isPruned ? after : before)) : '' });
  };

  return { calls, exec };
};

const run = (exec: Exec, input: Partial<HookInput>) =>
  createWorktreeHook({ exec }).run({ hook_event_name: 'PreToolUse', tool_name: 'EnterWorktree', cwd: '/repo/x', tool_input: {}, ...input });

test('the open worktrees are counted after the merged ones are removed, in the main folder', async () => {
  const { calls, exec } = gitWith(['/repo', '/repo/a', '/repo/b'], ['/repo', '/repo/b']);

  expect(await openWorktrees(exec, '/repo/a')).toEqual(['/repo/b']);
  expect(calls).toEqual([
    '/repo/a: git worktree list --porcelain',
    '/repo: sh .githooks/scripts/prune-merged.sh',
    '/repo/a: git worktree list --porcelain',
  ]);
});

test.each([
  ['a new worktree', { tool_input: {} }],
  ['a named worktree', { tool_input: { name: 'x' } }],
  ['an agent in a worktree', { tool_name: 'Agent', tool_input: { isolation: 'worktree' } }],
])('%s is refused when there are two already', async (_name, input) => {
  const { exec } = gitWith(['/repo', '/repo/a', '/repo/b']);

  expect(await run(exec, input)).toEqual({
    hookSpecificOutput: {
      hookEventName: 'PreToolUse',
      permissionDecision: 'deny',
      permissionDecisionReason: limitReason(['/repo/a', '/repo/b']),
    },
  });
});

test('the reason lists the worktrees and says what to do', () => {
  expect(limitReason(['/repo/a', '/repo/b'])).toBe(
    'There may be 2 worktrees at once and there are 2, none of them merged:\n/repo/a\n/repo/b\n' +
      'Work in one of them, or ask the user which one may go. Do not remove one on your own.',
  );
});

test.each([
  ['there is room', ['/repo', '/repo/a'], { tool_input: {} }],
  ['a merged one went', ['/repo', '/repo/b'], { tool_input: {} }],
])('a worktree may be made when %s', async (_name, after, input) => {
  expect(await run(gitWith(['/repo', '/repo/a', '/repo/b'], after).exec, input)).toBeUndefined();
});

test.each([
  ['a worktree that exists is entered', { tool_input: { path: '/repo/a' } }],
  ['an agent works in the same folder', { tool_name: 'Agent', tool_input: { prompt: 'x' } }],
])('nothing is counted when %s', async (_name, input) => {
  const { calls, exec } = gitWith(['/repo', '/repo/a', '/repo/b']);

  expect(await run(exec, input)).toBeUndefined();
  expect(calls).toEqual([]);
});

test.each([
  ['after a worktree is entered', { hook_event_name: 'PostToolUse' }],
  ['when an agent starts', { hook_event_name: 'SubagentStart', tool_name: undefined, agent_type: 'Explore' }],
])('%s the folder gets the build and the hooks of its branch', async (_name, input) => {
  const { calls, exec } = gitWith([]);

  expect(await run(exec, input)).toBeUndefined();
  expect(calls).toEqual([
    '/repo/x: sh .githooks/scripts/clone-build.sh',
    '/repo/x: git config core.hooksPath .githooks',
    '/repo/x: bun install --cwd=sidecar/hooks --production --frozen-lockfile',
  ]);
});
