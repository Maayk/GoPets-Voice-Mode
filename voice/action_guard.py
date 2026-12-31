"""Confirmações do turno de voz. Nunca grave fala, argumentos ou resultados na auditoria."""

from __future__ import annotations

import asyncio
import re
import time
import uuid
from dataclasses import dataclass, field

from memory import norm

KINDS = {
    "pesquisar_cotidiano": "pesquisa",
    "consultar_pesquisa_pessoal": "estado_pesquisa",
    "consultar_status_opencode": "estado_projeto",
    "cancelar_fila": "cancelamento",
    "interromper_opencode": "interrupcao",
    "listar_sessoes_opencode": "lista",
    "trocar_sessao_opencode": "troca",
    "pausar_chamada": "pausa",
    "alterar_modo_escuta": "escuta",
}
READS = {"estado_pesquisa", "estado_projeto", "lista"}
PROJECT = {"alteracao", "complemento", "fila"}
QUERIES = {"pesquisa", "consulta"}


def kind_of(call):
    args = call.args or {}
    if call.name == "enviar_para_opencode":
        k = args.get("tipo")
        return k if isinstance(k, str) and k in PROJECT | {"consulta"} else "invalida"
    if call.name == "responder_permissao_opencode":
        return "negacao" if args.get("decisao") == "reject" else "permissao"
    if call.name == "salvar_memoria_pessoal":
        return "esquecimento" if args.get("acao") == "esquecer" else "memoria"
    return KINDS.get(call.name, "desconhecida")


@dataclass
class Attempt:
    turn: int
    kind: str
    model: str
    token: str = field(default_factory=lambda: uuid.uuid4().hex[:12])
    ready: asyncio.Event = field(default_factory=asyncio.Event)
    accepted: bool = False
    status: str = "aguardando"
    item: str = ""

    def log(self, event, reason=""):
        # Só rótulos internos. Nem IDs fornecidos pelo Gemini nem a URL do servidor entram aqui.
        model = (
            re.sub(r"[^a-zA-Z0-9._-]", "", self.model)[:64] if self.model.startswith("gemini-") else "outro"
        )
        print(
            f"[Acao] {time.strftime('%Y-%m-%d %H:%M:%S')} id={self.token} turno={self.turn} "
            f"modelo={model} tipo={self.kind} evento={event}" + (f" motivo={reason}" if reason else ""),
            flush=True,
        )

    def accept(self, item="", status="recebido"):
        self.item = item
        self.accepted = True
        self.status = status
        self.log(status)
        self.ready.set()

    def end(self, status, reason=""):
        self.status = status
        self.log(status, reason)
        self.ready.set()


# O modelo nativo pode começar o áudio antes da transcrição ou da chamada de função.
# Segure respostas sobre ações, mantendo streaming para papo comum.
REQUEST = re.compile(
    r"\b(pesquis\w*|busc\w*|procura\w*|consult\w*|ver ai|ve ai|verifica\w*|confere|checa|descobre|"
    r"manda\w*|envia\w*|passa pro|agente|opencode|implement\w*|corrig\w*|alter\w*|"
    r"ajust\w*|faz|faca|muda\w*|aplic\w*|roda\w*|testa\w*|instala\w*|comita\w*|fila|cancel\w*|"
    r"interromp\w*|pare|para ele|libera\w*|autoriz\w*|permissao|permito|nega\w*|rejeit\w*|"
    r"troca\w*|sessao|chat|lista\w*|paus\w*|salva\w*|guard\w*|esque\w*|regra|modo|microfone|"
    r"falou|acionou|enviou|andamento|status|ja foi|ja fez|terminou|ja achou|deu certo|pra saber|para saber|ja mandou|disparad\w*|pergunt\w*|pode sim|pode fazer|pode liberar)\b"
)
DENIAL = re.compile(r"\b(nao|nem|sem|nunca|so uma ideia|deixa pra la|se eu|se voce|hipotese|exemplo)\b")
STATUS = re.compile(
    r"\b(ja (?:foi|fez|mandou|envio\w*|pesquisou|achou|encontrou)|ainda|rodando|andamento|status|terminou|deu erro|onde|aonde|disparado)\b"
)

# Regras específicas vêm antes de confirmações genéricas. Uma permissão não comprova um envio.
CLAIMS = (
    (
        "cancelamento",
        r"(?:retirei|removi|tirei|cancelei|vou tirar|vou remover) .{0,45}fila|cancelei o pedido",
    ),
    (
        "interrupcao",
        r"interrompi(?: o agente| a execucao| o opencode| a tarefa)?|(?:parei|cancelei|vou parar|vou interromper) (?:o agente|a tarefa|o opencode|a execucao)|agente (?:parado|interrompido)",
    ),
    (
        "permissao",
        r"autorizei|liberei|permiti|aprovei|vou (?:autorizar|liberar|aprovar)|permissao (?:concedida|liberada|aprovada)",
    ),
    ("negacao", r"neguei|rejeitei|recusei|vou (?:negar|rejeitar|recusar)|permissao (?:negada|recusada)"),
    (
        "troca",
        r"(?:troquei|mudei|alterei|vou trocar) (?:de |para |pra |o |a )?(?:chat|sessao)|(?:chat|sessao) (?:alterad\w*|trocad\w*)",
    ),
    ("lista", r"listei (?:os |as )?(?:chats|sessoes)"),
    ("pausa", r"pausei|vou pausar|pausa (?:ativada|agendada)|chamada pausada"),
    ("escuta", r"(?:ativei|desativei|mudei|alterei) (?:o )?(?:modo|microfone|a escuta)"),
    ("esquecimento", r"(?:esqueci|apaguei|removi) .{0,32}(?:memoria|regra)"),
    (
        "memoria",
        r"vou (?:salvar|guardar) (?:como regra|na memoria)|salvei (?:na memoria|como regra|a regra|essa preferencia)|guardei|memorizei|anotei|registrei (?:a regra|na memoria)|(?:regra|preferencia) (?:salva|guardada)",
    ),
    ("fila", r"(?:coloquei|botei|pus|deixei|entrou|esta|ta|mandei|enviei) .{0,45}(?:na|pra) fila|enfileirei"),
    (
        "pesquisa",
        r"vou (?:dar uma )?(?:pesquis\w*|busc\w*|procurar)|(?:to|estou|ja to) (?:conferindo|verificando|checando) (?:na web|na internet|no chat pessoal)|pesquisando|buscando|pesquisei|(?:fiz|iniciei|disparei) (?:a |uma )?(?:busca|pesquisa)|(?:busca|pesquisa) (?:em andamento|iniciada|rodando)|usando o chat pessoal|(?:aguardando|carregando) o resultado",
    ),
    (
        "consulta",
        r"(?:vou perguntar|perguntei|consultei|vou consultar|consultando) (?:ao? |pro |o )?(?:agente|opencode|modelo)",
    ),
    (
        "execucao",
        r"(?:ele|agente|opencode|ja|ainda) (?:ta|esta) (?:rodando|trabalhando|executando)|(?:ta|esta) rodando aqui",
    ),
    (
        "conclusao",
        r"(?:agente|opencode|ele) (?:ja )?(?:terminou|concluiu|implementou|corrigiu)|implementei|corrigi|alterei o codigo|rodei os testes|testes passaram",
    ),
    (
        "envio",
        r"mandei|enviei|encaminhei|disparei|acionei|(?:solicitei|pedi) (?:a |as |o )?(?:mudanca|alteracao|ajuste|correcao|pesquisa|busca)|(?:avisei|falei|pedi|passei) (?:o |ao |pro |para o |com o )?(?:agente|opencode)|(?:pedido|agente|tarefa|mensagem) (?:ja )?(?:foi )?(?:enviad\w*|disparad\w*|acionad\w*)|vou (?:mandar|enviar|passar pro agente|acionar|pedir pro agente)",
    ),
)


def claims(caption, said):
    text = norm(caption)
    # Uma frase negativa ou condicional não é um recibo.
    found = set()
    for sentence in re.split(r"\s+(?:mas|porem)\s+|[.!?;\n]+", caption.casefold()):
        part = norm(sentence)
        for kind, pattern in CLAIMS:
            match = re.search(r"\b(?:" + pattern + r")\b", part)
            if not match:
                continue
            prefix = part[: match.start()]
            if not re.search(r"\b(nao|nunca|se eu|se quiser|posso|quer que|quando eu)\b", prefix):
                found.add(kind)
    if found & {"fila", "cancelamento"}:
        found.discard("envio")
    if (
        not found
        and REQUEST.search(norm(said))
        and re.match(r"^(?:sim |pronto |isso )?(?:ja foi|feito|ja fiz|ta feito|ja ta la|ja mandei)\b", text)
    ):
        found.add("envio")
    return found


def repair_kind(said, missing):
    """Uma nova tentativa só para consulta inequívoca, nunca por comando do próprio modelo."""
    text = norm(said)
    if (
        DENIAL.search(text)
        or STATUS.search(text)
        or len(text) < 9
        or re.search(
            r"\b(senha|segredo|api key|chave|token|credencial|nao envie|conversando|brincadeira|cancela|desisti|esquece|hipoteticamente|amanha|depois|talvez|poderia ter|se fosse|teria|imagine|supor|como funciona a pesquisa|essa pesquisa|a pesquisa)\b",
            text,
        )
    ):
        return None
    if re.search(
        r"\b(implement\w*|alter\w*|instal\w*|corrig\w*|edit\w*|muda\w*|autoriz\w*|libera\w*|execut\w*|apag\w*|delet\w*|interromp\w*|comit\w*|cancel\w*|modifi\w*|exclu\w*)\b",
        text,
    ):
        return None
    # Uma menção a uma pesquisa passada ou à busca da interface não é um pedido.
    request = re.search(
        r"(?:^|\b(?:favor|agora|pode|podia|poderia|voce|entao|ai|la|me|vai|quero que|manda|ah) )"
        r"(?:pesquis[ae]|pesquisar|busc[ae]|buscar|busque|procur[ae]|procurar|ve ai|ver ai|confere|verifi(?:ca|que)|consult[ae]|consultar|pergunt[ae]|perguntar)\b",
        text,
    )
    if not request or not missing & {"consulta", "pesquisa", "envio"}:
        return None
    if re.search(r"\b(projeto|repositorio|repo|codigo|agente|opencode|arquivo|commit|bug)\b", text):
        if re.search(r"\b(pergunt\w*|consult\w*|verifica\w*|confere|pesquis\w*|busc\w*)\b", text):
            return "consulta"
        return None
    if missing & {"pesquisa", "envio"} and re.search(
        r"\b(pesquisa|pesquise|pesquisar|busca|busque|procura|procure|ve ai|ver ai)\b", text
    ):
        return "pesquisa"
    return None
