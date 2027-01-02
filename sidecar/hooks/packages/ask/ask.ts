import * as z from 'zod';
import type { Hook } from '@claude-hooks/hook';
import { defineHook, eventHandler } from '@claude-hooks/hook';

/**
 * The hook `PreToolUse` for `AskUserQuestion`: a question in the wrong form is refused with an example and the list of its faults.
 *
 * The user reads the questions in Czech, so the marks are Czech: the first option has „(Doporučeno)“ or „(Recommended)“ in its label, and the description of each option has „Pro:“ and „Proti:“. In Zed (`isInZed`) no option may have a `preview`, Zed does not show it.
 */
export const createAskHook = ({ isInZed }: { readonly isInZed: boolean }): Hook => {
  const recommended = /\((?:Doporučeno|Recommended)\)/iu;
  const choiceSchema = z.looseObject({ label: z.string(), description: z.string().default(''), preview: z.string().default('') });

  const questionSchema = z.looseObject({ options: z.array(choiceSchema) });

  const schema = z.looseObject({ questions: z.array(questionSchema) }).superRefine(({ questions }, issues) => {
    const problems = questions.flatMap(({ options }, index) => {
      const name = `Question ${String(index + 1)}`;

      return [
        ...(options.slice(0, 1).every(({ label }) => recommended.test(label))
          ? []
          : [`${name}: the first option has to be the recommended one, with „(Doporučeno)“ in its label.`]),
        ...options.flatMap(({ description, label, preview }) => [
          ...(description.includes('Pro:') && description.includes('Proti:')
            ? []
            : [`${name}, option „${label}“: the description has to have the parts „Pro:“ and „Proti:“.`]),
          ...(isInZed && preview.trim() !== ''
            ? [
                `${name}, option „${label}“: leave the preview out, Zed does not show it. Put the picture into the description or into your answer.`,
              ]
            : []),
        ]),
      ];
    });

    for (const message of problems) {
      issues.addIssue({ code: 'custom', message });
    }
  });

  const example = [
    {
      question: 'Kterou databázi použít pro cache?',
      header: 'Cache',
      multiSelect: false,
      options: [
        { label: 'Redis (Doporučeno)', description: 'Pro: rychlý, projekt ho už má. Proti: další služba v produkci.' },
        { label: 'SQLite', description: 'Pro: žádná služba navíc. Proti: pomalejší při souběžném zápisu.' },
      ],
    },
  ];

  return defineHook({
    PreToolUse: { AskUserQuestion: {} },
    command: (input) =>
      eventHandler({
        value: input.tool_input,
        schema,
        message: 'The question has the wrong form, fix it by the example and send it again.',
        example: JSON.stringify(example, undefined, 2),
      }),
  });
};
