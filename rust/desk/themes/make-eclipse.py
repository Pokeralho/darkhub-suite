"""The cursors and sounds of the Eclipse theme, drawn and played here: nothing comes from a library.

    python desk/themes/make-eclipse.py [sheet.png]        writes pokeralho.eclipse/cursors and /sounds
Needs Pillow.
"""
import math, struct, sys, wave
from pathlib import Path
from PIL import Image, ImageDraw, ImageFilter

OUT = Path(__file__).parent / "pokeralho.eclipse"
IVORY, GROUND, IRIS = (236, 229, 211), (13, 12, 11), (217, 20, 57)
S = 8  # drawn this many times larger


def turn(p, deg, c=(16, 16)):
    a = math.radians(deg)
    return [(c[0] + (x - c[0]) * math.cos(a) - (y - c[1]) * math.sin(a), c[1] + (x - c[0]) * math.sin(a) + (y - c[1]) * math.cos(a)) for x, y in p]


ARROW = [(3, 2), (3, 24.5), (8.6, 19.4), (12.2, 27.6), (15.6, 26.1), (12.1, 18.1), (19.8, 17.6)]
BOTH = [(16, 3), (21.5, 10), (17.6, 10), (17.6, 22), (21.5, 22), (16, 29), (10.5, 22), (14.4, 22), (14.4, 10), (10.5, 10)]
HAND = [(11.5, 3.5), (13.8, 3.5), (15, 5), (15, 12), (17.6, 12), (18.4, 12.8), (20.8, 13), (21.6, 13.9), (24, 14.2), (25.4, 16), (25.2, 22.5), (22.6, 29), (12.4, 29), (5.4, 19.6), (6.4, 17.2), (8.6, 17.2), (10.4, 19), (10.4, 5)]
BEAM = [(11.5, 4), (15, 4), (16, 5), (17, 4), (20.5, 4), (20.5, 5.7), (17.4, 5.9), (16.9, 7), (16.9, 25), (17.4, 26.1), (20.5, 26.3), (20.5, 28), (17, 28), (16, 27), (15, 28), (11.5, 28), (11.5, 26.3), (14.6, 26.1), (15.1, 25), (15.1, 7), (14.6, 5.9), (11.5, 5.7)]
CROSS = [(15.2, 4), (16.8, 4), (16.8, 15.2), (28, 15.2), (28, 16.8), (16.8, 16.8), (16.8, 28), (15.2, 28), (15.2, 16.8), (4, 16.8), (4, 15.2), (15.2, 15.2)]


def ring(d, c, r, w, colour, start=0, end=360):
    d.arc([c[0] - r, c[1] - r, c[0] + r, c[1] + r], start, end, fill=colour, width=w)


def eclipse(at, r):
    """The mark: a ring thin on one side and the iris in the middle. Also what turns while Windows is busy."""
    def paint(im, k):
        d = ImageDraw.Draw(im)
        c = (at[0] * k, at[1] * k)
        d.ellipse([c[0] - (r + 1.4) * k, c[1] - (r + 1.4) * k, c[0] + (r + 1.4) * k, c[1] + (r + 1.4) * k], fill=GROUND + (255,))
        for a in range(0, 360, 2):
            thick = 0.5 + 2.0 * (0.5 - 0.5 * math.cos(math.radians(a + 90 - 60)))
            ring(d, c, r * k, max(1, round(thick * k)), IVORY + (255,), a, a + 3)
        d.ellipse([c[0] - r * 0.34 * k, c[1] - r * 0.34 * k, c[0] + r * 0.34 * k, c[1] + r * 0.34 * k], fill=IRIS + (255,))
    return paint


def no(im, k):
    d = ImageDraw.Draw(im)
    for r, w, c in ((11.6, 5.2, GROUND), (10.4, 2.8, IRIS)):
        d.ellipse([(16 - r) * k, (16 - r) * k, (16 + r) * k, (16 + r) * k], outline=c + (255,), width=round(w * k))
    d.line([(9.2 * k, 9.2 * k), (22.8 * k, 22.8 * k)], fill=IRIS + (255,), width=round(2.8 * k))


# name: (shapes, point that clicks)
CURSORS = {
    "arrow": ([ARROW], (3, 2)),
    "help": ([ARROW, "?"], (3, 2)),
    "starting": ([ARROW, eclipse((23.4, 9), 5)], (3, 2)),
    "wait": ([eclipse((16, 16), 10)], (16, 16)),
    "cross": ([CROSS], (16, 16)),
    "text": ([BEAM], (16, 16)),
    "no": ([no], (16, 16)),
    "size-ns": ([BOTH], (16, 16)),
    "size-we": ([turn(BOTH, 90)], (16, 16)),
    "size-nwse": ([turn(BOTH, -45)], (16, 16)),
    "size-nesw": ([turn(BOTH, 45)], (16, 16)),
    "move": ([BOTH, turn(BOTH, 90)], (16, 16)),
    "hand": ([HAND], (12.6, 3.5)),
}


def draw(shapes, size):
    k = size * S / 32
    im = Image.new("RGBA", (size * S, size * S), (0, 0, 0, 0))
    polys = [[(x * k, y * k) for x, y in p] for p in shapes if isinstance(p, list)]
    d = ImageDraw.Draw(im)
    edge = round(2.4 * k)
    for p in polys:
        d.line(p + [p[0], p[1]], fill=GROUND + (255,), width=edge, joint="curve")
        for x, y in p:
            d.ellipse([x - edge / 2, y - edge / 2, x + edge / 2, y + edge / 2], fill=GROUND + (255,))
    for p in polys:
        d.polygon(p, fill=IVORY + (255,))
    for s in shapes:
        if callable(s):
            s(im, k)
        elif s == "?":
            for w, c in ((5.0, GROUND), (2.2, IRIS)):
                ring(d, (24 * k, 7.5 * k), 4 * k + (w - 2.2) / 2 * k, round(w * k), c + (255,), 180, 60)
                d.line([(24.9 * k, 10.6 * k), (24 * k, 14 * k)], fill=c + (255,), width=round(w * k))
                r = w * 0.72
                d.ellipse([(24 - r) * k, (17.6 - r) * k, (24 + r) * k, (17.6 + r) * k], fill=c + (255,))
    # not even: resizing colour next to nothing would bring black in, so it goes with its own weight
    return im.convert("RGBa").resize((size, size), Image.LANCZOS).convert("RGBA")


def cur(pictures, spot):
    head, body = struct.pack("<HHH", 0, 2, len(pictures)), b""
    at = 6 + 16 * len(pictures)
    for im in pictures:
        n = im.width
        px = im.transpose(Image.FLIP_TOP_BOTTOM).tobytes("raw", "BGRA")
        mask = b"".join(b"\0" * ((n + 31) // 32 * 4) for _ in range(n))
        dib = struct.pack("<IiiHHIIiiII", 40, n, n * 2, 1, 32, 0, len(px) + len(mask), 0, 0, 0, 0) + px + mask
        head += struct.pack("<BBBBHHII", n % 256, n % 256, 0, 0, round(spot[0] * n / 32), round(spot[1] * n / 32), len(dib), at + len(body))
        body += dib
    return head + body


RATE = 44100


def tone(notes, long, soft=0.02):
    """Notes: (when, hertz, strength, seconds to fade). A glass that is touched, not a beep."""
    out = [0.0] * int(RATE * long)
    for when, hz, power, fade in notes:
        for i in range(int(when * RATE), len(out)):
            t = i / RATE - when
            up = min(1.0, t / soft)
            out[i] += power * up * math.exp(-t / fade) * (math.sin(math.tau * hz * t) + 0.28 * math.sin(math.tau * hz * 2.756 * t) * math.exp(-t / (fade * 0.3)) + 0.12 * math.sin(math.tau * hz * 5.404 * t) * math.exp(-t / (fade * 0.12)))
    end = int(RATE * 0.03)
    for i in range(end):
        out[-1 - i] *= i / end
    return out


SOUNDS = {
    "notice": tone([(0, 587.3, 0.20, 0.35), (0.11, 880.0, 0.17, 0.45)], 1.3, 0.006),
    "beep": tone([(0, 440.0, 0.20, 0.16)], 0.5, 0.004),
    "warn": tone([(0, 440.0, 0.20, 0.25), (0.14, 370.0, 0.20, 0.35)], 1.1, 0.006),
    "error": tone([(0, 293.7, 0.24, 0.28), (0.12, 207.7, 0.26, 0.42)], 1.3, 0.006),
    "ask": tone([(0, 493.9, 0.18, 0.25), (0.12, 659.3, 0.18, 0.4)], 1.1, 0.006),
    "plug": tone([(0, 392.0, 0.18, 0.18), (0.09, 587.3, 0.18, 0.3)], 0.9, 0.005),
    "unplug": tone([(0, 587.3, 0.18, 0.18), (0.09, 392.0, 0.18, 0.3)], 0.9, 0.005),
}


def main():
    sheet = Image.new("RGB", (13 * 104, 220), (60, 60, 64))
    (OUT / "cursors").mkdir(parents=True, exist_ok=True)
    (OUT / "sounds").mkdir(exist_ok=True)
    for n, (name, (shapes, spot)) in enumerate(CURSORS.items()):
        all = [draw(shapes, s) for s in (32, 48, 64, 96)]
        (OUT / "cursors" / f"{name}.cur").write_bytes(cur(all, spot))
        sheet.paste(all[3], (n * 104 + 4, 6), all[3])
        sheet.paste(Image.new("RGB", (104, 100), (235, 235, 235)), (n * 104, 112))
        sheet.paste(all[2], (n * 104 + 2, 116), all[2])
        sheet.paste(all[0], (n * 104 + 70, 130), all[0])
    for name, out in SOUNDS.items():
        with wave.open(str(OUT / "sounds" / f"{name}.wav"), "wb") as w:
            w.setparams((1, 2, RATE, 0, "NONE", ""))
            w.writeframes(b"".join(struct.pack("<h", round(max(-1, min(1, x)) * 32767)) for x in out))
        print(name, f"peak {max(map(abs, out)):.2f}")
    if len(sys.argv) > 1:
        sheet.save(sys.argv[1])


main()
