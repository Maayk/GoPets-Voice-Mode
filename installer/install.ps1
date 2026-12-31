# GoPets installer (per-user, no admin needed)
$ErrorActionPreference = 'Stop'
$src = Split-Path -Parent $MyInvocation.MyCommand.Path
$dest = Join-Path $env:LOCALAPPDATA 'Programs\GoPets'
$data = Join-Path $env:APPDATA 'GoPets'

Write-Output "Instalando GoPets em $dest ..."
New-Item -ItemType Directory -Force -Path $dest | Out-Null
New-Item -ItemType Directory -Force -Path (Join-Path $data 'pets') | Out-Null

# fecha o app e qualquer ponte de voz antiga se estiverem rodando (sem matar processos 'mcp' de agentes)
Get-CimInstance Win32_Process -Filter "Name='gopets.exe'" -ErrorAction SilentlyContinue |
  Where-Object { $_.CommandLine -notmatch '\bmcp\b' } |
  ForEach-Object { Stop-Process -Id $_.ProcessId -Force -ErrorAction SilentlyContinue }
Get-CimInstance Win32_Process -Filter "Name='python.exe'" -ErrorAction SilentlyContinue |
  Where-Object { $_.CommandLine -match 'voice_call\.py' } |
  ForEach-Object { Stop-Process -Id $_.ProcessId -Force -ErrorAction SilentlyContinue }
Start-Sleep -Milliseconds 700

# limpa copias antigas que ja nao estao em uso e renomeia o exe atual caso algum processo 'mcp' ainda o segure
Get-ChildItem $dest -Filter 'gopets.old*.exe' -ErrorAction SilentlyContinue | ForEach-Object { Remove-Item $_.FullName -Force -ErrorAction SilentlyContinue }
$cur = Join-Path $dest 'gopets.exe'
if (Test-Path $cur) {
  $bak = Join-Path $dest ("gopets.old-" + [DateTimeOffset]::UtcNow.ToUnixTimeSeconds() + ".exe")
  Move-Item $cur $bak -Force
}
Copy-Item (Join-Path $src 'gopets.exe') $cur -Force
if (Test-Path (Join-Path $src 'gopets.ico')) { Copy-Item (Join-Path $src 'gopets.ico') (Join-Path $dest 'gopets.ico') -Force }
foreach ($pet in Get-ChildItem (Join-Path $src 'pets') -Directory) {
  $to = Join-Path $data "pets\$($pet.Name)"
  New-Item -ItemType Directory -Force -Path $to | Out-Null
  # o formato novo nao usa os extras da versao 0.2
  foreach ($f in 'extras.json', 'extras.webp') { Remove-Item (Join-Path $to $f) -Force -ErrorAction SilentlyContinue }
  Copy-Item (Join-Path $pet.FullName '*') $to -Recurse -Force
}
# Rocky e Seixo sairam na 0.3: remove so os arquivos que o proprio GoPets instalou
foreach ($oldPet in 'rocky', 'seixo') {
  $dir = Join-Path $data "pets\$oldPet"
  if (Test-Path $dir) {
    foreach ($f in 'pet.json', 'spritesheet.webp', 'extras.json', 'extras.webp') { Remove-Item (Join-Path $dir $f) -Force -ErrorAction SilentlyContinue }
    if (-not (Get-ChildItem $dir -Force)) { Remove-Item $dir -Force }
  }
}
foreach ($file in 'LICENSE', 'README.md', 'README.en.md', 'assets\gopets-256.png', 'docs\setup.md', 'docs\voice.md', 'docs\development.md') {
  $sourceFile = Join-Path $src $file
  if (Test-Path -LiteralPath $sourceFile -PathType Leaf) {
    $destinationFile = Join-Path $dest $file
    New-Item -ItemType Directory -Force -Path (Split-Path -Parent $destinationFile) | Out-Null
    Copy-Item -LiteralPath $sourceFile -Destination $destinationFile -Force
  }
}

# ponte de voz (opcional, acionada pelo menu do pet > Ligar chamada de voz)
if (Test-Path (Join-Path $src 'voice')) {
  $vdir = Join-Path $dest 'voice'
  New-Item -ItemType Directory -Force -Path $vdir | Out-Null
  # Modulos instalados somente pela 0.4.6.
  foreach ($retired in 'local_call.py', 'supertonic.py') {
    $previous = Join-Path $vdir $retired
    if (Test-Path -LiteralPath $previous -PathType Leaf) { Remove-Item -LiteralPath $previous }
  }
  foreach ($f in 'voice_call.py', 'memory.py', 'listening.py', 'auxiliary.py', 'action_guard.py', 'prosody.py', 'live_bridge.py', 'opencode_client.py', 'audio.py', 'config.py', 'gopets_ipc.py', 'requirements.txt', 'pyproject.toml', '.env.example') {
    $vf = Join-Path $src "voice\$f"
    if (Test-Path $vf) { Copy-Item $vf (Join-Path $vdir $f) -Force }
  }
  $sdir = Join-Path $src 'voice\sounds'
  if (Test-Path $sdir) {
    $vSnd = Join-Path $vdir 'sounds'
    New-Item -ItemType Directory -Force -Path $vSnd | Out-Null
    Copy-Item (Join-Path $sdir '*.wav') $vSnd -Force -ErrorAction SilentlyContinue
  }
  $vpy = Join-Path $vdir '.venv\Scripts\python.exe'
  $needsDeps = -not (Test-Path $vpy)
  if (-not $needsDeps) {
    # Em upgrades, confere se todas as dependencias de voz continuam presentes no .venv existente
    & $vpy -c "import google.genai, sounddevice, numpy, httpx, dotenv, vosk; from google.genai.live import AsyncSession; assert hasattr(AsyncSession, 'send_context_update')" 2>$null
    if ($LASTEXITCODE -ne 0) { $needsDeps = $true }
  }
  if ($needsDeps) {
    if (Get-Command uv -ErrorAction SilentlyContinue) {
      Write-Output "Preparando/atualizando ambiente Python da ponte de voz (uv) em $vdir ..."
      try {
        if (-not (Test-Path $vpy)) { & uv venv --python 3.11 (Join-Path $vdir '.venv') | Out-Null }
        & uv pip install --python $vpy -r (Join-Path $vdir 'requirements.txt') | Out-Null
      } catch {
        Write-Output "Aviso: falha ao preparar .venv via uv; tente manualmente em $vdir"
      }
    } elseif (Get-Command python -ErrorAction SilentlyContinue) {
      Write-Output "Preparando/atualizando ambiente Python da ponte de voz (python -m venv) em $vdir ..."
      try {
        if (-not (Test-Path $vpy)) { & python -m venv (Join-Path $vdir '.venv') | Out-Null }
        & $vpy -m pip install --quiet -r (Join-Path $vdir 'requirements.txt') | Out-Null
      } catch {
        Write-Output "Aviso: falha ao preparar .venv via python; instale manualmente em $vdir"
      }
    } else {
      Write-Output "Aviso: Python 3.11+ (ou uv) nao encontrado; instale para usar o Modo Voz."
    }
  }
}

# atalhos: Desktop + Menu Iniciar
$exe = Join-Path $dest 'gopets.exe'
$icon = Join-Path $dest 'gopets.ico'
$ws = New-Object -ComObject WScript.Shell
$places = @([Environment]::GetFolderPath('Desktop'), [Environment]::GetFolderPath('Programs'))
foreach ($place in $places) {
  if ($place -and (Test-Path $place)) {
    $lnk = $ws.CreateShortcut((Join-Path $place 'GoPets.lnk'))
    $lnk.TargetPath = $exe
    $lnk.WorkingDirectory = $dest
    $lnk.IconLocation = "$icon,0"
    $lnk.Description = 'GoPets - pet de desktop'
    $lnk.Save()
  }
}

# plugin de reacoes do OpenCode (se o OpenCode existir nesta maquina)
$oc = Join-Path $env:USERPROFILE '.config\opencode'
if ((Test-Path $oc) -and (Test-Path (Join-Path $src 'opencode-plugin'))) {
  $pdir = Join-Path $oc 'gopets\plugin'
  New-Item -ItemType Directory -Force -Path $pdir | Out-Null
  foreach ($f in 'index.mjs', 'classify.mjs', 'package.json') { Copy-Item (Join-Path $src "opencode-plugin\$f") (Join-Path $pdir $f) -Force }
  if (-not (Test-Path (Join-Path $pdir 'node_modules\@opencode\plugin'))) {
    Write-Output "Instalando dependencia do plugin (npm install) em $pdir ..."
    Push-Location $pdir
    try { cmd /c "npm install --omit=dev --no-audit --no-fund" | Out-Null } catch { Write-Output "Aviso: npm install falhou; rode manualmente em $pdir" }
    Pop-Location
  }
  Write-Output "Plugin do OpenCode em: $pdir"
  Write-Output "Se ainda nao registrou, veja o AGENT-PROMPT.md. Reabra o OpenCode para carregar a versao nova."
}

Write-Output ""
Write-Output "GoPets instalado!"
Write-Output "  Exe: $exe"
Write-Output "  Atalhos: Desktop e Menu Iniciar (GoPets)"
Write-Output "  Pets: $data\pets"
Write-Output "Modo Voz: clique com o botao direito no pet > Configuracoes de Voz... (cole sua chave do Google AI Studio) > Ligar chamada de voz."
Write-Output "Importante: se voce ja tinha o OpenCode aberto, feche e reabra o OpenCode para carregar o MCP e o plugin atualizados."
Write-Output "Claude Code (opcional): clique com o botao direito no pet > Acompanhar o Claude Code."
Write-Output "Para abrir: use o atalho GoPets ou rode o exe acima (sem argumentos)."
