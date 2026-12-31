/**
 * Checks that the description of a pull request is its plan. All other jobs of ci.yml wait for it, and
 * Claude measures its fixes against that plan.
 *
 *     gh pr view 1 --json body --jq .body | bun .github/scripts/plan.ts
 *
 * The rules are those of the hook of the author for `ExitPlanMode` (claude-hooks, packages/plan/plan.ts),
 * which is in no public place. Who changes one changes the other.
 */
import { appendFileSync } from 'node:fs';

type Block =
  | {
      readonly items: { readonly line: number; text: string }[];
      readonly kind: 'list';
      readonly line: number;
    }
  | { readonly kind: 'fence' | 'rule'; readonly line: number }
  | {
      readonly kind: 'heading';
      readonly level: number;
      readonly line: number;
      readonly text: string;
    }
  | {
      readonly kind: 'paragraph';
      readonly line: number;
      readonly text: string;
    };

interface Issue {
  readonly line: number;
  readonly rule: string;
}

const GOAL = 'Cíl:';

const TEMPLATE = `# {> Název plánu <}

## 1. {> Název úkolu <}

${GOAL} {> Cílový stav po dokončení úkolu <}

- {> Kritérium, které musí platit, aby byl úkol hotový <}`;

const blocksOf = (lines: readonly string[]): readonly Block[] => {
  const listMarker = /^(?:[-*+]|\d+[.)])(?=[ \t]|$)/u;
  const checkbox = /^\[[ x]\](?=\s|$)/iu;
  const blocks: Block[] = [];

  const endOfFence = (index: number): number | undefined => {
    const fence = /^\s*(?<fence>`{3,}|~{3,})/u.exec(lines[index] ?? '')?.groups?.fence;

    if (fence === undefined) {
      return undefined;
    }

    const close = new RegExp(String.raw`^\s*${fence.charAt(0)}{${String(fence.length)},}\s*$`, 'u');
    const end = lines.findIndex((other, at) => at > index && close.test(other));

    return end === -1 ? lines.length : end;
  };

  const blockOf = (text: string, line: number): Block => {
    const heading = /^(?<marks>#{1,6})(?:[ \t](?<title>.*))?$/u.exec(text)?.groups;

    if (heading?.marks !== undefined) {
      return {
        kind: 'heading',
        line,
        level: heading.marks.length,
        text: (heading.title ?? '').trim(),
      };
    }

    if (listMarker.test(text)) {
      return {
        kind: 'list',
        line,
        items: [
          {
            line,
            text: text.replace(listMarker, '').trim().replace(checkbox, '').trim(),
          },
        ],
      };
    }

    return /^---[ \t]*$/u.test(text) ? { kind: 'rule', line } : { kind: 'paragraph', line, text: text.trim() };
  };

  const add = (block: Block, isAfterBlank: boolean): void => {
    const last = blocks.at(-1);

    if (block.kind === 'list' && last?.kind === 'list') {
      last.items.push(...block.items);
    } else if (isAfterBlank || block.kind !== 'paragraph' || last?.kind !== 'paragraph') {
      blocks.push(block);
    }
  };

  const continueItem = (text: string): void => {
    const last = blocks.at(-1);
    const item = last?.kind === 'list' ? last.items.at(-1) : undefined;

    if (item !== undefined) {
      item.text += ` ${text}`;
    }
  };

  for (let index = 0; index < lines.length; index += 1) {
    const text = lines[index] ?? '';
    const line = index + 1;
    const end = endOfFence(index);

    if (/^\s+\S/u.test(text)) {
      continueItem(text.trim());
    } else if (text.trim() !== '') {
      add(end === undefined ? blockOf(text, line) : { kind: 'fence', line }, lines[index - 1]?.trim() === '');
    }

    index = end ?? index;
  }

  return blocks;
};

/** What is wrong with the plan, each with its line. A good one has nothing. */
export const issuesOf = (plan: string): readonly string[] => {
  const titleIssues = (first: Block | undefined): readonly Issue[] => {
    if (first === undefined) {
      return [{ line: 1, rule: 'Chybí nadpis `# Název plánu`.' }];
    }

    if (first.kind !== 'heading' || first.level !== 1) {
      return [
        {
          line: first.line,
          rule: 'Plán musí začínat nadpisem `# Název plánu`.',
        },
      ];
    }

    return first.text === '' ? [{ line: first.line, rule: 'Nadpis `#` nemá text.' }] : [];
  };

  const headingIssues = (heading: Block, expected: number): readonly Issue[] => {
    const number = heading.kind === 'heading' ? /^(?<number>\d+)\.\s+\S/u.exec(heading.text)?.groups?.number : undefined;

    if (number === undefined) {
      return [
        {
          line: heading.line,
          rule: 'Nadpis úkolu musí mít tvar `## N. Název úkolu`.',
        },
      ];
    }

    return Number(number) === expected
      ? []
      : [
          {
            line: heading.line,
            rule: `Úkol má číslo ${number}, čeká se ${String(expected)}.`,
          },
        ];
  };

  const goalIssues = (heading: Block, goal: Block | undefined): readonly Issue[] => {
    if (goal?.kind !== 'paragraph' || !goal.text.startsWith(GOAL)) {
      return [{ line: heading.line, rule: `Pod nadpisem úkolu chybí \`${GOAL} …\`.` }];
    }

    return goal.text.slice(GOAL.length).trim() === '' ? [{ line: goal.line, rule: `\`${GOAL}\` nemá text.` }] : [];
  };

  const criteriaIssues = (heading: Block, section: readonly Block[]): readonly Issue[] => {
    const lists = section.filter((block) => block.kind === 'list');

    return lists.length === 0
      ? [{ line: heading.line, rule: 'Úkol nemá seznam kritérií.' }]
      : lists.flatMap(({ items }) =>
          items
            .filter(({ text }) => text === '')
            .map(({ line }) => ({
              line,
              rule: 'Položka kritérií je prázdná.',
            })),
        );
  };

  const lines = plan.replaceAll(/\r\n?/gu, '\n').split('\n');
  const blocks = blocksOf(lines);
  const isTask = (block: Block): boolean => block.kind === 'heading' && block.level === 2;
  const starts = blocks.flatMap((block, index) => (isTask(block) ? { heading: block, index } : []));

  const tasks = starts.flatMap(({ heading, index }, order) => {
    const section = blocks.slice(index + 1, starts[order + 1]?.index);

    return [...headingIssues(heading, order + 1), ...goalIssues(heading, section[0]), ...criteriaIssues(heading, section)];
  });

  const missing = {
    line: lines.length,
    rule: 'Chybí úkol `## 1. Název úkolu`.',
  };

  return [...titleIssues(blocks[0]), ...(starts.length === 0 ? [missing] : tasks)].map(({ line, rule }) => `Řádek ${String(line)}: ${rule}`);
};

/** What the author of the pull request reads. */
export const report = (issues: readonly string[]): string =>
  issues.length === 0
    ? 'Popis PR obsahuje platný plán.'
    : `Popis PR musí být plán v tomhle tvaru. Uprav ho, kontrola se pustí sama.

${issues.map((issue) => `- ${issue}`).join('\n')}

\`\`\`md
${TEMPLATE}
\`\`\``;

if (import.meta.main) {
  const issues = issuesOf(await Bun.stdin.text());
  const text = `${report(issues)}\n`;

  process.stdout.write(text);

  if (process.env.GITHUB_STEP_SUMMARY !== undefined) {
    appendFileSync(process.env.GITHUB_STEP_SUMMARY, text);
  }

  process.exitCode = issues.length === 0 ? 0 : 1;
}
