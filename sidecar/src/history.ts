import type { SessionStore, SessionStoreEntry } from '@anthropic-ai/claude-agent-sdk';
import { getSessionMessages, importSessionToStore } from '@anthropic-ai/claude-agent-sdk';
import { z } from 'zod';

/**
 * Reads a stored conversation from its first message, also over compactions.
 *
 * Claude Code cuts the chain of messages at a compaction, so the SDK returns only what came after. Here each compaction is linked to the last message before it, unless a fork has moved that one behind.
 */
export const readHistory = async (id: unknown, options: unknown): Promise<unknown> => {
  const pageSchema = z.object({ dir: z.string().optional(), limit: z.number().optional(), offset: z.number().default(0) });
  const segmentSchema = z.object({ tailUuid: z.string() });
  const metadataSchema = z.looseObject({ preservedSegment: segmentSchema.optional(), preservedMessages: z.unknown().optional() });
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

  return messages.slice(offset, limit === undefined ? undefined : offset + limit);
};
