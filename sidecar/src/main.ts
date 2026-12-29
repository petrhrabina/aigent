/**
 * Connects the sidecar to stdin and stdout. Only the protocol may go to stdout, so what libraries log goes to stderr.
 *
 * @module Main
 */

import { readLines } from '#rpc';
import { runSidecar } from '#server';

console.log = console.error;
console.info = console.error;

await runSidecar(readLines(process.stdin), (line) => process.stdout.write(line));

process.exit(0);
