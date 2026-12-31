# Desenvolvimento

O GoPets usa Rust com Win32 no Windows x64. O plugin precisa de uma versão recente do Node.js com suporte a `registerHooks` de `node:module`. A ponte de voz usa Python 3.11 ou superior.

## Estrutura

| Diretório | Conteúdo |
| --- | --- |
| `src/` | Janela, desenho do pet, eventos, configurações, linha de comando e servidor MCP |
| `opencode-plugin/` | Eventos do OpenCode, classificação de comandos e comunicação UDP |
| `voice/` | Áudio, Gemini Live, cliente do Rune, confirmações e memória |
| `pets/geodo/` | Animações e folha de sprites do Geodo |
| `tools/` | Empacotamento e modelo do Geodo para Blender |
| `installer/` | Instalação por usuário no Windows |

## Testes

Rode os comandos abaixo na raiz do repositório pelo PowerShell. Os testes do plugin simulam o OpenCode e usam uma porta UDP local.

```powershell
cargo check --locked --release --tests
cargo test --locked --release
node --test opencode-plugin/test.mjs
```

Para a voz, crie o ambiente Python com uv. Os testes simulam as chamadas e dispensam uma chave do Gemini.

```powershell
uv venv --python 3.11 voice\.venv
uv pip install --python voice\.venv\Scripts\python.exe -r voice\requirements.txt pytest
voice\.venv\Scripts\python.exe -m pytest voice -q
```

## Pacote para Windows

```powershell
cargo build --locked --release
python tools/package.py
```

O script lê a versão do `Cargo.toml` e substitui a pasta e o ZIP correspondentes em `dist`. Guarde configurações, gravações e arquivos personalizados fora da pasta gerada.

## Linha de comando

Abra o pet primeiro. Na pasta do executável, experimente os comandos abaixo.

```powershell
.\gopets.exe status
.\gopets.exe say "Os testes passaram" --reaction success
.\gopets.exe react thinking
.\gopets.exe remind 20 "Fazer uma pausa"
.\gopets.exe focus 25
.\gopets.exe title "Alex"
.\gopets.exe scale 1.25
.\gopets.exe pets
.\gopets.exe use geodo
.\gopets.exe voice status
```

Use `focus 0` para cancelar uma sessão de foco. A sessão e os lembretes terminam ao fechar o app. O comando `voice` aceita também `start`, `stop`, `mute` e `check-panel`. Veja todas as opções com `gopets.exe --help`.

## Outros pets

Crie uma pasta por pet em `%APPDATA%\GoPets\pets\<id>\` com `pet.json` e `spritesheet.webp`. Use letras minúsculas sem acentos, números, hífen ou sublinhado no identificador. Selecione o pet pelo menu ou com `gopets.exe use <id>`.

A folha tem oito colunas de quadros de 192 × 208 pixels. No formato 3, cada animação tem linha inicial, número de quadros, duração em milissegundos e repetições. Animações com mais de oito quadros continuam na linha seguinte. A seção opcional do olhar usa oito linhas, uma por direção. O leitor também aceita os formatos antigos com arquivos extras.

Para gerar o Geodo de novo, instale o Blender e a biblioteca Pillow do Python. O exemplo grava a saída em `dist` para preservar os desenhos do repositório.

```powershell
blender -b --factory-startup -P tools/geodo/geodo.py -- dist/frames --cpu
python tools/geodo/pack.py dist/frames dist/pets/geodo geodo
```

Remova `--cpu` para permitir a renderização pela GPU.
