"""Direção de fala para o Gemini Live. Nada aqui é uma ordem para o agente."""

from __future__ import annotations

import re
import time
from dataclasses import dataclass

import numpy as np

from memory import norm

# https://aistudio.google.com/docs/live-api/capabilities#change-voice-and-language
LOCALE_MODELS = {"gemini-live-1", "gemini-4-live", "gemini-3.8-live", "gemini-3.8-live-extended-thinking"}


def speech_locale(model: str) -> dict:
    return {"language_code": "pt-BR"} if model.removeprefix("models/") in LOCALE_MODELS else {}


def vocative(title: str) -> str:
    name = " ".join(title.split())
    if not name:
        return "Sem vocativo. Dê a ênfase à informação principal, sem inventar apelido."
    return (
        f"O vocativo do usuário é “{name}”. Use ocasionalmente, quando quiser chamar a atenção ou dividir uma descoberta. "
        "Preserve a pronúncia dele. Realce a sílaba tônica com uma pequena subida, sustente um pouco a vogal "
        "e desça com suavidade. Deixe uma breve pausa junto ao nome. Varie a posição e passe várias respostas sem usá-lo."
    )


def speech_guide(title: str) -> str:
    return f"""Fale em português brasileiro, com a musicalidade de uma conversa ao vivo. Escute a emoção e a velocidade da pessoa. Adapte a interpretação a cada turno, mesmo numa resposta de duas palavras.
- Escolha o que importa em cada frase. Mude a altura e a duração na palavra-chave, passe mais leve pelo resto e dê espaço para a ideia assentar. Alterne trechos rápidos com uma vogal um pouco mais longa quando houver curiosidade, carinho ou brincadeira. Preserve a dicção.
- Faça a mesma palavra soar diferente conforme a intenção. Um “ah” curioso sobe e demora um instante. Um “ah” de quem entendeu termina mais baixo. Varie também as entradas e os finais das frases, sem repetir uma melodia fixa.
- Descoberta tem uma virada de tom antes da novidade. Contraste duas opções com acentos diferentes. Numa pergunta genuína deixe o final aberto. Ao concluir, pouse a voz. Em assunto delicado ou se a pessoa estiver frustrada, fale com calma e acolhimento.
- {vocative(title)}
- Entre na brincadeira. Pedidos de rir, imitar uma entonação ou falar de outro jeito são convites para interpretar na hora, na própria voz, sem ferramenta. Se pedirem uma risadinha, dê uma risada curta, audível e espontânea. Pode ser só o som. Evite narrar a reação, explicar que é uma IA ou dar uma bronca.
- A direção vocal é silenciosa e só vale para aquela resposta. Nunca leia rubricas, tags, asteriscos ou a direção em voz alta. A orientação de voz só muda a interpretação, nunca os fatos ou as ações."""


# "Faz uma risadinha" contém um verbo de ação, mas uma risada pode vir sem texto.
# Pedidos mistos (inclusive um pedido ao agente) continuam passando pela validação normal.
def laugh_request(text: str) -> bool:
    return bool(
        re.fullmatch(
            r"(?:(?:por favor|agora|vai|voce|pode|consegue|quero ouvir|quero que voce|me|so|ai|entao) )*"
            r"(?:(?:da|dar|de|faz|fazer|manda|solta|soltar|solte|mande) )?"
            r"(?:(?:uma|sua|a sua|a|outra) )?(?:risadinha|risada|gargalhada|ri|rir|ria)"
            r"(?: (?:ai|agora|um pouco|curta|de leve|rapidinha|baixinho|pra mim|para mim|pra eu ouvir|para eu ouvir|pra mim ouvir|para mim ouvir|por favor|vai|de novo))*",
            norm(text),
        )
    )


_GENTLE = re.compile(
    r"\b(?:to cansad\w*|to frustrad\w*|to preocupad\w*|que saco|de novo esse erro|deu ruim|nao funciona|nao funcionou|sem brincadeira|falando serio|estou triste|perdi tudo)\b"
)
_HURRY = re.compile(
    r"\b(?:to com pressa|direto ao ponto|so o resumo|rapidinho|resumindo|sem enrolar|seja breve)\b"
)
_SENSITIVE = re.compile(
    r"\b(?:mort[eoas]\w*|obito\w*|faleceu|luto|vitimas?|feridos?|acidente|doenca|tragedia|desastre|fatal|perda de dados|vazamento|fraude)\b"
)
_LIMITED = re.compile(
    r"\b(?:resposta parcial|nao consegui|nao foi possivel|nao encontrei|nao deu certo|sem confirmacao|sem resposta|inconclusiv\w*|falta validar|falhou|pendente|nao passaram|nao resolvi|nao foi corrigid\w*|nao funcionou|nao rodei|sem validar|nao consegui\w*|erro fatal)\b"
)
_RESTRAINED = re.compile(
    r"\b(?:neutr[ao]|monoton[ao]|sem empolgacao|sem entusiasmo|sem emocao|sem brincadeira|seca|seco|sem pausas|seria|serio)\b"
)


def note_kind(note: str) -> str:
    header, _, body = note.partition("]")
    if header.startswith("[DECISÃO") or header == "[HIGHLIGHT DO AGENTE | question":
        return "decision"
    if header.startswith(
        (
            "[Estado da pesquisa",
            "[OpenCode terminou com erro",
            "[OpenCode foi interrompido",
            "[Verificação",
            "[HIGHLIGHT DO AGENTE | problem",
        )
    ):
        return "careful"
    if header in ("[Pesquisa pessoal em andamento", "[HIGHLIGHT DO AGENTE | progress"):
        return "progress"
    if header.startswith(("[Resposta pessoal", "[Resposta da consulta")):
        kind = "discovery"
    elif header in (
        "[OpenCode concluiu",
        "[OpenCode finalizou durante a pausa",
        "[HIGHLIGHT DO AGENTE | done",
        "[HIGHLIGHT DO AGENTE | good_news",
    ):
        kind = "success"
    else:
        return ""
    content = norm(body[:2400])
    if _SENSITIVE.search(content) or _LIMITED.search(content):
        return "careful"
    return kind


def tool_kind(kind: str, result: dict) -> str:
    if result.get("perguntar"):
        return "decision"
    if result.get("erro") or result.get("ok") is False:
        return "careful"
    if kind == "estado_pesquisa" and result.get("status") == "concluida":
        return note_kind("[Resposta pessoal] " + str(result.get("resposta", "")))
    if kind in (
        "pesquisa",
        "consulta",
        "estado_pesquisa",
        "estado_projeto",
        "fila",
        "alteracao",
        "complemento",
    ):
        return "progress"
    if kind in (
        "permissao",
        "negacao",
        "interrupcao",
        "cancelamento",
        "pausa",
        "memoria",
        "esquecimento",
        "escuta",
    ):
        return "ack"
    return ""


_CUES = {
    "discovery": (
        "Retome o assunto com curiosidade. Faça uma pequena suspensão antes do achado e dê brilho à palavra-chave.",
        "Conte a novidade como quem acabou de ligar os pontos. Comece ágil, alongue a ideia central e feche com suavidade.",
    ),
    "success": (
        "Deixe transparecer satisfação com o que deu certo. Uma subida curta no resultado e uma queda relaxada no fim.",
        "Entre com um sorriso na voz, marque a mudança importante e relaxe o ritmo na explicação.",
    ),
    "careful": (
        "Um pouco mais devagar. Voz próxima e gentil, sem repreensão. Marque o que importa e dê espaço à ressalva.",
    ),
    "decision": (
        "Tom tranquilo e imparcial. Separe a ação da pergunta com uma pausa curta. Deixe a pergunta aberta, sem induzir a resposta.",
    ),
    "progress": (
        "Atualização breve no ritmo do papo. Ressalte só o estado atual, sem tom de encerramento.",
        "Fale de passagem, com leve inflexão na informação nova. Deixe espaço para a conversa continuar.",
    ),
    "ack": ("Confirmação curta, calorosa e simples. Termine em queda suave.",),
    "brief": ("Ritmo ágil. Um acento claro no dado principal e uma pausa curta antes de qualquer ressalva.",),
    "focused": ("Voz serena e direta. Dê relevo ao dado útil e articule bem o detalhe técnico.",),
}


@dataclass(frozen=True)
class Delivery:
    cue: str = ""
    accent: str = ""


class Prosody:
    """Estado efêmero da conversa. Os rótulos não contêm texto do usuário nem do Rune."""

    def __init__(self):
        self._recent = ""
        self._until = 0.0
        self._counts = {}
        self._last_title = ""
        self._since_title = 10
        self.begin()

    def begin(self, accent=""):
        self.laugh_only = False
        self._accent = Inflection(accent) if accent else None

    def shape(self, pcm: bytes) -> bytes:
        if self._accent is None:
            return pcm
        shaped = self._accent.apply(pcm)
        if self._accent.done:
            self._accent = None
        return shaped

    def note(self, text, style, custom, title):
        return self.direction(note_kind(text), style, custom, title)

    def user(self, text: str, style="natural", custom="", agent=""):
        words = norm(text)
        self.begin()
        name = norm(agent)
        request = words.removeprefix(name + " ").removesuffix(" " + name) if name else words
        self.laugh_only = laugh_request(request)
        if _GENTLE.search(words) or _SENSITIVE.search(words):
            self._recent = "careful"
        elif _HURRY.search(words):
            self._recent = "brief"
        elif self.laugh_only:
            self._recent = ""
        else:
            playful = re.search(
                r"\b(?:kkk+|hahaha|boa demais|deu certo|agora sim|brincadeira|que massa|que legal)\b", words
            )
            if playful:
                self._recent = ""
            if self._recent and time.monotonic() < self._until:
                return
            if style == "focada" or _RESTRAINED.search(norm(custom)):
                return
            if re.search(r"\b(arrastad\w*|mais devagar|com calma|mais suave)\b", words):
                self.begin("linger")
            elif playful or re.search(r"\b(mais animad\w*|mais entonacao|mais empolgad\w*)\b", words):
                self.begin("lift")
            elif style == "resenha" and len(words.split()) >= 3:
                # Nem toda frase recebe o mesmo desenho, mesmo em uma conversa longa.
                i = self._counts.get("chat", 0)
                self._counts["chat"] = i + 1
                self.begin(("lift", "", "linger", "", "")[i % 5])
            return
        self._until = time.monotonic() + 35

    def spoken(self, text: str, title: str):
        name = norm(title)
        self._since_title += 1
        if name and f" {name} " in f" {norm(text)} ":
            self._last_title = name
            self._since_title = 0

    def direction(self, kind: str, style: str, custom: str, title: str) -> Delivery:
        if not kind:
            return Delivery()
        restrained = style == "focada" or bool(_RESTRAINED.search(norm(custom)))
        if kind not in ("decision", "careful"):
            if self._recent and time.monotonic() < self._until:
                kind = self._recent
            elif restrained and kind in ("success", "discovery"):
                kind = "focused"
        count = self._counts.get(kind, 0)
        self._counts[kind] = count + 1
        options = _CUES[kind]
        cue = options[count % len(options)]
        allow_title = (
            title.strip()
            and not restrained
            and kind in ("success", "discovery")
            and (self._last_title != norm(title) or self._since_title >= 5)
        )
        if allow_title:
            cue += " Se combinar com o clima, realce de leve o vocativo configurado."
        else:
            cue += " Desta vez, sem vocativo."
        if kind in ("discovery", "success", "focused") and count % 2 == 0:
            cue += " Articule números e unidades se houver."
        accent = ""
        if not restrained and kind in ("success", "discovery"):
            accent = "lift" if count % 2 == 0 else "linger"
        return Delivery(cue, accent)


# O Live entrega PCM mono a 24 kHz. Aplique um único contorno curto apenas se a
# própria voz saiu plana. A primeira amostra vai direto para a reprodução.
class Inflection:
    RATE = 24_000
    WINDOW = 960  # 40 ms
    STEP = 480  # 20 ms

    def __init__(self, accent: str):
        self.done = False
        self.accent = accent
        self.history = b""
        self.samples = 0
        self.periods = []
        self.phase = -1
        self.fraction = 0.0

    @staticmethod
    def period(pcm):
        # Estime o período fundamental só em som vozeado. Não mexa em sopros, ruído ou silêncio.
        x = np.frombuffer(pcm, dtype="<i2").astype(np.float32)
        x = x.reshape(-1, 2).mean(axis=1)
        x -= x.mean()
        if x @ x < len(x) * 240**2:
            return 0
        # Janela fixa, correlação normalizada. A primeira crista forte evita erros de oitava.
        ref = x[-320:]
        cross = np.correlate(x, ref, "valid")[::-1]
        energy = np.concatenate(([0.0], np.cumsum(x * x, dtype=np.float64)))
        power = (energy[320:] - energy[:-320])[::-1]
        score = cross / np.sqrt(1.0 + power * power[0])
        peaks = np.flatnonzero((score[1:-1] > score[:-2]) & (score[1:-1] >= score[2:])) + 1
        peaks = peaks[(peaks >= 30) & (peaks <= 150)]
        if not peaks.size:
            return 0
        strong = peaks[score[peaks] >= max(0.82, score[peaks].max() - 0.025)]
        return int(strong[0]) if strong.size else 0

    def apply(self, pcm):
        if self.done or not pcm or len(pcm) % 2:
            return pcm
        out = []
        at = 0
        while at < len(pcm) and not self.done:
            count = min(self.STEP - self.samples % self.STEP, (len(pcm) - at) // 2)
            if not count:
                break
            block = pcm[at : at + 2 * count]
            self.samples += count
            at += 2 * count
            if self.phase >= 0:
                out.append(self._curve(block, count))
                continue
            out.append(block)
            self.history = (self.history + block)[-2 * self.WINDOW :]
            if self.samples % self.STEP or len(self.history) < self.WINDOW * 2:
                continue
            period = self.period(self.history)
            if period:
                self.periods.append(period)
                if len(self.periods) == 4:
                    # Quatro medidas sobre 100 ms. Se já há variação, preserve a interpretação nativa.
                    if max(self.periods) / min(self.periods) <= 1.035:
                        self.phase = 0
                    else:
                        self.done = True
            else:
                self.periods.clear()
            if self.samples >= self.RATE * 2:
                self.done = True
        out.append(pcm[at:])
        return b"".join(out)

    def _curve(self, block, count):
        # Pequena variação de taxa com entrada e saída suaves, sem mudar a velocidade configurada.
        # O arco mais vivo sobe menos de um semitom e pousa. O outro alonga a vogal.
        duration = 0.32 if self.accent == "lift" else 0.38
        t = min(1.0, (self.phase + count / 2) / (duration * self.RATE))
        if self.accent == "lift":
            shift = 0.045 * np.sin(2 * np.pi * t) * np.sin(np.pi * t)
        else:
            shift = -0.049 * np.sin(np.pi * t) ** 2
        n = count / (1.0 + shift) + self.fraction
        size = round(n)
        self.fraction = n - size
        self.phase += count
        self.done = self.phase >= duration * self.RATE
        if size == count or count < 4 or not any(block):
            return block
        # Interpolação cúbica. Preserve as extremidades para não criar degraus entre pacotes.
        x = np.frombuffer(block, dtype="<i2").astype(np.float64)
        pos = np.linspace(0, count - 1, size)
        i = np.minimum(pos.astype(int), count - 2)
        f = pos - i
        a, b, c, d = x[np.maximum(i - 1, 0)], x[i], x[i + 1], x[np.minimum(i + 2, count - 1)]
        y = b + 0.5 * f * ((c - a) + f * ((2 * a - 5 * b + 4 * c - d) + f * (3 * (b - c) + d - a)))
        return np.clip(np.rint(y), -32768, 32767).astype("<i2").tobytes()
