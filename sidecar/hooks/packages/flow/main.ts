/**
 * The steps of the way from a plan to `main`, each is a task of `ci.taskfile.yml`: `branch <plan>`, `next-section [number]`, `section [number]` and `publish [--after-commit]`.
 *
 * @module main
 */

import { exec, isFile, readText, replaceText } from '@claude-hooks/fs';
import type { FlowOptions } from '#flow';
import { chooseSection, commitSection, FlowError, publish, startBranch } from '#flow';

const [step = '', argument = ''] = process.argv.slice(2);

const options: FlowOptions = {
  cwd: process.cwd(),
  exec,
  isFile,
  readText,
  writeText: replaceText,
  print: (text) => {
    process.stdout.write(`${text}\n`);
  },
};

const steps: Readonly<Record<string, () => Promise<void>>> = {
  branch: () => startBranch(options, argument),
  'next-section': async () => {
    const { section } = await chooseSection(options, argument);

    options.print(`Section ${String(section.number)}: ${section.heading}`);
  },
  section: () => commitSection(options, argument),
  publish: () => publish(options, { isAfterCommit: argument === '--after-commit' }),
};

const run = steps[step];

if (run === undefined) {
  process.stderr.write(`There is no step "${step}", only ${Object.keys(steps).join(', ')}.\n`);
  process.exit(2);
}

try {
  await run();
} catch (error) {
  if (!(error instanceof FlowError)) {
    throw error;
  }

  process.stderr.write(`${error.message}\n`);
  process.exit(1);
}
