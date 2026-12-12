#!/usr/bin/env python3
"""Generates the in-app folder artwork from the Origin folder shape.

Writes one SVG per folder kind next to this script and renders 48 px and
256 px PNGs with rsvg-convert.
"""
import pathlib
import subprocess

HERE = pathlib.Path(__file__).parent

BACK = ("M64 204 C64 164 96 132 136 132 L354 132 C378 132 400 142 416 160 L456 204 "
        "C466 215 480 221 495 221 L888 221 C928 221 960 253 960 293 L960 820 "
        "C960 860 928 892 888 892 L136 892 C96 892 64 860 64 820 Z")
FRONT = ("M64 336 C64 301 92 273 127 273 L897 273 C932 273 960 301 960 336 L960 820 "
         "C960 860 928 892 888 892 L136 892 C96 892 64 860 64 820 Z")


def folder(colors, motif=""):
    back_top, back_bottom, front_top, front_mid, front_bottom, rim = colors
    return f'''<?xml version="1.0" encoding="UTF-8"?>
<svg xmlns="http://www.w3.org/2000/svg" width="1024" height="1024" viewBox="0 0 1024 1024">
  <defs>
    <linearGradient id="back" x1="0" y1="0" x2="0" y2="1">
      <stop offset="0" stop-color="{back_top}"/><stop offset="1" stop-color="{back_bottom}"/>
    </linearGradient>
    <linearGradient id="front" x1="0" y1="0" x2="0" y2="1">
      <stop offset="0" stop-color="{front_top}"/><stop offset="0.12" stop-color="{front_mid}"/>
      <stop offset="1" stop-color="{front_bottom}"/>
    </linearGradient>
    <linearGradient id="sky" x1="0" y1="0" x2="0" y2="1">
      <stop offset="0" stop-color="#5cc0ff"/><stop offset="1" stop-color="#c9ecff"/>
    </linearGradient>
    <linearGradient id="wall" x1="0" y1="0" x2="1" y2="1">
      <stop offset="0" stop-color="#7b5cff"/><stop offset="0.55" stop-color="#e25a9b"/>
      <stop offset="1" stop-color="#ffb057"/>
    </linearGradient>
    <filter id="drop" x="-10%" y="-10%" width="120%" height="130%">
      <feDropShadow dx="0" dy="18" stdDeviation="22" flood-color="#000" flood-opacity="0.28"/>
    </filter>
    <filter id="lip" x="-10%" y="-20%" width="120%" height="140%">
      <feDropShadow dx="0" dy="-6" stdDeviation="10" flood-color="#000" flood-opacity="0.24"/>
    </filter>
    <filter id="lift" x="-30%" y="-30%" width="160%" height="160%">
      <feDropShadow dx="0" dy="12" stdDeviation="14" flood-color="#000" flood-opacity="0.3"/>
    </filter>
  </defs>
  <path filter="url(#drop)" fill="url(#back)" d="{BACK}"/>
  <path filter="url(#lip)" fill="url(#front)" d="{FRONT}"/>
  <path fill="none" stroke="#fff" stroke-opacity="{rim}" stroke-width="4"
        d="M66 336 C66 302 93 275 127 275 L897 275 C931 275 958 302 958 336"/>
{motif}
</svg>
'''


def tinted(top, light, dark, deep):
    return (light, deep, light, top, dark, "0.45")


def sheet(x, y, angle, accent):
    lines = "".join(
        f'<rect x="-100" y="{-80 + i * 52}" width="{200 if i % 3 != 2 else 130}" height="24" rx="12" fill="#c3ccda"/>'
        for i in range(4))
    return (f'<g transform="translate({x} {y}) rotate({angle})" filter="url(#lift)">'
            f'<rect x="-145" y="-190" width="290" height="380" rx="26" fill="#fff"/>'
            f'<rect x="-100" y="-145" width="130" height="34" rx="17" fill="{accent}"/>{lines}</g>')


def photo(x, y, angle):
    return (f'<g transform="translate({x} {y}) rotate({angle})" filter="url(#lift)">'
            '<rect x="-190" y="-150" width="380" height="300" rx="28" fill="#fff"/>'
            '<rect x="-164" y="-124" width="328" height="248" rx="12" fill="url(#sky)"/>'
            '<circle cx="84" cy="-58" r="38" fill="#ffd23f"/>'
            '<path d="M-164 124 L-164 62 L-62 -40 L38 62 L84 22 L164 98 L164 124 Z" fill="#3fa66b"/>'
            '<path d="M-20 124 L84 22 L164 98 L164 124 Z" fill="#2f8455"/></g>')


MOTIFS = {
    "documents": sheet(462, 592, -8, "#8a9cc0") + sheet(580, 600, 7, "#4b7bec"),
    "downloads": (
        '<g filter="url(#lift)"><circle cx="512" cy="582" r="210" fill="#fff"/></g>'
        '<path d="M478 452 h68 v118 h66 L512 674 L412 570 h66 Z" fill="#239a5f" '
        'stroke="#239a5f" stroke-width="18" stroke-linejoin="round"/>'
        '<rect x="408" y="704" width="208" height="34" rx="17" fill="#239a5f"/>'),
    "pictures": photo(450, 552, -10) + photo(572, 622, 7),
    "music": (
        '<g filter="url(#lift)"><circle cx="470" cy="582" r="212" fill="#232227"/></g>'
        '<g fill="none" stroke="#4a4852" stroke-width="8">'
        '<circle cx="470" cy="582" r="176"/><circle cx="470" cy="582" r="140"/></g>'
        '<circle cx="470" cy="582" r="84" fill="#ffd23f"/><circle cx="470" cy="582" r="18" fill="#232227"/>'
        '<g filter="url(#lift)" fill="#fff"><ellipse cx="600" cy="712" rx="68" ry="50"/>'
        '<ellipse cx="760" cy="672" rx="68" ry="50"/>'
        '<path d="M632 712 V448 L828 400 V672 H792 V478 L668 508 V712 Z"/></g>'),
    "videos": (
        '<g filter="url(#lift)"><rect x="300" y="500" width="424" height="270" rx="30" fill="#2b2933"/>'
        '<g transform="rotate(-9 318 480)"><rect x="300" y="404" width="424" height="82" rx="18" fill="#2b2933"/>'
        '<path d="M352 404 h62 l-44 82 h-62 Z M474 404 h62 l-44 82 h-62 Z M596 404 h62 l-44 82 h-62 Z" fill="#fff"/></g></g>'
        '<path d="M466 568 L596 636 L466 704 Z" fill="#fff" stroke="#fff" stroke-width="24" stroke-linejoin="round"/>'),
    "desktop": (
        '<g filter="url(#lift)"><rect x="288" y="418" width="448" height="298" rx="30" fill="#26252c"/>'
        '<path d="M470 716 h84 l18 62 h-120 Z" fill="#dfe3ea"/>'
        '<rect x="410" y="766" width="204" height="30" rx="15" fill="#fff"/></g>'
        '<rect x="312" y="442" width="400" height="250" rx="12" fill="url(#wall)"/>'
        '<rect x="312" y="648" width="400" height="44" fill="#000" fill-opacity="0.35"/>'
        '<circle cx="346" cy="670" r="12" fill="#fff"/><circle cx="386" cy="670" r="12" fill="#fff" fill-opacity="0.7"/>'),
    "public": (
        '<g filter="url(#lift)" fill="#fff"><circle cx="420" cy="506" r="84"/>'
        '<path d="M274 754 C274 646 340 604 420 604 C500 604 566 646 566 754 Z"/></g>'
        '<g filter="url(#lift)" fill="#fff3d6"><circle cx="634" cy="536" r="72"/>'
        '<path d="M508 770 C508 668 562 628 634 628 C706 628 760 668 760 770 Z"/></g>'),
    "templates": (
        '<g filter="url(#lift)"><rect x="362" y="396" width="300" height="396" rx="30" fill="#fff"/></g>'
        '<g fill="none" stroke="#a58b6c" stroke-width="16" stroke-dasharray="34 22" stroke-linecap="round">'
        '<rect x="402" y="436" width="220" height="316" rx="12"/></g>'
        '<path d="M512 536 v116 M454 594 h116" stroke="#a58b6c" stroke-width="30" stroke-linecap="round"/>'),
    "applications": "".join(
        f'<g filter="url(#lift)"><rect x="{x}" y="{y}" width="168" height="168" rx="44" fill="{c}"/></g>'
        for x, y, c in [(332, 408, "#ff6b6b"), (524, 408, "#ffd23f"),
                        (332, 600, "#3ecf8e"), (524, 600, "#fff")]),
    "home": (
        '<g filter="url(#lift)" fill="#fff" stroke="#fff" stroke-width="30" stroke-linejoin="round">'
        '<path d="M314 586 L512 418 L710 586 L664 586 L664 762 L360 762 L360 586 Z"/></g>'
        '<rect x="468" y="640" width="88" height="136" rx="16" fill="#3d7fe0"/>'),
}

COLORS = {
    "documents": tinted("#8ea6cc", "#a9bddd", "#6c83aa", "#566b91"),
    "downloads": tinted("#45bd80", "#66d39b", "#2a9a63", "#1f7f50"),
    "pictures": tinted("#45a8ee", "#72c2f8", "#2a7fd0", "#2169b0"),
    "music": tinted("#f4745a", "#ff9a7f", "#d94f3a", "#b53d2c"),
    "videos": tinted("#9a72e6", "#b794f4", "#7750c4", "#613fa5"),
    "desktop": tinted("#35bab8", "#5bd3d0", "#1f9496", "#177a7d"),
    "public": tinted("#efae38", "#fbc761", "#d38a1c", "#b17114"),
    "templates": tinted("#b9a48a", "#cdbba4", "#98836a", "#7f6c55"),
    "applications": tinted("#6670e0", "#8b93f0", "#4a53bd", "#3b429d"),
    "home": tinted("#4f90ec", "#79adf6", "#3470cc", "#2a5cac"),
    # Plain folders: the Origin folder without the O.
    "plain_dark": ("#55565c", "#2a2b2f", "#6a6b72", "#55565c", "#333438", "0.22"),
    "plain_light": ("#d3d5da", "#a9acb4", "#ffffff", "#f4f5f7", "#d6d8de", "0.9"),
}

for name, colors in COLORS.items():
    svg = HERE / f"{name}.svg"
    svg.write_text(folder(colors, MOTIFS.get(name, "")))
    for size in (48, 256):
        subprocess.run(["rsvg-convert", "-w", str(size), "-h", str(size), str(svg),
                        "-o", str(HERE / f"{name}_{size}.png")], check=True)
