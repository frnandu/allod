#!/usr/bin/env python3
# Generates the banner() function of deploy/install.sh: "allod" in Allod Geometric
# (landing/fonts) as a 90s demo-scene title, plus a PNG preview. Needs Pillow.
#   python3 scripts/install-banner.py landing/fonts/AllodGeometric-Regular.woff2 7 banner.sh preview.png 16
# then replace banner() in deploy/install.sh with banner.sh.
import sys, random
from PIL import Image, ImageDraw, ImageFont

FONT = sys.argv[1]
ROWS = int(sys.argv[2])          # text rows for the wordmark
OUT_SH = sys.argv[3]             # where to write the sh function
OUT_PNG = sys.argv[4]            # preview

# Palette: name -> (rgb, xterm-256)
P = {
 # letters: teal only, light to deep
 'c1': ((204, 251, 241), 158), 'c2': ((94, 234, 212), 86), 'c3': ((45, 212, 191), 43), 'c4': ((20, 184, 166), 37),
 's1': ((204, 251, 241), 158),
 # drop shadow, darker teals
 'sh': ((0, 92, 88), 23), 'sh2': ((0, 52, 50), 23),
 # copper bars
 't0': ((0, 76, 73), 23), 't1': ((0, 123, 118), 30), 't2': ((45, 212, 191), 43), 't3': ((153, 246, 228), 122),
 'o0': ((140, 70, 0), 94), 'o1': ((226, 116, 0), 166), 'o2': ((255, 156, 10), 214), 'o3': ((255, 214, 140), 223),
 # stars and text
 'st': ((45, 212, 191), 43), 'sd': ((0, 123, 118), 30), 'sc': ((247, 246, 240), 255),
 # logo (landing/favicon.svg)
 'L0': ((0, 159, 150), 37), 'L1': ((0, 123, 118), 30), 'L2': ((0, 76, 73), 23),
 'Lc': ((247, 246, 240), 255), 'Ls': ((255, 156, 10), 214),
}

# --- wordmark bitmap --------------------------------------------------------------
H = ROWS * 2
size = 10
while True:
    f = ImageFont.truetype(FONT, size); l, t, r, b = f.getbbox('allod')
    if b - t >= H: break
    size += 1
f = ImageFont.truetype(FONT, size)
l, t, r, b = f.getbbox('allod')
o0 = f.getbbox('all')[2] - l; o1 = f.getbbox('allo')[2] - l    # columns of the "o"
W = r - l
img = Image.new('L', (W, H), 0)
ImageDraw.Draw(img).text((-l, -t + (H - (b - t))), 'allod', font=f, fill=255)
px = img.load()
L = [[px[x, y] > 110 for x in range(W)] for y in range(H)]

PAD = 3
LOGO = int(sys.argv[5]) if len(sys.argv) > 5 else H      # logo size in pixels
GAP = 4
LX = PAD + LOGO + GAP                                       # wordmark's left edge
GW = LX + W + PAD + 2
grid_h = max(H, LOGO) + 2
grid = [[None] * GW for _ in range(grid_h)]

def logo_pixels(n):
    # landing/favicon.svg at n x n: each shape is drawn large, reduced by area and
    # thresholded, so edges stay crisp; the square is two teals (lighter towards the top
    # right, as in the icon's radial gradient).
    from PIL import ImageDraw as D
    S = 1024
    def mask(draw):
        m = Image.new('L', (S, S), 0); draw(D.Draw(m)); return m.resize((n, n), Image.BOX).load()
    sq = mask(lambda d: d.rounded_rectangle([0, 0, S - 1, S - 1], radius=175, fill=255))
    sun = mask(lambda d: d.ellipse([512 - 91, 237 - 91, 512 + 91, 237 + 91], fill=255))
    a = mask(lambda d: (d.polygon([(462, 348), (562, 348), (846, 785), (706, 785), (512, 486), (318, 785), (178, 785)], fill=255),
                        d.polygon([(450, 645), (574, 645), (581, 785), (443, 785)], fill=255)))
    out = [[None] * n for _ in range(n)]
    for yy in range(n):
        for xx in range(n):
            if sq[xx, yy] < 128: continue
            cx, cy = (xx + .5) / n, (yy + .5) / n
            r = ((cx - .65) ** 2 + (cy - .12) ** 2) ** .5 / 1.05
            out[yy][xx] = 'L0' if r < .45 else 'L1' if r < .85 else 'L2'
            if a[xx, yy] > 110: out[yy][xx] = 'Lc'
    # The sun keeps a teal row between it and the A, as in the icon.
    a_top = min(yy for yy in range(n) for xx in range(n) if out[yy][xx] == 'Lc')
    for yy in range(a_top - 1):
        for xx in range(n):
            if sun[xx, yy] > 140: out[yy][xx] = 'Ls'
    return out

LY = (max(H, LOGO) - LOGO) // 2
for yy, row in enumerate(logo_pixels(LOGO)):
    for xx, c in enumerate(row):
        if c: grid[LY + yy][PAD + xx] = c
WY = (max(H, LOGO) - H) // 2
def setp(x, y, c):
    if 0 <= x < GW and 0 <= y < grid_h: grid[y][x] = c
# shadow first (offset 2,1 far, 1,1 near), then letters
for y in range(H):
    for x in range(W):
        if L[y][x]:
            setp(x + LX + 2, y + WY + 2, 'sh2'); setp(x + LX + 1, y + WY + 1, 'sh')
for y in range(H):
    frac = y / max(H - 1, 1)
    for x in range(W):
        if not L[y][x]: continue
        c = 'c1' if frac < .18 else 'c2' if frac < .5 else 'c3' if frac < .8 else 'c4'
        setp(x + LX, y + WY, c)

# --- copper bars (2 text rows = 4 pixel rows) ---------------------------------------
def bar(cols):
    rows = [[None] * GW for _ in range(4)]
    for i, c in enumerate(cols):
        inset = 1 if i in (0, 3) else 0
        for x in range(inset, GW - inset): rows[i][x] = c
    return rows
top_bar = bar(['t0', 't2', 't3', 't1'])
bot_bar = bar(['o0', 'o2', 'o3', 'o1'])

def cells(pixrows):
    """pixel rows (even count) -> list of lines of (char, fg, bg)."""
    out = []
    for y in range(0, len(pixrows), 2):
        line = []
        for x in range(GW):
            a, c = pixrows[y][x], pixrows[y + 1][x] if y + 1 < len(pixrows) else None
            if a is None and c is None: line.append((' ', None, None))
            elif a == c: line.append(('█', a, None))
            elif c is None: line.append(('▀', a, None))
            elif a is None: line.append(('▄', c, None))
            else: line.append(('▀', a, c))
        out.append(line)
    return out

# starfield lines (text only)
random.seed(1997)
def stars(n, chars='·.·*+·.'):
    line = [(' ', None, None)] * GW
    for _ in range(n):
        x = random.randrange(GW)
        ch = random.choice(chars)
        line[x] = (ch, random.choice(['st', 'sd', 'sd', 'sc']), None)
    return line

lines = []
lines.append(stars(9))
lines += cells(top_bar)
lines.append(stars(6))
lines += cells(grid if len(grid) % 2 == 0 else grid + [[None] * GW])
lines.append(stars(6))
lines += cells(bot_bar)
lines.append(stars(9))

def text_line(segs):
    line = []
    for txt, col in segs:
        for ch in txt: line.append((ch, col, None))
    return line
def center(segs):
    n = sum(len(t) for t, _ in segs); pad = max((GW - n) // 2, 0)
    return text_line([(' ' * pad, None)] + segs)
lines.append(center([('-=[ ', 'sd'), ('self-custodial lightning', 'sc'), (' ]=-', 'sd')]))
lines.append(center([('nostr wallet connect', 'st'), (' · ', 'sd'), ('bolt12', 'st'), (' · ', 'sd'), ('your node, your keys', 'st')]))
lines.append(text_line([]))
lines.append(center([('greetz: ', 'o2'), ('ldk · nostr · bitcoin core · all the plebs', 'sd')]))

# --- encode for sh ----------------------------------------------------------------
combos = {}
marks = iter('ABCDEFGHIJKLMNOPQRSTUVWXYabcdefghijklnopqrstuvwxyz')
def mark(fg, bg):
    k = (fg, bg)
    if k not in combos: combos[k] = next(marks)
    return '{' + combos[k] + '}'
enc = []
for line in lines:
    s, cur = '', None
    for ch, fg, bg in line:
        k = (fg, bg) if fg else None
        if k != cur:
            s += mark(*k) if k else '{Z}'
            cur = k
        s += ch
    s = s.rstrip(' ')
    while s.endswith('{Z}'): s = s[:-3].rstrip(' ')
    enc.append(s + '{Z}')
for s in enc:
    assert '|' not in s and '\\' not in s and "'" not in s and '/' not in s

def esc(mode, fg, bg):
    if mode == 'tc':
        e = '38;2;%d;%d;%d' % P[fg][0]
        if bg: e += ';48;2;%d;%d;%d' % P[bg][0]
    else:
        e = '38;5;%d' % P[fg][1]
        if bg: e += ';48;5;%d' % P[bg][1]
    return '~[0;' + e + 'm'
def sedprog(mode):
    parts = ['s/{Z}/~[0m/g'] + ['s/{%s}/%s/g' % (m, esc(mode, fg, bg)) for (fg, bg), m in combos.items()]
    return ';'.join(parts)
strip = 's/{[A-Za-z]}//g'
for s_ in enc: assert '~' not in s_
# Every mark must be a {X} token, never a bare letter the text could contain.
import re as _re
for s_ in enc: assert not _re.search(r'\{[A-Za-z]\}', _re.sub(r'\{[A-Za-z]\}', '', s_)) and '{' not in _re.sub(r'\{[A-Za-z]\}', '', s_)

sh = r"""# The wordmark in Allod Geometric (the landing page's font), as a 90s demo-scene title:
# the logo, then teal letters with a dark teal drop shadow, copper bars in
# Allod's teal and orange, a starfield and greetz. Made by scripts/install-banner.py; the {X}
# tokens in the art are colour marks that sed swaps for escape codes (24-bit or 256 colours,
# ~ being ESC), or drops when NO_COLOR is set or stderr is not a terminal. Plain text without
# UTF-8.
banner() {
  case "${LC_ALL:-${LC_CTYPE:-${LANG:-}}}" in
    *[Uu][Tt][Ff]-8* | *[Uu][Tt][Ff]8*) ;;
    *) printf '\n  allod - self-custodial Lightning on your own machine\n\n' >&2; return 0 ;;
  esac
  _sed='STRIP'
  if [ -t 2 ] && [ -z "${NO_COLOR:-}" ] && [ "${TERM:-dumb}" != dumb ]; then
    case "${COLORTERM:-}" in
      truecolor | 24bit) _sed='TC' ;;
      *) _sed='C256' ;;
    esac
    _sed=$(printf '%s' "$_sed" | tr '~' '\033')
  fi
  printf '\n' >&2
  sed -e "$_sed" -e 's/^/  /' >&2 <<'ART'
ARTBODY
ART
  printf '\n' >&2
}
""".replace('STRIP', strip).replace('C256', sedprog('256')).replace('TC', sedprog('tc')).replace('ARTBODY', '\n'.join(enc))
open(OUT_SH, 'w').write(sh)

# --- preview png ------------------------------------------------------------------
CW, CH = 9, 18
mono = ImageFont.truetype('/usr/share/fonts/truetype/dejavu/DejaVuSansMono.ttf', 15)
im = Image.new('RGB', ((GW + 4) * CW, (len(lines) + 2) * CH), (11, 14, 17))
d = ImageDraw.Draw(im)
for row, line in enumerate(lines):
    for col, (ch, fg, bg) in enumerate(line):
        x0, y0 = (col + 2) * CW, (row + 1) * CH
        if ch == ' ': continue
        fgc = P[fg][0] if fg else (200, 200, 200)
        if bg: d.rectangle([x0, y0, x0 + CW - 1, y0 + CH - 1], fill=P[bg][0])
        if ch == '█': d.rectangle([x0, y0, x0 + CW - 1, y0 + CH - 1], fill=fgc)
        elif ch == '▀': d.rectangle([x0, y0, x0 + CW - 1, y0 + CH // 2 - 1], fill=fgc)
        elif ch == '▄': d.rectangle([x0, y0 + CH // 2, x0 + CW - 1, y0 + CH - 1], fill=fgc)
        else: d.text((x0, y0), ch, font=mono, fill=fgc)
im.save(OUT_PNG)
print('width', GW, 'lines', len(lines), 'combos', len(combos))
