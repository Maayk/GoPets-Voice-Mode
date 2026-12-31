"""Configuração da ponte de voz do GoPets + descoberta automática do OpenCode Dev (Rune)."""

from __future__ import annotations

import json
import os
from dataclasses import dataclass, field
from pathlib import Path
from typing import Any

from dotenv import load_dotenv

DEFAULT_MODELS: tuple[str, ...] = (
    "gemini-4-live",
    "gemini-live-1",
    "gemini-3.1-flash-live-preview",
    "gemini-3.8-live",
    "gemini-2.5-flash-native-audio-preview-12-2025",
)

AVAILABLE_VOICES: tuple[str, ...] = (
    # 12 vozes principais exibidas no painel Modo Voz (6 femininas + 6 masculinas)
    "Aoede",
    "Kore",
    "Zephyr",
    "Leda",
    "Sulafat",
    "Despina",
    "Puck",
    "Fenrir",
    "Charon",
    "Orus",
    "Algenib",
    "Umbriel",
    # Demais vozes oficiais da Gemini Live API (aceitas via CLI/env)
    "Achernar",
    "Achird",
    "Algieba",
    "Alnilam",
    "Autonoe",
    "Callirrhoe",
    "Enceladus",
    "Erinome",
    "Gacrux",
    "Iapetus",
    "Laomedeia",
    "Pulcherrima",
    "Rasalgethi",
    "Sadachbia",
    "Sadaltager",
    "Schedar",
    "Vindemiatrix",
    "Zubenelgenubi",
)

PERSONALITY_STYLES: tuple[str, ...] = ("natural", "resenha", "focada")


def gopets_data_dir() -> Path:
    base = os.environ.get("APPDATA")
    if base:
        return Path(base) / "GoPets"
    return Path.home() / ".gopets"


def opencode_service_candidates() -> list[Path]:
    home = Path.home()
    candidates: list[Path] = []
    xdg_state = os.environ.get("XDG_STATE_HOME")
    if xdg_state:
        candidates.append(Path(xdg_state) / "opencode" / "service.json")
    candidates.append(home / ".local" / "state" / "opencode" / "service.json")
    candidates.append(home / ".config" / "opencode" / "service.json")
    return candidates


def _normalize_loopback(url: str) -> str:
    cleaned = url.strip().rstrip("/")
    cleaned = cleaned.replace("://0.0.0.0", "://127.0.0.1")
    cleaned = cleaned.replace("://[::]", "://127.0.0.1")
    return cleaned


@dataclass(slots=True)
class OpenCodeEndpoint:
    url: str
    password: str = ""
    source: str = "default"
    version: str = ""


def discover_opencode_endpoint(
    env_url: str | None = None,
    env_password: str | None = None,
) -> OpenCodeEndpoint:
    """Descobre automaticamente o daemon do OpenCode Dev (Rune) ou usa overrides de ambiente."""
    explicit_url = (env_url or os.environ.get("OPENCODE_URL") or "").strip()
    explicit_pw = (
        env_password
        if env_password is not None
        else (os.environ.get("OPENCODE_PASSWORD") or os.environ.get("OPENCODE_SERVER_PASSWORD") or "")
    ).strip()

    if explicit_url:
        return OpenCodeEndpoint(
            url=_normalize_loopback(explicit_url),
            password=explicit_pw,
            source="env",
        )

    fallback_pw = ""
    for path in opencode_service_candidates():
        if not path.is_file():
            continue
        try:
            raw: dict[str, Any] = json.loads(path.read_text(encoding="utf-8"))
        except (OSError, ValueError):
            continue
        pw = str(raw.get("password") or "").strip()
        if pw and not fallback_pw:
            fallback_pw = pw
        url = str(raw.get("url") or "").strip()
        if url:
            return OpenCodeEndpoint(
                url=_normalize_loopback(url),
                password=explicit_pw or pw or fallback_pw,
                source=str(path),
                version=str(raw.get("version") or ""),
            )

    return OpenCodeEndpoint(
        url="http://127.0.0.1:28894",
        password=explicit_pw or fallback_pw,
        source="default-rune",
    )


def load_gopets_settings() -> dict[str, Any]:
    path = gopets_data_dir() / "settings.json"
    if not path.is_file():
        return {}
    try:
        data = json.loads(path.read_text(encoding="utf-8"))
        return data if isinstance(data, dict) else {}
    except (OSError, ValueError):
        return {}


def load_env_files(voice_dir: Path | None = None) -> list[Path]:
    """Carrega .env dando prioridade ao voice.env do GoPets sobre variáveis globais antigas."""
    loaded: list[Path] = []
    candidates: list[Path] = []
    if voice_dir is not None:
        candidates.append(voice_dir / ".env")
    else:
        candidates.append(Path(__file__).resolve().parent / ".env")
    candidates.append(gopets_data_dir() / "voice.env")

    for path in candidates:
        if path.is_file():
            load_dotenv(path, override=True)
            loaded.append(path)
    return loaded


def _env_float(name: str, default: float) -> float:
    raw = os.environ.get(name)
    if raw is None or not raw.strip():
        return default
    try:
        return float(raw.strip())
    except ValueError:
        return default


def _env_bool(name: str, default: bool) -> bool:
    raw = os.environ.get(name)
    if raw is None or not raw.strip():
        return default
    return raw.strip().lower() in ("1", "true", "yes", "on", "sim")


@dataclass(slots=True)
class Preferences:
    memory: str = "smart"
    policy: str = "free"
    primary: str = "opencode/hy4-flash-free"
    fallback: str = ""
    background: bool = True
    ptt: bool = False
    speaker: bool = False
    speed: float = 1.0
    silence_ms: int = 720

    @classmethod
    def load(cls) -> "Preferences":
        try:
            raw = json.loads((gopets_data_dir() / "voice_options.json").read_text(encoding="utf-8"))
            obj = cls(**raw)
            if (obj.memory in ("smart", "manual", "off") and obj.policy in ("free", "prefer", "fixed", "same")
                    and isinstance(obj.primary, str) and isinstance(obj.fallback, str)
                    and all(isinstance(v, bool) for v in (obj.background, obj.ptt, obj.speaker))
                    and obj.speed in (0.9, 1.0, 1.1, 1.2) and obj.silence_ms in (550, 720, 900, 1100)):
                return obj
        except (ValueError, TypeError, OSError):
            pass
        return cls()


@dataclass(slots=True)
class VoiceConfig:
    api_key: str
    models: list[str]
    voice_name: str
    opencode: OpenCodeEndpoint
    gopets_udp_host: str = "127.0.0.1"
    gopets_udp_port: int = 49873
    use_gopets: bool = True
    user_title: str = ""
    agent_name: str = "Geodo"
    voice_style: str = "natural"
    voice_custom_style: str = ""
    wake_phrase: str = ""
    session_id: str | None = None
    options: Preferences = field(default_factory=Preferences)
    vad_threshold: float = 0.008
    vad_hangover_sec: float = 0.72
    speaker_mode: bool = False
    trigger_tokens: int = 20_000
    target_tokens: int = 8_000
    handle_path: Path = field(default_factory=lambda: gopets_data_dir() / "voice_session_handle.txt")
    personal_session_path: Path = field(default_factory=lambda: gopets_data_dir() / "personal_session.txt")
    memory_path: Path = field(default_factory=lambda: gopets_data_dir() / "voice_memory.md")


def build_config(
    *,
    voice_override: str | None = None,
    model_override: str | None = None,
    agent_name_override: str | None = None,
    session_override: str | None = None,
    use_gopets: bool = True,
    voice_dir: Path | None = None,
) -> VoiceConfig:
    load_env_files(voice_dir)
    gp = load_gopets_settings()

    api_key = (os.environ.get("GEMINI_API_KEY") or os.environ.get("GOOGLE_API_KEY") or "").strip()

    chosen_model = (
        (model_override or "").strip()
        or (os.environ.get("GEMINI_LIVE_MODEL") or "").strip()
        or str(gp.get("voice_model") or "").strip()
    )
    models: list[str] = []
    if chosen_model:
        models.append(chosen_model)
    for m in DEFAULT_MODELS:
        if m not in models:
            models.append(m)

    voice_name = (
        (voice_override or "").strip()
        or (os.environ.get("GOPETS_VOICE_NAME") or "").strip()
        or str(gp.get("voice_name") or "").strip()
        or "Puck"
    )
    if voice_name not in AVAILABLE_VOICES:
        voice_name = "Puck"

    udp_port_raw = os.environ.get("GOPETS_PORT", "49873").strip()
    try:
        udp_port = int(udp_port_raw)
    except ValueError:
        udp_port = 49873

    agent_name = (
        (agent_name_override or "").strip()
        or (os.environ.get("GOPETS_AGENT_NAME") or "").strip()
        or str(gp.get("voice_agent_name") or "").strip()
        or "Geodo"
    )

    voice_style = str(gp.get("voice_style") or "natural").strip().lower()
    if voice_style not in PERSONALITY_STYLES:
        voice_style = "natural"

    options = Preferences.load()
    return VoiceConfig(
        options=options,
        api_key=api_key,
        models=models,
        voice_name=voice_name,
        opencode=discover_opencode_endpoint(),
        gopets_udp_port=udp_port,
        use_gopets=use_gopets,
        user_title=str(gp.get("user_title") or "").strip(),
        agent_name=agent_name,
        voice_style=voice_style,
        voice_custom_style=str(gp.get("voice_custom_style") or "").strip(),
        wake_phrase=str(gp.get("voice_wake_phrase") or "").strip(),
        session_id=(session_override or "").strip() or None,
        vad_threshold=max(0.0, _env_float("GOPETS_VAD_THRESHOLD", 0.008)),
        vad_hangover_sec=max(0.2, _env_float("GOPETS_VAD_HANGOVER_SEC", options.silence_ms / 1000)),
        speaker_mode=_env_bool("GOPETS_SPEAKER_MODE", options.speaker),
    )
