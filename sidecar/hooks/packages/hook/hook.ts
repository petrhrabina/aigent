import type * as z from 'zod';

/**
 * A hook ready for the router and for `settings.json`, `groups` are its groups in the block `hooks`.
 *
 * `run` calls `command`. For an input that the hook does not take (by the event and the matcher) it returns `undefined`.
 */
export interface Hook {
  readonly groups: readonly { readonly event: string; readonly matcher: string; readonly options: CommandHookOptions }[];
  readonly run: (input: HookInput) => Promise<HookOutput | undefined>;
}

/**
 * The payload of a hook from stdin. An event with a tool has `tool_name` and `tool_input`.
 */
export interface HookInput {
  readonly cwd?: string | undefined;
  readonly hook_event_name: string;
  readonly [field: string]: unknown;
  readonly session_id?: string | undefined;
  readonly tool_input?: unknown;
  readonly tool_name?: string | undefined;
}

/**
 * The answer of a hook on stdout: a tool is refused or asked about, or a text goes to the context of the agent.
 */
export type HookOutput =
  | { readonly hookSpecificOutput: { readonly additionalContext: string; readonly hookEventName: string } }
  | {
      readonly hookSpecificOutput: {
        readonly hookEventName: string;
        readonly permissionDecision: 'ask' | 'deny';
        readonly permissionDecisionReason: string;
      };
    };

interface CommandHookOptions {
  readonly async?: boolean;
  readonly statusMessage?: string;
  readonly timeout?: number;
}

type HookDefinition = HookEvents & {
  readonly command: (input: HookInput) => HookOutput | Promise<HookOutput | undefined> | undefined;
};

type HookEvents = {
  readonly [Event in OtherEvent | ToolEvent]?: Event extends ToolEvent
    ? Readonly<Record<string, CommandHookOptions>>
    : CommandHookOptions & { readonly matcher?: string };
};

type OtherEvent =
  | 'Notification'
  | 'PostCompact'
  | 'PreCompact'
  | 'SessionEnd'
  | 'SessionStart'
  | 'Stop'
  | 'SubagentStart'
  | 'SubagentStop'
  | 'UserPromptSubmit';

type ToolEvent = 'PermissionDenied' | 'PermissionRequest' | 'PostToolUse' | 'PostToolUseFailure' | 'PreToolUse';

const recordOf = (value: unknown): Readonly<Record<string, unknown>> | undefined =>
  typeof value === 'object' && Boolean(value) && !Array.isArray(value) ? { ...value } : undefined;

/**
 * Reads the payload of a hook from the text of stdin. It runs on every start, so it checks the few fields without zod.
 *
 * @throws {Error} The text is not a JSON object with `hook_event_name`.
 */
export const parseInput = (raw: string): HookInput => {
  class HookInputError extends Error {
    public override readonly name = 'HookInputError';
  }

  const parse = (): unknown => {
    try {
      return JSON.parse(raw);
    } catch (error) {
      throw new HookInputError(`stdin is not JSON: ${error instanceof Error ? error.message : String(error)}`, { cause: error });
    }
  };

  const data = recordOf(parse());

  if (data === undefined) {
    throw new HookInputError('stdin is not a JSON object.');
  }

  const textOf = (field: string): string | undefined => {
    const value = data[field];

    if (value === undefined || typeof value === 'string') {
      return value;
    }

    throw new HookInputError(`${field} in stdin is not a text.`);
  };

  const { hook_event_name: event } = data;

  if (typeof event !== 'string' || event === '') {
    throw new HookInputError('stdin has no hook_event_name.');
  }

  return { ...data, hook_event_name: event, session_id: textOf('session_id'), cwd: textOf('cwd'), tool_name: textOf('tool_name') };
};

/**
 * A text field of `tool_input` without zod, for a cheap first filter in `command`.
 */
export const toolInputText = (input: HookInput, field: string): string | undefined => {
  const value = recordOf(input.tool_input)?.[field];

  return typeof value === 'string' ? value : undefined;
};

/**
 * Adds a text to the context of the agent.
 */
export const context = (event: string, text: string): HookOutput => ({
  hookSpecificOutput: { hookEventName: event, additionalContext: text },
});

/**
 * Refuses the tool before it runs, the agent reads the reason.
 */
export const deny = (reason: string): HookOutput => ({
  hookSpecificOutput: { hookEventName: 'PreToolUse', permissionDecision: 'deny', permissionDecisionReason: reason },
});

/**
 * Has the user confirm the tool before it runs, the user reads the reason.
 */
export const ask = (reason: string): HookOutput => ({
  hookSpecificOutput: { hookEventName: 'PreToolUse', permissionDecision: 'ask', permissionDecisionReason: reason },
});

/**
 * Checks a value by a zod schema. When it fails, it refuses the tool with the message, the example and the list of faults.
 *
 * The example is a right input as the agent has to write it. A test of the hook checks that it passes the schema.
 */
export const eventHandler = ({
  example,
  message,
  schema,
  value,
}: {
  readonly example: string;
  readonly message: string;
  readonly schema: z.ZodType;
  readonly value: unknown;
}): HookOutput | undefined => {
  const parsed = schema.safeParse(value);

  if (parsed.success) {
    return undefined;
  }

  const errors = parsed.error.issues.map((issue) => `- ${issue.message}`).join('\n');

  return deny([message, `<example>\n${example}\n</example>`, errors].join('\n\n'));
};

/**
 * Runs a program and waits for it. `out` and `err` are all that it wrote, with `isShown` it writes straight to the terminal and both are empty.
 */
export type Exec = (
  argv: readonly string[],
  options: { readonly cwd: string; readonly env?: Readonly<Record<string, string>>; readonly isShown?: boolean },
) => Promise<{ readonly code: number; readonly err: string; readonly out: string }>;

/**
 * A command of a line of Bash: `text` starts at the program, `isAsClaude` says that `as-claude.sh` runs it.
 */
export interface ShellCommand {
  readonly isAsClaude: boolean;
  readonly text: string;
}

/**
 * Divides a line of Bash into its commands, so that a hook can tell which programs it runs.
 *
 * The bodies of heredocs are left out, only `<<TAG` stays: they are data, and a line of one may look like a command. What is in quotes stays whole, so a message with `;` or a new line is not taken for more commands. Variables set before a command and the wrapper `as-claude.sh` are cut off.
 *
 * It is no parser of the shell: a command built from a variable, by `eval` or inside a quoted `$(…)` is not seen.
 */
export const commandsOf = (line: string): readonly ShellCommand[] => {
  const heredoc = /<<-?\s*(?<quote>['"]?)(?<tag>\w+)\k<quote>(?:[^\w\n][^\n]*)?\n[\s\S]*?\n[ \t]*\k<tag>(?=\s|$)/gu;
  const piece = /"(?:\\[\s\S]|[^"\\])*"?|'[^']*'?|\\[\s\S]?|\$\(|[;\n|&()`$]|[^"'\\;\n|&()`$]+/gu;
  const separator = /^(?:\$\(|[;\n|&()`])$/u;
  const variables = /^(?:\w+=(?:"[^"]*"|'[^']*'|[^\s"']*)\s+)+/u;
  const wrapper = /^(?:sh|bash)\s+\S*as-claude\.sh\s+/u;
  const parts = [''];

  const pieces = line.replaceAll(heredoc, '<<$<tag>').match(piece) ?? [];

  for (const text of pieces) {
    parts.push(separator.test(text) ? '' : `${parts.pop() ?? ''}${text}`);
  }

  return parts
    .map((part) => part.trim().replace(variables, ''))
    .filter((part) => part !== '')
    .map((part) => ({ isAsClaude: wrapper.test(part), text: part.replace(wrapper, '').replace(variables, '') }));
};

/**
 * A hook from a declaration. The router chooses by the event and the matcher, the input is checked by a schema only in `command`, by `eventHandler`.
 *
 * The events are at the root: for an event with a tool the names of the tools (a regex as in the settings), otherwise an optional `matcher`, both with the options of the group in the settings.
 *
 * - `command`: the answer of the hook, `undefined` when it does not react to the input.
 *
 * @example
 * export const planHook = defineHook({
 *   PreToolUse: { ExitPlanMode: {} },
 *   command: (input) => eventHandler({ value: input.tool_input, schema, message, example }),
 * });
 */
export const defineHook = (definition: HookDefinition): Hook => {
  const {
    command,
    PermissionDenied: permissionDenied = {},
    PermissionRequest: permissionRequest = {},
    PostToolUse: postToolUse = {},
    PostToolUseFailure: postToolUseFailure = {},
    PreToolUse: preToolUse = {},
    ...others
  } = definition;

  const matcherFields: Readonly<Record<string, string>> = {
    SubagentStart: 'agent_type',
    SubagentStop: 'agent_type',
    SessionStart: 'source',
    SessionEnd: 'reason',
    PreCompact: 'trigger',
    PostCompact: 'trigger',
    Notification: 'notification_type',
  };

  const tools = {
    PreToolUse: preToolUse,
    PostToolUse: postToolUse,
    PostToolUseFailure: postToolUseFailure,
    PermissionRequest: permissionRequest,
    PermissionDenied: permissionDenied,
  };
  const toolGroups = Object.entries(tools).flatMap(([event, matchers]) =>
    Object.entries(matchers).map(([matcher, options]) => ({ event, matcher, options })),
  );
  const otherGroups = Object.entries(others).map(([event, { matcher = '*', ...options }]) => ({ event, matcher, options }));
  const groups: Hook['groups'] = [...toolGroups, ...otherGroups];

  const isMatch = (matcher: string, input: HookInput): boolean => {
    const target = input[matcherFields[input.hook_event_name] ?? 'tool_name'];

    return matcher === '' || matcher === '*' || (typeof target === 'string' && new RegExp(`^(?:${matcher})$`, 'u').test(target));
  };

  const isAccepted = (input: HookInput): boolean =>
    groups.some(({ event, matcher }) => event === input.hook_event_name && isMatch(matcher, input));

  return { groups, run: async (input) => (isAccepted(input) ? command(input) : undefined) };
};
