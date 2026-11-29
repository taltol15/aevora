// Builds the Aevora website into dist/.
// Content: site/content (guide, knowledge base, changelog) + the repository's
// developer docs in /docs, so the site and the repo never disagree.
import { cpSync, existsSync, mkdirSync, readFileSync, readdirSync, rmSync, writeFileSync } from "node:fs";
import { basename, dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { Marked } from "marked";
import { home, homeHe } from "./src/home.mjs";

const ROOT = dirname(fileURLToPath(import.meta.url));
const REPO = join(ROOT, "..");
const OUT = join(ROOT, "dist");
export const APP_URL = process.env.AEVORA_APP_URL || "https://aevora-production-c9e4a873.up.railway.app";
const VERSION = JSON.parse(readFileSync(join(REPO, "package.json"), "utf8")).version;

// ── Markdown ──────────────────────────────────────────────────────────────
const slugify = (s) =>
  s.toLowerCase().replace(/<[^>]+>/g, "").replace(/&[a-z]+;/g, "").replace(/[^\p{L}\p{N}]+/gu, "-").replace(/^-|-$/g, "");

/** Developer docs from /docs, published under /docs/<slug>/. */
const REPO_DOCS = [
  { file: "APPS.md", slug: "apps", nav: "Build apps (SDK)" },
  { file: "DEPLOY.md", slug: "deploy", nav: "Deploy your own" },
  { file: "ARCHITECTURE.md", slug: "architecture", nav: "Architecture" },
  { file: "KERNEL.md", slug: "kernel", nav: "Aevora Kernel" },
];

function rewriteHref(href) {
  if (!href || /^(https?:|mailto:|#|\/)/.test(href)) return href;
  const clean = href.replace(/^(\.\/|docs\/)/, "");
  const [file, hash] = clean.split("#");
  const doc = REPO_DOCS.find((d) => d.file === basename(file));
  if (doc) return `/docs/${doc.slug}/${hash ? "#" + hash : ""}`;
  if (file === "README.md" || file === "../README.md") return "/";
  if (/screenshots\//.test(file)) return "/img/" + basename(file).replace(/\.png$/, ".webp");
  return href;
}

function markdown() {
  const toc = [];
  const md = new Marked({
    gfm: true,
    renderer: {
      heading({ tokens, depth }) {
        const html = this.parser.parseInline(tokens);
        const id = slugify(html);
        if (depth === 2) toc.push({ id, text: html.replace(/<[^>]+>/g, "") });
        if (depth === 1) return `<h1>${html}</h1>\n`;
        return `<h${depth} id="${id}"><a class="anchor" href="#${id}" aria-hidden="true">#</a>${html}</h${depth}>\n`;
      },
      link({ href, title, tokens }) {
        const text = this.parser.parseInline(tokens);
        const h = rewriteHref(href);
        const ext = /^https?:/.test(h) ? ' rel="noopener"' : "";
        return `<a href="${h}"${title ? ` title="${title}"` : ""}${ext}>${text}</a>`;
      },
      image({ href, text }) {
        return `<figure><img src="${rewriteHref(href)}" alt="${text}" loading="lazy"><figcaption>${text}</figcaption></figure>`;
      },
      table(token) {
        // Wide tables scroll inside their own box on phones.
        const header = token.header.map((c) => `<th>${this.parser.parseInline(c.tokens)}</th>`).join("");
        const rows = token.rows.map((r) => `<tr>${r.map((c) => `<td>${this.parser.parseInline(c.tokens)}</td>`).join("")}</tr>`).join("");
        return `<div class="table"><table><thead><tr>${header}</tr></thead><tbody>${rows}</tbody></table></div>`;
      },
    },
  });
  return { md, toc };
}

function frontMatter(raw) {
  const m = /^---\n([\s\S]*?)\n---\n/.exec(raw);
  if (!m) return { meta: {}, body: raw };
  const meta = Object.fromEntries(
    m[1].split("\n").map((l) => {
      const i = l.indexOf(":");
      return [l.slice(0, i).trim(), l.slice(i + 1).trim().replace(/^"(.*)"$/, "$1")];
    }),
  );
  return { meta, body: raw.slice(m[0].length) };
}

function render(raw) {
  const { meta, body } = frontMatter(raw);
  const { md, toc } = markdown();
  const html = md.parse(body);
  const title = meta.title || /^#\s+(.+)$/m.exec(body)?.[1] || "Aevora";
  const firstPara = body.split("\n\n").find((p) => p.trim() && !/^(#|!|\||```|>|<|-)/.test(p.trim()));
  const description = meta.description || (firstPara ?? "").replace(/[*_`\[\]]|\(.*?\)/g, "").trim().slice(0, 180);
  const text = body.replace(/```[\s\S]*?```/g, " ").replace(/[#*_`>|\[\]()!-]/g, " ").replace(/\s+/g, " ").trim();
  return { meta, html, toc, title, description, text };
}

// ── Layout ───────────────────────────────────────────────────────────────
const esc = (s) => String(s).replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;").replace(/"/g, "&quot;");

export function layout({ title, description, body, path, lang = "en", wide = false }) {
  const full = title === "Aevora" ? "Aevora: an operating system that forms around you" : `${title} · Aevora`;
  const dir = lang === "he" ? "rtl" : "ltr";
  const nav = [
    ["/#product", lang === "he" ? "המוצר" : "Product"],
    ["/guide/", lang === "he" ? "מדריך" : "Guide"],
    ["/docs/", lang === "he" ? "למפתחים" : "Docs"],
    ["/kb/", lang === "he" ? "עזרה" : "Help"],
    ["/screenshots/", lang === "he" ? "צילומי מסך" : "Screenshots"],
  ];
  return `<!doctype html>
<html lang="${lang}" dir="${dir}">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1, viewport-fit=cover">
<title>${esc(full)}</title>
<meta name="description" content="${esc(description)}">
<meta property="og:title" content="${esc(full)}">
<meta property="og:description" content="${esc(description)}">
<meta property="og:image" content="/img/hero.webp">
<meta name="theme-color" content="#070a18">
<link rel="icon" href="/favicon.svg" type="image/svg+xml">
<link rel="stylesheet" href="/assets/style.css?v=${VERSION}">
${lang === "en" ? '<link rel="alternate" hreflang="he" href="/he/">' : '<link rel="alternate" hreflang="en" href="/">'}
</head>
<body class="${wide ? "wide" : ""}">
<a class="skip" href="#main">${lang === "he" ? "דלג לתוכן" : "Skip to content"}</a>
<header class="site-header">
  <div class="bar">
    <a class="brand" href="${lang === "he" ? "/he/" : "/"}"><span class="mark" aria-hidden="true">◆</span> Aevora</a>
    <nav aria-label="Main">${nav.map(([h, t]) => `<a href="${h}"${path.startsWith(h) && h !== "/#product" ? ' aria-current="page"' : ""}>${t}</a>`).join("")}</nav>
    <div class="actions">
      <a class="lang" href="${lang === "he" ? "/" : "/he/"}" hreflang="${lang === "he" ? "en" : "he"}">${lang === "he" ? "English" : "עברית"}</a>
      <a class="btn primary" href="${APP_URL}">${lang === "he" ? "פתיחת Aevora" : "Open Aevora"}</a>
    </div>
  </div>
</header>
<main id="main">
${body}
</main>
<footer class="site-footer">
  <div class="cols">
    <div><a class="brand" href="/"><span class="mark" aria-hidden="true">◆</span> Aevora</a><p class="dim">An operating system that forms around you.<br>Version ${VERSION}.</p></div>
    <div><b>Product</b><a href="/#product">Overview</a><a href="/screenshots/">Screenshots</a><a href="/changelog/">Changelog</a><a href="${APP_URL}">Open Aevora</a></div>
    <div><b>Learn</b><a href="/guide/">User guide</a><a href="/kb/">Help &amp; FAQ</a><a href="/kb/faq/">FAQ</a></div>
    <div><b>Build</b><a href="/docs/apps/">App SDK</a><a href="/docs/deploy/">Deploy your own</a><a href="/docs/architecture/">Architecture</a><a href="/docs/kernel/">Kernel</a></div>
  </div>
</footer>
<script src="/assets/site.js?v=${VERSION}" defer></script>
</body>
</html>`;
}

function articlePage({ doc, section, sidebar, prev, next }) {
  const side = sidebar
    .map((g) => `<div class="side-group"><b>${g.title}</b>${g.items.map((i) => `<a href="${i.url}"${i.url === doc.url ? ' aria-current="page"' : ""}>${i.nav}</a>`).join("")}</div>`)
    .join("");
  const toc = doc.toc.length > 2 ? `<nav class="toc" aria-label="On this page"><b>On this page</b>${doc.toc.map((t) => `<a href="#${t.id}">${t.text}</a>`).join("")}</nav>` : "";
  const pn = `<nav class="prevnext">${prev ? `<a href="${prev.url}"><span class="dim">Previous</span>${prev.nav}</a>` : "<span></span>"}${next ? `<a class="next" href="${next.url}"><span class="dim">Next</span>${next.nav}</a>` : ""}</nav>`;
  return layout({
    title: doc.title,
    description: doc.description,
    path: doc.url,
    body: `<div class="docs">
  <aside class="sidebar" aria-label="${section}">${side}</aside>
  <article class="prose">${doc.html}${pn}</article>
  ${toc}
</div>`,
  });
}

function write(path, html) {
  const file = join(OUT, path, path.endsWith(".html") || path.endsWith(".json") ? "" : "index.html");
  mkdirSync(dirname(file), { recursive: true });
  writeFileSync(file, html);
}

// ── Build ────────────────────────────────────────────────────────────────
rmSync(OUT, { recursive: true, force: true });
mkdirSync(OUT, { recursive: true });
cpSync(join(ROOT, "public"), OUT, { recursive: true });
cpSync(join(ROOT, "src", "style.css"), join(OUT, "assets", "style.css"));
cpSync(join(ROOT, "src", "site.js"), join(OUT, "assets", "site.js"));

const load = (dir, prefix) =>
  readdirSync(join(ROOT, "content", dir))
    .filter((f) => f.endsWith(".md"))
    .sort()
    .map((f) => {
      const doc = render(readFileSync(join(ROOT, "content", dir, f), "utf8"));
      const slug = f.replace(/^\d+-/, "").replace(/\.md$/, "");
      return { ...doc, slug, url: `${prefix}${slug}/`, nav: doc.meta.nav || doc.title };
    });

const guide = load("guide", "/guide/");
const kb = load("kb", "/kb/");
const devDocs = REPO_DOCS.map((d) => {
  const doc = render(readFileSync(join(REPO, "docs", d.file), "utf8"));
  return { ...doc, slug: d.slug, url: `/docs/${d.slug}/`, nav: d.nav };
});

const sidebar = [
  { title: "User guide", items: guide },
  { title: "For developers", items: devDocs },
];
const ordered = [...guide, ...devDocs];
ordered.forEach((doc, i) => write(doc.url, articlePage({ doc, section: "Documentation", sidebar, prev: ordered[i - 1], next: ordered[i + 1] })));

// Knowledge base articles, grouped by category.
const categories = [...new Set(kb.map((a) => a.meta.category || "General"))];
const kbSidebar = categories.map((c) => ({ title: c, items: kb.filter((a) => (a.meta.category || "General") === c) }));
kb.forEach((doc) => write(doc.url, articlePage({ doc, section: "Help", sidebar: kbSidebar })));

// Index pages.
const card = (d) => `<a class="card" href="${d.url}"><b>${d.nav}</b><span class="dim">${esc(d.description)}</span></a>`;
write("/guide/", layout({
  title: "User guide", description: "Everything you can do in Aevora, step by step.", path: "/guide/",
  body: `<section class="page-head"><h1>User guide</h1><p class="lead">Everything you can do in Aevora, step by step.</p></section><section class="grid">${guide.map(card).join("")}</section>`,
}));
write("/docs/", layout({
  title: "Documentation", description: "Build apps for Aevora, run your own server, and see how it all works.", path: "/docs/",
  body: `<section class="page-head"><h1>Documentation</h1><p class="lead">Build apps for Aevora, run your own server, and see how it all fits together.</p></section><section class="grid">${devDocs.map(card).join("")}</section>
<section class="page-head small"><h2>Using Aevora</h2></section><section class="grid">${guide.slice(0, 4).map(card).join("")}</section>`,
}));
write("/kb/", layout({
  title: "Help", description: "Answers, how-tos and fixes for Aevora.", path: "/kb/",
  body: `<section class="page-head"><h1>How can we help?</h1>
<form class="search" role="search" onsubmit="return false"><label class="sr" for="q">Search help and docs</label>
<input id="q" type="search" placeholder="Search: passkeys, invite, offline, AI limits…" autocomplete="off"><div id="results" class="results" aria-live="polite"></div></form></section>
${kbSidebar.map((g) => `<section class="kb-group"><h2>${g.title}</h2><div class="grid">${g.items.map(card).join("")}</div></section>`).join("")}`,
}));

// Changelog, screenshots, home pages, 404.
const changelog = render(readFileSync(join(ROOT, "content", "changelog.md"), "utf8"));
write("/changelog/", layout({ title: "Changelog", description: changelog.description, path: "/changelog/", body: `<article class="prose solo">${changelog.html}</article>` }));
const shots = [
  ["hero.webp", "Your desktop: apps and a surface Aevora AI built, tiled side by side."],
  ["intent.webp", "The intent bar: say what you want."],
  ["forest.webp", "“Make it feel like a calm forest”: the whole system restyles."],
  ["store.webp", "The Aevora Store."],
  ["consent.webp", "Every app says what it can do, before you install it."],
  ["ai-settings.webp", "Aevora AI: no key, with an allowance you can see."],
  ["account.webp", "Aevora ID: link a device with a one-time code."],
  ["phone-habits.webp", "Habits on a phone, synced from the laptop."],
  ["phone-apps.webp", "All your apps on a phone."],
  ["kernel.webp", "Aevora Kernel: written in Rust, with windows, real fonts and a mouse."],
  ["kernel-ai.webp", "Aevora AI in the kernel: ask, and it saves a note that syncs to your other devices."],
  ["kernel-cloud.webp", "Live sync: the kernel's editor and Aevora OS in the browser, showing the same file."],
];
write("/screenshots/", layout({
  title: "Screenshots", description: "Aevora on the desktop, on a phone, and on bare metal.", path: "/screenshots/", wide: true,
  body: `<section class="page-head"><h1>Screenshots</h1><p class="lead">Aevora on the desktop, on a phone, and on bare metal.</p></section>
<section class="gallery">${shots.map(([f, c]) => `<figure class="${f.startsWith("phone") ? "tall" : ""}"><a href="/img/${f}"><img src="/img/${f}" alt="${esc(c)}" loading="lazy"></a><figcaption>${c}</figcaption></figure>`).join("")}</section>`,
}));
write("/", layout({ title: "Aevora", description: "Aevora is an AI-native operating system that runs on any device, syncs everywhere, and is yours to host.", path: "/", body: home({ appUrl: APP_URL, version: VERSION }), wide: true }));
write("/he/", layout({ title: "Aevora", description: "Aevora: מערכת הפעלה שמתהווה סביבך. רצה בכל מכשיר, מסתנכרנת, עם בינה מלאכותית מובנית.", path: "/he/", lang: "he", body: homeHe({ appUrl: APP_URL }), wide: true }));
write("/404.html", layout({ title: "Not found", description: "This page doesn't exist.", path: "/404", body: `<section class="page-head"><h1>That page isn't here</h1><p class="lead">Try the <a href="/guide/">guide</a>, <a href="/kb/">help</a> or the <a href="/">home page</a>.</p></section>` }));

// Search index for the help page.
const index = [...kb.map((d) => ({ ...d, kind: "Help" })), ...guide.map((d) => ({ ...d, kind: "Guide" })), ...devDocs.map((d) => ({ ...d, kind: "Docs" }))].map((d) => ({
  title: d.title, url: d.url, kind: d.kind, description: d.description, text: d.text.slice(0, 4000),
}));
write("/search.json", JSON.stringify(index));

// Sitemap.
const urls = ["/", "/he/", "/guide/", "/docs/", "/kb/", "/screenshots/", "/changelog/", ...ordered.map((d) => d.url), ...kb.map((d) => d.url)];
write("/sitemap.txt", urls.join("\n") + "\n");

console.log(`◆ built ${urls.length} pages → ${OUT}`);
if (!existsSync(join(OUT, "img", "hero.webp"))) throw new Error("missing screenshots in site/public/img");
