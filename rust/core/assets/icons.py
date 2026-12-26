"""The icon family of DarkHub: drawn here, nothing comes from an icon library.

    python core/assets/icons.py            writes core/assets/icons.json
    python core/assets/icons.py sheet.png  also paints a contact sheet (needs Pillow)

The look comes from the services of the house: blades instead of even lines (every end is cut like an edge or runs
out to a point), full shapes opened by claw cuts, stitches where something is closed, and one iris, the point of the
icon that lights up. An icon is a list of coats on a 24 x 24 sheet, painted in order:
    w  full tone      d  second tone      k  cut, takes away what is under it      i  iris: full tone, and lights up
"""
import json, math, re, sys
from pathlib import Path

ICONS = {}


# ---- paths: strings of SVG, sampled when a blade has to follow them
def _arc(p, rx, ry, rot, large, sweep, q):
    if rx == 0 or ry == 0 or p == q:
        return [q]
    phi = math.radians(rot)
    c, s = math.cos(phi), math.sin(phi)
    dx, dy = (p[0] - q[0]) / 2, (p[1] - q[1]) / 2
    x, y = c * dx + s * dy, -s * dx + c * dy
    rx, ry = abs(rx), abs(ry)
    k = (x / rx) ** 2 + (y / ry) ** 2
    if k > 1:
        rx, ry = rx * math.sqrt(k), ry * math.sqrt(k)
    num = max(0.0, (rx * ry) ** 2 - (rx * y) ** 2 - (ry * x) ** 2)
    f = math.sqrt(num / ((rx * y) ** 2 + (ry * x) ** 2)) * (-1 if large == sweep else 1)
    cx, cy = f * rx * y / ry, -f * ry * x / rx
    ox, oy = c * cx - s * cy + (p[0] + q[0]) / 2, s * cx + c * cy + (p[1] + q[1]) / 2
    a0 = math.atan2((y - cy) / ry, (x - cx) / rx)
    da = math.atan2((-y - cy) / ry, (-x - cx) / rx) - a0
    if sweep and da < 0:
        da += 2 * math.pi
    if not sweep and da > 0:
        da -= 2 * math.pi
    n = max(4, int(abs(da) * max(rx, ry) * 3))
    out = []
    for i in range(1, n + 1):
        a = a0 + da * i / n
        u, v = rx * math.cos(a), ry * math.sin(a)
        out.append((c * u - s * v + ox, s * u + c * v + oy))
    return out


def sample(d):
    """The polylines of a path."""
    toks = re.findall(r"[a-zA-Z]|-?(?:\d+\.\d*|\.\d+|\d+)", d)
    i, cmd, p, start, ctrl, subs, cur = 0, None, (0.0, 0.0), (0.0, 0.0), None, [], []

    def num():
        nonlocal i
        i += 1
        return float(toks[i - 1])

    while i < len(toks):
        if toks[i].isalpha():
            cmd = toks[i]
            i += 1
        rel = cmd.islower()
        bx, by = p if rel else (0.0, 0.0)
        c = cmd.upper()
        if c == "Z":
            if cur:
                subs.append((cur, True))
            cur, p = [], start
            continue
        if c == "M":
            if cur:
                subs.append((cur, False))
            p = start = (bx + num(), by + num())
            cur, cmd = [p], "l" if rel else "L"
            continue
        if not cur:
            cur = [p]
        if c == "L":
            p = (bx + num(), by + num())
            cur.append(p)
        elif c == "H":
            p = (bx + num(), p[1])
            cur.append(p)
        elif c == "V":
            p = (p[0], by + num())
            cur.append(p)
        elif c in "CSQ":
            if c == "C":
                a, b = (bx + num(), by + num()), (bx + num(), by + num())
            elif c == "S":
                a, b = ((2 * p[0] - ctrl[0], 2 * p[1] - ctrl[1]) if ctrl else p), (bx + num(), by + num())
            else:
                m = (bx + num(), by + num())
            q = (bx + num(), by + num())
            if c == "Q":
                a = (p[0] + (m[0] - p[0]) * 2 / 3, p[1] + (m[1] - p[1]) * 2 / 3)
                b = (q[0] + (m[0] - q[0]) * 2 / 3, q[1] + (m[1] - q[1]) * 2 / 3)
            for k in range(1, 25):
                t = k / 24
                u = 1 - t
                w = (u ** 3, 3 * u * u * t, 3 * u * t * t, t ** 3)
                cur.append(tuple(w[0] * p[j] + w[1] * a[j] + w[2] * b[j] + w[3] * q[j] for j in (0, 1)))
            ctrl, p = b, q
            continue
        elif c == "A":
            rx, ry, rot, la, sw = num(), num(), num(), num(), num()
            q = (bx + num(), by + num())
            cur += _arc(p, rx, ry, rot, la, sw, q)
            p = q
        ctrl = None
    if cur:
        subs.append((cur, False))
    return subs


def pts(points):
    return "M" + "L".join(f"{x:.2f} {y:.2f}" for x, y in points) + "Z"


def _thin(points, tol=0.012):
    """Fewer points for the same curve."""
    if len(points) < 3:
        return points
    (x0, y0), (x1, y1) = points[0], points[-1]
    dx, dy = x1 - x0, y1 - y0
    n = math.hypot(dx, dy) or 1e-9
    far, at = max((abs(dy * (x - x0) - dx * (y - y0)) / n if n > 1e-6 else math.hypot(x - x0, y - y0), i) for i, (x, y) in enumerate(points[1:-1], 1))
    if far <= tol:
        return [points[0], points[-1]]
    return _thin(points[: at + 1], tol)[:-1] + _thin(points[at:], tol)


def _sides(line, width):
    left, right = [], []
    for i, (x, y) in enumerate(line):
        t = []
        for a, b in ((i - 1, i), (i, i + 1)):
            if a >= 0 and b < len(line):
                dx, dy = line[b][0] - line[a][0], line[b][1] - line[a][1]
                n = math.hypot(dx, dy) or 1e-9
                t.append((-dy / n, dx / n))
        nx, ny = sum(v[0] for v in t) / len(t), sum(v[1] for v in t) / len(t)
        k = nx * nx + ny * ny
        m = min(1 / k if k > 1e-6 else 4, 4)  # mitre
        h = width[i] / 2 * m
        left.append((x + nx * h, y + ny * h))
        right.append((x - nx * h, y - ny * h))
    return left, right


def _fine(line, step=0.35):
    out = [line[0]]
    for a, b in zip(line, line[1:]):
        n = max(1, int(math.hypot(b[0] - a[0], b[1] - a[1]) / step))
        out += [(a[0] + (b[0] - a[0]) * k / n, a[1] + (b[1] - a[1]) * k / n) for k in range(1, n + 1)]
    return out


def B(d, w=2.4, a=0.0, b=0.0, p=0.5):
    """Blade: follows a path, `w` wide at its belly (at the part `p` of the way), `a` and `b` at the ends."""
    out = ""
    for line, _ in sample(d):
        line = _fine(line)
        s = [0.0]
        for u, v in zip(line, line[1:]):
            s.append(s[-1] + math.hypot(v[0] - u[0], v[1] - u[1]))
        width = []
        for x in s:
            t = x / s[-1]
            e, k = (a, t / p if p else 1) if t <= p else (b, (1 - t) / (1 - p))
            width.append(e + (w - e) * math.sin(min(k, 1) * math.pi / 2) ** 0.85)
        left, right = _sides(line, width)
        out += pts(_thin(left) + _thin(right[::-1]))
    return out


def L(d, w=2.2, s=38, e=38):
    """Line of one width with ends cut like an edge (`s` and `e` in degrees, 0 = square)."""
    out = ""
    for line, closed in sample(d):
        if closed:
            line = line + [line[0]] if line[0] != line[-1] else line
            ring = line[:-1]
            n = len(ring)
            left, right = _sides([ring[-1]] + ring + [ring[0]], [w] * (n + 2))
            out += pts(left[1:-1]) + pts(right[1:-1][::-1])
            continue
        left, right = _sides(line, [w] * len(line))
        for deg, i, j in ((s, 0, 1), (e, -1, -2)):
            dx, dy = line[i][0] - line[j][0], line[i][1] - line[j][1]
            n = math.hypot(dx, dy) or 1e-9
            k = math.tan(math.radians(deg)) * w / 2 / n
            left[i] = (left[i][0] + dx * k, left[i][1] + dy * k)
            right[i] = (right[i][0] - dx * k, right[i][1] - dy * k)
        out += pts(left + right[::-1])
    return out


def O(x, y, r, ry=None):
    ry = ry or r
    return f"M{x - r:.2f} {y:.2f}a{r} {ry} 0 1 0 {2 * r:.2f} 0a{r} {ry} 0 1 0 {-2 * r:.2f} 0Z"


def R(x, y, w, h, tl=0.0, tr=0.0, br=0.0, bl=0.0):
    """Rectangle with corners cut off."""
    p = [(x + tl, y), (x + w - tr, y), (x + w, y + tr), (x + w, y + h - br), (x + w - br, y + h), (x + bl, y + h), (x, y + h - bl), (x, y + tl)]
    return pts([q for i, q in enumerate(p) if q != p[i - 1]])


def P(s):
    """Polygon from `x,y x,y`."""
    return pts([tuple(map(float, q.split(","))) for q in s.split()])


def turn(d, deg, x=12.0, y=12.0, k=1.0):
    c, s = math.cos(math.radians(deg)) * k, math.sin(math.radians(deg)) * k
    return "".join(pts([(x + c * (u - x) - s * (v - y), y + s * (u - x) + c * (v - y)) for u, v in line]) for line, _ in sample(d))


def move(d, dx=0.0, dy=0.0, k=1.0, x=12.0, y=12.0):
    return "".join(pts([(x + (u - x) * k + dx, y + (v - y) * k + dy) for u, v in line]) for line, _ in sample(d))


def flip(d, x=12.0):
    return "".join(pts([(2 * x - u, v) for u, v in line]) for line, _ in sample(d))


def saw(n, r1, r0, lean=0.62, x=12.0, y=12.0, at=0.0):
    """Wheel of `n` fangs that lean the way it turns."""
    p = []
    for i in range(n):
        a = math.radians(at) + 2 * math.pi * i / n
        step = 2 * math.pi / n
        for k in range(5):  # the back of the fang swells
            t = k / 4
            r = r0 + (r1 - r0) * t ** 1.5
            p.append((a + step * lean * t, r))
        p.append((a + step * (lean + 0.12), r0 + (r1 - r0) * 0.12))
    return pts([(x + r * math.cos(a), y + r * math.sin(a)) for a, r in p])


def stitches(x0, y0, x1, y1, n, size=3.0, w=1.3, deg=20):
    """Thread across a seam."""
    base = math.atan2(y1 - y0, x1 - x0) + math.pi / 2 + math.radians(deg)
    out = ""
    for i in range(n):
        t = (i + 0.5) / n
        x, y = x0 + (x1 - x0) * t, y0 + (y1 - y0) * t
        dx, dy = math.cos(base) * size / 2, math.sin(base) * size / 2
        out += L(f"M{x - dx} {y - dy}L{x + dx} {y + dy}", w, 0, 0)
    return out


def icon(names, *coats):
    for n in names.split():
        assert n not in ICONS, n
        ICONS[n] = [(c[0], c[1]) for c in coats]


def eye(x, y, r, hole=0.42):
    """The iris: a disc whose pupil sits a little to the lower left, like the bead of the mark."""
    return ("i", O(x, y, r)), ("k", O(x - r * 0.12, y + r * 0.12, r * hole))


exec(compile((Path(__file__).parent / "icons-drawn.py").read_text(encoding="utf8"), "icons-drawn.py", "exec"))


# ---- output
TONE = {"w": "#fff", "i": "#fff", "d": "#666", "k": "#000"}


def svg(coats, lit=False):
    """One mask holds the coats, so a cut goes through everything under it."""
    body = "".join(f'<path fill="{"#000" if lit and t != "i" else TONE[t]}" d="{d}"/>' for t, d in coats)
    return f'<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24"><mask id="m" maskUnits="userSpaceOnUse" x="0" y="0" width="24" height="24">{body}</mask><path fill="#fff" mask="url(#m)" d="M0 0h24v24H0Z"/></svg>'


def main():
    out = {n: svg(c) for n, c in ICONS.items()}
    out |= {n + "*": svg(c, True) for n, c in ICONS.items() if any(t == "i" for t, _ in c)}
    out["DarkHubMark"] = MARK
    here = Path(__file__).parent
    (here / "icons.json").write_text(json.dumps(out, separators=(",", ":"), sort_keys=True), encoding="utf8", newline="\n")
    print(len(ICONS), "icons,", (here / "icons.json").stat().st_size // 1024, "KB")
    if len(sys.argv) > 1:
        sheet(sys.argv[1], sys.argv[2:])


def paint(coats, size, lit=False):
    import numpy as np
    from PIL import Image, ImageDraw

    k = 8 if size < 60 else 4
    side = size * k
    im = Image.new("L", (side, side), 0)
    for t, d in coats:
        wind = np.zeros((side, side), np.int16)
        for line, _ in sample(d):
            if len(line) > 2:
                area = sum(a[0] * b[1] - b[0] * a[1] for a, b in zip(line, line[1:] + line[:1]))
                one = Image.new("L", (side, side), 0)
                ImageDraw.Draw(one).polygon([(x * side / 24, y * side / 24) for x, y in line], fill=1)
                wind += np.asarray(one, np.int16) * (1 if area > 0 else -1)
        tone = {"w": 255, "i": 255, "d": 102, "k": 0}[t]
        im.paste(0 if lit and t != "i" else tone, mask=Image.fromarray(((wind != 0) * 255).astype(np.uint8)))
    return im.resize((size, size), Image.LANCZOS)


def sheet(path, only):
    from PIL import Image, ImageDraw, ImageFont

    names = only or list(ICONS)
    sizes, cell, cols = (14, 16, 20, 32, 64), 190, 8
    rows = (len(names) + cols - 1) // cols
    im = Image.new("RGB", (cols * cell, rows * 104), "#0e0d0c")
    dr = ImageDraw.Draw(im)
    font = ImageFont.load_default(11)
    for i, n in enumerate(names):
        x, y = i % cols * cell + 8, i // cols * 104 + 6
        for s in sizes:
            m = paint(ICONS[n], s)
            im.paste(Image.new("RGB", m.size, "#d9d6d0" if s != 32 else "#c9b1ee"), (x, y + (64 - s) // 2), m)
            if s >= 32 and any(t == "i" for t, _ in ICONS[n]):
                im.paste(Image.new("RGB", m.size, "#e8283c"), (x, y + (64 - s) // 2), paint(ICONS[n], s, True))
            x += s + 7
        dr.text((i % cols * cell + 8, y + 72), n, fill="#8a857d", font=font)
    im.save(path)


if __name__ == "__main__":
    main()
