import { afterAll, beforeEach, expect, test } from 'bun:test';
import { chmodSync, existsSync, mkdirSync, mkdtempSync, readFileSync, realpathSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import path from 'node:path';
import { exec, isFile, readText, replaceText } from '@claude-hooks/fs';
import type { FlowOptions } from '#flow';
import { chooseSection, commitSection, publish, startBranch } from '#flow';

const root = realpathSync(mkdtempSync(path.join(tmpdir(), 'aigent-flow-')));
const PLAN =
  '# Sidebar rail\n\n## 1. sidebar: a rail\n\n1. Icons.\n   - Details.\n2. Clicks.\n\n## 2. settings: an option\n\n1. It hides the rail.\n';
const GH = `#!/bin/sh
echo "$*" >> "$GH_LOG"
case "$1 $2" in
  'pr list') cat "$GH_LOG.pr" 2>/dev/null || true ;;
  'pr create') echo https://github.test/pull/1 > "$GH_LOG.pr" ;;
esac
`;

let printed: string[] = [];
let count = 0;
let repo = '';
let env: Readonly<Record<string, string>> = {};

const optionsIn = (cwd: string): FlowOptions => ({
  cwd,
  isFile,
  readText,
  writeText: replaceText,
  exec: (argv, options) => exec(argv, { ...options, isShown: false, env: { ...env, ...options.env } }),
  print: (text) => {
    printed.push(text);
  },
});

const git = async (cwd: string, ...args: readonly string[]): Promise<string> => {
  const { code, err, out } = await exec(['git', ...args], { cwd, env });

  if (code !== 0) {
    throw new Error(`git ${args.join(' ')}: ${err}`);
  }

  return out.trim();
};

const write = (folder: string, file: string, text: string): void => {
  mkdirSync(path.dirname(path.join(folder, file)), { recursive: true });
  writeFileSync(path.join(folder, file), text);
};

const commit = async (cwd: string, file: string, message: string): Promise<void> => {
  write(cwd, file, message);
  await git(cwd, 'add', '--all');
  await git(cwd, 'commit', '--quiet', '--message', message);
};

const subjects = (cwd: string): Promise<string> => git(cwd, 'log', '--reverse', '--format=%s', 'origin/main..HEAD');

const ghCalls = (): string => (existsSync(env.GH_LOG ?? '') ? readFileSync(env.GH_LOG ?? '', 'utf8') : '');

const draft = async (): Promise<string> => {
  write(root, 'plan.md', PLAN);
  await startBranch(optionsIn(repo), path.join(root, 'plan.md'));
  printed = [];

  return path.join(repo, '.claude/worktrees/sidebar-rail');
};

const branch = async (): Promise<void> => {
  await git(repo, 'switch', '--quiet', '--create', 'small-fix');
};

beforeEach(async () => {
  count += 1;
  printed = [];
  repo = path.join(root, String(count), 'repo');

  const bin = path.join(root, String(count), 'bin');

  write(bin, 'gh', GH);
  chmodSync(path.join(bin, 'gh'), 0o755);
  env = {
    GH_LOG: path.join(root, String(count), 'gh.log'),
    GIT_AUTHOR_EMAIL: 'a@example.invalid',
    GIT_AUTHOR_NAME: 'A',
    GIT_COMMITTER_EMAIL: 'a@example.invalid',
    GIT_COMMITTER_NAME: 'A',
    GIT_CONFIG_GLOBAL: '/dev/null',
    PATH: `${bin}:${process.env.PATH ?? ''}`,
  };
  mkdirSync(repo, { recursive: true });
  await git(root, 'init', '--quiet', '--bare', '--initial-branch=main', path.join(repo, '../origin.git'));
  await git(repo, 'init', '--quiet', '--initial-branch=main');
  await git(repo, 'remote', 'add', 'origin', path.join(repo, '../origin.git'));
  write(repo, '.gitignore', '.claude/worktrees/\n');
  write(repo, '.githooks/scripts/as-claude.sh', 'exec "$@"\n');
  write(repo, '.githooks/scripts/prune-merged.sh', 'exit 0\n');
  await commit(repo, 'a.txt', 'start');
  await git(repo, 'push', '--quiet', '--set-upstream', 'origin', 'main');
});

afterAll(() => {
  rmSync(root, { recursive: true, force: true });
});

test('a plan gets a branch and a worktree from the newest main, with the plan as its first commit', async () => {
  write(root, 'plan.md', PLAN);
  await startBranch(optionsIn(repo), path.join(root, 'plan.md'));

  const worktree = path.join(repo, '.claude/worktrees/sidebar-rail');

  expect(printed).toEqual([`branch: sidebar-rail\nworktree: ${worktree}`]);
  expect(await git(worktree, 'branch', '--show-current')).toBe('sidebar-rail');
  expect(readFileSync(path.join(worktree, 'docs/plans/sidebar-rail.md'), 'utf8')).toBe(PLAN);
  expect(await git(worktree, 'log', '-1', '--format=%B')).toBe('plan: Sidebar rail\n\n1. sidebar: a rail\n2. settings: an option');
});

test('out of main a plan gets no branch', async () => {
  await branch();
  write(root, 'plan.md', PLAN);
  await startBranch(optionsIn(repo), path.join(root, 'plan.md'));

  expect(printed).toEqual(['This is not the main folder on the branch main, so the work goes on in this branch.']);
  expect(existsSync(path.join(repo, '.claude/worktrees'))).toBe(false);
});

test('a plan in the wrong form and one whose branch exists get no branch', async () => {
  write(root, 'wrong.md', 'no plan');
  await expect(startBranch(optionsIn(repo), path.join(root, 'wrong.md'))).rejects.toThrow('has the wrong form');
  await draft();
  await expect(startBranch(optionsIn(repo), path.join(root, 'plan.md'))).rejects.toThrow('already exists');
});

test('there are two worktrees at most', async () => {
  await git(repo, 'worktree', 'add', '--quiet', '-b', 'x', '.claude/worktrees/x');
  await git(repo, 'worktree', 'add', '--quiet', '-b', 'y', '.claude/worktrees/y');
  await expect(draft()).rejects.toThrow('There may be 2 worktrees at once');
});

test('the sections are committed one after another with the messages of the plan', async () => {
  const options = optionsIn(await draft());

  await expect(chooseSection(options, '')).rejects.toThrow('There is no change to commit for the section 1');
  write(options.cwd, 'rail.txt', '1');
  await commitSection(options, '');
  expect(await git(options.cwd, 'log', '-1', '--format=%B')).toBe('sidebar: a rail\n\n1. Icons.\n2. Clicks.');
  await publish(options, { isAfterCommit: true });
  expect(ghCalls()).toBe('');
  write(options.cwd, 'option.txt', '1');
  await commitSection(options, '');
  await expect(chooseSection(options, '')).rejects.toThrow('All sections of the plan are committed');
  expect(printed).toEqual([
    'Section 1 is committed: sidebar: a rail',
    'The next section of the plan is 2: settings: an option',
    'Section 2 is committed: settings: an option',
  ]);
});

test('a whole plan is pushed, its pull request has the title of the plan and merges itself', async () => {
  const options = optionsIn(await draft());

  await commit(options.cwd, 'rail.txt', 'sidebar: a rail');
  await expect(publish(options, { isAfterCommit: false })).rejects.toThrow('Only a whole plan is pushed.');
  await commit(options.cwd, 'option.txt', 'settings: an option');
  await publish(options, { isAfterCommit: true });

  expect(await git(options.cwd, 'rev-parse', 'origin/sidebar-rail')).toBe(await git(options.cwd, 'rev-parse', 'HEAD'));
  expect(ghCalls()).toContain('pr create --base main --head sidebar-rail --title Sidebar rail --body \n');
  expect(ghCalls()).toEndWith('pr merge https://github.test/pull/1 --auto --rebase\n');
});

test('a repair goes to the commit of its section and the branch is pushed again', async () => {
  const options = optionsIn(await draft());

  await commit(options.cwd, 'rail.txt', 'sidebar: a rail');
  write(options.cwd, 'rail.txt', 'repaired');
  await expect(chooseSection(options, '2')).rejects.toThrow('The section 2 has no commit yet');
  await expect(chooseSection(options, '9')).rejects.toThrow('The plan has no section 9, it has 2.');
  await git(options.cwd, 'checkout', '--quiet', 'rail.txt');
  await commit(options.cwd, 'option.txt', 'settings: an option');
  await publish(options, { isAfterCommit: true });
  write(options.cwd, 'rail.txt', 'repaired');
  await commitSection(options, '1');
  await publish(options, { isAfterCommit: true });

  expect(await subjects(options.cwd)).toBe('plan: Sidebar rail\nsidebar: a rail\nsettings: an option');
  expect(await git(options.cwd, 'show', 'origin/sidebar-rail~1:rail.txt')).toBe('repaired');
  expect(ghCalls().match(/pr create/gu)).toHaveLength(1);
});

test('a repair that a later commit does not fit on waits in a rebase', async () => {
  const options = optionsIn(await draft());

  await commit(options.cwd, 'rail.txt', 'sidebar: a rail');
  await commit(options.cwd, 'rail.txt', 'settings: an option');
  write(options.cwd, 'rail.txt', 'repaired');
  await expect(commitSection(options, '1')).rejects.toThrow('a later commit does not fit on top of it');
});

test('a commit of no section stops the push of a plan', async () => {
  const options = optionsIn(await draft());

  await commit(options.cwd, 'rail.txt', 'sidebar: a rail');
  await commit(options.cwd, 'option.txt', 'settings: an option');
  await commit(options.cwd, 'more.txt', 'more: a change');
  await expect(publish(options, { isAfterCommit: false })).rejects.toThrow(
    'The branch has commits of no section of the plan: more: a change.',
  );
});

test('without a plan a branch is pushed as one commit, which names the pull request', async () => {
  await branch();

  const options = optionsIn(repo);

  await expect(publish(options, { isAfterCommit: false })).rejects.toThrow('The branch has no commit.');
  await expect(chooseSection(options, '')).rejects.toThrow('The branch has no plan docs/plans/small-fix.md.');
  await commit(repo, 'b.txt', 'docs: one');
  await commit(repo, 'c.txt', 'docs: two');
  await expect(publish(options, { isAfterCommit: false })).rejects.toThrow('git reset --soft');
  await git(repo, 'reset', '--quiet', '--soft', 'origin/main');
  await git(repo, 'commit', '--quiet', '--message', 'docs: both');
  await publish(options, { isAfterCommit: false });
  expect(ghCalls()).toContain('--title docs: both --body');
});

test('changes that are not committed and a conflict with main stop the push', async () => {
  await branch();
  await commit(repo, 'a.txt', 'docs: mine');
  write(repo, 'b.txt', 'x');
  await expect(publish(optionsIn(repo), { isAfterCommit: false })).rejects.toThrow('There are changes that are not committed.');
  rmSync(path.join(repo, 'b.txt'));
  await git(repo, 'switch', '--quiet', 'main');
  await commit(repo, 'a.txt', 'docs: theirs');
  await git(repo, 'push', '--quiet');
  await git(repo, 'switch', '--quiet', 'small-fix');
  await expect(publish(optionsIn(repo), { isAfterCommit: false })).rejects.toThrow('The branch has a conflict with main');
});

test('no step works on main', async () => {
  await expect(publish(optionsIn(repo), { isAfterCommit: false })).rejects.toThrow('Nothing is committed to main.');
});
