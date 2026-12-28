"""App icon in the Vynoriq notch style (same way as desktop/_make_icon.py and
vynoriq_video_enhancer/tools/make_icon.py): the notch tile shape and the official V badge come from an
existing official app icon (vynoriq_builder/app/build/icon_1024.png); only the colour and the white glyph change.
Usage: python make_notch_icon.py <src_icon_1024.png> <out.png> <colour> <glyph> [ico]
  colour: mint      glyph: gauge"""
import sys, math
from PIL import Image, ImageChops, ImageDraw, ImageFilter

src, out, colour, glyph = sys.argv[1:5]
make_ico = len(sys.argv) > 5
W = 1024
base = Image.open(src).convert('RGBA').resize((W, W), Image.LANCZOS)
alpha = base.split()[3]

COLOURS = {  # top-left -> bottom-right, plus a deep tone for cut-outs and shadow
    'cyan':   ([(0.0, (92, 248, 236)), (0.5, (30, 182, 214)), (1.0, (22, 104, 196))], (10, 70, 120)),
    'coral':  ([(0.0, (255, 150, 120)), (0.5, (246, 78, 96)), (1.0, (196, 36, 92))], (120, 20, 50)),
    'mint':   ([(0.0, (128, 246, 186)), (0.5, (32, 196, 134)), (1.0, (10, 128, 120))], (6, 72, 66)),
    'violet': ([(0.0, (196, 140, 255)), (0.5, (132, 92, 246)), (1.0, (82, 58, 210))], (46, 26, 130)),
}
stops, deep = COLOURS[colour]
grad = Image.new('RGBA', (W, W)); px = grad.load()
for y in range(W):
    for x in range(W):
        t = (x * 0.45 + y * 0.55) / (W - 1)
        for i in range(len(stops) - 1):
            t0, c0 = stops[i]; t1, c1 = stops[i + 1]
            if t <= t1:
                f = (t - t0) / (t1 - t0); break
        px[x, y] = tuple(int(c0[k] + (c1[k] - c0[k]) * f) for k in range(3)) + (255,)
tile = Image.new('RGBA', (W, W), (0, 0, 0, 0)); tile.paste(grad, (0, 0), alpha)
# around the badge the source alpha also holds the old badge's outer glow: keep the source pixels there
orange = Image.eval(base.convert('RGB').split()[0], lambda v: 255 if v > 175 else 0)
ring = Image.new('L', (W, W), 0); ImageDraw.Draw(ring).ellipse([855 - 200, 855 - 200, 855 + 200, 855 + 200], fill=255)
glow = ImageChops.multiply(ring, ImageChops.invert(orange))
tile.paste(base, (0, 0), glow)
# soft top light, like the other suite icons
hl = Image.new('L', (W, W), 0); ImageDraw.Draw(hl).ellipse([-200, -520, 1200, 420], fill=60)
hl = ImageChops.multiply(hl.filter(ImageFilter.GaussianBlur(80)), alpha)
white = Image.new('RGBA', (W, W), (255, 255, 255, 0)); white.putalpha(hl); tile.alpha_composite(white)

# glyph in a 512 grid, drawn 4x for clean edges
S = 4
g = Image.new('RGBA', (512 * S, 512 * S), (0, 0, 0, 0)); d = ImageDraw.Draw(g)
s = lambda *v: [int(c * S) for c in v]
wht = (255, 255, 255, 255)
dp = deep + (255,)
cx, cy = 236, 246
if glyph == 'wave':
    hs = [46, 92, 150, 112, 186, 128, 84, 52]
    n = len(hs); gap = 34; bw = 20
    x0 = cx - (n - 1) * gap / 2
    for i, h in enumerate(hs):
        x = x0 + i * gap
        d.rounded_rectangle(s(x - bw / 2, cy - h / 2, x + bw / 2, cy + h / 2), bw / 2 * S, fill=wht)
elif glyph == 'ring':
    d.ellipse(s(cx - 52, cy - 52, cx + 52, cy + 52), fill=wht)
    for r, w, a in [(98, 18, 255), (146, 16, 175)]:
        d.arc(s(cx - r, cy - r, cx + r, cy + r), 0, 360, fill=(255, 255, 255, a), width=w * S)
    # small play mark in the centre
    d.polygon([tuple(s(cx - 16, cy - 24)), tuple(s(cx - 16, cy + 24)), tuple(s(cx + 24, cy))], fill=dp)
elif glyph == 'mic':
    d.rounded_rectangle(s(cx - 48, cy - 132, cx + 48, cy + 32), 48 * S, fill=wht)
    for k in range(3):  # grille cut-outs
        y = cy - 92 + k * 30
        d.rounded_rectangle(s(cx - 26, y - 5, cx + 26, y + 5), 5 * S, fill=dp)
    d.arc(s(cx - 84, cy - 92, cx + 84, cy + 74), 0, 180, fill=wht, width=18 * S)
    d.rounded_rectangle(s(cx - 9, cy + 70, cx + 9, cy + 118), 6 * S, fill=wht)
    d.rounded_rectangle(s(cx - 58, cy + 110, cx + 58, cy + 130), 10 * S, fill=wht)
elif glyph == 'gauge':
    cy2 = cy + 30
    R = 150
    d.arc(s(cx - R, cy2 - R, cx + R, cy2 + R), 150, 390, fill=(255, 255, 255, 120), width=34 * S)
    d.arc(s(cx - R, cy2 - R, cx + R, cy2 + R), 150, 320, fill=wht, width=34 * S)
    a = math.radians(-38)
    nx, ny = cx + math.cos(a) * 118, cy2 + math.sin(a) * 118
    px_, py_ = math.cos(a + math.pi / 2) * 15, math.sin(a + math.pi / 2) * 15
    d.polygon([tuple(s(cx + px_, cy2 + py_)), tuple(s(nx, ny)), tuple(s(cx - px_, cy2 - py_))], fill=wht)
    d.ellipse(s(cx - 30, cy2 - 30, cx + 30, cy2 + 30), fill=wht)
    d.ellipse(s(cx - 12, cy2 - 12, cx + 12, cy2 + 12), fill=dp)
    d.rounded_rectangle(s(cx - 70, cy2 + 70, cx + 70, cy2 + 92), 11 * S, fill=wht)
g = g.resize((W, W), Image.LANCZOS)
sh = Image.new('RGBA', (W, W), deep + (0,)); sh.putalpha(g.split()[3].point(lambda v: int(v * 0.45)))
sh = sh.filter(ImageFilter.GaussianBlur(26))
tile.alpha_composite(ImageChops.offset(sh, 8, 22))
tile.alpha_composite(g)

# official V badge back from the source (bottom right), with a soft dark ring under it
big = Image.new('L', (W * 4, W * 4), 0)
bc, br = 855, 159
ImageDraw.Draw(big).ellipse([(bc - br) * 4, (bc - br) * 4, (bc + br) * 4, (bc + br) * 4], fill=255)
m = big.resize((W, W), Image.LANCZOS)
dark = Image.new('RGBA', (W, W), (0, 10, 24, 0))
dark.putalpha(ImageChops.multiply(m.filter(ImageFilter.GaussianBlur(18)).point(lambda v: int(v * 0.5)), ImageChops.multiply(alpha, orange)))
tile.alpha_composite(dark)
badge = base.copy(); badge.putalpha(ImageChops.multiply(m, alpha)); tile.alpha_composite(badge)

tile.save(out)
if make_ico:
    tile.save(out.replace('.png', '.ico'), sizes=[(16, 16), (24, 24), (32, 32), (48, 48), (64, 64), (128, 128), (256, 256)])
print('ok', out)
