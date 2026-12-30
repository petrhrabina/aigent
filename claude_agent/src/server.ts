/**
 * The Claude Agent SDK for a program that is not written in TypeScript. It only passes on what comes, the state and the logic are in the host.
 *
 * @module Server
 */

import { z } from 'zod';
import { callFunction, sdkVersion } from '#claude';
import type { Handler } from '#rpc';
import { errorCodes, Peer, ProtocolError } from '#rpc';
import { openSchema, sendSchema, Session } from '#session';
import manifest from '../package.json' with { type: 'json' };

/**
 * Serves one host until it closes the input, then ends all conversations.
 */
export const runSidecar = async (lines: AsyncIterable<string>, write: (line: string) => void): Promise<void> => {
  const protocolVersion = 1;
  const argsSchema = z.array(z.unknown()).default([]);
  const versionSchema = z.object({ protocolVersion: z.number() });
  const callSchema = z.object({ session: z.string(), method: z.string(), args: argsSchema });
  const closeSchema = z.object({ session: z.string() });
  const functionCallSchema = z.object({ method: z.string(), args: argsSchema });
  const peer = new Peer(write);
  const sessions = new Map<string, Session>();

  const handle =
    <Schema extends z.ZodType>(schema: Schema, run: (params: z.output<Schema>) => unknown): Handler =>
    (input) => {
      const { data, error, success } = schema.safeParse(input ?? {});

      if (!success) {
        throw new ProtocolError(errorCodes.invalidParams, z.prettifyError(error));
      }

      return run(data);
    };

  const find = (id: string): Session => {
    const session = sessions.get(id);

    if (session === undefined) {
      throw new ProtocolError(errorCodes.unknownSession, `Unknown session: ${id}`);
    }

    return session;
  };

  const initialize = handle(versionSchema, ({ protocolVersion: asked }) => {
    if (asked !== protocolVersion) {
      throw new ProtocolError(errorCodes.invalidParams, `The sidecar speaks version ${String(protocolVersion)} of the protocol, not ${String(asked)}`);
    }

    return { protocolVersion, version: manifest.version, sdkVersion };
  });

  const open = handle(openSchema, async (params) => {
    if (sessions.has(params.session)) {
      throw new ProtocolError(errorCodes.invalidParams, `Already open: ${params.session}`);
    }

    const session = new Session(params, peer);

    sessions.set(params.session, session);
    void session.ended.then(() => sessions.delete(params.session));

    return session.initialize();
  });

  const handlers = new Map<string, Handler>([
    ['initialize', initialize],
    ['sdk/call', handle(functionCallSchema, async ({ args, method }) => callFunction(method, args))],
    ['session/call', handle(callSchema, async ({ args, method, session }) => find(session).call(method, args))],
    ['session/close', handle(closeSchema, async ({ session }) => find(session).close())],
    ['session/open', open],
    ['session/send', handle(sendSchema, (params) => find(params.session).send(params))],
  ]);

  await peer.serve(lines, handlers);
  await Promise.all(Array.from(sessions.values(), async (session) => session.close()));
};
