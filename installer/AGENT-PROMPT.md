# Instalação assistida do GoPets

Use esta lista para orientar a instalação pelo seu agente. O pacote para Windows deve conter o executável, a pasta do pet, a ponte de voz e o plugin.

1. Confirme a pasta onde o pacote foi extraído. Encerre a chamada de voz antes de executar `install.cmd`.
2. Abra o GoPets pelo menu Iniciar. Para confirmar que está ativo, rode `gopets.exe status` na pasta de instalação.
3. Siga o guia `docs/setup.md` para registrar o plugin e o MCP. Preserve as configurações existentes e use os caminhos do perfil atual do Windows.
4. Reinicie o OpenCode e teste as duas integrações separadamente. Os hooks do Claude Code são opcionais.
5. Se quiser usar voz, digite a chave do Gemini diretamente em **Configurações de Voz...**. Não envie a chave pelo chat. Veja os detalhes de consumo e armazenamento em `docs/voice.md`.
