"""Reproduções locais de fala, chamadas Live e recibos do Rune, sem microfone nem rede."""

import asyncio
import json
from contextlib import asynccontextmanager
from types import SimpleNamespace
from unittest.mock import AsyncMock, Mock

import pytest
from google.genai import types
from action_guard import Attempt, claims, repair_kind
from audio import DuplexAudio
from config import DEFAULT_MODELS
from test_workflow import bridge, fc
from test_research import Rune, connected, data


def say(b, text):
    b._user_transcript_buf.append(text)
    b._flush_user_transcript()


@pytest.mark.parametrize("model", DEFAULT_MODELS)
def test_live_claim_before_tool_is_muted_and_recovered_once(model, tmp_path, capsys):
    async def run():
        r = Rune()
        async with connected(tmp_path, r) as b:
            b._audio = DuplexAudio(asyncio.get_running_loop())
            b._audio.play_pcm = Mock()
            b._play_sound = Mock()
            done = asyncio.Event()

            class Live:
                async def receive(self):
                    def content(**kwargs):
                        return types.LiveServerMessage(server_content=types.LiveServerContent(**kwargs))

                    yield content(
                        input_transcription={"text": "Ver aí quanto tempo dura o 2.5 áudio?"},
                        turn_complete=True,
                    )
                    yield content(
                        input_transcription={
                            "text": "Não, mas você pode pesquisar para saber se tem uma média de requisições?"
                        }
                    )
                    yield content(
                        model_turn=types.Content(
                            parts=[types.Part.from_bytes(data=b"\0" * 150, mime_type="audio/pcm")]
                        )
                    )
                    assert not b._audio.play_pcm.called
                    yield content(
                        output_transcription={"text": "Saquei. Vou dar uma pesquisada mais detalhada."},
                        turn_complete=True,
                    )
                    for _ in range(120):
                        if b._research_result:
                            break
                        await asyncio.sleep(0.01)
                    assert len(r.posts) == 1
                    assert "2.5" in r.posts[0]["text"] and "requisições" in r.posts[0]["text"]
                    assert "Saquei" not in r.posts[0]["text"]
                    assert b._research_result["resposta"] == "Resposta final"
                    assert not any("Saquei" in line for line in b._call_history)
                    b._audio.play_pcm.assert_not_called()
                    b._play_sound.assert_any_call("voice_send")
                    done.set()
                    b.stop_event.set()
                    yield types.LiveServerMessage()

            @asynccontextmanager
            async def connect(**kwargs):
                assert kwargs["model"] == model
                yield Live()

            api = SimpleNamespace(aio=SimpleNamespace(live=SimpleNamespace(connect=connect)))
            await asyncio.wait_for(b._run_single_live_session(api, model, experimental_flags=True), 3)
            assert done.is_set()

    asyncio.run(run())
    logs = capsys.readouterr().out
    for label in ["fala_bloqueada", "recuperacao", "recebido", "concluida"]:
        assert "evento=" + label in logs
    assert "requisições" not in logs and "Resposta final" not in logs


@pytest.mark.parametrize(
    "caption,kind",
    [
        ("Ainda tá buscando aqui. É rapidinho.", "pesquisa"),
        ("Tô usando o chat pessoal do GoPets pra não misturar com o projeto.", "pesquisa"),
        ("Tá só carregando o resultado mesmo.", "pesquisa"),
        ("Sim, já foi. Mas tá rodando aqui.", "execucao"),
        ("Sim, já foi.", "envio"),
        ("Falei pro agente.", "envio"),
        ("Já mandei o pedido.", "envio"),
        ("Coloquei na fila.", "fila"),
        ("Tirei da fila.", "cancelamento"),
        ("Já interrompi o agente.", "interrupcao"),
        ("Aprovei a permissão.", "permissao"),
        ("Neguei a permissão.", "negacao"),
        ("Troquei de chat.", "troca"),
        ("Listei os chats.", "lista"),
        ("Já corrigi o código.", "conclusao"),
        ("Consultei o agente.", "consulta"),
        ("Guardei como regra.", "memoria"),
        ("Removi da memória.", "esquecimento"),
        ("Pausei a chamada.", "pausa"),
        ("Ativei o modo silencioso.", "escuta"),
    ],
)
def test_claim_categories(caption, kind):
    assert kind in claims(caption, "Você mandou pro agente?")


@pytest.mark.parametrize(
    "text",
    [
        "Não pesquisa nada",
        "Se eu pedir, pesquisa pra mim?",
        "Pesquisa isso e apaga o arquivo",
        "A pesquisa já foi?",
        "Ainda tá buscando?",
        "Pesquisa sobre minha chave de API",
        "Pesquisa na internet minha senha de acesso",
        "Só conversando. Pesquisa amanhã.",
        "Pode liberar a permissão",
        "Cancela a pesquisa",
        "Manda o agente mudar tudo",
        "Ontem eu li uma pesquisa sobre carros",
        "O botão de busca do projeto fica no canto",
        "Pergunta ao agente pra apagar o arquivo",
        "Pesquisa e depois instala",
        "Já enviou a busca?",
    ],
)
def test_no_implied_consent_from_model_words(text):
    assert not repair_kind(text, {"pesquisa", "envio", "consulta"})


def test_rejected_missing_and_stale_receipts_never_confirm(tmp_path, capsys):
    async def run():
        for item in ({}, {"sessionID": "ses_b"}, {"id": "msg_old"}, {"delivery": "queue"}, None):

            def handler(req):
                body = json.loads(req.content)
                return data({} if item is None else dict(body, sessionID="ses_a", type="synthetic") | item)

            async with connected(tmp_path, handler) as b:
                b._play_sound = Mock()
                say(b, "Ajusta a cor do botão")
                result = await b._execute_tool(
                    fc("enviar_para_opencode", tipo="alteracao", instrucao="dado privado")
                )
                spoken = b._unverified("Já mandei.")
                if item == {}:
                    assert result["confirmado"] and not spoken
                    assert b._unverified("Ele já terminou.") and b._unverified("Já liberei.")
                    b._play_sound.assert_called_once()
                    received = b._attempts[-1]
                    await b._on_opencode_event(
                        "session.inbox.delivered", {"sessionID": "ses_a", "inboxID": received.item}
                    )
                    assert received.status == "entregue"
                else:
                    assert not result["confirmado"] and spoken
                    b._play_sound.assert_not_called()

    asyncio.run(run())
    logs = capsys.readouterr().out
    assert "evento=entregue" in logs and "sem_confirmacao" in logs and "dado privado" not in logs


@pytest.mark.parametrize("kind", ["consulta", "pesquisa"])
def test_no_tool_response_or_sound_until_rune_accepts(tmp_path, kind):
    async def run():
        entered, release, finish = asyncio.Event(), asyncio.Event(), asyncio.Event()
        b = bridge(tmp_path)
        b._play_sound = Mock()
        b._active_session = AsyncMock()

        async def ask(*args, on_accept):
            entered.set()
            await release.wait()
            on_accept("msg_correspondente")
            await finish.wait()
            return "resultado" if kind == "pesquisa" else {"reply": "resultado"}

        b.opencode.ask_side_and_cleanup = b.opencode.ask_personal_chat = ask
        say(b, "Pesquisa isso")
        call = (
            fc("pesquisar_cotidiano", pergunta="A")
            if kind == "pesquisa"
            else fc("enviar_para_opencode", tipo="consulta", instrucao="A")
        )
        task = asyncio.create_task(b._handle_tool_calls(b._active_session, [call], epoch=0))
        await asyncio.wait_for(entered.wait(), 1)
        b._play_sound.assert_not_called()
        response = b._active_session.send_tool_response
        response.assert_not_awaited()
        assert b._unverified("Estou pesquisando")
        release.set()
        await asyncio.wait_for(task, 1)
        result = response.await_args.kwargs["function_responses"][0].response
        assert result["confirmado"] and result["status"] == "recebido"
        b._play_sound.assert_called_once()
        finish.set()
        await asyncio.gather(*b._bg_tasks)
        assert b._attempts[-1].status == "concluida"
        await b.opencode.close()

    asyncio.run(run())


def test_missing_action_never_autowrites_and_turn_cancellation(tmp_path):
    async def run():
        b = bridge(tmp_path)
        b._active_session = AsyncMock()
        b._audio = Mock()
        b.opencode.send_synthetic = AsyncMock()
        b.opencode.ask_personal_chat = AsyncMock()
        say(b, "Manda alterar o código do projeto")
        b._voice_chunk(b"\0" * 30)
        b._caption_buf = ["Já mandei para o agente."]
        b._finish_voice()
        await asyncio.gather(*b._bg_tasks)
        assert "Sem recibo" in b._pending_system_notes[0]
        b.opencode.send_synthetic.assert_not_awaited()
        b._audio.play_pcm.assert_not_called()
        say(b, "Pesquisa o preço do dólar na web")
        b._caption_buf = ["Vou pesquisar"]
        b._finish_voice()
        say(b, "Esquece")
        await asyncio.gather(*b._bg_tasks)
        b.opencode.ask_personal_chat.assert_not_awaited()
        await b.opencode.close()

    asyncio.run(run())


def test_late_tool_and_repeat_ids_do_not_post_twice(tmp_path):
    async def run():
        r = Rune()
        async with connected(tmp_path, r) as b:
            b._active_session = AsyncMock()
            b._audio = Mock()
            say(b, "Pesquisa a previsão do tempo")
            b._caption_buf = ["Vou pesquisar"]
            b._finish_voice()
            call = fc("pesquisar_cotidiano", pergunta="Previsão")
            await b._handle_tool_calls(b._active_session, [call], epoch=0)
            await b._handle_tool_calls(b._active_session, [call], epoch=0)
            await asyncio.gather(*b._bg_tasks)
            assert len(r.posts) == 1
            assert b._attempts[-1].status == "rejeitada"
            assert len(b._pending_system_notes) == 1

    asyncio.run(run())


def test_false_interrupt_and_ordinary_streaming(tmp_path):
    async def run():
        b = bridge(tmp_path)
        b._audio = Mock()
        b.opencode.interrupt = AsyncMock(return_value=False)
        say(b, "Interrompe o agente")
        res = await b._execute_tool(fc("interromper_opencode"))
        assert not res["ok"] and not res["confirmado"]
        assert b._unverified("Interrompi o agente")
        assert not b._unverified("Não interrompi o agente.")
        say(b, "Como foi o seu dia?")
        b._voice_chunk(b"\0" * 90)
        b._audio.play_pcm.assert_called_once()
        await b.opencode.close()

    asyncio.run(run())


def test_readonly_project_recovery_and_wrong_turn_receipt(tmp_path):
    async def run():
        b = bridge(tmp_path)
        b._active_session = AsyncMock()
        b.opencode.send_synthetic = AsyncMock()

        async def ask(question, *, on_accept):
            assert "Consulta o agente sobre o projeto" in question
            on_accept("ses_side")
            return {"reply": "resultado"}

        b.opencode.ask_side_and_cleanup = AsyncMock(side_effect=ask)
        say(b, "Consulta o agente sobre o projeto")
        await b._verify_claim(b._guard_epoch, b._user_turn, {"consulta"}, Attempt(1, "verificacao", "teste"))
        b.opencode.ask_side_and_cleanup.assert_awaited_once()
        b.opencode.send_synthetic.assert_not_awaited()
        assert not b._unverified("Consultei o agente")
        say(b, "Manda uma alteração")
        assert b._unverified("Consultei o agente")
        await b.opencode.close()

    asyncio.run(run())


def test_recovery_from_false_dispatch_and_phase_audit(tmp_path, capsys):
    async def run():
        r = Rune()
        async with connected(tmp_path, r) as b:
            b._active_session = AsyncMock()
            say(b, "Pesquisa os limites de áudio na web")
            caption = "Já falei pro agente."
            await b._verify_claim(
                b._guard_epoch, b._user_turn, b._unverified(caption), Attempt(1, "verificacao", "teste")
            )
            await asyncio.gather(*b._bg_tasks)
            late = fc("pesquisar_cotidiano", pergunta="Outra redação para o mesmo pedido")
            result = await b._execute_tool(late)
            assert len(r.posts) == 1 and not result["confirmado"]

    asyncio.run(run())
    logs = capsys.readouterr().out
    assert "evento=recuperada" in logs and "motivo=duplicada" in logs


def test_delivery_completion_correlated_and_queue_left_alone(tmp_path, capsys):
    async def run():
        b = bridge(tmp_path)
        b.opencode.send_synthetic = AsyncMock(
            side_effect=[dict(session_id="ses_a", item_id="msg_1"), dict(session_id="ses_a", item_id="msg_2")]
        )
        b._complete = AsyncMock()
        say(b, "Ajusta o botão")
        first = await b._execute_tool(fc("enviar_para_opencode", tipo="alteracao", instrucao="botão"))
        assert first["confirmado"] and b._unverified("Ele já terminou")
        item = b._attempts[-1]
        await b._on_opencode_event("session.inbox.delivered", dict(sessionID="ses_a", inboxID="msg_1"))
        say(b, "Coloca na fila")
        queued = await b._execute_tool(fc("enviar_para_opencode", tipo="fila", instrucao="ajusta a cor"))
        assert queued["confirmado"] and not b._unverified("Coloquei na fila")
        await b._on_opencode_event("session.execution.succeeded", dict(sessionID="ses_a"))
        assert item.status == "execucao_succeeded"
        assert b._project_items["msg_2"].status == "na_fila"
        assert b._unverified("Ele já terminou")
        await b.opencode.close()

    asyncio.run(run())
    logs = capsys.readouterr().out
    rows = [l for l in logs.splitlines() if "tipo=alteracao" in l]
    assert len(rows) == 4 and len({l.split("id=")[1].split()[0] for l in rows}) == 1


def test_system_correction_cannot_authorize_actions(tmp_path):
    async def run():
        b = bridge(tmp_path)
        b._active_session = AsyncMock()
        b._note_source = "[Verificação"
        b.opencode.send_synthetic = AsyncMock()
        b.opencode.reply_permission = AsyncMock()
        say(b, "sim")
        b._note_source = "[Verificação"
        calls = [
            fc("responder_permissao_opencode", request_id="abc", decisao="once"),
            fc("enviar_para_opencode", tipo="alteracao", instrucao="edite"),
        ]
        calls[1].id = "outra"
        await b._handle_tool_calls(b._active_session, calls, epoch=0)
        b.opencode.reply_permission.assert_not_awaited()
        b.opencode.send_synthetic.assert_not_awaited()
        assert all(a.status == "rejeitada" for a in b._attempts)
        await b.opencode.close()

    asyncio.run(run())


def test_lost_ack_confirmed_only_by_matching_user_id(tmp_path):
    async def run():
        r = Rune()
        r.lost = True
        async with connected(tmp_path, r) as b:
            say(b, "Pesquisa o clima")
            result = await b._execute_tool(fc("pesquisar_cotidiano", pergunta="Clima"))
            assert len(r.posts) == 1 and result["confirmado"]
            assert b._attempts[-1].item == r.user["id"]

    asyncio.run(run())
