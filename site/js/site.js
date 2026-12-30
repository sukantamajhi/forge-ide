// Bracer website. Everything here is an extra: the pages read and navigate without it.

const root = document.documentElement;
const systemDark = matchMedia("(prefers-color-scheme: dark)");
const calm = matchMedia("(prefers-reduced-motion: reduce)");
const isDark = () => (root.dataset.theme ? root.dataset.theme === "dark" : systemDark.matches);

// ---------- Theme button ----------
// Two states: the system's scheme (nothing saved) and its opposite (saved until switched back).
(function themeButton() {
  const button = document.querySelector(".theme-btn");
  const label = button?.querySelector(".sr");
  const apply = (saved) => {
    if (saved === "light" || saved === "dark") root.dataset.theme = saved;
    else delete root.dataset.theme;
    show();
  };
  const show = () => {
    const dark = isDark();
    if (label) label.textContent = dark ? "Switch to the light theme" : "Switch to the dark theme";
    document.querySelectorAll('meta[name="theme-color"]').forEach((m) => { m.content = dark ? "#1a1d24" : "#eeeff2"; });
    dispatchEvent(new Event("themechange"));
  };
  button?.addEventListener("click", () => {
    const wanted = isDark() ? "light" : "dark";
    const saved = wanted === (systemDark.matches ? "dark" : "light") ? null : wanted;
    try {
      if (saved) localStorage.setItem("theme", saved);
      else localStorage.removeItem("theme");
    } catch {
      // Not remembered, but still applied to this page.
    }
    apply(saved);
  });
  addEventListener("storage", (e) => { if (e.key === "theme") apply(e.newValue); });
  systemDark.addEventListener("change", show);
  show();
})();

// ---------- Download button ----------
// Offer Linux visitors the Linux instructions. Phones keep the Windows link; there is nothing to install on them.
(function downloadForSystem() {
  const agent = navigator.userAgent;
  if (!/Linux/.test(agent) || /Android/.test(agent)) return;
  document.querySelectorAll("[data-download]").forEach((link) => {
    link.href = "/install/#linux";
    link.querySelector("span").textContent = link.dataset.download;
  });
})();

// The install command always names the address this page came from.
document.querySelectorAll("[data-install]").forEach((code) => {
  code.textContent = `curl -fsSL ${location.origin}/install.sh | sh`;
});

// ---------- Views of the editor (tabs) ----------
document.querySelectorAll("[role=tablist]").forEach((list) => {
  const tabs = [...list.querySelectorAll("[role=tab]")];
  const panels = tabs.map((tab) => document.getElementById(tab.getAttribute("aria-controls")));
  const pick = (n, focus) => {
    tabs.forEach((tab, i) => {
      tab.setAttribute("aria-selected", String(i === n));
      tab.tabIndex = i === n ? 0 : -1;
      panels[i].classList.toggle("is-on", i === n);
    });
    if (focus) tabs[n].focus();
  };
  tabs.forEach((tab, i) => tab.addEventListener("click", () => pick(i)));
  list.addEventListener("keydown", (e) => {
    const at = tabs.indexOf(document.activeElement);
    const to = { ArrowRight: (at + 1) % tabs.length, ArrowLeft: (at - 1 + tabs.length) % tabs.length, Home: 0, End: tabs.length - 1 }[e.key];
    if (at < 0 || to === undefined) return;
    e.preventDefault();
    pick(to, true);
  });
});

// ---------- Command filter ----------
document.querySelectorAll(".finder").forEach((finder) => {
  const input = finder.querySelector("input");
  const none = finder.querySelector(".none");
  const count = finder.querySelector("[role=status]");
  const rows = [...finder.querySelectorAll("li")].map((li) => {
    const name = li.querySelector("span");
    return { li, name, text: name.textContent, all: li.textContent.toLowerCase().replace(/\s+/g, " ") };
  });
  input.addEventListener("input", () => {
    const q = input.value.trim().toLowerCase();
    let shown = 0;
    for (const row of rows) {
      const hit = row.all.includes(q);
      row.li.hidden = !hit;
      if (!hit) continue;
      shown += 1;
      const at = q ? row.text.toLowerCase().indexOf(q) : -1;
      if (at < 0) { row.name.textContent = row.text; continue; }
      const mark = document.createElement("mark");
      mark.textContent = row.text.slice(at, at + q.length);
      row.name.replaceChildren(row.text.slice(0, at), mark, row.text.slice(at + q.length));
    }
    none.hidden = shown > 0;
    count.textContent = q ? `${shown} ${shown === 1 ? "command" : "commands"}` : "";
  });
});

// ---------- Copy buttons ----------
document.querySelectorAll(".copy").forEach((button) => {
  let timer;
  button.addEventListener("click", async () => {
    const code = button.parentElement.querySelector("code");
    try {
      await navigator.clipboard.writeText(code.textContent);
      button.textContent = "Copied";
    } catch {
      // No clipboard access: select the command so Ctrl+C takes it.
      getSelection().selectAllChildren(code);
      button.textContent = "Press Ctrl+C";
    }
    clearTimeout(timer);
    timer = setTimeout(() => { button.textContent = "Copy"; }, 2500);
  });
});

// ---------- Outline ----------
(function outline() {
  const box = document.querySelector(".outline");
  if (!box) return;
  const wide = matchMedia("(min-width: 64rem)");
  const fit = () => { box.open = wide.matches; };
  wide.addEventListener("change", fit);
  fit();
  const links = [...box.querySelectorAll("a")];
  const heads = links.map((a) => document.getElementById(a.hash.slice(1)));
  links.forEach((a) => a.addEventListener("click", () => { if (!wide.matches) box.open = false; }));

  let current = null;
  const mark = () => {
    const line = innerHeight * 0.3;
    let n = 0;
    heads.forEach((h, i) => { if (h.getBoundingClientRect().top <= line) n = i; });
    if (scrollY + innerHeight >= root.scrollHeight - 2) n = heads.length - 1;
    if (links[n] === current) return;
    current?.removeAttribute("aria-current");
    current = links[n];
    current.setAttribute("aria-current", "location");
    // Keep the current entry in sight when the outline itself scrolls. Never scrolls the page.
    if (wide.matches && box.scrollHeight > box.clientHeight) box.scrollTop = current.offsetTop - box.clientHeight / 2;
  };
  let queued = false;
  addEventListener("scroll", () => {
    if (queued) return;
    queued = true;
    requestAnimationFrame(() => { queued = false; mark(); });
  }, { passive: true });
  mark();
})();

// ---------- Minimap ----------
// A real one: it is drawn from the text of this page, line by line, in the editor's syntax colours. Click or drag to scroll.
(function minimap() {
  const main = document.querySelector("main");
  const wide = matchMedia("(min-width: 85rem)");
  const map = document.createElement("div");
  map.className = "map";
  map.setAttribute("aria-hidden", "true");
  const canvas = document.createElement("canvas");
  const slider = document.createElement("i");
  map.append(canvas, slider);
  document.body.append(map);

  const COLOURS = [["h1, h2", "--keyword"], ["h3, dt", "--function"], ["a", "--function"], ["code, pre", "--member"], ["kbd, .keys", "--type"], ["dd, p, li", "--dim"]];
  let scale = 0;

  const colour = (name) => {
    const probe = document.createElement("i");
    probe.style.color = `var(${name})`;
    map.append(probe);
    const value = getComputedStyle(probe).color;
    probe.remove();
    return value;
  };

  const draw = () => {
    if (!wide.matches) return;
    const width = map.clientWidth;
    const from = main.getBoundingClientRect();
    scale = (width - 16) / from.width;
    const height = Math.ceil(root.scrollHeight * scale);
    const dpr = Math.min(devicePixelRatio || 1, 2);
    canvas.width = width * dpr;
    canvas.height = height * dpr;
    canvas.style.width = `${width}px`;
    canvas.style.height = `${height}px`;
    const pen = canvas.getContext("2d");
    pen.scale(dpr, dpr);
    const box = (r, h) => pen.fillRect(8 + (r.left - from.left) * scale, (r.top + scrollY) * scale + (r.height * scale - h) / 2, Math.max(r.width * scale, 1), h);

    pen.globalAlpha = 0.18;
    pen.fillStyle = colour("--text");
    main.querySelectorAll(".frame, .finder").forEach((el) => { const r = el.getBoundingClientRect(); if (r.height) box(r, r.height * scale); });
    pen.globalAlpha = 1;
    pen.fillStyle = colour("--button");
    main.querySelectorAll(".btn-main").forEach((el) => { const r = el.getBoundingClientRect(); if (r.height) box(r, r.height * scale); });

    pen.globalAlpha = 0.75;
    const range = document.createRange();
    const walker = document.createTreeWalker(main, NodeFilter.SHOW_TEXT);
    const fills = COLOURS.map(([sel, name]) => [sel, colour(name)]);
    const plain = colour("--text");
    while (walker.nextNode()) {
      const node = walker.currentNode;
      if (!node.data.trim() || node.parentElement.closest(".sr, .btn, .finder ul")) continue;
      const hit = fills.find(([sel]) => node.parentElement.closest(sel));
      pen.fillStyle = hit ? hit[1] : plain;
      range.selectNodeContents(node);
      for (const r of range.getClientRects()) if (r.width > 1) box(r, Math.max(1, r.height * scale * 0.55));
    }
    follow();
  };

  // As in the editor: a map taller than the window slides along with the page.
  const offset = () => Math.max(0, root.scrollHeight * scale - map.clientHeight) * (scrollY / Math.max(1, root.scrollHeight - innerHeight));
  const follow = () => {
    if (!wide.matches || !scale) return;
    const up = offset();
    canvas.style.transform = `translateY(${-up}px)`;
    slider.style.height = `${innerHeight * scale}px`;
    slider.style.transform = `translateY(${scrollY * scale - up}px)`;
  };

  let timer;
  const redraw = () => { clearTimeout(timer); timer = setTimeout(draw, 120); };
  new ResizeObserver(redraw).observe(main);
  addEventListener("themechange", redraw);
  wide.addEventListener("change", redraw);
  document.fonts?.ready.then(redraw);
  addEventListener("scroll", follow, { passive: true });

  // Dragging the slider keeps it under the pointer; a press elsewhere jumps there first.
  let grab = null;
  const travel = () => (map.clientHeight >= root.scrollHeight * scale ? scale : (map.clientHeight - innerHeight * scale) / Math.max(1, root.scrollHeight - innerHeight));
  map.addEventListener("pointerdown", (e) => {
    if (e.button !== 0) return;
    e.preventDefault();
    if (e.target !== slider) {
      const y = (e.clientY - map.getBoundingClientRect().top + offset()) / scale;
      scrollTo({ top: y - innerHeight / 2, behavior: calm.matches ? "instant" : "smooth" });
      return;
    }
    grab = { y: e.clientY, top: scrollY };
    map.setPointerCapture(e.pointerId);
  });
  map.addEventListener("pointermove", (e) => { if (grab) scrollTo({ top: grab.top + (e.clientY - grab.y) / travel(), behavior: "instant" }); });
  const drop = () => { grab = null; };
  map.addEventListener("pointerup", drop);
  map.addEventListener("pointercancel", drop);
})();
