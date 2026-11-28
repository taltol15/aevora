// Small enhancements: mobile menu and help search. The site works without them.
(() => {
  const bar = document.querySelector(".site-header .bar");
  const nav = bar && bar.querySelector("nav");
  if (nav) {
    const toggle = document.createElement("button");
    toggle.className = "menu-toggle";
    toggle.type = "button";
    toggle.setAttribute("aria-label", "Menu");
    toggle.setAttribute("aria-expanded", "false");
    toggle.textContent = "☰";
    toggle.addEventListener("click", () => {
      const open = nav.classList.toggle("open");
      toggle.setAttribute("aria-expanded", String(open));
    });
    bar.appendChild(toggle);
  }

  const input = document.getElementById("q");
  const out = document.getElementById("results");
  if (!input || !out) return;
  let index = null;
  const load = () => (index ??= fetch("/search.json").then((r) => r.json()).catch(() => []));
  const esc = (s) => s.replace(/[&<>"]/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;" })[c]);
  input.addEventListener("focus", load);
  input.addEventListener("input", async () => {
    const q = input.value.trim().toLowerCase();
    if (q.length < 2) { out.innerHTML = ""; return; }
    const words = q.split(/\s+/);
    const docs = await load();
    const scored = docs
      .map((d) => {
        const title = d.title.toLowerCase(), body = (d.description + " " + d.text).toLowerCase();
        let score = 0;
        for (const w of words) {
          if (title.includes(w)) score += 5;
          if (body.includes(w)) score += 1;
          else if (!title.includes(w)) return null;
        }
        return { d, score };
      })
      .filter(Boolean)
      .sort((a, b) => b.score - a.score)
      .slice(0, 8);
    out.innerHTML = scored.length
      ? scored.map(({ d }) => `<a href="${d.url}"><span class="kind">${d.kind}</span>${esc(d.title)}<span class="snip">${esc(d.description)}</span></a>`).join("")
      : `<p class="dim">Nothing found for “${esc(input.value)}”. Try fewer words.</p>`;
  });
})();
