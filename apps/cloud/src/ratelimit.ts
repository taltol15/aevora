import type { Context } from "hono";
import { getConnInfo } from "@hono/node-server/conninfo";

/** Fixed-window, in-memory rate limiter. Enough for a single instance. */
export class RateLimiter {
  private hits = new Map<string, { count: number; reset: number }>();

  /** Returns true if the request is allowed. */
  hit(key: string, max: number, windowMs: number): boolean {
    const now = Date.now();
    if (this.hits.size > 10_000) {
      for (const [k, v] of this.hits) if (v.reset < now) this.hits.delete(k);
    }
    const entry = this.hits.get(key);
    if (!entry || entry.reset < now) {
      this.hits.set(key, { count: 1, reset: now + windowMs });
      return true;
    }
    entry.count++;
    return entry.count <= max;
  }
}

export function clientIp(c: Context, trustProxy: boolean): string {
  if (trustProxy) {
    const fwd = c.req.header("x-forwarded-for")?.split(",")[0]?.trim();
    if (fwd) return fwd;
  }
  try {
    return getConnInfo(c).remote.address ?? "unknown";
  } catch {
    return "unknown"; // e.g. in-process test requests
  }
}
