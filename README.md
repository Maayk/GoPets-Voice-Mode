<p align="center">
  <img src="assets/gopets-256.png" width="128" alt="Geodo, o pet de cristal">
</p>

<h1 align="center">GoPets Voice Mode</h1>

<p align="center">
  Converse com seu agente do OpenCode enquanto ele trabalha.<br>
  Pet de desktop para Windows, plugin do OpenCode e servidor MCP integrado.
</p>

<p align="center">
  <a href="README.en.md">English</a> ·
  <a href="#primeiros-passos">Primeiros passos</a> ·
  <a href="docs/setup.md">OpenCode e MCP</a> ·
  <a href="docs/voice.md">Voz e privacidade</a> ·
  <a href="docs/development.md">Desenvolvimento</a>
</p>

Eu gosto de usar o [modo de voz do Claude](https://support.claude.com/en/articles/11101966-use-voice-mode). Quando passei a trabalhar no OpenCode, senti falta de poder conversar com o agente enquanto ele mexia no código. Fiz o GoPets pra ter essa opção também no OpenCode.

O Geodo é o bichinho de cristal que fica no canto da tela. Ele mostra o que o agente está fazendo e avisa quando um teste falha ou um comando precisa de permissão. Durante a chamada, dá pra perguntar o que deu errado, interromper a resposta e deixar outra tarefa na fila.

A conversa usa o Gemini Live. Quem trabalha no projeto é o agente da sessão que você escolheu no OpenCode Dev (Rune). A interface e a voz estão em português brasileiro.

## Primeiros passos

| Para usar | Você precisa de |
| --- | --- |
| Pet, lembretes e modo foco | Windows x64 |
| Atividade e pedidos de permissão do OpenCode | OpenCode, Node.js e npm para o plugin |
| Chamada de voz | OpenCode Dev (Rune), microfone, chave do Gemini e Python 3.11+ ou uv |
| Atividade do Claude Code | Integração opcional por hooks. As chamadas de voz funcionam com o OpenCode. |

Para gerar o pacote pelo código-fonte, instale Rust com suporte à edição 2024, as ferramentas de compilação do MSVC, o SDK do Windows e Python 3.11 ou superior. Na raiz do repositório, rode estes dois comandos no PowerShell.

```powershell
cargo build --release --locked
python tools/package.py
```

Abra a pasta da versão dentro de `dist`. Para experimentar, rode `gopets.exe` ali mesmo. Para instalar no seu perfil do Windows, execute `install.cmd`. Mantenha a pasta completa, pois o executável usa os desenhos do pet e os arquivos da ponte de voz.

O instalador cria os atalhos e prepara as dependências disponíveis. Siga o [guia de configuração](docs/setup.md) para registrar o plugin e o MCP no OpenCode.

Arraste o Geodo para mudar de lugar. Um clique faz carinho, dois cliques trazem a janela do agente para frente e o botão direito abre o menu.

## Sua primeira chamada

1. Abra um projeto e um chat no OpenCode Dev.
2. Clique com o botão direito no Geodo e escolha **Configurações de Voz...**. Cole sua [chave do Google AI Studio](https://aistudio.google.com/apikey), escolha a voz e salve.
3. Selecione **Ligar chamada de voz**. Confira o destino em **Chat da chamada** antes de pedir uma alteração.

A conversa é contínua por padrão. Pode falar enquanto o pet responde. Para usar em um ambiente compartilhado, há opções para segurar F8 ou chamar o pet pelo nome.

| Durante a chamada | O que acontece |
| --- | --- |
| “Como está o teste?” | O pet consulta a atividade do agente. |
| “Por que esse teste falhou?” | O modelo da sessão pode investigar a dúvida em paralelo à tarefa atual. |
| “Quando terminar, atualiza a documentação.” | O pedido entra na fila e pode ser retirado antes da entrega ao agente. |

## Como funciona

| Componente | Função |
| --- | --- |
| **Aplicativo** · Rust e Win32 | Desenha o Geodo, a barra da chamada e os cartões de permissão. O botão de aprovação só aparece quando o pedido inteiro cabe na tela. |
| **Plugin do OpenCode** · JavaScript | Acompanha as ferramentas do agente e agrupa ações repetidas em um contador. |
| **Servidor MCP** · stdio | Roda com `gopets.exe mcp`. O agente pode consultar o estado do pet, mudar a animação, mostrar um balão ou enviar um destaque para a chamada. |
| **Ponte de voz** · Python | Transmite áudio ao Gemini Live, acompanha a sessão do Rune e entrega resultados nas pausas da conversa. |

O plugin reage automaticamente aos eventos do OpenCode. O MCP permite que o agente escolha o que dizer. Os dois se comunicam com o aplicativo por UDP local e podem ser usados separadamente.

## Privacidade e custos

O pet funciona sem uma chave do Gemini. Durante a chamada, o Gemini recebe áudio do microfone e contexto de texto que pode incluir detalhes do projeto e do chat. O GoPets não captura a tela nem salva gravações do microfone. Com a memória ativa, ele mantém trechos recentes da conversa em texto no computador.

O Gemini e os provedores do OpenCode podem consumir cota ou gerar cobrança. Pesquisas pessoais usam por padrão modelos que o Rune identifica como gratuitos. Perguntas sobre o projeto usam o modelo da sessão ativa.

Consulte o [guia de voz e memória](docs/voice.md) para saber onde os dados ficam. Para conhecer os comandos, rodar os testes ou criar outro pet, veja o [guia de desenvolvimento](docs/development.md).

## Licença

[MIT](LICENSE)
