#!/usr/bin/env python3
"""Builds the icon package of the program catalogue (rust/crates/system/assets/app-icons.bin and .json).

For every id of apps.json: the address in overrides.json, or else the one in UniGetUI's list. An icon that is already in
the package stays while its override does not change, so a dead link does not break an old program;
--refresh downloads everything again. Needs Pillow; SVG sources also need Node with playwright and its chromium.
"""
import argparse, hashlib, io, json, re, subprocess, sys, tempfile, urllib.request
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

from PIL import Image, ImageDraw, ImageFont

HERE = Path(__file__).resolve().parent
ASSETS = HERE.parents[1] / "rust" / "crates" / "system" / "assets"
LIST = "https://raw.githubusercontent.com/marticliment/UniGetUI/main/WebBasedData/screenshot-database-v2.json"
AGENT = "catalog-icons/1.0"
SIDE = 64
NOTE = "Logo and trademark of its maker, used only to identify the program."
FROM_LIST = NOTE + " Address taken from the UniGetUI icon list (MIT)."


def catalogue():
    return [(a["id"], a["name"]) for c in json.loads((ASSETS / "apps.json").read_text("utf-8")) for a in c["apps"]]


def plain(s):
    return re.sub(r"[^a-z0-9]", "", s.lower())


def listed(table, ident, name):
    """The entry of UniGetUI's list for a program: by its id with or without the publisher, or by its name."""
    parts = ident.split(".")
    for tried in [ident, ".".join(parts[1:]), re.sub(r"\(.*", "", name), parts[-1], "".join(parts[:2])]:
        key = plain(tried)
        if len(key) > 2 and not key.isdigit() and key in table:
            return table[key]
    return None


def fetch(url, cache):
    # Wikimedia only serves some widths of its thumbnails
    url = re.sub(r"(upload\.wikimedia\.org/.+/thumb/.+/(?:lang\w+-)?)\d+px-", r"\g<1>250px-", url)
    f = cache / hashlib.sha256(url.encode()).hexdigest()
    if not f.is_file():
        req = urllib.request.Request(url, headers={"User-Agent": AGENT})
        with urllib.request.urlopen(req, timeout=40) as r:
            data = r.read(8 << 20)
        f.write_bytes(data)
    return f.read_bytes()


SVG = """const {chromium}=require('playwright');const fs=require('fs');
(async()=>{const b=await chromium.launch();const p=await b.newPage({viewport:{width:512,height:512},javaScriptEnabled:false});
const svg=fs.readFileSync(process.argv[1]).toString('base64');
await p.setContent('<body style="margin:0"><img style="width:512px;height:512px;object-fit:contain" src="data:image/svg+xml;base64,'+svg+'">');
await p.screenshot({path:process.argv[2],omitBackground:true});await b.close();})();"""


def picture(data):
    """The largest picture in the bytes. Raises when they are not an image: a page that says "not found" is not one."""
    head = data.lstrip()[:600].lower()
    if head.startswith(b"<?xml") or head.startswith(b"<svg") or (head.startswith(b"<!--") and b"<svg" in data[:2000]):
        with tempfile.TemporaryDirectory() as d:
            src, out = Path(d) / "a.svg", Path(d) / "a.png"
            src.write_bytes(data)
            subprocess.run(["node", "-e", SVG, str(src), str(out)], check=True, timeout=120)
            return Image.open(out).convert("RGBA")
    im = Image.open(io.BytesIO(data))
    if im.format == "ICO":
        im.size = max(im.ico.sizes())
    return im.convert("RGBA")


def icon(im, how):
    """Trimmed of empty margins, fitted and centred in the square. `how`: the optional fixes of an override."""
    if "crop" in how:
        im = im.crop(tuple(how["crop"]))
    if how.get("clear"):  # a white background around the mark becomes empty
        for xy in [(0, 0), (im.width - 1, 0), (0, im.height - 1), (im.width - 1, im.height - 1)]:
            if im.getpixel(xy)[3] > 0:
                ImageDraw.floodfill(im, xy, (0, 0, 0, 0), thresh=24)
    box = im.getchannel("A").point(lambda a: 255 if a > 8 else 0).getbbox()
    if not box:
        raise ValueError("empty picture")
    im = im.crop(box)
    plate = how.get("plate")  # a dark mark is invisible on the dark cards of DarkHub
    side = SIDE - 12 if plate else SIDE
    scale = side / max(im.size)
    size = (max(1, round(im.width * scale)), max(1, round(im.height * scale)))
    im = im.convert("RGBa").resize(size, Image.LANCZOS).convert("RGBA")
    out = Image.new("RGBA", (SIDE, SIDE))
    if plate:
        back = Image.new("RGBA", (SIDE * 4, SIDE * 4))
        ImageDraw.Draw(back).rounded_rectangle([0, 0, SIDE * 4 - 1, SIDE * 4 - 1], 48, plate)
        out = back.resize((SIDE, SIDE), Image.LANCZOS)
    out.alpha_composite(im, ((SIDE - size[0]) // 2, (SIDE - size[1]) // 2))
    px = [p if p[3] else (0, 0, 0, 0) for p in (out.get_flattened_data() if hasattr(out, "get_flattened_data") else out.getdata())]  # what is not seen only makes the file larger
    out.putdata(px)
    f = io.BytesIO()
    out.save(f, "PNG", optimize=True)
    return f.getvalue()


def sheet(pack, to, cols=10, rows=7):
    """Contact sheets on the colour of the cards, to look at before sending."""
    ids = sorted(pack)
    for n in range(0, len(ids), cols * rows):
        page = Image.new("RGB", (cols * 150, rows * 96), (24, 24, 30))
        draw = ImageDraw.Draw(page)
        for k, i in enumerate(ids[n:n + cols * rows]):
            x, y = (k % cols) * 150, (k // cols) * 96
            im = Image.open(io.BytesIO(pack[i][0])).convert("RGBA")
            page.paste(im, (x + 43, y + 8), im)
            draw.text((x + 4, y + 76), i[-24:], fill=(210, 210, 215), font=ImageFont.load_default())
        page.save(to / f"sheet{n // (cols * rows) + 1}.png")


def main():
    a = argparse.ArgumentParser(description=__doc__)
    a.add_argument("--list", type=Path, help="a copy of UniGetUI's list on disk")
    a.add_argument("--cache", type=Path, help="folder for the downloads")
    a.add_argument("--sheet", type=Path, help="folder for the contact sheets")
    a.add_argument("--refresh", action="store_true")
    o = a.parse_args()
    cache = o.cache or Path(tempfile.mkdtemp())
    cache.mkdir(parents=True, exist_ok=True)
    data = json.loads(o.list.read_bytes() if o.list else fetch(LIST, cache))
    table = {}
    for k, v in data["icons_and_screenshots"].items():
        if v.get("icon"):
            table.setdefault(plain(k), v["icon"])
    over = json.loads((HERE / "overrides.json").read_text("utf-8"))
    old_bin, old = ASSETS / "app-icons.bin", {}
    if old_bin.is_file() and not o.refresh:
        b = old_bin.read_bytes()
        for i, e in json.loads((ASSETS / "app-icons.json").read_text("utf-8")).items():
            old[i] = (b[e["offset"]:e["offset"] + e["length"]], e)

    def one(app):
        ident, name = app
        how = over.get(ident, {})
        # the fixes are part of what made the picture
        mark = {k: v for k, v in how.items() if k not in ("url", "note")}
        kept = old.get(ident)
        if kept and kept[1].get("fix", {}) == mark:
            was = kept[1]["source"]
            # the list moves by itself: what was taken from it stays until a --refresh
            if how.get("url") == was or ("url" not in how and "UniGetUI" in kept[1]["rights"]):
                return ident, (kept[0], was, how.get("note") or (NOTE if "url" in how else FROM_LIST), mark), None
        url = how.get("url") or listed(table, ident, name)
        if not url:
            return ident, None, "no address"
        note = how.get("note") or (NOTE if "url" in how else FROM_LIST)
        try:
            raw = (HERE / how["file"]).read_bytes() if "file" in how else fetch(url, cache)
            return ident, (icon(picture(raw), how), url, note, mark), None
        except Exception as e:  # any bad download is reported with its id
            return ident, None, f"{url}: {e}"

    apps = catalogue()
    with ThreadPoolExecutor(4) as pool:
        done = list(pool.map(one, apps))
    pack = {i: v for i, v, _ in done if v}
    bad = [f"{i}: {e}" for i, v, e in done if not v]
    blob, index = bytearray(), []
    for i in sorted(pack):
        png, url, note, mark = pack[i]
        e = {"offset": len(blob), "length": len(png), "sha256": hashlib.sha256(png).hexdigest(), "source": url, "rights": note}
        if mark:
            e["fix"] = mark
        blob += png
        index.append(f' {json.dumps(i)}: {json.dumps(e)}')
    old_bin.write_bytes(bytes(blob))
    (ASSETS / "app-icons.json").write_text("{\n" + ",\n".join(index) + "\n}\n", "utf-8", newline="\n")
    if o.sheet:
        o.sheet.mkdir(parents=True, exist_ok=True)
        sheet(pack, o.sheet)
    print(f"{len(pack)} of {len(apps)} icons, {len(blob)} bytes")
    for line in bad:
        print("MISSING", line)
    sys.exit(1 if bad else 0)


if __name__ == "__main__":
    main()
