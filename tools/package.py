"""Monta dist/GoPets-<versao>-win-x64 e o zip. Rode depois de `cargo build --release`."""
import re
import shutil
from pathlib import Path

root = Path(__file__).resolve().parent.parent
version = re.search(r'^version = "(.+?)"', (root / "Cargo.toml").read_text(encoding="utf8"), re.M).group(1)
out = root / "dist" / f"GoPets-{version}-win-x64"
if out.exists():
    shutil.rmtree(out)
out.mkdir(parents=True)
for src in ["target/release/gopets.exe", "assets/gopets.ico", "LICENSE", "README.md", "README.en.md", "installer/install.ps1", "installer/install.cmd", "installer/AGENT-PROMPT.md"]:
    shutil.copy2(root / src, out)
(out / "assets").mkdir()
shutil.copy2(root / "assets" / "gopets-256.png", out / "assets")
(out / "docs").mkdir()
for name in ("setup.md", "voice.md", "development.md"):
    shutil.copy2(root / "docs" / name, out / "docs")
for pet in ("geodo",):
    (out / "pets" / pet).mkdir(parents=True)
    for f in ("pet.json", "spritesheet.webp"):
        shutil.copy2(root / "pets" / pet / f, out / "pets" / pet)
(out / "opencode-plugin").mkdir()
for f in ("index.mjs", "classify.mjs", "package.json"):
    shutil.copy2(root / "opencode-plugin" / f, out / "opencode-plugin")
if (root / "voice").is_dir():
    (out / "voice").mkdir()
    for f in ("voice_call.py", "memory.py", "listening.py", "auxiliary.py", "action_guard.py", "prosody.py", "live_bridge.py", "opencode_client.py", "audio.py", "config.py", "gopets_ipc.py", "requirements.txt", "pyproject.toml", ".env.example"):
        src_file = root / "voice" / f
        if src_file.is_file():
            shutil.copy2(src_file, out / "voice")
    if (root / "voice" / "sounds").is_dir():
        (out / "voice" / "sounds").mkdir(exist_ok=True)
        for name in ("call_on.wav", "call_off.wav", "voice_send.wav"):
            shutil.copy2(root / "voice" / "sounds" / name, out / "voice" / "sounds")
shutil.make_archive(str(out), "zip", out.parent, out.name)
print(out)
