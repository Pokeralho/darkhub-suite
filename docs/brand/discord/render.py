"""The pictures of the Discord server: icon, banner and background of the invite. Same eclipse as DarkHub.
   python render.py still|gif [out folder]      needs numpy, pillow and the ffmpeg of node_modules"""
import sys, math, subprocess, pathlib, tempfile
from concurrent.futures import ProcessPoolExecutor
import numpy as np
from PIL import Image, ImageDraw, ImageFilter, ImageFont

ROOT = pathlib.Path(__file__).resolve().parents[3]
FONTS = ROOT / 'rust/core/assets/fonts'
TAU = math.tau
BG = np.array([6, 6, 6], float) / 255
CREAM = np.array([238, 230, 210], float) / 255
HOT, RED, DEEP = (np.array(c, float) / 255 for c in ([255, 74, 78], [206, 20, 38], [70, 5, 14]))

# calm: only what is near the bead moves, or a GIF this big would not fit; ss: samples a side in the animation
# w, h, centre, radius of the dark side, how far the needles go (in radii), how many, frames each second, seconds
KINDS = {
    'banner': dict(size=(960, 540), at=(672, 282), r=122, far=4.4, n=430, fps=16, secs=5, colors=110),
    'invite': dict(size=(1920, 1080), at=(960, 540), r=372, far=2.5, n=620, calm=True, ss=1, fps=12, secs=5, colors=96),
    'icon': dict(size=(512, 512), at=(256, 256), r=166, far=2.15, n=210, bold=1.5, fps=20, secs=4, colors=128),
}

def needles(k, seed=7):
    g = np.random.default_rng(seed); n = k['n']; b = k.get('bold', 1)
    a = (np.arange(n) + g.uniform(-.42, .42, n)) / n * TAU
    long = g.beta(1.5, 2.6, n) * .92 + .08
    return dict(a=a, long=long, wide=g.uniform(.5, 1.5, n) * b, lum=g.uniform(.35, 1, n) ** 1.4, lean=g.uniform(-.10, .10, n),
                beat=g.integers(1, 4, n), phase=g.uniform(0, TAU, n))

def polar(k, t, ss, A=6144, D=560):
    """Light of the iris by angle and distance. `t` in 0..1 comes back to where it began."""
    r, far = k['r'] * ss, k['far'] * k['r'] * ss
    d = np.linspace(r * .98, far, D); out = np.zeros((A, D), np.float32); s = needles(k)
    turn = TAU * t - TAU / 4  # of the bead, clockwise from the top
    px = ss * k['size'][1] / 540
    for i in range(len(s['a'])):
        breath = math.sin(TAU * s['beat'][i] * (0 if k.get('calm') else t) + s['phase'][i])
        near = math.exp(-(((s['a'][i] - turn + math.pi) % TAU - math.pi) / .5) ** 2)
        long = r * .16 + (far - r) * s['long'][i] * (.86 + .10 * breath + .16 * near)
        u = (d - r) / long
        m = u < 1; dd, uu = d[m], np.clip(u[m], 0, 1)
        half = s['wide'][i] * px * (1.75 * (1 - uu) ** .8 + .25)
        mid = s['a'][i] + s['lean'][i] * uu ** 1.5
        w = int(np.ceil((half.max() + 2 * ss) / dd[0] / TAU * A)) + 2
        c = int(s['a'][i] / TAU * A); w += int(abs(s['lean'][i]) / TAU * A)
        j = np.arange(c - w, c + w + 1)
        off = np.abs(j[:, None] / A * TAU - mid[None]) * dd[None]
        v = np.clip((half - off) / (ss * .9) + .5, 0, 1)
        lum = s['lum'][i] * (.72 + .20 * breath + .75 * near) * (1 - uu) ** .75
        # a ring of light leaves the edge once each turn
        wave = np.exp(-((dd - r - (far - r) * 1.25 * ((t + .0) % 1)) / (.16 * (far - r))) ** 2) * math.sin(math.pi * t) ** .5 if 0 < t < 1 and not k.get('calm') else 0
        np.maximum.at(out, (j % A, slice(None, m.sum())), (v * lum * (1 + .55 * wave)).astype(np.float32))
    return d, out

def sample(tex, d, dist, ang):
    A, D = tex.shape
    x = (ang % TAU) / TAU * A; y = (dist - d[0]) / (d[-1] - d[0]) * (D - 1)
    ok = (y >= 0) & (y < D - 1); y = np.clip(y, 0, D - 1.001)
    x0, y0 = np.floor(x).astype(int), np.floor(y).astype(int); fx, fy = x - x0, y - y0
    g = lambda i, j: tex[i % A, j]
    return ok * ((g(x0, y0) * (1 - fx) + g(x0 + 1, y0) * fx) * (1 - fy) + (g(x0, y0 + 1) * (1 - fx) + g(x0 + 1, y0 + 1) * fx) * fy)

def blur(a, px):
    """Soft light: made small first, in floats, so that the dark tones have no steps."""
    H, W = a.shape[:2]; z = 4; m = a[:H // z * z, :W // z * z].reshape(H // z, z, W // z, z, 3).mean((1, 3)); px /= z
    n = int(px * 3) + 1; w = np.exp(-(np.arange(-n, n + 1) / px) ** 2 / 2); w /= w.sum()
    for axis in (0, 1):
        p = np.pad(m, [(n, n) if i == axis else (0, 0) for i in range(3)], 'edge')
        m = sum(v * np.take(p, np.arange(i, i + m.shape[axis]), axis) for i, v in enumerate(w))
    return np.stack([np.asarray(Image.fromarray(m[..., c].astype(np.float32)).resize((W, H), Image.BICUBIC)) for c in range(3)], -1)

def frame(name, t=0.0, ss=2):
    k = KINDS[name]; W, H = k['size'][0] * ss, k['size'][1] * ss; r = k['r'] * ss; cx, cy = (v * ss for v in k['at']); b = k.get('bold', 1)
    y, x = np.mgrid[0:H, 0:W].astype(np.float32) + .5
    dx, dy = x - cx, y - cy; dist = np.hypot(dx, dy); ang = np.arctan2(dy, dx)
    d, tex = polar(k, t, ss)
    iris = sample(tex, d, dist, ang)[..., None]
    away = np.clip((dist - r) / (k['far'] * r - r), 0, 1)[..., None]
    turn = TAU * t - TAU / 4
    near = np.exp(-((((ang - turn + math.pi) % TAU) - math.pi) / .7) ** 2)[..., None]
    tone = HOT * (1 - away) ** 3 + RED * (1 - (1 - away) ** 3)
    tone = tone * (1 - away ** .8) + DEEP * away ** .8
    haze = np.exp(-np.clip(dist - r, 0, None) / (r * .55))[..., None]
    img = BG + RED * haze * (.17 + .13 * near) + iris * (tone * 1.05 + CREAM * (.04 if name == 'banner' else .13) * near * (1 - away) ** 6)
    if name == 'banner':  # gone before the words on the left
        img = BG + (img - BG) * np.clip((x / ss - 320) / 225, 0, 1)[..., None] ** 1.1
    # the dark side, the ring that is thickest across from the bead, and the bead
    aa = lambda v: np.clip(v / ss * 1.0 + .5, 0, 1)[..., None]
    img = img + (np.array([4, 3, 3]) / 255 - img) * aa(r + (5 if name != 'icon' else 7) * ss - dist)
    q = r / 66; w = (4.6 if name != 'icon' else 7.0) * q; back = turn + math.pi
    inner = np.hypot(dx + math.cos(back) * w * .92, dy + math.sin(back) * w * .92)
    ring = aa(r - dist) * aa(inner - (r - w))
    shade = .82 + .18 * np.cos(ang - back)[..., None]
    br = dict(banner=5.6, invite=4.2, icon=8.4)[name] * q; rr = r - w * .10
    bd = np.hypot(dx - math.cos(turn) * rr, dy - math.sin(turn) * rr)
    hot = np.array([240, 34, 52]) / 255
    solid = lambda i: (lambda j: j + (hot - j) * aa(br - bd))((lambda j: j + (BG * .6 - j) * aa(br * 1.42 - bd))(i + (CREAM * shade - i) * ring))
    # the light spreads under the shapes, which keep their colour and their edge
    glow = np.clip(solid(img) - .30, 0, None)
    img = img + blur(glow, 5 * ss * b) * .50 + blur(glow, 22 * ss * b) * .55 + RED * (np.exp(-(bd / (br * 3.2)) ** 2) * .50)[..., None]
    img = solid(img)
    img = np.clip(img, 0, 1)
    im = Image.fromarray((img * 255 + .5).astype(np.uint8)).resize(k['size'], Image.LANCZOS)
    return words(name, im)

def font(f, s): return ImageFont.truetype(str(FONTS / f), s)

def words(name, im):
    g = ImageDraw.Draw(im); cream, soft, red = (244, 240, 230), (150, 144, 134), (240, 44, 60)
    if name == 'banner':
        f = font('RedHatDisplay-600.ttf', 74); x, y = 52, 366
        g.text((x, y), 'darkhub', font=f, fill=cream, anchor='ls'); g.text((x + g.textlength('darkhub', f), y), '.ink', font=f, fill=red, anchor='ls')
    if name == 'invite':
        f = font('RedHatDisplay-600.ttf', 64); x, y = 84, 934
        g.text((x, y), 'DarkNetwork', font=f, fill=cream, anchor='ls')
        for i, row in enumerate(('DarkHub   Juuzou   Susuya   Luluflix', 'Kakugan   Anteiku   DarkOS')): g.text((x + 3, 978 + 32 * i), row, font=font('RedHatText-500.ttf', 22), fill=soft, anchor='ls')
        f = font('RedHatDisplay-600.ttf', 40); w = g.textlength('darkhub.ink', f)
        g.text((1836 - w, 1010), 'darkhub', font=f, fill=cream, anchor='ls'); g.text((1836 - g.textlength('.ink', f), 1010), '.ink', font=f, fill=red, anchor='ls')
    return im

def one(a):
    name, i, n, out = a; frame(name, i / n, KINDS[name].get('ss', 2)).save(out / f'{i:03}.png'); return i

def hold(folder, n):
    """A pixel stays as it was until its change can be seen: the needles may lag a little, the dark and the ring may not."""
    last = None
    for i in range(n):
        f = np.asarray(Image.open(folder / f'{i:03}.png')).astype(np.int16)
        if last is None: last = f.copy()
        m = np.abs(f - last).max(-1) > np.where(f[..., 1] > 100, 3, np.where(f.max(-1) < 45, 2, 11)); last[m] = f[m]
        Image.fromarray(last.astype(np.uint8)).save(folder / f'{i:03}.png', compress_level=1)

if __name__ == '__main__':
    out = pathlib.Path(sys.argv[2] if len(sys.argv) > 2 else pathlib.Path(__file__).parent); out.mkdir(parents=True, exist_ok=True)
    if sys.argv[1] == 'still':
        for name in sys.argv[3:] or KINDS: frame(name, .0).save(out / f'{name}.png')
    else:
        for name in sys.argv[3:] or KINDS:
            k = KINDS[name]; n = k['fps'] * k['secs']
            with tempfile.TemporaryDirectory() as tmp:
                tmp = pathlib.Path(tmp)
                with ProcessPoolExecutor(4) as pool: list(pool.map(one, [(name, i, n, tmp) for i in range(n)]))
                if k.get('calm'): hold(tmp, n)
                # few colours and no dither: Discord takes 10 MB at most, some guides say 8
                subprocess.run([str(ROOT / 'node_modules/ffmpeg-static/ffmpeg.exe'), '-y', '-loglevel', 'error', '-framerate', str(k['fps']), '-i', str(tmp / '%03d.png'), '-filter_complex',
                                f"split[a][b];[a]palettegen=stats_mode=full:max_colors={k['colors']}[p];[b][p]paletteuse=dither=none:diff_mode=rectangle", '-loop', '0', str(out / f'{name}.gif')], check=True)
            print(name, n, 'frames', (out / f'{name}.gif').stat().st_size / 1e6, 'MB')
