"""Controles locais de captura. Somente áudio autorizado segue para o Gemini."""

import ctypes
import json
import sys
from collections import deque
from pathlib import Path

import numpy as np
from config import gopets_data_dir

MODEL = "vosk-model-small-pt-0.3"


def model_path() -> Path:
    return gopets_data_dir() / "models" / MODEL


def pressed() -> bool:
    return sys.platform == "win32" and bool(ctypes.windll.user32.GetAsyncKeyState(0x77) & 0x8000)


class LocalWake:
    def __init__(self):
        import vosk

        vosk.SetLogLevel(-1)
        self.model = vosk.Model(str(model_path()))
        self.decoder = vosk.KaldiRecognizer(self.model, 16000)
        self.buffer = deque(maxlen=50)
        self.quiet = 0

    def reset(self):
        self.quiet = 0
        self.decoder.Reset()
        self.buffer.clear()

    def accept(self, pcm: bytes, match) -> tuple[bytes, bool]:
        if np.max(np.abs(np.frombuffer(pcm, dtype="<i2").astype(np.int32))) < 350:
            self.quiet += 1
            if self.quiet >= 8:
                self.buffer.clear()
        else:
            self.quiet = 0
        self.buffer.append(pcm)
        final = self.decoder.AcceptWaveform(pcm)
        result = json.loads(self.decoder.Result() if final else self.decoder.PartialResult())
        text = result.get("text") or result.get("partial") or ""
        if text and match(text):
            audio = b"".join(self.buffer)
            self.reset()
            return audio, True
        if final:
            self.buffer.clear()
        return b"", False


class EchoFilter:
    """Estima atraso e ganho do áudio emitido. Mantém fala independente do microfone."""

    def __init__(self):
        self.reference = deque(maxlen=18)

    def rendered(self, pcm: bytes):
        self.reference.append(pcm)

    def filter(self, pcm: bytes) -> bytes:
        ref = np.frombuffer(b"".join(self.reference), dtype="<i2").astype(np.float32)
        mic = np.frombuffer(pcm, dtype="<i2").astype(np.float32)
        if ref.size < 1.5 * mic.size:
            return pcm
        ref = np.interp(np.arange(0, ref.size, 1.5), np.arange(ref.size), ref)
        dots = np.correlate(ref, mic, mode="valid")
        idx = int(np.argmax(np.abs(dots)))
        signal = ref[idx : idx + mic.size]
        energy = float(signal @ signal) + 1
        if dots[idx] ** 2 > 0.25 * energy * (float(mic @ mic) + 1):
            mic -= signal * (dots[idx] / energy)
        return np.clip(mic, -32768, 32767).astype("<i2").tobytes()


class Tempo:
    """Sobrepõe trechos de sinal semelhantes para preservar o tom em 24 kHz."""

    def __init__(self, speed: float):
        self.speed = speed
        self.reset()

    def reset(self):
        self.pending = b""
        self.tail = None

    def process(self, data: bytes, final=False) -> bytes:
        if self.speed == 1:
            return data
        x = np.frombuffer(self.pending + data, dtype="<i2").astype(np.float32)
        hop, radius = 480, 96
        fade = np.linspace(0, 1, hop, dtype=np.float32)
        out = []
        pos = 0
        while pos + 2 * hop + radius <= len(x):
            start = pos
            if self.tail is not None:
                lo = max(0, pos - radius)
                corr = np.correlate(x[lo : pos + hop + radius], self.tail, mode="valid")
                start = lo + int(np.argmax(corr))
                out.append(self.tail * (1 - fade) + x[start : start + hop] * fade)
            else:
                out.append(x[:hop])
            self.tail = x[start + hop : start + 2 * hop].copy()
            pos += round(hop * self.speed)
        self.pending = x[pos:].astype("<i2").tobytes()
        result = np.concatenate(out).astype("<i2").tobytes() if out else b""
        if final:
            result += self.pending
            self.reset()
        return result
