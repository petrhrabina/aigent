/**
 * The one entry of all hooks of Claude Code in this project. `.claude/settings.json` runs it from the sources by bun.
 *
 * Only the answer of a hook goes to stdout. The errors go to the debug log and the process ends with the code 0: anything else Claude Code could put into the context of the agent. `--settings` writes the block `hooks` of the settings instead.
 *
 * @module main
 */

import path from 'node:path';
import { appendLine, exec, listFiles, readText, removeFile } from '@claude-hooks/fs';
import { createLog, defaultVarDir, errorFields, installSettings, run } from '#app';
import { createHooks } from '#hooks';

const hooks = createHooks({ exec, isInZed: (process.env.ZED_CLAUDE_SYSTEM_PROMPT_FILE ?? '').trim() !== '', readText });

if (process.argv.includes('--settings')) {
  process.exit(await installSettings(path.join(import.meta.dir, '../../../../.claude/settings.json'), hooks));
}

const log = createLog({
  dir: defaultVarDir(process.env),
  id: Bun.randomUUIDv7(),
  append: appendLine,
  list: listFiles,
  remove: removeFile,
  now: () => Date.now(),
});

const exit = async (): Promise<never> => {
  await log.flush();
  process.exit(0);
};

const crash = (source: string, error: unknown): void => {
  log.debug({ ...errorFields(error), source });
  void exit();
};

process.on('uncaughtException', (error) => {
  crash('uncaughtException', error);
});
process.on('unhandledRejection', (error) => {
  crash('unhandledRejection', error);
});

log.prune();

try {
  const stdout = await run(await Bun.stdin.text(), { hooks, log, elapsedMs: () => performance.now() });

  if (stdout !== '') {
    await Bun.write(Bun.stdout, stdout);
  }
} catch (error) {
  log.debug({ ...errorFields(error), source: 'main' });
}

await exit();
