import { createAdaptorServer } from "@hono/node-server";
import type { Server } from "node:http";
import { createApp } from "./app.js";
import { ConfigError, loadConfig, type CloudConfig } from "./config.js";
import { openDb } from "./db.js";
import { SyncHub } from "./sync-hub.js";
import { StoreService, loadStoreKeys } from "./store.js";

export async function startCloud(config: CloudConfig) {
  const db = await openDb(config);
  const keys = await loadStoreKeys(db, config);
  const service = new StoreService(db, keys);
  await service.migrate();
  await service.ensureSignatures();
  if (config.seedDir) await service.seed(config.seedDir);
  const hub = new SyncHub(db);
  const app = createApp(db, config, { service, keys }, hub);
  const server = createAdaptorServer({ fetch: app.fetch }) as Server;
  server.on("upgrade", (req, socket, head) => {
    const path = (req.url ?? "").split("?")[0];
    if (path === "/api/sync") void hub.handleUpgrade(req, socket, head);
    else if (path === "/api/files/live") void hub.handleFilesUpgrade(req, socket, head);
    else socket.destroy();
  });
  await new Promise<void>((resolve) => server.listen(config.port, resolve));
  const address = server.address();
  const port = typeof address === "object" && address ? address.port : config.port;
  return {
    port,
    db,
    hub,
    async stop() {
      await hub.close();
      await new Promise<void>((r) => server.close(() => r()));
      await db.close();
    },
  };
}

const isMain = import.meta.url === `file://${process.argv[1]}`;
if (isMain) {
  let config;
  try {
    config = loadConfig();
  } catch (err) {
    if (err instanceof ConfigError) {
      console.error(`✗ Aevora Cloud can't start: ${err.message}`);
      process.exit(1);
    }
    throw err;
  }
  let cloud: Awaited<ReturnType<typeof startCloud>>;
  try {
    cloud = await startCloud(config);
  } catch (err) {
    console.error(`✗ Aevora Cloud can't start: ${err instanceof Error ? err.message : String(err)}`);
    process.exit(1);
  }
  console.log(`◆ Aevora Cloud listening on :${cloud.port}  (db: ${cloud.db.driver}${config.databaseUrl ? "" : `, ${config.dataDir}`}${config.production ? ", production" : ""})`);
  console.log(`  open Aevora at: ${config.origins.join(", ")}`);
  console.log(`  sign-up: ${config.registration === "invite" ? "invite-only (the first account becomes owner)" : "open"}`);
  const ai = config.ai;
  console.log(
    ai.anthropicKey
      ? `  Aevora AI: on (fast ${ai.fastModel}, smart ${ai.smartModel}; limits USD ${ai.memberDailyUsd}/person/day, ${ai.monthlyUsd}/month)`
      : "  Aevora AI: off (set ANTHROPIC_API_KEY to turn it on)",
  );
  const shutdown = async () => {
    await cloud.stop();
    process.exit(0);
  };
  process.on("SIGINT", shutdown);
  process.on("SIGTERM", shutdown);
}
