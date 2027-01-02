import type { Hook, HookOutput, ShellCommand } from '@claude-hooks/hook';
import { ask, commandsOf, defineHook, deny, toolInputText } from '@claude-hooks/hook';

interface Call {
  readonly isAsClaude: boolean;
  readonly line: string;
  readonly verbs: string;
}

interface Rule {
  readonly answer: (reason: string) => HookOutput;
  readonly isBroken: (call: Call) => boolean;
  readonly reason: string;
}

const AS_CLAUDE = 'sh .githooks/scripts/as-claude.sh';

const isApiWrite = ({ line, verbs }: Call): boolean =>
  verbs.startsWith('gh api') && /\s(?:-[fF]|--field|--raw-field|--input|(?:-X|--method)[=\s]\s*(?!GET\b)\S+)(?=[=\s]|$)/u.test(line);

const RULES: readonly Rule[] = [
  {
    answer: deny,
    reason: 'Never skip or move the git hooks. Repair what they report.',
    isBroken: ({ line, verbs }) =>
      verbs.startsWith('git') &&
      (/core\.hooksPath|\s--no-verify(?:\s|$)/iu.test(line) || (verbs.startsWith('git commit') && /\s-[a-zA-Z]*n/u.test(line))),
  },
  {
    answer: deny,
    reason: 'A worktree is made by `task draft` from a plan, or by the tool EnterWorktree.',
    isBroken: ({ verbs }) => verbs === 'git worktree add',
  },
  {
    answer: deny,
    reason: 'A pull request is opened and merged by `task push`.',
    isBroken: ({ verbs }) => verbs === 'gh pr create' || verbs === 'gh pr merge',
  },
  {
    answer: deny,
    reason: 'Only the user starts a workflow on GitHub.',
    isBroken: ({ verbs }) => verbs === 'gh workflow run',
  },
  {
    answer: deny,
    reason: `Agents commit and push as aigent-claude[bot]: ${AS_CLAUDE} git …`,
    isBroken: ({ isAsClaude, verbs }) => !isAsClaude && /^git (?:am|cherry-pick|commit|merge|push|rebase|revert)(?:\s|$)/u.test(verbs),
  },
  {
    answer: deny,
    reason: `Agents write to GitHub as aigent-claude[bot]: ${AS_CLAUDE} gh …`,
    isBroken: (call) =>
      !call.isAsClaude &&
      (isApiWrite(call) ||
        /^gh (?!(?:api|help|search|status)\b|[a-z-]+ (?:cancel|checks|diff|download|list|rerun|status|view|watch)\b)/u.test(call.verbs)),
  },
  {
    answer: ask,
    reason: 'This writes to GitHub by its API, which can change anything there.',
    isBroken: isApiWrite,
  },
];

/**
 * The hook `PreToolUse` for `Bash`: refuses the commands of git and gh that would go around the way to `main`, and those that would write under the name of the user.
 *
 * The first broken rule of the table answers, a refusal before a question. The git hooks guard the same way for commands that this one does not see. What is in quotes is a text for the program, such as a commit message, so it is no option.
 */
export const guardHook: Hook = defineHook({
  PreToolUse: { Bash: {} },
  command: (input) => {
    const callOf = ({ isAsClaude, text }: ShellCommand): Call => {
      const line = text.replaceAll(/"(?:\\[\s\S]|[^"\\])*"|'[^']*'/gu, '""');
      const verbs = line
        .split(/\s+/u)
        .filter((word, index, words) => !word.startsWith('-') && !/^(?:-[CcR]|--repo)$/u.test(words[index - 1] ?? ''))
        .slice(0, 3)
        .join(' ');

      return { isAsClaude, line, verbs };
    };

    const calls = commandsOf(toolInputText(input, 'command') ?? '').map((command) => callOf(command));
    const broken = RULES.find(({ isBroken }) => calls.some((call) => isBroken(call)));

    return broken?.answer(broken.reason);
  },
});
