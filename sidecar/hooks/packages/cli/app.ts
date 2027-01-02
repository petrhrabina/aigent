import path from 'node:path';
import { isFile, readText, replaceText } from '@claude-hooks/fs';
import type { Hook, HookInput, HookOutput } from '@claude-hooks/hook';
import { parseInput } from '@claude-hooks/hook';

interface Log {
  readonly debug: (fields: LogFields) => void;
  readonly flush: () => Promise<void>;
  readonly prune: () => void;
  readonly stdout: (fields: LogFields) => void;
}

type LogFields = Readonly<Record<string, unknown>>;

interface LogOptions {
  readonly append: (file: string, line: string) => Promise<void>;
  readonly dir: string;
  readonly id: string;
  readonly list: (dir: string) => Promise<readonly string[]>;
  readonly now: () => number;
  readonly remove: (file: string) => Promise<void>;
}

type SettingsHooks = Readonly<Record<string, readonly { readonly hooks: readonly unknown[]; readonly matcher: string }[]>>;

/**
 * The directory of the logs: `AIGENT_HOOKS_VAR`, otherwise `$TMPDIR/aigent-hooks`, without `TMPDIR` `/tmp/aigent-hooks`. An empty variable is as one that is not set.
 */
export const defaultVarDir = (env: Readonly<Record<string, string | undefined>>): string => {
  const valueOf = (name: string, fallback: string): string => {
    const value = env[name] ?? '';

    return value === '' ? fallback : value;
  };

  return valueOf('AIGENT_HOOKS_VAR', path.join(valueOf('TMPDIR', '/tmp'), 'aigent-hooks'));
};

/**
 * The fields of an error for the log: `error` as `Name: message`, and `stack`.
 */
export const errorFields = (error: unknown): { readonly error: string; readonly stack?: string | undefined } =>
  error instanceof Error ? { error: `${error.name}: ${error.message}`, stack: error.stack } : { error: String(error) };

/**
 * The log of one run, in files by the hour `<stdout|debug>.<YYYY-MM-DDTHH>.jsonl` (UTC) in the directory `dir`. All records of the run share `id`.
 *
 * A write runs beside the rest of the hook, so before the process ends it has to wait for `flush()`, also for the writes that come while it waits. `prune()` deletes in the background the files whose records are all older than 6 hours. A failed write goes to the debug log, a failed write to the debug log is dropped: there is nowhere to write it and it may not go to stdout.
 */
export const createLog = ({ append, dir, id, list, now, remove }: LogOptions): Log => {
  const hourMs = 3600000;
  const retentionMs = 6 * hourMs;
  const pending: Promise<void>[] = [];

  const write = async (kind: string, fields: LogFields): Promise<void> => {
    const time = new Date(now()).toISOString();
    const file = `${kind}.${time.slice(0, 'YYYY-MM-DDTHH'.length)}.jsonl`;

    try {
      await append(`${dir}/${file}`, JSON.stringify({ id, time, ...fields }));
    } catch (error) {
      if (kind !== 'debug') {
        await write('debug', { ...errorFields(error), file });
      }
    }
  };

  const isExpired = (name: string): boolean => {
    const hour = /^[^.]+\.(?<hour>\d{4}-\d{2}-\d{2}T\d{2})\.jsonl$/u.exec(name)?.groups?.hour;

    return hour !== undefined && Date.parse(`${hour}:00:00.000Z`) + hourMs + retentionMs <= now();
  };

  const removeExpired = async (): Promise<void> => {
    try {
      const names = await list(dir);

      await Promise.all(names.filter((name) => isExpired(name)).map((name) => remove(`${dir}/${name}`)));
    } catch (error) {
      await write('debug', { ...errorFields(error), source: 'prune' });
    }
  };

  return {
    stdout: (fields) => {
      pending.push(write('stdout', fields));
    },
    debug: (fields) => {
      pending.push(write('debug', fields));
    },
    prune: () => {
      pending.push(removeExpired());
    },
    flush: async () => {
      let settled = 0;

      while (settled < pending.length) {
        const batch = pending.slice(settled);

        settled = pending.length;
        await Promise.all(batch);
      }
    },
  };
};

interface RunOptions {
  readonly elapsedMs: () => number;
  readonly hooks: Readonly<Record<string, Hook>>;
  readonly log: Pick<Log, 'debug' | 'stdout'>;
}

/**
 * Handles one stdin of a hook and returns the text for stdout, empty when no hook answers.
 *
 * The hooks that take the stdin go one after another in the order they are registered, and the first answer wins. Each run, also one without an answer, writes to the stdout log the answer, its length `chars` and `ms` from the start of the process: a slow hook without an answer holds Claude Code up as well. The stdin is not logged, it often has whole outputs of tools.
 *
 * It throws no error: a wrong stdin and an error of a hook go to the debug log and stdout stays empty.
 */
export const run = async (raw: string, { elapsedMs, hooks, log }: RunOptions): Promise<string> => {
  const parse = (): HookInput | undefined => {
    try {
      return parseInput(raw);
    } catch (error) {
      log.debug(errorFields(error));

      return undefined;
    }
  };

  const answerOf = async (input: HookInput): Promise<{ readonly fields: LogFields; readonly output?: HookOutput }> => {
    const base = { event: input.hook_event_name, tool: input.tool_name, session_id: input.session_id };

    for (const [handler, hook] of Object.entries(hooks)) {
      const fields = { handler, ...base };

      try {
        const output = await hook.run(input);

        if (output !== undefined) {
          return { fields, output };
        }
      } catch (error) {
        log.debug({ ...errorFields(error), ...fields });

        return { fields };
      }
    }

    return { fields: base };
  };

  const input = parse();
  const { fields, output } = input === undefined ? { fields: {} } : await answerOf(input);
  const stdout = output === undefined ? '' : `${JSON.stringify(output)}\n`;

  log.stdout({ ...fields, stdout: output, chars: stdout.length, ms: Math.round(elapsedMs() * 100) / 100 });

  return stdout;
};

/**
 * The block `hooks` of the settings for these hooks. Each entry runs this program from its sources by bun, in the project that Claude Code works in.
 *
 * There is one group for an event and the same options of the command, its matchers are joined by `|`, and the default timeout is 10 s. Which hook gets an event is decided only by the router.
 */
export const settingsHooks = (hooks: Readonly<Record<string, Hook>>): SettingsHooks => {
  const matchAll = '*';
  const command = { type: 'command', command: 'bun', args: ['${CLAUDE_PROJECT_DIR}/sidecar/hooks/packages/cli/main.ts'] };
  const all = Object.values(hooks).flatMap(({ groups }) =>
    groups.map(({ event, matcher, options }) => ({
      event,
      tools: matcher === '' ? [matchAll] : matcher.split('|'),
      options: { timeout: 10, ...options },
    })),
  );
  const keyOf = (options: Readonly<Record<string, unknown>>): string =>
    JSON.stringify(Object.entries(options).toSorted(([left], [right]) => left.localeCompare(right)));

  const groupsOf = (ofEvent: typeof all): SettingsHooks[string] =>
    Map.groupBy(ofEvent, ({ options }) => keyOf(options))
      .values()
      .map((group) => {
        const tools = new Set(group.flatMap((item) => item.tools));

        return { matcher: tools.has(matchAll) ? matchAll : [...tools].join('|'), hooks: [{ ...command, ...group[0]?.options }] };
      })
      .toArray();

  return Object.fromEntries([...Map.groupBy(all, ({ event }) => event)].map(([event, ofEvent]) => [event, groupsOf(ofEvent)]));
};

/**
 * `--settings`: replaces the block `hooks` in the settings of the project, the other keys stay. Returns the exit code.
 */
export const installSettings = async (file: string, hooks: Readonly<Record<string, Hook>>): Promise<number> => {
  const write = async (): Promise<void> => {
    const settings: unknown = (await isFile(file)) ? JSON.parse(await readText(file)) : {};

    if (typeof settings !== 'object' || !settings || Array.isArray(settings)) {
      throw new TypeError('the settings are not a JSON object');
    }

    await replaceText(file, `${JSON.stringify({ ...settings, hooks: settingsHooks(hooks) }, undefined, 2)}\n`);
  };

  try {
    await write();
  } catch (error) {
    process.stderr.write(`The hooks cannot be written to ${file}: ${errorFields(error).error}\n`);

    return 1;
  }

  process.stdout.write(`The hooks are written to ${file}.\n`);

  return 0;
};
