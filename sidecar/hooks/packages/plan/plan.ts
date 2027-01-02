import * as z from 'zod';
import { SUBJECT } from '@claude-hooks/commit';
import type { Hook, HookInput } from '@claude-hooks/hook';
import { context, defineHook, eventHandler } from '@claude-hooks/hook';

/**
 * A plan: its title names the branch and the pull request, each section becomes one commit.
 */
export interface Plan {
  readonly sections: readonly Section[];
  readonly title: string;
}

/**
 * A section of a plan. `heading` is the subject of its commit, `items` are the points of its first level.
 */
export interface Section {
  readonly heading: string;
  readonly items: readonly string[];
  readonly number: number;
}

interface Draft {
  readonly code: number;
  readonly out: string;
}

interface Fault {
  readonly line: number;
  readonly rule: string;
}

interface Found extends Plan {
  readonly issues: readonly string[];
}

interface Line {
  readonly line: number;
  readonly text: string;
}

interface Part {
  readonly body: readonly Line[];
  readonly heading: Line;
  readonly subject: string;
}

const BRANCH_LENGTH = 50;
const MOST_ISSUES = 10;
const POINT = /^\d+\. (?=\S)/u;

const TEMPLATE = `# {> Title of the plan: it names the branch and the pull request <}

{> Why the plan exists. A short paragraph, it may be left out <}

## 1. {> scope: subject of the commit that this section becomes <}

1. {> One part of the change, a sentence at most <}
   - {> Details and context for the work. They do not go to the commit message <}`;

const EXAMPLE = `# Sidebar rail

The sidebar takes a third of a small window. A rail of icons lets it stay narrow.

## 1. sidebar: a rail of icons switches the panels

1. The rail has an icon for each panel, in the order of the settings.
   - The icons are in \`assets/icons\`.
2. A click on an icon opens its panel and a second click closes it.

## 2. settings: the rail can be turned off

1. \`sidebar.rail\` hides the rail, the panels then open by their commands.`;

/**
 * The name of the branch of a plan, also of its worktree and of its file in `docs/plans/`: the title in small ASCII letters and digits joined by dashes.
 */
export const branchOf = (title: string): string =>
  title
    .normalize('NFKD')
    .replaceAll(/\p{M}/gu, '')
    .toLowerCase()
    .replaceAll(/[^a-z0-9]+/gu, '-')
    .replaceAll(/^-|-$/gu, '');

/**
 * The commit message of a section: its heading, a blank line and its points of the first level. The details under the points stay in the plan.
 */
export const messageOf = ({ heading, items }: Section): string =>
  [heading, '', ...items.map((item, index) => `${String(index + 1)}. ${item}`)].join('\n');

const topLinesOf = (text: string): readonly Line[] => {
  let fence = '';

  return text
    .replaceAll(/\r\n?/gu, '\n')
    .split('\n')
    .map((line, index) => ({ line: index + 1, text: line.trimEnd() }))
    .filter(({ text: line }) => {
      const isInside = fence !== '';
      const mark = /^(?:`{3,}|~{3,})/u.exec(line)?.[0] ?? '';

      if (!isInside) {
        fence = mark;
      } else if (line === fence) {
        fence = '';
      }

      return !isInside && /^\S/u.test(line);
    });
};

const titleFaults = (title: string, line: number): readonly Fault[] => {
  if (title === '') {
    return [{ line, rule: 'The plan starts with its title `# Title`.' }];
  }

  const { length } = branchOf(title);

  return length > 0 && length <= BRANCH_LENGTH
    ? []
    : [{ line, rule: `The title names the branch, in letters and digits and in ${String(BRANCH_LENGTH)} characters at most.` }];
};

const partsOf = (lines: readonly Line[]): readonly Part[] => {
  const parts: { body: Line[]; heading: Line; subject: string }[] = [];

  for (const line of lines) {
    if (/^#{1,6}(?:\s|$)/u.test(line.text)) {
      parts.push({ body: [], heading: line, subject: line.text.replace(/^#+\s*(?:\d+\.\s+)?/u, '') });
    } else {
      parts.at(-1)?.body.push(line);
    }
  }

  return parts;
};

const partFaults = ({ body, heading, subject }: Part, index: number, parts: readonly Part[]): readonly Fault[] => {
  const number = /^## (?<number>\d+)\. \S/u.exec(heading.text)?.groups?.number;
  const isSection = number !== undefined;
  const isRepeated = parts.slice(0, index).some((part) => part.subject === subject);

  return [
    { ...heading, isBroken: !isSection, rule: 'A heading is a section `## N. scope: subject`, the plan has no other headings.' },
    {
      ...heading,
      isBroken: isSection && number !== String(index + 1),
      rule: `The section has the number ${number ?? ''}, ${String(index + 1)} is expected.`,
    },
    {
      ...heading,
      isBroken: isSection && !SUBJECT.test(subject),
      rule: 'The heading becomes a commit: `scope: subject`, the scope in small letters and no full stop at the end.',
    },
    { ...heading, isBroken: isSection && isRepeated, rule: 'Another section has the same heading, a commit is found by it.' },
    { ...heading, isBroken: body.every(({ text }) => !POINT.test(text)), rule: 'The section has no point.' },
    ...body.map((line) => ({
      ...line,
      isBroken: !POINT.test(line.text),
      rule: 'A section has only a numbered list. Details belong under a point, indented.',
    })),
  ].filter(({ isBroken }) => isBroken);
};

/**
 * Reads a plan and lists what is wrong with its form, each fault with its line.
 *
 * The form: a title `#`, then an optional paragraph, then the sections `## N. scope: subject` numbered from 1. A section has only a numbered list, anything else belongs under a point, indented.
 */
export const readPlan = (text: string): Found => {
  const lines = topLinesOf(text);
  const { line: start, text: opening } = lines[0] ?? { line: 1, text: '' };
  const title = /^# (?<title>\S.*)$/u.exec(opening)?.groups?.title ?? '';
  const rest = lines.slice(title === '' ? 0 : 1);
  const parts = partsOf(rest);
  const intro = rest.slice(0, parts[0] === undefined ? undefined : rest.indexOf(parts[0].heading));

  const faults: readonly Fault[] = [
    ...titleFaults(title, start),
    ...intro
      .filter((line) => /^(?:[-*+]|\d+[.)])\s|^(?:`{3}|~{3})/u.test(line.text))
      .map(({ line }) => ({ line, rule: 'Between the title and the first section there is only a paragraph of text.' })),
    ...(parts.length === 0 ? [{ line: (lines.at(-1) ?? { line: 1 }).line, rule: 'The plan has no section `## 1. scope: subject`.' }] : []),
    ...parts.flatMap((part, index) => partFaults(part, index, parts)),
  ];

  return {
    title,
    issues: [
      ...faults.slice(0, MOST_ISSUES).map(({ line, rule }) => `Line ${String(line)}: ${rule}`),
      ...(faults.length > MOST_ISSUES ? [`There are ${String(faults.length - MOST_ISSUES)} more faults.`] : []),
    ],
    sections: parts.map(({ body, subject }, index) => ({
      heading: subject,
      number: index + 1,
      items: body.filter((line) => POINT.test(line.text)).map((line) => line.text.replace(POINT, '')),
    })),
  };
};

const planSchema = z.looseObject({
  plan: z.string().superRefine((plan, issues) => {
    for (const message of readPlan(plan).issues) {
      issues.addIssue({ code: 'custom', message });
    }
  }),
});

const TASKS = 'Create a task for each section of the plan (TaskCreate) and keep the list up to date: the user follows the work by it.';

const STEPS = [
  '1. Call the tool EnterWorktree with `path` set to that folder and work only there.',
  `2. ${TASKS}`,
  '3. Implement one section at a time. When it is done, run `task commit`: it checks the change and commits it with the message of the section.',
  '4. After the last section `task commit` pushes the branch and opens the pull request, which merges itself when its checks pass. Watch them with `gh pr checks --watch`.',
  '5. When a check fails there, repair it and run `task commit SECTION=<number of the section that the repair belongs to>`.',
].join('\n');

/**
 * The hook for `ExitPlanMode`. A plan in the wrong form is refused (`PreToolUse`) with the template, an example and the list of its faults.
 *
 * `PostToolUse` comes only when the user has approved the plan: `draft` makes the branch and the worktree of the plan, and the agent is told where to work and how.
 */
export const createPlanHook = ({ draft }: { readonly draft: (file: string, cwd: string) => Promise<Draft> }): Hook => {
  const fileOf = ({ tool_input: toolInput, tool_response: toolResponse }: HookInput): string | undefined => {
    const fields = z.looseObject({ filePath: z.string().optional(), planFilePath: z.string().optional(), isAgent: z.boolean().optional() });
    const response = fields.safeParse(toolResponse).data;

    return response?.isAgent === true ? undefined : (response?.filePath ?? fields.safeParse(toolInput).data?.planFilePath);
  };

  const afterApproval = async (input: HookInput): Promise<string> => {
    const file = fileOf(input);

    if (file === undefined) {
      return `The plan is approved. ${TASKS}`;
    }

    const { code, out } = await draft(file, input.cwd ?? '.');

    if (code !== 0) {
      return `The plan is approved, but its branch could not be made:\n\n${out.trim()}\n\nRepair the cause and run \`task draft PLAN=${file}\`.`;
    }

    const { branch, worktree } = /^branch: (?<branch>.+)\nworktree: (?<worktree>.+)$/mu.exec(out)?.groups ?? {};

    return branch === undefined || worktree === undefined
      ? `The plan is approved. No branch was made for it: ${out.trim()}\n\n${TASKS}`
      : `The plan is approved. Its branch \`${branch}\` is ready in the worktree ${worktree}\n\n${STEPS}`;
  };

  return defineHook({
    PreToolUse: { ExitPlanMode: {} },
    PostToolUse: { ExitPlanMode: { timeout: 300 } },
    command: async (input) =>
      input.hook_event_name === 'PostToolUse'
        ? context('PostToolUse', await afterApproval(input))
        : eventHandler({
            value: input.tool_input,
            schema: planSchema,
            message: `The plan has the wrong form. Fix it by the template and the example and hand it in again.\n\n<template>\n${TEMPLATE}\n</template>`,
            example: EXAMPLE,
          }),
  });
};
