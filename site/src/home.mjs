// The home page, in English and Hebrew.

const prompts = [
  "open notes and terminal, then tile the windows",
  "make it feel like a calm forest at night",
  "plan my week as a checklist",
  "תכין לי לוח הרגלים יומי",
  "timer 25 minutes",
  "I need a habit tracker",
];

const ecosystem = [
  ["OS", "Windows, dock and intent bar that adapt from laptop to phone.", "live"],
  ["AI", "Built-in assistant that acts through safe system actions.", "live"],
  ["ID", "One identity, passkeys instead of passwords, an encrypted key vault.", "live"],
  ["Sync", "Files, looks, spaces and apps follow you, even offline.", "live"],
  ["Cloud", "Your own server: one service and a database.", "live"],
  ["Store", "Sandboxed apps that show their permissions before you install.", "live"],
  ["Workspace", "Notes, files and a terminal, on every device.", "live"],
  ["Kernel", "A from-scratch Rust kernel with capability-based security.", "growing"],
];

export function home({ appUrl, version }) {
  return `
<section class="hero">
  <div class="hero-text">
    <p class="eyebrow">Aevora ${version}</p>
    <h1>An operating system that forms around you.</h1>
    <p class="lead">No start menu. Say what you want: Aevora opens it, restyles itself, or builds it for you. It runs in any browser, follows you from your laptop to your phone, and lives on a server you control.</p>
    <div class="cta">
      <a class="btn primary big" href="${appUrl}">Open Aevora</a>
      <a class="btn big" href="/guide/getting-started/">Get started</a>
    </div>
    <ul class="facts"><li>Any device, any browser</li><li>Works offline</li><li>No passwords</li><li>Self-hosted</li></ul>
  </div>
  <figure class="screen"><img src="/img/hero.webp" alt="The Aevora desktop: a habit tracker, a focus timer and a weekly dashboard built by Aevora AI, tiled side by side" width="1920" height="1200"></figure>
</section>

<section id="product" class="feature">
  <div class="feature-text">
    <p class="eyebrow">The intent bar</p>
    <h2>Say it. It happens.</h2>
    <p>Press <kbd>Ctrl K</kbd> and type, in English, Hebrew or any other language. Aevora opens and arranges apps, changes its whole look, saves notes and sets timers. When the answer has structure, you get a live <b>surface</b> (stats, charts, checklists) instead of a wall of text.</p>
    <div class="chips">${prompts.map((p) => `<span class="chip" dir="auto">${p}</span>`).join("")}</div>
    <a class="more" href="/guide/intent-bar/">How the intent bar works →</a>
  </div>
  <figure class="screen"><img src="/img/intent.webp" alt="The intent bar open over the desktop" loading="lazy"></figure>
</section>

<section class="feature flip">
  <div class="feature-text">
    <p class="eyebrow">Personal</p>
    <h2>Make it yours with a sentence.</h2>
    <p>“Make it feel like a calm forest.” Colors, wallpaper, glass, corners and type change together, and apps follow along. Save a look and its windows as a <b>space</b> (Morning, Work, Evening) and switch with a word.</p>
    <a class="more" href="/guide/windows-and-spaces/">Themes and spaces →</a>
  </div>
  <figure class="screen"><img src="/img/forest.webp" alt="Aevora in the Forest theme" loading="lazy"></figure>
</section>

<section class="feature phones">
  <div class="feature-text">
    <p class="eyebrow">Aevora ID + Sync</p>
    <h2>One space, every device.</h2>
    <p>Sign in with your fingerprint or face. There's no password to forget. Your files, look, spaces and apps appear on every device and stay in sync live. Work offline, and when you reconnect, edits from every device merge, even in the same note.</p>
    <a class="more" href="/guide/id-and-sync/">Aevora ID and sync →</a>
  </div>
  <div class="phone-pair">
    <figure class="phone"><img src="/img/phone-habits.webp" alt="The Habits app on a phone" loading="lazy"></figure>
    <figure class="phone"><img src="/img/phone-apps.webp" alt="All apps on a phone" loading="lazy"></figure>
  </div>
</section>

<section class="feature flip">
  <div class="feature-text">
    <p class="eyebrow">Aevora Store</p>
    <h2>Apps you can actually trust.</h2>
    <p>Every app runs in a sealed sandbox and tells you exactly what it can do before you install it: save its own data, read your files, use your AI, reach one named website. Anything it didn't ask for, it can't do. Every package is signed and checked before each launch.</p>
    <a class="more" href="/kb/app-permissions/">How apps are kept safe →</a>
  </div>
  <figure class="screen"><img src="/img/consent.webp" alt="An app's permissions shown before install" loading="lazy"></figure>
</section>

<section class="feature">
  <div class="feature-text">
    <p class="eyebrow">Aevora AI</p>
    <h2>AI included, with limits you can see.</h2>
    <p>Signed in, you have AI: no key, no extra subscription. Quick tasks use a fast model and the intent bar a stronger one. Everyone sees their daily allowance; the owner sets the budget for the whole server. Prefer your own provider? Bring Anthropic, OpenAI or a local model.</p>
    <a class="more" href="/guide/aevora-ai/">About Aevora AI →</a>
  </div>
  <figure class="screen"><img src="/img/ai-settings.webp" alt="Aevora AI settings with usage" loading="lazy"></figure>
</section>

<section class="feature flip kernel">
  <div class="feature-text">
    <p class="eyebrow">Aevora Kernel</p>
    <h2>Down to the metal.</h2>
    <p>Underneath, a new kernel is growing, written from scratch in Rust. It boots on PC firmware (BIOS and UEFI), runs programs in their own protected memory, switches between them every 10 ms, keeps files on its own file system, gets online by itself (TLS included), shows programs in windows you drag with the mouse, syncs live with your Aevora ID, has Aevora AI built in, has its own text editor, and talks to hardware through drivers that run as services. Its security is built on <b>capabilities</b>: a program can only use what it was handed, and rights can only shrink. It's the same principle as app permissions, at the lowest level.</p>
    <a class="more" href="/docs/kernel/">Inside the kernel →</a>
  </div>
  <figure class="screen"><img src="/img/kernel.webp" alt="The Aevora Kernel shell" loading="lazy"></figure>
</section>

<section class="ecosystem">
  <h2>One ecosystem</h2>
  <div class="eco-grid">${ecosystem
    .map(([n, d, s]) => `<div class="eco"><b><span class="mark" aria-hidden="true">◆</span> Aevora ${n}</b><span class="dim">${d}</span><span class="status ${s}">${s === "live" ? "Available" : "In development"}</span></div>`)
    .join("")}</div>
</section>

<section class="band">
  <div>
    <h2>Run your own Aevora.</h2>
    <p>One service and a database. Deploy to Railway in about ten minutes, or <code>docker compose up</code> on any machine. Invite your family or team, and set the AI budget yourself.</p>
  </div>
  <div class="cta"><a class="btn primary big" href="/docs/deploy/">Deploy guide</a><a class="btn big" href="/docs/apps/">Build an app</a></div>
</section>`;
}

export function homeHe({ appUrl }) {
  const he = [
    ["שורת הכוונה", "אומרים מה רוצים, ו־Aevora עושה: פותחת ומסדרת אפליקציות, משנה את כל המראה, שומרת פתקים, מפעילה טיימרים, ובונה תצוגות חיות עם נתונים, גרפים ורשימות. בעברית, באנגלית ובכל שפה.", "/img/intent.webp"],
    ["Aevora ID וסנכרון", "נכנסים עם טביעת אצבע או זיהוי פנים, בלי סיסמה. הקבצים, המראה, המרחבים והאפליקציות שלך זהים בכל מכשיר. אפשר לעבוד גם בלי אינטרנט, והשינויים מתמזגים כשהחיבור חוזר, גם באותו פתק.", "/img/phone-habits.webp"],
    ["חנות האפליקציות", "כל אפליקציה רצה בבידוד מלא ומציגה מראש בדיוק מה היא יכולה לעשות. מה שלא ביקשה ואישרת, היא פשוט לא יכולה. כל חבילה חתומה ונבדקת לפני כל הפעלה.", "/img/consent.webp"],
    ["Aevora AI", "בינה מלאכותית כלולה בחשבון, בלי מפתח ובלי מנוי נוסף. משימות קטנות עוברות למודל מהיר ושורת הכוונה למודל חזק. כל אחד רואה את המכסה היומית שלו, והבעלים קובע את התקציב.", "/img/ai-settings.webp"],
    ["Aevora Kernel", "מתחת לכל זה נבנית ליבת מערכת הפעלה חדשה, כתובה מאפס ב־Rust. היא עולה על מחשבים (BIOS ו־UEFI), מריצה תוכניות כל אחת בזיכרון מוגן משלה, מחליפה ביניהן כל 10 אלפיות שנייה, שומרת קבצים במערכת קבצים משלה, מתחברת לרשת (כולל TLS), מציגה תוכניות בחלונות שגוררים עם העכבר, מסתנכרנת בזמן אמת עם ה־Aevora ID שלך, יש בה Aevora AI מובנה, יש לה עורך טקסט משלה, ומדברת עם החומרה דרך דרייברים שרצים כשירותים. האבטחה מבוססת יכולות (capabilities): תוכנית יכולה להשתמש רק במה שקיבלה. אותו עיקרון כמו הרשאות האפליקציות, ברמה הכי נמוכה.", "/img/kernel.webp"],
  ];
  return `
<section class="hero" dir="rtl">
  <div class="hero-text">
    <p class="eyebrow">Aevora</p>
    <h1>מערכת הפעלה שמתהווה סביבך.</h1>
    <p class="lead">אין תפריט התחל. אומרים מה רוצים, ו־Aevora פותחת, מעצבת את עצמה מחדש או בונה את זה בשבילך. היא רצה בכל דפדפן, עוברת איתך מהמחשב לטלפון, ויושבת על שרת שבשליטתך.</p>
    <div class="cta">
      <a class="btn primary big" href="${appUrl}">פתיחת Aevora</a>
      <a class="btn big" href="/guide/getting-started/">איך מתחילים (באנגלית)</a>
    </div>
    <ul class="facts"><li>כל מכשיר, כל דפדפן</li><li>עובדת בלי אינטרנט</li><li>בלי סיסמאות</li><li>בשרת שלך</li></ul>
  </div>
  <figure class="screen"><img src="/img/hero.webp" alt="שולחן העבודה של Aevora" width="1920" height="1200"></figure>
</section>
${he
  .map(
    ([h, p, img], i) => `<section class="feature${i % 2 ? " flip" : ""}" dir="rtl">
  <div class="feature-text"><h2>${h}</h2><p>${p}</p></div>
  <figure class="${img.includes("phone") ? "phone solo-phone" : "screen"}"><img src="${img}" alt="${h}" loading="lazy"></figure>
</section>`,
  )
  .join("")}
<section class="band" dir="rtl">
  <div><h2>להריץ Aevora משלך</h2><p>שירות אחד ומסד נתונים. פריסה ל־Railway בכעשר דקות, או <code>docker compose up</code> על כל מחשב.</p></div>
  <div class="cta"><a class="btn primary big" href="/docs/deploy/">מדריך הפריסה (באנגלית)</a></div>
</section>`;
}
