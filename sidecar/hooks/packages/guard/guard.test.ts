import { expect, test } from 'bun:test';
import { guardHook } from '#guard';

const AS_CLAUDE = 'sh .githooks/scripts/as-claude.sh';
const COMMIT = 'git commit';

const answerOf = async (command: string): Promise<readonly [decision: string, reason: string]> => {
  const output = await guardHook.run({ hook_event_name: 'PreToolUse', tool_name: 'Bash', tool_input: { command } });

  return output !== undefined && 'permissionDecision' in output.hookSpecificOutput
    ? [output.hookSpecificOutput.permissionDecision, output.hookSpecificOutput.permissionDecisionReason]
    : ['', ''];
};

test.each([
  ['reading git', 'git status && git log --oneline -5; git diff main...HEAD'],
  ['a commit as Claude', `${AS_CLAUDE} ${COMMIT} -m "docs: x\n\n- y"`],
  ['a push as Claude', `${AS_CLAUDE} git push origin my-branch`],
  ['a rebase as Claude', `git fetch origin main && ${AS_CLAUDE} git rebase origin/main`],
  ['a message that names what is refused', `${AS_CLAUDE} ${COMMIT} -m "guard: refuses --no-verify, -n and gh pr create\n\n- x"`],
  ['reading GitHub', 'gh pr view 12 --json state; gh pr checks --watch; gh run view 5 --log-failed; gh pr list'],
  ['a check started again', 'gh run rerun 5 --failed'],
  ['reading by the API', 'gh api repos/a/b/rulesets --jq ".[].id"'],
  ['a comment as Claude', `${AS_CLAUDE} gh pr comment 12 --body "done"`],
  ['gh without a command', 'gh --version'],
  ['the tasks of the way', 'task commit && task push'],
  ['a heredoc with what is refused', `cat > notes.md <<'EOF'\ngh pr merge 1\n${COMMIT} --no-verify\nEOF`],
])('passes: %s', async (_name, command) => {
  expect(await answerOf(command)).toEqual(['', '']);
});

test.each([
  ['--no-verify', `${AS_CLAUDE} ${COMMIT} --no-verify -m "docs: x\n\n- y"`, 'Never skip or move the git hooks.'],
  ['-n', `${AS_CLAUDE} ${COMMIT} -nm "docs: x\n\n- y"`, 'Never skip or move the git hooks.'],
  ['a push without the hooks', `${AS_CLAUDE} git push --no-verify`, 'Never skip or move the git hooks.'],
  ['other hooks', 'git -c core.hooksPath=/dev/null status', 'Never skip or move the git hooks.'],
  ['a worktree', 'git worktree add ../x -b x', 'A worktree is made by `task draft`'],
  ['a worktree in another folder', 'cd .. && git -C repo worktree add x', 'A worktree is made by `task draft`'],
  ['a pull request', `${AS_CLAUDE} gh pr create --fill`, 'A pull request is opened and merged by `task push`.'],
  ['a merge', 'gh pr merge 12 --squash', 'A pull request is opened and merged by `task push`.'],
  ['a workflow', `${AS_CLAUDE} gh workflow run mutants.yml`, 'Only the user starts a workflow on GitHub.'],
  ['a commit as the user', `git add . && ${COMMIT} -m "docs: x\n\n- y"`, 'Agents commit and push as aigent-claude[bot]'],
  ['a push as the user', 'git push origin my-branch', 'Agents commit and push as aigent-claude[bot]'],
  ['a rebase as the user', 'git rebase origin/main', 'Agents commit and push as aigent-claude[bot]'],
  ['a comment as the user', 'gh pr comment 12 --body "done"', 'Agents write to GitHub as aigent-claude[bot]'],
  ['a write by the API as the user', 'gh api repos/a/b/issues -f title=x', 'Agents write to GitHub as aigent-claude[bot]'],
])('refuses: %s', async (_name, command, reason) => {
  const [decision, text] = await answerOf(command);

  expect(decision).toBe('deny');
  expect(text).toStartWith(reason);
});

test.each([
  ['a field', `${AS_CLAUDE} gh api repos/a/b/issues -f title=x`],
  ['a method', `${AS_CLAUDE} gh api --method DELETE repos/a/b/git/refs/heads/x`],
  ['a quoted method', `${AS_CLAUDE} gh api -X "PUT" repos/a/b/rulesets/1 --input rules.json`],
])('asks the user before a write by the API: %s', async (_name, command) => {
  expect(await answerOf(command)).toEqual(['ask', 'This writes to GitHub by its API, which can change anything there.']);
});

test('a refusal comes before a question', async () => {
  const [decision] = await answerOf(`${AS_CLAUDE} gh api -X POST x; gh pr merge 1`);

  expect(decision).toBe('deny');
});
