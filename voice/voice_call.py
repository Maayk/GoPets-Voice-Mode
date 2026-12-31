"""Entrypoint CLI da ponte de voz do GoPets para OpenCode Dev (Rune)."""

from __future__ import annotations

import argparse
import asyncio
import json
import signal
from pathlib import Path

from audio import describe_default_devices
from auxiliary import catalog, choices
from config import AVAILABLE_VOICES, build_config
from listening import model_path
from live_bridge import VoiceCallBridge
from opencode_client import OpenCodeClient


def parse_args(argv: list[str] | None = None) -> argparse.Namespace:
    parser = argparse.ArgumentParser(
        prog="gopets-voice",
        description="Chamada de voz full-duplex (Gemini Live API) do GoPets com o OpenCode Dev (Rune).",
    )
    parser.add_argument("--voice", choices=AVAILABLE_VOICES, help="Voz do Geodo na Gemini Live API.")
    parser.add_argument("--model", help="Modelo Gemini Live API (sobrescreve GEMINI_LIVE_MODEL).")
    parser.add_argument("--agent-name", help="Nome personalizado do agente de voz (ex.: Geodo, Luna, Jarvis).")
    parser.add_argument("--session", help="ID da sessão OpenCode alvo (se passado, inicia nesse chat).")
    parser.add_argument("--pin", action="store_true", help="Fixa a chamada na sessão escolhida sem seguir trocas de aba.")
    parser.add_argument("--speaker", action="store_true", help="Ativa proteção extra para uso sem fone de ouvido.")
    parser.add_argument("--no-gopets", action="store_true", help="Roda standalone sem enviar status UDP ao GoPets.")
    parser.add_argument("--check", action="store_true", help="Testa OpenCode, áudio e configuração sem iniciar chamada.")
    return parser.parse_args(argv)


async def run_check(args: argparse.Namespace) -> int:
    cfg = build_config(
        voice_override=args.voice,
        model_override=args.model,
        agent_name_override=args.agent_name,
        session_override=args.session,
        use_gopets=not args.no_gopets,
        voice_dir=Path(__file__).resolve().parent,
    )
    audio_info = describe_default_devices()
    oc = OpenCodeClient(cfg.opencode)
    opencode_info: dict[str, object]
    try:
        info = await oc.info()
        session = await oc.bind_session(cfg.session_id, pin=bool(args.session or args.pin))
        try:
            models = await catalog(oc._http)
            selected = choices(cfg.options, models, f"{session.provider_id}/{session.model_id}")
        except Exception:
            selected = []
        opencode_info = {
            "ok": True,
            "project_queries": "/btw",
            "personal_models": selected if cfg.options.background else [],
            "url": cfg.opencode.url,
            "source": cfg.opencode.source,
            "version": info.get("version", ""),
            "session": {
                "id": session.id,
                "title": session.display_title,
                "project": session.project_name,
            },
        }
    except Exception as exc:
        opencode_info = {
            "ok": False,
            "url": cfg.opencode.url,
            "source": cfg.opencode.source,
            "error": str(exc),
        }
    finally:
        await oc.close()

    key_present = bool(cfg.api_key and not cfg.api_key.startswith("cole_sua_chave"))
    report = {
        "opencode": opencode_info,
        "audio": audio_info,
        "local_wake": model_path().is_dir(),
        "memory": cfg.options.memory,
        "ptt": cfg.options.ptt,
        "gemini": {
            "api_key_configured": key_present,
            "models": cfg.models,
            "voice": cfg.voice_name,
        },
        "gopets_udp": f"{cfg.gopets_udp_host}:{cfg.gopets_udp_port}",
    }
    print(json.dumps(report, ensure_ascii=False, indent=2), flush=True)
    return 0 if (opencode_info.get("ok") and audio_info.get("ok") and key_present) else 1


async def run_call(args: argparse.Namespace) -> int:
    cfg = build_config(
        voice_override=args.voice,
        model_override=args.model,
        agent_name_override=args.agent_name,
        session_override=args.session,
        use_gopets=not args.no_gopets,
        voice_dir=Path(__file__).resolve().parent,
    )
    if args.speaker:
        cfg.speaker_mode = True

    bridge = VoiceCallBridge(cfg, pin_session=bool(args.pin))

    def _request_stop(*_: object) -> None:
        bridge.stop_event.set()

    for sig in (signal.SIGINT, signal.SIGTERM):
        try:
            signal.signal(sig, _request_stop)
        except (ValueError, OSError):
            pass

    return await bridge.run()


def main(argv: list[str] | None = None) -> int:
    args = parse_args(argv)
    try:
        if args.check:
            return asyncio.run(run_check(args))
        return asyncio.run(run_call(args))
    except KeyboardInterrupt:
        print("\nChamada encerrada.", flush=True)
        return 0


if __name__ == "__main__":
    raise SystemExit(main())
