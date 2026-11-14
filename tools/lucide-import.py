#!/usr/bin/env python3
"""Copies Lucide icons into assets/icons as plain SVG files.

The icons come from an installed lucide-vue-next package (ISC licence), whose
dist/esm/icons/<name>.js files hold each icon as [tag, attrs] pairs.

  tools/lucide-import.py [--from <lucide-vue-next dir>] name [name ...]

Afterwards run tools/gen-icons.sh to regenerate ui/icons.slint.
"""
import pathlib
import re
import sys

DEFAULT = pathlib.Path.home() / "Projects/alpha-pos-waiter-app/node_modules/lucide-vue-next"
ROOT = pathlib.Path(__file__).resolve().parent.parent
ELEMENT = re.compile(r'\[\s*"(\w+)",\s*\{(.*?)\}\s*\]', re.S)
ATTR = re.compile(r'(\w+):\s*"([^"]*)"')


def svg(name: str, js: str) -> str:
    body = js[js.index("createLucideIcon(") :]
    lines = []
    for tag, attrs in ELEMENT.findall(body):
        pairs = [(k, v) for k, v in ATTR.findall(attrs) if k != "key"]
        lines.append("  <%s %s />" % (tag, " ".join('%s="%s"' % kv for kv in pairs)))
    if not lines:
        raise ValueError("no shapes found for " + name)
    head = (
        '<svg\n  class="lucide lucide-%s"\n  xmlns="http://www.w3.org/2000/svg"\n  width="24"\n  height="24"\n'
        '  viewBox="0 0 24 24"\n  fill="none"\n  stroke="currentColor"\n  stroke-width="2"\n'
        '  stroke-linecap="round"\n  stroke-linejoin="round"\n>\n' % name
    )
    return head + "\n".join(lines) + "\n</svg>\n"


def main(argv):
    src = DEFAULT
    if argv[:1] == ["--from"]:
        src, argv = pathlib.Path(argv[1]), argv[2:]
    icons = src / "dist/esm/icons"
    missing = []
    for name in argv:
        js = icons / (name + ".js")
        if not js.exists():
            missing.append(name)
            continue
        (ROOT / "assets/icons" / (name + ".svg")).write_text(svg(name, js.read_text()))
    if missing:
        print("not in this Lucide version:", " ".join(missing), file=sys.stderr)
    return 1 if missing else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
