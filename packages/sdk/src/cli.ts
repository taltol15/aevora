import { mkdir, readFile, writeFile } from "node:fs/promises";
import { existsSync, statSync } from "node:fs";
import { basename, join, resolve } from "node:path";
import { CATEGORIES, PERMISSIONS } from "./manifest.js";
import { validatePackage } from "./package.js";
import { PackError, packDirectory } from "./pack.js";

const HELP = `aevora-app: build apps for Aevora OS

  aevora-app new <folder> [--name "My App"] [--id com.example.my-app]
      Create a starter app.
  aevora-app validate <folder | file.aevora>
      Check the manifest and package without writing anything.
  aevora-app pack <folder> [-o out.aevora]
      Bundle the folder into one installable .aevora file.

Publish or sideload the .aevora file from the Store app → Developer.
Permissions: ${Object.keys(PERMISSIONS).join(", ")}, network:<host>
Categories:  ${CATEGORIES.join(", ")}`;

const STARTER_HTML = `<!doctype html>
<html>
<head>
  <title>My Aevora app</title>
  <link rel="stylesheet" href="./style.css">
</head>
<body>
  <main>
    <h1 class="accent">Hello from Aevora</h1>
    <p class="dim">Clicks are saved with aevora.storage and sync to your other devices.</p>
    <button class="btn primary" id="count">Clicked 0 times</button>
  </main>
  <script src="./app.js"></script>
</body>
</html>
`;
const STARTER_JS = `const button = document.getElementById("count");
let clicks = 0;

aevora.ready.then(async () => {
  clicks = (await aevora.storage.get("clicks")) ?? 0;
  render();
});

button.addEventListener("click", async () => {
  clicks++;
  render();
  await aevora.storage.set("clicks", clicks);
  if (clicks % 10 === 0) aevora.notify(\`\${clicks} clicks!\`);
});

function render() {
  button.textContent = \`Clicked \${clicks} times\`;
}
`;
const STARTER_CSS = `main { padding: 24px; display: grid; gap: 12px; justify-items: start; }
h1 { margin: 0; font-size: 22px; }
`;

function arg(args: string[], flag: string): string | undefined {
  const i = args.indexOf(flag);
  return i >= 0 ? args[i + 1] : undefined;
}

function report(errors: string[]) {
  console.error("✗ The app has problems:");
  for (const e of errors) console.error("  • " + e);
}

export async function main(argv: string[]): Promise<number> {
  const [cmd, target, ...rest] = argv;
  try {
    switch (cmd) {
      case "new": {
        if (!target) throw new PackError(["Give a folder name: aevora-app new my-app"]);
        const dir = resolve(target);
        if (existsSync(dir)) throw new PackError([`${dir} already exists`]);
        const name = arg(rest, "--name") ?? basename(dir).replace(/[-_]/g, " ").replace(/\b\w/g, (c) => c.toUpperCase());
        const id = arg(rest, "--id") ?? `com.example.${basename(dir).toLowerCase().replace(/[^a-z0-9-]/g, "-")}`;
        await mkdir(dir, { recursive: true });
        const manifest = {
          id, name, version: "1.0.0", icon: "✨", author: "You", category: "utilities",
          description: `${name}, built for Aevora.`, permissions: ["storage", "notifications"],
          window: { width: 420, height: 360 },
        };
        await writeFile(join(dir, "manifest.json"), JSON.stringify(manifest, null, 2) + "\n");
        await writeFile(join(dir, "index.html"), STARTER_HTML);
        await writeFile(join(dir, "app.js"), STARTER_JS);
        await writeFile(join(dir, "style.css"), STARTER_CSS);
        console.log(`✓ Created ${name} in ${dir}\n  Next: aevora-app pack ${target}`);
        return 0;
      }
      case "validate": {
        if (!target) throw new PackError(["Give a folder or .aevora file"]);
        if (statSync(target).isDirectory()) {
          const pkg = await packDirectory(target);
          console.log(`✓ ${pkg.manifest.name} ${pkg.manifest.version} is valid`);
          return 0;
        }
        let raw: unknown;
        try {
          raw = JSON.parse(await readFile(target, "utf8"));
        } catch {
          throw new PackError([`${target} is not an Aevora package file`]);
        }
        const result = validatePackage(raw);
        if (!result.ok) throw new PackError(result.errors);
        console.log(`✓ ${result.pkg.manifest.name} ${result.pkg.manifest.version} is valid`);
        return 0;
      }
      case "pack": {
        if (!target) throw new PackError(["Give the app folder: aevora-app pack my-app"]);
        const pkg = await packDirectory(target);
        const out = resolve(arg(rest, "-o") ?? `${pkg.manifest.id}-${pkg.manifest.version}.aevora`);
        await writeFile(out, JSON.stringify(pkg));
        const kb = (Buffer.byteLength(pkg.html) / 1024).toFixed(1);
        console.log(`✓ Packed ${pkg.manifest.name} ${pkg.manifest.version} (${kb} KB) → ${out}`);
        return 0;
      }
      default:
        console.log(HELP);
        return cmd ? 1 : 0;
    }
  } catch (err) {
    if (err instanceof PackError) {
      report(err.errors);
      return 1;
    }
    throw err;
  }
}
