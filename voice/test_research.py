"""Cenários do Rune em memória, sem enviar perguntas ou consumir cota."""

import asyncio
import json
from contextlib import asynccontextmanager
from unittest.mock import AsyncMock

import httpx
import pytest

import auxiliary
from auxiliary import PERSONAL_CHAT_TITLE, RESEARCH_RULES, SEARCH_PROMPT, ResearchError
from config import Preferences
from test_workflow import bridge, fc


FREE = {"id": "hy4-flash-free", "providerID": "opencode"}
OTHER = {"id": "deepseek-v4.1-flash-free", "providerID": "opencode"}
GO = {"id": "hy4-flash", "providerID": "opencode-go"}
FINAL = {"type": "assistant", "finish": "stop", "content": [{"type": "text", "text": "Resposta final"}]}
PARTIAL = {"type": "assistant", "finish": "tool-calls", "text": "Ainda pesquisando"}
LIMIT = {"type": "idle", "outcome": "failed", "error": {"type": "provider.free-limit", "status": 429}}


def data(value):
    return httpx.Response(200, json={"data": value})


class Rune:
    def __init__(self):
        self.raw = dict(
            id="ses_p",
            title=PERSONAL_CHAT_TITLE,
            model=FREE,
            permissions=RESEARCH_RULES,
            metadata={"gopets_personal": True, "gopets_aux": "personal-v2"},
        )
        self.posts = []
        self.switches = []
        self.busy = False
        self.queue = []
        self.user = {"type": "user", "id": "msg_old"}
        self.messages = lambda: [FINAL, self.user]
        self.current = lambda: [self.user]
        self.lost = False

    def __call__(self, req):
        path = req.url.path
        if path == "/api/session":
            assert req.method == "GET" and req.url.params["search"] == PERSONAL_CHAT_TITLE
            return data(
                [dict(self.raw, id="ses_a"), dict(self.raw, id="ses_unrelated", metadata={}), self.raw]
            )
        if path == "/api/session/ses_missing":
            return httpx.Response(404)
        if path == "/api/session/active":
            return data({"ses_p": {"type": "running"}} if self.busy else {})
        if path == "/api/model":
            return data(
                [
                    dict(m, enabled=True, type="chat", cost=[{"input": 0, "output": 0}])
                    for m in [FREE, OTHER, GO]
                ]
            )
        assert path.startswith("/api/session/ses_p")
        if path.endswith("/inbox"):
            return data(self.queue)
        if path.endswith("/model"):
            self.raw["model"] = json.loads(req.content)["model"]
            self.switches.append(self.raw["model"])
            return httpx.Response(204)
        if path.endswith("/prompt"):
            self.user = dict(json.loads(req.content), type="user", sessionID="ses_p")
            self.posts.append(self.user)
            if self.lost:
                raise httpx.ReadTimeout("resposta perdida")
            return data(self.user)
        if path.endswith("/message"):
            return data(self.current() if req.url.params.get("type") == "user" else self.messages())
        assert path == "/api/session/ses_p"
        if req.method == "PATCH":
            self.raw.update(json.loads(req.content))
            return httpx.Response(204)
        return data(self.raw)


@asynccontextmanager
async def connected(tmp_path, handler, options=None):
    b = bridge(tmp_path, options)
    await b.opencode.close()
    async with httpx.AsyncClient(transport=httpx.MockTransport(handler), base_url="http://localhost") as http:
        b.opencode._http = http
        yield b


@pytest.fixture(autouse=True)
def fast_poll(monkeypatch):
    monkeypatch.setattr(auxiliary, "POLL_SECONDS", 0)


def test_recovers_owned_chat_and_switches_in_place(tmp_path):
    async def run():
        r = Rune()
        r.raw.update(metadata={"gopets_personal": True}, permissions=[])
        async with connected(tmp_path, r, Preferences(policy="fixed", primary="opencode-go/hy4-flash")) as b:
            path = b.cfg.personal_session_path
            path.write_text("ses_missing")
            for q in ["A", "B"]:
                assert await b.opencode.ask_personal_chat(path, q) == "Resposta final"
            assert path.read_text() == "ses_p"
            assert r.switches == [GO] and len(r.posts) == 2
            assert r.raw["permissions"] == RESEARCH_RULES
            assert r.raw["metadata"]["gopets_aux"] == "personal-v2"

    asyncio.run(run())


def test_free_limit_only_retries_in_same_chat(tmp_path):
    async def run():
        r = Rune()
        r.messages = lambda: [LIMIT if len(r.posts) == 1 else FINAL, r.user]
        async with connected(tmp_path, r) as b:
            assert await b.opencode.ask_personal_chat(b.cfg.personal_session_path, "A") == "Resposta final"
            assert r.switches == [OTHER] and len(r.posts) == 2
            assert r.posts[0]["id"] != r.posts[1]["id"]

    asyncio.run(run())


@pytest.mark.parametrize("outcome,status", [("failed", "falhou"), ("interrupted", "interrompida")])
def test_terminal_errors_do_not_use_previous_reply_or_resubmit(tmp_path, outcome, status):
    async def run():
        r = Rune()
        r.messages = lambda: [{"type": "idle", "outcome": outcome}, PARTIAL, r.user, FINAL]
        async with connected(tmp_path, r) as b:
            with pytest.raises(ResearchError):
                await b.opencode.ask_personal_chat(b.cfg.personal_session_path, "A")
            assert b.opencode.auxiliary.status == status and len(r.posts) == 1 and not r.switches

    asyncio.run(run())


def test_lost_ack_queue_slow_search_and_reconnect(tmp_path):
    async def run():
        r = Rune()
        r.lost = True
        polls = 0

        def messages():
            nonlocal polls
            polls += 1
            if polls == 1:
                r.queue = [r.user]
                return [FINAL, {"id": "msg_old", "type": "user"}]
            r.queue = []
            if polls == 2:
                r.busy = True
                raise httpx.ReadTimeout("rede")
            if polls <= 40:
                r.busy = polls < 40
                return [PARTIAL, r.user, FINAL]
            return [FINAL, r.user]

        r.messages = messages
        r.current = lambda: [m for m in messages() if m["type"] == "user"]
        async with connected(tmp_path, r) as b:
            a = b.opencode.auxiliary
            a.progress = AsyncMock()
            assert (
                await b.opencode.ask_personal_chat(b.cfg.personal_session_path, "A", timeout_sec=0)
                == "Resposta final"
            )
            a.progress.assert_awaited_once()
            assert len(r.posts) == 1 and not r.switches and polls == 41

    asyncio.run(run())


def test_voice_checks_rune_and_deduplicates_while_running_and_after(tmp_path):
    async def run():
        r = Rune()
        async with connected(tmp_path, r) as b:
            started = asyncio.Event()
            done = asyncio.Event()

            async def ask(*args, on_accept):
                on_accept("msg_p")
                r.busy = True
                b.opencode.personal_session_id = "ses_p"
                b.opencode.auxiliary.status = "pesquisando"
                started.set()
                await done.wait()
                r.busy = False
                return "Resposta final"

            b.opencode.ask_personal_chat = AsyncMock(side_effect=ask)
            search = fc("pesquisar_cotidiano", pergunta="Limites da API?")
            status = fc("consultar_pesquisa_pessoal")
            assert (await b._execute_tool(search))["ok"]
            assert (await b._execute_tool(search))["duplicada"]
            await asyncio.wait_for(started.wait(), 2)
            assert (await b._execute_tool(status))["status"] == "pesquisando"
            other = fc("pesquisar_cotidiano", pergunta="Outra pergunta")
            assert not (await b._execute_tool(other))["novo_pedido_enviado"]
            r.busy = False
            assert (await b._execute_tool(status))["status"] == "conferindo_resultado"
            done.set()
            await b._research_job
            assert (await b._execute_tool(status))["resposta"] == "Resposta final"
            assert (await b._execute_tool(search))["duplicada"]
            assert len(b._pending_system_notes) == 1
            b.opencode.ask_personal_chat.assert_awaited_once()

    asyncio.run(run())


def test_call_restart_observes_saved_session_without_new_submission(tmp_path):
    async def run():
        r = Rune()
        r.busy = True
        r.user.update(text=SEARCH_PROMPT + "A", metadata={"source": "gopets_personal"})

        def messages():
            r.busy = False
            return [r.user]

        async with connected(tmp_path, r) as b:
            p = b.cfg.personal_session_path
            p.write_text("ses_p")
            assert (await b._execute_tool(fc("consultar_pesquisa_pessoal")))["status"] == "pesquisando"
            with pytest.raises(ResearchError, match="ocupado"):
                await b.opencode.ask_personal_chat(p, "B")
            r.current = messages
            assert await b.opencode.ask_personal_chat(p, "A") == "Resposta final"
            assert not r.posts and not r.switches

    asyncio.run(run())


def test_btw_timeout_checks_running_before_cleanup(tmp_path):
    async def run():
        calls = []

        def handler(req):
            path = req.url.path
            calls.append(path.split("/")[-1])
            if path.endswith("/side"):
                return data({"id": "ses_side"})
            if path.endswith("/wait"):
                if calls.count("wait") == 1:
                    raise httpx.ReadTimeout("ainda em execução")
                return httpx.Response(204)
            if path.endswith("/active"):
                return data({"ses_side": {"type": "running"}})
            if path.endswith("/message"):
                return data([FINAL])
            assert path.endswith("/ses_side") and req.method == "DELETE"
            return httpx.Response(204)

        async with connected(tmp_path, handler) as b:
            assert (await b.opencode.ask_side_and_cleanup("A"))["reply"] == "Resposta final"
            assert calls == ["side", "wait", "active", "wait", "message", "ses_side"]

    asyncio.run(run())


@pytest.mark.parametrize("response", [httpx.Response(503), httpx.Response(200, json={"data": []})])
def test_unconfirmed_activity_never_creates_chat_or_resubmits(tmp_path, response):
    async def run():
        r = Rune()

        def handler(req):
            if req.url.path == "/api/session/active":
                return response
            return r(req)

        async with connected(tmp_path, handler) as b:
            p = b.cfg.personal_session_path
            p.write_text("ses_p")
            with pytest.raises((httpx.HTTPStatusError, ValueError)):
                await b.opencode.ask_personal_chat(p, "A")
            assert b.opencode.auxiliary.status == "sem_confirmacao"
            assert p.read_text() == "ses_p" and not r.posts and not r.switches

    asyncio.run(run())


def test_timeout_does_not_replay_previous_turn_or_pending_text(tmp_path):
    async def run():
        r = Rune()
        r.messages = lambda: [PARTIAL, r.user, FINAL]
        async with connected(tmp_path, r) as b:
            with pytest.raises(ResearchError, match="sem entregar"):
                await b.opencode.ask_personal_chat(b.cfg.personal_session_path, "A")
            assert b.opencode.auxiliary.status == "sem_confirmacao" and len(r.posts) == 1

    asyncio.run(run())
