import { expect, test } from 'bun:test';
import { createAskHook } from '#ask';

const GOOD = { label: 'Varianta A (Doporučeno)', description: 'Pro: rychlé. Proti: méně přesné.' };

const reasonOf = async (toolInput: unknown, { isInZed = true, tool = 'AskUserQuestion' } = {}): Promise<string> => {
  const output = await createAskHook({ isInZed }).run({ hook_event_name: 'PreToolUse', tool_name: tool, tool_input: toolInput });

  return output !== undefined && 'permissionDecisionReason' in output.hookSpecificOutput
    ? output.hookSpecificOutput.permissionDecisionReason
    : '';
};

const faultsOf = async (options: readonly unknown[], isInZed = true): Promise<readonly string[]> => {
  const reason = await reasonOf({ questions: [{ options }] }, { isInZed });

  return reason.split('</example>\n\n', 2).at(1)?.split('\n') ?? [];
};

test('the example that the agent gets passes the check', async () => {
  const reason = await reasonOf({ questions: [{ options: [{ label: 'B' }] }] });
  const example = /<example>\n(?<example>[\s\S]*)\n<\/example>/u.exec(reason)?.groups?.example ?? '';
  const questions: unknown = JSON.parse(example);

  expect(reason).toStartWith('The question has the wrong form, fix it by the example and send it again.\n\n<example>\n[');
  expect(questions).toBeArrayOfSize(1);
  expect(await reasonOf({ questions })).toBe('');
});

test('(Recommended) counts as recommended and an empty preview is no fault', async () => {
  expect(await faultsOf([{ ...GOOD, label: 'A (Recommended)', preview: '  ' }])).toEqual([]);
});

test('the recommended option has to be the first one', async () => {
  expect(await faultsOf([{ ...GOOD, label: 'B' }, GOOD])).toEqual([
    '- Question 1: the first option has to be the recommended one, with „(Doporučeno)“ in its label.',
  ]);
});

test.each([
  ['without Pro and Proti', { ...GOOD, description: 'Rychlé.' }],
  ['without a description', { label: GOOD.label }],
])('a description %s is a fault', async (_name, option) => {
  expect(await faultsOf([option])).toEqual([
    `- Question 1, option „${GOOD.label}“: the description has to have the parts „Pro:“ and „Proti:“.`,
  ]);
});

test('a preview is a fault only in Zed', async () => {
  const option = { ...GOOD, preview: 'x' };

  expect(await faultsOf([option], false)).toEqual([]);
  expect(await faultsOf([option])).toEqual([
    `- Question 1, option „${GOOD.label}“: leave the preview out, Zed does not show it. Put the picture into the description or into your answer.`,
  ]);
});

test('each question and option has its own faults', async () => {
  const reason = await reasonOf({ questions: [{ options: [GOOD] }, { options: [{ label: 'X', description: 'Pro: a.' }] }] });

  expect(reason.split('</example>\n\n', 2).at(1)).toBe(
    '- Question 2: the first option has to be the recommended one, with „(Doporučeno)“ in its label.\n' +
      '- Question 2, option „X“: the description has to have the parts „Pro:“ and „Proti:“.',
  );
});

test.each([
  ['a label that is no text', { questions: [{ options: [{ label: 1 }] }] }],
  ['a question without options', { questions: [{}] }],
  ['an input without questions', {}],
])('%s is refused', async (_name, toolInput) => {
  expect(await reasonOf(toolInput)).toStartWith('The question has the wrong form');
});

test('another tool is not checked', async () => {
  expect(await reasonOf({ questions: [{ options: [{ label: 'B' }] }] }, { tool: 'Bash' })).toBe('');
});
