"""Regressões de chamadas sem microfone, credenciais ou requisições externas."""

import asyncio
import json
from contextlib import asynccontextmanager
from types import SimpleNamespace
from unittest.mock import AsyncMock

import httpx
import numpy as np
import pytest
from audio import DuplexAudio
from auxiliary import choices, model_key
from config import DEFAULT_MODELS, OpenCodeEndpoint, Preferences, VoiceConfig
from google.genai import types
from listening import EchoFilter, Tempo
from live_bridge import VoiceCallBridge, matches_agent_name, matches_wake_phrase
from memory import LIMITS, Memory, project_file
from opencode_client import (
    PendingPermission,
    SessionSummary,
    extract_recent_activity_steps,
)


def bridge(tmp_path, options=None):
    b = VoiceCallBridge(
        VoiceConfig(
            "fake",
            list(DEFAULT_MODELS),
            "Puck",
            OpenCodeEndpoint("http://localhost"),
            options=options or Preferences(),
            use_gopets=False,
            handle_path=tmp_path / "unused",
            personal_session_path=tmp_path / "personal.txt",
            memory_path=tmp_path / "voice_memory.md",
        )
    )
    b.opencode.current_session = SessionSummary("ses_a", "Projeto", str(tmp_path), "Repo")
    return b


def fc(name, **args):
    return types.FunctionCall(name=name, id="call_1", args=args)


def test_memory_consent_replacement_deletion(tmp_path):
    m = Memory(tmp_path / "voice_memory.md", "smart")
    m.bind("repo")
    proposal = {"fato": "Prefere respostas curtas", "escopo": "estilo"}
    assert m.request(proposal, "Gosto de resposta curta", 1)["perguntar"]
    assert not m.block()
    assert m.request({"acao": "confirmar", "fato": "outro"}, "Pode deixar como regra.", 2)["gravado"]
    assert m.items("estilo") == [proposal["fato"]]
    assert m.request(proposal, "Salva isso", 3)["ja_existia"]
    edit = dict(proposal, anterior=proposal["fato"], fato="Prefere brevidade fora de assuntos técnicos")
    assert m.request(edit, "Guarda isso", 4)["gravado"]
    assert m.items("estilo") == [edit["fato"]]
    assert m.request(dict(edit, acao="esquecer"), "Esquece essa regra", 5)["gravado"]
    assert not m.block()


@pytest.mark.parametrize("mode", ["smart", "manual", "off"])
def test_no_accidental_memory(tmp_path, mode):
    m = Memory(tmp_path / "legacy.md", mode)
    m.bind("repo")
    for i, said in enumerate(["hoje tô cansado", "só por agora", "não guarda isso", ""]):
        m.request({"fato": "Cansado"}, said, i)
    assert not m.block()
    assert not m.request({"fato": "senha: teste"}, "salva a senha", 6)["ok"]
    if mode == "off":
        assert not m.request({"fato": "A"}, "Guarda A", 8)["ok"]
        assert not m.root.exists()
    elif mode == "manual":
        assert not m.pending
        assert m.request({"fato": "Usa Windows"}, "Guarda que uso Windows", 8)["gravado"]


def test_refusal_timeout_and_scope(tmp_path):
    m = Memory(tmp_path / "old", "smart")
    m.bind("a")
    candidate = {"fato": "Prefere silêncio", "escopo": "projeto", "acao": "sugerir"}
    m.request(candidate, "Prefiro silêncio", 1)
    assert not m.request({"acao": "confirmar"}, "Só por agora", 2)["gravado"]
    m.last_suggestion = -1000
    assert not m.request(candidate, "Prefiro silêncio", 3)["ok"]
    m.request(dict(candidate, fato="Outra"), "Outra", 4)
    m.pending.expires = 0
    assert not m.request({"acao": "confirmar"}, "Sim", 5)["ok"]
    m.bind("b")
    assert not m.request({"acao": "confirmar"}, "Sim", 5)["ok"]
    assert not m.block()


def test_legacy_migrates_once_scope_and_limits(tmp_path):
    legacy = tmp_path / "voice_memory.md"
    legacy.write_text("- Usa Windows\n- token secreto\n- Usa Windows", encoding="utf8")
    m = Memory(legacy, "smart")
    m.bind("dir/a")
    assert m.items("pessoal") == ["Usa Windows"]
    m.write("pessoal", [])
    m.write("projeto", ["OpenCode"])
    m.bind("outro/a")
    assert not m.block()
    assert project_file(m.root, "dir/a") != project_file(m.root, "outro/a")
    for scope, limit in LIMITS.items():
        items = [f"Regra {i}" for i in range(limit)]
        m.write(scope, items)
        with pytest.raises(ValueError):
            m.write(scope, items + ["Estouro"])
        assert m.items(scope) == items


def test_catalog_only_explicit_go():
    models = {}
    for provider, name, cost in [
        ("opencode-go", "hy4-flash", 0.07),
        ("opencode", "hy4-flash-free", 0),
        ("opencode", "other-free", 1),
        ("unknown", "unknown-free", 0),
    ]:
        row = {"id": name, "providerID": provider, "cost": [{"input": cost, "output": cost}]}
        models[model_key(row)] = row
    paid = "opencode-go/hy4-flash"
    free = "opencode/hy4-flash-free"
    assert choices(Preferences(primary=paid, fallback=paid), models, paid) == [free]
    assert choices(Preferences(policy="prefer", fallback=paid), models, paid) == [free, paid]
    assert choices(Preferences(policy="fixed", primary=paid), models, "") == [paid]
    assert choices(Preferences(policy="same"), models, paid) == [paid]
    assert not choices(Preferences(), {}, paid)


def test_personal_rune_prefers_free_and_checks_returned_model(tmp_path):
    async def run():
        b = bridge(tmp_path)
        client = b.opencode
        requests = []
        item = {}
        model = {"id": "hy4-flash-free", "providerID": "opencode"}

        def handler(req):
            url = req.url.path
            requests.append(url)
            assert "ses_a" not in url
            if url == "/api/model":
                data = [dict(model, type="chat", enabled=True, cost=[{"input": 0, "output": 0}])]
            elif url == "/api/session" and req.method == "GET":
                data = []
            elif url == "/api/session":
                body = json.loads(req.content)
                assert body["model"] == model
                data = {"id": "ses_p", **body}
            elif url == "/api/session/active":
                data = {}
            elif url.endswith("/inbox"):
                data = []
            elif url.endswith("/message"):
                data = [
                    {"type": "assistant", "id": "m", "text": "Resposta", "finish": "stop"},
                    {"type": "user", "id": item["id"]},
                ]
            else:
                assert url == "/api/session/ses_p/prompt"
                item.update(json.loads(req.content), sessionID="ses_p", type="user")
                data = item
            return httpx.Response(200, json={"data": data})

        await client.close()
        async with httpx.AsyncClient(
            transport=httpx.MockTransport(handler), base_url="http://localhost"
        ) as h:
            client._http = h
            assert await client.ask_personal_chat(tmp_path / "personal.txt", "Clima?") == "Resposta"

    asyncio.run(run())


@pytest.mark.parametrize(
    "kind,delivery", [("fila", "queue"), ("alteracao", "steer"), ("complemento", "steer")]
)
def test_routing(tmp_path, kind, delivery):
    async def run():
        b = bridge(tmp_path)
        b.opencode.send_synthetic = AsyncMock(return_value={"session_id": "ses_a", "item_id": "msg_a"})
        result = await b._execute_tool(fc("enviar_para_opencode", tipo=kind, instrucao="Ajuste"))
        assert result["ok"]
        assert b.opencode.send_synthetic.await_args.kwargs["delivery"] == delivery
        await b.opencode.close()

    asyncio.run(run())


def test_project_always_uses_current_btw_even_idle(tmp_path):
    async def run():
        b = bridge(tmp_path, Preferences(background=False))
        oc = b.opencode
        await oc.close()
        requests = []

        def handler(req):
            path = req.url.path
            requests.append(path)
            if path.endswith("/side"):
                assert path == "/api/experimental/session/ses_a/side"
                assert set(json.loads(req.content)) == {"question"}
                return httpx.Response(200, json={"data": {"id": "ses_side"}})
            if path.endswith("/message"):
                return httpx.Response(
                    200, json={"data": [{"type": "assistant", "id": "m", "text": "Resultado"}]}
                )
            return httpx.Response(204)

        async with httpx.AsyncClient(
            transport=httpx.MockTransport(handler), base_url="http://localhost"
        ) as h:
            oc._http = h
            await b._execute_tool(fc("enviar_para_opencode", tipo="consulta", instrucao="Qual versão?"))
            await asyncio.gather(*b._bg_tasks)
            assert requests[-1] == "/api/session/ses_side"
            assert "Resultado" in b._pending_system_notes[0]
            assert len(requests) == 4

    asyncio.run(run())


def test_stale_result_and_permission_isolation(tmp_path):
    async def run():
        b = bridge(tmp_path)
        oc = b.opencode
        oc.pending_permissions["a"] = PendingPermission("a", "ses_a", "edit", "")
        oc.send_synthetic = AsyncMock()
        oc.get_session = AsyncMock(return_value=SessionSummary("ses_b", "B", "B", "B"))
        oc.recent_context = AsyncMock(return_value="")
        oc.set_voice_instruction = AsyncMock()
        oc.list_sessions = AsyncMock(return_value=[])
        oc.is_session_busy = AsyncMock(return_value=False)
        oc.latest_reply_with_id = AsyncMock(return_value=("", ""))

        async def side(_):
            await b._announce_session_switch(await oc.switch_session("ses_b"), speak=False)
            raise TimeoutError

        oc.ask_side_and_cleanup = side
        b._save_handle("old")
        await b._run_side_consulta("Projeto A", "a")
        assert not b._pending_system_notes and not b._handle
        assert not oc.pending_permissions
        assert not (await oc.reply_permission("once", "a"))["ok"]
        oc.send_synthetic.assert_not_awaited()
        await oc.close()

    asyncio.run(run())


def test_permission_never_uses_last_or_always(tmp_path):
    async def run():
        b = bridge(tmp_path)
        oc = b.opencode
        oc.pending_permissions["a"] = PendingPermission("a", "ses_a", "edit", "")
        assert not (await oc.reply_permission("always", "a"))["ok"]
        assert not (await oc.reply_permission("once"))["ok"]
        assert not (await oc.reply_permission("once", "b"))["ok"]
        assert "a" in oc.pending_permissions
        await oc.close()

    asyncio.run(run())


def test_final_does_not_disappear_after_highlight(tmp_path):
    async def run():
        b = bridge(tmp_path)
        oc = b.opencode
        oc.latest_reply_with_id = AsyncMock(return_value=("m2", "Falta validar no Windows."))
        oc.latest_diff_summary = AsyncMock(return_value="main.rs")
        await b._on_gopets_control(
            {"action": "highlight", "session": "ses_a", "mood": "good_news", "message": "Layout pronto"}
        )
        await b._on_opencode_event(
            "session.text.ended",
            {"sessionID": "ses_a", "assistantMessageID": "m2", "text": "Falta validar no Windows."},
        )
        for _ in range(2):
            await b._on_opencode_event("session.execution.succeeded", {"sessionID": "ses_a"})
        assert len(b._pending_system_notes) == 2
        assert "Windows" in b._pending_system_notes[1]
        await oc.close()

    asyncio.run(run())


def test_pause_drops_audio_and_finishes_task(tmp_path):
    async def run():
        b = bridge(tmp_path)
        a = b._audio = DuplexAudio(asyncio.get_running_loop())
        a._enqueue_mic(bytes(1024))
        old = a.capture_epoch
        b._task_pause = True
        b._enter_pause(0)
        for _ in range(60):
            a._enqueue_mic(bytes(1024))
        assert a.suspended and a.mic_queue.empty()
        await b._on_opencode_event("session.execution.succeeded", {"sessionID": "ses_a"})
        assert b._resume_reason == "task" and b._pause_result == "concluiu"
        a.suspend(False)
        a._enqueue_mic(bytes(1024), old)
        assert a.mic_queue.empty()
        await b.opencode.close()

    asyncio.run(run())


def test_restricted_wake_blocks_tools_and_history(tmp_path):
    assert not matches_wake_phrase("depois tudo volta ao normal", "", "Geodo")
    assert not matches_wake_phrase("Geodo agora", "", "Geodo")
    assert not matches_agent_name("conversei com o Geodo", "Geodo")

    async def run():
        b = bridge(tmp_path)
        b._set_wake_only(True)
        b._user_transcript_buf.append("Muda o menu")
        b._flush_user_transcript()
        assert not b._call_history
        b.opencode.send_synthetic = AsyncMock()
        assert not (await b._execute_tool(fc("enviar_para_opencode", tipo="alteracao", instrucao="muda")))[
            "ok"
        ]
        b.opencode.send_synthetic.assert_not_awaited()
        await b.opencode.close()

    asyncio.run(run())


def test_activity_status():
    def step(status):
        return extract_recent_activity_steps(
            [
                {
                    "type": "assistant",
                    "content": [
                        {
                            "type": "tool",
                            "name": "bash",
                            "state": {"status": status, "input": {"command": "cargo test"}},
                        }
                    ],
                }
            ]
        )[0]

    assert len({step(x) for x in ("running", "error", "completed")}) == 3


def test_echo_and_tempo():
    signal = np.random.default_rng(7).integers(-3000, 3000, 4800, dtype=np.int16)
    echo = EchoFilter()
    echo.rendered(signal.tobytes())
    mic = np.interp(np.arange(0, 768, 1.5), np.arange(768), signal[:768]).astype("<i2")
    assert max(abs(np.frombuffer(echo.filter(mic.tobytes()), dtype="<i2"))) < 3
    for ratio in [0.9, 1.0, 1.1, 1.2]:
        tempo = Tempo(ratio)
        result = b"".join(tempo.process(signal.tobytes()) for _ in range(10)) + tempo.process(b"", True)
        assert abs(len(result) * ratio - signal.nbytes * 10) < 1100


def test_fake_live_two_turns_and_barge_in(tmp_path):
    async def run():
        b = bridge(tmp_path)
        audio = b._audio = DuplexAudio(asyncio.get_running_loop())

        class Fake:
            count = 0

            async def receive(self):
                self.count += 1
                if self.count == 1:
                    yield types.LiveServerMessage(
                        server_content=types.LiveServerContent(
                            input_transcription=types.Transcription(text="me explica o projeto"),
                            model_turn=types.Content(
                                parts=[types.Part(inline_data=types.Blob(data=bytes(2400)))]
                            ),
                        )
                    )
                    assert audio.is_playing
                    yield types.LiveServerMessage(
                        server_content=types.LiveServerContent(interrupted=True, turn_complete=True)
                    )
                else:
                    assert not audio.is_playing
                    yield types.LiveServerMessage(
                        server_content=types.LiveServerContent(
                            input_transcription=types.Transcription(text="E os testes?"), turn_complete=True
                        )
                    )
                    b.stop_event.set()

        session = Fake()

        @asynccontextmanager
        async def connect(**kwargs):
            yield session

        api = SimpleNamespace(aio=SimpleNamespace(live=SimpleNamespace(connect=connect)))
        for m in DEFAULT_MODELS:
            config = b._build_live_config(m, experimental_flags=True)
            assert config.realtime_input_config.automatic_activity_detection.silence_duration_ms == 720
        await asyncio.wait_for(b._run_single_live_session(api, DEFAULT_MODELS[0], experimental_flags=True), 2)
        assert len(b._call_history) == 2
        await b.opencode.close()

    asyncio.run(run())


def test_memory_cannot_change_confirmed_proposal(tmp_path):
    m = Memory(tmp_path / "old.md", "smart")
    m.bind("project")
    assert m.request({"fato": "Primeira"}, "Isso seria melhor", 1)["perguntar"]
    assert m.request({"fato": "Outra"}, "Pode deixar como regra", 2)["salvo"] == "Primeira"
    assert m.items("pessoal") == ["Primeira"]


def test_history_bounded_redacted_and_disabled(tmp_path):
    async def run():
        b = bridge(tmp_path)
        for i in range(30):
            b._record_call_turn("Pessoa", str(i))
        b._record_call_turn("Pessoa", "minha senha é teste")
        path = b._context_file_for("ses_a")
        assert len(path.read_text(encoding="utf8").splitlines()) == 20
        assert "teste" not in path.read_text(encoding="utf8")
        b.memory.mode = "off"
        b._load_call_history("ses_a")
        assert b._call_history == []
        b._record_call_turn("Pessoa", "privado")
        assert "privado" not in path.read_text(encoding="utf8")
        await b.opencode.close()

    asyncio.run(run())


def test_fallback_stays_on_original_session(tmp_path):
    async def run():
        b = bridge(tmp_path)
        oc = b.opencode
        await oc.close()

        def handle(req):
            if req.url.path.endswith("/synthetic"):
                oc.current_session = SessionSummary("ses_b", "B", "B", "B")
                return httpx.Response(404)
            assert req.url.path == "/api/session/ses_a/prompt"
            assert json.loads(req.content)["delivery"] == "queue"
            return httpx.Response(
                200, json={"data": {**json.loads(req.content), "sessionID": "ses_a", "type": "user"}}
            )

        async with httpx.AsyncClient(
            transport=httpx.MockTransport(handle), base_url="http://localhost"
        ) as http:
            oc._http = http
            assert (await oc.send_synthetic("A", delivery="queue"))["session_id"] == "ses_a"

    asyncio.run(run())


def test_queue_cancel_only_voice_items(tmp_path):
    async def run():
        b = bridge(tmp_path)
        oc = b.opencode
        await oc.close()

        def handle(req):
            if req.method == "DELETE":
                assert req.url.path == "/api/session/ses_a/inbox/msg_a"
                return httpx.Response(204)
            return httpx.Response(
                200,
                json={
                    "data": [
                        {
                            "id": "msg_a",
                            "sessionID": "ses_a",
                            "delivery": "queue",
                            "payload": {"metadata": {"source": "gopets_voice"}},
                        },
                        {"id": "msg_b", "sessionID": "ses_a", "delivery": "queue", "payload": {}},
                    ]
                },
            )

        async with httpx.AsyncClient(
            transport=httpx.MockTransport(handle), base_url="http://localhost"
        ) as http:
            oc._http = http
            assert await oc.cancel_last_queued()

    asyncio.run(run())


def test_no_dispatch_for_brainstorm_and_late_execution(tmp_path):
    async def run():
        b = bridge(tmp_path)
        b.opencode.send_synthetic = AsyncMock(return_value={"session_id": "ses_a", "item_id": "msg_a"})
        b.opencode.interrupt = AsyncMock()
        b._last_spoken = "Só uma ideia, não implemente agora"
        call = fc("enviar_para_opencode", tipo="alteracao", instrucao="Troca")
        assert not (await b._execute_tool(call))["ok"]
        b.opencode.send_synthetic.assert_not_awaited()
        b._last_spoken = "Para de falar"
        assert not (await b._execute_tool(fc("interromper_opencode")))["ok"]
        b.opencode.interrupt.assert_not_awaited()
        b._last_spoken = "Quando terminar transforma em botão"
        await b._execute_tool(call)
        assert b.opencode.send_synthetic.await_args.kwargs["delivery"] == "queue"
        await b.opencode.close()

    asyncio.run(run())


def test_permission_requires_announced_id_and_next_turn(tmp_path):
    async def run():
        b = bridge(tmp_path)
        oc = b.opencode
        b._active_session = AsyncMock()
        oc.reply_permission = AsyncMock(return_value={"ok": True})
        event = {
            "type": "permission.asked",
            "data": {"sessionID": "ses_a", "action": "teste", "id": "p1", "resources": []},
        }
        await oc._dispatch_sse("", json.dumps(event), b._on_opencode_event)
        call = fc("responder_permissao_opencode", request_id="p1", decisao="once")
        assert not (await b._execute_tool(call))["ok"]
        assert await b._deliver_next_pending_note()
        b._user_transcript_buf.append("pode liberar uma vez")
        b._flush_user_transcript()
        reject = fc("responder_permissao_opencode", request_id="p1", decisao="reject")
        assert not (await b._execute_tool(reject))["ok"]
        assert (await b._execute_tool(call))["ok"]
        assert not (await b._execute_tool(call))["ok"]
        oc.reply_permission.assert_awaited_once_with("once", "p1")
        b._user_turn += 1
        assert not (await b._execute_tool(call))["ok"]
        await oc.close()

    asyncio.run(run())


def test_sse_events_update_status_without_speech(tmp_path):
    async def run():
        b = bridge(tmp_path)
        for kind, data in [
            ("tool.input.started", {"name": "bash"}),
            ("tool.called", {"input": {"command": "cargo test"}}),
            ("tool.success", {"metadata": {"exitCode": 1}}),
            ("model.selected", {"model": {"id": "new", "providerID": "opencode-go"}}),
            (
                "inbox.enqueued",
                {"inboxID": "msg", "item": {"delivery": "queue", "payload": {"text": "Menu"}}},
            ),
        ]:
            await b._on_opencode_event("session." + kind, dict(sessionID="ses_a", id="call", **data))
        assert not b._pending_system_notes
        assert "falhou" in b._progress[-1]
        assert b._pending_items["msg"] == "Menu"
        assert b.opencode.current_session.model_id == "new"
        assert not b._tools_running
        await b.opencode.close()

    asyncio.run(run())


def test_quota_failure_closes_without_switching(tmp_path, monkeypatch):
    from unittest.mock import Mock

    import live_bridge

    async def run():
        b = bridge(tmp_path)
        oc = b.opencode
        oc.bind_session = AsyncMock(return_value=oc.current_session)
        oc.recent_context = AsyncMock(return_value="")
        oc.is_session_busy = AsyncMock(return_value=False)
        oc.latest_reply_with_id = AsyncMock(return_value=("", ""))
        oc.set_voice_instruction = AsyncMock()
        oc.clear_voice_instruction = AsyncMock()
        oc.list_sessions = AsyncMock(return_value=[])
        oc.watch_events = AsyncMock()
        b.gopets.send_error = Mock()
        monkeypatch.setattr(live_bridge.genai, "Client", Mock())
        monkeypatch.setattr(DuplexAudio, "start", lambda self: None)
        b._run_single_live_session = AsyncMock(side_effect=RuntimeError("429 RESOURCE_EXHAUSTED"))
        assert await b.run() == 4
        b._run_single_live_session.assert_awaited_once()
        oc.clear_voice_instruction.assert_awaited_once()
        assert "Cota" in b.gopets.send_error.call_args.args[0]

    asyncio.run(run())


@pytest.mark.parametrize("ptt,restricted", [(False, False), (True, False), (False, True)])
def test_live_open_mic_by_default_and_optional_key_release(tmp_path, monkeypatch, ptt, restricted):
    import live_bridge

    async def run():
        monkeypatch.setenv("APPDATA", str(tmp_path))
        prefs = Preferences.load()
        assert not prefs.ptt
        prefs.ptt = ptt
        b = bridge(tmp_path, prefs)
        assert not b._wake_only
        b._wake_only = restricted
        b._local_wake = None
        audio = b._audio = DuplexAudio(asyncio.get_running_loop(), ptt=prefs.ptt)
        key = False
        monkeypatch.setattr(live_bridge, "pressed", lambda: key)
        sent = asyncio.Queue()
        frame = np.full(512, 1600, dtype=np.int16).tobytes()

        class Live:
            async def send_realtime_input(self, **msg):
                sent.put_nowait(msg)

            async def receive(self):
                nonlocal key
                audio.mic_queue.put_nowait(frame)
                if ptt or restricted:
                    while not audio.mic_queue.empty():
                        await asyncio.sleep(0)
                    await asyncio.sleep(0.01)
                    assert sent.empty()
                    key = True
                    audio.mic_queue.put_nowait(frame)
                assert (await sent.get())["audio"].data == frame
                key = False
                audio.mic_queue.put_nowait(frame)
                if ptt or restricted:
                    assert await sent.get() == {"audio_stream_end": True}
                    audio.mic_queue.put_nowait(frame)
                    await asyncio.sleep(0.1)
                    assert sent.empty()
                else:
                    assert (await sent.get())["audio"].data == frame
                b.stop_event.set()
                yield types.LiveServerMessage()

        @asynccontextmanager
        async def connect(**kwargs):
            yield Live()

        api = SimpleNamespace(aio=SimpleNamespace(live=SimpleNamespace(connect=connect)))
        await asyncio.wait_for(b._run_single_live_session(api, DEFAULT_MODELS[0], experimental_flags=True), 2)
        await b.opencode.close()

    asyncio.run(run())


def test_memory_file_operations_are_not_consent(tmp_path):
    m = Memory(tmp_path / "legacy.md", "smart")
    m.bind("a")
    m.write("projeto", ["Use Rust"])
    m.request({"fato": "Use Go", "escopo": "projeto"}, "Salva o arquivo e testa", 1)
    m.request({"acao": "esquecer", "fato": "Use Rust", "escopo": "projeto"}, "Apaga o arquivo", 2)
    assert m.items("projeto") == ["Use Rust"]


def test_unrelated_note_cancels_memory_question(tmp_path):
    async def run():
        b = bridge(tmp_path)
        b._active_session = AsyncMock()
        await b._load_long_memory()
        assert b.memory.request({"fato": "Prefere respostas curtas"}, "Prefiro frases curtas", 1)["perguntar"]
        await b._send_system_note("[Resposta da consulta] Quer que eu siga?")
        assert await b._deliver_next_pending_note()
        assert not b.memory.request({"acao": "confirmar"}, "Sim", 2)["ok"]
        assert not b.memory.block()
        await b.opencode.close()

    asyncio.run(run())


def test_error_event_survives_unavailable_latest_message(tmp_path):
    async def run():
        b = bridge(tmp_path)
        oc = b.opencode
        oc.latest_reply_with_id = AsyncMock(side_effect=httpx.ReadTimeout("indisponível"))
        oc.latest_diff_summary = AsyncMock(return_value="")
        await b._on_opencode_event("session.execution.failed", {"sessionID": "ses_a"})
        assert "erro" in b._pending_system_notes[0]
        await oc.close()

    asyncio.run(run())
