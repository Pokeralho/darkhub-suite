# App and core

Files: `rust/app`, `rust/core`. Cycle 1 started on 2026-12-29, over 1.2.0.

| Function | How it was tested | Result | What changed |
|---|---|---|---|
| All 61 pages open | `--shot` of each one with its own data folder, 6 s each | ok | Exit code 0, no hang, no cut text at 1366x820 |
| Answer of a button (`ui::notice`) | Test with a long page: button at the end, notice at the top | fixed | The answer came up out of sight. Now it also shows for a few seconds over the end of the page; what was already there and progress that changes all the time do not |
| Settings: "Take to another PC" | Test of the pack and of what stays on the PC | improved | The look of the desktop, print shortcuts, DarkHub Files and the autoclicker go too. Not the switches that start something, folders, monitors, links, or sending by itself |
| Record of slow moments (`slow.log`) | Read in the owner's log: "drawing" was of the frame before | fixed | It says how long the slow frame itself took |
| Numbers and sizes (`i18n::num`, `bytes`) | Unit test | fixed | "-0" is "0"; 1,048,570 bytes is "1.0 MB" and not "1,024 KB" |
| Single instance and orders of the desktop menus | Read | open | Two orders within the same frame: the second replaces the first. Nobody clicks that fast |
| Files of preferences (`settings`) | Read, unit tests | ok | A file in use is not replaced; a broken one is kept aside; the write is atomic |
| Programs started for the person (`user`, `proc`) | Read, unit tests | ok | Without the rights of DarkHub; pipes, groups and time limits end what they started |
| Start with Windows (`autostart`) | Read, unit tests | VM | Task and list in a real logon |
| Downloads (`web`) | Read, unit tests | ok | Continue, hash, limit of size, cancel |
| Sensors, drives, parts | Read, unit tests, pictures | ok | |
| Back and forward (side buttons of the mouse, Alt+Left, Alt+Right, Escape) | Test of who takes the press first; filmed: Tools, Converter, back, back, forward | improved | They did nothing outside a few pages. The page goes back first, and then the window goes to the page before |
| Search of tools by keyboard | Filmed: text, arrow down, Enter | fixed | The arrow did not leave the field, and then skipped a line. It goes to the next one, and the keyboard is not left on another tool after opening |
| Order left by another start (`read_link`) | Test with an old file | fixed | An order that nobody took waited for the next click, even days later. After 60 s it is not taken |
| Count of crashes and freezes in Settings | Read in a real log | fixed | Each line of a crash counted as another crash |
| Preferences file | Pictures pt and en | fixed | Its name is in the language of the person; "Reabrir agora" is beside the answer |
| All 61 pages at 960x600 in English | Pictures, looked at one by one | ok | What was wrong went to each area |
| Search fields of every page (`ui::search`) | Test: Escape clears and keeps the keyboard, the second one goes on | improved, whole suite pending | Escape left the text there and took the keyboard away |
| Guide | Filmed: section, card, back with the side button, nothing found | ok | Going back keeps the section that was chosen |
| Welcome | Pictures at 960x600 and 1366x820 | fixed, picture pending | The six areas never showed: the line was limited to 1120 and six of them need 1200 |
| Installer (`rust/setup`) | Read whole; tests | improved | An older installer over a newer DarkHub says so, and a failure with only a code has words |
| Texts (all pairs in the source, pt and en) | Script: placeholders, accents, language, punctuation, repeated words | ok | |
| Two tests that failed with the PC at its limit | `a_new_macro_keeps_the_one_before`, `a_line_being_redrawn_is_a_sign_of_life` | more time given, to repeat | The program did not change |
| Data folder of the tests | Renamed copy of a test program run by hand, twice the name rule | fixed | A test with a name of its own wrote over the real `desk.json` of the owner on 2026-12-30: a debug build now only gets the real folder with the name of one of the programs |

## Round 2

2026-12-30. The whole diff of round 1 was read again, then what round 1 left as read, pending or open.

| Function | How it was tested | Result | What changed |
|---|---|---|---|
| Preferences: saving while an antivirus or a backup reads the file | `a_change_waits_for_who_reads_the_file` (failed before) | fixed | The change was lost without a word. The write tries again for half a second |
| Preferences: DarkHub, the desktop and DarkHub Files saving the same file | `two_that_write_at_once_do_not_mix` (failed before) | fixed | Both used the same temporary file. Each write has its own |
| Preferences: reading right after a change | `what_was_just_changed_is_what_is_read` (failed before) | fixed | Who read before the late write got the old value, and could save it over the new one |
| Preferences: damaged file that cannot be put aside | `a_damaged_file_that_cannot_go_aside_is_not_replaced` (failed before) | fixed | It was replaced by the defaults. Now it is left alone |
| Preferences: one value of another version in the file | `one_value_that_is_not_known_does_not_take_the_others` (failed before) | fixed | One unknown value threw all the others away. Each one that is understood stays |
| Preferences from another PC (`carry`) | `preferences_go_to_another_pc_and_the_rest_stays` with a file held by another program; `what_is_of_the_pc_neither_goes_nor_comes` | fixed | A file in use was taken for one that is not there, and replaced with no copy of the one before. The path of the person's own video no longer goes to another PC |
| Update: change of the old version for the new one (`installer.nsi`) | `python rust/setup/swap.py`: the code cut from the real file, 11 cases of files held by others, in a temporary folder | fixed | 8 of 11 before, 11 of 11 now. In 3 of them the PC was left with half a DarkHub, with none, or with it only in `DarkHub.old`. The old version is only deleted when the new one is whole, and goes back when it is not |
| Update: no room on the disk (`engine::pass_on`) | Read only: a test would open the real program | read only | DarkHub had closed to be updated and nobody opened it again. Now it opens, as `installer.nsi` already did when it fails |
| The whole `installer.nsi` | Compiled with makensis, never run | ok | No warnings |
| Installer: nine scenes, 960x540 and 1120x700, pt and en | `DarkHub-Setup.exe --shot`, looked at one by one | fixed | The "?" beside "Licence" did nothing: `kit::page` only shows it where there is a guide. Test: `a_title_only_offers_the_guide_where_there_is_one` |
| Menu at the smallest window (960x540) | Pictures of all pages, and five again after the fix | fixed | The search was drawn over "Online". The sections shrink until all of them fit |
| Welcome, the six areas at 1366x820 and 1280x720 | Pictures pt and en, before and after | fixed | Round 1 had broken 1280x720: "Online" fell alone to a second line, beside the buttons, because the gaps were not counted. The lines of Hardware (en, pt) and System (pt) were cut: shorter words |
| Anteiku at 960x540 | Pictures pt and en, before and after | fixed | The line at the top was cut before saying that the payment opens in the browser: shorter words |
| All 61 pages, 1366x820 and 960x540, pt and en | 244 pictures looked at one by one, and most of the pages at 960x1900 to see the end of them | ok | No hang and no error code. What is wrong in other areas is in the list below |
| Back, forward, Escape, search, answers out of sight (diff of round 1) | Read as a hostile reviewer; tests of `kit` and `ui` | ok | Nothing to change |
| Orders of the desktop menus, first run, history, links, tour, icons | Read | read only | One order that is more than 60 s old stays in its file: harmless, the next one replaces it |
| Single instance: two orders at once | Read | open | As in round 1: only two clicks within the same frame |
| Tests and the owner's folder | Read | ok | A debug or quick test never gets it. Only a **release** test program renamed by hand would: do not rename them |
| Whole suites | `cargo test -p dh_core --lib`, `-p darkhub`, `-p darkhub_setup` | ok | 100, 17 and 9 passed, 0 failed. Three are ignored: the one of the VM, one that needs the internet, and `what_can_be_clicked_answers_to_the_mouse`, by hand. The list of texts was made again. This also closes what round 1 left pending (search, `a_line_being_redrawn_is_a_sign_of_life`) |

### Seen in the pictures, in other areas

- System, `rust/crates/system/src/crashes_page.rs:148, 182, 202`: dates day/month also in English ("02/12" reads as February 12). Use `t.tx("%d/%m", "%m/%d")` and `t.tx("%d/%m/%Y %H:%M", "%Y-%m-%d %H:%M")`, as other pages do.
- System, `rust/crates/system/src/turnoff.rs:249`: before anything is scheduled the card says "O PC desliga hoje às 08:36". Say "Se marcar, o PC desliga hoje às" / "If you schedule it, the PC turns off today at".
- Tools, `rust/crates/tools/src/devtools.rs:208`: at 1366 in Portuguese "Link ou texto para ler com o celul...". Say "Link ou texto para o celular ler".
- Network, Kakugan in English: names and lines of the plans in Portuguese. They seem to come from the server (not checked in the code).
- Devices, USB ports at 1366 in English: "Keyboard and mouse 480 Mb/s" loses its "500 mA".
- Desktop, `rust/crates/desk/src/engine.rs:211` (`wake`), read and not proven: with the desktop already on, preferences brought from a file are not seen until something else changes. `tell(h, files::RELOAD)`.

### Only in the virtual machine

- `vm_admin_dir_is_made_kept_and_refused` (`dh_core`, ignored): the folder of the administrator is made, kept, and refused when somebody else made it.
- Update over an installed version; the same with a file of `C:\Program Files\DarkHub` held open; from the Electron edition; with the disk full and `--force-run`: a whole DarkHub is left every time, and it opens.
- Uninstall: the folder, the shortcut and the start with Windows go; `%APPDATA%\DarkHub Native` stays.
- Start with Windows after a real logon.

### Ideas for the owner

- The English is British in some texts ("colour", "catalogue") and American in others ("optimizer", "analyze"). Choose one.

## Cycle 2, 2026-12-31

| Function | How it was tested | Result | What changed |
|---|---|---|---|
| Preferences from another PC: clips | `what_is_of_the_pc_neither_goes_nor_comes` (extended) | fixed | A file from another PC could turn on the constant recording of the screen and open the microphone. Folder, monitor, constant recording, watching of games and microphone stay as they are on this PC |
| Preferences from another PC: maintenance | The same test | fixed | "Install the updates by itself" and the accepted terms came along. They do not travel any more |
| Guide: home, presets, settings | Each text read against the code | fixed | It said that security cannot undo the real-time check, and it can. "Free memory" now says that a minimized game is left alone |
| Guide: games, hardware, online, tools | Each text read, numbers compared with the constants in the code | ok | Not confirmed in the code: the 5 passwords kept in the history, the stress test of 1 to 30 minutes, the 3 repetitions of the quick benchmark, the 8 profiles of the graphics card, the 10 MB of Discord |
| Guide page, welcome, settings | Pictures pt and en | ok | 54 tools and 568 functions, the same in both |
| Presets and extensions | Pictures pt and en only | ok | Its code is in the network crate and was not read in this cycle |
| Update, start with Windows, single instance, preferences file | Read, tests | ok | Nothing to change |
| Leftovers of round 2 | Pictures and code | ok | Closed: dates in English, "O PC desliga hoje", the QR code text, the desktop that did not read preferences brought from a file (read only) |
| Installer | Read; pictures of eight scenes at 1366x820, each in one language; nothing was installed | ok | Nothing cut. It recognised the 1.2.0 of this PC and offered to update |
| Whole suites | `cargo test -p dh_core --lib`, `-p darkhub`, `-p darkhub_setup` | open | 118 and 9 passed. In `darkhub` 16 passed and 1 failed: `the_template_has_every_text`, because texts changed and `template.json` is made again only by the coordinator (`DH_UPDATE=1 cargo test -p darkhub the_template`) |

For the VM, none of it run in this cycle: bring a preferences file made with clips recording all the time and the microphone on. After it the clips page shows both as they were. The list "Only in the virtual machine" above is still not run.

## Cycle 3, second look, 2026-12-31

| What | How it was looked at | State | Note |
|---|---|---|---|
| Tests that started `DarkHub.HwSensors.exe` (`lhm::Client::start`) | `a_page_under_test_starts_no_helper` | fixed | A page under test starts no helper. `helper_answers_and_stops` still does, because it is what it tests. The hardware crate passes without the helper: 262 passed, 28 ignored |
| DarkHub at rest | `DARKHUB_REST=1` with `--shot` in a test build and its own data folder: draws only when the page asks. One minute, measured by process | ok | Home: 1.11 s of processor in 60 s (1.9% of one core), 165 MB in use, 177 MB private. Cleaner: 0.69 s (1.2%), 149 MB. The sensors helper: 1.1 s (1.8%), 66 MB. The same home drawing all the time: 42.6 s (71%). The PC was busy with other builds, and `--shot` does not start the work behind the pages (real time, clips, maintenance): the real cost with those on is higher |
| Proxy of Windows (`web::proxy`), account at the desktop (`user::at_desktop`), preferences from another PC, welcome | Diff read, tests | ok | Nothing to change |
| Test `the_proxy_of_windows` (`web.rs`) | It failed in 5 runs of 6 here; after the change the whole library passes | fixed | The test read the request once, and it may come in pieces. The product was right |
| Installer (`rust/setup`) | No diff; its tests | ok |  |
| Whole suites | `cargo test -p dh_core -p darkhub -p darkhub_setup` | open | `dh_core` 119 passed, 3 ignored. `darkhub_setup` 9 passed. `darkhub` 16 passed, 1 failed, 1 ignored: `the_template_has_every_text`, because texts changed and only the coordinator makes `template.json` again |
