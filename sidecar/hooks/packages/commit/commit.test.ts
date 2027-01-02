import { expect, test } from 'bun:test';
import { createCommitHook, SUBJECT } from '#commit';

const FILES: Readonly<Record<string, string>> = {
  '/tmp/msg.txt': 'A change.',
  '/tmp/my msg.txt': 'A change.',
  '/project/msg.txt': 'A change.',
  '/tmp/good.txt': 'docs: a\n\n- b',
};
const AS_CLAUDE = 'sh .githooks/scripts/as-claude.sh';
const COMMIT = 'git commit';

const reasonOf = async (command: string): Promise<string> => {
  const hook = createCommitHook({
    readText: (path) => (FILES[path] === undefined ? Promise.reject(new Error(`ENOENT: ${path}`)) : Promise.resolve(FILES[path])),
    resolvePath: (folder, file) => (file.startsWith('/') ? file : `${folder}/${file}`),
  });
  const output = await hook.run({ hook_event_name: 'PreToolUse', tool_name: 'Bash', tool_input: { command }, cwd: '/project' });

  return output !== undefined && 'permissionDecisionReason' in output.hookSpecificOutput
    ? output.hookSpecificOutput.permissionDecisionReason
    : '';
};

test.each([
  ['-m', `${COMMIT} -m "docs: a change\n\n- a point"`],
  ['by as-claude.sh', `${AS_CLAUDE} ${COMMIT} -m "docs: a change\n\n- a point"`],
  ['a heredoc', `${COMMIT} -m "$(cat <<'EOF'\ndocs: a change\n\n- a point\nEOF\n)"`],
  ['a heredoc on stdin', `${COMMIT} -F - <<'EOF'\ndocs: x\n\n- y\nEOF`],
  ['two -m are joined by a blank line', `${COMMIT} -m "docs: a change" -m "- a point"`],
  ['--message and single quotes', `${COMMIT} --message 'docs: a change\n\n- a point'`],
  ['escaped quotes', `${COMMIT} -m "docs: adds \\"x\\"\n\n- a point"`],
  ['more scopes', `${COMMIT} -m "web, docs: a change\n\n- a point"`],
  ['a scope with a path', `${COMMIT} -m "packages/cli: a change\n\n- a point"`],
  ['a right message in a file', `${COMMIT} -F /tmp/good.txt`],
  ['a file that cannot be read', `${COMMIT} -F /tmp/none.txt`],
  ['another command', 'ls -la'],
  ['git log with the text commit', 'git log --grep "commit -m x."'],
  ['the heredoc of another command', `cat > /tmp/x <<'EOF'\n${COMMIT} -m wrong\nEOF`],
  ['--amend --no-edit without a message', `${COMMIT} --amend --no-edit`],
  ['-F - without a heredoc', `${COMMIT} -F - < x`],
])('passes: %s', async (_name, command) => {
  expect(await reasonOf(command)).toBe('');
});

test.each([
  ['--message=', `${COMMIT} --message="wrong."`],
  ['options before -m', `${COMMIT} --allow-empty -a -m "x."`],
  ['the global option -C', 'git -C x commit -m "x."'],
  ['by as-claude.sh', `${AS_CLAUDE} ${COMMIT} -m "x."`],
  ['after cd &&', `cd x && ${COMMIT} -m "x."`],
  ['after a semicolon', `git add . ; ${COMMIT} -m "x."`],
  ['a full stop at the end of the subject', `${COMMIT} -m "docs: a change.\n\n- a point"`],
  ['without a body', `${COMMIT} -m "docs: a change"`],
  ['without a scope', `${COMMIT} -m "A change\n\n- a point"`],
  ['a scope with a capital letter', `${COMMIT} -m "Docs: a change\n\n- a point"`],
  ['a wrong heredoc', `${COMMIT} -F - <<'EOF'\nwrong\nEOF`],
])('refuses: %s', async (_name, command) => {
  expect(await reasonOf(command)).toStartWith('The commit message has the wrong form, fix it by the example.\n\n<example>\n');
});

test.each([
  ['-F', `${COMMIT} -F /tmp/msg.txt && git log -1`, '/tmp/msg.txt'],
  ['-aF with a relative path', `${COMMIT} -aF msg.txt`, '/project/msg.txt'],
  ['--file=', `${COMMIT} --file=/tmp/msg.txt`, '/tmp/msg.txt'],
  ['--file in quotes', `${COMMIT} --file "/tmp/my msg.txt"`, '/tmp/my msg.txt'],
])('refuses a message from a file: %s', async (_name, command, path) => {
  expect(await reasonOf(command)).toStartWith(`The commit message in ${path} has the wrong form`);
});

test('the example that the agent gets passes the check, and the fault is named', async () => {
  const reason = await reasonOf(`${COMMIT} -m "x."`);
  const example = /<example>\n(?<example>[\s\S]*)\n<\/example>/u.exec(reason)?.groups?.example ?? '';

  expect(example).toStartWith(`${COMMIT} -m`);
  expect(await reasonOf(example)).toBe('');
  expect(reason).toEndWith(
    '\n\n- The form is `scope: subject` (the scope in small letters, more scopes divided by `, `, no full stop at the end), a blank line and a body.',
  );
});

test.each([
  ['docs: a change', true],
  ['sidecar/hooks, docs: x', true],
  ['docs: a change.', false],
  ['docs:no space', false],
  ['Docs: a change', false],
  ['a change', false],
])('SUBJECT %p', (subject, isRight) => {
  expect(SUBJECT.test(subject)).toBe(isRight);
});
