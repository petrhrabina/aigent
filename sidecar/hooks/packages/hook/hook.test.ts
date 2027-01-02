import { describe, expect, test } from 'bun:test';
import * as z from 'zod';
import { ask, commandsOf, context, defineHook, deny, eventHandler, parseInput, toolInputText } from '#hook';

describe('parseInput', () => {
  test('a JSON object with hook_event_name is a payload', () => {
    const raw = '{"hook_event_name":"PreToolUse","tool_name":"Write","tool_input":{"file_path":"/a.md"},"x":1}';

    expect(parseInput(raw)).toEqual({ hook_event_name: 'PreToolUse', tool_name: 'Write', tool_input: { file_path: '/a.md' }, x: 1 });
  });

  test.each([
    ['', 'stdin is not JSON: '],
    ['no json', 'stdin is not JSON: '],
    ['{"hook_event_name":"PreToolUse"', 'stdin is not JSON: '],
    ['null', 'stdin is not a JSON object.'],
    ['[]', 'stdin is not a JSON object.'],
    ['"text"', 'stdin is not a JSON object.'],
    ['42', 'stdin is not a JSON object.'],
    ['{}', 'stdin has no hook_event_name.'],
    ['{"hook_event_name":""}', 'stdin has no hook_event_name.'],
    ['{"hook_event_name":42}', 'stdin has no hook_event_name.'],
    ['{"hook_event_name":"Stop","tool_name":42}', 'tool_name in stdin is not a text.'],
    ['{"hook_event_name":"Stop","session_id":["s"]}', 'session_id in stdin is not a text.'],
    ['{"hook_event_name":"Stop","cwd":42}', 'cwd in stdin is not a text.'],
  ])('%p is an error', (raw, message) => {
    expect(() => parseInput(raw)).toThrow(message);
  });
});

test.each([
  [{ command: 'ls' }, 'ls'],
  [{ command: 42 }, undefined],
  [['ls'], undefined],
  ['ls', undefined],
  [undefined, undefined],
])('toolInputText reads only a text field of an object: %p', (toolInput, text) => {
  expect(toolInputText({ hook_event_name: 'PreToolUse', tool_input: toolInput }, 'command')).toBe(text);
});

test('deny and ask are answers before a tool runs', () => {
  expect(deny('no')).toEqual({
    hookSpecificOutput: { hookEventName: 'PreToolUse', permissionDecision: 'deny', permissionDecisionReason: 'no' },
  });
  expect(ask('sure?')).toEqual({
    hookSpecificOutput: { hookEventName: 'PreToolUse', permissionDecision: 'ask', permissionDecisionReason: 'sure?' },
  });
});

describe('eventHandler', () => {
  const schema = z.looseObject({
    plan: z.string().startsWith('# ', 'Line 1: The title is missing.'),
    path: z.string('The path is missing.'),
  });
  const options = { schema, message: 'The plan has the wrong form.', example: '# Example\n\n- item' };

  test('a value that passes the schema has no answer', () => {
    expect(eventHandler({ ...options, value: { plan: '# Plan', path: 'x.md' } })).toBeUndefined();
  });

  test('a wrong value refuses the tool with the message, the example and all the faults', () => {
    expect(eventHandler({ ...options, value: { plan: 'Plan' } })).toEqual(
      deny(
        'The plan has the wrong form.\n\n<example>\n# Example\n\n- item\n</example>\n\n- Line 1: The title is missing.\n- The path is missing.',
      ),
    );
  });
});

describe('commandsOf', () => {
  const textsOf = (line: string): readonly string[] => commandsOf(line).map(({ text }) => text);

  test.each([
    ['one command', 'git status', ['git status']],
    ['and, or, semicolon, pipe', 'cd x && git add . ; git diff | head || true', ['cd x', 'git add .', 'git diff', 'head', 'true']],
    ['new lines', 'git fetch\ngit log', ['git fetch', 'git log']],
    ['a substitution and a subshell', 'echo $(git rev-parse HEAD); (gh pr view)', ['echo', 'git rev-parse HEAD', 'gh pr view']],
    ['variables before the command', 'GH_REPO=a/b FOO="x y" gh pr list', ['gh pr list']],
    ['quotes keep separators', `git commit -m "a; gh pr create\n\n- b && c"`, [`git commit -m "a; gh pr create\n\n- b && c"`]],
    ['single quotes keep a backslash', String.raw`echo 'a\' ; ls`, [String.raw`echo 'a\'`, 'ls']],
    ['an escaped quote', String.raw`echo "a \" ; b" ; ls`, [String.raw`echo "a \" ; b"`, 'ls']],
    ['the body of a heredoc is left out', "cat > f <<'EOF'\ngit commit -m x\nEOF\nls", ['cat > f <<EOF', 'ls']],
  ])('%s', (_name, line, texts) => {
    expect(textsOf(line)).toEqual(texts);
  });

  test('the wrapper as-claude.sh is cut off and remembered', () => {
    expect(commandsOf('sh .githooks/scripts/as-claude.sh git commit -m x && git push')).toEqual([
      { isAsClaude: true, text: 'git commit -m x' },
      { isAsClaude: false, text: 'git push' },
    ]);
  });
});

describe('defineHook', () => {
  const answer = context('PreToolUse', 'answer');
  const agent = defineHook({
    SubagentStop: { matcher: 'Explore|Plan', async: true },
    PostToolUse: { 'Write|Edit': { statusMessage: 'Check' } },
    command: () => answer,
  });

  test('the events at the root give the groups for the settings with their options', () => {
    expect(agent.groups).toEqual([
      { event: 'PostToolUse', matcher: 'Write|Edit', options: { statusMessage: 'Check' } },
      { event: 'SubagentStop', matcher: 'Explore|Plan', options: { async: true } },
    ]);
  });

  test('an event without a matcher takes everything', () => {
    expect(defineHook({ SessionEnd: {}, command: () => undefined }).groups).toEqual([{ event: 'SessionEnd', matcher: '*', options: {} }]);
  });

  test.each([
    ['a tool of the matcher', { hook_event_name: 'PostToolUse', tool_name: 'Edit' }, true],
    ['another tool', { hook_event_name: 'PostToolUse', tool_name: 'NotebookEdit' }, false],
    ['another event', { hook_event_name: 'PreToolUse', tool_name: 'Edit' }, false],
    ['an event without a tool, by a field of the payload', { hook_event_name: 'SubagentStop', agent_type: 'Explore' }, true],
    ['an event without a tool with another value', { hook_event_name: 'SubagentStop', agent_type: 'general-purpose' }, false],
    ['an event without a tool and without the field', { hook_event_name: 'SubagentStop' }, false],
  ])('%s', async (_name, input, isAccepted) => {
    expect(await agent.run(input)).toEqual(isAccepted ? answer : undefined);
  });
});
