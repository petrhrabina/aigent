import { expect, test } from 'bun:test';
import { type Answer, againOf, bodyOf, choose, commentOf, examinedOf, isAllowed, issuesOfAnswer, type Lists, partsAbove, partsOf, partsOwn, placeOf, type Verdict, type Wave, withWave } from './wave.ts';

const mutants = (crate: string, file: string, count: number): { file: string; package: string }[] => Array.from({ length: count }, () => ({ file: `crates/${crate}/src/${file}.rs`, package: crate }));

const STATE = '# The files.\n# Each wave adds its own.\n';
const ALL = [...mutants('app', 'main', 9), ...mutants('zebra', 'z', 1), ...mutants('buffer', 'a', 3), ...mutants('buffer', 'b', 3), ...mutants('buffer', 'c', 3), ...mutants('document', 'd', 2)];

test('a wave takes whole files of the first crate until it has enough', () => {
  expect(choose(ALL, ['buffer', 'document'], new Set(), 4)).toEqual({ count: 6, crate: 'buffer', files: ['crates/buffer/src/a.rs', 'crates/buffer/src/b.rs'] });
});

test('what was examined is not taken again, and a small rest of a crate is a wave too', () => {
  const examined = new Set(['crates/buffer/src/a.rs', 'crates/buffer/src/b.rs']);

  expect(choose(ALL, ['buffer', 'document'], examined, 100)).toEqual({ count: 3, crate: 'buffer', files: ['crates/buffer/src/c.rs'] });
});

test('a crate out of the order comes last, and app never', () => {
  const order = ['buffer', 'document'];
  const examined = new Set(ALL.filter((mutant) => order.includes(mutant.package)).map((mutant) => mutant.file));

  expect(choose(ALL, order, examined, 100)?.crate).toBe('zebra');
  expect(choose(ALL, order, new Set([...examined, 'crates/zebra/src/z.rs']), 100)).toBeUndefined();
});

test('the state keeps its waves', () => {
  expect(examinedOf(STATE)).toEqual({ files: new Set(), last: 0 });

  const state = withWave(withWave(STATE, 1, ['a.rs', 'b.rs']), 2, ['c.rs']);

  expect(state).toBe(`${STATE}\n# 1\na.rs\nb.rs\n\n# 2\nc.rs\n`);
  expect(examinedOf(state)).toEqual({ files: new Set(['a.rs', 'b.rs', 'c.rs']), last: 2 });
});

test('the parts are no more than allowed', () => {
  expect(partsOf(0, 60)).toEqual([]);
  expect(partsOf(60, 60)).toEqual(['0/1']);
  expect(partsOf(61, 60)).toEqual(['0/2', '1/2']);
  expect(partsAbove('document', 13)).toEqual(['0/3', '1/3', '2/3']);
  expect(partsAbove('document', 1000)).toHaveLength(16);
  expect(partsAbove('workbench', 13)).toEqual([]);
  expect(partsOwn('document', 100)).toEqual(['0/2', '1/2']);
  expect(partsOwn('workbench', 100)).toHaveLength(10);
});

const A = 'crates/a/src/a.rs:10:5: replace == with != in f';
const B = 'crates/a/src/a.rs:20:5: replace == with != in f';
const C = 'crates/a/src/a.rs:30:5: replace g with ()';
const moved = (mutant: string): string => mutant.replace(':5:', ':7:').replace('.rs:', '.rs:1');
const NOW = [A, B, C].map(moved);
const LISTS: Lists = { before: [A, B, C], kept: NOW, now: NOW };

test('a mutant is found again by its order among those of the same name', () => {
  expect(placeOf(B, LISTS)).toBe(moved(B));
  expect(placeOf(B, { before: [A, B], now: [moved(A)] })).toBeUndefined();
  expect(placeOf(C, { before: [A, B, C], now: [moved(C)] })).toBe(moved(C));
});

const CONFIG = 'test_tool = "nextest"\nexclude_re = [\n  "old",\n]\n';
const verdict = (mutant: string, its: Partial<Verdict>): Verdict => ({ mutant, package: '', pattern: '', reason: '', test: '', verdict: 'left', ...its });
const CAUGHT = { package: 'a', test: 'tests::f', verdict: 'caught' } as const;
const GOOD: Answer = {
  faults: [],
  mutants: [verdict(A, CAUGHT), verdict(B, { reason: 'Nejasné.' }), verdict(C, { pattern: 'replace g with', reason: 'Jen log.', verdict: 'excluded' })],
  questions: [],
};
const INPUT = {
  answer: GOOD,
  changed: ['crates/a/src/a.rs', '.cargo/mutants.toml', 'Cargo.lock'],
  configAfter: CONFIG.replace('"old",', '"old",\n  "replace g with",'),
  configBefore: CONFIG,
  lists: { ...LISTS, kept: [moved(A), moved(B)] },
  missed: [A, B, C],
};

test('a good answer has nothing wrong', () => {
  expect(issuesOfAnswer(INPUT)).toEqual([]);
});

const changed = (at: number, its: Partial<Verdict>): Answer => ({ ...GOOD, mutants: GOOD.mutants.map((old, index) => (index === at ? { ...old, ...its } : old)) });

test.each([
  ['a mutant without a verdict', { answer: { ...GOOD, mutants: GOOD.mutants.slice(1) } }, `0 verdicts instead of one: ${A}`],
  ['a mutant with two verdicts', { answer: { ...GOOD, mutants: [...GOOD.mutants, verdict(A, CAUGHT)] } }, `2 verdicts instead of one: ${A}`],
  ['a mutant that nobody missed', { missed: [B, C] }, `no such mutant was missed: ${A}`],
  ['a test that is no name', { answer: changed(0, { test: 'f) | all(' }) }, `caught needs the full name of one test and its package: ${A}`],
  ['a package that is no name', { answer: changed(0, { package: 'a; b' }) }, `caught needs the full name of one test and its package: ${A}`],
  ['left without a reason', { answer: changed(1, { reason: ' ' }) }, `left needs a reason: ${B}`],
  ['a path that may not change', { changed: ['.github/workflows/ci.yml'] }, '.github/workflows/ci.yml may not be changed'],
  ['a pattern that is not in the file', { configAfter: CONFIG }, '.cargo/mutants.toml: the pattern was not added to exclude_re: replace g with'],
  ['an old pattern that is gone', { configAfter: INPUT.configAfter.replace('"old",', '') }, '.cargo/mutants.toml: only new patterns may be added to exclude_re'],
  ['another setting', { configAfter: `profile = "x"\n${INPUT.configAfter}` }, '.cargo/mutants.toml: only new patterns may be added to exclude_re'],
  ['a pattern of nobody', { configAfter: INPUT.configAfter.replace('"old",', '"old", "more",') }, '.cargo/mutants.toml: no verdict has the pattern: more'],
  [
    'a number of a line',
    { answer: changed(2, { pattern: 'a.rs:30:5' }), configAfter: INPUT.configAfter.replace('replace g with', 'a.rs:30:5') },
    '.cargo/mutants.toml: a pattern may have no number of a line: a.rs:30:5',
  ],
  ['a pattern that hides a neighbour', { lists: { ...LISTS, kept: [moved(A)] } }, `a pattern leaves out this one too: ${moved(B)}`],
  ['a pattern that hides nothing', { lists: LISTS }, `the pattern does not leave it out: ${C}`],
  ['what was left out and is not now', { lists: { ...INPUT.lists, kept: [moved(A), moved(B), 'old'] } }, 'it was left out before and is not any more: old'],
])('refuses %s', (_name, its, issue) => {
  expect(issuesOfAnswer({ ...INPUT, ...its })).toEqual([issue]);
});

test('only the work itself may be changed', () => {
  expect(['crates/a/b.rs', '.cargo/mutants.toml', 'Cargo.lock'].every(isAllowed)).toBe(true);
  expect(['.cargo/config.toml', '.cargo/mutants-examined.txt', 'Cargo.toml', 'xtask/baseline.txt', '.github/scripts/wave.ts'].some(isAllowed)).toBe(false);
});

test('the caught ones are tried again where they are now, against the named tests', () => {
  const answer = { ...GOOD, mutants: [verdict(A, CAUGHT), verdict(B, CAUGHT), verdict(C, { ...CAUGHT, package: 'b' })] };

  expect(againOf(answer, { ...LISTS, now: [moved(A), moved(B)] })).toEqual({
    filter: '(package(=a) & test(=tests::f)) | (package(=b) & test(=tests::f))',
    mutants: [moved(A), moved(B)],
    packages: ['a', 'b'],
    unmatched: [C],
  });
});

const WAVE: Wave = {
  answer: { faults: [], mutants: [], questions: [] },
  count: 120,
  crate: 'document',
  files: ['crates/document/src/a.rs'],
  missed: [],
  number: 3,
  unmatched: [],
  url: 'https://example.invalid/1',
};
const NASTY = 'první\n\n## 9. Jiný úkol\n```\n<!-- @petr\r\n- ';
const HARD: Answer = {
  faults: [{ repair: NASTY, test: NASTY, what: NASTY }],
  mutants: [verdict(A, CAUGHT), verdict(B, { reason: NASTY }), verdict(C, { reason: NASTY, verdict: 'excluded' })],
  questions: [NASTY],
};

test.each([
  ['nothing was missed', WAVE],
  ['everything there can be, in any characters', { ...WAVE, answer: HARD, missed: [A, B, C], unmatched: [A] }],
])('each part of the description has a heading, a goal and a list: %s', (_name, wave) => {
  const [, ...parts] = bodyOf(wave).split(/^## /mu);

  expect(parts.length).toBeGreaterThan(0);

  for (const part of parts) {
    expect(part).toMatch(/^\d+\. \S.*\n\nCíl: \S.*\n\n(?:- \S.*\n)+\n?$/u);
  }
});

test('text of Claude hides nothing and calls nobody', () => {
  const body = bodyOf({ ...WAVE, answer: HARD, missed: [A, B, C] });

  expect(body).not.toContain('<!--');
  expect(body).not.toContain('@petr');
  expect(body.match(/^## .*/gmu)).toEqual(['## 1. Vyzkoušet další soubory', '## 2. Doplnit testy', '## 3. Opravit nalezené chyby', '## 4. Vynechat, co zachytit nejde', '## 5. Nechat otevřené', '## 6. Rozhodnout otázky']);
});

test('a long description is cut so that GitHub takes it, and says so', () => {
  const many = Array.from({ length: 400 }, (_, index) => verdict(`${C} ${String(index)}`, { reason: 'x'.repeat(900) }));
  const body = bodyOf({ ...WAVE, answer: { ...HARD, mutants: [...many, ...many.map((other) => ({ ...other, verdict: 'excluded' as const }))] }, missed: [A] });

  expect(body.length).toBeLessThan(65_536);
  expect(body).toContain('v odpovědi Clauda v [běhu]');
});

test('the owner is called only to a fault or a question', () => {
  expect(commentOf(GOOD, 'petr')).toBeUndefined();
  expect(commentOf({ ...GOOD, questions: ['Která je správně?'] }, 'petr')).toBe(
    '**@petr Vlna našla chybu, nebo má otázku. Sloučí se sama, tohle si projdi.**\n\n- Otázka: Která je správně?\n',
  );
});
