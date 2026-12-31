# Voz e memória

O OpenCode Dev (Rune) executa as tarefas do projeto. O Gemini Live cuida da conversa. A ponte de voz procura o serviço local do Rune no arquivo `service.json`. Abra o OpenCode e escolha um chat antes de ligar.

## Controles

Clique com o botão direito no Geodo e abra **Configurações de Voz...**. Na aba **Voz**, escolha o modelo, a voz, o estilo de fala e os nomes. Deixe o apelido em branco se preferir. Em **Conversa**, ajuste o microfone, a velocidade, a pausa entre frases, a proteção contra eco e o modelo de pesquisa pessoal. A aba **Memória** permite editar as preferências salvas. As alterações de conversa e memória valem na próxima chamada.

| Modo | Como usar |
| --- | --- |
| Conversa contínua | É o padrão. Fale normalmente, inclusive para interromper uma resposta. |
| Segurar F8 | Mantenha F8 pressionado enquanto fala. |
| Só pelo nome | O [Vosk](https://alphacephei.com/vosk/models) detecta o nome no computador. Quando reconhece, a ponte envia o começo da fala e a continuação ao Gemini. Baixe o modelo de português pelo painel ou use F8 nesse modo. |

Confira o destino em **Chat da chamada**. Ao abrir outro chat, confirme a troca antes de passar a chamada para ele. Para fazer uma pausa, escolha **Ficar em silêncio**.

## Perguntas e tarefas

Uma pergunta sobre o projeto pode chegar ao modelo da sessão por uma consulta paralela com `/btw`. Você pode pedir uma tarefa imediata, complementar uma tarefa em andamento ou colocar outra na fila. A confirmação de entrega significa que o Rune recebeu o pedido. A conclusão chega depois. Se uma confirmação verbal parecer errada, confira o chat do OpenCode.

As pesquisas pessoais usam a conversa separada **GoPets · Memória & Papo**. Há uma pesquisa por vez. Com a chamada ativa e conectada, você pode continuar conversando e ouvir o resultado numa pausa. Se a conexão cair, confira a conversa antes de repetir o pedido.

Por padrão, a pesquisa pessoal só usa modelos com custo zero informado pelo Rune. Você pode escolher outro modelo ou permitir uma alternativa do OpenCode Go. Essa escolha não muda o modelo do projeto. Confira os limites dos provedores na sua conta.

## O que fica no computador

O GoPets usa a pasta `%APPDATA%\GoPets`. Os arquivos abaixo podem conter informações privadas.

| Arquivo ou pasta | Conteúdo |
| --- | --- |
| `voice.env` | Chave do Gemini em texto simples quando salva pelo painel. |
| `settings.json`, `voice_options.json` | Preferências do pet e da voz. |
| `memory/USER.md`, `memory/PERSONALITY.md`, `memory/projects/` | Regras pessoais, estilo de conversa e preferências por projeto. |
| `.voice_context_*.txt` | Até 20 linhas recentes por chat com a memória ativada. |
| `voice_session_handle.txt`, `personal_session.txt` | Referências para retomar a sessão e localizar o chat pessoal. |
| `voice.log`, `gopets.log` | Diagnóstico local. Revise o conteúdo antes de compartilhar. |

No modo inteligente, o pet pergunta antes de salvar uma preferência sugerida. No manual, só grava a pedido. Desativar a memória preserva os arquivos anteriores e suspende a leitura e a gravação das regras e do histórico local da conversa.

O editor aceita uma regra por linha, com até 240 caracteres. Cabem 30 regras pessoais, 20 de estilo e 50 por projeto. A migração inicial pode importar entradas válidas de `voice_memory.md` sem apagar o original.

Durante uma chamada, o Gemini recebe áudio e contexto de texto. Perguntas sobre o projeto e pesquisas pessoais também usam os provedores configurados no OpenCode. A opção de memória local não controla a retenção nesses serviços. Para mostrar uma imagem ao agente, envie o arquivo pelo chat.

## Se algo não funcionar

- **A lista de chats está vazia.** Confira se o Rune está aberto na mesma conta do Windows. Ele costuma gravar `~/.local/state/opencode/service.json`. Mantenha o conteúdo desse arquivo em sigilo.
- **Sem áudio.** Confira a permissão do microfone, os dispositivos padrão, o modo de escuta e o botão de mudo. Se o microfone captar a voz do pet, experimente fones.
- **A lista de modelos não abre.** Rode `gopets.exe voice check-panel` na pasta do app. Ele consulta o catálogo do Rune sem salvar preferências.
- **A chamada não inicia.** Com o [ambiente Python](development.md) pronto, rode `voice\.venv\Scripts\python.exe voice\voice_call.py --check` na raiz do código-fonte. O diagnóstico consulta o Rune, o áudio e a configuração sem abrir uma chamada com o Gemini. Ele detecta a presença da chave, mas não valida a cota.

Para desenvolvimento, copie `voice/.env.example` para `voice/.env` e preencha só o necessário. O arquivo `voice.env` do perfil tem prioridade. Mantenha ambos fora do Git.
