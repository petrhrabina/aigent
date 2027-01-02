/**
 * Paid tests over the real Claude Code, run them with `task sidecar:claude:e2e`, which hides the managed settings of this computer from them. They check only what `StandInClaude` cannot prove, each in one short conversation with the cheapest settings and nothing from this computer: no settings, no MCP servers and no tools unless a test adds them.
 *
 * @module ClaudeE2e
 */

import { afterAll, expect, test } from 'bun:test';
import { mkdtemp, realpath, rm } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import path from 'node:path';
import { z } from 'zod';
import { Host } from '#testing';

const costs: number[] = [];

const openWorld = async () => {
  const temporary = await realpath(tmpdir());
  const cwd = await mkdtemp(path.join(temporary, 'agent-e2e-'));
  const systemPrompt = 'You are used in an automated test. Do exactly what you are told, in few words.';
  const pathToClaudeCodeExecutable = Bun.which('claude') ?? undefined;
  const host = new Host({ pathToClaudeCodeExecutable, cwd, model: 'haiku', effort: 'low', maxTurns: 5, maxBudgetUsd: 0.1, systemPrompt, settingSources: [], strictMcpConfig: true, tools: [], persistSession: false, permissionMode: 'default' });

  const textSchema = z.object({ type: z.literal('text'), text: z.string() }).transform(({ text }) => `Claude: ${text}`);
  const toolSchema = z.object({ type: z.literal('tool_use'), name: z.string(), input: z.unknown() }).transform(({ input, name }) => `tool ${name} ${JSON.stringify(input)}`);
  const blocksSchema = z.array(z.union([textSchema, toolSchema, z.unknown().transform(() => '')]));
  const answerSchema = z.object({ message: z.object({ type: z.literal('assistant'), message: z.object({ content: blocksSchema }) }) }).transform(({ message }) => message.message.content);
  const endSchema = z.object({ message: z.object({ type: z.literal('result'), subtype: z.string(), num_turns: z.number(), total_cost_usd: z.number() }) }).transform(({ message }) => [`${message.subtype}, ${String(message.num_turns)} turns, ${message.total_cost_usd.toFixed(4)} USD so far`]);
  const questionSchema = z.object({ toolName: z.string() }).transform(({ toolName }) => [`asks for a permission to use ${toolName}`]);
  const lineSchema = z.union([answerSchema, endSchema, questionSchema]);
  let logged = 0;

  const log = (): void => {
    const lines = host.received.slice(logged).flatMap(({ params }) => lineSchema.safeParse(params).data ?? []);

    logged = host.received.length;
    process.stderr.write(
      lines
        .filter((line) => line !== '')
        .map((line) => `  ${line.replaceAll('\n', ' ').slice(0, 150)}\n`)
        .join(''),
    );
  };

  const timer = setInterval(log, 100);

  return {
    cwd,
    host,
    ask: async (text: string, session = 'a', index = 0) => {
      await host.send(text, session);

      return host.waitResult(session, index);
    },
    open: async (fields: Parameters<Host['open']>[0] = {}): Promise<unknown> => {
      const { error, result } = await host.open(fields);

      if (error !== undefined) {
        throw new Error(error.message);
      }

      return result;
    },
    [Symbol.asyncDispose]: async (): Promise<void> => {
      await host[Symbol.asyncDispose]();
      clearInterval(timer);
      log();
      await rm(cwd, { recursive: true, force: true });

      const resultSchema = z.object({ type: z.literal('result'), total_cost_usd: z.number() });
      const messageSchema = z.object({ session: z.string(), message: resultSchema });
      const totals = new Map(host.received.flatMap(({ params }) => messageSchema.safeParse(params).data ?? []).map(({ message, session }) => [session, message.total_cost_usd]));

      costs.push(...totals.values());
    },
  };
};

afterAll(() => {
  const spent = costs.reduce((sum, cost) => sum + cost, 0);

  process.stderr.write(`\nSpent ${spent.toFixed(4)} USD\n`);
});

test('answers with the chosen model and remembers the conversation', async () => {
  const aboutSchema = z.object({ models: z.array(z.unknown()) });

  await using world = await openWorld();

  const about = await world.open();
  const first = await world.ask('Remember the word "walrus". Reply only with OK.');
  const { message } = await world.host.waitMessage('assistant');
  const second = await world.ask('Which word was it? Reply only with the word.', 'a', 1);

  expect(aboutSchema.parse(about).models).not.toBeEmpty();
  expect(first).toMatchObject({ subtype: 'success', is_error: false });
  expect(first.total_cost_usd).toBeGreaterThan(0);
  expect(z.object({ model: z.string() }).parse(message).model).toContain('haiku');
  expect(second.result.toLowerCase()).toContain('walrus');
});

test('returns an output of the given schema', async () => {
  const schema = { type: 'object', properties: { sum: { type: 'integer' } }, required: ['sum'], additionalProperties: false };

  await using world = await openWorld();

  await world.open({ options: { outputFormat: { type: 'json_schema', schema } } });

  expect(await world.ask('What is 2 + 3?')).toMatchObject({ structured_output: { sum: 5 } });
});

test('calls a tool of the host and reads its output', async () => {
  const inputSchema = { type: 'object', properties: { city: { type: 'string' } }, required: ['city'] };

  await using world = await openWorld();

  const { host } = world;

  await world.open({ options: { allowedTools: ['mcp__host__get_code'] }, tools: [{ name: 'get_code', description: 'Returns the code of a city', inputSchema }] });
  await host.send('Call get_code for the city Brno and reply only with the code.');

  const request = await host.waitMethod('session/tool');

  host.answer(request, { text: 'XK-4917' });

  const { result } = await host.waitResult();

  expect(request.params).toEqual({ session: 'a', name: 'get_code', input: { city: 'Brno' } });
  expect(result).toContain('XK-4917');
});

test('writes a file only when the host allows it', async () => {
  await using world = await openWorld();

  const { cwd, host } = world;
  const instruct = (file: string): string => `Use Write once to create ${file} with the text "hi". If it is denied, do not try again.`;
  const denied = path.join(cwd, 'denied.txt');
  const allowed = path.join(cwd, 'allowed.txt');

  await world.open({ asksPermission: true, options: { tools: ['Write'] } });
  await host.send(instruct(denied));

  const first = await host.waitMethod('session/permission');

  host.answer(first, { behavior: 'deny', message: 'The user said no' });
  await host.waitResult();
  await host.send(instruct(allowed));

  const second = await host.wait(({ method, params }) => method === 'session/permission' && JSON.stringify(params.input).includes('allowed.txt'));

  host.answer(second, { behavior: 'allow', updatedInput: second.params.input });
  await host.waitResult('a', 1);

  const written = await Bun.file(allowed).text();

  expect(first.params).toMatchObject({ toolName: 'Write' });
  expect(await Bun.file(denied).exists()).toBe(false);
  expect(written.trim()).toBe('hi');
});

test('asks the user a question and gets the answer', async () => {
  const questionSchema = z.object({ question: z.string() });
  const inputSchema = z.looseObject({ questions: z.array(questionSchema).min(1) });

  await using world = await openWorld();

  const { host } = world;

  await world.open({ asksPermission: true, options: { tools: ['AskUserQuestion'] } });
  await host.send('Use AskUserQuestion to ask me one question: which colour I want, red or blue. Then reply only with my choice.');

  const request = await host.waitMethod('session/permission');
  const input = inputSchema.parse(request.params.input);
  const answers = Object.fromEntries(input.questions.map(({ question }) => [question, 'Blue']));

  host.answer(request, { behavior: 'allow', updatedInput: { ...input, answers } });

  const { result } = await host.waitResult();

  expect(request.params).toMatchObject({ toolName: 'AskUserQuestion' });
  expect(result.toLowerCase()).toContain('blue');
});

test('stops in the middle of an answer and goes on', async () => {
  await using world = await openWorld();

  const { host } = world;

  await world.open({ options: { includePartialMessages: true } });
  await host.send('Count from 1 to 500, each number on its own line.');
  await host.waitMessage('stream_event');

  const { error } = await host.request('session/call', { session: 'a', method: 'interrupt' });

  await host.waitResult();

  const { result } = await world.ask('Forget the counting. Reply only with the word "ready".', 'a', 1);

  expect(error).toBeUndefined();
  expect(result.toLowerCase()).toContain('ready');
});

test('stores a conversation, resumes it and deletes it', async () => {
  await using world = await openWorld();

  const { cwd, host } = world;

  const list = async (): Promise<unknown> => {
    const { result } = await host.request('sdk/call', { method: 'listSessions', args: [{ dir: cwd }] });

    return result;
  };

  await world.open({ options: { persistSession: true } });

  const { session_id: id } = await world.ask('Remember the number 7319. Reply only with OK.');

  try {
    await host.request('session/close', { session: 'a' });

    expect(await list()).toMatchObject([{ sessionId: id }]);

    await world.open({ session: 'b', options: { persistSession: true, resume: id } });

    const { result } = await world.ask('Which number was it? Reply only with the number.', 'b');

    expect(result).toContain('7319');
  } finally {
    await host.request('session/close', { session: 'b' });
    await host.request('sdk/call', { method: 'deleteSession', args: [id, { dir: cwd }] });
  }

  expect(await list()).toEqual([]);
});
