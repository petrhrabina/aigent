import path from 'node:path';
import type { Exec } from '@claude-hooks/hook';
import type { Plan, Section } from '@claude-hooks/plan';
import { branchOf, messageOf, readPlan } from '@claude-hooks/plan';
import { LIMIT, limitReason, openWorktrees } from '@claude-hooks/worktree';

/**
 * What a step of the way works with: the folder `cwd`, programs by `exec`, files and the output for the one who runs it.
 */
export interface FlowOptions {
  readonly cwd: string;
  readonly exec: Exec;
  readonly isFile: (file: string) => Promise<boolean>;
  readonly print: (text: string) => void;
  readonly readText: (file: string) => Promise<string>;
  readonly writeText: (file: string, text: string) => Promise<void>;
}

interface Commit {
  readonly hash: string;
  readonly subject: string;
}

interface State {
  readonly base: string;
  readonly branch: string;
  readonly commits: readonly Commit[];
  readonly plan: Plan | undefined;
}

const AS_CLAUDE = ['sh', '.githooks/scripts/as-claude.sh'];
const CHECKED = { AIGENT_CI: '1' };
const MAIN = 'origin/main';

/**
 * A step cannot go on. The message says why and what to do, it has no stack for the one who reads it.
 */
export class FlowError extends Error {
  public override readonly name = 'FlowError';
}

const planFileOf = (branch: string): string => `docs/plans/${branch}.md`;

const outOf = async ({ cwd, exec }: FlowOptions, argv: readonly string[], env?: Readonly<Record<string, string>>): Promise<string> => {
  const { code, err, out } = await exec(argv, { cwd, ...(env && { env }) });

  if (code !== 0) {
    throw new FlowError(`${argv.join(' ')} has failed:\n${`${out}${err}`.trim()}`);
  }

  return out.trim();
};

const readState = async (options: FlowOptions): Promise<State> => {
  const { cwd, isFile, readText } = options;
  const branch = await outOf(options, ['git', 'branch', '--show-current']);

  if (branch === '') {
    throw new FlowError(
      `No branch is checked out here. When a rebase waits for you, resolve it and finish it by \`${AS_CLAUDE.join(' ')} git rebase --continue\`.`,
    );
  }

  if (branch === 'main') {
    throw new FlowError('Nothing is committed to main. Make a branch first: `task draft` from a plan, or `git switch --create <name>`.');
  }

  const base = await outOf(options, ['git', 'merge-base', MAIN, 'HEAD']);
  const log = await outOf(options, ['git', 'log', '--reverse', '--format=%H %s', `${base}..HEAD`]);
  const file = path.join(cwd, planFileOf(branch));

  return {
    base,
    branch,
    commits: log
      .split('\n')
      .filter((line) => line !== '')
      .map((line) => ({ hash: line.slice(0, line.indexOf(' ')), subject: line.slice(line.indexOf(' ') + 1) })),
    plan: (await isFile(file)) ? readPlan(await readText(file)) : undefined,
  };
};

const planOf = ({ branch, plan }: State): Plan => {
  if (plan === undefined) {
    throw new FlowError(
      `The branch has no plan ${planFileOf(branch)}. Without one commit by \`${AS_CLAUDE.join(' ')} git commit\`, and when the work is done run \`task push\`.`,
    );
  }

  return plan;
};

const commitOf = ({ commits }: State, { heading }: Section): Commit | undefined => commits.find(({ subject }) => subject === heading);

const nextOf = (state: State, plan: Plan): Section | undefined => plan.sections.find((section) => commitOf(state, section) === undefined);

/**
 * The section that the change belongs to: `number` for a repair of a committed one, otherwise the first that has no commit.
 *
 * It is the first step of `task commit`, so that the checks do not run for a change that cannot be committed.
 */
export const chooseSection = async (
  options: FlowOptions,
  number: string,
): Promise<{ readonly fixed?: Commit; readonly section: Section }> => {
  const state = await readState(options);
  const plan = planOf(state);
  const section = number === '' ? nextOf(state, plan) : plan.sections.find((item) => String(item.number) === number);

  if (section === undefined) {
    throw new FlowError(
      number === ''
        ? 'All sections of the plan are committed. A repair belongs to the section that it repairs: `task commit SECTION=<number>`.'
        : `The plan has no section ${number}, it has ${String(plan.sections.length)}.`,
    );
  }

  if ((await outOf(options, ['git', 'status', '--porcelain'])) === '') {
    throw new FlowError(`There is no change to commit for the section ${String(section.number)}: ${section.heading}`);
  }

  if (number === '') {
    return { section };
  }

  const fixed = commitOf(state, section);

  if (fixed === undefined) {
    throw new FlowError(`The section ${number} has no commit yet, so there is nothing to repair: run \`task commit\` without SECTION.`);
  }

  return { fixed, section };
};

/**
 * Makes the branch of an approved plan with its worktree, and commits the plan there. It starts at the newest `main` of GitHub.
 *
 * Only from the main folder on `main`: a plan made elsewhere goes on in the branch where it was made. The hook of the plan reads the branch and the worktree from the last two lines.
 */
export const startBranch = async (options: FlowOptions, planFile: string): Promise<void> => {
  const { cwd, exec, print, readText, writeText } = options;
  const text = await readText(planFile);
  const { issues, sections, title } = readPlan(text);

  if (issues.length > 0) {
    throw new FlowError(`The plan ${planFile} has the wrong form:\n${issues.join('\n')}`);
  }

  const branch = branchOf(title);
  const folders = await outOf(options, ['git', 'rev-parse', '--path-format=absolute', '--git-dir', '--git-common-dir']);
  const [gitDir, commonDir] = folders.split('\n', 2);

  if (gitDir !== commonDir || (await outOf(options, ['git', 'branch', '--show-current'])) !== 'main') {
    print('This is not the main folder on the branch main, so the work goes on in this branch.');

    return;
  }

  await outOf(options, ['git', 'fetch', '--quiet', 'origin', 'main']);

  const open = await openWorktrees(exec, cwd);

  if (open.length >= LIMIT) {
    throw new FlowError(limitReason(open));
  }

  const worktree = path.join(await outOf(options, ['git', 'rev-parse', '--show-toplevel']), '.claude/worktrees', branch);

  await outOf(options, ['git', 'worktree', 'add', '--quiet', '--no-track', '-b', branch, worktree, MAIN]);
  await writeText(path.join(worktree, planFileOf(branch)), text);

  const inWorktree = { ...options, cwd: worktree };
  const message = [`plan: ${title}`, '', ...sections.map(({ heading, number }) => `${String(number)}. ${heading}`)].join('\n');

  await outOf(inWorktree, ['git', 'add', planFileOf(branch)]);
  await outOf(inWorktree, [...AS_CLAUDE, 'git', 'commit', '--quiet', '--message', message], CHECKED);
  print(`branch: ${branch}\nworktree: ${worktree}`);
};

/**
 * Commits all changes of the worktree for the section that `chooseSection` names, with the message from the plan. The checks have run before it.
 *
 * A repair becomes a part of the commit of its section, the later commits are put on top of it again. When they do not fit, the rebase waits for the agent.
 */
export const commitSection = async (options: FlowOptions, number: string): Promise<void> => {
  const { fixed, section } = await chooseSection(options, number);

  await outOf(options, ['git', 'add', '--all']);

  if (fixed === undefined) {
    await outOf(options, [...AS_CLAUDE, 'git', 'commit', '--quiet', '--message', messageOf(section)], CHECKED);
  } else {
    const env = { ...CHECKED, GIT_SEQUENCE_EDITOR: 'true' };

    await outOf(options, [...AS_CLAUDE, 'git', 'commit', '--quiet', '--fixup', fixed.hash], env);

    const { code, err, out } = await options.exec(
      [...AS_CLAUDE, 'git', 'rebase', '--quiet', '--interactive', '--autosquash', `${fixed.hash}^`],
      { cwd: options.cwd, env },
    );

    if (code !== 0) {
      throw new FlowError(
        [
          `The repair is committed, but a later commit does not fit on top of it:\n\n${`${out}${err}`.trim()}\n`,
          `Resolve the conflict, \`git add\` the files and run \`${AS_CLAUDE.join(' ')} git rebase --continue\`. Then run \`task push\`.`,
        ].join('\n'),
      );
    }
  }

  options.print(`Section ${String(section.number)} is ${fixed === undefined ? 'committed' : 'repaired'}: ${section.heading}`);
};

const shapeFault = ({ base, commits, plan }: State): string | undefined => {
  if (plan !== undefined) {
    const planned = new Set([`plan: ${plan.title}`, ...plan.sections.map(({ heading }) => heading)]);
    const extra = commits.filter(({ subject }) => !planned.has(subject)).map(({ subject }) => subject);

    return extra.length === 0
      ? undefined
      : `The branch has commits of no section of the plan: ${extra.join(', ')}. Put each into the commit that it belongs to.`;
  }

  if (commits.length === 0) {
    return 'The branch has no commit.';
  }

  return commits.length === 1
    ? undefined
    : [
        `Without a plan the branch goes to main as one commit and it has ${String(commits.length)}. Join them with a message for the whole change:`,
        `git reset --soft ${base.slice(0, 12)}`,
        `${AS_CLAUDE.join(' ')} git commit --file <message>`,
      ].join('\n');
};

const checkReady = async (options: FlowOptions, state: State): Promise<void> => {
  const changes = await outOf(options, ['git', 'status', '--porcelain']);
  const fault = changes === '' ? shapeFault(state) : 'There are changes that are not committed.';

  if (fault !== undefined) {
    throw new FlowError(fault);
  }

  const merged = await options.exec(['git', 'merge-tree', '--write-tree', '--name-only', MAIN, 'HEAD'], { cwd: options.cwd });

  if (merged.code !== 0) {
    throw new FlowError(
      `The branch has a conflict with main, GitHub would not check it. Run \`${AS_CLAUDE.join(' ')} git rebase ${MAIN}\`, resolve it and run \`task push\`.\n${merged.out.trim()}`,
    );
  }
};

const openPullRequest = async (options: FlowOptions, branch: string, title: string): Promise<string> => {
  const repo = { GH_REPO: await outOf(options, ['git', 'remote', 'get-url', 'origin']) };
  const list = ['gh', 'pr', 'list', '--head', branch, '--state', 'open', '--json', 'url', '--jq', '.[].url'];
  const found = await outOf(options, list, repo);

  if (found === '') {
    await outOf(options, [...AS_CLAUDE, 'gh', 'pr', 'create', '--base', 'main', '--head', branch, '--title', title, '--body', ''], repo);
  }

  const url = found === '' ? await outOf(options, list, repo) : found;

  await outOf(options, [...AS_CLAUDE, 'gh', 'pr', 'merge', url, '--auto', '--rebase'], repo);

  return url;
};

/**
 * Pushes the branch, opens its pull request without a description and has GitHub merge it once its checks pass. When the pull request is open already, it only pushes.
 *
 * With a plan each of its sections has to be committed and nothing else, without one the branch is a single commit: `main` gets the commits as they are. `isAfterCommit` is for the end of `task commit`: then sections may be left, and the checks have run, so the hook `pre-push` does not repeat them.
 */
export const publish = async (options: FlowOptions, { isAfterCommit }: { readonly isAfterCommit: boolean }): Promise<void> => {
  await outOf(options, ['git', 'fetch', '--quiet', 'origin', 'main']);

  const state = await readState(options);
  const { branch, commits, plan } = state;
  const next = plan && nextOf(state, plan);

  if (next !== undefined) {
    const left = `The next section of the plan is ${String(next.number)}: ${next.heading}`;

    if (!isAfterCommit) {
      throw new FlowError(`Only a whole plan is pushed. ${left}`);
    }

    options.print(left);

    return;
  }

  await checkReady(options, state);

  const { code } = await options.exec([...AS_CLAUDE, 'git', 'push', '--force-with-lease', '--set-upstream', 'origin', branch], {
    cwd: options.cwd,
    isShown: true,
    env: isAfterCommit ? CHECKED : {},
  });

  if (code !== 0) {
    throw new FlowError('The branch was not pushed. Repair what is above and run `task push`.');
  }

  const url = await openPullRequest(options, branch, plan?.title ?? commits[0]?.subject ?? branch);

  options.print(`${url} merges itself when its checks pass: gh pr checks ${url} --watch`);
};
