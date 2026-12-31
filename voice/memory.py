"""Memória explícita por escopo. Nenhuma resposta do agente é importada como regra."""

from __future__ import annotations

import hashlib
import os
import re
import tempfile
import time
import unicodedata
from dataclasses import dataclass
from pathlib import Path

LIMITS = {"pessoal": 30, "estilo": 20, "projeto": 50}
SECRET = re.compile(
    r"(?i)\b(?:senha|password|token|segredo|api[ _-]?key|chave (?:da |de )?(?:api|acesso|privada)|bearer)\b"
    r"|(?:AIza|sk-|gh[pousr]_|github_pat_|AKIA)[\w-]{10,}|[A-Za-z0-9_+/=-]{38,}|://[^/\s]+:[^/\s]+@"
)


def norm(text: str) -> str:
    value = unicodedata.normalize("NFKD", text.casefold()).encode("ascii", "ignore").decode()
    return " ".join(re.findall(r"[a-z0-9]+", value))


def safe(text: str) -> str:
    return "[conteúdo reservado]" if SECRET.search(text) else text


def atomic_write(path: Path, content: str) -> None:
    path.parent.mkdir(exist_ok=True, parents=True)
    with tempfile.NamedTemporaryFile("w", encoding="utf-8", dir=path.parent, delete=False) as tmp:
        tmp.write(content)
    try:
        os.replace(tmp.name, path)
    finally:
        Path(tmp.name).unlink(missing_ok=True)


def project_file(root: Path, directory: str) -> Path:
    key = os.path.normcase(os.path.normpath(directory))
    slug = re.sub(r"[^\w-]", "-", Path(key).name)[:42] or "projeto"
    suffix = hashlib.sha256(key.encode()).hexdigest()[:12]
    return root / "projects" / f"{slug}-{suffix}.md"


@dataclass
class Proposal:
    scope: str
    fact: str
    old: str
    turn: int
    expires: float


class Memory:
    def __init__(self, legacy: Path, mode: str):
        self.root = legacy.parent / "memory"
        self.legacy = legacy
        self.mode = mode
        self.paths = {"pessoal": self.root / "USER.md", "estilo": self.root / "PERSONALITY.md"}
        self.pending: Proposal | None = None
        self.saved_turn = -1
        self.declined: set[str] = set()
        self.last_suggestion = -1000.0

    def bind(self, directory: str) -> None:
        self.pending = None
        self.paths.pop("projeto", None)
        if directory:
            self.paths["projeto"] = project_file(self.root, directory)
        if self.mode == "off":
            return
        flag = self.root / ".migrated"
        if not flag.exists():
            if self.legacy.is_file() and not self.paths["pessoal"].exists():
                old = self.legacy.read_text(encoding="utf-8-sig").splitlines()
                items = [
                    ln.strip().lstrip("-•* ").strip() for ln in old if ln.strip().startswith(("-", "•", "*"))
                ]
                unique = list(
                    {norm(x): x for x in items if 0 < len(x) <= 240 and not SECRET.search(x)}.values()
                )
                if unique:
                    self.write("pessoal", unique[: LIMITS["pessoal"]])
            atomic_write(flag, "1")
        for scope, path in self.paths.items():
            if not path.exists():
                self.write(scope, [])

    def items(self, scope: str) -> list[str]:
        path = self.paths[scope]
        if self.mode == "off" or not path.exists():
            return []
        lines = path.read_text(encoding="utf-8-sig").splitlines()
        return [x[2:].strip() for x in lines if x.startswith("- ") and x[2:].strip()]

    def write(self, scope: str, items: list[str]) -> None:
        if self.mode == "off":
            raise ValueError("Memória desativada.")
        if len(items) > LIMITS[scope]:
            raise ValueError("Limite atingido. Escolha com o usuário uma regra para substituir.")
        if any(not item.strip() or len(item) > 240 or "\n" in item or SECRET.search(item) for item in items):
            raise ValueError("Use frases curtas, de até 240 caracteres, sem dados secretos.")
        if len({norm(x) for x in items}) != len(items):
            raise ValueError("Há registros repetidos.")
        title = {"pessoal": "Usuário", "estilo": "Personalidade", "projeto": "Projeto"}[scope]
        atomic_write(self.paths[scope], f"# {title}\n\n" + "".join(f"- {x}\n" for x in items))

    def block(self) -> str:
        return "\n".join(
            f"- [{k}] {v[:240]}"
            for k in self.paths
            for v in self.items(k)[: LIMITS[k]]
            if not SECRET.search(v)
        )

    def request(self, args: dict, spoken: str, turn: int) -> dict:
        """O texto transcrito do usuário autoriza a gravação, nunca um 'sim' do modelo."""
        if self.mode == "off":
            return {"ok": False, "erro": "Memória desativada."}
        action = args.get("acao", "salvar")
        if action == "listar":
            return {"ok": True, "memorias": self.block()}
        said = norm(spoken)
        now = time.monotonic()
        if self.saved_turn == turn:
            return {"ok": False, "erro": "Uma alteração por confirmação."}
        if self.pending and turn == self.pending.turn + 1 and action == "salvar":
            action = "confirmar"
        if action in ("confirmar", "recusar"):
            proposal = self.pending
            if not proposal or now > proposal.expires or turn != proposal.turn + 1:
                return {"ok": False, "erro": "Sem proposta válida. Não grave nada."}
            self.pending = None
            if action == "recusar" or not re.fullmatch(
                r"(?:sim |isso )?(?:sim|isso|pode|pode sim|pode deixar|quero|claro|confirmo|pode salvar|"
                r"pode guardar|deixa como regra|salva|guarda|pode deixar (?:isso )?como regra|como regra|pra sempre)"
                r"(?: por favor)?",
                said,
            ):
                self.declined.add(norm(proposal.fact))
                return {"ok": True, "gravado": False}
            scope, fact, old = proposal.scope, proposal.fact, proposal.old
        else:
            scope = args.get("escopo", "pessoal")
            fact = " ".join(str(args.get("fato", "")).split())
            old = str(args.get("anterior", "")).strip()
            if (
                scope not in self.paths
                or not norm(fact)
                or SECRET.search(fact)
                or SECRET.search(spoken)
                or len(fact) > 240
            ):
                return {"ok": False, "erro": "Escopo ou fato inválido, longo ou sensível."}
            if not said or re.search(
                r"\b(?:(?:nao|nunca) (?:quero que |precisa |e pra )?(?:salv|guard|anot|grav|memor|lembr|deix)"
                r"|so (?:por agora|hoje|nesta chamada)|hoje (?:eu )?(?:to|estou)|por enquanto)",
                said,
            ):
                return {"ok": False, "erro": "Sem autorização para guardar."}
            if action == "esquecer":
                if (
                    not re.search(r"\b(esqueca|esquece|apaga|remov[ae]|exclu[ai])\b", said)
                    or not re.search(r"\b(memoria|regra|preferencia|lembrete|sobre mim)\b", said)
                    or "nao " in said
                    or "?" in spoken
                ):
                    return {"ok": False, "erro": "Solicite exclusão explícita."}
                old, fact = fact, ""
            elif action not in ("salvar", "sugerir"):
                return {"ok": False, "erro": "Ação desconhecida."}
            elif (
                not re.search(
                    r"\b(?:(?:salv[ae]|guard[ae]|anot[ae]) (?:isso|isto|que|na memoria|como regra|essa regra|essa preferencia)|"
                    r"memorize|memoriza|lembra (?:que|disso|disso pra sempre)|"
                    r"lembr[ae] (?:pra|para) (?:sempre|depois)|(?:deixa|deixe|coloca|define) (?:isso )?como regra)\b",
                    said,
                )
                or action == "sugerir"
                or "?" in spoken
                or said.startswith(("voce lembra", "se eu", "sera que"))
            ):
                if (
                    self.mode != "smart"
                    or norm(fact) in self.declined
                    or self.pending
                    and self.pending.expires > now
                    or now - self.last_suggestion < 180
                    or norm(fact) in map(norm, self.items(scope))
                ):
                    return {"ok": False, "erro": "Apenas nesta conversa. Não insista."}
                self.pending = Proposal(scope, fact, old, turn, now + 45)
                self.last_suggestion = now
                return {
                    "ok": True,
                    "gravado": False,
                    "perguntar": f"Quer guardar como regra de {scope} ou só por agora? {fact}",
                }
        items = self.items(scope)
        if fact and norm(fact) in map(norm, items):
            return {"ok": True, "gravado": False, "ja_existia": True}
        if old:
            if old not in items:
                return {"ok": False, "erro": "Consulte a memória e indique a entrada exata."}
            i = items.index(old)
            items[i : i + 1] = [fact] if fact else []
        else:
            items.append(fact)
        self.write(scope, items)
        self.saved_turn = turn
        self.pending = None
        return {"ok": True, "gravado": True, "salvo": fact, "removido": old}
