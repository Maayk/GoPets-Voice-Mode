"""Áudio full-duplex PCM (16 kHz in / 24 kHz out) para Windows via sounddevice + ring buffer com corte instantâneo."""

from __future__ import annotations

import asyncio
import collections
import threading
import time
import wave
from dataclasses import dataclass
from pathlib import Path
from typing import Any

import numpy as np
import sounddevice as sd
from listening import EchoFilter, Tempo, pressed

INPUT_RATE = 16_000
OUTPUT_RATE = 24_000
CHANNELS = 1
INPUT_FRAMES = 512  # 32 ms @ 16 kHz
OUTPUT_FRAMES = 480  # 20 ms @ 24 kHz
BYTES_PER_SAMPLE = 2  # int16 little-endian


def load_wav_pcm24k(path: Path) -> bytes:
    """Carrega um arquivo WAV PCM 16-bit e normaliza para 24 kHz mono int16 (pronto para DuplexAudio)."""
    if not path.is_file():
        return b""
    try:
        with wave.open(str(path), "rb") as wf:
            ch = wf.getnchannels()
            sw = wf.getsampwidth()
            sr = wf.getframerate()
            raw = wf.readframes(wf.getnframes())
    except Exception:
        return b""
    if sw != 2 or not raw:
        return b""
    arr = np.frombuffer(raw, dtype=np.int16).astype(np.float32)
    if ch > 1:
        arr = arr.reshape(-1, ch).mean(axis=1)
    if sr != OUTPUT_RATE and arr.size > 1:
        new_len = max(1, int(round(arr.size * OUTPUT_RATE / sr)))
        x_old = np.linspace(0.0, 1.0, arr.size)
        x_new = np.linspace(0.0, 1.0, new_len)
        arr = np.interp(x_new, x_old, arr)
    return np.clip(arr, -32768, 32767).astype(np.int16).tobytes()


class SoundBank:
    """Carrega os efeitos sonoros leves do modo voz (call_on, call_off, voice_send) uma única vez."""

    NAMES = ("call_on", "call_off", "voice_send")

    def __init__(self, sounds_dir: Path | None = None) -> None:
        base = sounds_dir or (Path(__file__).resolve().parent / "sounds")
        self._clips: dict[str, bytes] = {}
        for name in self.NAMES:
            pcm = load_wav_pcm24k(base / f"{name}.wav")
            if pcm:
                self._clips[name] = pcm

    def get(self, name: str) -> bytes:
        return self._clips.get(name, b"")


def pcm16_rms(pcm: bytes) -> float:
    """Calcula RMS normalizado [0.0, 1.0] de um buffer PCM 16-bit signed little-endian."""
    if not pcm:
        return 0.0
    samples = np.frombuffer(pcm, dtype=np.int16)
    if samples.size == 0:
        return 0.0
    norm = samples.astype(np.float32) / 32768.0
    return float(np.sqrt(np.mean(norm * norm)))


@dataclass
class SilenceGate:
    """Gate local de silêncio para economizar tokens no Free Tier sem cortar finais de frase."""

    threshold: float = 0.008
    hangover_sec: float = 0.9
    speaker_mode: bool = False
    _speaking: bool = False
    _last_voice_at: float = 0.0

    def evaluate(self, pcm: bytes, *, now: float | None = None, playing_audio: bool = False) -> tuple[bool, bool]:
        """Retorna (should_send, stream_ended).

        - should_send: True quando o chunk deve ser enviado para a Live API.
        - stream_ended: True na transição de fala -> silêncio (para sinalizar audio_stream_end).
        """
        if self.threshold <= 0.0:
            self._speaking = True
            return True, False

        t = time.monotonic() if now is None else now
        eff_threshold = self.threshold * (3.2 if (self.speaker_mode and playing_audio) else 1.0)
        rms = pcm16_rms(pcm)

        if rms >= eff_threshold:
            self._speaking = True
            self._last_voice_at = t
            return True, False

        if self._speaking:
            if (t - self._last_voice_at) <= self.hangover_sec:
                return True, False
            self._speaking = False
            return False, True

        return False, False

    def reset(self) -> None:
        self._speaking = False
        self._last_voice_at = 0.0


class PlaybackBuffer:
    """Buffer circular thread-safe para reprodução PCM 24 kHz com flush <1 ms (barge-in real)."""

    def __init__(self, max_bytes: int = OUTPUT_RATE * BYTES_PER_SAMPLE * 15) -> None:
        self._lock = threading.Lock()
        self._chunks: collections.deque[bytes] = collections.deque()
        self._offset = 0
        self._queued_bytes = 0
        self._max_bytes = max_bytes

    def push(self, pcm: bytes) -> None:
        if not pcm:
            return
        with self._lock:
            self._chunks.append(pcm)
            self._queued_bytes += len(pcm)
            while self._queued_bytes > self._max_bytes and self._chunks:
                dropped = self._chunks.popleft()
                self._queued_bytes -= len(dropped) - self._offset
                self._offset = 0

    def pop_into(self, nbytes: int) -> bytes:
        """Retira exatamente nbytes (preenchendo com zeros se faltar) sem bloquear."""
        out = bytearray(nbytes)
        written = 0
        with self._lock:
            while written < nbytes and self._chunks:
                head = self._chunks[0]
                avail = len(head) - self._offset
                take = min(avail, nbytes - written)
                out[written : written + take] = head[self._offset : self._offset + take]
                written += take
                self._offset += take
                self._queued_bytes -= take
                if self._offset >= len(head):
                    self._chunks.popleft()
                    self._offset = 0
        return bytes(out)

    def clear(self) -> None:
        with self._lock:
            self._chunks.clear()
            self._offset = 0
            self._queued_bytes = 0

    @property
    def has_audio(self) -> bool:
        with self._lock:
            return self._queued_bytes > 0


class DuplexAudio:
    """Gerencia microfone 16 kHz e saída de áudio 24 kHz simultâneos no Windows."""

    def __init__(self, loop: asyncio.AbstractEventLoop, speed=1.0, ptt=False) -> None:
        self._loop = loop
        self.mic_queue: asyncio.Queue[bytes] = asyncio.Queue(maxsize=48)
        self._playback = PlaybackBuffer()
        self._sfx = PlaybackBuffer(max_bytes=OUTPUT_RATE * BYTES_PER_SAMPLE * 4)
        self._in_stream: sd.RawInputStream | None = None
        self._out_stream: sd.RawOutputStream | None = None
        self._muted = False
        self.suspended = False
        self.ptt = ptt
        self.capture_epoch = 0
        self.echo = EchoFilter()
        self.tempo = Tempo(speed)
        self._playing = False
        self._last_playback_at = 0.0

    @property
    def muted(self) -> bool:
        return self._muted

    def set_muted(self, value: bool) -> None:
        self._muted = value
        self.clear_input()

    def clear_input(self):
        self.capture_epoch += 1
        while not self.mic_queue.empty():
            self.mic_queue.get_nowait()
        self.echo.reference.clear()

    def suspend(self, value: bool):
        self.suspended = value
        self.clear_input()
        if self._in_stream is not None:
            if value and self._in_stream.active:
                self._in_stream.stop()
            elif not value and not self._in_stream.active:
                self._in_stream.start()

    @property
    def is_playing(self) -> bool:
        if self._playback.has_audio:
            return True
        return (time.monotonic() - self._last_playback_at) < 0.25

    def start(self) -> None:
        def on_input(indata: Any, frames: int, time_info: Any, status: Any) -> None:
            epoch = self.capture_epoch
            if self._muted or self.suspended or (self.ptt and not pressed()):
                return
            chunk = bytes(indata)
            self._loop.call_soon_threadsafe(self._enqueue_mic, chunk, epoch)

        def on_output(outdata: Any, frames: int, time_info: Any, status: Any) -> None:
            need = frames * CHANNELS * BYTES_PER_SAMPLE
            has_voice = self._playback.has_audio
            has_sfx = self._sfx.has_audio
            if has_voice and has_sfx:
                v = np.frombuffer(self._playback.pop_into(need), dtype=np.int16).astype(np.int32)
                s = np.frombuffer(self._sfx.pop_into(need), dtype=np.int16).astype(np.int32)
                outdata[:] = np.clip(v + s, -32768, 32767).astype(np.int16).tobytes()
                self._playing = True
                self._last_playback_at = time.monotonic()
            elif has_voice:
                outdata[:] = self._playback.pop_into(need)
                self._playing = True
                self._last_playback_at = time.monotonic()
            elif has_sfx:
                outdata[:] = self._sfx.pop_into(need)
                self._playing = False
            else:
                outdata[:] = b"\x00" * need
                self._playing = False

            if has_voice or has_sfx:
                self.echo.rendered(bytes(outdata))

        self._in_stream = sd.RawInputStream(
            samplerate=INPUT_RATE,
            blocksize=INPUT_FRAMES,
            channels=CHANNELS,
            dtype="int16",
            callback=on_input,
        )
        self._out_stream = sd.RawOutputStream(
            samplerate=OUTPUT_RATE,
            blocksize=OUTPUT_FRAMES,
            channels=CHANNELS,
            dtype="int16",
            callback=on_output,
        )
        if not self.suspended:
            self._in_stream.start()
        self._out_stream.start()

    def _enqueue_mic(self, chunk: bytes, epoch: int | None = None) -> None:
        if self.suspended or self.muted or (epoch is not None and epoch != self.capture_epoch):
            return
        if self.mic_queue.full():
            try:
                self.mic_queue.get_nowait()
            except asyncio.QueueEmpty:
                pass
        try:
            self.mic_queue.put_nowait(chunk)
        except asyncio.QueueFull:
            pass

    def play_pcm(self, pcm: bytes) -> None:
        self._playback.push(self.tempo.process(pcm))

    def finish_pcm(self):
        self._playback.push(self.tempo.process(b"", final=True))

    def play_sfx(self, pcm: bytes) -> None:
        if pcm:
            self._sfx.push(pcm)

    async def wait_sfx_done(self, timeout: float = 0.55) -> None:
        deadline = time.monotonic() + timeout
        while self._sfx.has_audio and time.monotonic() < deadline:
            await asyncio.sleep(0.025)
        if self._out_stream is not None:
            await asyncio.sleep(0.05)

    def flush_output(self) -> None:
        self.tempo.reset()
        self._playback.clear()
        self._playing = False

    def stop(self) -> None:
        self._playback.clear()
        self._sfx.clear()
        for stream in (self._in_stream, self._out_stream):
            if stream is not None:
                try:
                    stream.stop()
                    stream.close()
                except Exception:
                    pass
        self._in_stream = None
        self._out_stream = None


def describe_default_devices() -> dict[str, Any]:
    """Retorna os dispositivos padrão de entrada e saída para diagnóstico (--check)."""
    try:
        in_idx, out_idx = sd.default.device
        in_dev = sd.query_devices(in_idx, "input") if in_idx is not None and in_idx >= 0 else sd.query_devices(kind="input")
        out_dev = sd.query_devices(out_idx, "output") if out_idx is not None and out_idx >= 0 else sd.query_devices(kind="output")
        return {
            "ok": True,
            "input": str(in_dev.get("name", "desconhecido")),
            "output": str(out_dev.get("name", "desconhecido")),
        }
    except Exception as exc:
        return {"ok": False, "error": str(exc)}
