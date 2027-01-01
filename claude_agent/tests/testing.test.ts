import { describe, expect, test } from 'bun:test';
import { mkdtemp, rm } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import path from 'node:path';
import { z } from 'zod';
import { StandInClaude } from '#testing';

const createClaude = (flags: readonly string[] = [], environment = {}) => {
  const written: unknown[] = [];
  const codes: number[] = [];

  const claude = new StandInClaude({
    environment: { HOME: '/home', ...environment },
    exit: (code) => {
      codes.push(code);
    },
    flags,
    write: (line) => {
      written.push(JSON.parse(line));
    },
  });

  const receive = async (message: Readonly<Record<string, unknown>>): Promise<readonly unknown[]> => {
    claude.receive(JSON.stringify(message));
    await Bun.sleep(0);

    return written.splice(0);
  };

  return { codes, receive, say: async (content: unknown, fields = {}) => receive({ type: 'user', message: { role: 'user', content }, ...fields }) };
};

const answerOf = (text: string) => [
  { type: 'assistant', message: { content: [{ type: 'text', text }] } },
  { type: 'result', subtype: 'success', is_error: false, result: text },
];

describe('commands', () => {
  test.each([
    ['echo one two', 'one two'],
    ['env HOME', '/home'],
    ['env MISSING', 'undefined'],
    ['flag model', 'haiku'],
    ['flag resume', 'abc'],
    ['flag missing', 'undefined'],
    ['pid', String(process.pid)],
    ['priority', 'now'],
  ])('%s', async (command, expected) => {
    const claude = createClaude(['--model', 'haiku', '--resume=abc']);

    expect(await claude.say(command, { priority: 'now' })).toMatchObject(answerOf(expected));
  });

  test('content blocks are read as one text', async () => {
    expect(await createClaude().say([{ text: 'echo ' }, { text: 'hi' }])).toMatchObject(answerOf('hi'));
  });

  test('json ends with a structured output', async () => {
    expect(await createClaude().say('json {"a":1}')).toMatchObject([{ type: 'result', structured_output: { a: 1 } }]);
    expect(await createClaude().say('json {"a":1}\n\n# Input')).toMatchObject([{ type: 'result', structured_output: { a: 1 } }]);
  });

  test('raw sends a message as it is', async () => {
    expect(await createClaude().say('raw {"type":"news","text":"a\u{2028}b"}')).toMatchObject([{ type: 'news', text: 'a\u{2028}b' }, { type: 'result' }]);
  });

  test('an unknown command answers nothing', async () => {
    expect(await createClaude().say('dance')).toMatchObject([{ type: 'result', is_error: false }]);
  });

  test('crash ends the program', async () => {
    const claude = createClaude();

    await claude.say('crash');

    expect(claude.codes).toEqual([3]);
  });
});

describe('questions', () => {
  const requestSchema = z.object({ request_id: z.string() });

  const answer = (request: unknown, fields: Readonly<Record<string, unknown>>) => {
    const { request_id: id } = requestSchema.parse(request);

    return { type: 'control_response', response: { request_id: id, ...fields } };
  };

  test.each([
    [{ behavior: 'allow', updatedInput: { command: 'ls -a' } }, 'ran ls -a'],
    [{ behavior: 'deny', message: 'no' }, 'denied: no'],
  ])('run says how it was decided: %p', async (decision, expected) => {
    const claude = createClaude();
    const [request] = await claude.say('run ls');

    expect(request).toMatchObject({ type: 'control_request', request: { subtype: 'can_use_tool', tool_name: 'Bash', input: { command: 'ls' } } });
    expect(await claude.receive(answer(request, { response: decision }))).toMatchObject(answerOf(expected));
  });

  test('an error instead of a decision is a no', async () => {
    const claude = createClaude();
    const [request] = await claude.say('run ls');

    expect(await claude.receive(answer(request, { error: 'broken' }))).toMatchObject(answerOf('denied: broken'));
  });

  test('use of Edit and Write changes the file and says how', async () => {
    const folder = await mkdtemp(path.join(tmpdir(), 'agent-testing-'));
    const file = path.join(folder, 'a.txt');

    const use = async (name: string, input: Readonly<Record<string, unknown>>) => {
      const claude = createClaude();
      const [, request] = await claude.say(`use ${name} ${JSON.stringify({ file_path: file, ...input })}`);

      return claude.receive(answer(request, { response: { behavior: 'allow' } }));
    };

    expect(await use('Write', { content: 'one\ntwo\n' })).toMatchObject([{ type: 'user', tool_use_result: { type: 'create', filePath: file, originalFile: null, content: 'one\ntwo\n' } }, {}, {}]);
    expect(await use('Edit', { old_string: 'two', new_string: '$&2' })).toMatchObject([{ type: 'user', tool_use_result: { filePath: file, originalFile: 'one\ntwo\n', oldString: 'two', newString: '$&2' } }, {}, {}]);
    expect(await Bun.file(file).text()).toBe('one\n$&2\n');
    expect(await use('Write', { content: '' })).toMatchObject([{ type: 'user', tool_use_result: { type: 'update', originalFile: 'one\n$&2\n' } }, {}, {}]);
    await rm(folder, { recursive: true });
  });

  test.each([
    [{ behavior: 'allow', updatedInput: {} }, 'used', false],
    [{ behavior: 'deny', message: 'no' }, 'no', true],
  ])('use calls a tool and says how it ended: %p', async (decision, output, isError) => {
    const claude = createClaude();
    const [call, request] = await claude.say('use Edit {"file_path":"a"}');

    expect(call).toMatchObject({ type: 'assistant', message: { content: [{ type: 'tool_use', name: 'Edit', input: { file_path: 'a' } }] } });
    expect(request).toMatchObject({ request: { subtype: 'can_use_tool', tool_name: 'Edit', input: { file_path: 'a' } } });
    expect(await claude.receive(answer(request, { response: decision }))).toMatchObject([{ type: 'user', message: { content: [{ type: 'tool_result', content: output, is_error: isError }] } }, ...answerOf(`Edit: ${output}`)]);
  });

  test('ask asks for more at once, says the decisions and follows the mode', async () => {
    const claude = createClaude();
    const requests = await claude.say('ask [{"tool_name":"ExitPlanMode","input":{}},{"tool_name":"Edit","input":{},"agent_id":"a"}]');

    expect(requests).toMatchObject([{ request: { tool_name: 'ExitPlanMode' } }, { request: { tool_name: 'Edit', agent_id: 'a' } }]);

    const [plan, edit] = requests;
    const decisions = [
      { behavior: 'allow', updatedPermissions: [{ type: 'setMode', mode: 'acceptEdits' }, { type: 'addRules' }] },
      { behavior: 'deny', message: 'no' },
    ] as const;

    expect(await claude.receive(answer(plan, { response: decisions[0] }))).toEqual([]);
    expect(await claude.receive(answer(edit, { response: decisions[1] }))).toMatchObject([{ permissionMode: 'default' }, { permissionMode: 'acceptEdits' }, ...answerOf(JSON.stringify(decisions))]);
  });

  test('tool says the output of the host, or its error', async () => {
    const claude = createClaude();
    const [first] = await claude.say('tool lookup {"key":"x"}');

    expect(first).toMatchObject({ request: { message: { method: 'tools/call', params: { name: 'lookup', arguments: { key: 'x' } } } } });
    expect(await claude.receive(answer(first, { response: { mcp_response: { result: { content: [{ text: 'found' }] } } } }))).toMatchObject(answerOf('found'));

    const [second] = await claude.say('tool lookup {}');

    expect(await claude.receive(answer(second, { response: { mcp_response: { error: { message: 'gone' } } } }))).toMatchObject(answerOf('gone (error)'));
  });

  test('tools says the list of the host', async () => {
    const claude = createClaude();
    const [request] = await claude.say('tools');

    expect(await claude.receive(answer(request, { response: { mcp_response: { result: { tools: [] } } } }))).toMatchObject(answerOf('{"tools":[]}'));
  });
});

describe('control', () => {
  const control = (request: Readonly<Record<string, unknown>>) => ({ type: 'control_request', request_id: '1', request });
  const responseOf = (response: unknown) => ({ type: 'control_response', response: { subtype: 'success', request_id: '1', response } });

  test('tells its models and takes another one', async () => {
    const claude = createClaude();

    expect(await claude.receive(control({ subtype: 'initialize' }))).toEqual([responseOf({ commands: [], agents: [], models: [{ value: 'fake' }], account: {} })]);
    expect(await claude.receive(control({ subtype: 'set_model', model: 'haiku' }))).toEqual([responseOf({})]);
    expect(await claude.say('echo hi')).toMatchObject([{ message: { model: 'haiku' } }, { type: 'result' }]);
  });

  test('says about itself what it was told and adds the model it does not know', async () => {
    const environment = { STAND_IN_ABOUT: '{"models":[{"value":"opus"}]}' };
    const custom = { value: 'old', displayName: 'old', description: 'Custom model', resolvedModel: 'old' };

    for (const [flag, models] of [
      ['opus', [{ value: 'opus' }]],
      ['old', [{ value: 'opus' }, custom]],
    ] as const) {
      expect(await createClaude(['--model', flag], environment).receive(control({ subtype: 'initialize' }))).toMatchObject([responseOf({ models })]);
    }
  });

  test('a question about the context is not what it was told last', async () => {
    const claude = createClaude();

    await claude.receive(control({ subtype: 'set_model', model: 'haiku' }));
    await claude.receive(control({ subtype: 'get_context_usage' }));

    expect(await claude.say('control')).toMatchObject([{ message: { content: [{ text: expect.stringContaining('set_model') }] } }, { type: 'result' }]);
  });

  test('refuses a model and tells of another mode', async () => {
    const claude = createClaude();

    expect(await claude.receive(control({ subtype: 'set_model', model: 'refused' }))).toMatchObject([{ response: { subtype: 'error' } }]);
    expect(await claude.receive(control({ subtype: 'set_permission_mode', mode: 'plan' }))).toMatchObject([{ type: 'system', subtype: 'status', permissionMode: 'plan' }, responseOf({})]);
  });

  test('a message at once ends the turn without a failure', async () => {
    const claude = createClaude();

    await claude.say('hold', { uuid: '1' });

    const [end, ...rest] = await claude.say('echo hi', { priority: 'now', uuid: '2' });

    expect(end).toMatchObject({ type: 'result', is_error: false, user_message_uuids: ['1'] });
    expect(rest).toMatchObject(answerOf('hi'));
  });

  test('says the last request it got', async () => {
    const claude = createClaude();

    await claude.receive(control({ subtype: 'stop_task', task_id: 't' }));

    const text: unknown = expect.stringContaining('"task_id":"t"');

    expect(await claude.say('control')).toMatchObject([{ message: { content: [{ text }] } }, { type: 'result' }]);
  });

  test.each([
    ['get_usage', { rate_limits: { five_hour: { utilization: 12.5 } } }],
    ['get_task_output', { output: 'line' }],
    ['cancel_async_message', { cancelled: false }],
    ['get_context_usage', { totalTokens: 50, percentage: 25 }],
    ['mcp_status', { mcpServers: [{ name: 'docs', status: 'failed' }] }],
    ['rewind_files', { canRewind: true, filesChanged: ['a.txt'] }],
  ])('answers %s', async (subtype, response) => {
    expect(await createClaude().receive(control({ subtype }))).toMatchObject([responseOf(response)]);
  });

  test('an interruption ends the turn and takes the question back', async () => {
    const claude = createClaude();

    expect(await claude.say('hold')).toMatchObject([{ message: { content: [{ text: 'holding' }] } }]);
    expect(await claude.receive(control({ subtype: 'interrupt' }))).toMatchObject([{ type: 'control_response' }, { type: 'result', is_error: true }]);

    await claude.say('run ls');

    expect(await claude.receive(control({ subtype: 'interrupt' }))).toMatchObject([{ type: 'control_response' }, { type: 'control_cancel_request' }, { type: 'result', is_error: true }]);
  });

  test('a message for the turn goes in after a tool and the end names it', async () => {
    const claude = createClaude();
    const [request] = await claude.say('run ls', { uuid: '1' });
    const { request_id: id } = z.object({ request_id: z.string() }).parse(request);

    expect(await claude.say('echo hi', { priority: 'next', uuid: '2' })).toEqual([]);

    expect(await claude.receive({ type: 'control_response', response: { request_id: id, response: { behavior: 'deny', message: 'no' } } })).toMatchObject([
      { type: 'command_lifecycle', command_uuid: '2', state: 'started' },
      { type: 'assistant' },
      { type: 'result', user_message_uuid: '1', user_message_uuids: ['1', '2'] },
    ]);
  });

  test('a message for the turn has a turn of its own when no tool runs', async () => {
    const claude = createClaude();

    expect(await claude.say('echo hi', { priority: 'next', uuid: '3' })).toMatchObject([{ command_uuid: '3', state: 'started' }, ...answerOf('hi')]);
  });

  test('messages that have not begun are taken back, one or all', async () => {
    const claude = createClaude();

    await claude.say('hold', { uuid: '1' });

    for (const uuid of ['2', '3', '4']) {
      await claude.say('echo hi', { priority: 'next', uuid });
    }

    const cancelled = (uuid: string) => ({ type: 'command_lifecycle', command_uuid: uuid, state: 'cancelled' });

    expect(await claude.receive(control({ subtype: 'cancel_async_message', message_uuid: '3' }))).toMatchObject([cancelled('3'), responseOf({ cancelled: true })]);
    expect(await claude.receive(control({ subtype: 'cancel_async_message', message_uuid: '1' }))).toMatchObject([responseOf({ cancelled: false })]);
    expect(await claude.receive(control({ subtype: 'interrupt', cancel_queued: true }))).toMatchObject([cancelled('2'), cancelled('4'), responseOf({ still_queued: [], cancelled: ['2', '4'] }), { type: 'result', is_error: true }]);
  });

  test('an interruption alone leaves the messages that wait', async () => {
    const claude = createClaude();

    await claude.say('hold', { uuid: '1' });
    await claude.say('echo hi', { uuid: '2' });

    expect(await claude.receive(control({ subtype: 'interrupt' }))).toMatchObject([responseOf({ still_queued: ['2'] }), { type: 'result', is_error: true }, ...answerOf('hi')]);
  });

  test('it speaks outside of a turn once a file is there', async () => {
    const folder = await mkdtemp(path.join(tmpdir(), 'agent-testing-'));
    const claude = createClaude();

    expect(await claude.say(`when ${folder}/go [{"type":"news"}]`)).toMatchObject(answerOf('waiting'));
    expect(await claude.receive({ type: 'nothing' })).toEqual([]);
    await Bun.write(`${folder}/go`, '');
    await Bun.sleep(50);
    expect(await claude.receive({ type: 'nothing' })).toMatchObject([{ type: 'news' }]);
    await rm(folder, { recursive: true });
  });

  test('a text comes in pieces until it is interrupted', async () => {
    const claude = createClaude();
    const piece = (text: string) => ({ type: 'stream_event', event: { delta: { text } } });

    expect(await claude.say('write one two')).toMatchObject([{ event: { type: 'message_start' } }, piece('one'), piece(' two')]);
    expect(await claude.receive(control({ subtype: 'interrupt' }))).toMatchObject([{ type: 'control_response' }, { type: 'result', is_error: true, terminal_reason: 'aborted_streaming' }]);
  });

  test('ignores what it does not know', async () => {
    const claude = createClaude();

    expect(await claude.receive({ type: 'news' })).toEqual([]);
    expect(await claude.receive(control({ subtype: 'news' }))).toEqual([responseOf({})]);
  });
});
