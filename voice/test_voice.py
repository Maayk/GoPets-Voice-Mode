"""Testes unitários da ponte de voz do GoPets para OpenCode Dev (Rune)."""

from __future__ import annotations

import asyncio
import json
from pathlib import Path

import numpy as np
from audio import PlaybackBuffer, SilenceGate, SoundBank, pcm16_rms
from config import OpenCodeEndpoint, VoiceConfig, discover_opencode_endpoint
from live_bridge import (
    VoiceCallBridge,
    _make_short_label,
    build_system_prompt,
    build_tools,
    infer_agent_gender,
    matches_agent_name,
    matches_wake_phrase,
    supports_affective_flags,
)
from opencode_client import (
    PERSONAL_CHAT_TITLE,
    SessionSummary,
    build_session_context_summary,
    clean_for_voice,
    extract_assistant_text,
    extract_recent_activity_steps,
    is_personal_chat_raw,
    pick_best_session,
    summarize_diffs,
)


def test_discover_opencode_reads_rune_service_json(monkeypatch, tmp_path: Path) -> None:
    svc = tmp_path / "service.json"
    svc.write_text(
        json.dumps({"url": "http://0.0.0.0:28894", "password": "dummy", "version": "0.0.0-dev-1638"}),
        encoding="utf-8",
    )
    monkeypatch.delenv("OPENCODE_URL", raising=False)
    monkeypatch.delenv("OPENCODE_PASSWORD", raising=False)
    monkeypatch.delenv("OPENCODE_SERVER_PASSWORD", raising=False)
    monkeypatch.setattr("config.opencode_service_candidates", lambda: [svc])

    ep = discover_opencode_endpoint()
    assert ep.url == "http://127.0.0.1:28894"
    assert ep.password == "dummy"
    assert ep.version == "0.0.0-dev-1638"


def test_discover_opencode_env_override(monkeypatch) -> None:
    monkeypatch.setenv("OPENCODE_URL", "http://0.0.0.0:4096/")
    monkeypatch.setenv("OPENCODE_PASSWORD", "abc")
    ep = discover_opencode_endpoint()
    assert ep.url == "http://127.0.0.1:4096"
    assert ep.password == "abc"
    assert ep.source == "env"


def test_extract_assistant_text_v2_and_clean_code_blocks() -> None:
    msgs = [
        {"type": "idle", "id": "m1"},
        {
            "type": "assistant",
            "id": "m2",
            "content": [
                {"type": "reasoning", "text": "pensamento interno que nao deve ser falado"},
                {"type": "text", "text": "Pronto! Ajustei o parser.\n```rust\nfn main() {}\n```\nOs testes passaram."},
            ],
        },
    ]
    raw = extract_assistant_text(msgs)
    assert "pensamento interno" not in raw
    cleaned = clean_for_voice(raw)
    assert "fn main()" not in cleaned
    assert "Ajustei o parser." in cleaned
    assert "Os testes passaram." in cleaned


def test_pick_best_session_prefers_most_recently_viewed_root() -> None:
    sessions = [
        {"id": "ses_child", "parentID": "ses_old", "time": {"viewed": 999999}},
        {"id": "ses_old", "title": "Antiga", "location": {"directory": r"C:\Proj\A"}, "time": {"viewed": 100, "updated": 500}},
        {"id": "ses_now", "title": "Atual", "location": {"directory": r"C:\Proj\GoPets"}, "time": {"viewed": 900, "updated": 900}},
    ]
    best = pick_best_session(sessions)
    assert best is not None
    assert best.id == "ses_now"
    assert best.project_name == "GoPets"


def test_summarize_diffs_formats_basenames() -> None:
    diffs = [
        {"file": r"C:\Projetos\GoPets\src\main.rs", "additions": 12, "deletions": 2},
        {"path": "voice/live_bridge.py"},
    ]
    summary = summarize_diffs(diffs)
    assert "main.rs (+12/-2)" in summary
    assert "live_bridge.py" in summary


def test_silence_gate_and_hangover() -> None:
    silent = np.zeros(512, dtype=np.int16).tobytes()
    loud = (np.ones(512, dtype=np.int16) * 4000).tobytes()
    assert pcm16_rms(silent) == 0.0
    assert pcm16_rms(loud) > 0.1

    gate = SilenceGate(threshold=0.01, hangover_sec=0.5)
    assert gate.evaluate(silent, now=1.0) == (False, False)
    assert gate.evaluate(loud, now=2.0) == (True, False)
    # Durante hangover ainda transmite para não cortar fim da frase
    assert gate.evaluate(silent, now=2.3) == (True, False)
    # Depois do hangover, encerra o turno de áudio
    assert gate.evaluate(silent, now=2.7) == (False, True)
    # Silêncio subsequente não dispara novamente
    assert gate.evaluate(silent, now=3.0) == (False, False)


def test_playback_buffer_flushes_immediately_on_barge_in() -> None:
    buf = PlaybackBuffer()
    buf.push(b"\x01\x02" * 100)
    assert buf.has_audio
    chunk = buf.pop_into(10)
    assert chunk == b"\x01\x02" * 5
    buf.clear()
    assert not buf.has_audio
    assert buf.pop_into(8) == b"\x00" * 8


def test_prompt_and_tools_definition() -> None:
    sess = SessionSummary(id="ses_1", title="Bug do botão", directory=r"C:\GoPets", project_name="GoPets")
    prompt = build_system_prompt(sess, user_title="Alex", recent_context="- Usuário: vamos arrumar o botão", agent_name="Luna")
    assert "Luna" in prompt
    assert "Bug do botão" in prompt
    assert "GoPets" in prompt
    assert "Alex" in prompt
    assert "vamos arrumar o botão" in prompt
    assert "HIGHLIGHT DO AGENTE" in prompt
    assert "ZERO ALUCINAÇÃO" in prompt
    assert "MCP secreto" in prompt
    assert "resumo preguiçoso" in prompt
    assert "espiando" in prompt  # proibido explicitamente
    assert "fiação no código" in prompt  # proibido explicitamente
    tools = build_tools()
    by_name = {fd.name: fd for fd in tools[0].function_declarations}
    assert {
        "enviar_para_opencode",
        "consultar_status_opencode",
        "interromper_opencode",
        "responder_permissao_opencode",
        "listar_sessoes_opencode",
        "trocar_sessao_opencode",
        "pausar_chamada",
        "pesquisar_cotidiano",
        "salvar_memoria_pessoal",
        "alterar_modo_escuta",
    } <= set(by_name)
    assert "ÚNICO canal" in (by_name["enviar_para_opencode"].description or "")
    assert "etiqueta" in by_name["enviar_para_opencode"].parameters.properties
    assert supports_affective_flags("gemini-2.5-flash-native-audio-preview-12-2025")
    assert not supports_affective_flags("gemini-3.1-flash-live-preview")
    assert _make_short_label("Mariana", "alteracao", "bug na praça", "colisão na Praça") == "🎙️ Mariana: colisão na Praça"
    assert "(consulta)" in _make_short_label("Mariana", "consulta", "quais commits?", "")


def test_gender_inference_and_pause_snooze_resume() -> None:
    from google.genai import types

    assert infer_agent_gender("Nico", "Aoede") == "m"
    assert infer_agent_gender("Geodo", "Aoede") == "m"
    assert infer_agent_gender("Jarvis", "Kore") == "m"
    assert infer_agent_gender("Mariana", "Fenrir") == "f"
    assert infer_agent_gender("Luna", "Puck") == "f"
    # Nome neutro cai para o gênero da voz escolhida
    assert infer_agent_gender("Pixel", "Aoede") == "f"
    assert infer_agent_gender("Pixel", "Fenrir") == "m"

    sess = SessionSummary(id="ses_1", title="Praça", directory=r"C:\Sandbox", project_name="Sandbox")
    p_masc = build_system_prompt(sess, agent_name="Nico", voice_name="Aoede")
    assert "eu sou o Nico" in p_masc
    assert "parceiro de programação" in p_masc

    p_fem = build_system_prompt(sess, agent_name="Mariana", voice_name="Aoede")
    assert "eu sou a Mariana" in p_fem
    assert "parceira de programação" in p_fem

    cfg = VoiceConfig(
        api_key="test",
        models=["gemini-4-live"],
        voice_name="Aoede",
        agent_name="Nico",
        opencode=OpenCodeEndpoint(url="http://127.0.0.1:28894"),
        use_gopets=False,
    )
    bridge = VoiceCallBridge(cfg)

    async def scenario() -> None:
        res = await bridge._execute_tool(types.FunctionCall(id="p1", name="pausar_chamada", args={"minutos": 5}))
        assert res["ok"] is True
        assert res["minutos"] == 5
        assert bridge._pending_pause_minutes == 5
        assert "quietinho" in res["dica"]

        bridge._enter_pause(5)
        assert bridge._paused is True
        first_until = bridge._pause_until_epoch
        assert first_until and first_until > 0

        bridge._snooze_pause(5)
        assert bridge._pause_until_epoch >= first_until + 295

        bridge._request_resume("manual")
        assert bridge._paused is False
        assert bridge._resume_event.is_set()

        # Pausa indeterminada (0) -> adiar +5m transforma em timer de 5 min
        bridge._enter_pause(0)
        assert bridge._pause_until_epoch == 0
        bridge._snooze_pause(5)
        assert bridge._pause_until_epoch > 0

        # Histórico local da conversa sobrevive à pausa/reconexão
        bridge._record_call_turn("Usuário", "Tava pensando em colocar neve no telhado da loja")
        bridge._record_call_turn("Nico", "Boa ideia! Fica lindo com umas luzinhas.")
        hist = bridge._voice_history_block()
        assert "neve no telhado" in hist
        assert "luzinhas" in hist
        p_resumed = build_system_prompt(sess, agent_name="Nico", voice_name="Aoede", voice_history=hist)
        assert "ANTES DA PAUSA/RECONEXÃO" in p_resumed
        assert "neve no telhado" in p_resumed

    asyncio.run(scenario())


def test_tool_response_uses_silent_scheduling_when_model_already_spoke() -> None:
    from google.genai import types

    class FakeSession:
        def __init__(self) -> None:
            self.tool_responses: list[list[types.FunctionResponse]] = []

        async def send_tool_response(self, *, function_responses) -> None:
            self.tool_responses.append(list(function_responses))

    cfg = VoiceConfig(
        api_key="test",
        models=["gemini-4-live"],
        voice_name="Aoede",
        opencode=OpenCodeEndpoint(url="http://127.0.0.1:28894"),
        use_gopets=False,
    )
    bridge = VoiceCallBridge(cfg)
    fake = FakeSession()
    bridge._active_session = fake
    sent_calls: list[dict] = []

    async def fake_send_synthetic(text: str, *, description=None, delivery="steer", resume=True, metadata=None) -> dict:
        sent_calls.append({"text": text, "description": description, "delivery": delivery, "metadata": metadata})
        return {"ok": True, "session_id": "ses_1", "item_id": "msg_1", "delivery": delivery, "channel": "synthetic"}

    bridge.opencode.send_synthetic = fake_send_synthetic  # type: ignore[method-assign]
    bridge.opencode.current_session = SessionSummary(id="ses_1", title="Praça", directory=r"C:\Sandbox", project_name="Sandbox")

    async def scenario() -> None:
        fc = types.FunctionCall(
            id="call_1",
            name="enviar_para_opencode",
            args={
                "instrucao": "Colisão em vários objetos na Praça ao passar do lado e atrás",
                "tipo": "complemento",
                "etiqueta": "colisão atrás de objetos",
            },
        )
        # modelo já avisou em voz alta antes da tool -> SILENT evita falar duas vezes
        await bridge._handle_tool_calls(fake, [fc], spoke_before_tool=True)
        assert fake.tool_responses[-1][0].scheduling == types.FunctionResponseScheduling.SILENT
        assert sent_calls[-1]["description"] == "🎙️ Geodo (complemento): colisão atrás de objetos"
        assert "Relato do usuário na chamada de voz" in sent_calls[-1]["text"]

        # modelo chamou a tool em silêncio -> scheduling padrão permite confirmar 1 vez
        fc.id = "call_2"
        await bridge._handle_tool_calls(fake, [fc], spoke_before_tool=False)
        assert fake.tool_responses[-1][0].scheduling is None

    asyncio.run(scenario())


def test_consulta_uses_ephemeral_side_when_busy_and_text_ended_dedupes() -> None:
    from google.genai import types

    cfg = VoiceConfig(
        api_key="test",
        models=["gemini-4-live"],
        voice_name="Aoede",
        opencode=OpenCodeEndpoint(url="http://127.0.0.1:28894"),
        use_gopets=False,
    )
    bridge = VoiceCallBridge(cfg)
    bridge.opencode.current_session = SessionSummary(id="ses_1", title="Praça", directory=r"C:\Sandbox", project_name="Sandbox")

    side_called: list[str] = []

    async def fake_is_busy(sid=None) -> bool:
        return True

    async def fake_side(question: str, *, timeout_sec: float = 90.0, on_accept=None) -> dict:
        on_accept("ses_side")
        side_called.append(question)
        return {"ok": True, "side_id": "ses_side", "reply": "A versão clássica usa offset no pé do sprite."}

    async def fake_latest_reply_with_id(sid=None) -> tuple[str, str]:
        return "msg_42", "Sim, está resolvida! " + ("detalhe " * 120)

    async def fake_diffs(sid=None) -> str:
        return "mapa.json (+5/-2)"

    bridge.opencode.is_session_busy = fake_is_busy  # type: ignore[method-assign]
    bridge.opencode.ask_side_and_cleanup = fake_side  # type: ignore[method-assign]
    bridge.opencode.latest_reply_with_id = fake_latest_reply_with_id  # type: ignore[method-assign]
    bridge.opencode.latest_diff_summary = fake_diffs  # type: ignore[method-assign]

    async def scenario() -> None:
        # Consulta enquanto agente está ocupado -> dispara /btw descartável em paralelo
        fc = types.FunctionCall(
            id="c_btw",
            name="enviar_para_opencode",
            args={"instrucao": "Como a versão clássica trata colisão?", "tipo": "consulta"},
        )
        res = await bridge._execute_tool(fc)
        assert res["ok"] is True
        assert res["canal"] == "side_ephemeral"
        await asyncio.gather(*list(bridge._bg_tasks))
        assert len(side_called) == 1
        assert any("offset no pé do sprite" in n for n in bridge._pending_system_notes)

        # Texto intermediário fica em silêncio. A conclusão é entregue uma vez.
        bridge._pending_system_notes.clear()
        await bridge._on_opencode_event(
            "session.text.ended",
            {"sessionID": "ses_1", "assistantMessageID": "msg_42", "text": "Sim, está resolvida! " + ("detalhe " * 120)},
        )
        assert not bridge._pending_system_notes
        await bridge._on_opencode_event("session.execution.succeeded", {"sessionID": "ses_1"})
        assert "resolvida" in bridge._pending_system_notes[0]

        await bridge._on_opencode_event("session.execution.succeeded", {"sessionID": "ses_1"})
        assert len(bridge._pending_system_notes) == 1  # sem duplicar!

        # Side thread /btw (consulta paralela) não deve oferecer troca de chat
        offers: list[tuple[str, str, str]] = []
        bridge.gopets.send_switch_offer = lambda sid, title, proj="": offers.append((sid, title, proj))  # type: ignore[method-assign]
        bridge.opencode.ephemeral_side_ids.add("ses_side_tmp")
        await bridge._on_opencode_event("session.execution.started", {"sessionID": "ses_side_tmp"})
        assert offers == []

    asyncio.run(scenario())


def test_build_session_context_summary_chronological_and_clean() -> None:
    msgs = [
        {"type": "idle"},
        {"type": "assistant", "content": [{"type": "text", "text": "Pronto, ajustei o render.\n```rust\nfn x(){}\n```"}]},
        {"type": "synthetic", "text": "Relato do usuário na chamada de voz: muda a cor da borda"},
        {"type": "user", "text": "Oi"},
    ]
    summary = build_session_context_summary(msgs)
    assert summary.index("Usuário: Oi") < summary.index("Usuário (voz): Relato") < summary.index("Agente: Pronto, ajustei o render.")
    assert "fn x()" not in summary


def test_turn_aware_note_queue_waits_for_free_window() -> None:
    class FakeSession:
        def __init__(self) -> None:
            self.sent: list[str] = []

        async def send_client_content(self, *, turns, turn_complete: bool = True) -> None:
            assert turn_complete is True
            self.sent.append(turns.parts[0].text)

    cfg = VoiceConfig(
        api_key="test",
        models=["gemini-2.5-flash-native-audio-preview-12-2025"],
        voice_name="Kore",
        opencode=OpenCodeEndpoint(url="http://127.0.0.1:28894"),
        use_gopets=False,
    )
    bridge = VoiceCallBridge(cfg)
    fake = FakeSession()
    bridge._active_session = fake

    async def scenario() -> None:
        await bridge._send_system_note("[SISTEMA] Tem 7 commits.")
        # Enquanto Geodo ainda está falando, NÃO pode disparar no meio do turno
        bridge._model_turn_active = True
        assert await bridge._deliver_next_pending_note() is False
        assert fake.sent == []

        # Assim que Geodo termina a frase, entrega imediatamente
        bridge._model_turn_active = False
        bridge._last_user_voice_at = 0.0
        assert await bridge._deliver_next_pending_note() is True
        assert len(fake.sent) == 1
        assert "7 commits" in fake.sent[0]

    asyncio.run(scenario())


def test_extract_recent_activity_steps_and_missed_completion_watchdog() -> None:
    msgs = [
        {
            "type": "assistant",
            "id": "m2",
            "content": [
                {
                    "type": "tool",
                    "name": "execute",
                    "state": {
                        "metadata": {
                            "toolCalls": [
                                {"tool": "edit", "input": {"path": "src/boasVindas.ts"}},
                                {"tool": "read", "input": {"path": "welcome.png"}},
                            ]
                        }
                    },
                }
            ],
        }
    ]
    steps = extract_recent_activity_steps(msgs)
    assert any("boasVindas.ts" in s for s in steps)
    assert any("welcome.png" in s for s in steps)

    cfg = VoiceConfig(
        api_key="test",
        models=["gemini-4-live"],
        voice_name="Aoede",
        opencode=OpenCodeEndpoint(url="http://127.0.0.1:28894"),
        use_gopets=False,
    )
    bridge = VoiceCallBridge(cfg)
    bridge.opencode.current_session = SessionSummary(id="ses_1", title="Praça", directory=r"C:\Sandbox", project_name="Sandbox")
    bridge._last_relayed_msg_id = "msg_old"
    bridge._session_was_busy = True

    async def fake_is_busy(sid=None) -> bool:
        return False

    async def fake_latest_reply_with_id(sid=None) -> tuple[str, str]:
        return "msg_new", "Aviso de boas-vindas adicionado."

    async def fake_diffs(sid=None) -> str:
        return "boasVindas.ts (+40/-0)"

    bridge.opencode.is_session_busy = fake_is_busy  # type: ignore[method-assign]
    bridge.opencode.latest_reply_with_id = fake_latest_reply_with_id  # type: ignore[method-assign]
    bridge.opencode.latest_diff_summary = fake_diffs  # type: ignore[method-assign]

    async def scenario() -> None:
        # SSE perdeu o evento final, mas o watchdog detecta busy->idle e entrega uma única vez
        await bridge._check_missed_completion()
        assert len(bridge._pending_system_notes) == 1
        assert "Aviso de boas-vindas" in bridge._pending_system_notes[0]
        # Segunda chamada não duplica
        await bridge._check_missed_completion()
        assert len(bridge._pending_system_notes) == 1

    asyncio.run(scenario())


def test_sound_bank_loads_all_three_voice_cues() -> None:
    bank = SoundBank()
    for name in ("call_on", "call_off", "voice_send"):
        pcm = bank.get(name)
        assert len(pcm) > 2000, f"som {name}.wav deveria estar carregado"
        assert pcm16_rms(pcm) > 0.01


def test_git_recent_activity_reads_repo_commits() -> None:
    from opencode_client import OpenCodeClient

    repo_root = str(Path(__file__).resolve().parent.parent)
    client = OpenCodeClient(OpenCodeEndpoint(url="http://127.0.0.1:28894"))

    async def run() -> None:
        try:
            info = await client.git_recent_activity(repo_root, limit=5)
            assert info["git_repo"] is True
            assert len(info["commits"]) >= 1
        finally:
            await client.close()

    asyncio.run(run())


def test_personal_chat_filter_and_adaptive_personality() -> None:
    personal = {
        "id": "ses_personal",
        "title": PERSONAL_CHAT_TITLE,
        "metadata": {"gopets_personal": True},
        "time": {"viewed": 9999999, "updated": 9999999},
    }
    proj = {
        "id": "ses_proj",
        "title": "Refatorar API",
        "location": {"directory": r"C:\Proj\App"},
        "time": {"viewed": 100, "updated": 100},
    }
    assert is_personal_chat_raw(personal) is True
    assert is_personal_chat_raw(proj) is False
    best = pick_best_session([personal, proj])
    assert best is not None
    assert best.id == "ses_proj"

    sess = SessionSummary(id="ses_1", title="API", directory=r"C:\App", project_name="App")
    p_res = build_system_prompt(
        sess,
        agent_name="Mariana",
        voice_name="Aoede",
        voice_style="resenha",
        voice_custom_style="seja seca e direta, sem gíria",
        memory_block="- Torce pro Time Azul",
        wake_only=True,
        wake_phrase="Mariana volta",
    )
    assert "Estilo RESENHA" in p_res
    assert "seja seca e direta" in p_res
    assert "Torce pro Time Azul" in p_res
    assert 'MODO ATUAL = "SÓ PELO NOME"' in p_res
    assert "Mariana volta" in p_res


def test_wake_word_matching_and_everyday_tools(tmp_path: Path) -> None:
    from google.genai import types

    # Tolerância fonética pra STT em PT-BR
    assert matches_agent_name("Ei Mariana, vê aí os commits", "Mariana")
    assert matches_agent_name("Marianna, quanto tá o jogo?", "Mariana")
    assert not matches_agent_name("Deixa eu terminar essa tela aqui", "Mariana")

    assert matches_wake_phrase("Mariana acorda por favor", "", "Mariana")
    assert matches_wake_phrase("Marianna acorda", "", "Mariana")
    assert matches_wake_phrase("volta ao normal aí", "", "Mariana")
    assert matches_wake_phrase("bora trocar ideia", "bora trocar ideia", "Mariana")
    assert not matches_wake_phrase("tô testando o menu ainda", "", "Mariana")

    cfg = VoiceConfig(
        api_key="test",
        models=["gemini-4-live"],
        voice_name="Aoede",
        agent_name="Mariana",
        opencode=OpenCodeEndpoint(url="http://127.0.0.1:28894"),
        use_gopets=False,
        memory_path=tmp_path / "voice_memory.md",
        personal_session_path=tmp_path / "personal_session.txt",
    )
    bridge = VoiceCallBridge(cfg)

    asked: list[str] = []

    async def fake_ask_personal(storage_path: Path, prompt: str, *, timeout_sec: float = 90.0, on_accept=None) -> str:
        on_accept("msg_1")
        asked.append(prompt)
        return "O Time Azul empatou em 1 a 1 ontem."

    bridge.opencode.ask_personal_chat = fake_ask_personal  # type: ignore[method-assign]

    async def scenario() -> None:
        res_q = await bridge._execute_tool(
            types.FunctionCall(id="q1", name="pesquisar_cotidiano", args={"pergunta": "como foi o jogo do Time Azul ontem?"})
        )
        assert res_q["ok"] is True
        await asyncio.gather(*list(bridge._bg_tasks))
        assert len(asked) == 1 and "como foi o jogo do Time Azul ontem?" in asked[0]
        assert any("Time Azul empatou" in n for n in bridge._pending_system_notes)

        await bridge._load_long_memory()
        bridge._user_transcript_buf.append("Guarda que eu torço pro Time Azul")
        bridge._flush_user_transcript()
        res_m = await bridge._execute_tool(
            types.FunctionCall(id="m1", name="salvar_memoria_pessoal", args={"fato": "Torce pro Time Azul"})
        )
        assert res_m["ok"] is True
        assert "Torce pro Time Azul" in (tmp_path / "memory" / "USER.md").read_text(encoding="utf-8")

        res_w = await bridge._execute_tool(
            types.FunctionCall(id="w1", name="alterar_modo_escuta", args={"modo": "so_pelo_nome"})
        )
        assert res_w["ok"] is True
        assert bridge._wake_only is True

        bridge._wake_addressed = True
        res_l = await bridge._execute_tool(
            types.FunctionCall(id="w2", name="alterar_modo_escuta", args={"modo": "normal"})
        )
        assert res_l["ok"] is True
        assert bridge._wake_only is False

    asyncio.run(scenario())
