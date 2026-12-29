import { expect, test } from 'bun:test';
import path from 'node:path';
import { z } from 'zod';

const MAIN = path.join(import.meta.dirname, '../src/main.ts');

test('speaks the protocol over stdin and stdout and ends with the input', async () => {
  const messageSchema = z.object({ jsonrpc: z.literal('2.0'), id: z.number().optional(), method: z.string().optional() });
  const options = { pathToClaudeCodeExecutable: path.join(import.meta.dirname, '../src/testing.ts'), settingSources: [] };
  const sidecar = Bun.spawn([process.execPath, MAIN], { stdin: 'pipe', stdout: 'pipe', stderr: 'ignore' });

  const lines = [
    { id: 1, method: 'initialize', params: { protocolVersion: 1 } },
    { id: 2, method: 'session/open', params: { session: 'a', options } },
    { id: 3, method: 'session/send', params: { session: 'a', content: 'echo hello' } },
  ];

  void sidecar.stdin.write(lines.map((line) => `${JSON.stringify(line)}\n`).join(''));

  const chunks = sidecar.stdout.pipeThrough(new TextDecoderStream());

  let output = '';

  for await (const chunk of chunks) {
    output += chunk;

    if (output.includes('"type":"result"')) {
      void sidecar.stdin.end();
    }
  }

  const messages = output
    .trim()
    .split('\n')
    .map((line) => messageSchema.parse(JSON.parse(line)));

  expect(await sidecar.exited).toBe(0);
  expect(messages.flatMap(({ id }) => id ?? []).toSorted((left, right) => left - right)).toEqual([1, 2, 3]);
  expect(messages.some(({ method }) => method === 'session/message')).toBe(true);
  expect(output).toContain('hello');
});

test('keeps stdout for the protocol', async () => {
  const script = `process.on('exit', () => { console.log('a'); console.info('b'); }); await import(${JSON.stringify(MAIN)});`;
  const sidecar = Bun.spawn([process.execPath, '-e', script], { stdin: 'ignore', stdout: 'pipe', stderr: 'pipe' });

  expect(await sidecar.stdout.text()).toBe('');
  expect(await sidecar.stderr.text()).toBe('a\nb\n');
});

test('what Claude Code says on stderr is marked with its session', async () => {
  const options = { pathToClaudeCodeExecutable: path.join(import.meta.dirname, '../src/testing.ts'), settingSources: [], env: { STAND_IN_REFUSES: '1' } };
  const sidecar = Bun.spawn([process.execPath, MAIN], { stdin: 'pipe', stdout: 'pipe', stderr: 'pipe' });

  void sidecar.stdin.write(`${JSON.stringify({ id: 1, method: 'session/open', params: { session: 'a', options } })}\n`);
  await sidecar.stdout.getReader().read();
  void sidecar.stdin.end();

  expect(await sidecar.stderr.text()).toContain('[a] Refused to start');
});
