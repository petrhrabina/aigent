import type { SessionMessage, SessionStore, SessionStoreEntry } from '@anthropic-ai/claude-agent-sdk';
import { getSessionMessages, getSubagentMessages, importSessionToStore, listSubagents } from '@anthropic-ai/claude-agent-sdk';
import { z } from 'zod';

/**
 * Gives the messages what tools have changed in files, as a live conversation has it. The SDK leaves the outputs of tools as data out. The others are left out here too, they would only repeat what is in the message.
 */
const withChanges = (messages: readonly SessionMessage[], entries: readonly SessionStoreEntry[]): readonly unknown[] => {
  const editSchema = z.looseObject({ structuredPatch: z.array(z.unknown()) });
  const notebookSchema = z.looseObject({ updated_file: z.string() });
  const changeSchema = z.union([editSchema, notebookSchema]);

  const changes = new Map(
    entries.flatMap(({ toolUseResult, uuid }) => {
      const { success } = changeSchema.safeParse(toolUseResult);

      return success && uuid !== undefined ? [[uuid, toolUseResult] as const] : [];
    }),
  );

  return messages.map((message) => (changes.has(message.uuid) ? { ...message, tool_use_result: changes.get(message.uuid) } : message));
};

/**
 * Reads what each subagent of a stored conversation said, in the order of `listSubagents`.
 */
export const readSubagents = async (id: unknown, options: unknown): Promise<unknown> => {
  const optionsSchema = z.object({ dir: z.string().optional() });
  const sessionId = z.uuid().parse(id);
  const { dir } = optionsSchema.parse(options ?? {});
  const where = dir === undefined ? {} : { dir };
  const agents = await listSubagents(sessionId, where);

  if (agents.length === 0) {
    return [];
  }

  const batches: (readonly SessionStoreEntry[])[] = [];

  const store: SessionStore = {
    append: async ({ subpath }, batch) => Promise.try(() => void (subpath === undefined || batches.push(batch))),
    load: async () => Promise.resolve(null),
  };

  await importSessionToStore(sessionId, store, { ...where, includeSubagents: true });

  const entries = batches.flat();

  return Promise.all(agents.map(async (agent) => withChanges(await getSubagentMessages(sessionId, agent, where), entries)));
};

/**
 * Reads a stored conversation from its first message, also over compactions.
 *
 * Claude Code cuts the chain of messages at a compaction, so the SDK returns only what came after. Here each compaction is linked to the last message before it, unless a fork has moved that one behind.
 *
 * `is_mid_turn` marks the messages that Claude has read in the middle of a turn, over which the turn goes on. Claude Code keeps them as attachments and the SDK returns them like any other. A turn that was stopped before it read the message leaves the attachment too, but then the message has an entry of its own and is not marked.
 */
export const readHistory = async (id: unknown, options: unknown): Promise<unknown> => {
  const pageSchema = z.object({ dir: z.string().optional(), limit: z.number().optional(), offset: z.number().default(0) });
  const segmentSchema = z.object({ tailUuid: z.string() });
  const metadataSchema = z.looseObject({ preservedSegment: segmentSchema.optional(), preservedMessages: z.unknown().optional() });
  const attachmentSchema = z.object({ type: z.literal('queued_command'), source_uuid: z.string() });
  const boundarySchema = z.object({ subtype: z.literal('compact_boundary'), logicalParentUuid: z.string().optional(), compactMetadata: metadataSchema.default({}) });
  const sessionId = z.uuid().parse(id);
  const { dir, limit, offset } = pageSchema.parse(options ?? {});
  const where = dir === undefined ? {} : { dir };
  const batches: (readonly SessionStoreEntry[])[] = [];

  const link = (entry: SessionStoreEntry, index: number, entries: readonly SessionStoreEntry[]): SessionStoreEntry => {
    const { data } = boundarySchema.safeParse(entry);

    if (data === undefined) {
      return entry;
    }

    const { preservedMessages: _messages, preservedSegment, ...compactMetadata } = data.compactMetadata;
    const before = new Set(entries.slice(0, index).map(({ uuid }) => uuid));
    const parentUuid = [data.logicalParentUuid, preservedSegment?.tailUuid].find((parent) => before.has(parent));

    return parentUuid === undefined ? entry : { ...entry, parentUuid, compactMetadata };
  };

  const store: SessionStore = {
    append: async (_key, batch) => Promise.try(() => void batches.push(batch)),
    load: async () => Promise.try(() => batches.flat().map((entry, index, entries) => link(entry, index, entries))),
  };

  await importSessionToStore(sessionId, store, { ...where, includeSubagents: false });

  const messages = await getSessionMessages(sessionId, { ...where, sessionStore: store });

  const entries = batches.flat();
  const attached = new Set(entries.map(({ attachment }) => attachmentSchema.safeParse(attachment).data?.source_uuid));
  const own = new Set(entries.filter(({ type }) => type === 'user').map(({ uuid }) => uuid));
  const page = messages.slice(offset, limit === undefined ? undefined : offset + limit);
  const marked = page.map((message) => (attached.has(message.uuid) && !own.has(message.uuid) ? { ...message, is_mid_turn: true } : message));

  return withChanges(marked, entries);
};
