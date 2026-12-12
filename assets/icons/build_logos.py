#!/usr/bin/env python3
"""Puts each language logo from logos/ onto Origin's file sheet.

Writes lang/<name>_256.png (and the composed SVG next to it).
"""
import pathlib
import re
import subprocess

HERE = pathlib.Path(__file__).parent
SHEET = (HERE / "files/code.svg").read_text()
# Everything up to the motif: the definitions and the sheet with its fold.
SHEET = SHEET[:SHEET.index('<g fill="none" stroke="url(#code)"')]

# name -> (logo file, edge length on the 256 px sheet)
LOGOS = {
    "python": ("python", 150), "rust": ("rust", 138), "java": ("java", 136),
    "javascript": ("javascript", 118), "typescript": ("typescript", 138),
    "react": ("react", 138), "c": ("c", 182), "cpp": ("cpp", 168),
    "csharp": ("c-sharp", 170), "go": ("go2", 148), "lua": ("lua", 126),
    "php": ("php", 148), "ruby": ("ruby", 122), "swift": ("swift", 128),
    "kotlin": ("kotlin", 116), "zig": ("zig", 132), "css": ("css", 118),
    "powershell": ("powershell", 136), "docker": ("docker", 142),
    "git": ("git", 140),
}


def logo(name, edge, centre_y):
    """The logo's SVG, placed as a nested element."""
    text = (HERE / "logos" / f"{name}.svg").read_text()
    text = text[text.index("<svg"):]
    head = text[:text.index(">") + 1]
    box = re.search(r'viewBox="([^"]+)"', head)
    if box:
        box = box[1]
    else:
        width = re.search(r'width="([\d.]+)', head)[1]
        height = re.search(r'height="([\d.]+)', head)[1]
        box = f"0 0 {width} {height}"
    fill = ' fill="none"' if 'fill="none"' in head else ""
    body = text[len(head):text.rindex("</svg>")]
    return (f'<svg x="{128 - edge / 2}" y="{centre_y - edge / 2}" width="{edge}" '
            f'height="{edge}" viewBox="{box}"{fill}>{body}</svg>')


def write(name, content):
    svg = HERE / "lang" / f"{name}.svg"
    svg.write_text(SHEET + content + "\n</svg>\n")
    subprocess.run(["rsvg-convert", "-w", "256", "-h", "256", str(svg),
                    "-o", str(HERE / "lang" / f"{name}_256.png")], check=True)


for name, (source, edge) in LOGOS.items():
    write(name, logo(source, edge, 148))

# A Java archive: the cup above, a "JAR" band below.
BAND = (
    '<rect x="64" y="176" width="128" height="52" rx="14" fill="#e76f00"/>'
    '<g fill="none" stroke="#fff" stroke-width="8" stroke-linecap="round" stroke-linejoin="round">'
    '<path d="M99 189 V208 Q99 216 90 216 Q84 216 82 211"/>'
    '<path d="M112 215 L124 189 L136 215 M117 206 H131"/>'
    '<path d="M153 215 V189 H165 Q174 189 174 196.5 Q174 204 165 204 H153 M165 204 L175 215"/></g>')
write("jar", logo("java", 104, 122) + BAND)
