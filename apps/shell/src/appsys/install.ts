/**
 * Installing and verifying apps.
 *  - Store apps: the package must carry a valid signature from the Store key
 *    this device trusts (pinned the first time it sees the Store).
 *  - Sideloaded apps (from a .aevora file): validated, marked unsigned.
 *  - Before every launch: the package must still match its recorded digest.
 */
import {
  packageDigest, validatePackage, verifyPackageSignature, type AnyPermission, type AppPackage,
} from "@aevora/sdk";
import { useOS, type InstalledApp } from "../store";
import { markInstalled, storeKey, storePackage } from "../cloud/api";

export interface PendingInstall {
  pkg: AppPackage;
  digest: string;
  signature?: string;
  source: "store" | "sideload";
}

async function trustedKey(): Promise<string> {
  const pinned = useOS.getState().trustedStoreKey;
  if (pinned) return pinned;
  const { publicKey } = await storeKey();
  useOS.getState().setTrustedStoreKey(publicKey);
  return publicKey;
}

export async function prepareStoreInstall(id: string): Promise<PendingInstall> {
  const [r, key] = await Promise.all([storePackage(id), trustedKey()]);
  const valid = validatePackage(r.package);
  if (!valid.ok) throw new Error(`The Store sent an invalid package: ${valid.errors.join("; ")}`);
  const digest = await packageDigest(valid.pkg);
  if (digest !== r.digest || !(await verifyPackageSignature(valid.pkg, r.signature, key))) {
    const current = await storeKey().then((k) => k.publicKey).catch(() => null);
    if (current && current !== key) {
      throw new Error(
        "The Aevora Store's signing key changed since this device first trusted it, so nothing was installed. " +
          "If whoever runs your Aevora Cloud changed it on purpose, trust the new key in Settings → About.",
      );
    }
    throw new Error("This package's signature doesn't match the Aevora Store. It was not installed.");
  }
  return { pkg: valid.pkg, digest, signature: r.signature, source: "store" };
}

export async function prepareSideload(fileText: string): Promise<PendingInstall> {
  let raw: unknown;
  try {
    raw = JSON.parse(fileText);
  } catch {
    throw new Error("That file isn't an Aevora app package (.aevora).");
  }
  const valid = validatePackage(raw);
  if (!valid.ok) throw new Error(valid.errors.join("\n"));
  return { pkg: valid.pkg, digest: await packageDigest(valid.pkg), source: "sideload" };
}

export function completeInstall(pending: PendingInstall, granted: AnyPermission[]): InstalledApp {
  const previous = useOS.getState().installed[pending.pkg.manifest.id];
  const app: InstalledApp = {
    manifest: pending.pkg.manifest,
    html: pending.pkg.html,
    digest: pending.digest,
    ...(pending.signature ? { signature: pending.signature } : {}),
    source: pending.source,
    granted,
    installedAt: previous?.installedAt ?? Date.now(),
  };
  useOS.getState().installApp(app);
  if (pending.source === "store" && !previous) void markInstalled(app.manifest.id);
  return app;
}

/** Check an installed app hasn't been altered since it was installed. */
export async function verifyInstalled(app: InstalledApp): Promise<string | null> {
  const pkg: AppPackage = { format: "aevora-app@1", manifest: app.manifest, html: app.html };
  if ((await packageDigest(pkg)) !== app.digest) return "This app's files changed after it was installed, so it won't run.";
  if (app.source === "store") {
    const key = useOS.getState().trustedStoreKey;
    if (key && (!app.signature || !(await verifyPackageSignature(pkg, app.signature, key)))) {
      return "This app's Store signature isn't valid, so it won't run. Reinstall it from the Store.";
    }
  }
  return null;
}
