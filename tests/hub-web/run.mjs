#!/usr/bin/env node
// The hub's page in a real browser (headless Chrome over the DevTools protocol; Node's own WebSocket, no packages),
// against a private x86sim-serve with an empty X86SIM_ROOT: every page renders, the keys work, settings persist, the
// add-device dialog opens, and the server's access rules hold (owner-only hub API, the Apple Account and Darling
// install for this machine's browser only, the CSP, gzip). It never touches a real device.
//
//   node tests/hub-web/run.mjs [--shots DIR]
// X86SIM_SERVE: the x86sim-serve binary (default: tools/launcher/target/release, then $CARGO_TARGET_DIR/release);
// X86SIM_BROWSER: Chrome / Chromium; X86SIM_TEST_TMP: where the private dirs go (default: the system's temp dir).
import { spawn } from "node:child_process";
import { mkdtempSync, existsSync, readFileSync, writeFileSync, mkdirSync, rmSync, symlinkSync } from "node:fs";
import { join, dirname } from "node:path";
import { tmpdir } from "node:os";
import { fileURLToPath } from "node:url";

const X = join(dirname(fileURLToPath(import.meta.url)), "../..");
const shots = process.argv.includes("--shots") ? process.argv[process.argv.indexOf("--shots") + 1] : null;
const serve = [process.env.X86SIM_SERVE, join(X, "tools/launcher/target/release/x86sim-serve"), process.env.CARGO_TARGET_DIR && join(process.env.CARGO_TARGET_DIR, "release/x86sim-serve")].find((p) => p && existsSync(p));
if (!serve) { console.error("hub-web: x86sim-serve is not built (cd tools/launcher && cargo build --release)"); process.exit(2); }
const browser = [process.env.X86SIM_BROWSER, "/usr/bin/chromium", "/usr/bin/chromium-browser", "/usr/bin/google-chrome-stable", "/usr/bin/google-chrome"].find((p) => p && existsSync(p));
if (!browser) { console.error("hub-web: no Chrome / Chromium (X86SIM_BROWSER)"); process.exit(2); }

const T = mkdtempSync(join(process.env.X86SIM_TEST_TMP || tmpdir(), "x86sim-hubweb-"));
for (const d of ["root/var", "root/runtimes", "rt", "cfg", "state", "scratch", "chrome"]) mkdirSync(join(T, d), { recursive: true });
// the repo's scripts (the host limits run cli/libexec/limits.py from the root)
symlinkSync(join(X, "cli"), join(T, "root/cli"));
const port = 7450 + Math.floor(Math.random() * 40);
const procs = [];
let failed = 0, passed = 0;
const ok = (c, what) => { if (c) { passed++; console.log("  ok   " + what); } else { failed++; console.log("  FAIL " + what); } };
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
function cleanup() { for (const p of procs) try { process.kill(p.pid, "SIGTERM"); } catch {} }
process.on("exit", () => { cleanup(); try { rmSync(T, { recursive: true, force: true }); } catch {} });
const deadline = setTimeout(() => { console.error("hub-web: timed out"); cleanup(); process.exit(3); }, 120000);

const env = { ...process.env, XDG_RUNTIME_DIR: join(T, "rt"), XDG_CONFIG_HOME: join(T, "cfg"), XDG_STATE_HOME: join(T, "state"), X86SIM_ROOT: join(T, "root"), X86SIM_SCRATCH: join(T, "scratch"), X86SIM_NO_AUTO_AOT: "1" };
const srv = spawn(serve, ["run", "--listen", `127.0.0.1:${port}`], { env, stdio: ["ignore", "pipe", "pipe"] });
procs.push(srv);
const base = `http://127.0.0.1:${port}`;
for (let i = 0; i < 100; i++) { try { if ((await fetch(base + "/api/me", { headers: { "X-X86sim": "1" } })).ok) break; } catch {} await sleep(100); }

console.log("server rules");
const h = { "X-X86sim": "1" };
const page = await fetch(base + "/");
const csp = page.headers.get("content-security-policy") || "";
ok(csp.includes("script-src 'self' 'wasm-unsafe-eval'") && !csp.includes("unsafe-inline") && !/'unsafe-eval'/.test(csp), "CSP: own scripts and WebAssembly only, no inline code, no eval");
ok(csp.includes("frame-ancestors 'none'"), "CSP: no framing");
const wasm = await fetch(base + "/hub_bg.wasm", { headers: { "Accept-Encoding": "gzip" } });
ok(wasm.ok && (wasm.headers.get("content-type") || "").startsWith("application/wasm"), "the page's WebAssembly is served as application/wasm");
ok(wasm.headers.get("content-encoding") === "gzip", "…gzip-compressed when the browser takes it");
ok((await fetch(base + "/api/hub/state", { headers: h })).ok, "the local browser is the owner: hub state");
// a request through a proxy (as a tunnel's arrive) is not the local browser: no token, no entry
ok((await fetch(base + "/api/hub/state", { headers: { ...h, "X-Forwarded-For": "1.2.3.4" } })).status === 401, "a forwarded request without a token is refused");
// the view token (a watch-only link) can't reach the hub
const st = JSON.parse(readFileSync(join(T, "rt/x86sim-serve.json"), "utf8"));
ok((await fetch(base + "/api/hub/state", { headers: { ...h, Authorization: "Bearer " + st.view_token } })).status === 403, "a view link can't reach the hub API");
// the control token through a tunnel is the owner, but the Apple Account stays this machine's browser's
const tun = { ...h, Authorization: "Bearer " + st.control_token, "X-Forwarded-For": "1.2.3.4", "Content-Type": "application/json" };
ok((await fetch(base + "/api/hub/state", { headers: tun })).ok, "the main control token works through a tunnel");
ok((await fetch(base + "/api/hub/account", { headers: tun })).status === 403, "Apple Account: refused through a tunnel");
ok((await fetch(base + "/api/hub/account/login", { method: "POST", headers: tun, body: JSON.stringify({ apple_id: "a@b.c", password: "x" }) })).status === 403, "Apple Account sign-in: refused through a tunnel");
ok((await fetch(base + "/api/hub/setup/darling", { method: "POST", headers: tun, body: "{}" })).status === 403, "Darling install: refused through a tunnel");
ok((await fetch(base + "/api/hub/settings", { method: "POST", headers: { "Content-Type": "application/json" }, body: "{}" })).status === 403, "a POST without the X-X86sim header is refused");
const acct = await fetch(base + "/api/hub/account", { headers: h });
ok(acct.ok, "Apple Account: answered for this machine's browser");
const set = await fetch(base + "/api/hub/settings", { method: "POST", headers: { ...h, "Content-Type": "application/json" }, body: JSON.stringify({ card_w: 300, nonsense: 1 }) });
ok(set.ok && (await set.json()).hub.card_w === 300, "hub settings: saved, unknown keys ignored");
ok((await fetch(base + "/api/phones/nope/install?name=a.ipa", { method: "POST", headers: { ...h, Authorization: "Bearer " + st.view_token }, body: "x".repeat(300 * 1024) })).status === 403, "a big upload from a view link is refused before it is read");

console.log("browser");
const chrome = spawn(browser, ["--headless=new", "--remote-debugging-port=0", `--user-data-dir=${join(T, "chrome")}`, "--no-first-run", "--no-default-browser-check", "--window-size=1280,860", "about:blank"], { stdio: ["ignore", "ignore", "pipe"] });
procs.push(chrome);
let wsUrl = null;
for (let i = 0; i < 100 && !wsUrl; i++) {
  await sleep(100);
  try { const [p] = readFileSync(join(T, "chrome/DevToolsActivePort"), "utf8").split("\n"); const list = await (await fetch(`http://127.0.0.1:${p}/json/list`)).json(); wsUrl = list.find((t) => t.type === "page")?.webSocketDebuggerUrl; } catch {}
}
if (!wsUrl) { console.error("hub-web: Chrome did not start"); process.exit(3); }
const ws = new WebSocket(wsUrl);
await new Promise((r) => (ws.onopen = r));
let id = 0;
const waiting = new Map(), consoleErrors = [];
ws.onmessage = (m) => {
  const j = JSON.parse(m.data);
  if (j.id && waiting.has(j.id)) { waiting.get(j.id)(j); waiting.delete(j.id); }
  if (j.method === "Runtime.exceptionThrown") consoleErrors.push(j.params.exceptionDetails.exception?.description || j.params.exceptionDetails.text);
  if (j.method === "Runtime.consoleAPICalled" && j.params.type === "error") consoleErrors.push(j.params.args.map((a) => a.value ?? a.description).join(" "));
  if (j.method === "Log.entryAdded" && j.params.entry.level === "error" && !/favicon/.test(j.params.entry.text)) consoleErrors.push(j.params.entry.text);
};
const cdp = (method, params = {}) => new Promise((r) => { const n = ++id; waiting.set(n, r); ws.send(JSON.stringify({ id: n, method, params })); });
const ev = async (expr) => (await cdp("Runtime.evaluate", { expression: expr, awaitPromise: true, returnByValue: true })).result?.result?.value;
const waitFor = async (expr, ms = 8000) => { const t = Date.now(); while (Date.now() - t < ms) { if (await ev(expr)) return true; await sleep(100); } return false; };
const text = () => ev("document.body.innerText");
const key = async (k, code) => { for (const type of ["keyDown", "keyUp"]) await cdp("Input.dispatchKeyEvent", { type, key: k, code: code || k, text: type === "keyDown" && k.length === 1 ? k : undefined }); };
const shot = async (name) => { if (!shots) return; mkdirSync(shots, { recursive: true }); const r = await cdp("Page.captureScreenshot", { format: "png" }); writeFileSync(join(shots, name + ".png"), Buffer.from(r.result.data, "base64")); };
await cdp("Runtime.enable"); await cdp("Log.enable"); await cdp("Page.enable");
await cdp("Page.navigate", { url: base + "/" });
ok(await waitFor("document.body.innerText.includes('No devices')"), "Devices: renders (no devices)");
ok(await waitFor("document.body.innerText.includes('Add device')"), "Devices: Add device for the owner");
ok(await waitFor("!!document.querySelector('a.badge[href=\"#/settings\"]') && /\\d · [\\d.]+ GB · load/.test(document.querySelector('a.badge[href=\"#/settings\"]').innerText)"), "Devices: the limits badge (running · free memory · load)");
await shot("devices");
for (const [n, word, title] of [["2", "Versions", "No version yet"], ["3", "Pre-translate", "No version yet"], ["4", "Settings", "Apple Account"], ["5", "Setup", "This computer"], ["6", "Develop", "Develop"], ["1", "Devices", "No devices"]]) {
  await ev("document.activeElement && document.activeElement.blur()");
  await key(n, "Digit" + n);
  ok(await waitFor(`document.querySelector('main') && document.querySelector('main').innerText.includes(${JSON.stringify(title)})`), `key ${n}: ${word}`);
  await shot(word.toLowerCase().replace(/[^a-z]/g, ""));
}
await key("?", "Slash");
ok(await waitFor("[...document.querySelectorAll('dialog[open]')].some(d => d.innerText.includes('Keys'))"), "?: the keys dialog");
await key("Escape", "Escape");
await waitFor("!document.querySelector('dialog[open]')");
await key("n", "KeyN");
ok(await waitFor("[...document.querySelectorAll('dialog[open]')].some(d => d.innerText.includes('Add a device') && d.innerText.includes('Model'))"), "n: the add-device dialog");
await shot("add-device");
await key("Escape", "Escape");
await cdp("Page.navigate", { url: base + "/#/settings" });
await waitFor("document.body.innerText.includes('Appearance')");
await ev("[...document.querySelectorAll('button')].find(b => b.textContent === 'Dark').click()");
ok(await waitFor("document.documentElement.classList.contains('dark')"), "Settings › Appearance › Dark: the page turns dark");
const saved = await (await fetch(base + "/api/hub/settings", { headers: h })).json();
ok(saved.hub.appearance === "dark", "…and the setting is saved on the server");
ok(await waitFor("document.body.innerText.includes('Devices at once')"), "Settings › Limits: the host-wide limits");
await ev(`(() => { const i = document.querySelector('input[aria-label="Devices at once"]'); i.value = "4"; i.dispatchEvent(new Event("input", { bubbles: true })); })()`);
await sleep(200);
await ev("[...document.querySelectorAll('button')].find(b => b.textContent === 'Save' && b.closest('section') && b.closest('section').innerText.includes('Devices at once')).click()");
ok(await waitFor("document.body.innerText.includes('Limits saved')"), "…saved");
ok(/^X86SIM_MAX_DEVICES=4$/m.test(readFileSync(join(T, "cfg/x86sim/limits.env"), "utf8")), "…into limits.env");
ok(await ev("!!document.querySelector('input[type=password][autocomplete=current-password]')"), "Apple Account: a password field (this machine's browser)");
await ev("[...document.querySelectorAll('button')].find(b => b.textContent === 'Light').click()");
ok(await waitFor("!document.documentElement.classList.contains('dark')"), "…and back to Light");
await cdp("Page.navigate", { url: base + "/#/settings" });
await sleep(1500);
await shot("settings-light");
ok(consoleErrors.length === 0, "no errors in the console" + (consoleErrors.length ? ": " + consoleErrors.slice(0, 3).join(" | ") : ""));
clearTimeout(deadline);
console.log(`hub-web: ${passed} passed, ${failed} failed`);
ws.close();
cleanup();
process.exit(failed ? 1 : 0);
