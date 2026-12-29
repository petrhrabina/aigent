import { randomUUID } from 'node:crypto';
import type { CanUseTool, ElicitationResult, OnElicitation, PermissionResult, Query, SDKUserMessage } from '@anthropic-ai/claude-agent-sdk';
import { query } from '@anthropic-ai/claude-agent-sdk';
import { McpServer } from '@modelcontextprotocol/sdk/server/mcp.js';
import { CallToolRequestSchema, ListToolsRequestSchema } from '@modelcontextprotocol/sdk/types.js';
import { z } from 'zod';
import { callQuery, optionsSchema } from '#claude';
import type { Peer } from '#rpc';
import { messageOf } from '#rpc';

const nameSchema = z.string().min(1);

const inputSchema = z.looseObject({ type: z.literal('object') });

const toolSchema = z.object({ name: nameSchema, description: z.string(), inputSchema });

/**
 * Parameters of `session/open`.
 */
export const openSchema = z.object({ session: nameSchema, options: optionsSchema.default({}), tools: z.array(toolSchema).default([]), asksInput: z.boolean().default(false), asksPermission: z.boolean().default(false) });

const blockSchema = z.looseObject({ type: z.string() });

const contentSchema = z.union([z.string(), z.array(blockSchema).min(1)]);

/**
 * Parameters of `session/send`.
 */
export const sendSchema = z.object({
  session: z.string(),
  content: z.custom<SDKUserMessage['message']['content']>((value) => contentSchema.safeParse(value).success, 'Expected a text or content blocks'),
  uuid: z.custom<ReturnType<typeof randomUUID>>((value) => z.uuid().safeParse(value).success, 'Expected a UUID').optional(),
  priority: z.enum(['now', 'next', 'later']).optional(),
});

class Inbox implements AsyncIterable<SDKUserMessage> {
  readonly #messages: SDKUserMessage[] = [];

  #wake = Promise.withResolvers<undefined>();

  public async *[Symbol.asyncIterator](): AsyncGenerator<SDKUserMessage> {
    for (;;) {
      const message = this.#messages.shift();

      if (message === undefined) {
        await this.#wake.promise;
        this.#wake = Promise.withResolvers();
      } else {
        yield message;
      }
    }
  }

  public push(message: SDKUserMessage): void {
    this.#messages.push(message);
    this.#wake.resolve(undefined);
  }
}

/**
 * One conversation: a process of Claude Code that lives until it is closed.
 *
 * - Messages go through as they are.
 * - A session that did not open says so in the answer to `session/open`, not by `session/closed`.
 * - Without `asksInput` the SDK declines the forms of MCP servers.
 * - Without `asksPermission` Claude Code is told that nobody will answer.
 * - `env` is added to the environment of the sidecar. The SDK would replace it, and Claude Code would lose `PATH` and `HOME`.
 * - Tools of the host are an MCP server inside this process, Claude sees them as `mcp__host__{name}`. They are always loaded, otherwise Claude would have to search for them first. The low-level server takes their JSON Schema, the high-level one only Zod.
 */
export class Session {
  static readonly #decisionSchema = z.discriminatedUnion('behavior', [z.looseObject({ behavior: z.literal('allow') }), z.looseObject({ behavior: z.literal('deny'), message: z.string() })]);

  static readonly #permissionSchema = z.custom<PermissionResult>((value) => Session.#decisionSchema.safeParse(value).success, 'Expected a PermissionResult of the SDK');

  static readonly #inputSchema = z.object({ action: z.enum(['accept', 'decline', 'cancel']), content: z.record(z.string(), z.unknown()).optional() });

  static readonly #elicitationSchema = z.custom<ElicitationResult>((value) => Session.#inputSchema.safeParse(value).success, 'Expected an ElicitationResult of the SDK');

  static readonly #outputSchema = z.object({ text: z.string(), isError: z.boolean().default(false) });

  public readonly ended: Promise<void>;

  readonly #id: string;

  readonly #inbox = new Inbox();

  #isOpen = false;

  readonly #peer: Peer;

  readonly #query: Query;

  readonly #askInput: OnElicitation = async (request, { signal }) => {
    const answer = await this.#peer.request('session/elicitation', { session: this.#id, ...request }, signal);

    return Session.#elicitationSchema.parse(answer);
  };

  readonly #askPermission: CanUseTool = async (toolName, input, { signal, ...details }) => {
    const answer = await this.#peer.request('session/permission', { session: this.#id, toolName, input, ...details }, signal);

    return Session.#permissionSchema.parse(answer);
  };

  public constructor({ asksInput, asksPermission, options, session, tools }: z.output<typeof openSchema>, peer: Peer) {
    this.#id = session;
    this.#peer = peer;

    const server = new McpServer({ name: 'host', version: '1.0.0' }, { capabilities: { tools: {} } });

    server.server.setRequestHandler(ListToolsRequestSchema, () => ({ tools: tools.map((tool) => ({ ...tool, _meta: { 'anthropic/alwaysLoad': true } })) }));
    server.server.setRequestHandler(CallToolRequestSchema, async ({ params: { arguments: input = {}, name } }, { signal }) => {
      const answer = await peer.request('session/tool', { session, name, input }, signal);
      const { isError, text } = Session.#outputSchema.parse(answer);

      return { isError, content: [{ type: 'text', text }] };
    });

    this.#query = query({
      prompt: this.#inbox,
      options: {
        ...(asksInput && { onElicitation: this.#askInput }),
        ...(asksPermission ? { canUseTool: this.#askPermission } : { permissionPrompts: 'none' }),
        ...options,
        env: { ...process.env, ...options.env },
        stderr: (text) => {
          process.stderr.write(`[${session}] ${text}`);
        },
        ...(tools.length > 0 && { mcpServers: { ...options.mcpServers, host: { type: 'sdk', name: 'host', instance: server } } }),
      },
    });
    this.ended = this.#forward();
  }

  public async call(method: string, args: readonly unknown[]): Promise<unknown> {
    return callQuery(this.#query, method, args);
  }

  public async close(): Promise<void> {
    this.#query.close();
    await this.ended;
  }

  public async initialize(): Promise<unknown> {
    const about = await this.#query.initializationResult();

    this.#isOpen = true;

    return about;
  }

  public send({ content, priority, uuid = randomUUID() }: z.output<typeof sendSchema>): { readonly uuid: string } {
    this.#inbox.push({ type: 'user', message: { role: 'user', content }, parent_tool_use_id: null, uuid, ...(priority !== undefined && { priority }) });

    return { uuid };
  }

  async #forward(): Promise<void> {
    let reason: string | undefined;

    try {
      for await (const message of this.#query) {
        this.#peer.notify('session/message', { session: this.#id, message });
      }
    } catch (error) {
      reason = messageOf(error);
    }

    if (!this.#isOpen) {
      return;
    }

    this.#peer.notify('session/closed', { session: this.#id, error: reason });
  }
}
