#!/bin/bash
# Makes the icon files from src/icon.rs, after a change to it. Needs Python with Pillow.
set -eu
cd "$(dirname "$0")/.."
mkdir -p setup/icons
for size in 16 32 48 64 128 256 512; do cargo run -q -- --icon setup/icons/$size.png --size $size; done
python3 - <<'P'
from PIL import Image
import glob, os
for f in glob.glob('setup/icons/*.png'):
    Image.open(f).save(f, optimize=True)
sizes = [16, 32, 48, 64, 128, 256]
pictures = [Image.open(f'setup/icons/{s}.png') for s in sizes]
pictures[-1].save('setup/icon.ico', sizes=[(s, s) for s in sizes], append_images=pictures[:-1])
P
