/**
 * Stand-ins for tests: `Host` plays the application and `StandInClaude` plays Claude Code. This file run directly is the program that the SDK starts instead of `claude`, so nothing is paid for.
 *
 * @module SidecarTesting
 */

import { randomUUID } from 'node:crypto';
import { existsSync, readFileSync, writeFileSync } from 'node:fs';
import path from 'node:path';
import { PassThrough } from 'node:stream';
import { z } from 'zod';
import { readLines } from '#rpc';
import { runSidecar } from '#server';

type Fields = Readonly<Record<string, unknown>>;

const fieldsSchema = z.record(z.string(), z.unknown());

const messageSchema = z.object({
  id: z.unknown().optional(),
  method: z.string().optional(),
  params: fieldsSchema.default({}),
  result: z.unknown().optional(),
  error: z.object({ code: z.number(), message: z.string() }).optional(),
});

const textSchema = z.object({ text: z.string() });

const textsSchema = z.array(textSchema).transform((blocks) => blocks.map(({ text }) => text).join(''));

const controlSchema = z.looseObject({ subtype: z.string(), cancel_queued: z.boolean().optional(), message_uuid: z.string().optional(), mode: z.string().optional(), model: z.string().default('default') });

const resultSchema = z.looseObject({ result: z.string().default(''), session_id: z.string(), total_cost_usd: z.number() });

/**
 * What the sidecar wrote: an answer, a request or a notification.
 */
export type Message = Readonly<z.output<typeof messageSchema>>;

interface Queued {
  readonly id: string | undefined;
  readonly priority: string | undefined;
  readonly text: string;
}

interface StandInParts {
  readonly environment: Readonly<Record<string, string | undefined>>;
  readonly exit: (code: number) => void;
  readonly flags: readonly string[];
  readonly write: (line: string) => void;
}

/**
 * Plays the application: writes lines to the sidecar and reads what it writes. The options are the default ones for `open`, without them Claude is played by `StandInClaude`.
 *
 * With `AGENT_SIDECAR` in the environment it speaks to that program, so the same tests check the compiled sidecar.
 *
 * Every `wait…` finds also a message that is already there. `index` skips the earlier ones that match too.
 */
export class Host implements AsyncDisposable {
  static readonly #messageSchema = z.object({ session: z.string(), message: z.looseObject({ type: z.string() }) });

  static readonly #answerSchema = z.object({ content: textsSchema });

  public readonly received: Message[] = [];

  readonly #ended: Promise<void>;

  readonly #input: { readonly end: () => unknown; readonly write: (text: string) => unknown };

  #lastId = 0;

  readonly #looks = new Set<() => void>();

  readonly #options: Fields;

  public constructor(options?: Fields) {
    this.#options = options ?? { pathToClaudeCodeExecutable: import.meta.filename, settingSources: [] };

    const { AGENT_SIDECAR: program } = process.env;

    if (program === undefined) {
      const input = new PassThrough();

      this.#input = input;
      this.#ended = runSidecar(readLines(input), (line) => {
        this.#receive(line);
      });
    } else {
      const { stdin, stdout } = Bun.spawn([program], { env: process.env, stdin: 'pipe', stdout: 'pipe', stderr: 'inherit' });

      this.#input = stdin;
      this.#ended = this.#readAll(stdout);
    }
  }

  public async [Symbol.asyncDispose](): Promise<void> {
    this.#input.end();
    await this.#ended;
  }

  public answer({ id }: Message, result: unknown): void {
    this.write(JSON.stringify({ jsonrpc: '2.0', id, result }));
  }

  public async open({ options = {}, ...fields }: Fields & { readonly options?: Fields } = {}): Promise<Message> {
    return this.request('session/open', { session: 'a', options: { ...this.#options, ...options }, ...fields });
  }

  public async request(method: string, params: unknown): Promise<Message> {
    this.#lastId += 1;

    const id = this.#lastId;

    this.write(JSON.stringify({ jsonrpc: '2.0', id, method, params }));

    return this.wait((message) => message.id === id && message.method === undefined);
  }

  public async send(content: unknown, session = 'a'): Promise<Message> {
    return this.request('session/send', { session, content });
  }

  public async wait(isWanted: (message: Message) => boolean, index = 0): Promise<Message> {
    const { promise, resolve } = Promise.withResolvers<Message>();

    const look = (): void => {
      const found = this.received.filter((message) => isWanted(message))[index];

      if (found === undefined) {
        return;
      }

      this.#looks.delete(look);
      resolve(found);
    };

    this.#looks.add(look);
    look();

    return promise;
  }

  public async waitMessage(type: string, session = 'a', index = 0): Promise<Fields> {
    const { params } = await this.wait((candidate) => {
      const { data } = Host.#messageSchema.safeParse(candidate.params);

      return candidate.method === 'session/message' && data?.session === session && data.message.type === type;
    }, index);

    return Host.#messageSchema.parse(params).message;
  }

  public async waitMethod(method: string, index = 0): Promise<Message> {
    return this.wait((message) => message.method === method, index);
  }

  public async waitResult(session = 'a', index = 0): Promise<z.output<typeof resultSchema>> {
    return resultSchema.parse(await this.waitMessage('result', session, index));
  }

  public async waitText(session = 'a', index = 0): Promise<string> {
    const { message } = await this.waitMessage('assistant', session, index);

    return Host.#answerSchema.parse(message).content;
  }

  public write(text: string): void {
    this.#input.write(`${text}\n`);
  }

  async #readAll(chunks: AsyncIterable<Uint8Array>): Promise<void> {
    for await (const line of readLines(chunks)) {
      this.#receive(line);
    }
  }

  #receive(line: string): void {
    this.received.push(messageSchema.parse(JSON.parse(line)));

    for (const look of this.#looks) {
      look();
    }
  }
}

/**
 * Speaks to the SDK like Claude Code. The first word of a message says what it does:
 *
 * - `echo TEXT` answers with the text
 * - `run COMMAND` asks for permission to use Bash and answers with the decision
 * - `use NAME JSON` calls a tool of Claude Code with a permission and answers with its output. `Edit` and `Write` of an absolute path really change the file
 * - `ask [JSON…]` asks for permissions, all of them at once, and answers with the decisions as they came
 * - `write TEXT` answers with the text in pieces and works until it is interrupted
 * - `tools` answers with the tools of the host
 * - `tool NAME JSON` calls a tool of the host and answers with its output
 * - `json JSON` ends with the value as the structured output. Only its first line is read, an application may add what it wants below
 * - `raw JSON` sends any message of the SDK
 * - `control` answers with the last request to control the session, but for a question about the context
 * - `flag NAME`, `env NAME`, `pid` and `priority` answer with what the program got
 * - `form` lets an MCP server ask the user and answers with what the user filled in
 * - `hold` works until it is interrupted
 * - `when PATH JSON` answers with `waiting` and sends the messages, an array, outside of a turn once there is a file at the path
 * - `crash` ends the program
 *
 * A message with the priority `now` ends the turn that runs, which does not fail by it. One with `next` goes into the turn after the next output of a tool of `run` or `use`, otherwise it has a turn of its own; either way `command_lifecycle` says when it begins and when it was taken back. `STAND_IN_ABOUT` in the environment is JSON of what it says about itself, and the model `refused` cannot be chosen.
 *
 * It escapes U+2028 and U+2029, because the SDK reads lines with `node:readline`, which would break them there.
 */
export class StandInClaude {
  static readonly #responseSchema = z.object({ request_id: z.string(), response: fieldsSchema.optional(), error: z.string().optional() });

  static readonly #contentSchema = z.object({ role: z.literal('user'), content: z.union([z.string(), textsSchema]) });

  static readonly #lineSchema = z.discriminatedUnion('type', [
    z.object({ type: z.literal('control_request'), request_id: z.string(), request: controlSchema }),
    z.object({ type: z.literal('control_response'), response: StandInClaude.#responseSchema }),
    z.object({ type: z.literal('user'), message: StandInClaude.#contentSchema, priority: z.string().optional(), uuid: z.string().optional() }),
  ]);

  static readonly #commandSchema = z.object({ command: z.string() });

  static readonly #decisionSchema = z.object({ behavior: z.string(), message: z.string().optional(), updatedInput: StandInClaude.#commandSchema.optional() });

  static readonly #editSchema = z.object({ file_path: z.string(), content: z.string().default(''), old_string: z.string().default(''), new_string: z.string().default('') });

  static readonly #permissionSchema = z.object({ behavior: z.string(), message: z.string().optional() });

  static readonly #askedSchema = z.array(z.looseObject({ tool_name: z.string() }));

  static readonly #allowedSchema = z.object({ behavior: z.literal('allow'), updatedPermissions: z.array(z.looseObject({ mode: z.string().optional() })).default([]) });

  static readonly #modelsSchema = z.object({ models: z.array(z.looseObject({ value: z.string() })) });

  static readonly #errorSchema = z.object({ message: z.string() });

  static readonly #answerSchema = z.object({ result: fieldsSchema.optional(), error: StandInClaude.#errorSchema.optional() });

  static readonly #replySchema = z.object({ mcp_response: StandInClaude.#answerSchema });

  static readonly #outputSchema = z.object({ content: textsSchema, isError: z.boolean().default(false) });

  #control: Fields = {};

  #interruption = Promise.withResolvers<undefined>();

  #isCut = false;

  #model: string;

  readonly #parts: StandInParts;

  /**
   * What has not begun yet.
   */
  #queued: readonly Queued[] = [];

  readonly #session: string;

  /**
   * The messages that the turn has answered so far.
   */
  #taken: readonly string[] = [];

  #turns: Promise<unknown> = Promise.resolve();

  readonly #waiting = new Map<string, (answer: Fields) => void>();

  readonly #commands: Readonly<Record<string, (value: string, priority?: string) => Fields | Promise<Fields>>> = {
    ask: async (value) => {
      const requests = StandInClaude.#askedSchema.parse(JSON.parse(value));
      const decisions = await Promise.all(requests.map(async (request) => this.#ask({ subtype: 'can_use_tool', tool_use_id: randomUUID(), permission_suggestions: [], ...request })));

      for (const [index, { tool_name: name }] of requests.entries()) {
        this.#follow(name, decisions[index]);
      }

      return this.#say(JSON.stringify(decisions));
    },
    control: () => this.#say(JSON.stringify(this.#control)),
    crash: () => {
      this.#parts.exit(3);

      return {};
    },
    echo: (value) => this.#say(value),
    env: (value) => this.#say(String(this.#parts.environment[value])),
    flag: (value) => this.#say(String(this.#flag(value))),
    form: async () => {
      const answer = await this.#ask({ subtype: 'elicitation', mcp_server_name: 'docs', message: 'Who are you?', requested_schema: { type: 'object', properties: { name: { type: 'string' } } } });

      return this.#say(JSON.stringify(answer));
    },
    hold: async () => {
      this.#say('holding');
      await this.#interruption.promise;

      throw new Error('interrupted');
    },
    json: (value) => ({ structured_output: JSON.parse(value.split('\n', 1).join('')) }),
    pid: () => this.#say(String(process.pid)),
    priority: (_value, priority) => this.#say(String(priority)),
    raw: (value) => {
      this.#emit(fieldsSchema.parse(JSON.parse(value)));

      return {};
    },
    run: async (command) => {
      const decision = await this.#ask({ subtype: 'can_use_tool', tool_name: 'Bash', input: { command }, tool_use_id: randomUUID(), permission_suggestions: [] });
      const { behavior, message, updatedInput } = StandInClaude.#decisionSchema.parse(decision);

      this.#takeIn();

      return this.#say(behavior === 'allow' ? `ran ${String(updatedInput?.command)}` : `denied: ${String(message)}`);
    },
    tool: async (value) => {
      const { input: parameters, name } = this.#parseCall(value);
      const { content, isError } = StandInClaude.#outputSchema.parse(await this.#callHost('tools/call', { name, arguments: parameters }));

      return this.#say(`${content}${isError ? ' (error)' : ''}`);
    },
    tools: async () => {
      const list = await this.#callHost('tools/list', {});

      return this.#say(JSON.stringify(list));
    },
    use: async (value) => {
      const { input, name } = this.#parseCall(value);
      const id = randomUUID();

      this.#emit({ type: 'assistant', message: { role: 'assistant', model: this.#model, content: [{ type: 'tool_use', id, name, input }] }, parent_tool_use_id: null });

      const decision = await this.#ask({ subtype: 'can_use_tool', tool_name: name, input, tool_use_id: id, permission_suggestions: [] });
      const { behavior, message } = StandInClaude.#permissionSchema.parse(decision);
      const isAllowed = behavior === 'allow';
      const text = isAllowed ? 'used' : String(message);
      const change = isAllowed ? StandInClaude.#change(name, input) : undefined;

      this.#emit({ type: 'user', message: { role: 'user', content: [{ type: 'tool_result', tool_use_id: id, content: text, is_error: !isAllowed }] }, parent_tool_use_id: null, ...(change !== undefined && { tool_use_result: change }) });
      this.#takeIn();

      return this.#say(`${name}: ${text}`);
    },
    when: (value) => {
      const [file = '', ...messages] = value.split(' ');

      void this.#sendOnce(file, z.array(fieldsSchema).parse(JSON.parse(messages.join(' '))));

      return this.#say('waiting');
    },
    write: async (text) => {
      const event = (fields: Fields): void => {
        this.#emit({ type: 'stream_event', event: fields, parent_tool_use_id: null });
      };

      event({ type: 'message_start', message: { id: randomUUID() } });

      for (const word of text.split(/(?= )/u)) {
        event({ type: 'content_block_delta', index: 0, delta: { type: 'text_delta', text: word } });
      }

      return this.#interruption.promise.then(() => {
        throw new Error('interrupted');
      });
    },
  };

  /**
   * Changes a file and says so as Claude Code does.
   */
  static #change(tool: string, input: Fields): Fields | undefined {
    const { data } = StandInClaude.#editSchema.safeParse(input);

    if (data === undefined || !path.isAbsolute(data.file_path) || !['Edit', 'Write'].includes(tool)) {
      return undefined;
    }

    const { content, file_path: filePath, new_string: newString, old_string: oldString } = data;
    const originalFile = existsSync(filePath) ? readFileSync(filePath, 'utf8') : null;
    const isEdit = tool === 'Edit';

    writeFileSync(filePath, isEdit ? (originalFile ?? '').replace(oldString, () => newString) : content);

    return { filePath, originalFile, structuredPatch: [], ...(isEdit ? { oldString, newString, replaceAll: false } : { type: originalFile === null ? 'create' : 'update', content }) };
  }

  public constructor(parts: StandInParts) {
    this.#parts = parts;
    this.#model = this.#flag('model') ?? 'default';
    this.#session = this.#flag('resume') ?? this.#flag('session-id') ?? randomUUID();
  }

  public receive(line: string): void {
    const { data } = StandInClaude.#lineSchema.safeParse(JSON.parse(line));

    switch (data?.type) {
      case 'control_request': {
        const { request, request_id: id } = data;

        // The application asks for the context by itself after each answer, whenever it gets to it.
        if (request.subtype !== 'get_context_usage') {
          this.#control = request;
        }

        if (request.subtype === 'set_model' && request.model === 'refused') {
          this.#write({ type: 'control_response', response: { subtype: 'error', request_id: id, error: 'The model is not known' } });
          break;
        }

        this.#write({ type: 'control_response', response: { subtype: 'success', request_id: id, response: this.#obey(request) } });
        break;
      }

      case 'control_response': {
        const { error, request_id: id, response = { behavior: 'error', message: error } } = data.response;

        this.#waiting.get(id)?.(response);
        break;
      }

      case 'user': {
        const { message, priority, uuid } = data;

        if (priority === 'now') {
          this.#isCut = true;
          this.#interruption.resolve(undefined);
        }

        const queued = { id: uuid, priority, text: message.content };

        this.#queued = [...this.#queued, queued];
        this.#turns = this.#turns.then(async () => this.#play(queued));
        break;
      }

      default: {
        break;
      }
    }
  }

  async #ask(request: Fields): Promise<Fields> {
    const id = randomUUID();
    const { promise, resolve } = Promise.withResolvers<Fields>();

    this.#waiting.set(id, resolve);
    this.#write({ type: 'control_request', request_id: id, request });

    const answer = await Promise.race([promise, this.#interruption.promise]);

    if (answer === undefined) {
      this.#write({ type: 'control_cancel_request', request_id: id });

      throw new Error('interrupted');
    }

    return answer;
  }

  async #callHost(method: string, params: Fields): Promise<Fields> {
    const reply = await this.#ask({ subtype: 'mcp_message', server_name: 'host', message: { jsonrpc: '2.0', id: 1, method, params } });
    const { mcp_response: response } = StandInClaude.#replySchema.parse(reply);

    return response.result ?? { content: [{ text: String(response.error?.message) }], isError: true };
  }

  #begin(queued: Queued): void {
    this.#queued = this.#queued.filter((other) => other !== queued);

    if (queued.priority === 'next') {
      this.#tellFate(queued, 'started');
    }
  }

  #changeMode(mode: string): void {
    this.#emit({ type: 'system', subtype: 'status', status: null, permissionMode: mode });
  }

  #flag(name: string): string | undefined {
    const { flags } = this.#parts;
    const index = flags.findIndex((flag) => flag === `--${name}` || flag.startsWith(`--${name}=`));
    const flag = flags[index];

    if (flag === undefined) {
      return undefined;
    }

    return flag.includes('=') ? flag.slice(name.length + 3) : flags[index + 1];
  }

  /**
   * An allowed plan ends the mode of plans, and an answer for good can bring another mode.
   */
  #follow(tool: string, decision: Fields | undefined): void {
    const { data: allowed } = StandInClaude.#allowedSchema.safeParse(decision);

    if (allowed === undefined) {
      return;
    }

    const modes = allowed.updatedPermissions.map(({ mode }) => mode);

    for (const mode of [...(tool === 'ExitPlanMode' ? ['default'] : []), ...modes]) {
      if (mode !== undefined) {
        this.#changeMode(mode);
      }
    }
  }

  #introduce(): Fields {
    const about = { commands: [], agents: [], models: [{ value: 'fake' }], account: {}, ...fieldsSchema.parse(JSON.parse(this.#parts.environment.STAND_IN_ABOUT ?? '{}')) };
    const { models } = StandInClaude.#modelsSchema.parse(about);
    const own = this.#flag('model');

    // Claude Code takes any name and adds it to the list.
    return own === undefined || models.some(({ value }) => value === own) ? about : { ...about, models: [...models, { value: own, displayName: own, description: 'Custom model', resolvedModel: own }] };
  }

  #obey({ cancel_queued: isForAll, message_uuid: message, mode = 'default', model, subtype }: z.output<typeof controlSchema>): Fields {
    switch (subtype) {
      case 'cancel_async_message': {
        return { cancelled: this.#takeBack(({ id }) => id === message).length > 0 };
      }

      case 'get_context_usage': {
        return { categories: [{ name: 'Messages', tokens: 50, color: 'blue', kind: 'used' }], totalTokens: 50, maxTokens: 200, rawMaxTokens: 200, percentage: 25, model: this.#model };
      }

      case 'get_task_output': {
        return { output: 'line', total_bytes: 9000, truncated: true };
      }

      case 'get_usage': {
        return { rate_limits: { five_hour: { utilization: 12.5, resets_at: '2026-01-02T03:00:00Z' }, seven_day: null, model_scoped: [{ display_name: 'Opus', utilization: 40, resets_at: null }] } };
      }

      case 'initialize': {
        return this.#introduce();
      }

      case 'interrupt': {
        this.#interruption.resolve(undefined);

        return isForAll === true ? { still_queued: [], cancelled: this.#takeBack(() => true) } : { still_queued: this.#queued.map(({ id }) => id) };
      }

      case 'mcp_status': {
        return { mcpServers: [{ name: 'docs', status: 'failed', error: 'refused' }] };
      }

      case 'rewind_files': {
        return { canRewind: true, filesChanged: ['a.txt'], insertions: 1, deletions: 2 };
      }

      case 'set_model': {
        this.#model = model;

        return {};
      }

      case 'set_permission_mode': {
        this.#changeMode(mode);

        return {};
      }

      default: {
        return {};
      }
    }
  }

  #emit(message: Fields): void {
    this.#write({ ...message, uuid: randomUUID(), session_id: this.#session });
  }

  async #play(queued: Queued): Promise<void> {
    // It was taken back, or an earlier turn has taken it in.
    if (!this.#queued.includes(queued)) {
      return;
    }

    const { id, priority, text } = queued;
    const [word = '', ...rest] = text.split(' ');
    const result = (): Fields => ({ type: 'result', num_turns: 1, duration_ms: 1, duration_api_ms: 1, total_cost_usd: 0.01, usage: {}, modelUsage: {}, permission_denials: [], ...(id !== undefined && { user_message_uuid: id, user_message_uuids: [id, ...this.#taken] }) });

    this.#taken = [];
    this.#begin(queued);

    this.#interruption = Promise.withResolvers();
    this.#isCut = false;

    try {
      const fields = await this.#commands[word]?.(rest.join(' '), priority);

      this.#emit({ ...result(), subtype: 'success', is_error: false, ...fields });
    } catch (error) {
      if (this.#isCut) {
        this.#emit({ ...result(), subtype: 'success', is_error: false, result: '' });

        return;
      }

      this.#emit({ ...result(), subtype: 'error_during_execution', is_error: true, errors: [String(error)], ...(String(error).endsWith('interrupted') && { terminal_reason: 'aborted_streaming' }) });
    }
  }

  #parseCall(value: string): { readonly input: Fields; readonly name: string } {
    const [name = '', ...input] = value.split(' ');

    return { input: fieldsSchema.parse(JSON.parse(input.join(' '))), name };
  }

  #say(text: string): Fields {
    this.#emit({ type: 'assistant', message: { role: 'assistant', model: this.#model, content: [{ type: 'text', text }] }, parent_tool_use_id: null });

    return { result: text };
  }

  async #sendOnce(file: string, messages: readonly Fields[]): Promise<void> {
    while (!existsSync(file)) {
      await Bun.sleep(5);
    }

    for (const message of messages) {
      this.#emit(message);
    }
  }

  #takeBack(isMeant: (queued: Queued) => boolean): readonly string[] {
    const taken = this.#queued.filter((queued) => isMeant(queued));

    this.#queued = this.#queued.filter((queued) => !taken.includes(queued));

    for (const queued of taken) {
      this.#tellFate(queued, 'cancelled');
    }

    return taken.flatMap(({ id }) => id ?? []);
  }

  /**
   * Reads the messages that were to be read in the middle of the turn.
   */
  #takeIn(): void {
    for (const queued of this.#queued.filter(({ priority }) => priority === 'next')) {
      this.#begin(queued);
      this.#taken = [...this.#taken, ...(queued.id === undefined ? [] : [queued.id])];
    }
  }

  #tellFate({ id }: Queued, state: string): void {
    this.#emit({ type: 'command_lifecycle', command_uuid: id, state });
  }

  #write(message: Fields): void {
    const line = JSON.stringify(message)
      .replaceAll('\u{2028}', String.raw`\u2028`)
      .replaceAll('\u{2029}', String.raw`\u2029`);

    this.#parts.write(`${line}\n`);
  }
}

if (import.meta.main) {
  if (process.env.STAND_IN_REFUSES !== undefined) {
    console.error('Refused to start');
    process.exit(1);
  }

  const claude = new StandInClaude({ environment: process.env, exit: (code) => process.exit(code), flags: process.argv.slice(2), write: (line) => process.stdout.write(line) });

  for await (const line of readLines(process.stdin)) {
    claude.receive(line);
  }

  process.exit(0);
}
