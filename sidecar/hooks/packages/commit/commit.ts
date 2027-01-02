import * as z from 'zod';
import type { Hook, HookInput, HookOutput } from '@claude-hooks/hook';
import { commandsOf, defineHook, eventHandler, toolInputText } from '@claude-hooks/hook';

interface CommitOptions {
  readonly readText: (path: string) => Promise<string>;
  readonly resolvePath: (cwd: string, file: string) => string;
}

/**
 * The form of a commit message: `scope: subject`, a blank line and a body. The headings of the sections of a plan have the same subject line, they become commits.
 */
export const SUBJECT = /^[a-z0-9][\w./-]*(?:, [a-z0-9][\w./-]*)*: \S(?:[^\n]*[^.\n])?$/u;

/**
 * The hook `PreToolUse` for `Bash`: `git commit` with a message in the wrong form is refused with an example. A command without `git commit` and a commit without a message are not checked.
 *
 * The message is a heredoc, otherwise all `-m` and `--message` joined by a blank line, otherwise the file of `-F`. A file that cannot be read is not checked.
 */
export const createCommitHook = ({ readText, resolvePath }: CommitOptions): Hook => {
  const gitCommit = /^git(?:\s+-[Cc]\s+\S+|\s+-[\w-]+(?:=\S+)?)*\s+commit\b/u;
  const bodyOf = (line: string, tag: string): string | undefined =>
    new RegExp(String.raw`<<-?\s*['"]?${tag}['"]?[^\n]*\n(?<body>[\s\S]*?)\n[ \t]*${tag}(?=\s|$)`, 'u').exec(line)?.groups?.body;
  const messageOption = /(?:^|\s)(?:-[a-zA-Z]*m|--message)(?:=|\s+)(?:"(?<double>(?:\\[\s\S]|[^"\\])*)"|'(?<single>[^']*)')/gu;
  const fileOption = /(?:^|\s)(?:-[a-zA-Z]*F|--file)(?:=|\s+)(?:"(?<double>[^"]*)"|'(?<single>[^']*)'|(?<bare>[^\s;&|)]+))/u;

  const schema = z.string().superRefine((message, issues) => {
    const [subject = '', blank, body = ''] = message.split('\n', 3);

    if (blank !== '' || body.trim() === '' || !SUBJECT.test(subject)) {
      issues.addIssue({
        code: 'custom',
        message:
          'The form is `scope: subject` (the scope in small letters, more scopes divided by `, `, no full stop at the end), a blank line and a body.',
      });
    }
  });

  const inlineMessageOf = (args: string, line: string): string | undefined => {
    const tag = /<<(?<tag>\w+)/u.exec(args)?.groups?.tag;
    const messages = args
      .matchAll(messageOption)
      .map(({ groups }) => (groups?.double ?? groups?.single ?? '').replaceAll(String.raw`\"`, '"'))
      .toArray();

    return (tag === undefined ? undefined : bodyOf(line, tag)) ?? (messages.length === 0 ? undefined : messages.join('\n\n'));
  };

  const messageInFile = async (args: string, cwd: string): Promise<undefined | { readonly path: string; readonly text: string }> => {
    const { bare, double, single } = fileOption.exec(args)?.groups ?? {};
    const file = [double, single, bare].find((value) => value !== undefined);

    if (file === undefined || file === '-') {
      return undefined;
    }

    const path = resolvePath(cwd, file);

    try {
      return { path, text: await readText(path) };
    } catch {
      return undefined;
    }
  };

  const findMessage = async (input: HookInput): Promise<undefined | { readonly path?: string; readonly text: string }> => {
    const line = toolInputText(input, 'command') ?? '';
    const commit = commandsOf(line).find(({ text }) => gitCommit.test(text));

    if (commit === undefined) {
      return undefined;
    }

    const args = commit.text.replace(gitCommit, '');
    const text = inlineMessageOf(args, line);

    return text === undefined ? messageInFile(args, input.cwd ?? '') : { text };
  };

  const check = ({ path, text }: { readonly path?: string; readonly text: string }): HookOutput | undefined =>
    eventHandler({
      value: text,
      schema,
      message: `The commit message${path === undefined ? '' : ` in ${path}`} has the wrong form, fix it by the example.`,
      example: 'git commit -m "docs: the setup of the hooks is described\n\n- asked for by the user"',
    });

  return defineHook({
    PreToolUse: { Bash: {} },
    command: async (input) => {
      const message = await findMessage(input);

      return message && check(message);
    },
  });
};
