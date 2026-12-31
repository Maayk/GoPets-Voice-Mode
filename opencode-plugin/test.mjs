// node --test opencode-plugin/test.mjs   (simula o OpenCode e o pet)
import { test, after } from "node:test";
import assert from "node:assert/strict";
import dgram from "node:dgram";
import { registerHooks } from "node:module";

registerHooks({
  resolve: (s, c, next) => s.startsWith("@opencode/") ? { url: "data:text/javascript,export const define = (p) => p;", shortCircuit: true } : next(s, c),
});
const pet = dgram.createSocket("udp4");
await new Promise((ok) => pet.bind(0, "127.0.0.1", ok));
process.env.GOPETS_PORT = String(pet.address().port);
const plugin = { ...(await import("./classify.mjs")), ...(await import("./index.mjs")) };
after(() => pet.close());

test("classifica comandos", () => {
  const cases = { "npm run dev": "server", "npx vite --host": "server", "vite build": "build", "npm test": "test", "cd app && pnpm run test": "test", "cargo build --release": "build",
    "npm install zod": "install", "git status": "git", "python x.py": "command", "rg foo": "search" };
  for (const [c, k] of Object.entries(cases)) assert.equal(plugin.commandKind(c), k, c);
});

test("nome do comando nao vaza argumentos", () => {
  assert.equal(plugin.commandLabel("TOKEN=abc curl -H 'Authorization: x' https://a"), "curl");
  assert.equal(plugin.commandLabel('cd "C:/a b" && npm run lint -- --fix'), "npm run lint");
  assert.equal(plugin.commandLabel("git push https://user:dummy@example.invalid"), "git push");
});

test("porta e falha", () => {
  assert.equal(plugin.portOf({ output: "Local: \u001b[36mhttp://localhost:\u001b[1m5173\u001b[22m/" }), 5173);
  assert.equal(plugin.portOf("nada"), 0);
  assert.equal(plugin.failed({ status: "completed", result: { metadata: { exit: 1 } } }), true);
  assert.equal(plugin.failed({ status: "completed", result: {} }), false);
});

test("tarefa completa, subagente e permissao pelo pet", async () => {
  const got = [];
  let from;
  const onMsg = (b, r) => { got.push(JSON.parse(b)); from = r; };
  pet.on("message", onMsg);
  const until = async (f) => { for (let i = 0; i < 200; i++) { const m = got.find(f); if (m) return m; await new Promise((r) => setTimeout(r, 5)); } throw new Error("nao chegou: " + f); };
  const feed = [];
  let wake = () => {};
  const push = (type, data) => { feed.push({ type, data }); wake(); };
  const hooks = {}, replies = [];
  const reg = (name, fn) => { hooks[name] = fn; return Promise.resolve({ dispose: async () => {} }); };
  const stop = await plugin.default.setup({
    location: { directory: "C:\\x\\Loja" },
    session: { hook: reg, get: async ({ sessionID }) => (sessionID === "filho" ? { parentID: "pai" } : { location: { directory: "C:\\x\\Loja" } }) },
    tool: { hook: reg },
    permission: { reply: async (r) => { replies.push(r); } },
    event: { async *subscribe({ signal }) { while (!signal.aborted) { while (feed.length) yield feed.shift(); await new Promise((r) => { wake = r; signal.addEventListener("abort", r); }); } } },
  });
  try {
    hooks.prompt({ sessionID: "pai" });
    const s = await until((m) => m.event === "start");
    assert.equal(s.project, "Loja"); assert.equal(s.foreground, true);
    hooks["execute.before"]({ tool: "edit", sessionID: "filho", id: "c1", input: { filePath: "src/a.ts" } });
    hooks["execute.before"]({ tool: "gopets_gopets_say", sessionID: "pai", id: "c2", input: {} });
    assert.equal((await until((m) => m.event === "tool")).session, "pai");
    hooks["execute.after"]({ tool: "edit", sessionID: "filho", id: "c1", status: "error" });
    assert.equal((await until((m) => m.event === "tool_end")).status, "error");
    push("session.execution.succeeded", { sessionID: "filho" });
    push("permission.asked", { id: "per_1", sessionID: "filho", action: "shell", resources: ["rm -rf build"] });
    const ask = await until((m) => m.event === "ask");
    assert.equal(ask.detail, "rm -rf build");
    const reply = (o) => pet.send(JSON.stringify({ type: "permission.reply", request: "per_1", decision: "once", ...o }), from.port, from.address);
    reply({ token: "errado" });
    reply({ token: ask.token, decision: "always" });
    await new Promise((r) => setTimeout(r, 40));
    assert.equal(replies.length, 0, "codigo errado ou decisao invalida nao aprovam");
    reply({ token: ask.token });
    for (let i = 0; i < 100 && !replies.length; i++) await new Promise((r) => setTimeout(r, 5));
    assert.deepEqual(replies, [{ sessionID: "filho", requestID: "per_1", decision: "once" }]);
    assert.ok(!got.some((m) => m.event === "end"), "fim do subagente nao encerra a tarefa");
    push("session.execution.succeeded", { sessionID: "pai" });
    assert.equal((await until((m) => m.event === "end")).status, "ok");
    assert.equal(got.filter((m) => m.event === "tool").length, 1);
  } finally {
    pet.off("message", onMsg);
    await stop();
  }
});

async function mountPlugin(sessions) {
  const got = [];
  const onMsg = (b) => { got.push(JSON.parse(b)); };
  pet.on("message", onMsg);
  const until = async (f) => {
    for (let i = 0; i < 200; i++) {
      const m = got.find(f);
      if (m) return m;
      await new Promise((r) => setTimeout(r, 5));
    }
    throw new Error("nao chegou: " + f);
  };
  const feed = [];
  let wake = () => {};
  const push = (type, data) => { feed.push({ type, data }); wake(); };
  const hooks = {};
  const reg = (name, fn) => { hooks[name] = fn; return Promise.resolve({ dispose: async () => {} }); };
  const stop = await plugin.default.setup({
    location: { directory: "C:\\x\\GoPets" },
    session: { hook: reg, get: async ({ sessionID }) => sessions[sessionID] ?? { location: { directory: "C:\\x\\GoPets" } } },
    tool: { hook: reg },
    permission: { reply: async () => {} },
    event: { async *subscribe({ signal }) { while (!signal.aborted) { while (feed.length) yield feed.shift(); await new Promise((r) => { wake = r; signal.addEventListener("abort", r); }); } } },
  });
  return {
    got, until, push, hooks,
    cleanup: async () => { pet.off("message", onMsg); await stop(); },
  };
}

test("subagente emite worker_start, worker_end e worker info em tool e permissoes", async () => {
  const h = await mountPlugin({
    root: { location: { directory: "C:\\x\\GoPets" } },
    w1: { parentID: "root", title: "Audit auth module (@explore subagent)" },
    w2: { parentID: "root", agent: "super-long-worker-name-that-exceeds-twenty" },
    w3: { parentID: "root" },
  });
  try {
    h.push("session.execution.started", { sessionID: "root" });
    await h.until((m) => m.event === "start" && m.session === "root");

    h.push("session.execution.started", { sessionID: "w1" });
    const ws1 = await h.until((m) => m.event === "worker_start" && m.worker === "w1");
    assert.equal(ws1.session, "root");
    assert.equal(ws1.worker_name, "Audit auth module");
    assert.equal(ws1.project, "GoPets");
    assert.equal(ws1.app, "OpenCode");

    h.push("session.execution.started", { sessionID: "w2" });
    const ws2 = await h.until((m) => m.event === "worker_start" && m.worker === "w2");
    assert.equal(ws2.worker_name.length, 20);
    assert.equal(ws2.worker_name, "super-long-worker-na");

    h.push("session.execution.started", { sessionID: "w3" });
    const ws3 = await h.until((m) => m.event === "worker_start" && m.worker === "w3");
    assert.equal(ws3.worker_name, "");

    h.hooks["execute.before"]({ tool: "read", sessionID: "root", id: "r1", input: { filePath: "src/main.rs" } });
    const rt = await h.until((m) => m.event === "tool" && m.id === "r1");
    assert.equal(rt.worker, undefined);
    assert.equal(rt.worker_name, undefined);
    h.hooks["execute.after"]({ tool: "read", sessionID: "root", id: "r1", status: "completed" });
    const rte = await h.until((m) => m.event === "tool_end" && m.id === "r1");
    assert.equal(rte.worker, undefined);

    h.hooks["execute.before"]({ tool: "edit", sessionID: "w1", id: "t1", input: { filePath: "src/auth.rs" } });
    const wt = await h.until((m) => m.event === "tool" && m.id === "t1");
    assert.equal(wt.session, "root");
    assert.equal(wt.worker, "w1");
    assert.equal(wt.worker_name, "Audit auth module");
    h.hooks["execute.after"]({ tool: "edit", sessionID: "w1", id: "t1", status: "completed" });
    const wte = await h.until((m) => m.event === "tool_end" && m.id === "t1");
    assert.equal(wte.worker, "w1");
    assert.equal(wte.worker_name, "Audit auth module");

    h.push("permission.asked", { id: "p1", sessionID: "w1", action: "shell", resources: ["cargo test"] });
    const ask = await h.until((m) => m.event === "ask" && m.request === "p1");
    assert.equal(ask.worker, "w1");
    assert.equal(ask.worker_name, "Audit auth module");
    h.push("permission.replied", { requestID: "p1" });
    const ans = await h.until((m) => m.event === "answered" && m.request === "p1");
    assert.equal(ans.worker, "w1");
    assert.equal(ans.worker_name, "Audit auth module");

    h.push("form.created", { form: { id: "f1", sessionID: "w2", title: "Confirmar deploy?" } });
    const fask = await h.until((m) => m.event === "ask" && m.request === "f1");
    assert.equal(fask.worker, "w2");
    assert.equal(fask.worker_name, "super-long-worker-na");
    h.push("form.replied", { id: "f1" });
    const fans = await h.until((m) => m.event === "answered" && m.request === "f1");
    assert.equal(fans.worker, "w2");

    h.push("session.execution.succeeded", { sessionID: "w1", reason: "superseded" });
    h.push("session.execution.failed", { sessionID: "w1" });
    const we1 = await h.until((m) => m.event === "worker_end" && m.worker === "w1");
    assert.equal(we1.status, "error");
    assert.equal(we1.app, "OpenCode");

    h.push("session.execution.interrupted", { sessionID: "w2" });
    const we2 = await h.until((m) => m.event === "worker_end" && m.worker === "w2");
    assert.equal(we2.status, "stopped");

    h.push("session.execution.succeeded", { sessionID: "w3" });
    const we3 = await h.until((m) => m.event === "worker_end" && m.worker === "w3");
    assert.equal(we3.status, "ok");

    assert.equal(h.got.filter((m) => m.event === "worker_end" && m.worker === "w1").length, 1);
    assert.equal(h.got.filter((m) => m.event === "end").length, 0);
  } finally {
    await h.cleanup();
  }
});

test("already_said marca quando raiz chama gopets_say e reseta em nova ferramenta ou execucao", async () => {
  const h = await mountPlugin({
    root: { location: { directory: "C:\\x\\GoPets" } },
    child: { parentID: "root", name: "Helper" },
  });
  try {
    h.push("session.execution.started", { sessionID: "root" });
    await h.until((m) => m.event === "start");
    h.hooks["execute.before"]({ tool: "edit", sessionID: "root", id: "e1", input: { filePath: "a.rs" } });
    await h.until((m) => m.event === "tool" && m.id === "e1");
    h.hooks["execute.before"]({ tool: "mcp_gopets_say", sessionID: "root", id: "s1", input: {} });
    h.hooks["execute.before"]({ tool: "read", sessionID: "child", id: "e2", input: { filePath: "b.rs" } });
    await h.until((m) => m.event === "tool" && m.id === "e2");
    h.push("session.execution.succeeded", { sessionID: "root" });
    const end1 = await h.until((m) => m.event === "end");
    assert.equal(end1.already_said, true);

    h.got.length = 0;
    h.push("session.execution.started", { sessionID: "root" });
    await h.until((m) => m.event === "start");
    h.hooks["execute.before"]({ tool: "gopets_say", sessionID: "root", id: "s2", input: {} });
    h.hooks["execute.before"]({ tool: "read", sessionID: "root", id: "e3", input: { filePath: "c.rs" } });
    await h.until((m) => m.event === "tool" && m.id === "e3");
    h.push("session.execution.succeeded", { sessionID: "root" });
    const end2 = await h.until((m) => m.event === "end");
    assert.equal(end2.already_said, false);

    h.got.length = 0;
    h.push("session.execution.started", { sessionID: "root" });
    await h.until((m) => m.event === "start");
    h.hooks["execute.before"]({ tool: "gopets_say", sessionID: "child", id: "s3", input: {} });
    h.hooks["execute.before"]({ tool: "gopets_react", sessionID: "root", id: "r2", input: {} });
    h.push("session.execution.succeeded", { sessionID: "root" });
    const end3 = await h.until((m) => m.event === "end");
    assert.equal(end3.already_said, false);

    h.got.length = 0;
    h.push("session.execution.started", { sessionID: "root" });
    await h.until((m) => m.event === "start");
    h.hooks["execute.before"]({ tool: "gopets_say", sessionID: "root", id: "s4", input: {} });
    h.push("session.execution.started", { sessionID: "root" });
    await h.until((m) => m.event === "start" && h.got.filter((x) => x.event === "start").length === 2);
    h.push("session.execution.succeeded", { sessionID: "root" });
    const end4 = await h.until((m) => m.event === "end");
    assert.equal(end4.already_said, false);
  } finally {
    await h.cleanup();
  }
});
