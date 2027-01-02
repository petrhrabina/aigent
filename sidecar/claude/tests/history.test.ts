import { afterAll, beforeAll, expect, test } from 'bun:test';
import { mkdir, mkdtemp, realpath, rm } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import path from 'node:path';
import { z } from 'zod';
import { Host } from '#testing';

const SESSION = '55555555-5555-4555-8555-555555555555';

const { CLAUDE_CONFIG_DIR: original } = process.env;

const temporary = await realpath(tmpdir());

const folder = await mkdtemp(path.join(temporary, 'agent-history-'));

const idOf = (name: string): string => `00000000-0000-4000-8000-${Buffer.from(name).toString('hex').padStart(12, '0')}`;

const say = (type: 'assistant' | 'user', text: string, parent: null | string, fields = {}) => ({
  type,
  uuid: idOf(text),
  parentUuid: parent === null ? null : idOf(parent),
  sessionId: SESSION,
  isSidechain: false,
  timestamp: '2026-01-02T03:04:05.678Z',
  message: { role: type, content: type === 'user' ? text : [{ type: 'text', text }] },
  ...fields,
});

const compact = (name: string, last: string, tail = last) => ({
  type: 'system',
  subtype: 'compact_boundary',
  uuid: idOf(name),
  parentUuid: null,
  logicalParentUuid: idOf(last),
  sessionId: SESSION,
  isSidechain: false,
  timestamp: '2026-01-02T03:04:05.678Z',
  content: 'Conversation compacted',
  compactMetadata: { trigger: 'manual', preTokens: 1, preservedSegment: { headUuid: idOf(tail), anchorUuid: idOf(`${name}s`), tailUuid: idOf(tail) }, preservedMessages: { anchorUuid: idOf(`${name}s`), uuids: [idOf(tail)] } },
});

const summarize = (name: string) => say('user', `${name}s`, name, { isCompactSummary: true });

const read = async (entries: readonly unknown[], options: unknown = {}): Promise<unknown> => {
  const file = path.join(folder, 'projects', '-project', `${SESSION}.jsonl`);

  await Bun.write(file, entries.map((entry) => `${JSON.stringify(entry)}\n`).join(''));

  await using host = new Host();

  const blockSchema = z.object({ text: z.string() });
  const blocksSchema = z.array(blockSchema).transform((blocks) => blocks.map(({ text }) => text).join(''));
  const contentSchema = z.union([z.string(), blocksSchema]);
  const messageSchema = z.object({ message: z.object({ content: contentSchema }), isCompactSummary: z.boolean().optional() });
  const { result } = await host.request('sdk/call', { method: 'readHistory', args: [SESSION, options] });

  return z
    .array(messageSchema)
    .parse(result)
    .map(({ isCompactSummary, message }) => (isCompactSummary === true ? `(${message.content})` : message.content));
};

beforeAll(async () => {
  process.env.CLAUDE_CONFIG_DIR = folder;
  await mkdir(path.join(folder, 'projects'));
});

afterAll(async () => {
  if (original === undefined) {
    delete process.env.CLAUDE_CONFIG_DIR;
  } else {
    process.env.CLAUDE_CONFIG_DIR = original;
  }

  await rm(folder, { recursive: true, force: true });
});

const plain = [say('user', 'q1', null), say('assistant', 'a1', 'q1'), say('user', 'q2', 'a1'), say('assistant', 'a2', 'q2')];

test('a conversation without a compaction is as it was', async () => {
  expect(await read(plain)).toEqual(['q1', 'a1', 'q2', 'a2']);
});

test('only the branch of an edited message is read', async () => {
  expect(await read([...plain, say('user', 'q3', 'a1'), say('assistant', 'a3', 'q3')])).toEqual(['q1', 'a1', 'q3', 'a3']);
});

test('what was said before compactions stays in its place', async () => {
  const once = [...plain, compact('c1', 'a2'), summarize('c1'), say('user', 'q3', 'c1s'), say('assistant', 'a3', 'q3')];

  expect(await read(once)).toEqual(['q1', 'a1', 'q2', 'a2', '(c1s)', 'q3', 'a3']);
  expect(await read([...once, compact('c2', 'a3'), summarize('c2'), say('user', 'q4', 'c2s')])).toEqual(['q1', 'a1', 'q2', 'a2', '(c1s)', 'q3', 'a3', '(c2s)', 'q4']);
});

const attached = { ...say('user', 'n1', 'a1'), type: 'attachment', message: undefined, attachment: { type: 'queued_command', commandMode: 'prompt', prompt: 'n1', source_uuid: idOf('own') } };

const midTurn = [say('user', 'q1', null), say('assistant', 'a1', 'q1'), attached, say('assistant', 'a2', 'n1')];

const readAgain = async (): Promise<unknown> => {
  await using host = new Host();

  return await host.request('sdk/call', { method: 'readHistory', args: [SESSION] });
};

test('a message that Claude has read inside of a turn is in its place under its own id', async () => {
  expect(await read(midTurn)).toEqual(['q1', 'a1', 'n1', 'a2']);
  expect(await readAgain()).toMatchObject({ result: [{ uuid: idOf('q1') }, {}, { type: 'user', uuid: idOf('own'), is_mid_turn: true }, { uuid: idOf('a2') }] });
});

test('a message that a stopped turn has not read begins a turn of its own', async () => {
  await read([...midTurn, say('user', 'own', 'a2')]);

  expect(JSON.stringify(await readAgain())).not.toContain('is_mid_turn');
});

test('a compaction that names a missing message is linked to the last kept one', async () => {
  expect(await read([...plain, compact('c1', 'gone', 'a2'), summarize('c1'), say('user', 'q3', 'c1s')])).toEqual(['q1', 'a1', 'q2', 'a2', '(c1s)', 'q3']);
});

test('a compaction whose kept messages a fork moved behind it is the beginning', async () => {
  expect(await read([compact('c1', 'k1'), summarize('c1'), say('user', 'k1', 'c1s'), say('assistant', 'a1', 'k1')])).toEqual(['(c1s)', 'k1', 'a1']);
});

test('an older compaction does not say what was kept', async () => {
  const { compactMetadata, ...boundary } = compact('c1', 'gone');

  expect(await read([...plain, boundary, summarize('c1')])).toEqual(['(c1s)']);
  expect(await read([...plain, { ...boundary, compactMetadata: { trigger: compactMetadata.trigger } }, summarize('c1')])).toEqual(['(c1s)']);
});

test('a compaction with nothing before it is the beginning', async () => {
  expect(await read([compact('c1', 'gone'), summarize('c1'), say('user', 'q3', 'c1s')])).toEqual(['(c1s)', 'q3']);
});

test('a part of the history can be read', async () => {
  expect(await read(plain, { limit: 2 })).toEqual(['q1', 'a1']);
  expect(await read(plain, { offset: 1, limit: 2 })).toEqual(['a1', 'q2']);
  expect(await read(plain, { offset: 2, limit: 1 })).toEqual(['q2']);
  expect(await read(plain, { offset: 3 })).toEqual(['a2']);
});

test('the edits of files keep their data, also those of subagents', async () => {
  const edit = { filePath: '/a', originalFile: 'a', oldString: 'a', newString: 'b', structuredPatch: [] };
  const notebook = { notebook_path: '/b', original_file: '1', updated_file: '2' };
  const subagent = path.join(folder, 'projects', '-project', SESSION, 'subagents', 'agent-a1.jsonl');
  const none = { method: 'readSubagents', args: [SESSION] };

  await read([say('user', 'q1', null), say('user', 'r1', 'q1', { toolUseResult: edit }), say('user', 'r2', 'r1', { toolUseResult: { stdout: 'long' } })]);

  await using host = new Host();

  expect(await host.request('sdk/call', none)).toMatchObject({ result: [] });

  const inside = [say('user', 's1', null), say('user', 's2', 's1', { toolUseResult: notebook })].map((entry) => JSON.stringify({ ...entry, isSidechain: true, agentId: 'a1' }));

  await Bun.write(subagent, `${inside.join('\n')}\n`);

  const resultsSchema = z.array(z.object({ tool_use_result: z.unknown().optional() }).transform((message) => message.tool_use_result));
  const { result } = await host.request('sdk/call', { method: 'readHistory', args: [SESSION] });
  const { result: agents } = await host.request('sdk/call', none);

  expect(resultsSchema.parse(result)).toEqual([undefined, edit, undefined]);
  expect(z.array(resultsSchema).parse(agents)).toEqual([[undefined, notebook]]);

  await rm(path.dirname(path.dirname(subagent)), { recursive: true });
});

test('only the given project is searched', async () => {
  await using host = new Host();

  await read(plain);

  const { error } = await host.request('sdk/call', { method: 'readHistory', args: [SESSION, { dir: folder }] });

  expect(error?.code).toBe(-32000);

  const project = path.join(folder, 'projects', folder.replaceAll(/[^a-zA-Z0-9]/gv, '-'));

  await Bun.write(path.join(project, `${SESSION}.jsonl`), `${JSON.stringify(say('user', 'mine', null))}\n`);

  expect(await host.request('sdk/call', { method: 'readHistory', args: [SESSION, { dir: folder }] })).toMatchObject({ result: [{ message: { content: 'mine' } }] });

  await rm(project, { recursive: true });
});

test('an unknown conversation or a wrong id is an error', async () => {
  await using host = new Host();

  const unknown = await host.request('sdk/call', { method: 'readHistory', args: [idOf('gone')] });
  const wrong = await host.request('sdk/call', { method: 'readHistory', args: ['../secret'] });

  expect([unknown.error?.code, wrong.error?.code]).toEqual([-32000, -32000]);
});
