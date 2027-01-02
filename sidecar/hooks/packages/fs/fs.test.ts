import { afterAll, expect, test } from 'bun:test';
import { mkdtempSync, readdirSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import path from 'node:path';
import { appendLine, isFile, listFiles, readText, removeFile, replaceText } from '#fs';

const dir = mkdtempSync(path.join(tmpdir(), 'claude-hooks-fs-'));

afterAll(() => {
  rmSync(dir, { recursive: true, force: true });
});

test('readText returns the content of a file', async () => {
  writeFileSync(path.join(dir, 'a.md'), '# Á\n');
  expect(await readText(path.join(dir, 'a.md'))).toBe('# Á\n');
});

test('readText of a missing file is an error', async () => {
  await expect(readText(path.join(dir, 'missing.md'))).rejects.toThrow('ENOENT');
});

test('appendLine adds lines to the end and creates the directory', async () => {
  const file = path.join(dir, 'nested/deep/log.jsonl');
  await appendLine(file, '{"a":1}');
  await appendLine(file, '{"b":2}');
  expect(readFileSync(file, 'utf8')).toBe('{"a":1}\n{"b":2}\n');
});

const byText = (left: string, right: string): number => left.localeCompare(right);

test('parallel appends keep each line whole', async () => {
  const file = path.join(dir, 'parallel.jsonl');
  const lines = Array.from({ length: 50 }, (_slot, index) => JSON.stringify({ index, text: 'x'.repeat(2000) }));
  await Promise.all(lines.map((line) => appendLine(file, line)));
  const written = readFileSync(file, 'utf8').trimEnd().split('\n');
  expect(written.toSorted(byText)).toEqual(lines.toSorted(byText));
});

test('isFile tells whether a file is there', async () => {
  writeFileSync(path.join(dir, 'there.md'), 'x');
  expect(await isFile(path.join(dir, 'there.md'))).toBe(true);
  expect(await isFile(path.join(dir, 'not-there.md'))).toBe(false);
});

test('listFiles returns names, a missing directory is empty', async () => {
  await appendLine(path.join(dir, 'list/a.jsonl'), '{}');
  expect(await listFiles(path.join(dir, 'list'))).toEqual(['a.jsonl']);
  expect(await listFiles(path.join(dir, 'no-such-dir'))).toEqual([]);
});

test('removeFile deletes a file and ignores a missing one', async () => {
  const file = path.join(dir, 'remove.jsonl');
  writeFileSync(file, 'x');
  await removeFile(file);
  expect(await isFile(file)).toBe(false);
  await removeFile(file);
});

test('replaceText overwrites the file and leaves no temporary file', async () => {
  const file = path.join(dir, 'settings.json');
  writeFileSync(file, '{}');
  await replaceText(file, '{"a":1}\n');
  expect(readFileSync(file, 'utf8')).toBe('{"a":1}\n');
  expect(readdirSync(dir).filter((name) => name.startsWith('settings.json.'))).toEqual([]);
});
