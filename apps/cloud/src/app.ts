import { existsSync } from "node:fs";
import { Hono } from "hono";
import { cors } from "hono/cors";
import { secureHeaders } from "hono/secure-headers";
import { serveStatic } from "@hono/node-server/serve-static";
import type { CloudConfig } from "./config.js";
import type { Db } from "./db.js";
import { identityRoutes } from "./identity.js";
import { relayRoutes, vaultRoutes } from "./vault.js";
import { storeRoutes, type StoreKeys, type StoreService } from "./store.js";
import { aevoraAIRoutes } from "./aevora-ai.js";
import { filesRoutes } from "./files.js";
import type { SyncHub } from "./sync-hub.js";

export function createApp(db: Db, config: CloudConfig, store: { service: StoreService; keys: StoreKeys }, hub: SyncHub) {
  const app = new Hono();

  app.use("*", secureHeaders({ crossOriginResourcePolicy: false, contentSecurityPolicy: undefined }));
  app.use(
    "/api/*",
    cors({
      origin: (origin) => (config.origins.includes(origin) ? origin : null),
      allowHeaders: ["content-type", "authorization", "x-api-key", "anthropic-version", "anthropic-beta", "anthropic-dangerous-direct-browser-access", "x-stainless-*"],
      allowMethods: ["GET", "POST", "PUT", "DELETE", "OPTIONS"],
      maxAge: 600,
    }),
  );

  // API answers are personal and live: never let a browser or proxy cache them.
  app.use("/api/*", async (c, next) => {
    await next();
    c.header("Cache-Control", "no-store");
  });

  app.get("/api/health", async (c) => {
    await db.query("SELECT 1");
    return c.json({ ok: true, service: "aevora-cloud", version: "0.4.0", db: db.driver });
  });
  app.route("/api/id", identityRoutes(db, config));
  app.route("/api/vault", vaultRoutes(db, config));
  const aevoraAI = aevoraAIRoutes(db, config);
  app.route("/api/aevora-ai", aevoraAI.status);
  app.route("/api/ai/aevora", aevoraAI.relay);
  app.route("/api/ai", relayRoutes(db, config));
  app.route("/api/store", storeRoutes(db, config, store.service, store.keys));
  app.route("/api/files", filesRoutes(db, hub));
  app.all("/api/*", (c) => c.json({ error: "Not found" }, 404));

  // Serve the built OS shell from the same origin (production).
  if (config.shellDir && existsSync(config.shellDir)) {
    const root = config.shellDir;
    app.use("/*", serveStatic({ root }));
    app.get("*", serveStatic({ root, path: "index.html" }));
  }

  app.onError((err, c) => {
    console.error("[aevora]", err);
    return c.json({ error: "Something went wrong on the Aevora server." }, 500);
  });

  return app;
}
