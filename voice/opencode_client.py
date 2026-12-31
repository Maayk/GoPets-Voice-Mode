"""Cliente assíncrono para o OpenCode Dev (Rune) v2: vínculo estrito por sessão, steer e SSE."""

from __future__ import annotations

import asyncio
import base64
import json
import re
import uuid
from dataclasses import dataclass, field
from pathlib import Path
from typing import Any, Awaitable, Callable

import httpx
from auxiliary import PERSONAL_CHAT_TITLE, Auxiliary, receipt
from config import OpenCodeEndpoint, Preferences
from memory import safe

CODE_FENCE_RE = re.compile(r"```[\s\S]*?```", re.MULTILINE)
WHITESPACE_RE = re.compile(r"\s+")


@dataclass(slots=True)
class SessionSummary:
    id: str
    title: str
    directory: str
    project_name: str
    viewed: int = 0
    updated: int = 0
    agent: str = ""
    model_id: str = ""
    provider_id: str = ""

    @property
    def display_title(self) -> str:
        t = self.title.strip()
        if t:
            return t
        if self.project_name:
            return f"Chat em {self.project_name}"
        return self.id[:12]


@dataclass(slots=True)
class PendingPermission:
    request_id: str
    session_id: str
    action: str
    message: str
    resources: list[str] = field(default_factory=list)


def clean_for_voice(text: str, max_chars: int = 900) -> str:
    """Remove blocos longos de código e normaliza texto para o agente de voz resumir rápido."""
    if not text:
        return ""
    cleaned = CODE_FENCE_RE.sub(" [código omitido] ", text)
    cleaned = WHITESPACE_RE.sub(" ", cleaned).strip()
    if len(cleaned) > max_chars:
        half = max(40, (max_chars - 5) // 2)
        cleaned = cleaned[:half].rstrip() + " […] " + cleaned[-half:].lstrip()
    return cleaned


def _extract_message_text(msg: dict[str, Any]) -> str:
    """Extrai o texto humano de uma mensagem (user ou assistant) no formato OpenCode Rune v2 ou v1."""
    if not isinstance(msg, dict):
        return ""
    direct = msg.get("text")
    if isinstance(direct, str) and direct.strip():
        return direct.strip()
    content = msg.get("content")
    if isinstance(content, str) and content.strip():
        return content.strip()
    texts: list[str] = []
    if isinstance(content, list):
        for block in content:
            if isinstance(block, dict) and block.get("type") == "text":
                t = str(block.get("text") or "").strip()
                if t:
                    texts.append(t)
    parts = msg.get("parts")
    if not texts and isinstance(parts, list):
        for part in parts:
            if isinstance(part, dict) and part.get("type") == "text":
                t = str(part.get("text") or "").strip()
                if t:
                    texts.append(t)
    return "\n".join(texts)


def extract_assistant_message(messages: list[dict[str, Any]]) -> tuple[str, str]:
    """Retorna (message_id, texto) da resposta mais recente do assistente no formato Rune v2/v1."""
    for msg in messages:
        mtype = str(msg.get("type") or msg.get("role") or "")
        if mtype != "assistant":
            continue
        text = _extract_message_text(msg)
        if text:
            return str(msg.get("id") or "").strip(), text
    return "", ""


def extract_assistant_text(messages: list[dict[str, Any]]) -> str:
    """Extrai o texto final mais recente do assistente no formato OpenCode Rune v2 (e fallback v1)."""
    _, text = extract_assistant_message(messages)
    return text


def build_session_context_summary(messages: list[dict[str, Any]], max_turns: int = 10, max_chars: int = 2600) -> str:
    """Resume as últimas mensagens (usuário, voz sintética e assistente) de um chat para hidratar o contexto da chamada."""
    lines: list[str] = []
    for msg in messages:
        mtype = str(msg.get("type") or msg.get("role") or "")
        if mtype not in ("user", "synthetic", "assistant"):
            continue
        raw_text = _extract_message_text(msg)
        if not raw_text:
            continue
        snippet = safe(clean_for_voice(raw_text, max_chars=460))
        who = "Usuário" if mtype == "user" else ("Usuário (voz)" if mtype == "synthetic" else "Agente")
        lines.append(f"- {who}: {snippet}")
        if len(lines) >= max_turns:
            break
    # Mensagens vêm em ordem desc (mais recente primeiro); invertendo fica cronológico.
    lines.reverse()
    joined = "\n".join(lines)
    if len(joined) > max_chars:
        joined = "…" + joined[-max_chars:]
    return joined


def extract_recent_activity_steps(messages: list[dict[str, Any]], max_steps: int = 8) -> list[str]:
    """Extrai os passos/ferramentas mais recentes do agente (edições, testes, prints, etc.) em ordem cronológica."""
    steps: list[str] = []
    for msg in messages:
        if str(msg.get("type") or msg.get("role") or "") != "assistant":
            continue
        content = msg.get("content")
        if not isinstance(content, list):
            continue
        for block in reversed(content):
            if not isinstance(block, dict):
                continue
            btype = str(block.get("type") or "")
            if "tool" not in btype:
                continue
            tname = str(block.get("name") or block.get("tool") or "tool").strip()
            state = block.get("state") if isinstance(block.get("state"), dict) else {}
            status = str(state.get("status") or state.get("type") or "")
            suffix = f" [{status}]" if status else ""
            meta = state.get("metadata") if isinstance(state.get("metadata"), dict) else {}
            inner_calls = meta.get("toolCalls") if isinstance(meta.get("toolCalls"), list) else []
            if inner_calls:
                for ic in reversed(inner_calls):
                    if not isinstance(ic, dict):
                        continue
                    itool = str(ic.get("tool") or tname).strip()
                    iinp = ic.get("input") if isinstance(ic.get("input"), dict) else {}
                    hint = (
                        iinp.get("path")
                        or iinp.get("filePath")
                        or iinp.get("command")
                        or iinp.get("message")
                        or iinp.get("pattern")
                        or ""
                    )
                    hint_s = WHITESPACE_RE.sub(" ", str(hint)).strip()[:70]
                    steps.append(safe((f"{itool}: {hint_s}" if hint_s else itool) + suffix))
                    if len(steps) >= max_steps:
                        break
            else:
                inp = state.get("input") if isinstance(state.get("input"), dict) else {}
                hint = (
                    inp.get("path")
                    or inp.get("filePath")
                    or inp.get("command")
                    or inp.get("code")
                    or ""
                )
                hint_s = WHITESPACE_RE.sub(" ", str(hint)).strip()[:70]
                steps.append(safe((f"{tname}: {hint_s}" if hint_s else tname) + suffix))
            if len(steps) >= max_steps:
                break
        if len(steps) >= max_steps:
            break
    steps.reverse()
    return steps


def summarize_diffs(diffs: list[dict[str, Any]], max_files: int = 10) -> str:
    """Resume arquivos alterados sem despejar patch bruto."""
    if not diffs:
        return ""
    names: list[str] = []
    for item in diffs:
        if not isinstance(item, dict):
            continue
        raw_path = str(item.get("file") or item.get("path") or item.get("filename") or "").strip()
        if not raw_path:
            continue
        base = Path(raw_path).name or raw_path
        adds = item.get("additions")
        dels = item.get("deletions")
        if isinstance(adds, int) and isinstance(dels, int):
            names.append(f"{base} (+{adds}/-{dels})")
        else:
            names.append(base)
        if len(names) >= max_files:
            break
    return ", ".join(names)


def parse_session(raw: dict[str, Any]) -> SessionSummary | None:
    if not isinstance(raw, dict):
        return None
    if raw.get("parentID"):
        return None
    sid = str(raw.get("id") or "").strip()
    if not sid:
        return None
    loc = raw.get("location")
    directory = str(loc.get("directory") if isinstance(loc, dict) else "").strip()
    project_name = Path(directory).name if directory else ""
    time_info = raw.get("time") if isinstance(raw.get("time"), dict) else {}
    viewed = int(time_info.get("viewed") or 0)
    updated = int(time_info.get("updated") or time_info.get("created") or 0)
    model_obj = raw.get("model") if isinstance(raw.get("model"), dict) else {}
    return SessionSummary(
        id=sid,
        title=str(raw.get("title") or "").strip(),
        directory=directory,
        project_name=project_name,
        viewed=viewed,
        updated=updated,
        agent=str(raw.get("agent") or ""),
        model_id=str(model_obj.get("id") or ""),
        provider_id=str(model_obj.get("providerID") or ""),
    )


def is_personal_chat_raw(raw: dict[str, Any]) -> bool:
    if not isinstance(raw, dict):
        return False
    meta = raw.get("metadata")
    if isinstance(meta, dict) and meta.get("gopets_personal"):
        return True
    title = str(raw.get("title") or "").strip()
    return title in (PERSONAL_CHAT_TITLE, "GoPets · Consulta de voz")


def pick_best_session(sessions: list[dict[str, Any]]) -> SessionSummary | None:
    """Escolhe a sessão raiz mais recentemente visualizada/atualizada no OpenCode Dev (Rune), ignorando o chat pessoal do GoPets."""
    parsed = [
        s
        for raw in sessions
        if not is_personal_chat_raw(raw) and (s := parse_session(raw)) is not None
    ]
    if not parsed:
        return None
    parsed.sort(key=lambda s: (s.viewed, s.updated), reverse=True)
    return parsed[0]


EventCallback = Callable[[str, dict[str, Any]], Awaitable[None]]


class OpenCodeClient:
    """Cliente HTTP + SSE para o servidor local do OpenCode Dev (Rune), vinculado a uma sessão específica."""

    def __init__(self, endpoint: OpenCodeEndpoint, options: Preferences | None = None) -> None:
        self.auxiliary = Auxiliary(self, options or Preferences())
        self.endpoint = endpoint
        self._headers = self._build_headers(endpoint.password)
        self._http = httpx.AsyncClient(
            base_url=endpoint.url,
            headers=self._headers,
            timeout=httpx.Timeout(20.0, connect=5.0),
        )
        self.current_session: SessionSummary | None = None
        self.pinned: bool = False
        self.pending_permissions: dict[str, PendingPermission] = {}
        self._child_to_root: dict[str, str] = {}
        self._instruction_session_id: str | None = None
        self.ephemeral_side_ids: set[str] = set()
        self.personal_session_id: str | None = None

    @staticmethod
    def _build_headers(password: str) -> dict[str, str]:
        headers = {"Accept": "application/json"}
        if password:
            token = base64.b64encode(f"opencode:{password}".encode("utf-8")).decode("ascii")
            headers["Authorization"] = f"Basic {token}"
        return headers

    async def close(self) -> None:
        await self._http.aclose()

    async def info(self) -> dict[str, Any]:
        resp = await self._http.get("/api/info")
        resp.raise_for_status()
        return resp.json()

    async def list_sessions(self, limit: int = 12) -> list[SessionSummary]:
        resp = await self._http.get(
            "/api/session",
            params={"limit": str(limit), "order": "desc", "parentID": "null"},
        )
        resp.raise_for_status()
        payload = resp.json()
        raw_list = payload.get("data", []) if isinstance(payload, dict) else payload
        results = [
            s
            for raw in raw_list
            if not is_personal_chat_raw(raw) and (s := parse_session(raw)) is not None
        ]
        results.sort(key=lambda s: (s.viewed, s.updated), reverse=True)
        return results

    @staticmethod
    def assistant_text(message: dict[str, Any]) -> str:
        return safe(clean_for_voice(_extract_message_text(message)))

    async def ask_personal_chat(self, storage_path: Path, prompt: str, *, timeout_sec: float = 90.0, on_accept=None) -> str:
        return await self.auxiliary.ask(prompt, self.current_session, storage_path, timeout_sec, on_accept=on_accept)

    async def cancel_last_queued(self) -> bool:
        """Só cancela itens de voz ainda na fila da sessão de origem."""
        cur = self.current_session
        if cur is None:
            return False
        url = f"/api/session/{cur.id}/inbox"
        res = await self._http.get(url)
        res.raise_for_status()
        for item in reversed(res.json()["data"]):
            meta = item.get("payload", {}).get("metadata") or {}
            if (item.get("delivery") == "queue" and meta.get("source") == "gopets_voice"
                    and item.get("sessionID") == cur.id and cur is self.current_session):
                deleted = await self._http.delete(f"{url}/{item['id']}")
                deleted.raise_for_status()
                return deleted.status_code == 204
        return False

    async def get_session(self, session_id: str) -> SessionSummary | None:
        resp = await self._http.get(f"/api/session/{session_id}")
        resp.raise_for_status()
        raw = resp.json()
        data = raw.get("data", raw) if isinstance(raw, dict) else {}
        return None if is_personal_chat_raw(data) else parse_session(data)

    async def bind_session(self, preferred_id: str | None = None, *, pin: bool = False) -> SessionSummary:
        """Vincula a ponte a um chat específico existente. NUNCA cria sessão nova sozinho."""
        if preferred_id:
            found = await self.get_session(preferred_id)
            if found is not None:
                self.current_session = found
                self.pinned = pin
                return found
            raise RuntimeError("O chat escolhido não está disponível.")

        sessions = await self.list_sessions(limit=15)
        if sessions:
            self.current_session = sessions[0]
            self.pinned = pin and bool(preferred_id)
            return sessions[0]

        raise RuntimeError("Nenhum chat aberto no OpenCode. Abra um chat no OpenCode Dev primeiro.")

    async def switch_session(self, session_id: str, *, pin: bool = True) -> SessionSummary:
        found = await self.get_session(session_id)
        if found is None:
            raise RuntimeError(f"Sessão {session_id} não encontrada no OpenCode.")
        self.pending_permissions.clear()
        self.current_session = found
        self.pinned = pin
        return found

    async def resolve_root_session_id(self, session_id: str) -> str:
        """Resolve se um sessionID pertence à sessão atual (diretamente ou como subagente filho)."""
        if not session_id:
            return ""
        if self.current_session and session_id == self.current_session.id:
            return session_id
        if session_id in self._child_to_root:
            return self._child_to_root[session_id]
        try:
            resp = await self._http.get(f"/api/session/{session_id}")
            if resp.status_code != 200:
                return session_id
            raw = resp.json()
            data = raw.get("data", raw) if isinstance(raw, dict) else {}
            parent = str(data.get("parentID") or "").strip()
            root = parent or session_id
            self._child_to_root[session_id] = root
            return root
        except Exception:
            return session_id

    async def is_bound_session(self, session_id: str) -> bool:
        if not session_id or self.current_session is None:
            return False
        if session_id == self.current_session.id:
            return True
        root = await self.resolve_root_session_id(session_id)
        return root == self.current_session.id

    async def active_sessions(self) -> dict[str, Any]:
        resp = await self._http.get("/api/session/active")
        resp.raise_for_status()
        payload = resp.json()
        if not isinstance(payload, dict) or not isinstance(payload.get("data"), dict):
            raise ValueError("O Rune não confirmou a atividade das sessões.")
        return payload["data"]

    async def is_session_busy(self, session_id: str | None = None) -> bool:
        sid = session_id or (self.current_session.id if self.current_session else "")
        if not sid:
            return False
        return sid in await self.active_sessions()

    async def send_prompt(
        self,
        text: str,
        *,
        delivery: str = "steer",
    ) -> dict[str, Any]:
        """Envia instrução ou complemento estritamente para o chat vinculado (nunca cria chat novo)."""
        if self.current_session is None:
            raise RuntimeError("Nenhum chat vinculado. Escolha um chat no menu do Geodo primeiro.")
        sid = self.current_session.id
        mode = delivery if delivery in ("steer", "queue") else "steer"
        resp = await self._http.post(
            f"/api/session/{sid}/prompt",
            json={"text": text, "delivery": mode},
        )
        resp.raise_for_status()
        return {"session_id": sid, "delivery": mode, "channel": "prompt", "data": resp.json()}

    async def send_synthetic(
        self,
        text: str,
        *,
        description: str | None = None,
        delivery: str = "steer",
        resume: bool = True,
        metadata: dict[str, Any] | None = None,
    ) -> dict[str, Any]:
        """Envia mensagem sintética (etiqueta curta na UI + relato completo pro modelo) via POST /synthetic."""
        if self.current_session is None:
            raise RuntimeError("Nenhum chat vinculado. Escolha um chat no menu do Geodo primeiro.")
        sid = self.current_session.id
        mode = delivery if delivery in ("steer", "queue") else "steer"
        item_id = "msg_" + uuid.uuid4().hex
        body: dict[str, Any] = {"id": item_id, "text": text, "delivery": mode, "resume": resume}
        if description:
            body["description"] = description
        if metadata:
            body["metadata"] = metadata
        resp = await self._http.post(f"/api/session/{sid}/synthetic", json=body)
        if resp.status_code in (404, 405):
            # Mesmo no fallback, o destino foi capturado antes do primeiro await.
            resp = await self._http.post(f"/api/session/{sid}/prompt",
                                         json={k: v for k, v in body.items() if k != "description"})
            channel = "prompt"
        else:
            channel = "synthetic"
        item = receipt(resp, sid, item_id, "user" if channel == "prompt" else "synthetic")
        if item.get("delivery") != mode:
            raise ValueError("O Rune não confirmou a forma de entrega.")
        return {"session_id": sid, "delivery": mode, "channel": channel, "item_id": item_id, "data": resp.json()}

    async def is_side_thread(self, session_id: str) -> bool:
        """Retorna True se session_id for uma side thread /btw (efêmera ou aberta manualmente)."""
        if not session_id:
            return False
        if session_id in self.ephemeral_side_ids:
            return True
        try:
            resp = await self._http.get(f"/api/experimental/session/{session_id}/side/metadata")
            if resp.status_code == 200:
                payload = resp.json()
                data = payload.get("data") if isinstance(payload, dict) else None
                if isinstance(data, dict) and data.get("mainSessionID"):
                    self.ephemeral_side_ids.add(session_id)
                    return True
        except Exception:
            pass
        return False

    async def ask_side_and_cleanup(self, question: str, *, timeout_sec: float = 90.0, on_accept=None) -> dict[str, Any]:
        """Abre um /btw paralelo com o contexto atual, aguarda a resposta, lê e apaga o /btw logo depois."""
        if self.current_session is None:
            raise RuntimeError("Nenhum chat vinculado.")
        sid = self.current_session.id
        create = await self._http.post(
            f"/api/experimental/session/{sid}/side",
            json={"question": question},
        )
        create.raise_for_status()
        raw = create.json()
        data = raw.get("data", raw) if isinstance(raw, dict) else {}
        side_id = str(data.get("id") or "").strip()
        if not re.fullmatch(r"ses_[A-Za-z0-9_]+", side_id) or side_id == sid or (self.current_session and side_id == self.current_session.id):
            raise RuntimeError("OpenCode não retornou ID do /btw.")
        if data.get("parentID") not in (None, sid):
            raise ValueError("Consulta retornada em outro projeto.")
        if on_accept:
            on_accept(side_id)
        self.ephemeral_side_ids.add(side_id)
        finished = False
        try:
            while True:
                try:
                    wait_resp = await self._http.post(
                        f"/api/experimental/session/{side_id}/wait",
                        timeout=httpx.Timeout(timeout_sec, connect=8.0),
                    )
                    wait_resp.raise_for_status()
                    break
                except httpx.ReadTimeout:
                    if not await self.is_session_busy(side_id):
                        break
            finished = True
            reply = await self.latest_reply(side_id)
            return {"ok": True, "side_id": side_id, "reply": reply}
        finally:
            try:
                if finished:
                    await self._http.delete(f"/api/session/{side_id}", timeout=5.0)
            except Exception:
                pass
            self.ephemeral_side_ids.discard(side_id)

    async def set_voice_instruction(self, agent_name: str, user_title: str = "") -> bool:
        """Anexa instrução de chamada de voz ativa na sessão vinculada (removida ao encerrar ou trocar)."""
        if self.current_session is None:
            return False
        sid = self.current_session.id
        if self._instruction_session_id and self._instruction_session_id != sid:
            await self.clear_voice_instruction()
        who = agent_name.strip() or "Geodo"
        title_part = f' ("{user_title.strip()}")' if user_title.strip() else ""
        instruction = (
            f"Chamada de voz ao vivo ativa com {who} (GoPets). O usuário{title_part} está falando por voz em tempo real.\n"
            f"- Mensagens sintéticas vindas de {who} trazem relatos falados pelo usuário: trate-as como a voz real dele, "
            "levando em conta todos os detalhes, sintomas e pistas relatados.\n"
            "- Trabalhe normalmente. A voz já confirma o envio. Evite narrar etapas mecânicas. "
            f"Use gopets_highlight com session={sid} só para uma descoberta relevante ou decisão que precise do usuário. "
            "Não duplique a conclusão. No final diga o que mudou, como foi validado e o que falta."
        )
        try:
            resp = await self._http.put(
                f"/api/experimental/session/{sid}/instructions/entries/gopets-voice",
                json={"value": instruction},
            )
            if 200 <= resp.status_code < 300:
                self._instruction_session_id = sid
                return True
        except Exception:
            pass
        return False

    async def clear_voice_instruction(self) -> None:
        """Remove a instrução temporária de chamada de voz da sessão vinculada."""
        sid = self._instruction_session_id
        if not sid:
            return
        self._instruction_session_id = None
        try:
            await self._http.delete(
                f"/api/experimental/session/{sid}/instructions/entries/gopets-voice",
                timeout=5.0,
            )
        except Exception:
            pass

    async def interrupt(self) -> bool:
        if self.current_session is None:
            return False
        resp = await self._http.post(f"/api/session/{self.current_session.id}/interrupt")
        resp.raise_for_status()
        body = resp.json()
        return body.get("interrupted") is True

    async def latest_reply_with_id(self, session_id: str | None = None) -> tuple[str, str]:
        sid = session_id or (self.current_session.id if self.current_session else None)
        if not sid:
            return "", ""
        resp = await self._http.get(
            f"/api/session/{sid}/message",
            params={"limit": "8", "order": "desc", "type": "assistant"},
        )
        resp.raise_for_status()
        payload = resp.json()
        msgs = payload.get("data", []) if isinstance(payload, dict) else payload
        msg_id, raw = extract_assistant_message(msgs)
        return msg_id, safe(clean_for_voice(raw))

    async def latest_reply(self, session_id: str | None = None) -> str:
        _, text = await self.latest_reply_with_id(session_id)
        return text

    async def recent_context(self, session_id: str | None = None, limit: int = 12) -> str:
        sid = session_id or (self.current_session.id if self.current_session else None)
        if not sid:
            return ""
        try:
            resp = await self._http.get(
                f"/api/session/{sid}/message",
                params={"limit": str(limit), "order": "desc"},
            )
            resp.raise_for_status()
            payload = resp.json()
            msgs = payload.get("data", []) if isinstance(payload, dict) else payload
            return build_session_context_summary(msgs)
        except Exception:
            return ""

    async def recent_activity_steps(self, session_id: str | None = None, limit: int = 8) -> list[str]:
        """Lê os últimos passos/ferramentas (edições, testes, prints) do agente na sessão atual."""
        sid = session_id or (self.current_session.id if self.current_session else None)
        if not sid:
            return []
        try:
            resp = await self._http.get(
                f"/api/session/{sid}/message",
                params={"limit": "12", "order": "desc", "type": "assistant"},
            )
            resp.raise_for_status()
            payload = resp.json()
            msgs = payload.get("data", []) if isinstance(payload, dict) else payload
            return extract_recent_activity_steps(msgs, max_steps=limit)
        except Exception:
            return []

    async def git_recent_activity(self, directory: str | None = None, limit: int = 8) -> dict[str, Any]:
        """Lê os últimos commits e alterações locais do repo da sessão (rápido e somente leitura)."""
        target_dir = (directory or (self.current_session.directory if self.current_session else "")).strip()
        if not target_dir or not Path(target_dir).is_dir():
            return {"git_repo": False, "commits": [], "uncommitted": []}

        async def _run_git(*args: str) -> tuple[int, str]:
            try:
                proc = await asyncio.create_subprocess_exec(
                    "git",
                    "-C",
                    target_dir,
                    *args,
                    stdout=asyncio.subprocess.PIPE,
                    stderr=asyncio.subprocess.DEVNULL,
                )
                out, _ = await asyncio.wait_for(proc.communicate(), timeout=2.0)
                return proc.returncode or 0, out.decode("utf-8", errors="replace").strip()
            except Exception:
                return 1, ""

        rc_log, out_log = await _run_git(
            "log",
            f"-n{limit}",
            "--date=short",
            "--pretty=format:%h (%ad) %s",
        )
        if rc_log != 0:
            return {"git_repo": False, "commits": [], "uncommitted": []}

        rc_st, out_st = await _run_git("status", "--short")
        commits = [line.strip() for line in out_log.splitlines() if line.strip()][:limit]
        uncommitted = [line.strip() for line in out_st.splitlines() if line.strip()][:15] if rc_st == 0 else []
        return {
            "git_repo": True,
            "commits": commits,
            "uncommitted": uncommitted,
        }

    async def latest_diff_summary(self, session_id: str | None = None) -> str:
        sid = session_id or (self.current_session.id if self.current_session else None)
        if not sid:
            return ""
        try:
            resp = await self._http.get(f"/api/session/{sid}/diff")
            resp.raise_for_status()
            payload = resp.json()
            diffs = payload.get("data", []) if isinstance(payload, dict) else payload
            return summarize_diffs(diffs)
        except Exception:
            return ""

    async def reply_permission(self, decision: str, request_id: str | None = None) -> dict[str, Any]:
        """Aprovação vinculada ao pedido anunciado. Permissões persistentes só na interface."""
        target = self.pending_permissions.get(request_id or "")
        cur = self.current_session
        if (decision not in ("once", "reject") or not target or not cur
                or not await self.is_bound_session(target.session_id)
                or cur is not self.current_session or self.pending_permissions.get(target.request_id) is not target):
            return {"ok": False, "error": "Pedido ausente, inválido ou de outro chat."}
        norm = decision
        resp = await self._http.post(
            f"/api/session/{target.session_id}/permission/{target.request_id}/reply",
            json={"decision": norm},
        )
        resp.raise_for_status()
        if resp.status_code != 204:
            raise ValueError("O Rune não confirmou a permissão.")
        self.pending_permissions.pop(target.request_id, None)
        return {
            "ok": True,
            "decision": norm,
            "action": target.action,
            "request_id": target.request_id,
        }

    async def watch_events(self, on_event: EventCallback, stop_event: asyncio.Event) -> None:
        """Escuta GET /api/event via SSE sem compressão gzip e com detecção rápida de queda (read timeout)."""
        backoff = 1.0
        while not stop_event.is_set():
            try:
                async with httpx.AsyncClient(
                    base_url=self.endpoint.url,
                    headers={
                        **self._headers,
                        "Accept": "text/event-stream",
                        "Accept-Encoding": "identity",
                        "Cache-Control": "no-cache",
                    },
                    timeout=httpx.Timeout(connect=8.0, read=40.0, write=8.0, pool=8.0),
                ) as sse_client:
                    async with sse_client.stream("GET", "/api/event") as resp:
                        resp.raise_for_status()
                        backoff = 1.0
                        event_name = ""
                        data_lines: list[str] = []
                        async for raw_line in resp.aiter_lines():
                            if stop_event.is_set():
                                break
                            line = raw_line.strip("\r")
                            if line == "":
                                if data_lines:
                                    await self._dispatch_sse(event_name, "\n".join(data_lines), on_event)
                                event_name = ""
                                data_lines = []
                                continue
                            if line.startswith(":"):
                                continue
                            if line.startswith("event:"):
                                event_name = line[6:].strip()
                            elif line.startswith("data:"):
                                data_lines.append(line[5:].lstrip())
            except asyncio.CancelledError:
                break
            except Exception:
                if stop_event.is_set():
                    break
                await asyncio.sleep(backoff)
                backoff = min(backoff * 1.5, 5.0)

    async def _dispatch_sse(self, event_name: str, raw_data: str, on_event: EventCallback) -> None:
        try:
            payload = json.loads(raw_data)
        except ValueError:
            return
        if not isinstance(payload, dict):
            return

        etype = str(payload.get("type") or event_name or "").strip()
        data = payload.get("data") if isinstance(payload.get("data"), dict) else {}
        if not data and isinstance(payload, dict):
            data = payload
        # Alguns eventos duráveis do Rune trazem aggregateID fora de data
        if not data.get("sessionID"):
            durable = payload.get("durable")
            if isinstance(durable, dict) and durable.get("aggregateID"):
                data = {**data, "sessionID": durable["aggregateID"]}
        if not etype:
            return

        if etype == "permission.asked":
            req_id = str(data.get("id") or data.get("requestID") or "").strip()
            sid = str(data.get("sessionID") or "").strip()
            origin = self.current_session
            if req_id and sid and await self.is_bound_session(sid) and origin is self.current_session:
                resources = [r for r in (data.get("resources") or []) if isinstance(r, str)]
                self.pending_permissions[req_id] = PendingPermission(
                    request_id=req_id,
                    session_id=sid,
                    action=str(data.get("action") or "ação"),
                    message=str(data.get("message") or ""),
                    resources=resources[:4],
                )
        elif etype == "permission.replied":
            req_id = str(data.get("requestID") or data.get("id") or "").strip()
            self.pending_permissions.pop(req_id, None)

        await on_event(etype, data)
