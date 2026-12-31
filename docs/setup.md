# Instalação e integração com o OpenCode

## Instalar no Windows

Use a pasta gerada por `python tools/package.py` ou extraia o pacote para Windows. O ZIP de código-fonte do GitHub precisa ser [compilado primeiro](../README.md#primeiros-passos).

Salve o trabalho e encerre a chamada antes de executar `install.cmd`. O instalador fecha instâncias do aplicativo e processos Python que executam `voice_call.py`. Ele cria atalhos na área de trabalho e no menu Iniciar. Em atualizações, também remove componentes antigos do GoPets.

| Local | Conteúdo |
| --- | --- |
| `%LOCALAPPDATA%\Programs\GoPets` | Executável, ícone, ponte de voz e ambiente Python |
| `%APPDATA%\GoPets` | Pets, preferências, chave da API, histórico local e registros |
| `%USERPROFILE%\.config\opencode\gopets\plugin` | Plugin do OpenCode e dependências do npm |

Abra o GoPets pelo menu Iniciar. Se preferir testar sem instalar, mantenha a pasta descompactada inteira e execute o aplicativo dentro dela. A versão portátil também salva preferências no perfil do usuário.

## Registrar o plugin e o MCP

No OpenCode Dev (Rune), edite `%USERPROFILE%\.config\opencode\opencode.jsonc`. Acrescente as entradas abaixo às seções correspondentes e preserve os plugins e servidores que já existem. Troque `YOUR_USER` pelo nome da pasta do seu perfil no Windows. Se usar a versão portátil, ajuste o caminho do executável.

```json
{
  "plugins": [
    "file:///C:/Users/YOUR_USER/.config/opencode/gopets/plugin"
  ],
  "mcp": {
    "servers": {
      "gopets": {
        "type": "local",
        "command": [
          "C:\\Users\\YOUR_USER\\AppData\\Local\\Programs\\GoPets\\gopets.exe",
          "mcp"
        ],
        "disabled": false
      }
    }
  }
}
```

O instalador copia o plugin quando encontra a pasta de configuração do OpenCode. Se o plugin estiver ausente, copie o conteúdo de `opencode-plugin` para a pasta indicada na tabela e rode `npm install --omit=dev` nela.

Reinicie o OpenCode. Com o pet aberto, peça ao agente para ler um arquivo e veja se a atividade aparece. Depois, peça uma chamada a `gopets_status` para testar a conexão do MCP separadamente.

## Ferramentas MCP

O cliente MCP inicia o próprio executável do GoPets com o argumento `mcp` e se comunica por stdio. Mantenha o aplicativo aberto. A comunicação local com o pet usa `127.0.0.1` na porta UDP `49873` por padrão.

| Ferramenta | Uso |
| --- | --- |
| `gopets_status` | Consulta o estado do pet e da chamada. |
| `gopets_react` | Muda a animação, por exemplo para `thinking` ou `success`. |
| `gopets_say` | Exibe uma mensagem de até 140 caracteres em um balão. |
| `gopets_highlight` | Envia uma descoberta para a chamada de voz ativa. Informe o ID do chat em `session`. |

Se vários agentes estiverem trabalhando juntos, deixe os avisos por conta do agente principal para evitar repetições. Evite incluir dados pessoais, caminhos privados ou segredos nas mensagens.

## Claude Code

A opção **Acompanhar o Claude Code** adiciona hooks a `~/.claude/settings.json` e guarda uma cópia do arquivo existente em `settings.json.gopets.bak`. Use a mesma opção para desligar. As permissões continuam no Claude Code. A chamada de voz usa o OpenCode Dev.

## Desconectar

Remova as entradas do GoPets da configuração do OpenCode e desative os hooks do Claude Code se estiverem ativos. Reinicie os clientes e feche o pet. Confira os [dados locais](voice.md) antes de excluir preferências ou compartilhar arquivos.
