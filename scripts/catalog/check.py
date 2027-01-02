#!/usr/bin/env python3
"""Fails when a program of apps.json does not exist where winget.rs would get it. Standard library only.

winget ids: the index that winget itself downloads, exact letters. Store ids (no dot): the Store's own answer.
gh:storytold/*: the latest release on GitHub has the installer winget.rs asks for. When GitHub or the Store
refuses to answer (rate limit, blocked network) that one is only reported.
"""
import io, json, os, re, sqlite3, sys, tempfile, urllib.error, urllib.request, zipfile
from pathlib import Path

APPS = Path(__file__).resolve().parents[2] / "rust" / "crates" / "system" / "assets" / "apps.json"
INDEX = "https://cdn.winget.microsoft.com/cache/source2.msix"
STORE = "https://storeedgefd.dsx.mp.microsoft.com/v9.0/packageManifests/"
AGENT = "catalog-check/1.0"


def get(url, headers=()):
    req = urllib.request.Request(url, headers={"User-Agent": AGENT, **dict(headers)})
    with urllib.request.urlopen(req, timeout=60) as r:
        return r.read()


def index():
    with tempfile.TemporaryDirectory() as d:
        db = Path(d) / "index.db"
        db.write_bytes(zipfile.ZipFile(io.BytesIO(get(INDEX))).read("Public/index.db"))
        c = sqlite3.connect(db)
        ids = {r[0] for r in c.execute("select id from packages")}
        c.close()
    return ids


def github(name):
    """None: fine. Else (fails the run, what is wrong)."""
    token = os.environ.get("GITHUB_TOKEN")
    try:
        release = json.loads(get(f"https://api.github.com/repos/storytold/{name}/releases/latest",
                                 {"Authorization": f"Bearer {token}"}.items() if token else ()))
    except urllib.error.HTTPError as e:
        return e.code == 404, f"GitHub answered {e.code}"
    except OSError as e:
        return False, str(e)
    for a in release.get("assets", []):
        if a["name"].endswith("-windows-x64.msi") and str(a.get("digest", "")).startswith("sha256:"):
            return None
    return True, "the latest release has no windows-x64.msi with a SHA-256"


def store(ident):
    try:
        data = json.loads(get(STORE + ident)).get("Data") or {}
    except urllib.error.HTTPError as e:
        return e.code == 404, f"the Store answered {e.code}"
    except (OSError, ValueError) as e:
        return False, str(e)
    return None if data.get("PackageIdentifier") == ident else (True, "not in the Store")


def main():
    ids = [a["id"] for c in json.loads(APPS.read_text("utf-8")) for a in c["apps"]]
    known = index()
    lower = {i.lower(): i for i in known}
    failed, unsure, kinds = [], [], {"winget": 0, "store": 0, "github": 0}
    for i in ids:
        if i.startswith("gh:storytold/"):
            kinds["github"] += 1
            bad = github(i.split("/", 1)[1])
        elif "." not in i:  # as winget.rs tells them apart
            kinds["store"] += 1
            bad = store(i) if re.fullmatch("[0-9A-Z]{12,14}", i) else (True, "not the form of a Store id")
        else:
            kinds["winget"] += 1
            bad = None if i in known else (True, f"not in winget's index (is it {lower[i.lower()]}?)" if i.lower() in lower else "not in winget's index")
        if bad:
            (failed if bad[0] else unsure).append(f"{i}: {bad[1]}")
    if len(ids) != len(set(ids)):
        failed.append("an id is there twice")
    print(f"{len(ids)} programs: {kinds}; winget's index has {len(known)}")
    for line in unsure:
        print("NOT CHECKED", line)
    for line in failed:
        print("FAIL", line)
    print(f"{len(failed)} wrong, {len(unsure)} not checked")
    sys.exit(1 if failed else 0)


if __name__ == "__main__":
    main()
