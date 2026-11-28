/**
 * Aevora Sync server. One live Yjs document per user, shared by every device
 * that user has connected. Devices send updates; the hub applies them and
 * relays them to the user's other devices, and persists the merged state to
 * the database (debounced).
 */
import type { IncomingMessage } from "node:http";
import type { Duplex } from "node:stream";
import { WebSocketServer, type WebSocket } from "ws";
import { Y, encodeSyncStep1, encodeUpdate, handleMessage } from "@aevora/sync";
import { bytes, type Db } from "./db.js";
import { resolveSession } from "./sessions.js";

const PERSIST_DELAY = 800;
const SESSION_RECHECK = 60_000;
export const SYNC_PROTOCOL = "aevora-sync";

interface Client {
  ws: WebSocket;
  sessionId: string;
  token: string;
}

interface Room {
  userId: string;
  doc: Y.Doc;
  clients: Set<Client>;
  persistTimer: NodeJS.Timeout | null;
  ready: Promise<void>;
  /** REST calls in progress (they keep the room open like a client). */
  users?: number;
}

export class SyncHub {
  private rooms = new Map<string, Room>();
  private wss = new WebSocketServer({
    noServer: true,
    maxPayload: 8 * 1024 * 1024,
    // Browsers send ["aevora-sync", <token>]; we answer with the protocol name only.
    handleProtocols: (protocols) => (protocols.has(SYNC_PROTOCOL) ? SYNC_PROTOCOL : false),
  });
  private recheck: NodeJS.Timeout;
  private closed = false;

  constructor(private db: Db) {
    this.recheck = setInterval(() => void this.dropRevokedSessions(), SESSION_RECHECK);
    this.recheck.unref();
  }

  /** Attach to an http server's "upgrade" event. */
  async handleUpgrade(req: IncomingMessage, socket: Duplex, head: Buffer): Promise<void> {
    const protocols = (req.headers["sec-websocket-protocol"] ?? "").split(",").map((p) => p.trim());
    const token = protocols.find((p) => p !== SYNC_PROTOCOL) ?? "";
    const user = await resolveSession(this.db, token).catch(() => null);
    if (!user || !protocols.includes(SYNC_PROTOCOL)) {
      socket.write("HTTP/1.1 401 Unauthorized\r\nConnection: close\r\n\r\n");
      socket.destroy();
      return;
    }
    this.wss.handleUpgrade(req, socket, head, (ws) => void this.join(ws, user.userId, user.sessionId, token));
  }

  private room(userId: string): Room {
    let room = this.rooms.get(userId);
    if (room) return room;
    const doc = new Y.Doc();
    room = { userId, doc, clients: new Set(), persistTimer: null, ready: Promise.resolve() };
    const r = room;
    r.ready = this.db
      .query<{ state: Uint8Array }>("SELECT state FROM docs WHERE user_id = $1", [userId])
      .then((rows) => {
        if (rows[0]) Y.applyUpdate(doc, bytes(rows[0].state), "storage");
      });
    doc.on("update", (update: Uint8Array, origin: unknown) => {
      if (origin === "storage") return;
      const frame = encodeUpdate(update);
      for (const c of r.clients) if (c !== origin && c.ws.readyState === c.ws.OPEN) c.ws.send(frame);
      this.schedulePersist(r);
    });
    this.rooms.set(userId, room);
    return room;
  }

  /**
   * Read or change a user's document outside a WebSocket (the REST files API).
   * Changes reach the user's connected devices at once and are saved.
   */
  async withDoc<T>(userId: string, fn: (doc: Y.Doc) => T): Promise<T> {
    const room = this.room(userId);
    room.users = (room.users ?? 0) + 1;
    try {
      await room.ready;
      let result!: T;
      room.doc.transact(() => {
        result = fn(room.doc);
      }, "rest");
      return result;
    } finally {
      room.users -= 1;
      if (room.clients.size === 0 && room.users === 0 && !this.closed) {
        await this.persist(room);
        if (room.clients.size === 0 && room.users === 0) {
          room.doc.destroy();
          this.rooms.delete(room.userId);
        }
      }
    }
  }

  private async join(ws: WebSocket, userId: string, sessionId: string, token: string) {
    const room = this.room(userId);
    const client: Client = { ws, sessionId, token };
    room.clients.add(client);
    // Queue frames that arrive before the stored state has loaded.
    const early: Uint8Array[] = [];
    let loaded = false;
    ws.on("message", (data: Buffer, isBinary: boolean) => {
      if (!isBinary) return;
      const frame = new Uint8Array(data);
      if (!loaded) early.push(frame);
      else this.receive(room, client, frame);
    });
    ws.on("close", () => this.leave(room, client));
    ws.on("error", () => ws.close());

    await room.ready;
    loaded = true;
    ws.send(encodeSyncStep1(room.doc));
    for (const f of early) this.receive(room, client, f);
  }

  private receive(room: Room, client: Client, frame: Uint8Array) {
    try {
      const { reply } = handleMessage(room.doc, frame, client);
      if (reply) client.ws.send(reply);
    } catch {
      client.ws.close(1003, "Bad sync message");
    }
  }

  private leave(room: Room, client: Client) {
    room.clients.delete(client);
    if (room.clients.size === 0 && !this.closed) {
      void this.persist(room).then(() => {
        if (room.clients.size === 0 && !room.users) {
          room.doc.destroy();
          this.rooms.delete(room.userId);
        }
      });
    }
  }

  private schedulePersist(room: Room) {
    if (room.persistTimer || this.closed) return;
    room.persistTimer = setTimeout(() => void this.persist(room), PERSIST_DELAY);
  }

  private async persist(room: Room) {
    if (room.persistTimer) clearTimeout(room.persistTimer);
    room.persistTimer = null;
    try {
      await room.ready;
      const state = Y.encodeStateAsUpdate(room.doc);
      await this.db.query(
        `INSERT INTO docs (user_id, state, updated_at) VALUES ($1, $2, now())
         ON CONFLICT (user_id) DO UPDATE SET state = $2, updated_at = now()`,
        [room.userId, state],
      );
    } catch (err) {
      console.error("[aevora] failed to save sync state for", room.userId, err);
    }
  }

  /** Close sockets whose session was signed out from another device. */
  async dropRevokedSessions() {
    for (const room of this.rooms.values()) {
      for (const c of room.clients) {
        const still = await resolveSession(this.db, c.token).catch(() => null);
        if (!still) c.ws.close(4001, "Signed out");
      }
    }
  }

  async close() {
    this.closed = true;
    clearInterval(this.recheck);
    for (const room of this.rooms.values()) {
      await this.persist(room);
      for (const c of room.clients) c.ws.terminate();
    }
    this.rooms.clear();
    this.wss.close();
  }
}
