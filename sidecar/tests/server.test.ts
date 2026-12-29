import { describe, expect, test } from 'bun:test';
import { mkdtemp, rm } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import path from 'node:path';
import { Readable } from 'node:stream';
import { z } from 'zod';
import { Peer, readLines } from '#rpc';
import type { Message } from '#testing';
import { Host } from '#testing';

const TOOLS = [{ name: 'lookup', description: 'Finds a value', inputSchema: { type: 'object', properties: { key: { type: 'string' } } } }];

const openHost = async (fields: Parameters<Host['open']>[0] = {}): Promise<Host> => {
  const host = new Host();

  await host.open(fields);

  return host;
};

const ask = async (host: Host, content: unknown): Promise<string> => {
  await host.send(content);

  return host.waitText();
};

const errorOf = ({ error }: Message): unknown => error;

describe('protocol', () => {
  test('introduces itself with the version of the installed SDK', async () => {
    await using host = new Host();

    const dependenciesSchema = z.object({ '@anthropic-ai/claude-agent-sdk': z.string() });
    const manifestSchema = z.object({ dependencies: dependenciesSchema });
    const manifest: unknown = await Bun.file(path.join(import.meta.dirname, '../package.json')).json();
    const { dependencies } = manifestSchema.parse(manifest);
    const { result } = await host.request('initialize', { protocolVersion: 1 });

    expect(result).toEqual({ protocolVersion: 1, version: '0.1.0', sdkVersion: dependencies['@anthropic-ai/claude-agent-sdk'] });
  });

  test('refuses another version', async () => {
    await using host = new Host();

    expect(errorOf(await host.request('initialize', { protocolVersion: 2 }))).toEqual({ code: -32602, message: 'The sidecar speaks version 1 of the protocol, not 2' });
  });

  test.each([
    ['unheard/of', {}, 'Unknown method: unheard/of'],
    ['sdk/call', { method: 'query' }, 'Unknown method of the SDK: query'],
    ['sdk/call', { method: 'constructor' }, 'Unknown method of the SDK: constructor'],
  ])('does not know %s %p', async (method, params, message) => {
    await using host = new Host();

    expect(errorOf(await host.request(method, params))).toEqual({ code: -32601, message });
  });

  test('says what is wrong with the parameters', async () => {
    await using host = new Host();

    expect(errorOf(await host.request('session/open', { session: 5 }))).toEqual({ code: -32602, message: '✖ Invalid input: expected string, received number\n  → at session' });
    expect(errorOf(await host.request('initialize', undefined))).toMatchObject({ code: -32602 });
  });

  test('refuses what is not JSON or JSON-RPC and goes on', async () => {
    await using host = new Host();

    host.write('{');
    host.write('42');
    host.write('{"id":{},"method":"initialize"}');
    await host.request('initialize', { protocolVersion: 1 });

    expect(host.received[1]?.error?.message).toBe('Not a JSON-RPC message');
    expect(host.received.map(({ error, id }) => [id, error?.code])).toEqual([
      [null, -32700],
      [null, -32600],
      [null, -32600],
      [1, undefined],
    ]);
  });

  test('does not answer empty lines, notifications and answers nobody waits for', async () => {
    await using host = new Host();

    host.write('');
    host.write('  ');
    host.write('{"method":"initialize"}');
    host.write('{"id":99,"result":"late"}');
    host.write('{"id":99,"error":{"code":1,"message":"late"}}');
    await host.request('initialize', { protocolVersion: 1 });

    expect(host.received).toHaveLength(1);
  });

  test('answers a request with the id it came with', async () => {
    await using host = new Host();

    host.write('{"id":"text","method":"initialize","params":{"protocolVersion":1}}');

    expect(await host.wait(({ id }) => id === 'text')).toMatchObject({ result: { protocolVersion: 1 } });
  });

  test('a line ends only with a new line, the last one also with the end', async () => {
    const encoder = new TextEncoder();
    const bytes = encoder.encode('a\u{2028}b\u{2029}c\rd\n\nž');

    const readBy = async (size: number): Promise<readonly string[]> => {
      const count = Math.ceil(bytes.length / size);
      const chunks = Array.from({ length: count }, (_, index) => bytes.subarray(index * size, (index + 1) * size));

      return Array.fromAsync(readLines(Readable.from(chunks)));
    };

    for (const size of [1, 2, 3, 100]) {
      expect(await readBy(size)).toEqual(['a\u{2028}b\u{2029}c\rd', '', 'ž']);
    }

    const ended = Readable.from([encoder.encode('a\n')]);

    expect(await Array.fromAsync(readLines(ended))).toEqual(['a']);
  });

  test('nobody answers a request once the host is gone', async () => {
    const input = Promise.withResolvers<undefined>();

    const lines = async function* (): AsyncGenerator<string> {
      await input.promise;
      yield '';
    };

    const written: string[] = [];

    const peer = new Peer((line) => {
      written.push(line);
    });

    const served = peer.serve(lines(), new Map());
    const pending = peer.request('early', {});

    input.resolve(undefined);

    await expect(pending).rejects.toThrow('The host is gone');
    await served;
    await expect(peer.request('late', {})).rejects.toThrow('The host is gone');
    peer.notify('late', {});
    expect(written).toHaveLength(1);
  });

  test('a request is taken back only while it waits', async () => {
    const written: unknown[] = [];

    const peer = new Peer((line) => {
      written.push(JSON.parse(line));
    });

    const answers = Promise.withResolvers<undefined>();

    const lines = async function* (): AsyncGenerator<string> {
      yield '{"id":1,"result":"yes"}';
      await answers.promise;
      yield '{"id":2,"result":"late"}';
    };

    const [first, second] = [new AbortController(), new AbortController()];
    const answered = peer.request('first', {}, first.signal);
    const cancelled = peer.request('second', {}, second.signal);
    const served = peer.serve(lines(), new Map());

    expect(await answered).toBe('yes');
    first.abort();
    second.abort();
    await expect(cancelled).rejects.toThrow('The request was cancelled');
    await expect(peer.request('third', {}, first.signal)).rejects.toThrow();
    answers.resolve(undefined);
    await served;

    expect(written).toEqual([
      { jsonrpc: '2.0', id: 1, method: 'first', params: {} },
      { jsonrpc: '2.0', id: 2, method: 'second', params: {} },
      { jsonrpc: '2.0', method: '$/cancelRequest', params: { id: 2 } },
    ]);
  });

  test('reads stored conversations and passes on an error of the SDK', async () => {
    // Out of any repository: in one, the SDK lists the conversations of all its worktrees.
    const dir = await mkdtemp(path.join(tmpdir(), 'agent-server-'));

    await using host = new Host();

    const listed = await host.request('sdk/call', { method: 'listSessions', args: [{ dir, limit: 1 }] });
    const renamed = await host.request('sdk/call', { method: 'renameSession', args: ['not an id', 'title'] });

    await rm(dir, { recursive: true });

    expect(listed.result).toEqual([]);
    expect(renamed.error?.code).toBe(-32000);
  });
});

describe('open', () => {
  test('tells about Claude Code', async () => {
    await using host = new Host();

    expect(await host.open()).toMatchObject({ result: { models: [{ value: 'fake' }] } });
  });

  test.each(['abortController', 'canUseTool', 'hooks', 'onElicitation', 'onUserDialog', 'sessionStore', 'spawnClaudeCodeProcess', 'stderr'])('refuses the option %s, which cannot be JSON', async (name) => {
    await using host = new Host();

    expect(errorOf(await host.open({ options: { [name]: {} } }))).toEqual({ code: -32602, message: `✖ The option "${name}" cannot be sent as JSON\n  → at options` });
  });

  test.each([{ session: '' }, { tools: [{ ...TOOLS[0], name: '' }] }, { tools: [{ ...TOOLS[0], inputSchema: { type: 'string' } }] }, { asksPermission: 'yes' }])('refuses %p', async (fields) => {
    await using host = new Host();

    expect(errorOf(await host.open(fields))).toMatchObject({ code: -32602 });
  });

  test('options reach Claude Code', async () => {
    await using host = await openHost({ options: { model: 'haiku' } });

    expect(await ask(host, 'flag model')).toBe('haiku');
  });

  test('an older conversation is resumed', async () => {
    const resume = '22222222-2222-4222-8222-222222222222';

    await using host = await openHost({ options: { resume } });

    await host.send('echo hi');

    expect(await host.waitResult()).toMatchObject({ session_id: resume });
  });

  test('env adds to the environment of the sidecar', async () => {
    await using host = await openHost({ options: { env: { ADDED: 'yes' } } });

    await host.send('env ADDED');
    await host.send('env PATH');

    expect([await host.waitText('a', 0), await host.waitText('a', 1)]).toEqual(['yes', String(process.env.PATH)]);
  });

  test('a name is taken only while its session is open', async () => {
    await using host = await openHost();

    expect(errorOf(await host.open())).toEqual({ code: -32602, message: 'Already open: a' });

    await host.request('session/close', { session: 'a' });

    expect(errorOf(await host.open())).toBeUndefined();
  });

  test('refuses a Claude Code that ends before it says anything', async () => {
    await using host = new Host();

    expect(errorOf(await host.open({ options: { pathToClaudeCodeExecutable: '/usr/bin/true' } }))).toMatchObject({ code: -32000 });
  });

  test('refuses a session that cannot start, its name stays free', async () => {
    await using host = new Host();

    expect(errorOf(await host.open({ options: { env: { STAND_IN_REFUSES: '1' } } }))).toMatchObject({ code: -32000 });
    expect(host.received.some(({ method }) => method === 'session/closed')).toBe(false);
    expect(errorOf(await host.open())).toBeUndefined();
  });
});

describe('send', () => {
  test('passes on the messages of the SDK', async () => {
    const uuid = '11111111-1111-4111-8111-111111111111';

    await using host = await openHost();

    const sent = await host.request('session/send', { session: 'a', content: 'echo hello', uuid });

    expect(sent.result).toEqual({ uuid });
    expect(await host.waitText()).toBe('hello');
    expect(await host.waitResult()).toMatchObject({ subtype: 'success', total_cost_usd: 0.01 });
  });

  test('makes up a uuid when there is none', async () => {
    await using host = await openHost();

    const { result } = await host.send('echo hi');

    expect(z.object({ uuid: z.uuid() }).safeParse(result).success).toBe(true);
  });

  test('takes content blocks', async () => {
    await using host = await openHost();

    expect(await ask(host, [{ type: 'text', text: 'echo blocks' }])).toBe('blocks');
  });

  test.each(['a\u{2028}b\u{2029}c', 'a\nb\r\nc', '\0 "quoted" \\ 🦭', 'long '.repeat(100000).trim()])('a text comes back as it was: %#', async (text) => {
    await using host = await openHost();

    expect(await ask(host, `echo ${text}`)).toBe(text);
  });

  test.each([
    ['cut \u{D83D}', 'cut \u{FFFD}'],
    [String.raw`typed \ud83d`, String.raw`typed \ud83d`],
  ])('half of a character does not break the message: %j', async (text, expected) => {
    await using host = await openHost();

    expect(await ask(host, `echo ${text}`)).toBe(expected);
    expect(JSON.stringify(host.received)).not.toMatch(/[^\\]\\ud83d/v);
  });

  test('answers messages one after another', async () => {
    await using host = await openHost();

    await Promise.all([host.send('echo one'), host.send('echo two'), host.send('echo three')]);
    await host.waitResult('a', 2);

    expect([await host.waitText('a', 0), await host.waitText('a', 1), await host.waitText('a', 2)]).toEqual(['one', 'two', 'three']);
  });

  test('passes on the priority', async () => {
    await using host = await openHost();

    await host.request('session/send', { session: 'a', content: 'priority', priority: 'now' });
    await host.request('session/send', { session: 'a', content: 'priority', priority: 'next' });
    await host.request('session/send', { session: 'a', content: 'priority', priority: 'later' });
    await host.send('priority');

    expect([await host.waitText('a', 0), await host.waitText('a', 1), await host.waitText('a', 2), await host.waitText('a', 3)]).toEqual(['now', 'next', 'later', 'undefined']);
  });

  test('passes on the structured output', async () => {
    await using host = await openHost();

    await host.send('json {"count":2}');

    expect(await host.waitResult()).toMatchObject({ structured_output: { count: 2 } });
  });

  test.each([
    [{}, 'Expected a text or content blocks'],
    [{ content: [] }, 'Expected a text or content blocks'],
    [{ content: [{ text: 'no type' }] }, 'Expected a text or content blocks'],
    [{ content: 'x', uuid: '1' }, 'Expected a UUID'],
    [{ content: 'x', priority: 'soon' }, 'Invalid option'],
  ])('refuses %p', async (fields, message) => {
    await using host = new Host();

    const { error } = await host.request('session/send', { session: 'a', ...fields });

    expect(error?.code).toBe(-32602);
    expect(error?.message).toContain(message);
  });
});

describe('permissions', () => {
  const askToRun = async (): Promise<{ readonly host: Host; readonly request: Message }> => {
    const host = await openHost({ asksPermission: true });

    await host.send('run ls');

    return { host, request: await host.waitMethod('session/permission') };
  };

  test('the host is asked and its decision passed on', async () => {
    const { host: opened, request } = await askToRun();

    await using host = opened;

    host.answer(request, { behavior: 'allow', updatedInput: { command: 'ls -a' } });

    expect(request.params).toMatchObject({ session: 'a', toolName: 'Bash', input: { command: 'ls' }, suggestions: [] });
    expect(request.params).toHaveProperty('toolUseID');
    expect(request.params).not.toHaveProperty('signal');
    expect(await host.waitText()).toBe('ran ls -a');
  });

  test('Claude learns why it may not', async () => {
    const { host: opened, request } = await askToRun();

    await using host = opened;

    host.answer(request, { behavior: 'deny', message: 'not today' });

    expect(await host.waitText()).toBe('denied: not today');
  });

  test('an answer that makes no sense or an error allows nothing', async () => {
    const { host: opened, request } = await askToRun();

    await using host = opened;

    host.answer(request, { behavior: 'deny' });

    expect(await host.waitText()).toStartWith('denied: ');

    await host.send('run ls');

    const { id } = await host.waitMethod('session/permission', 1);

    host.write(JSON.stringify({ id, error: { code: 1, message: 'broken' } }));

    expect(await host.waitText('a', 1)).toContain('broken');
  });

  test('without a host to ask, Claude Code knows that nobody will answer', async () => {
    await using host = await openHost();

    expect(await ask(host, 'flag permission-prompts')).toBe('none');

    await host.send('run ls');

    expect(await host.waitText('a', 1)).toStartWith('denied: ');
    expect(host.received.some(({ method }) => method === 'session/permission')).toBe(false);
  });

  test('a question is taken back when the turn is interrupted', async () => {
    const { host: opened, request } = await askToRun();

    await using host = opened;

    await host.request('session/call', { session: 'a', method: 'interrupt' });

    expect(await host.waitMethod('$/cancelRequest')).toMatchObject({ params: { id: request.id } });
    expect(await host.waitResult()).toMatchObject({ is_error: true });
  });

  test('a question is taken back when the session is closed', async () => {
    const { host: opened, request } = await askToRun();

    await using host = opened;

    await host.request('session/close', { session: 'a' });

    expect(await host.waitMethod('$/cancelRequest')).toMatchObject({ params: { id: request.id } });
  });
});

describe('forms of MCP servers', () => {
  test('are filled in by the host', async () => {
    await using host = await openHost({ asksInput: true });

    await host.send('form');

    const request = await host.waitMethod('session/elicitation');

    host.answer(request, { action: 'accept', content: { name: 'Ada' } });

    expect(request.params).toMatchObject({ session: 'a', serverName: 'docs', message: 'Who are you?', requestedSchema: { type: 'object' } });
    expect(JSON.parse(await host.waitText())).toMatchObject({ action: 'accept', content: { name: 'Ada' } });
  });

  test.each(['decline', 'cancel'])('may end with %s', async (action) => {
    await using host = await openHost({ asksInput: true });

    await host.send('form');
    host.answer(await host.waitMethod('session/elicitation'), { action });

    expect(JSON.parse(await host.waitText())).toMatchObject({ action });
  });

  test('are declined when nobody fills them in', async () => {
    await using host = await openHost();

    expect(await ask(host, 'form')).toContain('decline');
    expect(host.received.some(({ method }) => method === 'session/elicitation')).toBe(false);
  });

  test('an answer that makes no sense is an error for the server', async () => {
    await using host = await openHost({ asksInput: true });

    await host.send('form');
    host.answer(await host.waitMethod('session/elicitation'), { action: 'maybe' });

    expect(await host.waitText()).toContain('Expected an ElicitationResult of the SDK');
  });

  test('are taken back when the session is closed', async () => {
    await using host = await openHost({ asksInput: true });

    await host.send('form');

    const { id } = await host.waitMethod('session/elicitation');

    await host.request('session/close', { session: 'a' });

    expect(await host.waitMethod('$/cancelRequest')).toMatchObject({ params: { id } });
  });
});

describe('tools of the host', () => {
  test('are offered with their JSON Schema and loaded from the start', async () => {
    await using host = await openHost({ tools: TOOLS });

    const list: unknown = JSON.parse(await ask(host, 'tools'));

    expect(list).toEqual({ tools: [{ ...TOOLS[0], _meta: { 'anthropic/alwaysLoad': true } }] });
  });

  test('are missing when there are none', async () => {
    await using host = await openHost();

    await host.send('tools');

    expect(await host.waitResult()).toMatchObject({ is_error: true });
  });

  test('are called, an output can be an error', async () => {
    await using host = await openHost({ tools: TOOLS });

    await host.send('tool lookup {"key":"x"}');

    const first = await host.waitMethod('session/tool');

    host.answer(first, { text: 'found' });
    await host.send('tool lookup {}');
    host.answer(await host.waitMethod('session/tool', 1), { text: 'missing', isError: true });

    expect(first.params).toEqual({ session: 'a', name: 'lookup', input: { key: 'x' } });
    expect([await host.waitText('a', 0), await host.waitText('a', 1)]).toEqual(['found', 'missing (error)']);
  });

  test('an output that makes no sense is an error for Claude', async () => {
    await using host = await openHost({ tools: TOOLS });

    await host.send('tool lookup {}');
    host.answer(await host.waitMethod('session/tool'), { wrong: 1 });

    expect(await host.waitText()).toEndWith('(error)');
  });

  test('a call is taken back when the session is closed', async () => {
    await using host = await openHost({ tools: TOOLS });

    await host.send('tool lookup {}');

    const { id } = await host.waitMethod('session/tool');

    await host.request('session/close', { session: 'a' });

    expect(await host.waitMethod('$/cancelRequest')).toMatchObject({ params: { id } });
  });

  test('leave the other MCP servers in place', async () => {
    const mcpServers = { other: { type: 'http', url: 'http://127.0.0.1:1' } };

    await using host = await openHost({ tools: TOOLS, options: { mcpServers, mcpServersDelivery: 'argv' } });

    const config: unknown = JSON.parse(await ask(host, 'flag mcp-config'));

    await host.send('tools');

    expect(config).toEqual({ mcpServers });
    expect(await host.waitText('a', 1)).toContain('lookup');
  });
});

describe('call', () => {
  test('changes the running conversation', async () => {
    await using host = await openHost();

    await host.request('session/call', { session: 'a', method: 'setModel', args: ['haiku'] });
    await host.send('echo hi');

    expect(await host.waitMessage('assistant')).toMatchObject({ message: { model: 'haiku' } });
  });

  test('returns the result of the SDK', async () => {
    await using host = await openHost();

    const { result } = await host.request('session/call', { session: 'a', method: 'supportedModels' });

    expect(result).toEqual([{ value: 'fake' }]);
  });

  test.each([
    'accountInfo',
    'applyFlagSettings',
    'backgroundTasks',
    'getContextUsage',
    'initializationResult',
    'interrupt',
    'mcpServerStatus',
    'reconnectMcpServer',
    'rewindFiles',
    'setMaxThinkingTokens',
    'setModel',
    'setPermissionMode',
    'stopTask',
    'supportedAgents',
    'supportedCommands',
    'supportedModels',
    'toggleMcpServer',
    'usage_EXPERIMENTAL_MAY_CHANGE_DO_NOT_RELY_ON_THIS_API_YET',
  ])('reaches %s', async (method) => {
    await using host = await openHost({ options: { enableFileCheckpointing: true } });

    expect(errorOf(await host.request('session/call', { session: 'a', method, args: ['x'] }))).toBeUndefined();
  });

  test('arguments may be missing', async () => {
    await using host = await openHost();

    await host.request('session/call', { session: 'a', method: 'setModel' });

    expect(JSON.parse(await ask(host, 'control'))).toEqual({ subtype: 'set_model', model: 'default' });
  });

  test.each([
    ['cancelAsyncMessage', true],
    ['getTaskOutput', { output: 'line', total_bytes: 9000, truncated: true }],
  ])('the SDK still has %s, which its types do not show', async (method, expected) => {
    await using host = await openHost();

    const { result } = await host.request('session/call', { session: 'a', method, args: ['id'] });

    expect(result).toEqual(expected);
  });

  test.each(['close', 'next', 'constructor', 'toString'])('does not reach %s', async (method) => {
    await using host = await openHost();

    expect(errorOf(await host.request('session/call', { session: 'a', method }))).toEqual({ code: -32601, message: `Unknown method of a session: ${method}` });
  });
});

describe('the end', () => {
  const isRunning = (pid: number): boolean => {
    try {
      return process.kill(pid, 0);
    } catch {
      return false;
    }
  };

  test('closing in the middle of a turn is not an error', async () => {
    await using host = await openHost();

    await ask(host, 'hold');

    expect(await host.request('session/close', { session: 'a' })).toMatchObject({ result: null });
    expect(await host.waitMethod('session/closed')).toMatchObject({ params: { session: 'a' } });
    expect(host.received.some(({ params }) => 'error' in params)).toBe(false);
  });

  test.each([
    ['session/send', { content: 'echo late' }],
    ['session/call', { method: 'interrupt' }],
    ['session/close', {}],
  ])('%s does not know a closed session', async (method, params) => {
    await using host = await openHost();

    await host.request('session/close', { session: 'a' });

    expect(errorOf(await host.request(method, { session: 'a', ...params }))).toEqual({ code: -32001, message: 'Unknown session: a' });
  });

  test('sessions run side by side and a crash ends only its own', async () => {
    await using host = await openHost();

    await host.open({ session: 'b' });
    await host.send('hold', 'b');
    await host.send('crash');

    const { params } = await host.waitMethod('session/closed');

    expect(params).toMatchObject({ session: 'a' });
    expect(String(params.error)).toContain('3');
    expect(await host.waitText('b')).toBe('holding');
  });

  test('the processes of Claude Code end when the host leaves', async () => {
    const pids: number[] = [];

    {
      await using host = await openHost();

      await host.open({ session: 'b' });
      await Promise.all([host.send('pid'), host.send('pid', 'b')]);
      pids.push(Number(await host.waitText('a')), Number(await host.waitText('b')));
    }

    while (pids.some((pid) => isRunning(pid))) {
      await Bun.sleep(5);
    }

    expect(pids.filter((pid) => pid > 0)).toHaveLength(2);
  });
});
