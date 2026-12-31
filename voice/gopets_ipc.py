"""Comunicação UDP bidirecional entre a ponte de voz e o GoPets (127.0.0.1:49873)."""

from __future__ import annotations

import asyncio
import json
import socket
from typing import Any, Awaitable, Callable

ControlCallback = Callable[[dict[str, Any]], Awaitable[None]]


class _UdpProtocol(asyncio.DatagramProtocol):
    def __init__(self, loop: asyncio.AbstractEventLoop, on_control: ControlCallback) -> None:
        self._loop = loop
        self._on_control = on_control

    def datagram_received(self, data: bytes, addr: tuple[str, int]) -> None:
        try:
            msg = json.loads(data.decode("utf-8"))
        except (UnicodeDecodeError, ValueError):
            return
        if not isinstance(msg, dict):
            return
        # Ignora acks simples {"ok": true} do GoPets; encaminha apenas comandos de controle.
        if msg.get("type") == "voice.control":
            self._loop.create_task(self._on_control(msg))


class GoPetsIPC:
    """Envia estado da chamada e lista de chats ao Geodo e recebe comandos (mute/stop/voice/session/highlight)."""

    def __init__(
        self,
        host: str = "127.0.0.1",
        port: int = 49873,
        enabled: bool = True,
    ) -> None:
        self.host = host
        self.port = port
        self.enabled = enabled
        self._transport: asyncio.DatagramTransport | None = None

    async def start(self, on_control: ControlCallback) -> None:
        if not self.enabled:
            return
        loop = asyncio.get_running_loop()
        transport, _ = await loop.create_datagram_endpoint(
            lambda: _UdpProtocol(loop, on_control),
            local_addr=(self.host, 0),
            family=socket.AF_INET,
        )
        self._transport = transport

    def send(self, payload: dict[str, Any]) -> None:
        if not self.enabled or self._transport is None:
            return
        try:
            raw = json.dumps(payload, ensure_ascii=False).encode("utf-8")
            self._transport.sendto(raw, (self.host, self.port))
        except OSError:
            pass

    def send_voice_state(
        self,
        state: str,
        *,
        voice: str = "",
        session: str = "",
        session_title: str = "",
        project: str = "",
        pinned: bool = False,
        reaction: str = "",
        level: float | None = None,
        pause_until: int | None = None,
        wake_only: bool = False,
    ) -> None:
        payload: dict[str, Any] = {
            "cmd": "voice",
            "event": "state",
            "state": state,
            "pinned": pinned,
            "wake_only": wake_only,
        }
        if voice:
            payload["voice"] = voice
        if session:
            payload["session"] = session
        if session_title:
            payload["session_title"] = session_title[:64]
        if project:
            payload["project"] = project[:48]
        if reaction:
            payload["reaction"] = reaction
        if level is not None:
            payload["level"] = round(max(0.0, min(1.0, level)), 3)
        if pause_until is not None:
            payload["pause_until"] = int(pause_until)
        self.send(payload)

    def send_sessions_list(
        self,
        sessions: list[dict[str, str]],
        *,
        active_id: str,
        pinned: bool,
    ) -> None:
        """Envia até 8 chats recentes do OpenCode para o submenu 'Chat da chamada' no GoPets."""
        compact = [
            {
                "id": s["id"],
                "title": s["title"][:44],
                "project": s.get("project", "")[:24],
            }
            for s in sessions[:8]
        ]
        self.send(
            {
                "cmd": "voice",
                "event": "sessions",
                "active": active_id,
                "pinned": pinned,
                "sessions": compact,
            }
        )

    def send_switch_offer(self, session_id: str, title: str, project: str = "") -> None:
        self.send(
            {
                "cmd": "voice",
                "event": "switch_offer",
                "session": session_id,
                "title": title[:64],
                "project": project[:32],
            }
        )

    def send_switch_cancel(self) -> None:
        self.send({"cmd": "voice", "event": "switch_cancel"})

    def send_voice_level(self, level: float) -> None:
        self.send({"cmd": "voice", "event": "level", "level": round(max(0.0, min(1.0, level)), 3)})

    def send_error(self, message: str) -> None:
        self.send({"cmd": "voice", "event": "error", "message": message[:140]})

    def close(self) -> None:
        if self._transport is not None:
            try:
                self.send_voice_state("off")
            except Exception:
                pass
            self._transport.close()
            self._transport = None
