import { describe, expect, test } from 'bun:test';
import { createLog, defaultVarDir } from '#app';

const NOW = Date.parse('2026-12-22T18:13:12.544Z');

const capture = ({
  files = [],
  isBroken = () => false,
  now = () => NOW,
}: { readonly files?: readonly string[]; readonly isBroken?: (path: string) => boolean; readonly now?: () => number } = {}) => {
  const removed: string[] = [];
  const written: { readonly path: string; readonly record: unknown }[] = [];

  const access = async (path: string): Promise<void> => {
    await Bun.sleep(1);

    if (isBroken(path)) {
      throw new Error(`broken: ${path}`);
    }
  };

  const log = createLog({
    dir: '/var',
    id: 'id-1',
    now,
    append: async (path, line) => {
      await access(path);

      const record: unknown = JSON.parse(line, (key, value: unknown) => (key === 'stack' ? undefined : value));

      written.push({ path, record });
    },
    list: async (dir) => {
      await access(dir);

      return files;
    },
    remove: async (path) => {
      await access(path);
      removed.push(path);
    },
  });

  return { log, removed, written };
};

const BASE = { id: 'id-1', time: '2026-12-22T18:13:12.544Z' };

test('each kind has a file of its own and a record has the id and the time', async () => {
  const { log, written } = capture();

  log.stdout({ stdout: { answer: 1 } });
  log.debug({ error: 'x' });
  expect(written).toEqual([]);
  await log.flush();
  expect(written).toEqual([
    { path: '/var/stdout.2026-12-22T18.jsonl', record: { ...BASE, stdout: { answer: 1 } } },
    { path: '/var/debug.2026-12-22T18.jsonl', record: { ...BASE, error: 'x' } },
  ]);
});

test('a failed write goes to the debug log', async () => {
  const { log, written } = capture({ isBroken: (path) => path.startsWith('/var/stdout.') });

  log.stdout({ handler: 'plan' });
  await log.flush();
  expect(written).toEqual([
    {
      path: '/var/debug.2026-12-22T18.jsonl',
      record: { ...BASE, error: 'Error: broken: /var/stdout.2026-12-22T18.jsonl', file: 'stdout.2026-12-22T18.jsonl' },
    },
  ]);
});

test('a failed write to the debug log is dropped and flush ends all the same', async () => {
  const { log, written } = capture({ isBroken: () => true });

  log.debug({ error: 'x' });
  log.stdout({ stdout: 'x' });
  await log.flush();
  expect(written).toEqual([]);
});

test('a record goes to the file of its hour', async () => {
  const times = [Date.parse('2026-12-22T18:59:59.999Z'), Date.parse('2026-12-22T19:00:00.000Z')];
  const { log, written } = capture({ now: () => times.shift() ?? 0 });

  log.stdout({});
  log.stdout({});
  await log.flush();
  expect(written.map(({ path }) => path)).toEqual(['/var/stdout.2026-12-22T18.jsonl', '/var/stdout.2026-12-22T19.jsonl']);
});

describe('prune', () => {
  const files = [
    'stdout.2026-12-22T11.jsonl',
    'debug.2026-12-20T23.jsonl',
    'stdout.2026-12-22T12.jsonl',
    'stdout.jsonl',
    'e2e',
    '.DS_Store',
    'stdout.2026-12-20T18.jsonl.bak',
  ];

  test('deletes only the files whose hour ended 6 hours ago at least', async () => {
    const { log, removed, written } = capture({ files });

    log.prune();
    await log.flush();
    expect(removed).toEqual(['/var/stdout.2026-12-22T11.jsonl', '/var/debug.2026-12-20T23.jsonl']);
    expect(written).toEqual([]);
  });

  test.each([
    ['2026-12-22T18:59:59.999Z', []],
    ['2026-12-22T19:00:00.000Z', ['/var/stdout.2026-12-22T12.jsonl']],
  ])('the limit is 6 hours after the end of the hour exactly: %s', async (now, expected) => {
    const { log, removed } = capture({ files: ['stdout.2026-12-22T12.jsonl'], now: () => Date.parse(now) });

    log.prune();
    await log.flush();
    expect(removed).toEqual(expected);
  });

  test.each(['/var', '/var/stdout.2026-12-22T11.jsonl'])('an error at %s goes to the debug log', async (broken) => {
    const { log, written } = capture({ files, isBroken: (path) => path === broken });

    log.prune();
    await log.flush();
    expect(written).toEqual([
      { path: '/var/debug.2026-12-22T18.jsonl', record: { ...BASE, error: `Error: broken: ${broken}`, source: 'prune' } },
    ]);
  });
});

test.each([
  [{ AIGENT_HOOKS_VAR: '/logs', TMPDIR: '/tmp/x/' }, '/logs'],
  [{ TMPDIR: '/var/folders/ab/T/' }, '/var/folders/ab/T/aigent-hooks'],
  [{ AIGENT_HOOKS_VAR: '', TMPDIR: '/tmp/x' }, '/tmp/x/aigent-hooks'],
  [{ TMPDIR: '' }, '/tmp/aigent-hooks'],
  [{}, '/tmp/aigent-hooks'],
])('defaultVarDir %p', (env, dir) => {
  expect(defaultVarDir(env)).toBe(dir);
});
