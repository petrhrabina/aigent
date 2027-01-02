import { expect, test } from 'bun:test';
import type { HookInput } from '@claude-hooks/hook';
import { branchOf, createPlanHook, messageOf, readPlan } from '#plan';

const PLAN = `# Sidebar rail

The sidebar takes a third of a small window.

## 1. sidebar: a rail of icons switches the panels

1. The rail has an icon for each panel.
   - The icons are in \`assets/icons\`.

   \`\`\`rust
   # not a heading
   \`\`\`
2. A click on an icon opens its panel.

## 2. settings: the rail can be turned off

1. \`sidebar.rail\` hides the rail.
`;

const issuesOf = (plan: string): readonly string[] => readPlan(plan).issues;

const MADE = { code: 0, out: '' };

const run = async (input: Partial<HookInput>, draft = MADE): Promise<{ readonly drafts: readonly string[]; readonly text: string }> => {
  const drafts: string[] = [];
  const hook = createPlanHook({
    draft: (file, cwd) => {
      drafts.push(`${cwd}: ${file}`);

      return Promise.resolve(draft);
    },
  });
  const output = await hook.run({ hook_event_name: 'PreToolUse', tool_name: 'ExitPlanMode', cwd: '/repo', ...input });
  const { additionalContext = '', permissionDecisionReason = '' } = {
    additionalContext: undefined,
    permissionDecisionReason: undefined,
    ...output?.hookSpecificOutput,
  };

  return { drafts, text: `${additionalContext}${permissionDecisionReason}` };
};

test('a plan is its title and its sections with the points of the first level', () => {
  expect(readPlan(PLAN)).toEqual({
    issues: [],
    title: 'Sidebar rail',
    sections: [
      {
        number: 1,
        heading: 'sidebar: a rail of icons switches the panels',
        items: ['The rail has an icon for each panel.', 'A click on an icon opens its panel.'],
      },
      { number: 2, heading: 'settings: the rail can be turned off', items: ['`sidebar.rail` hides the rail.'] },
    ],
  });
});

test('the commit message of a section is its heading and its points, without the details', () => {
  expect(messageOf(readPlan(PLAN).sections[0] ?? { heading: '', items: [], number: 0 })).toBe(
    'sidebar: a rail of icons switches the panels\n\n1. The rail has an icon for each panel.\n2. A click on an icon opens its panel.',
  );
});

test.each([
  ['Sidebar rail', 'sidebar-rail'],
  ['  Přepínání panelů: 2. kolo!  ', 'prepinani-panelu-2-kolo'],
  ['CI & hooks (v2)', 'ci-hooks-v2'],
  ['???', ''],
])('the branch of %p is %p', (title, branch) => {
  expect(branchOf(title)).toBe(branch);
});

test.each([
  ['no title', '## 1. docs: x\n\n1. y', ['Line 1: The plan starts with its title `# Title`.']],
  ['an empty plan', '', ['Line 1: The plan starts with its title `# Title`.', 'Line 1: The plan has no section `## 1. scope: subject`.']],
  [
    'a title of signs only',
    '# ???\n\n## 1. docs: x\n\n1. y',
    ['Line 1: The title names the branch, in letters and digits and in 50 characters at most.'],
  ],
  [
    'a long title',
    `# ${'long '.repeat(11)}\n\n## 1. docs: x\n\n1. y`,
    ['Line 1: The title names the branch, in letters and digits and in 50 characters at most.'],
  ],
  ['no section', '# T\n\nWhy.', ['Line 3: The plan has no section `## 1. scope: subject`.']],
  [
    'a list before the first section',
    '# T\n\n- why\n\n## 1. docs: x\n\n1. y',
    ['Line 3: Between the title and the first section there is only a paragraph of text.'],
  ],
  [
    'a heading of another level',
    '# T\n\n## 1. docs: x\n\n1. y\n\n### More\n\n1. z',
    ['Line 7: A heading is a section `## N. scope: subject`, the plan has no other headings.'],
  ],
  [
    'a heading without a number',
    '# T\n\n## docs: x\n\n1. y',
    ['Line 3: A heading is a section `## N. scope: subject`, the plan has no other headings.'],
  ],
  ['a wrong number', '# T\n\n## 2. docs: x\n\n1. y', ['Line 3: The section has the number 2, 1 is expected.']],
  [
    'a heading that is no subject of a commit',
    '# T\n\n## 1. Write the docs.\n\n1. y',
    ['Line 3: The heading becomes a commit: `scope: subject`, the scope in small letters and no full stop at the end.'],
  ],
  [
    'the same heading twice',
    '# T\n\n## 1. docs: x\n\n1. y\n\n## 2. docs: x\n\n1. z',
    ['Line 7: Another section has the same heading, a commit is found by it.'],
  ],
  [
    'a paragraph in a section',
    '# T\n\n## 1. docs: x\n\nGoal: y\n\n1. z',
    ['Line 5: A section has only a numbered list. Details belong under a point, indented.'],
  ],
  [
    'bullets in a section',
    '# T\n\n## 1. docs: x\n\n- y',
    ['Line 3: The section has no point.', 'Line 5: A section has only a numbered list. Details belong under a point, indented.'],
  ],
  [
    'a fence in a section is one fault',
    '# T\n\n## 1. docs: x\n\n1. y\n\n```\n## no\ntext\n```',
    ['Line 7: A section has only a numbered list. Details belong under a point, indented.'],
  ],
  ['a section without a point', '# T\n\n## 1. docs: x\n\n## 2. docs: z\n\n1. y', ['Line 3: The section has no point.']],
])('a fault: %s', (_name, plan, issues) => {
  expect(issuesOf(plan)).toEqual(issues);
});

test('of many faults only the first ten are listed', () => {
  const issues = issuesOf(`# T\n\n## 1. docs: x\n\n1. y\n${'- z\n'.repeat(13)}`);

  expect(issues).toHaveLength(11);
  expect(issues.at(-1)).toBe('There are 3 more faults.');
});

test('windows line ends are read as well', () => {
  expect(issuesOf(PLAN.replaceAll('\n', '\r\n'))).toEqual([]);
});

test('a right plan passes and a wrong one is refused with the template, the example and its faults', async () => {
  expect(await run({ tool_input: { plan: PLAN } })).toEqual({ drafts: [], text: '' });

  const { text } = await run({ tool_input: { plan: '# T\n\n## 1. Write.\n\n1. y' } });
  const example = /<example>\n(?<example>[\s\S]*)\n<\/example>/u.exec(text)?.groups?.example ?? '';

  expect(text).toStartWith(
    'The plan has the wrong form. Fix it by the template and the example and hand it in again.\n\n<template>\n# {> Title',
  );
  expect(text).toEndWith(
    '</example>\n\n- Line 3: The heading becomes a commit: `scope: subject`, the scope in small letters and no full stop at the end.',
  );
  expect(issuesOf(example)).toEqual([]);
});

test('an input without a plan is refused', async () => {
  const { text } = await run({ tool_input: {} });

  expect(text).toStartWith('The plan has the wrong form.');
});

test('after the approval the branch is made and the agent is told where to work', async () => {
  const approved = { hook_event_name: 'PostToolUse', tool_response: { filePath: '/plans/a.md', isAgent: false } };
  const { drafts, text } = await run(approved, {
    code: 0,
    out: 'main is up to date\nbranch: sidebar-rail\nworktree: /repo/.claude/worktrees/sidebar-rail\n',
  });

  expect(drafts).toEqual(['/repo: /plans/a.md']);
  expect(text).toStartWith(
    'The plan is approved. Its branch `sidebar-rail` is ready in the worktree /repo/.claude/worktrees/sidebar-rail\n\n1. Call the tool EnterWorktree',
  );
  expect(text).toContain('run `task commit`');
});

test('the path of the plan may come in the input of the tool', async () => {
  const { drafts } = await run({
    hook_event_name: 'PostToolUse',
    tool_input: { plan: PLAN, planFilePath: '/plans/b.md' },
    tool_response: {},
  });

  expect(drafts).toEqual(['/repo: /plans/b.md']);
});

test('out of main no branch is made and the agent is told why', async () => {
  const { text } = await run(
    { hook_event_name: 'PostToolUse', tool_response: { filePath: '/plans/a.md' } },
    { code: 0, out: 'This is not main.\n' },
  );

  expect(text).toStartWith('The plan is approved. No branch was made for it: This is not main.\n\nCreate a task for each section');
});

test('a draft that failed is told with its output and the command to repeat', async () => {
  const { text } = await run(
    { hook_event_name: 'PostToolUse', tool_response: { filePath: '/plans/a.md' } },
    { code: 1, out: 'The branch x exists.\n' },
  );

  expect(text).toBe(
    'The plan is approved, but its branch could not be made:\n\nThe branch x exists.\n\nRepair the cause and run `task draft PLAN=/plans/a.md`.',
  );
});

test.each([
  ['the plan of an agent', { filePath: '/plans/a.md', isAgent: true }],
  ['a plan without a file', {}],
])('%s makes no branch', async (_name, response) => {
  const { drafts, text } = await run({ hook_event_name: 'PostToolUse', tool_response: response });

  expect(drafts).toEqual([]);
  expect(text).toStartWith('The plan is approved. Create a task for each section');
});
