// Checks the installed app from end to end on a throwaway Windows machine: every page opens,
// and every catalog change can be applied and undone. It changes Windows settings and installs
// an app, so it refuses to run anywhere but on a build server.
import { mkdirSync, writeFileSync } from "node:fs";

if (process.env.CI !== "true") throw new Error("This changes Windows settings. It runs on a build server only.");

const out = process.argv[2];
mkdirSync(out, { recursive: true });
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

let page;
for (let i = 0; i < 120 && !page; i++) {
  try {
    page = (await (await fetch("http://127.0.0.1:9333/json")).json()).find((p) => p.type === "page" && p.url.includes("tauri"));
  } catch {
    // Not started yet.
  }
  if (!page) await sleep(500);
}
if (!page) throw new Error("The app window did not open.");

const ws = new WebSocket(page.webSocketDebuggerUrl);
await new Promise((r) => (ws.onopen = r));
let lastId = 0;
const waiting = new Map();
const errors = [];
ws.onmessage = ({ data }) => {
  const m = JSON.parse(data);
  if (m.id) waiting.get(m.id)?.(m);
  if (m.method === "Runtime.exceptionThrown") errors.push(m.params.exceptionDetails.exception?.description ?? m.params.exceptionDetails.text);
};
const cdp = (method, params = {}) =>
  new Promise((resolve) => {
    waiting.set(++lastId, resolve);
    ws.send(JSON.stringify({ id: lastId, method, params }));
  });
const js = async (expression) => {
  const { result } = await cdp("Runtime.evaluate", { expression, awaitPromise: true, returnByValue: true });
  if (result.exceptionDetails) throw new Error(result.exceptionDetails.exception?.description ?? result.exceptionDetails.text);
  return result.result.value;
};
/** Calls a command of the app. Failures come back as { error }. */
const call = (name, args = {}) =>
  js(`window.__TAURI_INTERNALS__.invoke(${JSON.stringify(name)}, ${JSON.stringify(args)}).then((value) => ({ value: value ?? null }), (error) => ({ error }))`);
const check = (name, ok, detail = "") => {
  console.log(ok ? "PASS" : "FAIL", name, ok ? "" : detail);
  if (!ok) process.exitCode = 1;
};
const note = (name, detail) => console.log("NOTE", name, detail);

await cdp("Runtime.enable");
await cdp("Page.enable");
for (let i = 0; i < 40 && !(await js(`!!document.querySelector("nav button")`)); i++) await sleep(250);

for (const name of ["Debloat & Services", "Gaming & Latency", "Startup & Background", "Power & Thermal", "Network & Latency", "Cleaner & Storage", "App Manager", "Backup & Rescue", "Privacy & Updates", "Hardware Health", "Settings", "Dashboard"]) {
  await js(`[...document.querySelectorAll("nav button")].find((b) => b.textContent.trim() === ${JSON.stringify(name)})?.click()`);
  await sleep(1500);
  check(`page ${name}`, (await js(`document.querySelector("h1")?.textContent`)) === name);
  const { result } = await cdp("Page.captureScreenshot", { format: "png" });
  writeFileSync(`${out}/${name.replace(/\W+/g, "-").toLowerCase()}.png`, Buffer.from(result.data, "base64"));
}

for (const scope of ["user", "machine"]) {
  const { value, error } = await call("self_test", { scope });
  check(`self-test ${scope}`, value?.length > 0 && value.every((s) => s.ok), JSON.stringify(value ?? error));
}

const drives = await call("drive_details");
// Virtual drives have no such data, and the helper has to say so.
check("drive details through the helper", !drives.error || drives.error.code === "unavailable", JSON.stringify(drives.error));

const list = async () => (await call("tweaks")).value;
const start = await list();
const same = (a, b) => JSON.stringify(a.current) === JSON.stringify(b.current);
const usable = start.filter((t) => t.state === "off" && t.reversibility === "FULL");
note("items that can be tried here", usable.length);
for (const tweak of usable) {
  const { value, error } = await call("apply_tweaks", { ids: [tweak.id], trigger: "manual" });
  const now = (await list()).find((t) => t.id === tweak.id);
  const failed = value?.flatMap((c) => c.operations).filter((o) => o.status === "failed") ?? [];
  check(`apply ${tweak.id}`, !error && failed.length === 0 && now?.state === "on", JSON.stringify(error ?? { failed, state: now?.state }));
}
const revert = await call("revert_all", { force: false });
check("revert everything", !revert.error && revert.value.failures.length === 0 && revert.value.conflicts.length === 0, JSON.stringify(revert));
const end = await list();
for (const tweak of usable) {
  const now = end.find((t) => t.id === tweak.id);
  check(`undone ${tweak.id}`, !!now && same(tweak, now), JSON.stringify({ before: tweak.current, now: now?.current }));
}

const pause = await call("pause_updates", { weeks: 1 });
const until = await call("updates_paused_until");
check("pause Windows Update", !pause.error && !!until.value, JSON.stringify([pause.error, until]));
const resume = await call("pause_updates", { weeks: null });
check("resume Windows Update", !resume.error && (await call("updates_paused_until")).value === null, JSON.stringify(resume.error));

const paused = await call("pause_services", { paused: true });
note("services during a pause", JSON.stringify((await call("gaming_state")).value?.services));
const resumed = await call("pause_services", { paused: false });
check("pause and resume services", !paused.error && !resumed.error, JSON.stringify([paused.error, resumed.error]));

const flush = await call("run_rescue_tool", { tool: "flushDns" });
check("flush DNS", !flush.error, JSON.stringify(flush.error));

// Windows Package Manager is not part of every server image, so this only informs.
const found = await call("search_apps", { text: "voidtools.Everything" });
if (found.value?.some((a) => a.id === "voidtools.Everything")) {
  await call("start_apps", { tasks: [{ id: "voidtools.Everything", name: "Everything", action: "install" }] });
  let queue;
  for (let i = 0; i < 90; i++) {
    await sleep(1000);
    queue = (await call("app_queue")).value;
    if (!queue.running) break;
  }
  note("install through App Manager", JSON.stringify(queue.jobs));
} else {
  note("App Manager is not available here", JSON.stringify(found.error ?? found.value?.length));
}

check("no page errors", errors.length === 0, errors.join("; "));
ws.close();
process.exit();
