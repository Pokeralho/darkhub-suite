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
- Slow work goes in `ui::Job` or a thread, never in `show`. `show` runs up to 60x/s: no disk, registry or process there. Only ask for repaints while something moves.
- Prefer Win32/registry to PowerShell. When PowerShell is right (WMI, cmdlets), use `proc::ps` with `proc::ps_quote` on every value. Programs get argument lists, never a shell string.
- Administrator: `ui::admin_gate(ui, t, "<page id>")` offers to reopen elevated; code that changes the system just checks `sys::elevated()`. No other elevation route.
- Shipped programs/files: `sys::bundled("electron/services/X.exe")`. The existing C#/C++ helpers may be used as they are when Rust would not improve them; replace the ones that are simple. Never rebuild or replace shipped binaries.
- Downloads of anything that runs: published SHA-256 through `web::download`, or a checked Authenticode signature, before it runs.
- User data (vault, library, backups...): `settings::load/save`, secrets with `sys::protect` or the format's own cipher. When the Electron edition has data for the feature (`settings::electron_dir()`), offer/perform a one-time read-only import; never write there.
- Every change to the system records how to undo it *before* applying, and has an undo in the screen.
- Destructive or irreversible: `ui::confirm` saying exactly what and how much.
- Untrusted input (files, network, IPC) is validated at the edge; no panics on it (`unwrap` only where it cannot fail).
- Features only for DarkOS check `sys::is_darkos()` and explain themselves elsewhere. Out of scope, never add: Steam Lua, SteamUnlocker, Goldberg, Steamless.

## Screen

- Texts: `cx.t.t("existing.key")` when the catalogue has it (`core/assets/i18n/*.json`, both languages), else `cx.t.tx("pt", "en")`. pt-BR has proper accents. No emoji, no em dash, plain words that say what happens.
- `ui::title` first, one `ui::primary` per view, `ui::card` for groups, colour only for state, icons only from `core/assets/icons.json`. Simple by default, advanced options folded (`ui::fold`).
- Controls come from `ui` (`check`, `radio`, `pick`, `choice`, `combo`, `fold`, `small`, `icon_button`, `spinner`), not from egui: they carry the look and the movement.
- Movement lives in `core/src/motion.rs`: under 0.3 s, easing out, interruptible, nothing drawn at rest. It says where something came from or answers a click; it never delays one. Off in tests and pictures, only fades when Windows' animation effects are off. To see it frame by frame in a development build: `DARKHUB_FILM="click:110,425;key:Escape" DarkHub --shot home out.png 3`.
- Keyboard and screen readers: real widgets with labels; custom painted ones need `widget_info`.

## Safety on this PC (absolute)

This is the owner's daily machine. While developing and testing NEVER: apply tweaks, write the real registry (a test key `HKCU\Software\DarkHubNativeTest<pid>` that the test deletes is fine), change power plans, services, tasks, drivers, DNS, firewall or Defender; install or uninstall software; ask for elevation; inject into processes; send input to other windows; touch real games, saves, vaults, disks or partitions; kill processes you did not start; upload anything; bypass bot detection; put personal data in requests. Reading is fine. Test writes only in your own temp folder. Test destructive logic as pure functions or on temp files. No git commits, no branch changes, no `git stash`/`checkout`. Do not start long-lived servers or open windows, except `--shot`.

## Check

Several people build in the same workspace, sharing `rust/target`: always `-p`, wait for cargo's lock, never `cargo clean`, never `--release`, and do not delete `target`.

```
cargo test -p dh_<area>            # must pass, no warnings
cargo run -p dh_<area> --example shot_<area> -- <page> <abs png> <seconds> [tab]   # only your area; then look at the picture (DARKHUB_EN=1 for English)
```

- `--profile quick`: optimised like release without LTO, for trying the app. Use a `CARGO_TARGET_DIR` of your own when others build.
- `patches/eframe`: copy of 0.38.1 with two changes marked "DarkHub" in `glow_integration.rs` (ANGLE where Windows has no OpenGL 2; clicks after a dialog without moving the mouse). Take them along when updating egui.
- Tests that change Windows: `#[ignore]`, name `vm_*`, first line `dh_core::sys::only_in_vm();`.

Do not build `app`: another area may be half written. Every parser, format, plan and state change leaves a small test; whole-screen tests with `egui_kittest` where a flow matters (see `app/src/app.rs`). Compare readings with a second source.

## Report

End with: what is ported per page, what is missing or different and why, bugs fixed relative to Electron, what was not verified. Be exact: "written but never run" is not "works".
