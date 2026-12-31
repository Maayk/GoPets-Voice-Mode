"""Monta spritesheet.webp + pet.json a partir dos quadros do geodo.py.

    python tools/geodo/pack.py <pasta-dos-quadros> pets/<id> <id>
"""
import glob
import json
import os
import re
import sys

from PIL import Image, ImageDraw, ImageFilter

W, H, COLS = 192, 208, 8
src, dst, pet_id = sys.argv[1:4]

INFO = {
    "geodo": ("Geodo", "Alienzinho de cristal que trabalha junto com o seu agente."),
}
# duracao do ciclo (ms), repeticoes (0 = em loop)
TIMING = {
    "idle": (3200, 0), "running-right": (760, 0), "running-left": (760, 0), "waving": (1200, 2), "jumping": (950, 2),
    "celebrating": (1300, 3), "failed": (1900, 2), "waiting": (1300, 0), "typing": (2600, 0), "focus": (2800, 0),
    "reading": (3200, 0), "searching": (2600, 0), "testing": (2000, 0), "building": (1700, 0), "thinking": (3000, 0),
    "sleeping": (3800, 0), "coffee": (3200, 3), "love": (1900, 3), "idea": (1800, 2), "stretching": (2400, 2),
    "dancing": (1100, 6), "dragging": (900, 0),
}
REACTIONS = {
    "idle": "idle", "thinking": "thinking", "working": "typing", "editing": "typing", "running": "building",
    "building": "building", "reading": "reading", "searching": "searching", "testing": "testing", "waiting": "waiting",
    "waving": "waving", "success": "jumping", "error": "failed", "celebrating": "celebrating", "love": "love",
    "studying": "reading", "sleeping": "sleeping", "bug": "failed", "idea": "idea", "coffee": "coffee",
    "deploy": "celebrating", "focus": "focus", "stretching": "stretching", "dancing": "dancing", "dragging": "dragging",
}

frames = {}
for f in glob.glob(os.path.join(src, "*.png")):
    m = re.fullmatch(r"(.+)_(\d+)\.png", os.path.basename(f))
    frames.setdefault(m[1], []).append((int(m[2]), f))
missing = [n for n in [*TIMING, *(f"gaze{i}" for i in range(8))] if n not in frames]
if missing:
    sys.exit(f"faltam animacoes: {missing}")


def cell(path):
    im = Image.open(path).convert("RGBA").resize((W, H), Image.LANCZOS)
    # sombra de contato: some e encolhe quando ele sai do chao
    box = im.crop((40, 0, 152, H)).getchannel("A").point(lambda a: 255 if a > 120 else 0).getbbox()
    lift = max(0, H - 13 - (box[3] if box else H))
    k = max(.35, 1 - lift / 45)
    sh = Image.new("L", (W * 2, H * 2), 0)
    cx, cy, rx, ry = W, (H - 13) * 2, 112 * k, 13 * k
    ImageDraw.Draw(sh).ellipse((cx - rx, cy - ry, cx + rx, cy + ry), fill=int(105 * k))
    sh = sh.filter(ImageFilter.GaussianBlur(9)).resize((W, H), Image.LANCZOS)
    out = Image.new("RGBA", (W, H), (22, 18, 34, 0))
    out.putalpha(sh)
    out.alpha_composite(im)
    return out


order = ["idle"] + [f"gaze{i}" for i in range(8)] + [n for n in TIMING if n != "idle"]
rows, anims, gaze_row = 0, {}, None
place = []
for name in order:
    fs = [f for _, f in sorted(frames[name])]
    if name == "gaze0":
        gaze_row = rows
    if name in TIMING:
        ms, it = TIMING[name]
        anims[name] = {"row": rows, "frames": len(fs), "durationMs": ms, "iterations": it}
    place += [(f, i % COLS, rows + i // COLS) for i, f in enumerate(fs)]
    rows += -(-len(fs) // COLS)
sheet = Image.new("RGBA", (W * COLS, H * rows))
for f, c, r in place:
    sheet.paste(cell(f), (c * W, r * H))
os.makedirs(dst, exist_ok=True)
out = os.path.join(dst, "spritesheet.webp")
sheet.save(out, quality=90, method=6, exact=False)
name, desc = INFO[pet_id]
pet = {
    "id": pet_id, "displayName": name, "description": desc, "spritesheetPath": "spritesheet.webp",
    "spriteVersionNumber": 3, "gazeAnchor": {"x": .5, "y": .62}, "gazeRow": gaze_row,
    "animations": anims, "reactions": {k: {"animation": v} for k, v in REACTIONS.items()},
}
with open(os.path.join(dst, "pet.json"), "w", encoding="utf-8") as fh:
    json.dump(pet, fh, ensure_ascii=False, indent=2)
print(f"{len(place)} quadros, {rows} linhas, {os.path.getsize(out) / 1e6:.1f} MB -> {out}")
