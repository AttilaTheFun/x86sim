#!/usr/bin/env node
// The hub's accessibility in a real browser (headless Chrome over the DevTools protocol; Node's own WebSocket, no
// packages), against a private x86sim-serve with stopped fake devices of every type. People with assistive technology
// and AI agents both drive the hub through what Chrome exposes, so every page and dialog is checked on Chrome's own
// accessibility tree, in light and dark and at phone width, against WCAG 2.2 A/AA:
//   - every control has a name, and no two controls on a page share role and name (4.1.2, 2.4.6)
//   - a page title per route, one h1, no skipped heading level, main / navigation / banner landmarks (2.4.2, 1.3.1)
//   - text contrast 4.5:1 (3:1 large), control borders and focus rings 3:1 (1.4.3, 1.4.11)
//   - pointer targets at least 24 × 24 CSS px (2.5.8), no horizontal scroll at 320 px (1.4.10)
//   - every control reachable by Tab, its focus visible and not hidden (2.1.1, 2.4.7, 2.4.11)
//   - dialogs: named, modal, focus moves in and comes back, Esc closes (2.4.3, 2.1.2)
//   - status messages in a live region (4.1.3); motion off when reduced motion is asked for (2.3.3)
// It never touches a real device.
//
//   node tests/hub-web/a11y.mjs [--shots DIR] [--only light-1280-devices,...]
// X86SIM_SERVE, X86SIM_BROWSER, X86SIM_TEST_TMP: as tests/hub-web/run.mjs.
import { spawn } from "node:child_process";
import { mkdtempSync, existsSync, readFileSync, writeFileSync, mkdirSync, rmSync, symlinkSync } from "node:fs";
import { join, dirname } from "node:path";
import { tmpdir } from "node:os";
import { fileURLToPath } from "node:url";
import { makeFakeDevices } from "./fakedevices.mjs";

const X = join(dirname(fileURLToPath(import.meta.url)), "../..");
const arg = (n) => (process.argv.includes(n) ? process.argv[process.argv.indexOf(n) + 1] : null);
const shots = arg("--shots");
const only = arg("--only")?.split(",");
const serve = [process.env.X86SIM_SERVE, join(X, "tools/launcher/target/release/x86sim-serve"), process.env.CARGO_TARGET_DIR && join(process.env.CARGO_TARGET_DIR, "release/x86sim-serve")].find((p) => p && existsSync(p));
if (!serve) { console.error("hub-a11y: x86sim-serve is not built (cd tools/launcher && cargo build --release)"); process.exit(2); }
const browser = [process.env.X86SIM_BROWSER, "/usr/bin/chromium", "/usr/bin/chromium-browser", "/usr/bin/google-chrome-stable", "/usr/bin/google-chrome"].find((p) => p && existsSync(p));
if (!browser) { console.error("hub-a11y: no Chrome / Chromium (X86SIM_BROWSER)"); process.exit(2); }

const T = mkdtempSync(join(process.env.X86SIM_TEST_TMP || tmpdir(), "x86sim-huba11y-"));
for (const d of ["root/var", "root/runtimes", "rt", "cfg", "state", "scratch", "chrome"]) mkdirSync(join(T, d), { recursive: true });
symlinkSync(join(X, "cli"), join(T, "root/cli"));
makeFakeDevices(join(T, "root"));
// their versions are on this computer (instance.rs looks for the dyld cache): Start shows, as on a real host
for (const rt of ["ios-27.2-24B8117-arm64", "tvos-27.2-24K150-arm64", "watchos-27.2-24S118-arm64", "xros-27.2-24N120-arm64"]) {
  const d = join(T, "root/runtimes", rt, "RuntimeRoot/System/Library/Caches/com.apple.dyld");
  mkdirSync(d, { recursive: true });
  writeFileSync(join(d, "dyld_sim_shared_cache_arm64"), "");
}
// one that is not (the Duo's runtime): a "Not installed" row
const port = 7600 + Math.floor(Math.random() * 60);
const procs = [];
let failed = 0, passed = 0;
const ok = (c, what, detail) => { if (c) { passed++; console.log("  ok   " + what); } else { failed++; console.log("  FAIL " + what + (detail ? "\n         " + [].concat(detail).slice(0, 12).join("\n         ") : "")); } };
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
function cleanup() { for (const p of procs) try { process.kill(p.pid, "SIGTERM"); } catch {} }
process.on("exit", () => { cleanup(); try { rmSync(T, { recursive: true, force: true }); } catch {} });
const deadline = setTimeout(() => { console.error("hub-a11y: timed out"); cleanup(); process.exit(3); }, 480000);

const env = { ...process.env, XDG_RUNTIME_DIR: join(T, "rt"), XDG_CONFIG_HOME: join(T, "cfg"), XDG_STATE_HOME: join(T, "state"), X86SIM_ROOT: join(T, "root"), X86SIM_SCRATCH: join(T, "scratch"), X86SIM_NO_AUTO_AOT: "1" };
const srv = spawn(serve, ["run", "--listen", `127.0.0.1:${port}`], { env, stdio: ["ignore", "pipe", "pipe"] });
procs.push(srv);
const base = `http://127.0.0.1:${port}`;
for (let i = 0; i < 100; i++) { try { if ((await fetch(base + "/api/me", { headers: { "X-X86sim": "1" } })).ok) break; } catch {} await sleep(100); }
const st = JSON.parse(readFileSync(join(T, "rt/x86sim-serve.json"), "utf8"));

const chrome = spawn(browser, ["--headless=new", "--remote-debugging-port=0", `--user-data-dir=${join(T, "chrome")}`, "--no-first-run", "--no-default-browser-check", "--window-size=1280,860", "--force-prefers-no-reduced-motion", "about:blank"], { stdio: ["ignore", "ignore", "pipe"] });
procs.push(chrome);
let wsUrl = null;
for (let i = 0; i < 100 && !wsUrl; i++) {
  await sleep(100);
  try { const [p] = readFileSync(join(T, "chrome/DevToolsActivePort"), "utf8").split("\n"); const list = await (await fetch(`http://127.0.0.1:${p}/json/list`)).json(); wsUrl = list.find((t) => t.type === "page")?.webSocketDebuggerUrl; } catch {}
}
if (!wsUrl) { console.error("hub-a11y: Chrome did not start"); process.exit(3); }
const ws = new WebSocket(wsUrl);
await new Promise((r) => (ws.onopen = r));
let id = 0;
const waiting = new Map(), consoleErrors = [];
ws.onmessage = (m) => {
  const j = JSON.parse(m.data);
  if (j.id && waiting.has(j.id)) { waiting.get(j.id)(j); waiting.delete(j.id); }
  if (j.method === "Runtime.exceptionThrown") consoleErrors.push(j.params.exceptionDetails.exception?.description || j.params.exceptionDetails.text);
  if (j.method === "Log.entryAdded" && j.params.entry.level === "error" && !/favicon/.test(j.params.entry.text)) consoleErrors.push(j.params.entry.text);
};
const cdp = (method, params = {}) => new Promise((r) => { const n = ++id; waiting.set(n, r); ws.send(JSON.stringify({ id: n, method, params })); });
const ev = async (expr) => { const r = await cdp("Runtime.evaluate", { expression: expr, awaitPromise: true, returnByValue: true }); if (r.result?.exceptionDetails) throw new Error("page: " + (r.result.exceptionDetails.exception?.description || r.result.exceptionDetails.text)); return r.result?.result?.value; };
const waitFor = async (expr, ms = 8000) => { const t = Date.now(); while (Date.now() - t < ms) { if (await ev(expr).catch(() => false)) return true; await sleep(100); } return false; };
const KEYS = { Tab: 9, Escape: 27, Enter: 13 };
// Enter carries its text (as a real key press does): a button's activation needs it
const key = async (k, mods = 0) => { for (const type of ["keyDown", "keyUp"]) await cdp("Input.dispatchKeyEvent", { type, key: k, code: k, modifiers: mods, windowsVirtualKeyCode: KEYS[k] || 0, text: type === "keyDown" && k === "Enter" ? "\r" : undefined }); };
const vp = (w, h) => cdp("Emulation.setDeviceMetricsOverride", { width: w, height: h, deviceScaleFactor: 1, mobile: false });
const theme = (t) => cdp("Emulation.setEmulatedMedia", { features: [{ name: "prefers-color-scheme", value: t }, { name: "prefers-reduced-motion", value: "no-preference" }] });
const shot = async (name) => { if (!shots) return; mkdirSync(shots, { recursive: true }); const r = await cdp("Page.captureScreenshot", { format: "png" }); writeFileSync(join(shots, name + ".png"), Buffer.from(r.result.data, "base64")); };
await cdp("Runtime.enable"); await cdp("Log.enable"); await cdp("Page.enable"); await cdp("Accessibility.enable"); await cdp("DOM.enable");

// ---- Chrome's accessibility tree, as an agent or a screen reader gets it
const INTERACTIVE = new Set(["button", "link", "textbox", "searchbox", "combobox", "checkbox", "switch", "radio", "slider", "spinbutton", "tab", "menuitem", "menuitemcheckbox", "menuitemradio", "option", "listbox", "treeitem", "DisclosureTriangle"]);
async function tree() {
  const { result } = await cdp("Accessibility.getFullAXTree", {});
  const nodes = result.nodes;
  const by = new Map(nodes.map((n) => [n.nodeId, n]));
  const prop = (n, k) => n.properties?.find((p) => p.name === k)?.value?.value;
  const out = [];
  const walk = (n, ctx) => {
    const role = n.role?.value;
    const c = { ...ctx };
    if (!n.ignored) {
      if (role === "dialog" || role === "alertdialog") c.dialog = n.name?.value || "(dialog)";
      if (role === "MenuListPopup" || role === "listbox") c.popup = true;
      out.push({ role, name: (n.name?.value || "").trim(), desc: n.description?.value || "", level: prop(n, "level"), focusable: prop(n, "focusable"), disabled: prop(n, "disabled"), hidden: prop(n, "hidden"), modal: prop(n, "modal"), live: prop(n, "live"), node: n.backendDOMNodeId, ...c });
    }
    for (const ch of n.childIds || []) { const cn = by.get(ch); if (cn) walk(cn, c); }
  };
  walk(nodes[0], {});
  return out;
}
const fmtNode = (n) => `${n.role} "${n.name}"`;

// ---- in the page: contrast, targets, reflow, focus rings (computed styles; WCAG's formulas)
const PAGE_LIB = `window.__a11y = (() => {
  const parse = (c) => { const m = c.match(/rgba?\\(([^)]+)\\)/); if (m) { const p = m[1].split(/[ ,/]+/).filter(Boolean).map(Number); return [p[0], p[1], p[2], p.length > 3 ? p[3] : 1]; } const o = c.match(/oklch|oklab|color\\(/); if (o) { const cv = document.createElement('canvas'); cv.width = cv.height = 1; const x = cv.getContext('2d'); x.fillStyle = c; x.fillRect(0, 0, 1, 1); const d = x.getImageData(0, 0, 1, 1).data; return [d[0], d[1], d[2], d[3] / 255]; } return [0, 0, 0, 0]; };
  const lin = (v) => { v /= 255; return v <= 0.04045 ? v / 12.92 : Math.pow((v + 0.055) / 1.055, 2.4); };
  const lum = (c) => 0.2126 * lin(c[0]) + 0.7152 * lin(c[1]) + 0.0722 * lin(c[2]);
  const ratio = (a, b) => { const x = lum(a), y = lum(b); return (Math.max(x, y) + 0.05) / (Math.min(x, y) + 0.05); };
  const over = (top, bot) => { const a = top[3]; return [top[0] * a + bot[0] * (1 - a), top[1] * a + bot[1] * (1 - a), top[2] * a + bot[2] * (1 - a), 1]; };
  // the background under an element: its ancestors' colours composed (null where an image or canvas is under it)
  const bg = (e) => { const layers = []; for (let a = e; a; a = a.parentElement) { const cs = getComputedStyle(a); if (cs.backgroundImage !== 'none' && !/gradient/.test(cs.backgroundImage)) return null; if (a.tagName === 'CANVAS') return null; const c = parse(cs.backgroundColor); if (c[3] > 0) layers.push(c); if (c[3] >= 1) break; if (a.tagName === 'DIALOG' && a.open) break; } let col = [255, 255, 255, 1]; if (!layers.length || layers[layers.length - 1][3] < 1) col = parse(getComputedStyle(document.body).backgroundColor); for (let i = layers.length - 1; i >= 0; i--) col = over(layers[i], col); return col; };
  const visible = (e) => { const r = e.getBoundingClientRect(); if (r.width < 1 || r.height < 1) return false; const cs = getComputedStyle(e); if (cs.visibility !== 'visible' || +cs.opacity === 0) return false; for (let a = e; a; a = a.parentElement) { if (a.hidden || getComputedStyle(a).display === 'none' || (a.tagName === 'DIALOG' && !a.open)) return false; if (+getComputedStyle(a).opacity < 0.05) return false; } return r.bottom > 0 && r.right > 0 && r.top < innerHeight && r.left < innerWidth; };
  const opacity = (e) => { let o = 1; for (let a = e; a; a = a.parentElement) o *= +getComputedStyle(a).opacity; return o; };
  const disabled = (e) => !!e.closest(':disabled, [aria-disabled=true], .disabled');
  // text whose contrast is checked: an element's own text nodes
  function contrast() {
    const bad = [];
    const els = [...document.querySelectorAll('body *')].filter((e) => !['SCRIPT', 'STYLE', 'svg', 'path', 'CANVAS', 'OPTION'].includes(e.tagName) && [...e.childNodes].some((n) => n.nodeType === 3 && n.textContent.trim()) && visible(e) && !e.closest('.sr-only, .screenwrap, .axlayer, #x86sim-tip'));
    for (const e of els) {
      if (disabled(e)) continue;
      const cs = getComputedStyle(e);
      const b = bg(e); if (!b) continue;
      let fg = parse(cs.color); fg = over([fg[0], fg[1], fg[2], fg[3] * opacity(e)], b);
      const r = ratio(fg, b);
      const px = parseFloat(cs.fontSize), bold = +cs.fontWeight >= 700;
      const need = px >= 24 || (bold && px >= 18.66) ? 3 : 4.5;
      if (r + 0.005 < need) bad.push(e.tagName.toLowerCase() + ' "' + e.textContent.trim().slice(0, 30) + '" ' + r.toFixed(2) + ':1 < ' + need + ' (' + cs.color + ' on rgb(' + b.slice(0, 3).map(Math.round) + '))');
    }
    // placeholders
    for (const i of document.querySelectorAll('input[placeholder], textarea[placeholder]')) {
      if (!visible(i) || disabled(i) || i.value) continue;
      const pc = parse(getComputedStyle(i, '::placeholder').color); const b = bg(i); if (!b) continue;
      const r = ratio(over(pc, b), b); if (r + 0.005 < 4.5) bad.push('placeholder "' + i.placeholder + '" ' + r.toFixed(2) + ':1');
    }
    return [...new Set(bad)];
  }
  const CONTROLS = 'button, a[href], input:not([type=hidden]), select, textarea, summary, [role=button], [role=switch], [role=checkbox], [role=tab], [role=slider], [tabindex]:not([tabindex="-1"])';
  // 2.5.8: 24 × 24, or a 24 px circle around it touching no other target; inline links in text are exempt
  function targets() {
    const els = [...document.querySelectorAll(CONTROLS)].filter((e) => visible(e) && !disabled(e) && !e.closest('.sr-only'));
    const rects = els.map((e) => e.getBoundingClientRect());
    const bad = [];
    els.forEach((e, i) => {
      const r = rects[i]; if (r.width >= 24 && r.height >= 24) return;
      if (e.tagName === 'A' && e.closest('p, li') && getComputedStyle(e).display === 'inline') return;
      const cx = r.x + r.width / 2, cy = r.y + r.height / 2;
      const clash = rects.some((o, j) => j !== i && !els[j].contains(e) && !e.contains(els[j]) && Math.max(o.x - cx, 0, cx - o.right) ** 2 + Math.max(o.y - cy, 0, cy - o.bottom) ** 2 < 144);
      if (clash) bad.push(e.tagName.toLowerCase() + ' "' + (e.getAttribute('aria-label') || e.textContent.trim()).slice(0, 30) + '" ' + Math.round(r.width) + '×' + Math.round(r.height));
    });
    return bad;
  }
  // 1.4.11: a control's own boundary (border or background) against what is around it, where nothing else marks it
  function boundaries() {
    const bad = [];
    for (const e of document.querySelectorAll('[role=switch]')) {
      if (!visible(e) || disabled(e)) continue;
      // the thumb against the track, and the track against what is around it
      const cs = getComputedStyle(e); const around = bg(e.parentElement || document.body); if (!around) continue;
      const fill = over(parse(cs.backgroundColor), around);
      const th = e.firstElementChild; const thumb = th ? over(parse(getComputedStyle(th).backgroundColor), fill) : fill;
      const best = Math.min(ratio(thumb, fill), Math.max(ratio(fill, around), ratio(thumb, around)));
      if (best + 0.005 < 3) bad.push(e.tagName.toLowerCase() + ' "' + (e.getAttribute('aria-label') || e.name || e.id) + '" ' + best.toFixed(2) + ':1');
    }
    return bad;
  }
  function reflow() {
    const over = []; if (document.documentElement.scrollWidth > innerWidth + 1) over.push('page ' + document.documentElement.scrollWidth + ' > ' + innerWidth);
    for (const e of document.querySelectorAll('main *, header *')) { if (!visible(e)) continue; const r = e.getBoundingClientRect(); if (r.right > innerWidth + 1) { let clipped = false; for (let a = e.parentElement; a; a = a.parentElement) { const cs = getComputedStyle(a); if (cs.overflowX !== 'visible') { clipped = a.getBoundingClientRect().right <= innerWidth + 1 && a.scrollWidth > a.clientWidth && cs.overflowX !== 'hidden'; break; } } if (!clipped) over.push(e.tagName.toLowerCase() + '.' + String(e.className).split(' ')[0] + ' "' + e.textContent.trim().slice(0, 25) + '" right ' + Math.round(r.right)); } }
    return [...new Set(over)].slice(0, 20);
  }
  // the focused element: a visible ring (outline or a box shadow that differs from the unfocused one) with 3:1, not hidden
  function focusState(before) {
    const e = document.activeElement; if (!e || e === document.body) return null;
    const cs = getComputedStyle(e); const r = e.getBoundingClientRect();
    const outline = cs.outlineStyle !== 'none' && parseFloat(cs.outlineWidth) >= 1 ? parse(cs.outlineColor) : null;
    const around = bg(e.parentElement || document.body);
    const good = (c) => !around || ratio(over(c, around), around) >= 3;
    let ringOk = false;
    if (outline && outline[3] > 0) ringOk = good(outline);
    if (!ringOk && cs.boxShadow !== 'none' && cs.boxShadow !== before?.shadow) ringOk = (cs.boxShadow.match(/(rgba?|oklch|oklab)\([^)]*\)/g) || []).some((c) => { const p = parse(c); return p[3] > 0 && good(p); });
    // a background that changes as much
    if (!ringOk && before && cs.backgroundColor !== before.bg && around) ringOk = ratio(over(parse(cs.backgroundColor), around), over(parse(before.bg), around)) >= 3;
    const cx = Math.min(Math.max(r.x + r.width / 2, 1), innerWidth - 1), cy = Math.min(Math.max(r.y + r.height / 2, 1), innerHeight - 1);
    const top = document.elementFromPoint(cx, cy);
    const hidden = r.bottom <= 0 || r.top >= innerHeight || r.width < 1 || (top && top !== e && !e.contains(top) && !top.contains(e) && !top.closest('label'));
    return { tag: e.tagName.toLowerCase(), name: (e.getAttribute('aria-label') || e.textContent || '').trim().slice(0, 30), ringOk, hidden: !!hidden, inDialog: !!e.closest('dialog[open]') };
  }
  function unfocused(e) { const cs = getComputedStyle(e); return { shadow: cs.boxShadow, bg: cs.backgroundColor }; }
  return { contrast, targets, boundaries, reflow, focusState, unfocused, visible, CONTROLS };
})(); true`;
const lib = () => ev(PAGE_LIB);

async function go(path, until) {
  await cdp("Page.navigate", { url: base + path });
  const ready = await waitFor(until || "document.querySelector('main') && document.body.innerText.length > 30", 10000);
  await sleep(700);
  await lib();
  return ready;
}

// ---- the checks on one state of the page
async function checkState(name, o = {}) {
  if (only && !only.some((p) => name.startsWith(p))) return;
  console.log(name);
  await shot(name);
  const t = await tree();
  const live = t.filter((n) => !n.hidden);
  // names
  const unnamed = live.filter((n) => INTERACTIVE.has(n.role) && n.role !== "option" && !n.name && !n.popup);
  ok(unnamed.length === 0, `${name}: every control has a name (4.1.2)`, unnamed.map(fmtNode));
  // the same role and name twice in one scope (the page, or a dialog): an agent can't tell them apart
  const scope = o.dialog ? live.filter((n) => n.dialog) : live.filter((n) => !n.dialog);
  const seen = new Map();
  for (const n of scope) if (INTERACTIVE.has(n.role) && n.name && !n.popup && n.role !== "option") { const k = n.role + "|" + n.name; seen.set(k, (seen.get(k) || 0) + 1); }
  const dups = [...seen].filter(([k, c]) => c > 1 && !(o.allowDup || []).includes(k.split("|")[1])).map(([k, c]) => `${k.replace("|", ' "')}" ×${c}`);
  ok(dups.length === 0, `${name}: no two controls share role and name (2.4.6)`, dups);
  if (!o.dialog) {
    const title = await ev("document.title");
    if (o.title) ok(title.includes(o.title) && /x86Sim/.test(title), `${name}: the page title names the page (2.4.2): "${title}"`);
    const h1 = live.filter((n) => n.role === "heading" && n.level === 1);
    ok(h1.length === 1, `${name}: one h1 (${h1.map((h) => h.name).join(", ") || "none"})`);
    const levels = live.filter((n) => n.role === "heading").map((n) => n.level);
    const skips = levels.filter((l, i) => i > 0 && l > Math.max(...levels.slice(0, i)) + 1);
    ok(skips.length === 0, `${name}: no skipped heading level (1.3.1): ${levels.join(" ")}`);
    const roles = new Set(live.map((n) => n.role));
    // the sidebar (owner) is a closed drawer below 1024 px
    const want = ["main", ...(o.owner === false || o.narrow ? [] : ["navigation"]), "banner"];
    ok(want.every((r) => roles.has(r)), `${name}: landmarks ${want.join(", ")} (1.3.1)`, [...roles].filter((r) => /main|navigation|banner|complementary|region|contentinfo/.test(r)));
    const regions = live.filter((n) => ["complementary", "region", "navigation", "form"].includes(n.role));
    const rdup = regions.map((n) => n.role + ' "' + n.name + '"').filter((k, i, a) => a.indexOf(k) !== i);
    ok(rdup.length === 0, `${name}: landmarks of one kind have their own names`, rdup);
    ok(live.some((n) => n.live === "polite" || n.live === "assertive" || n.role === "status" || n.role === "log" || n.role === "alert"), `${name}: a live region for status messages (4.1.3)`);
  }
  const c = await ev("__a11y.contrast()");
  ok(c.length === 0, `${name}: text contrast (1.4.3)`, c);
  const b = await ev("__a11y.boundaries()");
  ok(b.length === 0, `${name}: switches: thumb and track 3:1 (1.4.11)`, b);
  const tg = await ev("__a11y.targets()");
  ok(tg.length === 0, `${name}: targets 24 × 24 px or spaced (2.5.8)`, tg);
  if (o.reflow) { const r = await ev("__a11y.reflow()"); ok(r.length === 0, `${name}: no horizontal scroll, nothing cut off (1.4.10)`, r); }
  if (o.tab !== false) await tabWalk(name, o);
}

// Tab through: every control a stop, each focus visible and not hidden; no trap
async function tabWalk(name, o) {
  await ev("document.activeElement?.blur(); scrollTo(0, 0); for (const m of document.querySelectorAll('main, [data-scroll]')) m.scrollTop = 0");
  const controls = await ev(`[...document.querySelectorAll(__a11y.CONTROLS)].filter(e => __a11y.visible(e) && !e.disabled && e.tabIndex >= 0 && !e.closest('[inert]') ${o.dialog ? "&& e.closest('dialog[open]')" : ""}).length`);
  const stops = [], bad = [];
  let first = null;
  for (let i = 0; i < 120; i++) {
    await key("Tab");
    await sleep(25);
    const s = await ev("(() => { const e = document.activeElement; if (!e || e === document.body) return null; e.blur(); const u = __a11y.unfocused(e); e.focus({ focusVisible: true }); return __a11y.focusState(u); })()");
    if (!s) continue;
    if (first && s.tag + s.name === first) break;
    if (!first) first = s.tag + s.name;
    stops.push(s);
    if (!s.ringOk) bad.push(`no visible focus: ${s.tag} "${s.name}"`);
    if (s.hidden) bad.push(`focus hidden: ${s.tag} "${s.name}"`);
    if (o.dialog && !s.inDialog) bad.push(`focus left the dialog: ${s.tag} "${s.name}"`);
  }
  ok(bad.length === 0, `${name}: Tab: ${stops.length} stops, each focus visible and in view (2.4.7, 2.4.11)`, bad);
  if (!o.dialog) ok(stops.length + 1 >= controls * 0.9, `${name}: Tab reaches the controls (${stops.length} stops, ${controls} controls) (2.1.1)`);
}

async function dialogCheck(name, opener, o = {}) {
  if (only && !only.some((p) => name.startsWith(p))) return;
  await ev(`(() => { const b = ${opener}; b.focus(); b.click(); return true; })()`);
  ok(await waitFor("!!document.querySelector('dialog[open]')"), `${name}: opens`);
  await sleep(300);
  await lib();
  const t = await tree();
  const d = t.find((n) => n.role === "dialog" && !n.hidden);
  ok(!!d && !!d.name, `${name}: a named dialog (4.1.2): ${d ? '"' + d.name + '"' : "none"}`);
  ok(!!d && d.modal === true, `${name}: modal`);
  ok(await ev("!!document.activeElement.closest('dialog[open]')"), `${name}: focus moves into it (2.4.3)`);
  await checkState(name, { dialog: true, ...o });
  const openerName = await ev(`(${opener}).textContent.trim() || (${opener}).getAttribute('aria-label')`);
  await key("Escape");
  ok(await waitFor("!document.querySelector('dialog[open]')"), `${name}: Esc closes it (2.1.2)`);
  await sleep(200);
  ok(await ev(`document.activeElement === (${opener})`), `${name}: focus returns to "${openerName}" (2.4.3)`);
}

// ---- the pages
const PAGES = [["devices", "/#/", "Devices"], ["versions", "/#/versions", "Versions"], ["aot", "/#/aot", "Pre-translate"], ["settings", "/#/settings", "Settings"], ["setup", "/#/setup", "Setup"], ["develop", "/#/develop", "Develop"]];
for (const [th, w, h] of [["light", 1280, 860], ["dark", 1280, 860], ["light", 390, 844]]) {
  await theme(th);
  await vp(w, h);
  for (const [p, path, title] of PAGES) {
    await go(path, p === "devices" ? "document.body.innerText.includes('f-iphone')" : undefined);
    await checkState(`${th}-${w}-${p}`, { title, reflow: w < 500, narrow: w < 1024, tab: !(w < 500 && th === "light" && p !== "devices") });
  }
  for (const dev of ["f-iphone", "f-pairphone", "f-watch46"]) {
    await go(`/?nodesync#/phone/device-a64-${dev}`, `document.body.innerText.includes('${dev}')`);
    await checkState(`${th}-${w}-phone-${dev}`, { title: dev, reflow: w < 500, narrow: w < 1024 });
  }
}
// 320 px wide (400 % zoom of a 1280 px window): nothing scrolls sideways
await theme("light");
await vp(320, 640);
for (const [p, path, title] of [...PAGES, ["phone", "/?nodesync#/phone/device-a64-f-iphone", "f-iphone"]]) {
  await go(path);
  await checkState(`light-320-${p}`, { title, reflow: true, tab: false, narrow: true });
}
// dialogs and menus (owner, 1280)
await vp(1280, 860);
await go("/#/", "document.body.innerText.includes('Add device')");
await dialogCheck("dialog-add-device", "[...document.querySelectorAll('main button')].find(b => b.textContent.includes('Add device'))");
await go("/#/", "document.body.innerText.includes('Share')");
await dialogCheck("dialog-share", "[...document.querySelectorAll('header button')].find(b => b.textContent.includes('Share'))");
if (!only || only.some((p) => "menu-device".startsWith(p) || p.startsWith("menu"))) {
  await go("/#/", "document.body.innerText.includes('f-iphone')");
  const opener = "document.querySelector('[data-device=\"device-a64-f-iphone\"] button[aria-haspopup]')";
  ok(await ev(`!!${opener}`), "menu: a device's More button says it opens a menu (aria-haspopup)");
  if (await ev(`!!${opener}`)) {
    await ev(`(${opener}).focus()`);
    await key("Enter");
    ok(await waitFor("!![...document.querySelectorAll('.menu')].find(m => m.matches(':popover-open'))"), "menu: Enter opens it");
    const t = await tree();
    ok(t.some((n) => n.role === "menu" && !n.hidden) && t.filter((n) => n.role === "menuitem").length >= 4, "menu: role menu with menu items");
    ok(await ev("!!document.activeElement.closest('.menu')"), "menu: focus moves into it");
    await key("Escape");
    await sleep(200);
    ok(await ev(`document.activeElement === (${opener})`), "menu: Esc closes it, focus back on its button");
  }
}
// toasts are announced
if (!only || only.some((p) => p.startsWith("toast"))) {
  await go("/#/settings", "document.body.innerText.includes('Devices at once')");
  ok(await ev("(() => { const r = document.querySelector('[role=status][aria-live=polite], [role=status]'); return !!r && getComputedStyle(r).display !== 'none'; })()"), "toast: a status region on every page (4.1.3)");
}
// reduced motion: no spinning, pulsing or sliding
if (!only || only.some((p) => p.startsWith("motion"))) {
  await cdp("Emulation.setEmulatedMedia", { features: [{ name: "prefers-reduced-motion", value: "reduce" }] });
  await go("/#/", "document.body.innerText.includes('f-iphone')");
  const moving = await ev("[...document.querySelectorAll('*')].filter(e => { const cs = getComputedStyle(e); return cs.animationName !== 'none' && parseFloat(cs.animationDuration) > 0.02 && cs.animationIterationCount === 'infinite'; }).map(e => e.className.toString().slice(0, 40))");
  ok(moving.length === 0, "reduced motion: nothing animates forever (2.3.3)", moving);
}
// a watch-only visitor through a tunnel
if (!only || only.some((p) => p.startsWith("viewer"))) {
  await cdp("Emulation.setEmulatedMedia", { features: [] });
  await theme("light");
  await cdp("Network.enable");
  await cdp("Network.setExtraHTTPHeaders", { headers: { "X-Forwarded-For": "1.2.3.4" } });
  await go(`/?t=${st.view_token}#/`, "document.body.innerText.includes('f-iphone')");
  await checkState("viewer-devices", { owner: false, title: "Devices" });
  await go(`/?t=${st.view_token}&nodesync#/phone/device-a64-f-iphone`, "document.body.innerText.includes('f-iphone')");
  await checkState("viewer-phone", { owner: false, title: "f-iphone" });
}
ok(consoleErrors.length === 0, "no errors in the console" + (consoleErrors.length ? ": " + consoleErrors.slice(0, 3).join(" | ") : ""));
clearTimeout(deadline);
console.log(`hub-a11y: ${passed} passed, ${failed} failed`);
ws.close();
cleanup();
process.exit(failed ? 1 : 0);
