// Entende o que cada ferramenta do agente esta fazendo.
export const isObj = (x) => x !== null && typeof x === "object";
export const str = (x) => (typeof x === "string" ? x : "");

export function isGoPetsTool(tool) {
  return /(^|[^a-z0-9])gopets_(status|say|react|highlight)$/i.test(str(tool));
}

// Tipo do comando de terminal. A ordem importa: "npm run test" antes de "npm run ...".
export function commandKind(command) {
  const c = str(command).slice(0, 400);
  if (/\b(vitest|jest|pytest|playwright\s+test|(cargo|go|dotnet|deno|bun|npm|pnpm|yarn)\s+(run\s+)?test)\b/i.test(c)) return "test";
  if (/\b((npm|pnpm|yarn|bun)\s+(run\s+)?(dev|start|serve|preview)|next\s+dev|astro\s+dev|nuxt\s+dev|flask\s+run|uvicorn|http\.server|manage\.py\s+runserver|php\s+(-S|artisan\s+serve)|rails\s+s(erver)?|wrangler\s+dev)\b/i.test(c)) return "server";
  if (/\bvite(\s+(dev|serve)|\s+--?\w|\s*$)/i.test(c)) return "server";
  if (/\b((npm|pnpm|yarn|bun)\s+(i|install|add|ci)|pip3?\s+install|cargo\s+(add|install)|uv\s+(add|sync|pip)|poetry\s+(add|install)|winget\s+install)\b/i.test(c)) return "install";
  if (/\b(cargo\s+(build|check|clippy)|(npm|pnpm|yarn|bun)\s+(run\s+)?build|vite\s+build|tsc|make|cmake|go\s+build|dotnet\s+build|gradlew?|mvn)\b/i.test(c)) return "build";
  if (/^\s*(git|gh)\s/i.test(c)) return "git";
  if (/^\s*(rg|grep|find|ls|dir|fd|Get-ChildItem|Select-String)\b/i.test(c)) return "search";
  if (/^\s*(cat|type|head|tail|Get-Content)\b/i.test(c)) return "read";
  return "command";
}

// So o programa e o subcomando: nunca argumentos, que podem ter senhas ou tokens.
export function commandLabel(command) {
  let c = str(command).split(/\r?\n/).find((l) => l.trim()) ?? "";
  c = c.replace(/^\s*cd\s+("[^"]*"|'[^']*'|\S+)\s*(&&|;)\s*/i, "");
  const words = c.trim().split(/\s+/);
  while (words.length && /^\w+=/.test(words[0])) words.shift();
  const program = (words[0] ?? "").replace(/["']/g, "").split(/[\\/]/).pop();
  const out = [program];
  if (/^(npm|pnpm|yarn|bun|cargo|git|gh|go|dotnet|docker|deno|uv|pip3?|npx|opencode)(\.\w+)?$/i.test(program)) {
    for (const w of words.slice(1, words[1] === "run" ? 3 : 2)) {
      if (!/^[a-z][a-z0-9:_-]{0,24}$/i.test(w)) break;
      out.push(w);
    }
  }
  return out.join(" ");
}

export function toolKind(tool, input) {
  const t = str(tool).toLowerCase();
  if (/todo/.test(t)) return "todo";
  if (/(bash|shell|terminal|exec|command)/.test(t)) return commandKind(input?.command);
  if (/(web|fetch|browse)/.test(t)) return "web";
  if (/write|create/.test(t)) return "create";
  if (/edit|patch/.test(t)) return "edit";
  if (/(grep|glob|search|find|list|^ls$|lsp)/.test(t)) return "search";
  if (/read/.test(t)) return "read";
  if (/(task|agent|delegate)/.test(t)) return "delegate";
  return "command";
}

export function filesOf(input) {
  if (!isObj(input)) return [];
  const out = [];
  for (const k of ["filePath", "file_path", "path", "file", "filename", "files", "paths"]) {
    for (const v of [input[k]].flat()) if (typeof v === "string" && v.trim()) out.push(v.trim().slice(0, 260));
  }
  const patch = str(input.patchText ?? input.patch);
  for (const m of patch.matchAll(/^\*\*\* (?:Add|Update|Delete) File: (.+)$/gm)) out.push(m[1].trim());
  return [...new Set(out)].slice(0, 12);
}

function textOf(value, depth = 0) {
  if (typeof value === "string") return value.slice(-4000);
  if (depth > 4 || !isObj(value)) return "";
  return Object.values(value).slice(0, 40).map((v) => textOf(v, depth + 1)).join("\n").slice(-8000);
}

export function portOf(value) {
  const clean = textOf(value).replace(/\u001b\[[0-9;]*m/g, "");
  const m = clean.match(/(?:localhost|127\.0\.0\.1|0\.0\.0\.0|\[::1?\]):(\d{2,5})\b/);
  const port = m ? Number(m[1]) : 0;
  return port >= 80 && port <= 65535 ? port : 0;
}

export function failed(event) {
  if (event.status === "error") return true;
  const meta = event.result?.metadata;
  const code = isObj(meta) ? meta.exit ?? meta.exitCode : undefined;
  return typeof code === "number" && code !== 0;
}
