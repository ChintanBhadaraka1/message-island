"""Collects the licences of everything that is built into the program.
Usage: python3 setup/licences.py <target triple> <result.txt>"""
import json, pathlib, subprocess, sys

target, out = sys.argv[1:3]
here = pathlib.Path(__file__).resolve().parent.parent
data = json.loads(subprocess.run(
    ["cargo", "metadata", "--locked", "--format-version", "1", "--filter-platform", target],
    cwd=here, check=True, capture_output=True, encoding="utf-8").stdout)
packages = {p["id"]: p for p in data["packages"]}
nodes = {n["id"]: n for n in data["resolve"]["nodes"]}

# Only what ends up in the program: no build tools and no test helpers
root = data["resolve"]["root"]
seen, queue = set(), [root]
while queue:
    at = queue.pop()
    if at in seen:
        continue
    seen.add(at)
    queue += [d["pkg"] for d in nodes[at]["deps"] if any(k["kind"] is None for k in d["dep_kinds"])]

texts, lines = {}, []
for p in sorted((packages[i] for i in seen if i != root), key=lambda p: p["name"]):
    lines.append(f"{p['name']} {p['version']}: {p['license'] or 'see its files'} {p['repository'] or ''}".rstrip())
    folder = pathlib.Path(p["manifest_path"]).parent
    for f in sorted(folder.iterdir()):
        if f.is_file() and f.name.upper().startswith(("LICENSE", "LICENCE", "COPYING", "COPYRIGHT", "NOTICE", "UNLICENSE")):
            text = f.read_text(encoding="utf-8", errors="replace").strip()
            texts.setdefault(text, []).append(p["name"])
own = (here / "LICENSE").read_text(encoding="utf-8").strip()
slint = "Slint is used under the Slint Royalty-free Desktop, Mobile, and Web Applications License, version 2.0:\nhttps://slint.dev/terms-and-conditions"
rule = "\n\n" + "=" * 80 + "\n\n"
parts = ["Message Island\n\n" + own, slint, "It is built with:\n\n" + "\n".join(lines)]
parts += ["For " + ", ".join(sorted(set(names))) + ":\n\n" + text for text, names in texts.items()]
pathlib.Path(out).write_text(rule.join(parts) + "\n", encoding="utf-8", newline="\r\n")
print(f"{len(lines)} parts, {len(texts)} licence texts")
