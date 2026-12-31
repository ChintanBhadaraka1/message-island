#!/bin/bash
# Makes the pictures for the web pages and the README with the real app, after a change to its looks.
# Usage: setup/pictures.sh <program>. Needs Python with Pillow.
set -eu
app=$(realpath "$1"); cd "$(dirname "$0")/.."; work=$(mktemp -d); trap 'rm -rf "$work"' EXIT
for view in pill chat group call hidden list setup; do
  "$app" --screenshot "$work/$view-dark.png" --view $view
  "$app" --screenshot "$work/$view-light.png" --view $view --light
done
python3 - "$work" <<'P'
import glob, os, sys
from PIL import Image
for f in glob.glob(sys.argv[1] + '/*.png'):
    p = Image.open(f)
    name = 'docs/img/' + os.path.basename(f)[:-4] + '.webp'
    p.save(name, lossless=False, quality=90, alpha_quality=95, method=6)
    print(name, p.size, os.path.getsize(name))
icon = Image.open('setup/icons/256.png')
icon.resize((180, 180), Image.LANCZOS).save('docs/img/icon.png', optimize=True)
Image.open('setup/icons/32.png').save('docs/favicon.png', optimize=True)
P
