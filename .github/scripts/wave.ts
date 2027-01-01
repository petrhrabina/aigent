/**
 * What one wave of mutants.yml decides: the files it takes, how it divides them, whether the answer of Claude holds,
 * and what its pull request says. cargo-mutants itself is run by mutants-wave.sh.
 *
 *     bun .github/scripts/wave.ts <command> …
 *
 * A mutant is named as `cargo mutants --list` prints it: `crates/a/src/b.rs:12:5: replace a with b in c`.
 */
import { mkdirSync } from 'node:fs';

interface Mutant {
  readonly file: string;
  readonly package: string;
}

interface Choice {
  readonly count: number;
  readonly crate: string;
  readonly files: readonly string[];
}

export interface Verdict {
  readonly mutant: string;
  readonly package: string;
  readonly pattern: string;
  readonly reason: string;
  readonly test: string;
  readonly verdict: 'caught' | 'excluded' | 'left';
}

export interface Answer {
  readonly faults: readonly { readonly repair: string; readonly test: string; readonly what: string }[];
  readonly mutants: readonly Verdict[];
  readonly questions: readonly string[];
}

/** The mutants of the whole workspace at three moments, in the order of the code. */
export interface Lists {
  /** The code before Claude. */
  readonly before: readonly string[];
  /** The code after him with his mutants.toml. */
  readonly kept: readonly string[];
  /** The code after him with the mutants.toml from before. */
  readonly now: readonly string[];
}

export interface Wave extends Choice {
  readonly answer: Answer;
  readonly missed: readonly string[];
  readonly number: number;
  readonly unmatched: readonly string[];
  readonly url: string;
}

const ORDER = '.cargo/mutants-order.txt';
const EXAMINED = '.cargo/mutants-examined.txt';
const CONFIG = '.cargo/mutants.toml';
const NOTHING: Answer = { faults: [], mutants: [], questions: [] };

/** It calls Objective-C and does not build on Linux. */
const NEVER = 'app';
/** How many mutants one computer tries with the tests of their crate. */
const EACH_OWN = 60;
/** The own tests of the window take minutes for each. */
const EACH_WINDOW = 10;
/** With the tests of the window one takes about five minutes. */
const EACH_ABOVE = 6;
const MOST_ABOVE = 16;
/** GitHub takes 65 536 characters. */
const LONGEST_BODY = 60_000;

const linesOf = (text: string): readonly string[] => text.split('\n').filter((line) => line !== '');

/** The number of the last wave, 0 before the first one, and all files that have been tried. */
export const examinedOf = (state: string): { readonly files: ReadonlySet<string>; readonly last: number } => ({
  files: new Set(linesOf(state).filter((line) => !line.startsWith('#'))),
  last: Math.max(0, ...linesOf(state).map((line) => Number(/^# (?<number>\d+)$/u.exec(line)?.groups?.number ?? 0))),
});

export const withWave = (state: string, number: number, files: readonly string[]): string => `${state.trimEnd()}\n\n# ${String(number)}\n${files.join('\n')}\n`;

/** Whole files of the first crate that has some not tried, until they have enough mutants. */
export const choose = (mutants: readonly Mutant[], order: readonly string[], examined: ReadonlySet<string>, size: number): Choice | undefined => {
  const rest = mutants.filter((mutant) => mutant.package !== NEVER && !examined.has(mutant.file));
  const unknown = [...new Set(rest.map((mutant) => mutant.package))].filter((name) => !order.includes(name)).sort();
  const crate = [...order, ...unknown].find((name) => rest.some((mutant) => mutant.package === name));

  if (crate === undefined) {
    return undefined;
  }

  const counts = new Map<string, number>();

  for (const mutant of rest.filter((other) => other.package === crate)) {
    counts.set(mutant.file, (counts.get(mutant.file) ?? 0) + 1);
  }

  const files: string[] = [];
  let count = 0;

  for (const [file, its] of counts) {
    if (count < size) {
      files.push(file);
      count += its;
    }
  }

  return { count, crate, files };
};

/** Which one of how many, such as `0/3`. None when there is nothing to divide. */
export const partsOf = (count: number, each: number, most = Infinity): readonly string[] => {
  const parts = Math.min(most, Math.ceil(count / each));

  return Array.from({ length: parts }, (_, index) => `${String(index)}/${String(parts)}`);
};

export const partsOwn = (crate: string, count: number): readonly string[] => partsOf(count, crate === 'workbench' ? EACH_WINDOW : EACH_OWN);

/** The parts for the tests of what stands on the crate. Nothing stands on the window. */
export const partsAbove = (crate: string, missed: number): readonly string[] => (crate === 'workbench' ? [] : partsOf(missed, EACH_ABOVE, MOST_ABOVE));

const withoutPlace = (mutant: string): string => mutant.replace(/:\d+:\d+: /u, ': ');

/**
 * Where a mutant is after the edits, which have moved its line: the k-th of a name is the k-th of that name again.
 * Nowhere, when there are more or fewer of that name than before.
 */
export const placeOf = (mutant: string, { before, now }: Pick<Lists, 'before' | 'now'>): string | undefined => {
  const isSame = (other: string): boolean => withoutPlace(other) === withoutPlace(mutant);
  const old = before.filter(isSame);
  const current = now.filter(isSame);

  return old.length === current.length ? current[old.indexOf(mutant)] : undefined;
};

/** The files of this repository that the work of Claude may change. */
export const isAllowed = (path: string): boolean => path.startsWith('crates/') || [CONFIG, 'Cargo.lock'].includes(path);

const pathIssues = (paths: readonly string[]): readonly string[] => paths.filter((path) => !isAllowed(path)).map((path) => `${path} may not be changed`);

/** What is wrong with the verdicts alone. An answer that is not whole yet may leave out some mutants. */
const verdictIssues = (missed: readonly string[], { mutants }: Answer): readonly string[] =>
  mutants.flatMap(({ mutant, package: crate, pattern, reason, test, verdict }) => [
    ...(missed.includes(mutant) ? [] : [`no such mutant was missed: ${mutant}`]),
    // They become a part of a filter and of a command.
    ...(verdict !== 'caught' || (/^[\p{L}\p{N}_:]+$/u.test(test) && /^[\w-]+$/u.test(crate)) ? [] : [`caught needs the full name of one test and its package: ${mutant}`]),
    ...(verdict !== 'excluded' || pattern !== '' ? [] : [`excluded needs its pattern: ${mutant}`]),
    ...(verdict === 'caught' || reason.trim() !== '' ? [] : [`${verdict} needs a reason: ${mutant}`]),
  ]);

const configIssues = (before: string, after: string, { mutants }: Answer): readonly string[] => {
  const read = (text: string): { readonly patterns: readonly string[]; readonly rest: string } => {
    const { exclude_re: patterns = [], ...rest } = Bun.TOML.parse(text) as { exclude_re?: string[] };

    return { patterns, rest: JSON.stringify(rest) };
  };
  const old = read(before);
  const current = read(after);
  const added = current.patterns.filter((pattern) => !old.patterns.includes(pattern));
  const named = mutants.filter(({ verdict }) => verdict === 'excluded').map(({ pattern }) => pattern);

  return [
    ...(old.rest === current.rest && old.patterns.every((pattern) => current.patterns.includes(pattern)) ? [] : [`${CONFIG}: only new patterns may be added to exclude_re`]),
    ...added.filter((pattern) => /:\\?\d/u.test(pattern)).map((pattern) => `${CONFIG}: a pattern may have no number of a line: ${pattern}`),
    ...added.filter((pattern) => !named.includes(pattern)).map((pattern) => `${CONFIG}: no verdict has the pattern: ${pattern}`),
    ...[...new Set(named)].filter((pattern) => !added.includes(pattern)).map((pattern) => `${CONFIG}: the pattern was not added to exclude_re: ${pattern}`),
  ];
};

/** The new patterns have to leave out what the answer says, and nothing else. */
const exclusionIssues = (lists: Lists, { mutants }: Answer): readonly string[] => {
  const excluded = mutants.filter(({ verdict }) => verdict === 'excluded').map(({ mutant }) => ({ mutant, place: placeOf(mutant, lists) }));
  const expected = new Set(excluded.map(({ place }) => place));
  // A repair has changed how many there are of the name, so which one it was cannot be told.
  const moved = new Set(excluded.filter(({ place }) => place === undefined).map(({ mutant }) => withoutPlace(mutant)));
  const kept = new Set(lists.kept);
  const now = new Set(lists.now);

  return [
    ...lists.now.filter((name) => !kept.has(name) && !expected.has(name) && !moved.has(withoutPlace(name))).map((name) => `a pattern leaves out this one too: ${name}`),
    ...excluded.filter(({ place }) => place !== undefined && kept.has(place)).map(({ mutant }) => `the pattern does not leave it out: ${mutant}`),
    ...lists.kept.filter((name) => !now.has(name)).map((name) => `it was left out before and is not any more: ${name}`),
  ];
};

/** What is wrong with a whole answer. A good one has nothing. */
export const issuesOfAnswer = (input: {
  readonly answer: Answer;
  readonly changed: readonly string[];
  readonly configAfter: string;
  readonly configBefore: string;
  readonly lists: Lists;
  readonly missed: readonly string[];
}): readonly string[] => {
  const { answer, changed, configAfter, configBefore, lists, missed } = input;

  return [
    ...pathIssues(changed),
    ...missed.flatMap((mutant) => {
      const verdicts = answer.mutants.filter((verdict) => verdict.mutant === mutant).length;

      return verdicts === 1 ? [] : [`${String(verdicts)} verdicts instead of one: ${mutant}`];
    }),
    ...verdictIssues(missed, answer),
    ...configIssues(configBefore, configAfter, answer),
    ...exclusionIssues(lists, answer),
  ];
};

/** What has to be tried again: the caught mutants where they are now, and only the tests that the answer names. */
export const againOf = (answer: Answer, lists: Lists): { readonly filter: string; readonly mutants: readonly string[]; readonly packages: readonly string[]; readonly unmatched: readonly string[] } => {
  const caught = answer.mutants.filter(({ verdict }) => verdict === 'caught').map((verdict) => ({ ...verdict, place: placeOf(verdict.mutant, lists) }));
  const placed = caught.filter(({ place }) => place !== undefined);

  return {
    filter: [...new Set(caught.map((verdict) => `(package(=${verdict.package}) & test(=${verdict.test}))`))].join(' | '),
    mutants: placed.flatMap(({ place }) => place ?? []),
    packages: [...new Set(caught.map((verdict) => verdict.package))],
    unmatched: caught.filter(({ place }) => place === undefined).map(({ mutant }) => mutant),
  };
};

/** Text of Claude on one line. It can neither hide what follows nor call anybody. */
const plain = (text: string): string => {
  const line = text.replaceAll(/\s+/gu, ' ').trim().replaceAll('<!--', '<! --').replaceAll(/@(?=\w)/gu, '@\u200B');

  return line.length > 500 ? `${line.slice(0, 500)}…` : line;
};

const code = (text: string): string => `\`${plain(text).replaceAll('`', "'")}\``;

const faultLines = ({ faults }: Answer): readonly string[] => faults.map(({ repair, test, what }) => `Chyba: ${plain(what)} Oprava: ${plain(repair)} Test: ${code(test)}`);

/** The description of the pull request, in the form that plan.ts asks for. */
export const bodyOf = (wave: Wave, most = 50): string => {
  const { answer, count, crate, files, missed, number, unmatched, url } = wave;
  const some = (items: readonly string[]): readonly string[] => (items.length <= most ? items : [...items.slice(0, most), `Dalších ${String(items.length - most)} je v odpovědi Clauda v [běhu](${url}).`]);
  const of = (verdict: Verdict['verdict']): readonly Verdict[] => answer.mutants.filter((other) => other.verdict === verdict);
  const withReason = (verdict: Verdict['verdict']): readonly string[] => of(verdict).map(({ mutant, reason }) => `${code(mutant)}: ${plain(reason)}`);
  const tests = Map.groupBy(of('caught'), (verdict) => `${code(verdict.test)} v ${code(verdict.package)}`);

  const sections = [
    {
      title: 'Vyzkoušet další soubory',
      goal: `Soubory vlny ${String(number)} jsou v \`${EXAMINED}\` a další vlna je už nebere.`,
      items: [`Vyzkoušených mutantů: ${String(count)}, souborů: ${String(files.length)}.`, `Testy si všimly: ${String(count - missed.length)}, uniklo jim: ${String(missed.length)}.`, ...files.map(code)],
    },
    {
      title: 'Doplnit testy',
      goal: 'Co testům uniklo, zachytí test.',
      items: [...tests].map(([test, its]) => `${test}, mutantů: ${String(its.length)}`),
    },
    {
      title: 'Opravit nalezené chyby',
      goal: 'Chyba v kódu aplikace je opravená a hlídá ji test.',
      items: faultLines(answer),
    },
    {
      title: 'Vynechat, co zachytit nejde',
      goal: `Mutanty, kterých si žádný test všimnout nemůže, vynechává \`${CONFIG}\`.`,
      items: withReason('excluded'),
    },
    {
      title: 'Nechat otevřené',
      goal: 'Tyhle mutanty zůstávají nezachycené a je napsané proč.',
      items: withReason('left'),
    },
    {
      title: 'Ověřit ručně',
      goal: 'Oprava změnila počet stejných míst, takže tyhle mutanty workflow znovu nevyzkoušelo.',
      items: unmatched.map(code),
    },
    {
      title: 'Rozhodnout otázky',
      goal: 'Autor ví, kde není jasné, které chování je správné. Sloučení na to nečeká.',
      items: answer.questions.map((question) => `Otázka: ${plain(question)}`),
    },
  ]
    .filter(({ items }) => items.length > 0)
    .map(({ goal, items, title }, index) => `## ${String(index + 1)}. ${title}\n\nCíl: ${goal}\n\n${some(items).map((item) => `- ${item}`).join('\n')}\n`);

  const body = `# Vlna mutants ${String(number)}: ${crate}\n\nSchválně rozbitý kód, kterého si testy nevšimly ([běh](${url})).\n\n${sections.join('\n')}`;

  return body.length > LONGEST_BODY && most > 1 ? bodyOf(wave, Math.floor(most / 2)) : body;
};

/** What the owner has to know at once: a changed behaviour of the application, or a question. */
export const commentOf = (answer: Answer, owner: string): string | undefined => {
  const items = [...faultLines(answer), ...answer.questions.map((question) => `Otázka: ${plain(question)}`)];

  return items.length === 0 ? undefined : `**@${owner} Vlna našla chybu, nebo má otázku. Sloučí se sama, tohle si projdi.**\n\n${items.map((item) => `- ${item}`).join('\n')}\n`;
};

/** The next wave as outputs of a job. The crate is empty when there is nothing left. */
const pick = async (list: string, size: string, branch: string): Promise<string> => {
  const { files, last } = examinedOf(await Bun.file(EXAMINED).text());

  if (branch !== `mutants-${String(last + 1)}`) {
    throw new Error(`The next wave is ${String(last + 1)}, its branch has to be mutants-${String(last + 1)} and not ${branch}.`);
  }

  if (!/^[1-9]\d*$/u.test(size)) {
    throw new Error(`The size has to be a number of mutants, not ${size}.`);
  }

  const order = linesOf(await Bun.file(ORDER).text()).filter((line) => !line.startsWith('#'));
  const choice = choose((await Bun.file(list).json()) as Mutant[], order, files, Number(size));

  return [`number=${String(last + 1)}`, `crate=${choice?.crate ?? ''}`, `count=${String(choice?.count ?? 0)}`, `files=${JSON.stringify(choice?.files ?? [])}`, `parts=${JSON.stringify(partsOwn(choice?.crate ?? '', choice?.count ?? 0))}`].join('\n');
};

/** Reads the answer with the lists that mutants-wave.sh made in the folder, and writes there what it has to try. */
const judge = async (folder: string, missedFile: string, answerFile: string, isWhole: boolean): Promise<readonly string[]> => {
  const read = async (name: string): Promise<readonly string[]> => linesOf(await Bun.file(`${folder}/${name}`).text());
  const missed = linesOf(await Bun.file(missedFile).text());
  const answer = (await Bun.file(answerFile).json()) as Answer;
  const lists = { before: await read('before.txt'), kept: await read('kept.txt'), now: await read('now.txt') };
  const again = againOf(answer, lists);

  await Promise.all([
    Bun.write(`${folder}/again.txt`, again.mutants.map((mutant) => `${mutant}\n`).join('')),
    Bun.write(`${folder}/unmatched.txt`, again.unmatched.map((mutant) => `${mutant}\n`).join('')),
    Bun.write(`${folder}/packages.txt`, again.packages.map((name) => `${name}\n`).join('')),
    Bun.write(`${folder}/filter.txt`, again.filter),
  ]);

  return isWhole
    ? issuesOfAnswer({ answer, missed, lists, changed: await read('changed.txt'), configBefore: await Bun.file(`${folder}/base/${CONFIG}`).text(), configAfter: await Bun.file(CONFIG).text() })
    : verdictIssues(missed, answer);
};

/** Adds the wave to the state and writes `body.md`, and `comment.md` when there is something to say. */
const publish = async (folder: string): Promise<void> => {
  const { COUNT, CRATE, FILES, NUMBER, OWNER, URL } = process.env;
  const textOf = async (name: string): Promise<string> => ((await Bun.file(`${folder}/${name}`).exists()) ? Bun.file(`${folder}/${name}`).text() : '');
  const answer = JSON.parse((await textOf('answer.json')) || JSON.stringify(NOTHING)) as Answer;
  const files = JSON.parse(FILES ?? '') as string[];
  const comment = commentOf(answer, OWNER ?? '');

  mkdirSync(folder, { recursive: true });
  await Bun.write(EXAMINED, withWave(await Bun.file(EXAMINED).text(), Number(NUMBER), files));
  await Bun.write(
    `${folder}/body.md`,
    bodyOf({ answer, files, count: Number(COUNT), crate: CRATE ?? '', missed: linesOf(await textOf('missed.txt')), number: Number(NUMBER), unmatched: linesOf(await textOf('unmatched.txt')), url: URL ?? '' }),
  );

  if (comment !== undefined) {
    await Bun.write(`${folder}/comment.md`, comment);
  }
};

const fail = (issues: readonly string[]): void => {
  process.stderr.write(issues.map((issue) => `wave: ${issue}\n`).join(''));
  process.exitCode = issues.length === 0 ? 0 : 1;
};

if (import.meta.main) {
  const [command, first = '', second = '', third = ''] = Bun.argv.slice(2);

  switch (command) {
    // <list.json> <size> <branch>
    case 'pick':
      process.stdout.write(`${await pick(first, second, third)}\n`);
      break;
    // <missed.txt> <crate>
    case 'gather': {
      const missed = linesOf(await Bun.file(first).text()).length;

      process.stdout.write(`missed=${String(missed)}\nparts=${JSON.stringify(partsAbove(second, missed))}\n`);
      break;
    }
    // <folder> <missed.txt> <answer.json>
    case 'try':
    case 'check':
      fail(await judge(first, second, third, command === 'check'));
      break;
    // The changed paths come on the input.
    case 'paths':
      fail(pathIssues(linesOf(await Bun.stdin.text())));
      break;
    // <folder>
    case 'publish':
      await publish(first);
      break;
    default:
      fail([`no command is called ${command ?? ''}`]);
  }
}
