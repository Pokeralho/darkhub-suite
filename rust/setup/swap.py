"""Tests the part of installer.nsi that swaps the versions: whatever is in the way, a whole DarkHub is left on the PC.
The code is cut from the real file and runs in a temporary folder, with no rights and nothing installed: python rust/setup/swap.py"""
import re, subprocess, sys, os, shutil, tempfile, threading, time, ctypes, glob
from ctypes import wintypes
root = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
src = open(sys.argv[1] if len(sys.argv) > 1 else root + r"\installer.nsi", encoding="utf-8").read()
mk = glob.glob(os.environ["LOCALAPPDATA"] + r"\electron-builder\Cache\nsis-3.0.4.1\*\Bin\makensis.exe")[0]
os.environ["NSISDIR"] = os.path.dirname(os.path.dirname(mk))
work = tempfile.mkdtemp(prefix="dh-swap-")
inst = os.path.join(work, "DarkHub")
fun = src[src.index("; What is in folder $4 goes to folder $5"):src.index("\nSection\n")]
loop = src[src.index("  ; the version in use only steps aside"):src.index('  CreateShortcut "$SMPROGRAMS\\DarkHub.lnk"')]
extra = "\n".join(l for l in src.splitlines() if re.match(r"Var (?!OldDir|OldExe|OldUninstaller|Updating)", l))
nsi = f'''Unicode true
!include LogicLib.nsh
!include x64.nsh
Name t
OutFile "{work}\\t.exe"
RequestExecutionLevel user
SilentInstall silent
InstallDir "{inst}"
!define BUSY x
{extra}
!macro Close DIR SECONDS
  Sleep 50
!macroend
{fun}
Section
  SetOutPath "$TEMP"
{loop.replace('"$(BUSY)"', '"busy"')}
SectionEnd
'''
f = os.path.join(work, "t.nsi"); open(f, "w", encoding="utf-8-sig").write(nsi)
r = subprocess.run([mk, "/V2", f], capture_output=True, text=True)
if r.returncode: print(r.stdout, r.stderr); sys.exit(1)
k = ctypes.WinDLL("kernel32", use_last_error=True)
k.CreateFileW.restype = wintypes.HANDLE
k.CreateFileW.argtypes = [wintypes.LPCWSTR, wintypes.DWORD, wintypes.DWORD, ctypes.c_void_p, wintypes.DWORD, wintypes.DWORD, wintypes.HANDLE]
k.CloseHandle.argtypes = [wintypes.HANDLE]
def hold(p, share=1):
    h = k.CreateFileW(p, 0x80000000, share, None, 3, 0x02000000, None)
    return None if h in (None, wintypes.HANDLE(-1).value) else h
names = ["DarkHub.exe", "libEGL.dll", "resources\\x.dat", "zlast.txt"]
def fill(d, v):
    for n in names:
        p = os.path.join(d, n); os.makedirs(os.path.dirname(p), exist_ok=True); open(p, "w").write(v + " " + n)
def seen(d):
    got = {}
    for b, _, fs in os.walk(d):
        for n in fs: got[os.path.relpath(os.path.join(b, n), d)] = open(os.path.join(b, n)).read().split()[0]
    return got
def state():
    s = seen(inst)
    return sorted(set(s.values())), len(s) == len(names)
def run(name, before, old=True, want=None):
    for x in ("", ".new", ".old"): shutil.rmtree(inst + x, ignore_errors=True)
    if old: fill(inst, "old")
    fill(inst + ".new", "new")
    stop = threading.Event(); hs = []
    ts = [threading.Thread(target=b, args=(stop, hs)) for b in before]
    [t.start() for t in ts]; time.sleep(0.2)
    t0 = time.time(); p = subprocess.run([os.path.join(work, "t.exe")], cwd=work); secs = time.time() - t0
    stop.set(); [t.join() for t in ts]; [k.CloseHandle(h) for h in hs]
    s = state(); left = [x for x in (".new", ".old") if os.path.isdir(inst + x)]
    ok = s in want
    print(("ok  " if ok else "BAD ") + f"{name}: code {p.returncode}, {secs:.0f} s, here {s}, left {left}")
    return ok
whole = lambda v: ([v], True)
def folder(stop, hs):  # a program that works in the folder
    h = hold(inst, 3); assert h; stop.wait(); k.CloseHandle(h)
def held(path, secs, share=1):
    def f(stop, hs):
        h = hold(path, share); assert h, path; stop.wait(secs); k.CloseHandle(h)
    return f
def grab(path, text, secs, share=1):  # somebody opens it as soon as it is there
    def f(stop, hs):
        while not stop.is_set():
            h = hold(path, share)
            if h:
                try: good = open(path).read().startswith(text)
                except OSError: good = False
                if good: stop.wait(secs); k.CloseHandle(h); return
                k.CloseHandle(h)
            time.sleep(0.0005)
    return f
new, old = whole("new"), whole("old")
a = [
 run("nothing in the way", [], want=[new]),
 run("first time", [], old=False, want=[new]),
 run("a program works in the folder", [folder], want=[new]),
 run("the new one is being read for 3 s", [held(inst + r".new\libEGL.dll", 3)], want=[new]),
 run("the new one is held all the time", [held(inst + r".new\libEGL.dll", 200)], want=[old, new]),
 run("the old one is held all the time", [held(inst + r"\libEGL.dll", 200)], want=[old]),
 run("in the folder and the new one held all the time", [folder, held(inst + r".new\libEGL.dll", 200)], want=[old, new]),
 run("in the folder, the new one held, and the new program opened by an antivirus for 3 s", [folder, held(inst + r".new\libEGL.dll", 1.8), grab(inst + r"\DarkHub.exe", "new", 3)], want=[old, new]),
 run("the same, for good", [folder, held(inst + r".new\libEGL.dll", 200), grab(inst + r"\DarkHub.exe", "new", 9)], want=[old, new]),
 run("nothing here (Electron already left) and the new one held all the time", [held(inst + r".new\libEGL.dll", 200)], old=False, want=[new]),
 run("the old one grabbed when it steps aside", [held(inst + r".new\libEGL.dll", 200), grab(inst + r".old\zlast.txt", "old", 12)], want=[old, new]),
]
shutil.rmtree(work, ignore_errors=True)
print(sum(a), "of", len(a))
sys.exit(sum(a) != len(a))
