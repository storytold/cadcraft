// The web half's acceptance in a real browser: two pages of the built bundle join one room over
// the relay's socket, a change made in one reaches the other without a reload, the peer's cursor
// and selection are published, a viewer cannot write, and a dropped socket resumes and resends
// what the page changed while it was down.
//
// Run on the build host (it owns Chrome and the Playwright browsers):
//
//   WEB_DIST=dist/web RELAY_BIN=target/debug/cadcraft-relay \
//   PLAYWRIGHT_CORE=/home/markin/build/web-0021-src/web/node_modules/playwright-core \
//   node apps/cadcraft-web/tests/browser/acceptance.mjs
//
// It starts the static server and the relay itself; screenshots and a JSON summary land in
// $ARTIFACTS (default /tmp/cadcraft-web-acceptance).

import { createRequire } from "node:module";
import { createServer } from "node:http";
import { spawn } from "node:child_process";
import { readFile, mkdir, writeFile } from "node:fs/promises";
import { extname, join, resolve } from "node:path";

const require = createRequire(import.meta.url);
const playwright = require(process.env.PLAYWRIGHT_CORE ?? "playwright-core");
const dist = resolve(process.env.WEB_DIST ?? "dist/web");
const relayBin = resolve(process.env.RELAY_BIN ?? "target/debug/cadcraft-relay");
const artifacts = resolve(process.env.ARTIFACTS ?? "/tmp/cadcraft-web-acceptance");
const chrome = process.env.CHROME ?? `${process.env.HOME}/.cache/ms-playwright/chromium-1259/chrome-linux/chrome`;

const MIME = {
  ".html": "text/html; charset=utf-8",
  ".js": "text/javascript; charset=utf-8",
  ".css": "text/css; charset=utf-8",
  ".wasm": "application/wasm",
  ".json": "application/json",
  ".png": "image/png",
  ".svg": "image/svg+xml",
};

const results = [];
const stored = [];
const requests = [];
const cabinetControl = { hold: false, held: [], failNext: 0, refuseNext: 0 };
const check = (name, ok, detail) => {
  results.push({ name, ok, ...(detail === undefined ? {} : { detail }) });
  console.log(`${ok ? "ok" : "FAIL"}  ${name}${detail === undefined ? "" : `  ${JSON.stringify(detail)}`}`);
};

const sleep = (ms) => new Promise((done) => setTimeout(done, ms));

function staticServer() {
  return createServer(async (request, response) => {
    const url = new URL(request.url ?? "/", "http://localhost");
    let path = join(dist, decodeURIComponent(url.pathname));
    if (!extname(path)) path = join(dist, "index.html");
    try {
      const bytes = await readFile(path);
      response.writeHead(200, { "content-type": MIME[extname(path)] ?? "application/octet-stream" });
      response.end(bytes);
    } catch {
      response.writeHead(404);
      response.end("not found");
    }
  });
}

function startRelay(bind, room) {
  const child = spawn(relayBin, ["--bind", bind, "--room", room], { stdio: ["ignore", "ignore", "pipe"] });
  child.stderr.on("data", (chunk) => process.stderr.write(`relay: ${chunk}`));
  return child;
}

// The cabinet's commit endpoint: the page posts a Publication, this keeps every version and
// answers with the version it took. A test can hold the answer, drop a connection before it
// answers, or refuse one commit.
function answerCommit(publication, response) {
  if (cabinetControl.refuseNext > 0) {
    cabinetControl.refuseNext -= 1;
    response.writeHead(403, { "content-type": "application/json" });
    response.end(JSON.stringify({ error: "the cabinet refused this commit" }));
    return;
  }
  stored.push(publication);
  response.writeHead(200, { "content-type": "application/json" });
  response.end(JSON.stringify({ version: publication.version, etag: `v${publication.version}` }));
}

function cabinetServer() {
  return createServer((request, response) => {
    response.setHeader("access-control-allow-origin", "*");
    response.setHeader("access-control-allow-headers", "content-type");
    response.setHeader("access-control-allow-methods", "POST, OPTIONS");
    if (request.method === "OPTIONS") {
      response.writeHead(204);
      response.end();
      return;
    }
    if (request.method !== "POST" || request.url !== "/commit") {
      response.writeHead(404);
      response.end();
      return;
    }
    let body = "";
    request.on("data", (chunk) => (body += chunk));
    request.on("end", () => {
      try {
        const publication = JSON.parse(body);
        requests.push(publication);
        if (cabinetControl.failNext > 0) {
          cabinetControl.failNext -= 1;
          request.socket.destroy();
          return;
        }
        if (cabinetControl.hold) {
          cabinetControl.held.push({ publication, response });
          return;
        }
        answerCommit(publication, response);
      } catch (error) {
        response.writeHead(400);
        response.end(JSON.stringify({ error: String(error) }));
      }
    });
  });
}

async function waitFor(predicate, timeoutMs, what) {
  const deadline = Date.now() + timeoutMs;
  while (Date.now() < deadline) {
    if (await predicate()) return true;
    await sleep(150);
  }
  throw new Error(`timed out waiting for ${what}`);
}

async function call(page, method, params = {}) {
  return page.evaluate(
    ([method, params]) => window.cadcraft.request(method, params),
    [method, params],
  );
}

async function inspect(page) {
  return call(page, "collab.inspect");
}

async function canvases(page) {
  const view = await call(page, "drawing.inspect");
  return view?.entities?.length ?? 0;
}

async function dirty(page) {
  const view = await call(page, "ui.inspect");
  return (view?.session?.documents ?? []).some((doc) => doc.active && doc.dirty);
}

async function openPage(base, room, ws, token, actor, cabinet) {
  const page = await context.newPage();
  page.on("console", (message) => {
    if (message.type() === "error" || message.type() === "warn") console.error(`page ${actor} ${message.type()}: ${message.text()}`);
  });
  page.on("response", (response) => {
    if (response.status() >= 400) console.error(`page ${actor}: ${response.status()} ${response.url()}`);
  });
  page.on("pageerror", (error) => console.error(`page ${actor} crashed: ${error?.stack ?? error}`));
  const extra = cabinet ? `&cabinet=${encodeURIComponent(cabinet)}` : "";
  const url = `${base}/?cpu&room=${encodeURIComponent(room)}&live=${encodeURIComponent(ws)}&token=${encodeURIComponent(token)}&actor=${encodeURIComponent(actor)}${extra}`;
  await page.goto(url);
  await page.waitForFunction(() => window.cadcraft && typeof window.cadcraft.request === "function", null, { timeout: 60_000 });
  try {
    await waitFor(async () => (await inspect(page)).enabled === true, 60_000, `${actor}'s room`);
  } catch (error) {
    console.error(`page ${actor} room: ${JSON.stringify(await inspect(page))}`);
    throw error;
  }
  return page;
}

async function main() {
  await mkdir(artifacts, { recursive: true });
  const server = staticServer();
  await new Promise((done) => server.listen(0, "127.0.0.1", done));
  const port = server.address().port;
  const base = `http://127.0.0.1:${port}`;
  const relayPort = port + 1;
  const relayHttp = `http://127.0.0.1:${relayPort}`;
  const ws = `ws://127.0.0.1:${relayPort}/ws`;
  const room = "plan.dxf";
  const relay = startRelay(`127.0.0.1:${relayPort}`, room);
  const cabinet = cabinetServer();
  await new Promise((done) => cabinet.listen(0, "127.0.0.1", done));
  const cabinetUrl = `http://127.0.0.1:${cabinet.address().port}/commit`;
  await waitFor(async () => {
    try {
      return (await fetch(`${relayHttp}/healthz`)).ok;
    } catch {
      return false;
    }
  }, 20_000, "the relay's health");

  browser = await playwright.chromium.launch({
    executablePath: chrome,
    headless: true,
    args: [
      "--no-sandbox",
      "--disable-dev-shm-usage",
      // Headless Chrome has no GPU: ANGLE's SwiftShader gives the page a WebGL2 surface eframe
      // needs even when the drawing itself is drawn with egui shapes (`?cpu`).
      "--use-gl=angle",
      "--use-angle=swiftshader",
      "--enable-unsafe-swiftshader",
      "--ignore-gpu-blocklist",
    ],
  });
  context = await browser.newContext({ viewport: { width: 1280, height: 800 } });
  try {
    // The bundle itself first: a page without a room must run the editor before a room is blamed.
    const plain = await context.newPage();
    plain.on("console", (message) => console.error(`page plain console ${message.type()}: ${message.text()}`));
    plain.on("pageerror", (error) => console.error(`page plain crashed: ${error?.stack ?? error}`));
    plain.on("response", (response) => {
      if (response.status() >= 400) console.error(`page plain: ${response.status()} ${response.url()}`);
    });
    await plain.goto(`${base}/?cpu`);
    try {
      await plain.waitForFunction(() => window.cadcraft && typeof window.cadcraft.request === "function", null, { timeout: 60_000 });
      check("the built bundle starts in the browser", true);
    } catch (error) {
      const title = await plain.title();
      const body = await plain.evaluate(() => document.body?.innerText ?? "");
      await plain.screenshot({ path: join(artifacts, "plain-timeout.png") });
      check("the built bundle starts in the browser", false, { error: String(error), title, body: body.slice(0, 400) });
      throw error;
    }
    await plain.close();

    const ann = await openPage(base, room, ws, "edit.ann", "Ann", cabinetUrl);
    const bob = await openPage(base, room, ws, "edit.bob", "Bob");
    await waitFor(async () => (await inspect(ann)).status === "synced" && (await inspect(bob)).status === "synced", 30_000, "both rooms in sync");
    check("two pages of one room join", true, { ann: (await inspect(ann)).version, bob: (await inspect(bob)).version });

    // Bob draws; Ann sees it without a reload.
    const before = await canvases(ann);
    const drawn = await call(bob, "cmdline.input", { text: "line 0,0 10,0" });
    check("the line command runs on Bob", drawn?.output?.some?.((line) => /line/i.test(line)) ?? true);
    await waitFor(async () => (await canvases(ann)) > before, 30_000, "the peer's line");
    await waitFor(async () => (await inspect(ann)).version === (await inspect(bob)).version, 30_000, "one version");
    check("the peer's line reaches Ann without a reload", true, { entities: await canvases(ann) });

    // Bob's pointer reaches `CanvasState::pointer` through a real mouse move, the presence beat
    // publishes it, and Ann reads it through the control channel.
    const view = await call(bob, "ui.inspect");
    const [left, top, width, height] = view.canvasRect;
    let pointer = null;
    for (let attempt = 0; attempt < 12 && !pointer; attempt += 1) {
      await bob.mouse.move(left + width / 2, top + height / 2);
      await sleep(300);
      const own = (await inspect(bob)).participants.find((peer) => peer.name === "Bob");
      pointer = Array.isArray(own?.cursor) ? own.cursor : null;
    }
    check("the page's pointer reaches the world through the canvas", Array.isArray(pointer), { pointer });
    if (!Array.isArray(pointer)) throw new Error("no world point under the pointer");
    try {
      await waitFor(async () => (await inspect(ann)).participants.some((peer) => Array.isArray(peer.cursor) && peer.cursor.length === 2), 20_000, "the peer's cursor");
    } catch (error) {
      console.error(`ann participants: ${JSON.stringify((await inspect(ann)).participants)}`);
      console.error(`bob participants: ${JSON.stringify((await inspect(bob)).participants)}`);
      throw error;
    }
    // A selection is published on the same channel: an idle click on the line picks it.
    await call(bob, "cmdline.key", { key: "escape" });
    await call(bob, "ui.pointer", { x: 5, y: 0, action: "click" });
    await waitFor(async () => ((await inspect(bob)).participants.find((peer) => peer.name === "Bob")?.selection ?? []).length > 0, 15_000, "Bob's selection");
    await waitFor(async () => (await inspect(ann)).participants.some((peer) => (peer.selection ?? []).length > 0), 20_000, "the peer's selection");
    const peers = (await inspect(ann)).participants;
    const bobSeen = peers.find((peer) => peer.name === "Bob");
    const bobOwn = (await inspect(bob)).participants.find((peer) => peer.name === "Bob");
    check("the peer's cursor and selection are published", bobSeen?.cursor?.length === 2 && (bobSeen?.selection ?? []).length > 0, {
      cursor: bobSeen?.cursor,
      selection: bobSeen?.selection,
      cursorMatches: JSON.stringify(bobSeen?.cursor) === JSON.stringify(bobOwn?.cursor),
    });
    await ann.screenshot({ path: join(artifacts, "ann-sees-bob.png") });

    // A Save in the room posts the file to the cabinet; the document stays unsaved until the
    // cabinet's answer arrives, and the answer's etag is the next commit's precondition.
    const committedVersion = (await inspect(ann)).version;
    cabinetControl.hold = true;
    const pendingReply = await call(ann, "app.save", { path: room });
    const dirtyWhilePending = await dirty(ann);
    check("Save stays unsaved while the cabinet has not answered", pendingReply?.pending === true && dirtyWhilePending, {
      pending: pendingReply?.pending,
      dirty: dirtyWhilePending,
    });
    await waitFor(async () => cabinetControl.held.length >= 1, 20_000, "the cabinet holding the first commit");
    const heldFirst = cabinetControl.held.shift();
    cabinetControl.hold = false;
    answerCommit(heldFirst.publication, heldFirst.response);
    await waitFor(async () => stored.length >= 1, 20_000, "the cabinet's first commit");
    await waitFor(async () => !(await dirty(ann)), 20_000, "Ann saved after the cabinet's answer");
    check("the cabinet's answer marks the drawing saved", true, { version: heldFirst.publication.version });
    const first = stored[0];
    const firstEtag = `v${first.version}`;
    const bytes = Buffer.from(first.bytes ?? []);
    await writeFile(join(artifacts, "commit.dxf"), bytes);
    const text = bytes.toString("latin1");
    check("the page's Save commits the room's file to the cabinet", first.fileId === room && first.version === committedVersion, {
      fileId: first.fileId,
      version: first.version,
      bytes: bytes.length,
    });
    check("a third-party reader finds a drawing in the committed bytes", text.includes("SECTION") && text.includes("ENTITIES") && text.includes("LINE"), {
      dxf: text.slice(0, 40),
    });

    // A viewer joins, sees the room and cannot write.
    const vic = await openPage(base, room, ws, "view.vic", "Vic");
    const viewer = await inspect(vic);
    check("the viewer is stamped by the relay", viewer.role === "viewer", { role: viewer.role });
    const countBefore = await canvases(ann);
    const vicBefore = await canvases(vic);
    let refused = false;
    try {
      const reply = await call(vic, "cmdline.input", { text: "line 20,0 30,0" });
      refused = Boolean(reply?.error) || Boolean(reply?.state?.error);
    } catch (error) {
      refused = true;
    }
    await sleep(1000);
    check("the viewer's write is refused", refused && (await canvases(ann)) === countBefore && (await canvases(vic)) === vicBefore, { refused });

    // The relay drops every socket; the pages resume and Bob's next change still reaches Ann.
    const closed = await (await fetch(`${relayHttp}/close`)).json();
    check("the relay dropped the sockets", closed.closed >= 2, closed);
    await waitFor(async () => (await inspect(bob)).status !== "synced", 20_000, "Bob noticing the drop");
    await call(bob, "cmdline.input", { text: "line 0,10 10,10" });
    await waitFor(async () => (await inspect(bob)).status === "synced", 30_000, "Bob's resume");
    await waitFor(async () => (await canvases(ann)) === countBefore + 1, 30_000, "the change made after the drop");
    check("the page resumes after a drop and its change still reaches the peer", (await inspect(ann)).version === (await inspect(bob)).version, {
      ann: await canvases(ann),
      version: (await inspect(ann)).version,
    });
    await bob.screenshot({ path: join(artifacts, "bob-after-resume.png") });

    // The next Save names the first commit's etag. Its connection is dropped before the cabinet
    // answers: the document stays unsaved and the same job is sent again.
    const beforeDrop = requests.length;
    cabinetControl.failNext = 1;
    await call(ann, "app.save", { path: room });
    const dirtyAfterDrop = await dirty(ann);
    await waitFor(async () => requests.length >= beforeDrop + 1, 20_000, "the dropped commit request");
    await waitFor(async () => stored.length >= 2, 20_000, "the cabinet's second commit after a drop");
    const resent = requests.filter((publication) => publication.version === stored[1].version && publication.sha256 === stored[1].sha256);
    check(
      "a pending commit survives a dropped connection and is sent again",
      dirtyAfterDrop && resent.length >= 2 && stored[1].expectedVersion === firstEtag,
      { sends: resent.length, expectedVersion: stored[1].expectedVersion, firstEtag },
    );
    await waitFor(async () => !(await dirty(ann)), 20_000, "Ann saved after the resent commit");
    check("a newer commit leaves the first version stored", stored[1].version > stored[0].version && stored[0].bytes.length > 0, {
      versions: stored.map((publication) => publication.version),
    });

    // A refused commit leaves the drawing unsaved and is not retried; a later Save publishes.
    const beforeRefusal = await canvases(ann);
    await call(bob, "cmdline.input", { text: "line 0,14 10,14" });
    await waitFor(async () => (await canvases(ann)) > beforeRefusal, 30_000, "a change before the refused commit");
    await waitFor(async () => (await inspect(ann)).version === (await inspect(bob)).version, 30_000, "both versions before refusal");
    const refusedCount = stored.length;
    const beforeRefusalRequests = requests.length;
    cabinetControl.refuseNext = 1;
    await call(ann, "app.save", { path: room });
    await waitFor(async () => requests.length >= beforeRefusalRequests + 1, 20_000, "the refused commit request");
    await sleep(600);
    check("a refused commit leaves the drawing unsaved", (await dirty(ann)) && stored.length === refusedCount, {
      dirty: await dirty(ann),
      stored: stored.length,
    });
    const beforeRecovery = requests.length;
    await call(ann, "app.save", { path: room });
    await waitFor(async () => requests.length >= beforeRecovery + 1 && stored.length >= refusedCount + 1, 20_000, "the commit after the refusal");
    await waitFor(async () => !(await dirty(ann)), 20_000, "Ann saved after the retry");
    check("a later Save publishes after a refusal", stored.length === refusedCount + 1, { version: stored.at(-1).version });

    const summary = { room, relay: relayHttp, checks: results };
    await writeFile(join(artifacts, "summary.json"), JSON.stringify(summary, null, 2));
    if (results.some((result) => !result.ok)) process.exitCode = 1;
  } finally {
    await browser.close();
    relay.kill("SIGTERM");
    cabinet.close();
    server.close();
  }
}

let browser;
let context;
main().catch((error) => {
  console.error(error);
  writeFile(join(artifacts, "summary.json"), JSON.stringify({ checks: results, error: String(error) }, null, 2)).finally(() => process.exit(1));
});
