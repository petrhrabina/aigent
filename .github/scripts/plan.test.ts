import { expect, test } from 'bun:test';
import { issuesOf, report } from './plan.ts';

const VALID = `# Config ze souborů

## 1. Číst konfiguraci ze souborů

Cíl: Aplikace čte konfiguraci jen ze souborů.

- Loader vrací hodnotu ze souboru.
- Tabulka config je smazaná.

## 2. Ověřit změnu

Cíl: Testy procházejí.

1. Spusť \`task test\`.
`;

test.each([
  ['platný plán', VALID],
  ['CRLF', VALID.replaceAll('\n', '\r\n')],
  ['text pod názvem plánu', VALID.replace('ze souborů\n', 'ze souborů\n\nKontext.\n')],
  ['nadpis H3 v úkolu', VALID.replace('- Loader', '- a\n\n### Detail\n\n- Loader')],
  ['checkbox, `*`, `+` a `1)` jsou položky seznamu', VALID.replace('- Loader', '- [ ] a\n* b\n+ c\n1) d\n- Loader')],
  ['code block v položce', VALID.replace('- Loader', '- a\n  ```ts\n\n## 7. Ne\n  ```\n- Loader')],
  ['code block mezi úkoly', VALID.replace('\n## 2.', '\n~~~\n## 9. Ne\n~~~\n\n## 2.')],
  ['pokračování pod prázdnou odrážkou', VALID.replace('- Loader vrací', '-\n  Loader vrací')],
])('projde: %s', (_name, plan) => {
  expect(issuesOf(plan)).toEqual([]);
});

test('šablona, kterou autor dostane, kontrolou projde', () => {
  const template = /```md\n(?<template>[\s\S]*)\n```/u.exec(report(['x']))?.groups?.template ?? '';

  expect(issuesOf(template)).toEqual([]);
});

test.each([
  ['prázdný plán', '', ['1: Chybí nadpis `# Název plánu`.', '1: Chybí úkol `## 1. Název úkolu`.']],
  ['text před nadpisem plánu', `Úvod.\n\n${VALID}`, ['1: Plán musí začínat nadpisem `# Název plánu`.']],
  ['nadpis plánu bez textu', VALID.replace('# Config ze souborů', '#'), ['1: Nadpis `#` nemá text.']],
  ['úkol bez čísla', VALID.replace('## 1. Číst', '## Číst'), ['3: Nadpis úkolu musí mít tvar `## N. Název úkolu`.']],
  ['přeskočené číslo', VALID.replace('## 2. Ověřit', '## 3. Ověřit'), ['10: Úkol má číslo 3, čeká se 2.']],
  ['odstavec místo cíle', VALID.replace('Cíl: Aplikace', 'Aplikace'), ['3: Pod nadpisem úkolu chybí `Cíl: …`.']],
  ['oddělovač před cílem', VALID.replace('Cíl: Aplikace', '---\n\nCíl: Aplikace'), ['3: Pod nadpisem úkolu chybí `Cíl: …`.']],
  ['cíl bez textu', VALID.replace('Cíl: Testy procházejí.', 'Cíl:'), ['12: `Cíl:` nemá text.']],
  ['úkol bez seznamu', VALID.replace('1. Spusť `task test`.\n', ''), ['10: Úkol nemá seznam kritérií.']],
  ['prázdná odrážka', VALID.replace('- Tabulka config je smazaná.', '-'), ['8: Položka kritérií je prázdná.']],
  ['prázdný checkbox', VALID.replace('- Tabulka config je smazaná.', '- [ ]'), ['8: Položka kritérií je prázdná.']],
  ['úkol jen v code blocku', '# Plán\n\n```md\n## 1. Úkol\n```\n', ['6: Chybí úkol `## 1. Název úkolu`.']],
])('zamítne: %s', (_name, plan, issues) => {
  expect(issuesOf(plan)).toEqual(issues.map((issue) => `Řádek ${issue}`));
});
