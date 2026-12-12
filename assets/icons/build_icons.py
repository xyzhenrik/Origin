#!/usr/bin/env python3
"""Generates Origin's glyph, file-type and system icons.

Writes one SVG per icon into glyphs/, files/ and system/ next to this script
and renders PNGs with rsvg-convert:

* glyphs/<name>.png           72x72, pure white on transparency (tinted in-app)
* files/<name>_{48,256}.png   colourful file-type icons on a document sheet
                              (generic kinds plus language / format badges)
* system/<name>_{48,256}.png  sidebar / location icons

The folder artwork lives in folders/build.py and is not touched here.
"""
import math
import pathlib
import random
import subprocess

HERE = pathlib.Path(__file__).parent

# --------------------------------------------------------------------------
# Glyphs: drawn in the user's 24-unit box (assets/icons/user/source-custom.txt):
# regular weight, 1.7 unit round strokes, squares ~18 units, circles ~19,
# upright shapes ~19.5 tall. Rendered at 72x72 (3x).
# back, forward, chevrons, search and close are the user's own drawings
# (ChevronLeft/Right/Down, Search, TabClose); the rest are drawn to match.
# --------------------------------------------------------------------------

STROKE = ('fill="none" stroke="#fff" stroke-width="1.7" '
          'stroke-linecap="round" stroke-linejoin="round"')
SOLID = 'fill="#fff" stroke="none"'


def glyph(body):
    return ('<?xml version="1.0" encoding="UTF-8"?>\n'
            '<svg xmlns="http://www.w3.org/2000/svg" width="72" height="72" viewBox="0 0 24 24">\n'
            f'  <g {STROKE}>{body}</g>\n</svg>\n')


GLYPHS = {
    # User drawings.
    "back": '<path d="M15 4.8 7.9 12l7.1 7.2"/>',
    "forward": '<path d="M9 4.8l7.1 7.2L9 19.2"/>',
    "chevron_right": '<path d="M9 4.8l7.1 7.2L9 19.2"/>',
    "chevron_down": '<path d="M5 8.7l7 6.8 7-6.8"/>',
    "search": '<circle cx="10.5" cy="10.5" r="6.9"/><path d="M15.6 15.6l4.8 4.8"/>',
    "close": '<path d="M7 7l10 10M17 7 7 17"/>',
    # Drawn to match.
    "view_icons": ''.join(f'<rect x="{x}" y="{y}" width="7" height="7" rx="2"/>'
                          for x in (3.4, 13.6) for y in (3.4, 13.6)),
    "view_list": ''.join(f'<circle cx="4.4" cy="{y}" r="1.25" {SOLID}/>'
                         f'<path d="M8.6 {y}H20.4"/>' for y in (5.9, 12, 18.1)),
    "view_columns": ('<rect x="2.7" y="4.5" width="18.6" height="15" rx="3.6"/>'
                     '<path d="M8.9 4.5v15M15.1 4.5v15"/>'),
    "view_gallery": ('<rect x="2.7" y="3.4" width="18.6" height="10.8" rx="3"/>'
                     + ''.join(f'<rect x="{x}" y="17.2" width="5.6" height="3.6" rx="1.3" {SOLID}/>'
                               for x in (1.85, 9.2, 16.55))),
    # Sort/group: descending bars plus a small detached chevron.
    "sort": ('<path d="M3.6 6.3H13M3.6 12H10.4M3.6 17.7H7.8"/>'
             '<path d="M15.6 10.9l2.7 2.7 2.7-2.7"/>'),
    "more": ''.join(f'<circle cx="{x}" cy="12" r="1.75" {SOLID}/>' for x in (4.8, 12, 19.2)),
    "eject": '<path d="M12 4.3l7.4 9H4.6z"/><path d="M4.6 18.8h14.8"/>',
    "new_folder": ('<path d="M2.7 7.6C2.7 6.2 3.8 5 5.3 5H8.8c.6 0 1.1.3 1.5.7l1.6 1.8h6.8'
                   'c1.4 0 2.6 1.2 2.6 2.6v6.8c0 1.4-1.2 2.6-2.6 2.6H5.3c-1.4 0-2.6-1.2-2.6-2.6z"/>'
                   '<path d="M12 10.4v6M9 13.4h6"/>'),
    "lock": ('<path d="M8.1 10.4V8a3.9 3.9 0 0 1 7.8 0v2.4"/>'
             '<rect x="4.7" y="10.4" width="14.6" height="10.2" rx="2.8"/>'
             f'<circle cx="12" cy="15.5" r="1.35" {SOLID}/>'),
}

# --------------------------------------------------------------------------
# Shared colour icon pieces (256x256 canvas).
# --------------------------------------------------------------------------

COMMON_DEFS = '''
    <filter id="drop" x="-20%" y="-20%" width="140%" height="140%">
      <feDropShadow dx="0" dy="4" stdDeviation="5" flood-color="#000" flood-opacity="0.28"/>
    </filter>
    <filter id="lift" x="-30%" y="-30%" width="160%" height="160%">
      <feDropShadow dx="0" dy="3" stdDeviation="4" flood-color="#000" flood-opacity="0.25"/>
    </filter>
    <linearGradient id="paper" x1="0" y1="0" x2="0" y2="1">
      <stop offset="0" stop-color="#ffffff"/><stop offset="1" stop-color="#eef0f4"/>
    </linearGradient>
    <linearGradient id="fold" x1="0" y1="0" x2="1" y2="1">
      <stop offset="0" stop-color="#e9ecf1"/><stop offset="1" stop-color="#c3c9d3"/>
    </linearGradient>
    <linearGradient id="sky" x1="0" y1="0" x2="0" y2="1">
      <stop offset="0" stop-color="#4fb6fb"/><stop offset="1" stop-color="#c2e9ff"/>
    </linearGradient>
    <linearGradient id="silver" x1="0" y1="0" x2="0" y2="1">
      <stop offset="0" stop-color="#f1f3f6"/><stop offset="1" stop-color="#a7aeb9"/>
    </linearGradient>
'''


def doc(defs, body):
    return ('<?xml version="1.0" encoding="UTF-8"?>\n'
            '<svg xmlns="http://www.w3.org/2000/svg" width="256" height="256" viewBox="0 0 256 256">\n'
            f'  <defs>{COMMON_DEFS}{defs}  </defs>\n{body}\n</svg>\n')


def grad(name, top, bottom, x2=0, y2=1):
    return (f'<linearGradient id="{name}" x1="0" y1="0" x2="{x2}" y2="{y2}">'
            f'<stop offset="0" stop-color="{top}"/><stop offset="1" stop-color="{bottom}"/>'
            '</linearGradient>\n')


# Document sheet with a folded top-right corner.
SHEET = ('M58 12 H162 L216 66 V226 Q216 244 198 244 H58 Q40 244 40 226 V30 Q40 12 58 12 Z')
FOLD = 'M162 12 V50 Q162 66 178 66 H216 Z'


def sheet(motif):
    return (f'<path filter="url(#drop)" fill="url(#paper)" d="{SHEET}"/>'
            f'<path fill="none" stroke="#000" stroke-opacity="0.13" stroke-width="2" d="{SHEET}"/>'
            f'<path fill="url(#fold)" d="{FOLD}"/>'
            f'<path fill="none" stroke="#000" stroke-opacity="0.12" stroke-width="2" '
            f'stroke-linejoin="round" d="{FOLD}"/>\n{motif}')


def lines(ys, color, x=66, width=124, short=84, h=12):
    out = ""
    for i, y in enumerate(ys):
        w = short if i == len(ys) - 1 else width
        out += f'<rect x="{x}" y="{y}" width="{w}" height="{h}" rx="{h / 2}" fill="{color}"/>'
    return out


def letters_badge(fill_id, strokes, y=146):
    return (f'<rect x="62" y="{y}" width="132" height="66" rx="14" fill="url(#{fill_id})"/>'
            f'<path d="{strokes}" fill="none" stroke="#fff" stroke-width="9" '
            'stroke-linecap="round" stroke-linejoin="round"/>')


def gear_path(cx, cy, teeth, r_out, r_in, tooth_frac=0.5):
    pts = []
    step = 2 * math.pi / teeth
    half = step * tooth_frac / 2
    for i in range(teeth):
        a = i * step - math.pi / 2
        for ang, r in ((a - half * 1.25, r_in), (a - half * 0.8, r_out),
                       (a + half * 0.8, r_out), (a + half * 1.25, r_in)):
            pts.append(f"{cx + r * math.cos(ang):.1f} {cy + r * math.sin(ang):.1f}")
    return "M" + " L".join(pts) + " Z"


def zipper():
    out = ['<rect x="111" y="12" width="34" height="138" fill="#3a404c"/>']
    for i, y in enumerate(range(16, 140, 13)):
        x = 113 if i % 2 == 0 else 127
        out.append(f'<rect x="{x}" y="{y}" width="16" height="9" rx="3" fill="url(#tooth)"/>')
    # Slider and pull tab.
    out.append('<path filter="url(#lift)" d="M106 140 H150 L144 170 Q142 178 134 178 H122 '
               'Q114 178 112 170 Z" fill="url(#metal)" stroke="#6f7784" stroke-width="2.5" stroke-linejoin="round"/>')
    out.append('<path filter="url(#lift)" d="M117 172 H139 Q143 172 143 177 V218 Q143 230 131 230 '
               'H125 Q113 230 113 218 V177 Q113 172 117 172 Z" fill="url(#metal)" stroke="#6f7784" stroke-width="2.5"/>')
    out.append('<rect x="121" y="198" width="14" height="22" rx="7" fill="#3a404c"/>')
    return "".join(out)


FILE_DEFS = {
    "code": grad("code", "#8b6cff", "#3d7fe0"),
    "video": grad("vid", "#b794f4", "#7750c4"),
    "audio": grad("aud", "#ff9a7f", "#e0485f"),
    "pdf": grad("pdf", "#f2594b", "#c9302c"),
    "word": grad("word", "#4f90ec", "#2a5cac"),
    "spreadsheet": grad("xls", "#3ecf8e", "#1f9a5a"),
    "presentation": grad("ppt", "#ffa24d", "#ec6a1c"),
    "archive_zip": grad("tooth", "#f4f6f8", "#b4bbc6") + grad("metal", "#f7f8fa", "#9aa2ae"),
    "archive": grad("box", "#d8a466", "#b27a3e") + grad("lid", "#e7bb80", "#c99355"),
    "disk_image": ('<radialGradient id="disc" cx="0.5" cy="0.5" r="0.5">'
                   '<stop offset="0.2" stop-color="#f5f7fa"/><stop offset="1" stop-color="#b9c0cb"/>'
                   '</radialGradient>\n'
                   '<linearGradient id="sheen" x1="0" y1="0" x2="1" y2="1">'
                   '<stop offset="0.15" stop-color="#ff9ad5" stop-opacity="0"/>'
                   '<stop offset="0.35" stop-color="#ff9ad5" stop-opacity="0.55"/>'
                   '<stop offset="0.5" stop-color="#8fd3ff" stop-opacity="0.6"/>'
                   '<stop offset="0.65" stop-color="#a7f5b5" stop-opacity="0.55"/>'
                   '<stop offset="0.85" stop-color="#ffe58f" stop-opacity="0"/>'
                   '</linearGradient>\n'),
    "executable": grad("gear", "#8792a6", "#4b5568"),
    "font": "",
}

FILES = {
    "document": sheet(
        '<rect x="66" y="74" width="70" height="20" rx="10" fill="#8a9cc0"/>'
        + lines((112, 138, 164, 190), "#c6cedb")),
    "text": sheet(lines((70, 94, 118, 142, 166, 190), "#7d8594", h=11)),
    "code": sheet(
        '<g fill="none" stroke="url(#code)" stroke-width="17" stroke-linecap="round" '
        'stroke-linejoin="round"><path d="M98 112 L68 142 L98 172"/>'
        '<path d="M158 112 L188 142 L158 172"/><path d="M140 96 L116 188"/></g>'),
    "image": sheet(
        '<g filter="url(#lift)"><rect x="58" y="84" width="140" height="120" rx="14" fill="#fff"/></g>'
        '<rect x="66" y="92" width="124" height="104" rx="8" fill="url(#sky)"/>'
        '<circle cx="158" cy="122" r="14" fill="#ffd23f"/>'
        '<path d="M66 196 V170 L106 130 L146 170 L162 156 L190 184 V196 Z" fill="#3fa66b"/>'
        '<path d="M118 196 L162 156 L190 184 V196 Z" fill="#2f8455"/>'),
    "video": sheet(
        '<rect x="60" y="88" width="136" height="116" rx="14" fill="#2b2933"/>'
        + ''.join(f'<rect x="{x}" y="{y}" width="12" height="10" rx="2.5" fill="#fff" fill-opacity="0.85"/>'
                  for x in range(72, 190, 24) for y in (95, 187))
        + '<rect x="68" y="112" width="120" height="68" rx="6" fill="url(#vid)"/>'
        '<path d="M115 128 L148 146 L115 164 Z" fill="#fff" stroke="#fff" stroke-width="10" '
        'stroke-linejoin="round"/>'),
    "audio": sheet(
        '<circle cx="128" cy="146" r="60" fill="url(#aud)"/>'
        '<g fill="#fff"><ellipse cx="106" cy="178" rx="18" ry="13" transform="rotate(-20 106 178)"/>'
        '<ellipse cx="152" cy="168" rx="18" ry="13" transform="rotate(-20 152 168)"/>'
        '<path d="M115 178 V118 L169 105 V168 H161 V127 L123 136 V178 Z"/></g>'),
    "pdf": sheet(
        lines((74, 98, 122), "#c6cedb")
        + letters_badge("pdf", "M82 194 V162 H94 Q104 162 104 171.5 Q104 181 94 181 H82 "
                               "M118 194 V162 H127 Q143 162 143 178 Q143 194 127 194 Z "
                               "M158 194 V162 H176 M158 177 H172", y=146)),
    "word": sheet(
        lines((74, 98, 122), "#c6cedb")
        + letters_badge("word", "M96 162 L108 195 L128 168 L148 195 L160 162", y=146)),
    "spreadsheet": sheet(
        '<rect x="62" y="82" width="132" height="122" rx="12" fill="#e8f7ee" stroke="url(#xls)" '
        'stroke-width="8"/>'
        '<path d="M62 94 Q62 82 74 82 H182 Q194 82 194 94 V114 H62 Z" fill="url(#xls)"/>'
        '<path d="M106 114 V204 M150 114 V204 M62 144 H194 M62 174 H194" stroke="#2fb46a" '
        'stroke-width="6"/>'),
    "presentation": sheet(
        '<path d="M128 178 V206 M110 210 L128 196 L146 210" fill="none" stroke="#8a919c" '
        'stroke-width="8" stroke-linecap="round" stroke-linejoin="round"/>'
        '<rect x="58" y="88" width="140" height="94" rx="12" fill="url(#ppt)"/>'
        '<g fill="#fff"><rect x="80" y="138" width="22" height="28" rx="4"/>'
        '<rect x="117" y="118" width="22" height="48" rx="4"/>'
        '<rect x="154" y="104" width="22" height="62" rx="4"/></g>'),
    "archive_zip": sheet(zipper()),
    "archive": sheet(
        '<g filter="url(#lift)"><rect x="70" y="122" width="116" height="86" rx="8" fill="url(#box)"/>'
        '<rect x="62" y="98" width="132" height="32" rx="7" fill="url(#lid)"/></g>'
        '<rect x="116" y="98" width="24" height="110" fill="#f3dcb5" fill-opacity="0.85"/>'
        '<rect x="70" y="130" width="116" height="6" fill="#000" fill-opacity="0.12"/>'),
    "disk_image": sheet(
        '<g filter="url(#lift)"><circle cx="128" cy="146" r="62" fill="url(#disc)"/></g>'
        '<circle cx="128" cy="146" r="62" fill="url(#sheen)"/>'
        '<circle cx="128" cy="146" r="61" fill="none" stroke="#8e97a4" stroke-width="2"/>'
        '<circle cx="128" cy="146" r="22" fill="#e6eaef" stroke="#a2aab6" stroke-width="3"/>'
        '<circle cx="128" cy="146" r="9" fill="#5b6270"/>'),
    "executable": sheet(
        f'<path fill="url(#gear)" fill-rule="evenodd" d="{gear_path(128, 146, 8, 60, 46)} '
        'M128 124 A22 22 0 1 0 128.01 124 Z"/>'),
    "font": sheet(
        '<g fill="none" stroke="#2f3542" stroke-width="15" stroke-linecap="round" '
        'stroke-linejoin="round"><path d="M64 200 L98 92 L132 200 M78 162 H118"/>'
        '<circle cx="164" cy="178" r="20"/><path d="M184 152 V200"/></g>'),
}

# --------------------------------------------------------------------------
# Specific file types: a large coloured badge with a stroked label, or a
# motif where a picture says more. Labels are drawn with the small stroke
# alphabet below (no fonts involved), on a 10-unit cap height.
# --------------------------------------------------------------------------

STROKE_FONT = {
    "A": (8, "M0 10 L4 0 L8 10 M1.5 6.6 H6.5"),
    "C": (7.6, "M7.4 2 A4.4 5 0 1 0 7.4 8"),
    "G": (8.4, "M7.6 1.9 A4.3 5 0 1 0 8.4 5.4 H5"),
    "H": (7.4, "M0 0 V10 M7.4 0 V10 M0 5 H7.4"),
    "I": (0, "M0 0 V10"),
    "J": (5.6, "M5.6 0 V6.6 C5.6 8.8 4.4 10 2.7 10 C1.3 10 0.4 9.2 0 8"),
    "K": (7, "M0 0 V10 M7 0 L0 6.6 M2.7 4.3 L7 10"),
    "L": (6, "M0 0 V10 H6"),
    "M": (9, "M0 10 V0 L4.5 6.4 L9 0 V10"),
    "O": (8.8, "M4.4 0 A4.4 5 0 1 0 4.41 0 Z"),
    "P": (6.8, "M0 10 V0 H3.6 C5.6 0 6.8 1.3 6.8 3.1 C6.8 4.9 5.6 6.2 3.6 6.2 H0"),
    "Q": (8.8, "M4.4 0 A4.4 5 0 1 0 4.41 0 Z M5.6 7.2 L9 10.6"),
    "R": (7, "M0 10 V0 H3.6 C5.6 0 6.8 1.2 6.8 3 C6.8 4.8 5.6 6 3.6 6 H0 M3.8 6 L7 10"),
    "S": (6.8, "M6.6 1.7 C5.9 0.5 4.8 0 3.5 0 C1.7 0 0.4 1 0.4 2.6 C0.4 4.3 1.9 4.8 3.5 5.2 "
               "C5.3 5.6 6.8 6.2 6.8 7.6 C6.8 9.1 5.4 10 3.4 10 C2 10 0.7 9.4 0 8.2"),
    "T": (8, "M0 0 H8 M4 0 V10"),
    "U": (7.4, "M0 0 V6.3 C0 8.7 1.5 10 3.7 10 C5.9 10 7.4 8.7 7.4 6.3 V0"),
    "V": (8, "M0 0 L4 10 L8 0"),
    "W": (11, "M0 0 L2.6 10 L5.5 2.2 L8.4 10 L11 0"),
    "X": (7.6, "M0 0 L7.6 10 M7.6 0 L0 10"),
    "Y": (8, "M0 0 L4 5 L8 0 M4 5 V10"),
    "Z": (7.2, "M0 0 H7.2 L0 10 H7.2"),
    "F": (6.2, "M6.2 0 H0 V10 M0 5 H5"),
    "+": (5.4, "M2.7 2.3 V7.7 M0 5 H5.4"),
    "#": (7.4, "M2.8 1 L1.8 9 M6 1 L5 9 M0.4 3.6 H7.4 M0 6.4 H7"),
    "{": (4.4, "M4.4 0 C2.8 0 2.2 0.7 2.2 2 V3.5 C2.2 4.5 1.6 5 0 5 C1.6 5 2.2 5.5 2.2 6.5 V8 "
               "C2.2 9.3 2.8 10 4.4 10"),
    "}": (4.4, "M0 0 C1.6 0 2.2 0.7 2.2 2 V3.5 C2.2 4.5 2.8 5 4.4 5 C2.8 5 2.2 5.5 2.2 6.5 V8 "
               "C2.2 9.3 1.6 10 0 10"),
    " ": (1.5, ""),
}


def label(text, cx, cy, cap, stroke, color, gap=2.6):
    """Stroked text centred on (cx, cy); cap = cap height in px."""
    s = cap / 10
    widths = [STROKE_FONT[ch][0] for ch in text]
    total = sum(widths) + gap * (len(text) - 1)
    x = -total / 2
    parts = []
    for ch, w in zip(text, widths):
        d = STROKE_FONT[ch][1]
        if d:
            parts.append(f'<path transform="translate({x:.2f} 0)" d="{d}"/>')
        x += w + gap
    return (f'<g transform="translate({cx} {cy - cap / 2}) scale({s:.4f})" fill="none" '
            f'stroke="{color}" stroke-width="{stroke / s:.3f}" stroke-linecap="round" '
            f'stroke-linejoin="round">{"".join(parts)}</g>')


def label_width(text, cap, gap=2.6):
    return (sum(STROKE_FONT[ch][0] for ch in text) + gap * (len(text) - 1)) * cap / 10


# Badge geometry: wide and tall so the colour reads even at 20 px.
BADGE = (46, 98, 164, 116)  # x, y, w, h


def big_badge(fill, text, ink="#fff", cap=None, stroke=None, top_lines=True, extra=""):
    x, y, w, h = BADGE
    n = len(text.replace(" ", ""))
    if cap is None:
        cap = {1: 70, 2: 62, 3: 52, 4: 42}.get(n, 34)
    if stroke is None:
        stroke = {1: 16, 2: 15, 3: 13, 4: 10.5}.get(n, 8.5)
    # Keep a clear gap between letters, then shrink to fit the badge width.
    gap = lambda c: max(2.6, (stroke + 7) * 10 / c)
    while label_width(text, cap, gap(cap)) + stroke > w - 24:
        cap -= 1
    out = lines((44, 68), "#c6cedb", width=96, short=70) if top_lines else ""
    out += (f'<rect x="{x}" y="{y}" width="{w}" height="{h}" rx="18" fill="{fill}"/>'
            f'<rect x="{x}" y="{y}" width="{w}" height="{h / 2}" rx="18" fill="#fff" fill-opacity="0.08"/>'
            + extra
            + label(text, x + w / 2, y + h / 2, cap, stroke, ink, gap(cap)))
    return sheet(out)



NEW_FILE_DEFS = {
    "python": grad("py", "#4b8bd0", "#2f5f98"),
    "rust": grad("rs", "#3d3734", "#1f1b19"),
    "java": grad("java", "#c4802e", "#8a4e14"),
    "jar": grad("glass", "#e9f2f8", "#b8c9d6") + grad("lidm", "#f08a2c", "#c4461c"),
    "javascript": grad("js", "#f7df1e", "#e8c512"),
    "typescript": grad("ts", "#3d8ad8", "#2563a8"),
    "react": grad("jsx", "#2c313c", "#1b1f26"),
    "c": grad("c", "#6b7fd0", "#3f4fa0"),
    "cpp": grad("cpp", "#1878c4", "#0a4c8a"),
    "csharp": grad("cs", "#8e3fb0", "#5e1f80"),
    "go": grad("go", "#2cc3e6", "#0090b8"),
    "lua": grad("lua", "#3b3fb8", "#1a1c80"),
    "shell": grad("term", "#3a404c", "#1d2128"),
    "powershell": grad("pwsh", "#2f6cc0", "#0e2f66"),
    "html": grad("html", "#f0663c", "#c8381a"),
    "css": grad("css", "#8a4fd0", "#5a2a99"),
    "json": grad("json", "#4a4f5a", "#2a2d33"),
    "yaml": grad("yaml", "#e0333a", "#a8141c"),
    "toml": grad("toml", "#b8622e", "#87401a"),
    "xml": grad("xml", "#2a7fd0", "#0a52a0"),
    "markdown": grad("md", "#4a5060", "#262a33"),
    "php": grad("php", "#8f93cc", "#5d6199"),
    "ruby": grad("gemA", "#ff5a5f", "#c41e2a") + grad("gemB", "#d7262f", "#8e0f18"),
    "swift": grad("swift", "#ff7a45", "#e0402a"),
    "kotlin": grad("kt", "#8a5cff", "#e8487a", 1, 1),
    "sql": grad("sql", "#2f9cae", "#146a7c"),
    "zig": grad("zig", "#f7a63a", "#d4761c"),
    "config": grad("cfg", "#3fb6a8", "#1f8478"),
    "log": "",
    "lockfile": grad("lockbody", "#f6c342", "#d8951a") + grad("shackle", "#eef1f5", "#9aa2ae"),
    "package": grad("boxtop", "#e9c48c", "#d4a463") + grad("boxl", "#d29a58", "#b27a3e")
               + grad("boxr", "#b98142", "#946231"),
    "appimage": grad("app", "#4fb0f0", "#3a5ccc", 1, 1),
    "android": grad("apk", "#4fe08f", "#22a860"),
    "torrent": grad("mag", "#ff5a52", "#c8221c") + grad("tip", "#f4f6f8", "#a7aeb9"),
    "database": grad("db", "#5aa0e8", "#2f6ab8") + grad("dbtop", "#9fd0ff", "#6aa8ee"),
    "certificate": grad("seal", "#ff6a5a", "#c62828") + grad("ribbon", "#e0453a", "#a41c1c"),
    "subtitle": grad("screen", "#3a3f4a", "#1f232a"),
    "ebook": grad("cover", "#2fa58a", "#1b7562") + grad("pages", "#ffffff", "#e4e8ee"),
    "vector": grad("curve", "#ff8a3d", "#e2367a", 1, 0),
    "design": grad("layA", "#5ec8ff", "#2f8fe0") + grad("layB", "#a78bfa", "#7350d8")
              + grad("layC", "#ff8fb8", "#e04a8a"),
    "model3d": grad("cubeT", "#ffb27a", "#ff8a45") + grad("cubeL", "#f0782c", "#d05a14")
               + grad("cubeR", "#c44c10", "#9a3a0a"),
}


def terminal(fill_id, prompt_color, bar_color="#ffffff"):
    return sheet(
        '<g filter="url(#lift)">'
        f'<rect x="54" y="86" width="148" height="122" rx="16" fill="url(#{fill_id})"/></g>'
        f'<path d="M70 102 h0 M86 102 h0 M102 102 h0" stroke="{bar_color}" stroke-opacity="0.45" '
        'stroke-width="9" stroke-linecap="round"/>'
        f'<path d="M76 132 L104 154 L76 176" fill="none" stroke="{prompt_color}" stroke-width="15" '
        'stroke-linecap="round" stroke-linejoin="round"/>'
        f'<path d="M120 182 H170" stroke="{prompt_color}" stroke-width="15" stroke-linecap="round"/>')


def cube_faces(cx, top, size, t, l, r, extra=""):
    """Isometric cube; top vertex at (cx, top), edge projected width `size`."""
    h = size * 0.5
    v = size * 1.0
    T = f"M{cx} {top} L{cx + size} {top + h} L{cx} {top + 2 * h} L{cx - size} {top + h} Z"
    L = f"M{cx - size} {top + h} L{cx} {top + 2 * h} V{top + 2 * h + v} L{cx - size} {top + h + v} Z"
    R = f"M{cx + size} {top + h} L{cx} {top + 2 * h} V{top + 2 * h + v} L{cx + size} {top + h + v} Z"
    return (f'<path d="{T}" fill="{t}"/><path d="{L}" fill="{l}"/><path d="{R}" fill="{r}"/>' + extra)


def gem():
    # A faceted gem drawn from scratch: crown, girdle and pavilion facets.
    return sheet(
        '<g filter="url(#lift)">'
        '<path d="M86 96 H170 L200 132 L128 210 L56 132 Z" fill="url(#gemB)"/></g>'
        '<path d="M86 96 H170 L200 132 H56 Z" fill="url(#gemA)"/>'
        '<path d="M108 96 L128 132 L148 96" fill="#ff8a8e"/>'
        '<path d="M56 132 L128 210 L100 132 Z" fill="#b5121c"/>'
        '<path d="M200 132 L128 210 L156 132 Z" fill="#e8343c"/>'
        '<path d="M86 96 H170 L200 132 L128 210 L56 132 Z M56 132 H200 M86 96 L100 132 L128 96 '
        'L156 132 L170 96 M100 132 L128 210 L156 132" fill="none" stroke="#7a0a12" '
        'stroke-opacity="0.45" stroke-width="3" stroke-linejoin="round"/>')


NEW_FILES = {
    "python": big_badge("url(#py)", "PY", ink="#ffd43b"),
    "rust": big_badge("url(#rs)", "RS", ink="#f4823f"),
    "java": big_badge("url(#java)", "JAVA"),
    "jar": sheet(
        # Glass jar with an orange screw lid and a label band.
        '<g filter="url(#lift)">'
        '<path d="M82 104 Q70 112 70 128 V194 Q70 212 88 212 H168 Q186 212 186 194 V128 '
        'Q186 112 174 104 Z" fill="url(#glass)"/></g>'
        '<path d="M82 104 Q70 112 70 128 V194 Q70 212 88 212 H168 Q186 212 186 194 V128 '
        'Q186 112 174 104 Z" fill="none" stroke="#7f95a8" stroke-width="3"/>'
        '<rect x="78" y="76" width="100" height="32" rx="8" fill="url(#lidm)"/>'
        '<path d="M92 80 V104 M106 80 V104 M120 80 V104 M134 80 V104 M148 80 V104 M162 80 V104" '
        'stroke="#000" stroke-opacity="0.15" stroke-width="4"/>'
        '<rect x="70" y="138" width="116" height="48" fill="url(#lidm)"/>'
        + label("JAR", 128, 162, 28, 7.5, "#fff")
        + '<path d="M84 124 V130 M84 194 V200" stroke="#fff" stroke-width="7" stroke-linecap="round" '
        'stroke-opacity="0.8"/>'),
    "javascript": big_badge("url(#js)", "JS", ink="#2a2a2a"),
    "typescript": big_badge("url(#ts)", "TS"),
    "react": big_badge("url(#jsx)", "JSX", ink="#61dafb"),
    "c": big_badge("url(#c)", "C"),
    "cpp": big_badge("url(#cpp)", "C++"),
    "csharp": big_badge("url(#cs)", "C#"),
    "go": big_badge("url(#go)", "GO"),
    "lua": big_badge("url(#lua)", "LUA"),
    "shell": terminal("term", "#5be37a"),
    "powershell": terminal("pwsh", "#ffffff"),
    "html": big_badge("url(#html)", "HTML"),
    "css": big_badge("url(#css)", "CSS"),
    "json": big_badge("url(#json)", "{ }", ink="#ffc93c", cap=64, stroke=14),
    "yaml": big_badge("url(#yaml)", "YAML"),
    "toml": big_badge("url(#toml)", "TOML"),
    "xml": big_badge("url(#xml)", "XML"),
    "markdown": sheet(
        lines((44, 68), "#c6cedb", width=96, short=70)
        + '<rect x="46" y="98" width="164" height="116" rx="18" fill="url(#md)"/>'
        '<path d="M70 182 V130 L96 158 L122 130 V182" fill="none" stroke="#fff" stroke-width="15" '
        'stroke-linecap="round" stroke-linejoin="round"/>'
        '<path d="M162 128 V178 M144 162 L162 182 L180 162" fill="none" stroke="#fff" '
        'stroke-width="15" stroke-linecap="round" stroke-linejoin="round"/>'),
    "php": big_badge("url(#php)", "PHP"),
    "ruby": gem(),
    "swift": big_badge("url(#swift)", "SWIFT"),
    "kotlin": big_badge("url(#kt)", "KT"),
    "sql": big_badge("url(#sql)", "SQL"),
    "zig": big_badge("url(#zig)", "ZIG"),
    "config": sheet(
        # Three slider tracks with knobs.
        '<g stroke-linecap="round"><path d="M72 104 H184 M72 150 H184 M72 196 H184" '
        'stroke="#c6cedb" stroke-width="14"/>'
        '<path d="M72 104 H146 M72 150 H98 M72 196 H162" stroke="url(#cfg)" stroke-width="14"/></g>'
        '<g filter="url(#lift)" fill="#fff" stroke="#1f8478" stroke-width="8">'
        '<circle cx="146" cy="104" r="17"/><circle cx="98" cy="150" r="17"/>'
        '<circle cx="162" cy="196" r="17"/></g>'),
    "log": sheet(
        ''.join(f'<circle cx="70" cy="{y + 6}" r="8" fill="{c}"/>'
                f'<rect x="86" y="{y}" width="{w}" height="12" rx="6" fill="#8a93a3"/>'
                for y, c, w in ((80, "#3fb27f", 104), (106, "#3fb27f", 84), (132, "#f0b429", 100),
                                (158, "#3fb27f", 72), (184, "#e5484d", 96), (210, "#3fb27f", 60)))),
    "lockfile": sheet(
        '<path d="M98 132 V112 Q98 82 128 82 Q158 82 158 112 V132" fill="none" stroke="url(#shackle)" '
        'stroke-width="16"/>'
        '<path d="M98 132 V112 Q98 82 128 82 Q158 82 158 112 V132" fill="none" stroke="#6f7784" '
        'stroke-width="16" stroke-opacity="0.25"/>'
        '<g filter="url(#lift)"><rect x="74" y="126" width="108" height="86" rx="16" '
        'fill="url(#lockbody)"/></g>'
        '<circle cx="128" cy="160" r="11" fill="#5a3c08"/>'
        '<rect x="123" y="164" width="10" height="26" rx="5" fill="#5a3c08"/>'),
    "package": sheet(
        # Isometric parcel with packing tape.
        '<g filter="url(#lift)">'
        + cube_faces(128, 74, 70, "url(#boxtop)", "url(#boxl)", "url(#boxr)") + '</g>'
        '<path d="M93 91.5 L163 126.5 V196.5" fill="none" stroke="#f3dcb5" stroke-width="16" '
        'stroke-opacity="0.9" stroke-linejoin="round"/>'
        '<path d="M58 109 L128 144 L198 109 M128 144 V214" fill="none" stroke="#7a4c1e" '
        'stroke-opacity="0.35" stroke-width="3"/>'),
    "appimage": sheet(
        '<g filter="url(#lift)"><rect x="62" y="84" width="132" height="132" rx="34" '
        'fill="url(#app)"/></g>'
        '<g fill="#fff"><rect x="88" y="110" width="34" height="34" rx="9"/>'
        '<rect x="134" y="110" width="34" height="34" rx="9"/>'
        '<rect x="88" y="156" width="34" height="34" rx="9"/>'
        '<rect x="134" y="156" width="34" height="34" rx="9" fill-opacity="0.55"/></g>'),
    "android": big_badge("url(#apk)", "APK", ink="#0f3d22"),
    "torrent": sheet(
        # Horseshoe magnet (magnet links) pointing down.
        '<g filter="url(#lift)">'
        '<path d="M80 172 V136 A48 48 0 0 1 176 136 V172" fill="none" stroke="url(#mag)" '
        'stroke-width="34"/></g>'
        '<rect x="63" y="168" width="34" height="34" rx="4" fill="url(#tip)"/>'
        '<rect x="159" y="168" width="34" height="34" rx="4" fill="url(#tip)"/>'
        '<path d="M63 198 h34 M159 198 h34" stroke="#8a919c" stroke-width="3"/>'
        '<path d="M104 100 Q128 88 152 100" fill="none" stroke="#fff" stroke-opacity="0.45" '
        'stroke-width="6" stroke-linecap="round"/>'),
    "database": sheet(
        '<g filter="url(#lift)">'
        '<path d="M70 92 V192 A58 18 0 0 0 186 192 V92 Z" fill="url(#db)"/></g>'
        '<path d="M70 126 A58 18 0 0 0 186 126 M70 159 A58 18 0 0 0 186 159" fill="none" '
        'stroke="#fff" stroke-opacity="0.75" stroke-width="6"/>'
        '<ellipse cx="128" cy="92" rx="58" ry="18" fill="url(#dbtop)"/>'),
    "certificate": sheet(
        lines((50, 74, 98), "#c6cedb", width=124, short=96)
        + '<path d="M112 176 L98 230 L114 220 L124 236 L134 186 Z" fill="url(#ribbon)"/>'
        '<path d="M144 176 L158 230 L142 220 L132 236 L122 186 Z" fill="url(#ribbon)"/>'
        f'<g filter="url(#lift)"><path fill="url(#seal)" d="{gear_path(128, 156, 14, 44, 37, 0.62)}"/></g>'
        '<circle cx="128" cy="156" r="27" fill="none" stroke="#fff" stroke-opacity="0.85" '
        'stroke-width="5"/>'
        '<path d="M115 156 L124 165 L142 146" fill="none" stroke="#fff" stroke-width="8" '
        'stroke-linecap="round" stroke-linejoin="round"/>'),
    "subtitle": sheet(
        '<g filter="url(#lift)"><rect x="54" y="88" width="148" height="120" rx="16" '
        'fill="url(#screen)"/></g>'
        '<rect x="70" y="160" width="116" height="14" rx="7" fill="#fff"/>'
        '<rect x="90" y="182" width="76" height="14" rx="7" fill="#ffd23f"/>'
        '<path d="M70 108 h20 M70 126 h12" stroke="#fff" stroke-opacity="0.25" stroke-width="8" '
        'stroke-linecap="round"/>'),
    "ebook": sheet(
        # Open book.
        '<g filter="url(#lift)">'
        '<path d="M58 104 Q92 92 128 108 Q164 92 198 104 V200 Q164 188 128 204 Q92 188 58 200 Z" '
        'fill="url(#cover)"/></g>'
        '<path d="M66 100 Q96 88 124 102 V194 Q96 182 66 192 Z" fill="url(#pages)"/>'
        '<path d="M190 100 Q160 88 132 102 V194 Q160 182 190 192 Z" fill="url(#pages)"/>'
        '<path d="M78 116 Q96 110 112 118 M78 134 Q96 128 112 136 M78 152 Q96 146 112 154 '
        'M144 118 Q160 110 178 116 M144 136 Q160 128 178 134 M144 154 Q160 146 178 152" '
        'fill="none" stroke="#9aa3b2" stroke-width="5" stroke-linecap="round"/>'),
    "vector": sheet(
        # Bezier curve with anchor points and a handle.
        '<path d="M66 196 C82 110 174 190 190 104" fill="none" stroke="url(#curve)" '
        'stroke-width="15" stroke-linecap="round"/>'
        '<path d="M128 150 L92 112 M128 150 L164 188" stroke="#6b7280" stroke-width="4"/>'
        '<circle cx="92" cy="112" r="9" fill="#fff" stroke="#6b7280" stroke-width="4"/>'
        '<circle cx="164" cy="188" r="9" fill="#fff" stroke="#6b7280" stroke-width="4"/>'
        '<g fill="#fff" stroke="#2f3542" stroke-width="5">'
        '<rect x="54" y="184" width="24" height="24" rx="3"/>'
        '<rect x="116" y="138" width="24" height="24" rx="3" fill="#2f3542"/>'
        '<rect x="178" y="92" width="24" height="24" rx="3"/></g>'),
    "design": sheet(
        # Stacked layers.
        '<g filter="url(#lift)">'
        '<path d="M128 156 L196 188 L128 220 L60 188 Z" fill="url(#layC)"/>'
        '<path d="M128 126 L196 158 L128 190 L60 158 Z" fill="url(#layB)"/>'
        '<path d="M128 96 L196 128 L128 160 L60 128 Z" fill="url(#layA)"/></g>'),
    "model3d": sheet(
        '<g filter="url(#lift)">'
        + cube_faces(128, 78, 64, "url(#cubeT)", "url(#cubeL)", "url(#cubeR)") + '</g>'
        '<path d="M64 110 L128 142 L192 110 M128 142 V206" fill="none" stroke="#fff" '
        'stroke-opacity="0.7" stroke-width="4"/>'
        '<g fill="#fff"><circle cx="128" cy="78" r="6"/><circle cx="64" cy="110" r="6"/>'
        '<circle cx="192" cy="110" r="6"/><circle cx="128" cy="142" r="6"/>'
        '<circle cx="64" cy="174" r="6"/><circle cx="192" cy="174" r="6"/>'
        '<circle cx="128" cy="206" r="6"/></g>'),
}

FILE_DEFS.update(NEW_FILE_DEFS)
FILES.update(NEW_FILES)

# --------------------------------------------------------------------------
# System icons.
# --------------------------------------------------------------------------

BIN = 'M46 72 L66 222 Q68 240 86 240 H170 Q188 240 190 222 L210 72 Z'


def recycle(cx, cy, r, color, width):
    out = []
    for i in range(3):
        start = -90 + 120 * i + 16
        end = start + 72

        def p(rad, deg):
            a = math.radians(deg)
            return f"{cx + rad * math.cos(a):.1f} {cy + rad * math.sin(a):.1f}"
        out.append(f'<path d="M{p(r, start)} A{r} {r} 0 0 1 {p(r, end)}" fill="none" '
                   f'stroke="{color}" stroke-width="{width}" stroke-linecap="round"/>')
        hw = width * 1.25
        out.append(f'<path d="M{p(r + hw, end)} L{p(r, end + 26)} L{p(r - hw, end)} Z" '
                   f'fill="{color}" stroke="{color}" stroke-width="4" stroke-linejoin="round"/>')
    return "".join(out)


def paper_ball(cx, cy, r, seed):
    rng = random.Random(seed)
    n = 11
    pts = []
    for i in range(n):
        a = 2 * math.pi * i / n + rng.uniform(-0.12, 0.12)
        rr = r * rng.uniform(0.82, 1.08)
        pts.append((cx + rr * math.cos(a), cy + rr * math.sin(a)))
    poly = "M" + " L".join(f"{x:.1f} {y:.1f}" for x, y in pts) + " Z"
    creases = ""
    for k in range(3):
        a = rng.uniform(0, 2 * math.pi)
        b = a + rng.uniform(2.0, 3.0)
        creases += (f'M{cx + r * 0.75 * math.cos(a):.1f} {cy + r * 0.75 * math.sin(a):.1f} '
                    f'L{cx + rng.uniform(-r, r) * 0.25:.1f} {cy + rng.uniform(-r, r) * 0.25:.1f} '
                    f'L{cx + r * 0.7 * math.cos(b):.1f} {cy + r * 0.7 * math.sin(b):.1f} ')
    return (f'<path d="{poly}" fill="url(#crumple)" stroke="#a9a293" stroke-width="3" '
            'stroke-linejoin="round"/>'
            f'<path d="{creases}" fill="none" stroke="#b9b2a2" stroke-width="3" '
            'stroke-linejoin="round" stroke-linecap="round"/>')


TRASH_DEFS = (
    '<linearGradient id="glass" x1="0" y1="0" x2="1" y2="0">'
    '<stop offset="0" stop-color="#b7cce3"/><stop offset="0.35" stop-color="#eef4fb"/>'
    '<stop offset="0.7" stop-color="#dbe7f4"/><stop offset="1" stop-color="#a9c0da"/>'
    '</linearGradient>\n'
    '<linearGradient id="glassfront" x1="0" y1="0" x2="1" y2="0">'
    '<stop offset="0" stop-color="#cfe0f2" stop-opacity="0.6"/>'
    '<stop offset="0.35" stop-color="#ffffff" stop-opacity="0.3"/>'
    '<stop offset="0.7" stop-color="#e3edf8" stop-opacity="0.25"/>'
    '<stop offset="1" stop-color="#b6cbe2" stop-opacity="0.6"/></linearGradient>\n'
    + grad("hole", "#3f4d61", "#7a8ca5")
    + grad("rim", "#f6f9fc", "#b9cbe0")
    + grad("crumple", "#ffffff", "#e4dfd3")
    + f'<clipPath id="binclip"><path d="{BIN}"/></clipPath>\n')


def trash(full):
    body = []
    if full:
        # Paper behind the translucent glass.
        body.append(f'<path filter="url(#drop)" d="{BIN}" fill="url(#glass)"/>')
        body.append('<g clip-path="url(#binclip)">'
                    + paper_ball(92, 214, 34, 1) + paper_ball(160, 206, 36, 2)
                    + paper_ball(124, 158, 36, 3) + paper_ball(82, 128, 30, 4)
                    + paper_ball(172, 132, 32, 5) + paper_ball(130, 96, 30, 6) + '</g>')
        body.append(f'<path d="{BIN}" fill="url(#glassfront)"/>')
    else:
        body.append(f'<path filter="url(#drop)" d="{BIN}" fill="url(#glass)"/>')
    body.append(f'<path d="{BIN}" fill="none" stroke="#6f8fb3" stroke-width="4" '
                'stroke-linejoin="round"/>')
    # Rim: back opening, then (if full) papers poking out, then the front lip.
    body.append('<ellipse cx="128" cy="68" rx="88" ry="22" fill="url(#rim)" '
                'stroke="#6f8fb3" stroke-width="4"/>')
    body.append('<ellipse cx="128" cy="66" rx="72" ry="13" fill="url(#hole)"/>')
    if full:
        body.append('<g filter="url(#lift)">' + paper_ball(96, 52, 30, 7)
                    + paper_ball(160, 50, 30, 8) + paper_ball(128, 34, 30, 9) + '</g>')
        body.append('<path d="M40 68 A88 22 0 0 0 216 68 L200 68 A72 13 0 0 1 56 68 Z" '
                    'fill="url(#rim)" stroke="#6f8fb3" stroke-width="4" stroke-linejoin="round"/>')
    body.append(recycle(128, 162, 36, "#2f7fd8", 13))
    return "\n".join(body)


def drive_body(extra=""):
    return (
        '<g filter="url(#drop)">'
        '<rect x="20" y="78" width="216" height="110" rx="24" fill="url(#case)"/></g>'
        '<path d="M20 146 H236 V164 Q236 188 212 188 H44 Q20 188 20 164 Z" fill="url(#front)"/>'
        '<rect x="21" y="79" width="214" height="108" rx="23" fill="none" stroke="#000" '
        'stroke-opacity="0.18" stroke-width="2"/>'
        '<path d="M44 81 H212" stroke="#fff" stroke-opacity="0.9" stroke-width="3" stroke-linecap="round"/>'
        '<rect x="48" y="98" width="56" height="34" rx="6" fill="#3b4150"/>'
        '<rect x="116" y="98" width="56" height="34" rx="6" fill="#3b4150"/>'
        '<rect x="184" y="104" width="26" height="22" rx="4" fill="#3b4150"/>'
        '<circle cx="210" cy="167" r="7" fill="#46d37f"/>'
        + "".join(f'<rect x="{x}" y="161" width="6" height="12" rx="3" fill="#5d6574" fill-opacity="0.6"/>'
                  for x in range(44, 120, 14))
        + extra)


DRIVE_DEFS = (grad("case", "#f2f4f7", "#c6ccd5") + grad("front", "#b3bac5", "#8a929f")
              + grad("gold", "#ffd866", "#e59a12") + grad("shackle", "#eef1f5", "#9aa2ae"))

PADLOCK = ('<g filter="url(#lift)">'
           '<path d="M164 168 V146 A26 26 0 0 1 216 146 V168" fill="none" stroke="url(#shackle)" '
           'stroke-width="14"/>'
           '<path d="M164 168 V146 A26 26 0 0 1 216 146 V168" fill="none" stroke="#6b7380" '
           'stroke-opacity="0.5" stroke-width="2"/>'
           '<rect x="146" y="162" width="88" height="74" rx="14" fill="url(#gold)"/>'
           '<rect x="147" y="163" width="86" height="72" rx="13" fill="none" stroke="#a86a00" '
           'stroke-opacity="0.45" stroke-width="2"/>'
           '<circle cx="190" cy="192" r="9" fill="#6b4300"/>'
           '<rect x="186" y="194" width="8" height="22" rx="4" fill="#6b4300"/></g>')


def clock(cx, cy, r, rim_id):
    return ('<g filter="url(#lift)">'
            f'<circle cx="{cx}" cy="{cy}" r="{r}" fill="url(#{rim_id})"/>'
            f'<circle cx="{cx}" cy="{cy}" r="{r - 12}" fill="#fff"/></g>'
            f'<path d="M{cx} {cy - r * 0.55:.1f} V{cy} L{cx + r * 0.4:.1f} {cy + r * 0.24:.1f}" '
            'fill="none" stroke="#2f3542" stroke-width="10" stroke-linecap="round" '
            'stroke-linejoin="round"/>'
            f'<circle cx="{cx}" cy="{cy}" r="6" fill="#2f3542"/>')


# Small folder (same silhouette as folders/build.py, scaled to 256).
MINI_BACK = ("M16 51 C16 41 24 33 34 33 L88.5 33 C94.5 33 100 35.5 104 40 L114 51 "
             "C116.5 53.75 120 55.25 123.75 55.25 L222 55.25 C232 55.25 240 63.25 240 73.25 "
             "L240 205 C240 215 232 223 222 223 L34 223 C24 223 16 215 16 205 Z")
MINI_FRONT = ("M16 84 C16 75.25 23 68.25 31.75 68.25 L224.25 68.25 C233 68.25 240 75.25 240 84 "
              "L240 205 C240 215 232 223 222 223 L34 223 C24 223 16 215 16 205 Z")

SYSTEM_DEFS = {
    "trash_empty": TRASH_DEFS,
    "trash_full": TRASH_DEFS,
    "drive": DRIVE_DEFS,
    "drive_locked": DRIVE_DEFS,
    "drive_removable": grad("stick", "#5aa0f2", "#2a5cac") + grad("plug", "#f4f6f9", "#a3abb7"),
    "network": ('<radialGradient id="globe" cx="0.38" cy="0.32" r="0.75">'
                '<stop offset="0" stop-color="#7fd0ff"/><stop offset="0.6" stop-color="#3a95e6"/>'
                '<stop offset="1" stop-color="#2264b8"/></radialGradient>\n'
                '<clipPath id="ball"><circle cx="128" cy="128" r="104"/></clipPath>\n'),
    "recent_files": grad("rimc", "#b794f4", "#7750c4"),
    "recent_places": (grad("rimc", "#b794f4", "#7750c4") + grad("fback", "#79adf6", "#2a5cac")
                      + '<linearGradient id="ffront" x1="0" y1="0" x2="0" y2="1">'
                        '<stop offset="0" stop-color="#79adf6"/><stop offset="0.12" stop-color="#4f90ec"/>'
                        '<stop offset="1" stop-color="#3470cc"/></linearGradient>\n'),
}


def small_sheet(x, y, s, angle):
    return (f'<g transform="translate({x} {y}) rotate({angle}) scale({s}) translate(-128 -128)" '
            'filter="url(#drop)">'
            f'<path fill="url(#paper)" d="{SHEET}"/>'
            f'<path fill="none" stroke="#000" stroke-opacity="0.15" stroke-width="3" d="{SHEET}"/>'
            f'<path fill="url(#fold)" d="{FOLD}"/>'
            + lines((92, 120, 148), "#c6cedb", h=14) + '</g>')


SYSTEM = {
    "trash_empty": trash(False),
    "trash_full": trash(True),
    "drive": drive_body(),
    "drive_locked": drive_body(PADLOCK),
    "drive_removable": (
        '<g filter="url(#drop)">'
        '<rect x="168" y="100" width="72" height="56" rx="6" fill="url(#plug)"/>'
        '<rect x="12" y="84" width="170" height="88" rx="26" fill="url(#stick)"/></g>'
        '<rect x="169" y="101" width="70" height="54" rx="5" fill="none" stroke="#000" '
        'stroke-opacity="0.2" stroke-width="2"/>'
        '<rect x="196" y="114" width="16" height="11" rx="2" fill="#4b5363"/>'
        '<rect x="196" y="131" width="16" height="11" rx="2" fill="#4b5363"/>'
        '<path d="M38 87 H156" stroke="#fff" stroke-opacity="0.55" stroke-width="3" stroke-linecap="round"/>'
        '<circle cx="42" cy="128" r="10" fill="#1d4486"/>'
        '<rect x="72" y="112" width="78" height="32" rx="8" fill="#fff" fill-opacity="0.9"/>'
        '<rect x="82" y="124" width="58" height="8" rx="4" fill="#3470cc" fill-opacity="0.55"/>'),
    "network": (
        '<g filter="url(#drop)"><circle cx="128" cy="128" r="104" fill="url(#globe)"/></g>'
        '<g clip-path="url(#ball)" fill="none" stroke="#fff" stroke-opacity="0.85" stroke-width="9">'
        '<ellipse cx="128" cy="128" rx="46" ry="104"/><path d="M128 24 V232 M24 128 H232"/>'
        '<path d="M40 76 Q128 98 216 76 M40 180 Q128 158 216 180"/></g>'
        '<circle cx="128" cy="128" r="103" fill="none" stroke="#1b4f94" stroke-opacity="0.5" stroke-width="2"/>'),
    "recent_files": (
        small_sheet(98, 108, 0.74, -10) + small_sheet(132, 112, 0.74, 6)
        + clock(176, 182, 62, "rimc")),
    "recent_places": (
        f'<g filter="url(#drop)"><path fill="url(#fback)" d="{MINI_BACK}"/></g>'
        f'<path fill="url(#ffront)" d="{MINI_FRONT}"/>'
        + clock(176, 182, 62, "rimc")),
}


def render(svg, png, size):
    subprocess.run(["rsvg-convert", "-w", str(size), "-h", str(size), str(svg),
                    "-o", str(png)], check=True)


def main():
    out = HERE / "glyphs"
    out.mkdir(exist_ok=True)
    for name, body in GLYPHS.items():
        svg = out / f"{name}.svg"
        svg.write_text(glyph(body))
        render(svg, out / f"{name}.png", 72)

    for folder, table, defs in (("files", FILES, FILE_DEFS), ("system", SYSTEM, SYSTEM_DEFS)):
        out = HERE / folder
        out.mkdir(exist_ok=True)
        for name, body in table.items():
            svg = out / f"{name}.svg"
            svg.write_text(doc(defs.get(name, ""), body))
            for size in (48, 256):
                render(svg, out / f"{name}_{size}.png", size)


if __name__ == "__main__":
    main()
