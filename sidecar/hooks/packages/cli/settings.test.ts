import { afterAll, expect, test } from 'bun:test';
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import path from 'node:path';
import * as z from 'zod';
import { defineHook } from '@claude-hooks/hook';
import { installSettings, settingsHooks } from '#app';
import { createHooks } from '#hooks';

const dir = mkdtempSync(path.join(tmpdir(), 'aigent-hooks-settings-'));
const file = path.join(dir, 'settings.json');
const root = path.join(import.meta.dir, '../../../..');

afterAll(() => {
  rmSync(dir, { recursive: true, force: true });
});

const HOOKS = createHooks({
  exec: () => Promise.resolve({ code: 0, out: '', err: '' }),
  isInZed: false,
  readText: () => Promise.resolve(''),
});

const install = async (settings: string, ...events: readonly Omit<Parameters<typeof defineHook>[0], 'command'>[]) => {
  writeFileSync(file, settings);

  const hooks = Object.fromEntries(
    events.map((definition, index) => [String(index), defineHook({ ...definition, command: () => undefined })]),
  );

  return { exitCode: await installSettings(file, hooks), text: readFileSync(file, 'utf8') };
};

const group = (matcher: string, options: Readonly<Record<string, unknown>> = {}) => ({
  matcher,
  hooks: [{ type: 'command', command: 'bun', args: ['${CLAUDE_PROJECT_DIR}/sidecar/hooks/packages/cli/main.ts'], timeout: 10, ...options }],
});

test('replaces the block hooks and leaves the other settings', async () => {
  const { exitCode, text } = await install('{"language":"Czech","hooks":{"Stop":[]}}', { PreToolUse: { Bash: { timeout: 5 } } });

  expect(exitCode).toBe(0);
  expect(JSON.parse(text)).toEqual({ language: 'Czech', hooks: { PreToolUse: [group('Bash', { timeout: 5 })] } });
  expect(text).toEndWith('}\n');
});

test('there is one group for an event and the same options, each tool is in it once', async () => {
  const { text } = await install(
    '{}',
    { PreToolUse: { 'Write|Edit': {} } },
    { PostToolUse: { Bash: { async: true } }, SubagentStop: { async: true } },
    { PreToolUse: { 'Edit|Bash': {} }, PostToolUse: { Write: {} } },
  );

  expect(JSON.parse(text)).toEqual({
    hooks: {
      PreToolUse: [group('Write|Edit|Bash')],
      PostToolUse: [group('Bash', { async: true }), group('Write')],
      SubagentStop: [group('*', { async: true })],
    },
  });
});

test('a matcher that takes everything beats the other tools of the group', async () => {
  const { text } = await install('{}', { Stop: { matcher: '' } }, { PreToolUse: { Bash: {}, '*': {} } });

  expect(JSON.parse(text)).toEqual({ hooks: { PreToolUse: [group('*')], Stop: [group('*')] } });
});

test.each([
  ['the settings are no object', '[]'],
  ['the settings are no JSON', 'x'],
])('%s: nothing is written and the exit code is 1', async (_name, settings) => {
  expect(await install(settings, { PreToolUse: { Bash: {} } })).toEqual({ exitCode: 1, text: settings });
});

test('the settings of the project have the block of these hooks: bun packages/cli/main.ts --settings', () => {
  const settings = z.object({ hooks: z.unknown() }).parse(JSON.parse(readFileSync(path.join(root, '.claude/settings.json'), 'utf8')));

  expect(settings.hooks).toEqual(settingsHooks(HOOKS));
});

test('the block passes the schema of the settings of Claude Code', async () => {
  const source: unknown = await Bun.file(path.join(import.meta.dir, '../../assets/claude-code-settings.json')).json();
  const { $defs, properties } = z
    .object({ $defs: z.record(z.string(), z.looseObject({})), properties: z.object({ hooks: z.looseObject({}) }) })
    .parse(source);
  const schema = z.fromJSONSchema({ $defs, ...properties.hooks });

  expect(schema.safeParse(settingsHooks(HOOKS)).error?.issues).toBeUndefined();
  expect(schema.safeParse({ UnknownEvent: [] }).success).toBe(false);
});
