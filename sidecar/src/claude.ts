/**
 * What a host may use of the Claude Agent SDK as JSON. An update of the SDK changes this file.
 *
 * @module Claude
 */

import type { Options, Query } from '@anthropic-ai/claude-agent-sdk';
import { archiveSession, deleteSession, forkSession, getSessionInfo, getSessionMessages, getSubagentMessages, listSessions, listSubagents, renameSession, tagSession, unarchiveSession } from '@anthropic-ai/claude-agent-sdk';
import { z } from 'zod';
import { readHistory, readSubagents } from '#history';
import { errorCodes, ProtocolError } from '#rpc';

/**
 * The version of the SDK in package.json, a test keeps them the same.
 */
export const sdkVersion = '0.3.358';

const functionSchema = z.custom<(...args: readonly unknown[]) => Promise<unknown>>((value) => typeof value === 'function');

/**
 * Options of the SDK. Functions cannot be sent as JSON, so they are refused. The rest goes through as it is, the SDK and Claude Code check it.
 */
export const optionsSchema = z.record(z.string(), z.unknown()).transform((options, context): Options => {
  const functions: readonly (keyof Options)[] = ['abortController', 'canUseTool', 'hooks', 'onElicitation', 'onUserDialog', 'sessionStore', 'spawnClaudeCodeProcess', 'stderr'];

  for (const name of functions) {
    if (Object.hasOwn(options, name)) {
      context.addIssue({ code: 'custom', message: `The option "${name}" cannot be sent as JSON` });
    }
  }

  return options;
});

/**
 * Calls a function of the SDK that needs no session, mostly over stored conversations.
 */
export const callFunction = async (method: string, args: readonly unknown[]): Promise<unknown> => {
  const functions: Readonly<Record<string, unknown>> = { archiveSession, deleteSession, forkSession, getSessionInfo, getSessionMessages, getSubagentMessages, listSessions, listSubagents, readHistory, readSubagents, renameSession, tagSession, unarchiveSession };

  if (!Object.hasOwn(functions, method)) {
    throw new ProtocolError(errorCodes.unknownMethod, `Unknown method of the SDK: ${method}`);
  }

  return functionSchema.parse(functions[method])(...args);
};

/**
 * Calls a method of a running conversation. `cancelAsyncMessage` and `getTaskOutput` are missing in the types of `Query`, though the SDK has them and describes their requests.
 */
export const callQuery = async (query: Query, method: string, args: readonly unknown[]): Promise<unknown> => {
  const typed: readonly (keyof Query & string)[] = [
    'accountInfo',
    'applyFlagSettings',
    'backgroundTasks',
    'getContextUsage',
    'initializationResult',
    'interrupt',
    'mcpServerStatus',
    'reconnectMcpServer',
    'rewindFiles',
    'setMaxThinkingTokens',
    'setModel',
    'setPermissionMode',
    'stopTask',
    'supportedAgents',
    'supportedCommands',
    'supportedModels',
    'toggleMcpServer',
    'usage_EXPERIMENTAL_MAY_CHANGE_DO_NOT_RELY_ON_THIS_API_YET',
  ];
  const methods: readonly string[] = [...typed, 'cancelAsyncMessage', 'getTaskOutput'];

  if (!methods.includes(method)) {
    throw new ProtocolError(errorCodes.unknownMethod, `Unknown method of a session: ${method}`);
  }

  const run = functionSchema.parse(Reflect.get(query, method));

  return Reflect.apply(run, query, args);
};
