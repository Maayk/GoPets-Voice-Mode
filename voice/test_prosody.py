"""Testes offline do contrato Live, das interpretações e da saída PCM de 24 kHz."""

import asyncio
from unittest.mock import AsyncMock, Mock

import numpy as np
import pytest
from config import DEFAULT_MODELS
from live_bridge import build_system_prompt
from prosody import Inflection, Prosody, laugh_request, note_kind, tool_kind
from test_workflow import bridge, fc


def test_live_uses_locale_only_where_supported(tmp_path):
    async def run():
        b = bridge(tmp_path)
        b._user_title = "Dona Bia"
        b._voice_name = "Kore"
        for name in DEFAULT_MODELS:
            cfg = b._build_live_config(name, experimental_flags=True)
            speech = cfg.speech_config
            assert speech.voice_config.prebuilt_voice_config.voice_name == "Kore"
            expected = name in ("gemini-4-live", "gemini-live-1", "gemini-3.8-live")
            assert speech.language_code == ("pt-BR" if expected else None)
            fallback = b._build_live_config(name, experimental_flags=False)
            assert fallback.speech_config.language_code is None
            assert fallback.speech_config.voice_config.prebuilt_voice_config.voice_name == "Kore"
            assert bool(cfg.enable_affective_dialog) == ("2.5" in name)
            text = cfg.system_instruction.parts[0].text
            assert "Dona Bia" in text and "sílaba tônica" in text
            assert "risada curta" in text and "Alex" not in text
            assert "speech_metadata" not in text and "<prosody" not in text
        await b.opencode.close()

    asyncio.run(run())


def test_title_is_optional_and_changes_midcall(tmp_path):
    assert "Sem vocativo" in build_system_prompt(None, user_title="")

    async def run():
        b = bridge(tmp_path)
        b._user_title = "Marina"
        b.opencode.set_voice_instruction = AsyncMock()
        for name in ("Zé do Vale", ""):
            await b._on_gopets_control({"action": "set_persona", "user_title": name})
            note = b._pending_system_notes.pop()
            text = (
                b._build_live_config(DEFAULT_MODELS[0], experimental_flags=False)
                .system_instruction.parts[0]
                .text
            )
            assert "Marina" not in note + text and "Alex" not in note + text
            assert (name or "Sem vocativo") in note and (name or "Sem vocativo") in text
        await b.opencode.close()

    asyncio.run(run())


@pytest.mark.parametrize(
    "note,kind",
    [
        ("[Resposta pessoal] São 30 minutos.", "discovery"),
        ("[Resposta da consulta: API] Limite confirmado.", "discovery"),
        ("[Pesquisa pessoal em andamento] Ainda buscando.", "progress"),
        ("[HIGHLIGHT DO AGENTE | problem] Falhou.", "careful"),
        ("[HIGHLIGHT DO AGENTE | question] Qual deles?", "decision"),
        ("[HIGHLIGHT DO AGENTE | good_news] Corrigido", "success"),
        ("[OpenCode concluiu] Falta validar a correção.", "careful"),
        ("[OpenCode concluiu] Os testes passaram.", "success"),
        ("[OpenCode terminou com erro] Feito!", "careful"),
        ("[Resposta pessoal] O acidente deixou feridos.", "careful"),
        ("[Resposta pessoal] Resposta parcial, sem confirmação.", "careful"),
        ("[DECISÃO xyz] Deseja autorizar?", "decision"),
        ("[Estado da pesquisa pessoal] Indisponível.", "careful"),
        ("[Verificação] Sem recibo.", "careful"),
        ("[SISTEMA] Atualização", ""),
    ],
)
def test_event_meaning(note, kind):
    assert note_kind(note) == kind


def test_climate_and_title_repetition(monkeypatch):
    now = 100
    monkeypatch.setattr("prosody.time.monotonic", lambda: now)
    p = Prosody()

    def result(style="resenha", custom=""):
        return p.note("[Resposta pessoal] Achei a tabela.", style, custom, "Léo")

    one = result()
    assert one.accent == "lift" and "realce" in one.cue
    p.spoken("Olha isso, Léo!", "Léo")
    two = result()
    assert two.accent == "linger" and "sem vocativo" in two.cue
    for _ in range(5):
        p.spoken("Faz sentido", "Léo")
    assert "realce" in result().cue
    p.user("Não funcionou de novo.")
    assert not result().accent and "gentil" in result().cue
    now += 45
    assert result().accent
    p.user("Estou com pressa. Só o resumo.")
    assert "ágil" in result().cue
    p.user("Agora sim!")
    assert result().accent
    assert not result("focada").accent
    assert not result(custom="Seja seca e direta").accent
    assert not p.note("[DECISÃO x] teste", "resenha", "animada", "Léo").accent
    assert "sem vocativo" in p.direction("success", "natural", "", "").cue


def test_note_direction_only_at_delivery_and_tool_result_unchanged(tmp_path):
    async def run():
        b = bridge(tmp_path)
        b._active_session = AsyncMock()
        b._user_title = "Duda"
        b._voice_style = "resenha"
        note = "[Resposta pessoal] O total é 32."
        await b._send_system_note(note)
        assert b._pending_system_notes == [note]
        b._prosody.user("Estou triste")
        assert await b._deliver_next_pending_note()
        sent = b._active_session.send_client_content.await_args.kwargs["turns"].parts[0].text
        assert "gentil" in sent and sent.endswith(note)
        assert b._note_source == "[Resposta pessoal"
        assert b._call_history == [] and not b._pending_system_notes
        payload = {"ok": False, "confirmado": False, "erro": "Sem confirmação."}
        b._execute_tool = AsyncMock(return_value=payload)
        await b._handle_tool_calls(b._active_session, [fc("pesquisar_cotidiano", pergunta="Pesquisa")])
        live = b._active_session.send_tool_response.await_args.kwargs["function_responses"][0].response
        assert "direcao_vocal_silenciosa" not in payload
        assert "gentil" in live["direcao_vocal_silenciosa"]
        assert not live["confirmado"] and live["erro"] == payload["erro"]
        assert tool_kind("memoria", {"perguntar": True}) == "decision"
        await b.opencode.close()

    asyncio.run(run())


@pytest.mark.parametrize(
    "line",
    [
        "Me dá uma risadinha",
        "Faz uma risada aí pra mim ouvir",
        "Pode rir",
        "Solta uma gargalhada",
        "Ri de novo",
    ],
)
def test_laugh(line):
    assert laugh_request(line)


def test_sound_only_laugh_vs_mixed_command(tmp_path):
    async def run():
        b = bridge(tmp_path)
        b._audio = Mock()
        b._agent_name = "Luna"
        pcm = b"\0\1" * 480
        for i, request in enumerate(["Luna, faz uma risadinha!", "Faz uma risadinha e manda pro agente"]):
            b._user_transcript_buf.append(request)
            b._flush_user_transcript()
            assert b._prosody.laugh_only == (i == 0)
            b._voice_chunk(pcm)
            assert b._guard_reply
            b._finish_voice()
            if i == 0:
                b._audio.play_pcm.assert_called_once_with(pcm)
            else:
                b._audio.play_pcm.assert_not_called()
                b._audio.flush_output.assert_called_once()
            b._audio.reset_mock()
        for task in list(b._bg_tasks):
            task.cancel()
        await asyncio.gather(*b._bg_tasks, return_exceptions=True)
        await b.opencode.close()

    asyncio.run(run())


def sine(frequency):
    return (np.sin(2 * np.pi * np.cumsum(np.broadcast_to(frequency, 24000)) / 24000) * 13000).astype("<i2")


@pytest.mark.parametrize("freq", [110, 190, 260, 320])
def test_pitch_lift_and_linger_on_flat_audio(freq):
    x = sine(freq)
    pcm = x.tobytes()
    p = Prosody()
    p.begin("lift")
    frames = [p.shape(pcm[i : i + 1344]) for i in range(0, len(pcm), 1344)]
    assert frames[0] == pcm[:1344]
    y = np.frombuffer(b"".join(frames), dtype="<i2")
    z = np.flatnonzero((y[:-1] < 0) & (y[1:] >= 0))
    pitch = 24000 * 4 / (z[4:] - z[:-4])
    assert freq * 1.015 < pitch.max() < freq * 1.06 and freq * 0.94 < pitch.min() < freq * 0.985
    assert abs(len(y) - len(x)) < 24
    assert np.max(np.abs(np.diff(y.astype(float)))) < 13000 * 2 * np.pi * freq / 24000 * 1.15
    assert np.array_equal(y[-12000:], x[-12000:])
    linger = Inflection("linger").apply(pcm)
    assert 5 < (len(linger) - len(pcm)) / 48 < 15
    p.begin("lift")
    p.shape(pcm[:4500])
    p.begin()
    assert p.shape(pcm) == pcm


def test_do_not_retune_expressive_audio_noise_or_silence():
    for x in [
        sine(np.linspace(145, 355, 24000)),
        np.zeros(24000, dtype="<i2"),
        np.random.default_rng(3).integers(-20000, 20000, 24000, dtype="<i2"),
    ]:
        assert Inflection("lift").apply(x.tobytes()) == x.tobytes()
    p = Prosody()
    pcm = sine(220).tobytes()
    for text in ["Faz uma risada", "Que saco, não funciona", "Tem vítimas do acidente?"]:
        p.user(text, "resenha")
        assert p.shape(pcm) == pcm
    p.user("Que legal!", "resenha")
    assert p.shape(pcm) != pcm
