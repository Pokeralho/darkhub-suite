# desk-engine: `rust/desk/engine` (`DarkHubDesk.exe`)

Round 1, 2026-12-29 and 30. On the owner's PC only what is off the screen was run: `picture`, `cost`, `card` and the tests, always with a temporary data folder. The guard, the shell, the hooks and the code of the Windows bar were NOT run: what only they can prove is `VM` below, with the steps, or `read only`.

`VM` n is step n of the list for the virtual machine at the end; "changed and not proven" is code that was corrected and that no test or picture reaches.

"Matrix" is the test `everything_has_a_place_of_its_own_on_every_monitor`: 12 monitors (2560x1440 at 100 and 150 %, 1080x1920 at 100, 125 and 200 %, 1366x768 at 100 and 150 %, 1280x720 at 100, 150 and 200 %, 3440x1440, 3840x2160 at 200 %), 3 profiles, 7 customizations with the sizes at both ends, and 0 to 60 programs open. "Pictures" were taken with `picture` and looked at.

## Bar

| Function | How it was tested | Result | What changed |
|---|---|---|---|
| Bar with many programs open (`groups`, `item`, `rest`) | Matrix with 60 programs; pictures `many` | fixed | The programs that did not fit were drawn under the clock and the tray. They now wait behind a "Mais programas" button that lists them |
| Name of the window, profiles, clock, date, network, volume, bell | Pictures pt and en, matrix | ok | |
| Media on the bar, with a long title | Picture `long`; test with long names in other letters | ok | |
| Media: no song, or the media service starts after us, or it ends | `empty` picture; the thread was read | read only, changed and not proven | It asked once and never again: a Desk that started before the service had no player until the next start |
| Buttons of the player while the words are looked for | Read only | `VM` 6, changed and not proven | The search on the network held the thread that answers play, pause and next |
| Battery: none, 7 %, charging | Test `a_pc_with_nothing_to_tell_and_one_with_long_names` | improved | Its tooltip says the percentage |
| Processor reading | Read only | read only, changed and not proven | It could write "-0%" and wrap when the counter went back |
| Network and recycle bin readings (`feed::pc`) | Read only; leak test does not cover it | read only, changed and not proven | They ran on the window's thread, where a sleeping disk stops the whole bar. They run in the reading thread, every 5 s |
| Height 0.8 and 1.5, at the top, programs in the middle, pieces hidden, transparent and opaque, 12 hours | Pictures of the 4 customizations, matrix | ok | |
| Wheel on the volume with a touchpad (`steps`) | Test `a_touchpad_turns_little_by_little` | fixed | Each small movement counted as a whole step: the volume jumped |
| Tray (`tray.rs`) | Read only | `VM` 7 | |

## Dock

| Function | How it was tested | Result | What changed |
|---|---|---|---|
| Many programs (`fit`) | Matrix with 60 programs, pictures at 1080x1920 | fixed | It went off a narrow monitor. The icons shrink to 26 at the least and the rest waits behind "Mais programas" |
| Magnify and tooltip | Pictures `hover` at 100, 125 and 200 %, growth 1.0 and 1.8 | ok | `picture hover` pointed at the wrong icon at sizes that are not the default: fixed in the command |
| Menu of a program: open again, pin, close, close all, end | Test `a_menu_goes_on_with_the_program_it_was_opened_for` | fixed | The lines kept the POSITION of the program. If another one closed while the menu was open, "Encerrar" ended a different program |
| Program that calls the person (`HSHELL_FLASH`) | Test `who_calls_and_a_processor_at_rest` | improved, `VM` 8 | A dot in the colour of the theme until its window comes to the front |
| Previews of the windows (`Pop::windows`, `thumb`) | Test `the_windows_of_a_program_are_all_there`, 1 to 40 windows on the 12 monitors; picture `windows` | fixed | Many windows made a panel wider than the monitor. They go in rows; when not even that fits, a list with "e mais N". The live picture itself is `VM` 8 |
| Store programs (`apps::Open::look`) | Read only | `VM` 8, changed and not proven | One seen before Windows knew whose it was stayed for ever as "ApplicationFrameHost" |
| Name "Explorador de Arquivos" | Test `who_calls...` | fixed | Any program with "explorer" in its name got it |
| Dock that hides (`wave_of`) | Read only | `VM` 8 | |
| Button pressed on one place and let go on another; capture lost | Read only | `VM` 8, changed and not proven | Letting go over another button pressed that one, and a lost capture left the button held |

## Start menu

| Function | How it was tested | Result | What changed |
|---|---|---|---|
| Size on small monitors | Test `the_start_menu_fits_and_is_never_empty`; pictures at 1280x720 200 % and 1080x1920 200 % | fixed | At 1280x720 200 % it had no program at all and said "Lendo os programas" for ever. At 1080x1920 200 % it was cut at the right |
| All programs, scrolling to the last | Same test: every program is reached | ok | |
| Search with accents, with nothing found, very long | Same test, pictures | fixed | Long text ran out of the field: now its end is shown |
| Keyboard: arrows, Enter, Esc, Tab, Shift+Tab, Home, End, PageUp, PageDown | Read only | `VM` 9, changed and not proven | The last five did nothing |
| Foot: person, folders, power | Pictures; test with a long name | fixed | A long user name pushed the power button out |
| Usage order, `rot13`, search order, commands | Tests of `start.rs` that were there | ok | |

## Widgets and clock

| Function | How it was tested | Result | What changed |
|---|---|---|---|
| Place of each one (`place`) | Matrix: nothing outside the monitor, nothing over another | fixed | Three cases: player and words over the side widgets; the two sides over each other at 1080x1920 200 %; widgets at 140 % wider than that monitor |
| Player beside the ring or without words when there is no room | Pictures 1366x768 at 125 and 150 % | fixed | The words were written over the ring |
| Repositories, ports, copied, this PC, card, keep playing, last session: full, empty, long names | Pictures `empty`, test with long names and other letters | ok | The long name of a card is shortened |
| No graphics card, no battery, no network, no song | Picture `empty` | ok | Each says why it is empty |
| Date inside a small ring (`date`) | Test `the_day_stays_inside_the_ring`: every day and month, pt and en | fixed | With the ring at 60 % the date was written over the ring: there it is the short one |
| Biggest ring and biggest widgets together on 1366x768 | Picture | open | The player covers the last few pixels of the ring. Both are at their maximum, by choice of the person |
| Ring at the side of a monitor | Matrix with places 0.1 and 0.9; pictures at 1080x1920 and 1366x768 | fixed | The hour was cut at the edge of a portrait monitor, and its window went over the one beside it. The hour is now whole in the part of the ring that shows |
| Looking for repositories (`repositories`) | Test `this_repository_is_read`, which failed once with the disk busy | fixed | It went to the bottom of one folder before the next one, and its 4 s ended there. The near folders come first |
| Covers of games and songs | Read only | `VM` 6, changed and not proven | They were opened on the window's thread. A cover that failed is tried again after 60 s |

## Menus of the desktop and of game mode

| Function | How it was tested | Result | What changed |
|---|---|---|---|
| Size and place of the menu and of every menu out of it | Test `menus_fit_and_say_everything`: 12 monitors, 3 places of the mouse, 14 and 38 lines of other programs, 30 in one of them; pictures | fixed | At 150 % on 1366x768 the last lines were below the monitor and could not be clicked. Lines get closer, then go in columns |
| Text under the menu | Pictures | fixed | The hour of the ring could be read through it |
| Keyboard: Home and End | Read only | `VM` 9, changed and not proven | |
| Every entry opens the right thing | Read only | `VM` 9 | |
| Order of the lines of Windows, names of new files | Tests of `desktop.rs` that were there | ok | |
| Monitors one over the other (`nearest`) | Test `monitors_one_over_the_other` | fixed | Only the horizontal place counted: the menu opened on the wrong monitor |
| Helper that reads the menu of Windows (`programs`) | Processes of the owner looked at, code read | `VM` 9 | Six helpers of 20:30 to 20:37 on the 29th were still there at 01:00, one thread each, about 49 MB. They are of a build older than 1.2.0, which ends them by force (`programs()` in `desktop.rs`). In the machine: after 20 menus none is left |
| Watching the mouse for the menu (`watch`) | Read only | read only, changed and not proven | 3 looks a second and not 12 when nobody asks for the menu |
| `desktop::set` | Read only: it writes to the guard that runs, which is the owner's | read only, changed and not proven | See the corrupted file below |

## Guard, files, wallpaper

| Function | How it was tested | Result | What changed |
|---|---|---|---|
| `desk.json` cut in half, empty or with zeros (`Home::read`) | Test `a_broken_file_is_not_an_empty_one` | fixed, `VM` 1 | It counted as "nothing chosen": the Desk turned itself off, and the next change in a menu wrote the defaults over what the person had |
| `desk.json` with values out of the limits or unknown | Pictures with ring 99, bar -4, size "x", place [7, -3], layout that does not exist | ok | Each goes to its limit or default |
| Missing theme, theme name with `..` | `picture` with one that does not exist; test | ok | It says which folder is missing |
| Theme with a broken shader | Test of `draw.rs` that was there | ok | 3 falls turn the Desk off: see the ideas |
| Turned off and on in a hurry; two copies | Read only | `VM` 2, changed and not proven | The page found the old one, which was ending, and no new one opened: the Desk stayed off with the switch on |
| Change made while the guard is busy | Read only | `VM` 2, changed and not proven | It was lost |
| Error on the page after the theme came back | Read only | `VM` 1, changed and not proven | It stayed there |
| Game in front (`win::Games`) | Read only | `VM` 5, changed and not proven | A game opened for the first time was "not a game" until the Desk was started again |
| Shell of the owner missing | Processes looked at, nothing touched | open | The guard (3940) and the scene (32484) run; the shell (31068) was there earlier in the night and at 01:00 was not. No crash in the log of Windows. Two explanations fit, neither proven: a change of settings, or 3 times 6 s without an answer, with the PC full of builds (`keep_shell`). `desk/state.json` of the owner (`shell_fell`, `error`) says which; it was not read |
| Shell that ends while something it opened goes on (`Kid`) | Seen on the owner's PC on 2026-12-30 (a guard of the same code as 1.2.0 stood still for hours, with no bar at all; its stack was read), test `the_end_of_one_is_heard_while_what_it_opened_lives` | fixed, `VM` 3 | The guard waited for the end of a pipe that the menus opened by the shell still had. From then on nothing answered: no bar of ours, none of Windows, and the switch did nothing. It hears the pipe on another thread, and what is opened no longer gets the pipe. The shell had said nothing and Windows has no record of a crash: most likely it was ended for not answering for 11 s, which reading the network, the recycle bin and the covers on the thread of the window could do (changed above) |
| Give back everything at the end and on a crash | Read only | `VM` 3 | |
| Monitor plugged, unplugged, turned; Explorer restarted; sleep, lock | Read only; `no_monitor_is_left_under_the_picture_of_windows` | `VM` 4 | |
| Dressed windows (`dress.rs`), hidden bar (`taskbar.rs`), folders taken over (`swap.rs`), look of Windows (`look.rs`) | Tests that were there, read only for the rest | `VM` 3 and 10 | |
| Drawing, kept shader, baked video, pictures | Tests of `draw.rs`, `bake.rs`, `picture.rs` | ok | |
| Sound (`ear.rs`) | Read only | `VM` 6 | |

## Cost at rest and leaks

| Function | How it was tested | Result | What changed |
|---|---|---|---|
| Handles, GDI objects and window objects | Test `asking_again_keeps_nothing`: icon, windows, desktop, monitors and program, 300 times | ok: 334, 40 and 4 before, the same after | |
| COM on the thread that lists programs | Read only | read only, changed and not proven | It was never closed |
| Timers | Every `sleep` and `SetTimer` read | read only, changed and not proven | The guard looks once a second; the readings wait 1.5 s and not 0.5 when nothing moves |
| Cost of the drawing (`cost`) | Run on the RTX 5060, 2560x1440 | ok: 0.055 ms of the card in each frame, 0.33 % of it; 0.08 to 0.14 % of the processor; 69 MB (build of the tests) | |
| Functions newer than Windows 10 2004 | `tests/imports.rs` | ok | `GetKeyState` and `CoUninitialize` added, both of Windows 2000 in the documentation |

## Steps for the virtual machine

Use the build of this tree, with a copy of the data folder.

1. Desk on. Write half of `desk.json` over the file and touch any switch of the menu of the desktop: the Desk stays on, and the file is whole again with the old choices. Rename the folder of the theme, wait for the error on the page, put it back: the error leaves.
2. Turn the Desk off and on five times without waiting: it ends on, with one guard only (`Get-Process DarkHubDesk`). Start `DarkHubDesk.exe --start` twice at once: one stays. Change the tone three times in one second: the last one is there.
3. Kill the shell, then the guard, then all at once, in Task Manager: the bar of Windows, the icons and the wallpaper come back, or the Desk does. Then turn it off and compare the registry of `look.rs` with before.
4. Two monitors, one of them portrait: unplug and plug each, change the resolution and the scale, put one over the other, restart Explorer, sleep and wake, lock and unlock. Bars, widgets and menus on the right monitor each time.
5. Open a game that the machine never saw, in full screen: in 30 s the wallpaper stops. Close it: it comes back.
6. Play music, cut the network and press pause at once: it answers. Restart the media service: the player comes back. Library with a broken cover: the others are drawn.
7. Tray: left, right and double click on three programs; close one of them by Task Manager: its icon leaves.
8. Dock: right click on a program, close ANOTHER one, then "Encerrar": the first one ends. Press on one icon and let go on another: nothing opens. 12 windows of Notepad: every preview is alive and in its place. Calculator has its name and icon. A program that flashes gets its dot. The dock that hides comes back with the mouse.
9. Start and menus only with the keyboard: arrows, Tab, Shift+Tab, Home, End, PageUp, PageDown, Enter, Esc. Then every line of the menus, one by one.
10. Dressed windows on Notepad, a browser, a game and a program as administrator, then turned off: all as before. Open folders by Win+E, by a link and by "Open file location".

## Ideas for the owner

- A theme whose drawing falls 3 times turns the whole Desk off, with bar and dock. It could go on with a plain colour behind and keep the bar.
- The size of the widgets for each monitor: 140 % that is right at 2560x1440 is too much on the portrait one, where today it is only reduced to what fits.

## What the virtual machine showed (2026-12-30, Windows 11, one monitor of 1280x800, the build of this tree over an installed 1.2.0)

| Step | Result | What changed |
|---|---|---|
| 1. Half of `desk.json`; theme missing and back | ok | |
| 2. Off and on five times, two starts at once, three tones in a second | ok, one guard | |
| 3. Shell, scene and guard killed one by one | ok, they come back | |
| 3. All of them killed at once | fixed | The PC stayed with no bar at all, and the page said "Windows is as it was". DarkHub now looks every 3 s while something of Windows is owed, and gives it back |
| 3. Shell frozen | fixed | `IsHungAppWindow` never told it. The guard now sends it a message, and changes it after 8 s without an answer |
| 3. Off, and the registry of before | ok, 0 differences | |
| 4. Explorer restarted | ok | Monitors, scale and turning: **not run**, the machine has one monitor of one size |
| 5. A window with the whole screen, and back | ok | Bars and widgets leave and come back. A real game: not run |
| 6. Player | not run | No music there |
| 7. Icons near the clock: left, right, two clicks, program that ends | fixed | The panel closed at the first click, so programs that open with two clicks could never be opened. It stays for the second one |
| 8. Press on one icon and let go on another | ok | Opens nothing; the icon is taken to that place |
| 8. Menu of a program while another one closes | fixed | The name of the program was drawn over "Finalizar tarefa". No name while something is open over the dock |
| 8. Dock that hides, with a maximized window | ok | Leaves, comes back with the mouse at the edge, leaves again |
| 8. 12 windows, Calculator | ok | |
| 9. Start only with the keyboard, search, Enter, Esc | ok | Names of programs that did not fit take two lines |
| 9. Every button of the bar of the top, the four modes of the page | ok | |
| 10. Dressed windows with a program as administrator, then off | ok | |
| Win+D with Start open | fixed | The clock was drawn over the Start menu |
| Program opened by another program right after Win+D | ok | It stays behind, and so it does in Windows without the Desk (compared) |
| Win+E, folder of the dock | ok | Opens DarkHub Files |

## Round 2

2026-12-30. The whole difference was read again, and 18 pictures of the old build and the parts that `picture` has no way to ask for (icons near the clock, question of the words, menu of a program, menus of the desktop, tips, battery, sound off, no network, icons in their own colours) were looked at in both languages. Nothing of the running desktop was touched.

| Function | How it was tested | Result | What changed |
|---|---|---|---|
| Shell that waits for the bar of Explorer (`taskbar::wait`) and the new question of the guard (`keep_shell`) | Test `who_waits_for_explorer_still_answers_the_guard`: asked five times during the wait, and what was posted is still in the line after it. The old wait only slept | fixed, `VM` 11 | The shell waits up to 90 s for Explorer on its window's thread and did not answer. By reading, the guard ended it after 8 s, and three falls in a minute leave the PC without our bar: a slow start of Windows was enough |
| Window that the guard asks (`shell::run`) | Read only | changed and not proven, `VM` 11 | It is made after the graphics card is ready, and not before |
| Name of a program under the pictures of its windows (`dock`) | Test `the_name_of_a_program_stays_under_its_windows`; the empty strip was seen in the picture `windows` | fixed | Since the correction of the menu there was an empty strip where the name goes. It is hidden only under menus |
| Press on nothing, or on another part of the desktop, and let go on a button (`down`, `up`) | Read only: it needs the shell | changed and not proven, `VM` 12 | Only the same window was compared, so it still pressed |
| Icons near the clock that come or go with the panel open (`tray_changed`) | Read only; the panel with 0 and 7 icons in pictures | changed and not proven, `VM` 13 | The panel stays open since round 1 and kept the size it opened with: a new line of icons would be cut |
| Date of the bar in English (`short_date`) | Test `the_short_day_is_in_the_order_of_the_long_one`; picture | fixed | "Tue 29 Dec" beside "Tuesday, December 29". Now "Tue Dec 29" |
| "Voltar" of the Start menu | Picture | fixed | The arrow that points to the left was at the right of the word |
| No network, sound off (`item`) | Picture | fixed | The icons were almost the colour of the bar. The tip now says that there is no network |
| Texts: "Ready Windows (power…)", "Windows did not tell about the card", "1 últimos" | Read, pictures | fixed | "Prepare Windows", "Windows gave no data about the card", and no count for one copied text |
| Processor, memory, network and recycle bin (`Meter::read`, `feed::pc`) | Test `the_readings_of_this_pc_make_sense`, also with the time of Windows going back | ok | |
| `covered`, `Act::Icon` with two clicks, dirty docks in `pop` and `close_pop`, names in two lines, `Kid`, `LATE` | Read, pictures, the tests that were there | ok | |
| Questions on the network for the words, apart (`music`) | Read only | read only | Changing songs in a hurry opens one question for each; an old answer does not go on the new song |
| 1080x1920 at 125 % with the widgets at 140 % | Picture | open | The widgets of the right side do not fit and are not shown, and nothing says so. Idea of the size for each monitor, above |
| Bar under the numbers of the graphics card | Picture | open | It is the memory in use, and it has no name. See the ideas |

Steps for the virtual machine, after the ones above:

11. End Explorer with the Desk on, end the shell too, and open Explorer again after 60 s: the same `DarkHubDesk.exe shell` is there from the first second to the last (look at its number), the page does not say that the bar fell, and our bar comes with Explorer. Then a restart of Windows with the processor busy at the sign-in.
12. Press on an empty piece of the bar, drag to the clock and let go: nothing opens. The same from the bar to an icon of the dock.
13. Panel of the icons near the clock open with 5 icons: open a program that adds one (by a shortcut of the keyboard): the panel grows to two lines and is still over its button. End it: it goes back to one.

More ideas for the owner:

- The widget of the graphics card could say "9,4 de 12 GB" in place of a bar without a name.
- `picture` could also draw the panel of the icons near the clock and the menu of a program: today only a test sees them.

## Weak graphics cards (2026-12-30)

The pace of the wallpaper now comes from measuring the card with the wallpaper itself. On the RTX 5060 the drawing takes 0.055 ms and
69 MB; the video that weak cards used to get takes 0.180 ms and 143 MB. For the Radeon R5 220 the numbers (about 11 pictures a second
in silence, 33 with music, or still) are **an estimate**: the owner has to look at the card itself.

## Round 3 in the virtual machine (2026-12-30)

Steps 11, 12 and 13 passed. 11: with Explorer and the shell ended for 60 s, one new shell came in 2 s and stayed; our bar came 1.2 s after
Explorer was back. 12: from the empty bar to the clock and to a dock icon nothing opens. 13: the panel grew to two lines with 6 icons and
went back to one. New: files over the dock bring a window to the front (`carry.rs`), see `files.md`. A restart with a busy processor at
sign-in was not tried.

## Cycle 2, 2026-12-31

**No test of this cycle was run.** The code and its tests compile with no warning (`cargo check --tests`). The run of the four crates on this PC was stopped by a safeguard and was not tried in another way. "Not run" below means that a test is written and waits.

| What | How it was looked at | State | Note |
|---|---|---|---|
| Theme that falls 3 times (`keep_scene`, `decide`) | Read; test `a_scene_that_falls_takes_nothing_along`, not run | changed and not proven | It ended guard, bar and dock. Now only the moving wallpaper stops; another choice, "Try again" or another version tries it again |
| Test above | Read | fixed before any run | Its first form called `changed()`, which writes dark mode, colour, pointers and sounds in the registry of who runs it. The part that reads the choices is apart now (`choices`), and the test calls only that. A test must never call `changed` nor `tick` |
| `programs` that stay behind | Read; test `tests/programs.rs`, not run | changed and not proven | It only noticed that nobody waited after reading the menus of other programs |
| Huge video (`bake`) | Read; test `a_huge_video_has_a_limit_and_says_how_far_it_is`, not run | changed and not proven | 10 minutes, 4 GB, 1 GB left free, tells how far it is, stops for a game and takes ffmpeg along |
| Copy of a video whose disk is unplugged (`tidy`) | Read only | changed and not proven | The copy was deleted and made again |
| Widgets that do not fit (`place`, `out`) | Pictures: 1080x1920 at 125 % and 1366x768, widgets at 140 % | fixed | All four are there, smaller. What still has no place goes to `out.json`, for the page. Test `widgets_that_do_not_fit_are_smaller_or_said`, not run |
| Memory of the graphics card | Picture | fixed | "memória 2,2 de 8 GB" over its bar |
| Network address in the Start menu (`command`, `far`) | Picture with an address that nobody has; test, not run | fixed in the picture | Each letter asked the other computer; one that is off could hold the bars until the guard ended them |
| Lines that follow the sound (`ear::hear`) | Read only | changed and not proven | They fell to the ground once a minute. Now it only starts again when the sound goes to another device |
| `look`, `picture`, `dress`, `tray`, `swap`, `carry`, `start` | Read | read only | Nothing else found |
| Guard every 60 ms while there is no `Progman` (`tick`) | Read only | open | A limit of time would save work on a PC without Explorer |
| Bar of Windows with guard and shell ended and DarkHub closed | Read only | open | It comes back at the next start, or with `give-back` |
| Copied text with `CanIncludeInClipboardHistory` = 1 (`copied`) | Read only | open | It is skipped as if it were 0 |
| Pause on battery with a UPS (`win::on_battery`) | Read | kept | It asks what feeds the PC now: in a power cut the still picture is right for a UPS too |

VM (Windows 11 only):

14. Theme with a shader that ends the scene: after 3 falls the bar and dock are still there, the page says why, and "Try again" tries.
15. Right button on the desktop 20 times, closing at once: no `DarkHubDesk.exe programs` stays after 10 s.
16. Video of 2 hours in MKV: the page shows how far it is, open a game in the middle: no ffmpeg stays, and it is made again later.
17. Song of 3 minutes: the lines do not fall each minute; change to another sound device in the middle: they follow it.

## Cycle 3, second look, 2026-12-31

The tests of `desk_model`, `desk_engine`, `dh_files` and `dh_desk` were not run: a safeguard refuses them on this PC. They are only built. "Not run" below means that a test waits for the virtual machine.

| What | How it was looked at | State | Note |
|---|---|---|---|
| Why the shell or the scene ended (`guard::note`) | Test `a_scene_that_falls_takes_nothing_along` (extended), not run | changed and not proven | `fell.log` in the folder of the desktop: date, version, ended by the guard or by itself, code, last words. The last 200 lines stay |
| Copied text with `CanIncludeInClipboardHistory` (`shell::copied`) | Test `what_asks_for_the_history_is_kept_and_what_refuses_it_is_not` (no real clipboard), not run | changed and not proven | Only 0 refuses it. The value 1 was read as if it were 0. The open item of cycle 2 is closed |
| Bar of Windows (`taskbar.rs`, `guard.rs`, `swap`) | Whole file and diff read | read only | What is owed is written to the disk before anything is hidden, and `give_bar` keeps the debt while Explorer is not there |
| State kept by 1.2.1 (`State`) | Read: `serde(default)` on the whole record | ok | The old field `fell` is ignored, and the new one begins empty |
| Handles, windows and COM objects in the diff | Read | read only | No leak found |
| Test `vm_what_is_written_comes_back_and_what_the_person_changed_stays` (`look.rs`) | Read | fixed | It wrote a key of its own in the real registry: now only in the VM |
| Test `vm_what_explorer_wrote_down_follows_what_was_given_back` (`taskbar.rs`) | Read | fixed | The same |
| The other tests of the crate | Each one read | ok | Hidden windows off the screen, temporary folders and looks that write nothing |
| Guard every 60 ms while there is no `Progman` | Read | open | As in cycle 2 |
| Bar of Windows with guard and shell ended and DarkHub closed | Read | open | It comes back at the next start of DarkHub or with `give-back` |

VM (Windows 11 only):

18. `cargo test -p desk_model -p desk_engine -p dh_desk`, then `-p desk_engine -- --ignored vm_what`: all pass, and the bar, the pointers and the colours are as before.
19. Suspend the threads of `DarkHubDesk.exe` of the bars for 10 s: the guard ends it and starts another one. `%APPDATA%\DarkHub Native\desk\fell.log` has a line "ended by the guard".
20. Copy a text with the flag 1 (`Clipboard.SetDataObject` with a `CanIncludeInClipboardHistory` of 4 bytes): it is in the copied texts. With 0 it is not.

## What the owner saw in 1.2.2, 2027-01-01

Proven in the virtual machine with Windows 11 26300: the 1.2.2 first, then the changed one. The suites of `desk_model`, `desk_engine`, `dh_files` and `dh_desk` pass there.

| What | Cause | State | Note |
|---|---|---|---|
| The dock flickers and maximized windows jump when a program opens or closes | `arrange` made another window for the dock at each change of size | fixed | `Shell::resize`: the same window. 9 windows in 4 openings before, 1 now, and the maximized window stays in place |
| Bars leave and come back when a window has the whole monitor for an instant | They left at once | fixed | `MOMENT`, 250 ms. A game still has the monitor at once |
| Alt+Tab over a full screen | Its window is not of the whole monitor on 26300, so `passing` did not know it | fixed | `rules::switching` |
| The Start menu of Windows opens | With a window of an administrator in front, DarkHub too, the desktop hears no key | fixed | DarkHub hears it (`crates/desk/src/keys.rs`, the same `shell/key.rs`). With DarkHub closed, the one of Windows is seen for 0.2 to 0.3 s and ours takes its place (`instead`, `in_its_place`) |
| The listeners of DarkHub are silent while it is in front | `winit` asks for the keyboard as a raw device, and Windows then does not call the hooks of the same process | fixed | `deaf` in `app/src/main.rs` |
| No options with the right button on sound, network, battery, clock | They had none | added | `View::spot_items` |
