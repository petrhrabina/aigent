import { expect, test } from 'bun:test';
import type { HookOutput } from '@claude-hooks/hook';
import { context, defineHook } from '@claude-hooks/hook';
import { run } from '#app';

const ANSWER = context('PreToolUse', 'ask');

const runWith = async (raw: string, answers: Readonly<Record<string, () => HookOutput | undefined>>) => {
  const calls: string[] = [];
  const records: Readonly<Record<string, unknown>>[] = [];

  const definitionOf = (name: string, answer: () => HookOutput | undefined): Parameters<typeof defineHook>[0] => ({
    PreToolUse: { Bash: {} },
    command: () => {
      calls.push(name);

      return answer();
    },
  });

  const hooks = Object.fromEntries(Object.entries(answers).map(([name, answer]) => [name, defineHook(definitionOf(name, answer))]));

  const log = {
    stdout: (fields: Readonly<Record<string, unknown>>) => {
      records.push({ kind: 'stdout', ...fields });
    },
    debug: ({ stack, ...fields }: Readonly<Record<string, unknown>>) => {
      records.push({ kind: 'debug', hasStack: typeof stack === 'string', ...fields });
    },
  };

  return { stdout: await run(raw, { hooks, log, elapsedMs: () => 7.456 }), calls, records };
};

const payload = (event: string) => JSON.stringify({ session_id: 's1', hook_event_name: event, tool_name: 'Bash' });

const BASE = { event: 'PreToolUse', tool: 'Bash', session_id: 's1' };

test('the first hook with an answer wins and the answer is logged with its time and length', async () => {
  const { calls, records, stdout } = await runWith(payload('PreToolUse'), {
    plan: () => undefined,
    ask: () => ANSWER,
    commit: () => ANSWER,
  });

  expect(stdout).toBe('{"hookSpecificOutput":{"hookEventName":"PreToolUse","additionalContext":"ask"}}\n');
  expect(calls).toEqual(['plan', 'ask']);
  expect(records).toEqual([{ kind: 'stdout', handler: 'ask', ...BASE, stdout: ANSWER, chars: 80, ms: 7.46 }]);
});

test('without an answer stdout stays empty and the run is logged all the same', async () => {
  const { calls, records, stdout } = await runWith(payload('PreToolUse'), { plan: () => undefined });

  expect(stdout).toBe('');
  expect(calls).toEqual(['plan']);
  expect(records).toEqual([{ kind: 'stdout', ...BASE, chars: 0, ms: 7.46 }]);
});

test('an event that nobody takes calls no hook', async () => {
  const { calls, records, stdout } = await runWith(payload('SessionStart'), { ask: () => ANSWER });

  expect([stdout, calls]).toEqual(['', []]);
  expect(records).toEqual([{ kind: 'stdout', ...BASE, event: 'SessionStart', chars: 0, ms: 7.46 }]);
});

test('a stdin that is not JSON is an error in the debug log', async () => {
  const { records, stdout } = await runWith('Error: crash', { ask: () => ANSWER });

  expect(stdout).toBe('');
  expect(records.map(({ hasStack, kind }) => [kind, hasStack])).toEqual([
    ['debug', true],
    ['stdout', undefined],
  ]);
  expect(records[0]?.error).toStartWith('HookInputError: stdin is not JSON');
});

test('an error of a hook goes to the debug log, stdout stays empty and no other hook is called', async () => {
  const fail = () => {
    throw new TypeError('boom');
  };

  const { calls, records, stdout } = await runWith(payload('PreToolUse'), { ask: fail, plan: () => ANSWER });

  expect([stdout, calls]).toEqual(['', ['ask']]);
  expect(records).toEqual([
    { kind: 'debug', hasStack: true, error: 'TypeError: boom', handler: 'ask', ...BASE },
    { kind: 'stdout', handler: 'ask', ...BASE, chars: 0, ms: 7.46 },
  ]);
});
