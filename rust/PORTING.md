# Porting a DarkHub screen to Rust

The owner wants all of DarkHub in native Rust (egui 0.38), polished: fix what was wrong in the Electron edition while porting, do not copy bugs. The Electron edition (`../electron`, `../src`) stays untouched and working; it is the specification.

## Layout

- `core` (`dh_core`): theme, texts, widgets, sensors, settings, processes, HTTPS. Read `core/src/{lib,ui,proc,sys,web,settings,i18n,theme}.rs` first: use what is there.
- `crates/<area>`: one crate per area, its pages listed in `src/lib.rs` `pages()` with the menu id from `core/src/nav.rs`. A page becomes available in the menu just by being listed.
- `app`: window, menu, home, settings. Kept by the coordinator.
- Existing Rust engines (`../native_cleaner`, `native_disk`, `native_sysops`, `native_gpubench`, `native_pacer`): turn into `lib` + thin `main` like `native_cleaner` and link them, same behaviour.

Edit only your crate (and the native engine assigned to you). Need something in `core`? A small generic helper may be *added* to the end of the right core file with a surgical edit; never change what exists there, never touch `app`, other crates, or the Electron code. Add dependencies to your own crate's Cargo.toml (workspace ones with `.workspace = true`).

## Find the specification fast

From the repo root: `docs/map/FEATURES.md` (screen -> IPC -> service with lines), `docs/map/CATALOG.md` (optimizer items), `npm run map:find -- <term>`, `graphify explain "<Name>"`. Do not sweep the project with broad greps.

## Code

- Smallest code that does the whole job: std, then Win32 (`windows`), then an existing workspace dependency, then a well-known crate. No abstractions for later. Comment only the why. A shortcut with a limit gets `// shortcut: <limit>, <when to upgrade>`.
- Real behaviour only: no simulated values, no success message before checking the result, no swallowed error the user should know about. What cannot be read shows `--`.
- Slow work goes in `ui::Job` (one answer) or `work::Stream` (each piece as soon as it is known), never in `show`. `show` runs up to 60x/s: no disk, registry, process, service or WMI there, not even once "because it is fast". Only ask for repaints while something moves; a thread asks with `ctx.request_repaint_of(ViewportId::ROOT)`.
- `Stream::died()` (and `Some(Err(()))` of a `Job`) says that the thread broke: ask it before saving a result or saying that nothing was found. A page that panics is not called again until the person asks, and then it is the same object: leave its state valid.
- A page never waits for its slowest source: what is known is on screen, and what is being read again keeps its last value. Heavy reading (thousands of files) uses `work::each` with 2 to 4 threads, which give way to the window and to games.
- No lock is held while waiting, reading or writing: the window needs it in the next frame. Copy what you need, let go, then work.
- Windows to choose files: `ui::Ask` (`self.ask.open(ctx, |d| d.pick_file())`, then `if let Some(f) = self.ask.poll()` in `show`). Never `rfd` directly.
- Prefer Win32/registry to PowerShell. When PowerShell is right (WMI, cmdlets), use `proc::ps` with `proc::ps_quote` on every value; when it needs its own `Command`, `proc::powershell()`. Programs get argument lists, never a shell string.
- DarkHub always runs as administrator: no question, no "reopen as administrator", no `sys::elevated()` in a page. The other side of it: what the person opens must not be administrator. Links, files and folders open with `sys::open_*`, which return at once and tell the person when Windows refused (`open_and_wait` is for a thread that decides by the answer); games and programs of the person with `user::launch`; tools that read files or pages from outside (yt-dlp, ffmpeg, ExifTool, their own scripts) with `proc::for_user`. Programs of Windows by their full path, never by a name that `PATH` resolves. What DarkHub will later run or trust as administrator lives in `sys::admin_dir(name)`, not in the folder of the person.
- A page that changes something only while it is in use gives it back in `Page::close` (up to nine seconds, on its own thread; a wait in `Drop` holds the others) and at the next start.
- Shipped programs/files: `sys::bundled("electron/services/X.exe")`. The existing C#/C++ helpers may be used as they are when Rust would not improve them; replace the ones that are simple. Never rebuild or replace shipped binaries.
- Downloads of anything that runs: published SHA-256 through `web::download`, or a checked Authenticode signature, before it runs.
- User data (vault, library, backups...): `settings::load/save`, secrets with `sys::protect` or the format's own cipher. When the Electron edition has data for the feature (`settings::electron_dir()`), offer/perform a one-time read-only import; never write there.
- Every change to the system records how to undo it *before* applying, and has an undo in the screen.
- Destructive or irreversible: `ui::confirm` saying exactly what and how much.
- Untrusted input (files, network, IPC) is validated at the edge; no panics on it (`unwrap` only where it cannot fail).
- Features only for DarkOS check `sys::is_darkos()` and explain themselves elsewhere. Out of scope, never add: Steam Lua, SteamUnlocker, Goldberg, Steamless.

## Screen

The look comes from the services of the owner (Kakugan, Juuzou, Susuya, Anteiku, RizeTune), which are inspired by Tokyo Ghoul: black, ivory, and one red iris that wakes up. It must look drawn by somebody, not assembled from a library.

- **Icons are DarkHub's own**: `core/assets/icons-drawn.py`, built by `python core/assets/icons.py` (`icons.py <sheet.png> [names]` paints a sheet to look at). Never a set from the internet, never a letter or a symbol of a font. Their grammar: heavy black-on-light shapes on a 24 grid, one corner cut, one needle or stitch, and a part marked as the iris, which turns red (`P.iris`) under the mouse or when chosen. A page uses the icon of its tool (`ui::here`); a new one is asked from the coordinator, with what it is for.
- **Show, do not write.** A choice is a row of tiles with an icon, a state is a badge, a quantity is a ring or a bar, a time is a chart. A page opens with at most one line of explanation; the rest goes behind `ui::tip` or appears where it is needed. If a paragraph is needed to use it, change the control.
- **Pieces of a page**, all in `core/src/kit.rs` and reached as `ui::`: `head` (always first: icon, name, line of the menu and the actions at the right), `side` for a page with parts, `grid`/`spans` of `tile`, `metric`, `dial`, `dial_tall`; lists with `row` (inside, `at_right` first, then `glyph` and `lines`), `setting` with `switch` for what takes effect at once, `badge`, `ring`, `drop_zone`, `search`, `more`, `tip`, `keys`, `play` (the big button of a page that starts something), `dock` (main actions of a long page, always in sight; call it last), and the three states: `skeleton`/`waiting` while it loads, in the shape of what comes, `empty` with the way out, and the error with "try again".
- **Colour**: a tint (`Section::tint`, `theme::part::*`) only in icons, light, bars and lines, never in text or as a fill behind it. `P.ok`, `P.warn`, `P.bad` only for state, always with a word or an icon. `P.iris` only for decoration that wakes up, never for state.
- **Charts** come from `core/src/chart.rs` (`live`, `band`, `spark`): one axis, a line without corners, the value under the mouse.
- One `ui::primary` (or `play`) per view. Destructive in `ui::danger`, far from it.
- Everything that can be clicked answers to the mouse: a lighter body and the hand. That comes for free from the controls of `ui`; a custom one takes `ui::surface` or fills with `P.raised` and calls `motion::on`.
- Controls come from `ui` (`check`, `radio`, `pick`, `choice`, `tabs`, `combo`, `fold`, `small`, `icon_button`, `spinner`), not from egui. A button is not left disabled while something is read: the click waits with a spinner, reads again and then acts. Disabled ones say why (`on_disabled_hover_text`).
- Texts: `cx.t.t("existing.key")` when the catalogue has it (`core/assets/i18n/*.json`, both languages), else `cx.t.tx("pt", "en")`. pt-BR has proper accents. No emoji, no em dash, plain words that say what happens. A thread takes `cx.t.clone()`, or `settings::lang()` when it has no screen.
- Movement lives in `core/src/motion.rs`: under 0.3 s, easing out, interruptible, nothing drawn at rest. It says where something came from or answers a click; it never delays one, and a keyboard action never waits for it. Off in tests and pictures, only fades when Windows' animation effects are off.
- Keyboard and screen readers: real widgets with labels; custom painted ones need `widget_info`.
- From another page or thread: `nav::go_to(cx, page, tab)`, `nav::call(page, tab)`; a warning for the home page: `nav::note`.

## Safety on this PC (absolute)

This is the owner's daily machine. While developing and testing NEVER: apply tweaks, write the real registry (a test key `HKCU\Software\DarkHubNativeTest<pid>` that the test deletes is fine), change power plans, services, tasks, drivers, DNS, firewall or Defender; install or uninstall software; ask for elevation; inject into processes; send input to other windows; touch real games, saves, vaults, disks or partitions; kill processes you did not start; upload anything; bypass bot detection; put personal data in requests. Reading is fine. Test writes only in your own temp folder. Test destructive logic as pure functions or on temp files. No git commits, no branch changes, no `git stash`/`checkout`. Do not start long-lived servers or open windows, except `--shot`.

## Check

```
cargo test -p darkhub -p dh_<area> --lib        # must pass, no warnings; with `-p darkhub` the libraries are built once for everybody
cargo build -p darkhub                          # then look at every page you touched, in every state you can reach:
target/debug/DarkHub.exe --shot <page or section> <abs png> <seconds> [tab]     # 1366x820, or DARKHUB_SIZE=960x600; DARKHUB_EN=1 for English
```

- `--shot` never shows its window nor takes the keyboard. `cargo test -p darkhub the_template` with `DH_UPDATE=1` rewrites the template of translators after texts change.
- To see it move, with a development build: `DARKHUB_FILM="wait:2;click:110,425;key:Escape" DarkHub --shot home out.png 3`, one picture per frame. Without `--shot` the film runs in a real window, prints every frame that took long and, at the end, a table with the times of each page (`page:<id>` opens a page, `idle:<s>` measures it at rest).
- `--profile quick`: optimised like release without LTO, for trying the app. Use a `CARGO_TARGET_DIR` of your own when others build. Never `cargo clean`.
- `patches/eframe`: copy of 0.38.1 with the changes marked "DarkHub" in `glow_integration.rs` (ANGLE where Windows has no OpenGL 2; clicks after a dialog without moving the mouse; no pass while the window is hidden in the notification area: only `App::logic` runs). Take them along when updating egui.
- Tests that change Windows: `#[ignore]`, name `vm_*`, first line `dh_core::sys::only_in_vm();`.

Every parser, format, plan and state change leaves a small test; whole-screen tests with `egui_kittest` where a flow matters (see `app/src/app.rs`). Compare readings with a second source.

## Report

End with: what is ported per page, what is missing or different and why, bugs fixed relative to Electron, what was not verified. Be exact: "written but never run" is not "works".
