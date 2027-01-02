import { z } from 'zod';

/**
 * The codes of JSON-RPC and those of this protocol.
 */
export const errorCodes = {
  parse: -32700,
  invalidRequest: -32600,
  unknownMethod: -32601,
  invalidParams: -32602,
  failed: -32000,
  unknownSession: -32001,
};

/**
 * An error with a code for the host. Any other error is sent as `failed`.
 */
export class ProtocolError extends Error {
  public readonly code: number;

  public constructor(code: number, message: string) {
    super(message);
    this.name = 'ProtocolError';
    this.code = code;
  }
}

/**
 * The text of anything that was thrown.
 */
export const messageOf = (error: unknown): string => (error instanceof Error ? error.message : String(error));

/**
 * Answers one method. What it returns or throws is sent to the host.
 */
export type Handler = (params: unknown) => unknown;

interface Waiting {
  readonly reject: (error: Error) => void;
  readonly resolve: (result: unknown) => void;
}

/**
 * One end of JSON-RPC 2.0 with a message on each line. It knows nothing about Claude.
 *
 * - Requests are started in the order they came. When one of its own is not needed any more, it sends `$/cancelRequest`.
 * - Unknown notifications are ignored, as JSON-RPC says.
 * - Half of a character, for example of a cut emoji, is replaced. It is no Unicode, and Rust would refuse the whole message.
 */
export class Peer {
  static readonly #idSchema = z.union([z.number(), z.string()]);

  static readonly #incomingSchema = z.object({
    id: Peer.#idSchema.optional(),
    method: z.string().optional(),
    params: z.unknown().optional(),
    result: z.unknown().optional(),
    error: z.object({ code: z.number(), message: z.string() }).optional(),
  });

  #isClosed = false;

  #lastId = 0;

  readonly #waiting = new Map<number | string, Waiting>();

  readonly #write: (line: string) => void;

  public constructor(write: (line: string) => void) {
    this.#write = write;
  }

  public notify(method: string, params: unknown): void {
    this.#send({ method, params });
  }

  public async request(method: string, params: unknown, signal?: AbortSignal): Promise<unknown> {
    signal?.throwIfAborted();

    if (this.#isClosed) {
      throw new Error('The host is gone');
    }

    this.#lastId += 1;

    const id = this.#lastId;
    const { promise, reject, resolve } = Promise.withResolvers<unknown>();

    const cancel = (): void => {
      this.notify('$/cancelRequest', { id });
      reject(new Error('The request was cancelled'));
    };

    this.#waiting.set(id, { resolve, reject });
    signal?.addEventListener('abort', cancel, { once: true });
    this.#send({ id, method, params });

    try {
      return await promise;
    } finally {
      this.#waiting.delete(id);
      signal?.removeEventListener('abort', cancel);
    }
  }

  public async serve(lines: AsyncIterable<string>, handlers: ReadonlyMap<string, Handler>): Promise<void> {
    for await (const line of lines) {
      if (line.trim() !== '') {
        this.#receive(line, handlers);
      }
    }

    this.#isClosed = true;

    for (const { reject } of this.#waiting.values()) {
      reject(new Error('The host is gone'));
    }
  }

  async #answer(id: number | string, handler: () => unknown): Promise<void> {
    try {
      this.#send({ id, result: (await handler()) ?? null });
    } catch (error) {
      this.#fail(id, error);
    }
  }

  #fail(id: null | number | string, error: unknown): void {
    this.#send({ id, error: { code: error instanceof ProtocolError ? error.code : errorCodes.failed, message: messageOf(error) } });
  }

  #receive(line: string, handlers: ReadonlyMap<string, Handler>): void {
    let json: unknown;

    try {
      json = JSON.parse(line);
    } catch (error) {
      this.#fail(null, new ProtocolError(errorCodes.parse, messageOf(error)));

      return;
    }

    const { data, success } = Peer.#incomingSchema.safeParse(json);

    if (!success) {
      this.#fail(null, new ProtocolError(errorCodes.invalidRequest, 'Not a JSON-RPC message'));

      return;
    }

    const { error, id, method, params, result } = data;

    if (id === undefined) {
      return;
    }

    if (method !== undefined) {
      void this.#answer(id, () => {
        const handler = handlers.get(method);

        if (handler === undefined) {
          throw new ProtocolError(errorCodes.unknownMethod, `Unknown method: ${method}`);
        }

        return handler(params);
      });
    } else if (error === undefined) {
      this.#waiting.get(id)?.resolve(result);
    } else {
      this.#waiting.get(id)?.reject(new ProtocolError(error.code, error.message));
    }
  }

  #send(message: Readonly<Record<string, unknown>>): void {
    if (this.#isClosed) {
      return;
    }

    const line = JSON.stringify({ jsonrpc: '2.0', ...message });

    const isBroken = line.includes(String.raw`\ud`);

    this.#write(`${isBroken ? JSON.stringify(JSON.parse(line), (_key, value: unknown) => (typeof value === 'string' ? value.toWellFormed() : value)) : line}\n`);
  }
}

/**
 * Splits bytes into lines at `\n` only. JSON may contain U+2028 and U+2029 as they are, and `node:readline` would break a message there.
 */
export const readLines = async function* (chunks: AsyncIterable<Uint8Array>): AsyncGenerator<string> {
  const decoder = new TextDecoder();

  let rest = '';

  for await (const chunk of chunks) {
    const [end = '', ...lines] = decoder.decode(chunk, { stream: true }).split('\n');

    rest += end;

    for (const line of lines) {
      yield rest;
      rest = line;
    }
  }

  if (rest !== '') {
    yield rest;
  }
};
