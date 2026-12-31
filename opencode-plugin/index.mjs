import { define as definePlugin } from "@opencode/plugin/promise/plugin";
import dgram from "node:dgram";
import { randomBytes } from "node:crypto";
import { commandLabel, failed, filesOf, isGoPetsTool, isObj, portOf, str, toolKind } from "./classify.mjs";

const UDP_PORT = Number(process.env.GOPETS_PORT) || 49873;
const HOST = "127.0.0.1";
const BEAT_MS = 10_000;

function cleanWorkerName(info) {
  const raw = [info?.title, isObj(info?.agent) ? info.agent.name : info?.agent, info?.name, info?.slug]
    .map((v) => str(v).replace(/[\u0000-\u001f\u007f]+/g, " ").replace(/\s+/g, " ").trim())
    .find(Boolean) ?? "";
  if (!raw) return "";
  const s = raw.replace(/\s*\(@[^)]*\)\s*$/, "").trim() || raw;
  return Array.from(s).slice(0, 20).join("").trimEnd();
}

export default definePlugin({
  id: "gopets-opencode",
  async setup(ctx) {
    const sock = dgram.createSocket("udp4");
    sock.on("error", () => {});
    sock.unref();
    await new Promise((ok) => {
      sock.once("error", ok);
      sock.bind(0, HOST, ok);
    });
    const send = (payload) => {
      try { sock.send(Buffer.from(JSON.stringify(payload)), UDP_PORT, HOST, () => {}); } catch { /* pet fechado */ }
    };
    const task = (event, session, extra) => send({ cmd: "task", event, session, app: "OpenCode", ...extra });

    const roots = new Map(); // sessao -> { root, project, workerName }
    const active = new Set();
    const rootSaid = new Set(); // root session chamou gopets_say apos a ultima ferramenta
    const asks = new Map(); // pedido -> { sessionID, session, token, worker, workerName }
    const calls = new Map(); // chamada -> { session, kind, worker, workerName }

    // Subagentes contam como parte da tarefa principal.
    async function rootOf(id, seen = new Set()) {
      if (roots.has(id)) return roots.get(id);
      let found = { root: id, project: "", workerName: "", title: "", personal: false };
      if (!id || seen.has(id)) return found;
      seen.add(id);
      try {
        let timer;
        const limit = new Promise((_, no) => { timer = setTimeout(() => no(new Error("timeout")), 1500); });
        const info = await Promise.race([ctx.session.get({ sessionID: id }), limit]).finally(() => clearTimeout(timer));
        if (info?.parentID && info.parentID !== id && !seen.has(info.parentID)) {
          const parent = await rootOf(info.parentID, seen);
          found = { root: parent.root, project: parent.project, workerName: cleanWorkerName(info), title: parent.title, personal: parent.personal };
        } else {
          found.project = str(info?.location?.directory ?? ctx.location?.directory).split(/[\\/]/).filter(Boolean).pop() ?? "";
          found.title = str(info?.title).trim().slice(0, 64);
          found.personal = Boolean(info?.metadata?.gopets_personal) || found.title === "GoPets · Memória & Papo";
        }
      } catch { return found; }
      roots.set(id, found);
      return found;
    }

    // Um de cada vez, na ordem em que aconteceu.
    let queue = Promise.resolve();
    const later = (fn) => { queue = queue.then(fn).catch(() => {}); };

    async function start(sessionID, foreground) {
      const { root, project, workerName, title, personal } = await rootOf(sessionID);
      if (personal) return;
      if (root !== sessionID) {
        if (!foreground) {
          active.add(root);
          task("worker_start", root, { worker: sessionID, worker_name: workerName, project });
        }
        return;
      }
      rootSaid.delete(root);
      active.add(root);
      task("start", root, { project, foreground });
      if (foreground) send({ cmd: "voice", event: "opencode_viewed", session: root, title, project });
    }

    async function onEvent(event) {
      const type = str(event?.type);
      const data = isObj(event?.data) ? event.data : {};
      const sid = str(data.sessionID || event?.durable?.aggregateID);
      switch (type) {
        case "session.viewed": {
          if (!sid) return;
          roots.delete(sid);
          const { root, project, title, personal } = await rootOf(sid);
          if (root === sid && !personal) send({ cmd: "voice", event: "opencode_viewed", session: root, title, project });
          return;
        }
        case "session.execution.started":
          return start(sid, false);
        case "session.execution.succeeded":
        case "session.execution.failed":
        case "session.execution.interrupted": {
          // "superseded": outra execucao da mesma sessao ja assumiu
          if (data.reason === "superseded") return;
          const { root, personal } = await rootOf(sid);
          if (personal) return;
          const status = type.endsWith("succeeded") ? "ok" : type.endsWith("failed") ? "error" : "stopped";
          if (root !== sid) return task("worker_end", root, { worker: sid, status });
          const already_said = rootSaid.has(root);
          rootSaid.delete(root);
          active.delete(root);
          return task("end", root, { status, already_said });
        }
        case "session.tool.progress": {
          const call = calls.get(data.id);
          const port = call?.kind === "server" ? portOf(data.metadata) : 0;
          if (port) send({ cmd: "server", port });
          return;
        }
        case "permission.asked": {
          const resources = Array.isArray(data.resources) ? data.resources.filter((r) => typeof r === "string") : [];
          if ([data.action, ...resources].some(isGoPetsTool)) return;
          const { root, project, workerName } = await rootOf(sid);
          const isWorker = sid !== root;
          const workerExtra = isWorker ? { worker: sid, worker_name: workerName } : {};
          const token = randomBytes(16).toString("hex");
          asks.set(data.id, { sessionID: sid, session: root, token, worker: isWorker ? sid : "", workerName: isWorker ? workerName : "" });
          return task("ask", root, { project, request: data.id, token, can_reply: true, action: str(data.action), detail: [str(data.message), ...resources].filter(Boolean).join("\n").slice(0, 1500), ...workerExtra });
        }
        case "permission.replied": {
          const ask = asks.get(data.requestID);
          asks.delete(data.requestID);
          if (ask) {
            const workerExtra = ask.worker ? { worker: ask.worker, worker_name: ask.workerName } : {};
            task("answered", ask.session, { request: data.requestID, ...workerExtra });
          }
          return;
        }
        case "form.created": {
          const form = isObj(data.form) ? data.form : {};
          const formSid = str(form.sessionID);
          const { root, project, workerName } = await rootOf(formSid);
          const isWorker = formSid !== root;
          const workerExtra = isWorker ? { worker: formSid, worker_name: workerName } : {};
          asks.set(form.id, { session: root, worker: isWorker ? formSid : "", workerName: isWorker ? workerName : "" });
          return task("ask", root, { project, request: form.id, can_reply: false, action: "pergunta", detail: str(form.title), ...workerExtra });
        }
        case "form.replied":
        case "form.cancelled": {
          const ask = asks.get(data.id);
          asks.delete(data.id);
          if (ask) {
            const workerExtra = ask.worker ? { worker: ask.worker, worker_name: ask.workerName } : {};
            task("answered", ask.session, { request: data.id, ...workerExtra });
          }
        }
      }
    }

    // O token vincula o clique ao pedido de permissão pendente.
    sock.on("message", (buf) => {
      let msg;
      try { msg = JSON.parse(buf.toString()); } catch { return; }
      if (msg?.type !== "permission.reply") return;
      const ask = asks.get(msg.request);
      if (!ask?.token || ask.token !== msg.token || !["once", "reject"].includes(msg.decision)) return;
      asks.delete(msg.request);
      ctx.permission.reply({ sessionID: ask.sessionID, requestID: msg.request, decision: msg.decision })
        .catch(() => send({ cmd: "say", text: "Não consegui responder daqui. Responde lá no OpenCode.", reaction: "waiting" }));
    });

    const beat = setInterval(() => { for (const s of active) task("beat", s); }, BEAT_MS);
    beat.unref?.();

    const ac = new AbortController();
    const regs = [];
    const cleanup = async () => {
      ac.abort();
      clearInterval(beat);
      await Promise.allSettled(regs.map((r) => r.dispose()));
      for (const s of active) task("end", s, { status: "closed" });
      await new Promise((ok) => setTimeout(ok, 30));
      try { sock.close(); } catch { /* ja fechado */ }
    };
    try {
      const events = ctx.event.subscribe({ signal: ac.signal });
      (async () => {
        try {
          for await (const e of events) {
            if (ac.signal.aborted) break;
            later(() => onEvent(e));
          }
        } catch { /* fim do fluxo */ }
      })();
      regs.push(await ctx.session.hook("prompt", (e) => { later(() => start(e.sessionID, true)); }));
      regs.push(await ctx.tool.hook("execute.before", (e) => {
        if (isGoPetsTool(e.tool)) {
          if (/gopets_say$/i.test(str(e.tool))) {
            later(async () => {
              const { root } = await rootOf(e.sessionID);
              if (e.sessionID === root) rootSaid.add(root);
            });
          }
          return;
        }
        const kind = toolKind(e.tool, e.input);
        const label = isObj(e.input) && typeof e.input.command === "string" ? commandLabel(e.input.command) : "";
        const files = filesOf(e.input);
        later(async () => {
          const { root, project, workerName, personal } = await rootOf(e.sessionID);
          if (personal) return;
          const isWorker = e.sessionID !== root;
          if (!isWorker) rootSaid.delete(root);
          const workerExtra = isWorker ? { worker: e.sessionID, worker_name: workerName } : {};
          calls.set(e.id, { session: root, kind, worker: isWorker ? e.sessionID : "", workerName: isWorker ? workerName : "" });
          active.add(root);
          task("tool", root, { project, id: e.id, kind, files, label, ...workerExtra });
        });
      }));
      regs.push(await ctx.tool.hook("execute.after", (e) => {
        const status = failed(e) ? "error" : "ok";
        const port = portOf(e.status === "completed" ? e.result : undefined);
        later(() => {
          const call = calls.get(e.id);
          calls.delete(e.id);
          if (!call) return;
          if (call.kind === "server" && port) send({ cmd: "server", port });
          const workerExtra = call.worker ? { worker: call.worker, worker_name: call.workerName } : {};
          task("tool_end", call.session, { id: e.id, status, ...workerExtra });
        });
      }));
      return cleanup;
    } catch (error) {
      await cleanup();
      throw error;
    }
  },
});
