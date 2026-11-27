/**
 * Aevora Sync wire protocol. Binary WebSocket frames:
 *
 *   [MSG_SYNC, y-protocols sync message]   state vector / diff / update
 *
 * The same functions run on the server and in the browser, so both sides
 * speak exactly the same protocol.
 */
import * as Y from "yjs";
import * as encoding from "lib0/encoding";
import * as decoding from "lib0/decoding";
import * as syncProtocol from "y-protocols/sync";

export const MSG_SYNC = 0;

/** First message on connect: "here is what I have, send me what I'm missing". */
export function encodeSyncStep1(doc: Y.Doc): Uint8Array {
  const enc = encoding.createEncoder();
  encoding.writeVarUint(enc, MSG_SYNC);
  syncProtocol.writeSyncStep1(enc, doc);
  return encoding.toUint8Array(enc);
}

/** Wrap a local document update for broadcast. */
export function encodeUpdate(update: Uint8Array): Uint8Array {
  const enc = encoding.createEncoder();
  encoding.writeVarUint(enc, MSG_SYNC);
  syncProtocol.writeUpdate(enc, update);
  return encoding.toUint8Array(enc);
}

export interface HandledMessage {
  /** A reply to send back to the peer (e.g. sync step 2), if any. */
  reply: Uint8Array | null;
  /** True when the peer just sent us sync step 2, i.e. we are now caught up. */
  caughtUp: boolean;
}

/**
 * Apply an incoming frame to `doc`. Updates are applied with `origin`, so the
 * caller can tell remote changes from local ones.
 */
export function handleMessage(doc: Y.Doc, data: Uint8Array, origin: unknown): HandledMessage {
  const dec = decoding.createDecoder(data);
  const type = decoding.readVarUint(dec);
  if (type !== MSG_SYNC) throw new Error(`Unknown sync message type ${type}`);
  const enc = encoding.createEncoder();
  encoding.writeVarUint(enc, MSG_SYNC);
  const kind = syncProtocol.readSyncMessage(dec, enc, doc, origin);
  return {
    reply: encoding.length(enc) > 1 ? encoding.toUint8Array(enc) : null,
    caughtUp: kind === syncProtocol.messageYjsSyncStep2,
  };
}
