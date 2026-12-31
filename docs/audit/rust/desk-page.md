# desk-page: `rust/crates/desk` and `rust/desk/model`

Round 1, 2026-12-29 and 30. The page "Área de trabalho" (`desk`) and the model that the engine shares.

How: `kittest` presses the control and the test reads `desk.json` back from a temporary data folder. In the tests the engine is a stand-in (`engine::fake`), so nothing of Windows is touched. **No test here opened the real engine, registered the real task or changed the real desktop**: that is `VM` n, step n of the list at the end. Pictures were taken with the desktop off only (1366x820 and 960x600 wide, pt and en). The other states (on, closed, lost video, damaged file) were measured by test and not seen in a picture.

**Accident of this round, 2026-12-30, 01:36 to 01:39.** The tests were run from a copy of the test program with another name (`t.exe`). `settings::data_dir` only gives the folder of tests to the name that cargo makes, so that copy used the real `%APPDATA%\DarkHub Native` of the owner, and the stand-in begins by deleting its folder. The deletion did not go through, but `desk.json`, `desk/state.json` and `desk/hub.json` were written over with values of tests, and `desk.broken` was created. The other files at the top of the folder and in `desk` have dates from before. Nothing was put back by this agent. Now `fake::clean` stops when the folder is not the one of tests.

## Turning on and off

| Function | How it was tested | Result | What changed |
|---|---|---|---|
| "Ligar na área de trabalho", first click | `the_big_button_turns_it_on_and_off`: press, read the file, see the engine asked to open | fixed | A failure to open is now said, with a button to try again. The real first click is `VM` 1 |
| "Desligar" | `off_is_when_it_left` | fixed | It said off at once. Now it waits up to 15 s for the engine to leave, and says so if it does not. `VM` 2 |
| Engine missing, or fell | `an_engine_that_is_not_there_is_said_and_can_be_opened_again` | fixed | It looked as if it were on. Now "Ligar de novo" and "Deixar desligado". `VM` 3 |
| Engine not answering | `every_state_has_its_words`, `off_is_when_it_left` | improved | Said in words. `VM` 4 |
| "Abrir com o Windows" | `opening_with_windows_is_one_click`, off and on | fixed | A click while something was being saved was lost. It is now beside the button that turns it on. The task itself is `VM` 1 |
| Menu of the right button on the desktop leaves processes | Seen on the owner's PC, only looked at | open | Six `DarkHubDesk.exe programs` from 20:30 to 20:37 of the 29th were still there hours later, 49 MB each, and the program that opened them was gone. It is of the engine: `rust/desk/engine/src/shell/desktop.rs:352` |
| Another DarkHub, with another data folder | Read | read only | It does not close an engine that belongs to another data folder |

## The file of the choices

| Function | How it was tested | Result | What changed |
|---|---|---|---|
| Damaged `desk.json` | `a_damaged_file_does_not_take_the_desktop_away` | fixed | It turned the desktop off in silence. Now it is said, and a copy stays as `desk.broken` |
| Newer `desk.json`, or changed by hand | `what_is_not_understood_does_not_take_the_rest` | fixed | One unknown value threw all the choices away. Now only that one goes back to the default |
| Page and desktop changing the file together | `two_that_change_the_file_keep_what_the_other_did`, `the_desktop_changes_the_file_too` | fixed | Each one overwrote the other. Only what was changed is written |
| Changes while DarkHub opens | `opening_with_darkhub_keeps_what_changed_meanwhile` | fixed | They were overwritten |
| Fast changes, one after the other | `changes_while_it_opens_arrive_too` | fixed | The last one always arrives |
| Dragging a slider | `a_drag_is_one_change` | ok | One write, when it is let go |
| Closing DarkHub right after a change | `closing_darkhub_saves_what_was_being_changed` | fixed | It was lost. `VM` 7 |
| Only opening a tab | `every_button_reaches_the_file` | fixed | Drawing "Barra e widgets" changed the background of the bar from 72% to 70%, saved it and took the mark off the style "Eclipse" |

## The tabs

| Function | How it was tested | Result | What changed |
|---|---|---|---|
| 48 tiles, switches, pills and colours of the 4 tabs | `every_button_reaches_the_file` presses each one and reads the file | ok | What was wrong is in the other lines. Of a row of choices alike (colours, pills of what is shown), one was pressed |
| The 11 sliders | `every_slider_reaches_the_file`: each one changes its own number and nothing else | ok | |
| Windows that choose a file or a folder ("Escolher outro arquivo", "Adicionar pasta") | Not opened: they are windows of Windows | open | What comes after the choice is tested; the window is `VM` 6 |
| Widgets of each set | `a_widget_of_each_set_reaches_the_theme` | fixed | "Foco" was written with a name that no set of the theme has: nothing happened. The old name is still read |
| Own video or GIF: wrong type, empty, gone | `a_wrong_file_is_told_before_it_is_tried`, `a_video_that_does_not_serve_says_why` | fixed | Said before it is tried. A damaged video that has the right name is `VM` 6 |
| Own video that moved later | `a_video_that_does_not_serve_says_why` | fixed | Notice with "Escolher outro vídeo". `VM` 6 |
| Huge video | Not tested | open | There is no limit and no progress shown while it is converted |
| Going back from Eclipse to the own video | `every_button_reaches_the_file` | improved | The last file is remembered |
| Colour of one's own | Same | improved | No tile was marked. Now there is "Eclipse na sua cor" |
| Adjustments back to the theme | Same | improved | It can be undone |
| Exceptions of the windows | `the_windows_of_programs_have_their_choices` | improved | Says when it is looking and when there is no program; a long name keeps "Tirar" in sight |
| Self-test | Same, and picture | ok | |
| Import, export or share a theme | Looked for | open | It does not exist |
| Windows 10 | `an_old_windows_is_told_so`, on paper | ok | `VM` 5 |

## Size, order and words

| Function | How it was tested | Result | What changed |
|---|---|---|---|
| Third card of "O que aparece" cut at 960x600 | `everything_fits_in_the_window`: 5 tabs, 4 states, 2 languages, 2 widths; it fails with the old width (868 of 842 px) | fixed | The width follows the window |
| Clock and labels of the preview at 960x600 | Picture | open | The hour reads well. The small labels are a photo of a whole desktop and do not, and they are in Portuguese in the English version too: new pictures in `rust/desk/themes/`, which the running engine reads |
| Tiles of the styles and of the taskbar | Pictures | improved | One line of text each, no empty strip, the four of the taskbar in one row at 960 |
| Names and order | Pictures | improved | "Windows no tom do tema" is "Janelas e sistema"; what happens when it is turned on is said beside the button |

## The window's thread (`slow.log`: 259 to 429 ms, once 1978 ms)

| Function | How it was tested | Result | What changed |
|---|---|---|---|
| `dh_desk::tell` | `the_menus_are_told_without_the_window_waiting`: 1.3 to 10.9 ms; 111 ms once, with every core taken on purpose | fixed | It wrote a file through to the disk on the window's thread. Now another thread does |
| Pictures | `a_frame_takes_one_picture_to_the_card`: 60 pictures, 506 KB in a frame at most | fixed | Up to 8 big ones went in one frame and were never freed |
| Drawing | `a_frame_is_quick`: 0.1 to 1.3 ms usual, 2.6 ms worst; up to 30 ms worst with other builds running | improved | No disk in the drawing, and the list of videos is not copied |
| The stops themselves | Not reproduced | open | None of the above was measured near 259 ms. The rest of the wait may be the graphics card shared with the wallpaper, which is a guess. `VM` 8 |

## For the virtual machine

1. New user, desktop never on: open the page, one click on "Ligar na área de trabalho". Bar, dock and wallpaper appear; "Abrir com o Windows" on, restart, it comes back; off, restart, it does not.
2. "Desligar": taskbar, wallpaper, pointers, colours and sounds are the ones from before.
3. End `DarkHubDesk.exe` in Task Manager with the page open: the bar of Windows comes back and the page offers "Ligar de novo"; press it.
4. Suspend `DarkHubDesk.exe` (Resource Monitor), press "Desligar": within 15 s the page says it did not leave. Resume it and try again.
5. Windows 10 (the owner said never to test on it: only if he asks): the page says what does not work there, and nothing is turned on by itself.
6. Own video: a GIF, an mp4 cut in half, a text file renamed to mp4, a good one renamed after it was chosen.
7. Change a colour and close DarkHub at once; open it again: the colour is there. The same with a slider still held.
8. Desktop on, page `desk` open behind another window for 10 minutes: read `slow.log`. Again with the wallpaper on "Parado", to know if it is the card.
9. Two monitors at 100% and 150%: "Barra só no monitor principal", "Dock em todos os monitores", hour on all.

## Ideas for the owner

- A picture of one's own as wallpaper, not only a video.
- A different choice for each monitor. Today there is one for all.
- Save a look to a file and give it to a friend.
- Leave out a program that is not open, by its file.
- Progress while a big video is prepared.

## Round 2

2026-12-30. The whole difference was read again, and every tab was looked at by `--shot`, with a data folder of its own and the desktop off: Portuguese 1366x820 and 1100x1920, English 960x600 and 1100x1920.

| Function | How it was tested | Result | What changed |
|---|---|---|---|
| A change that could not be saved, and the next one right after it (`keep_all`) | Test `a_choice_that_was_not_saved_goes_with_the_next_one`: the file is held by another program for a moment | fixed | The first change was taken as saved: only the second one went to the file, and the first came undone on the page a second later |
| Pictures of the cards to choose (`shot`, `mine::card`, `mine::mini`) | Picture, enlarged | fixed | The picture went over the cut corner of the card and broke its line; the drawn bar had square corners outside the round ones |
| "Uma barra, à esquerda" (Como o KDE) | Picture | fixed | It read as a bar at the left of the screen. Now "Uma barra, ícones no canto" and "Uma barra, ícones no meio" |
| English words | Read | fixed | "Date and time"; the widget "Keep playing" has the same name on the page and on the desktop |
| Watch over the bar of Windows with a broken `desk.json` (`wake`) | Read only | changed and not proven | With the file broken the watch never began, and a desktop ended by force would leave the PC without a bar |
| `TURN`, `owed`, `watch`, `tell`, `merge`, `Album`, `playable` | Read, and their tests | ok | |
| Tabs in both languages and sizes | Pictures | ok | Nothing cut nor out of line |
| Preview of the hero in English | Picture | open | It is a photo with Portuguese texts, in `rust/desk/themes`, which is not to be touched now |

`--shot` with the desktop ON in its own data folder must not be used on the owner's PC: `wake` would write the task that opens it with Windows for the program of the test.

Step for the virtual machine, after the ones above:

10. Desktop on: write half of `desk.json` over the file, open DarkHub, and end every `DarkHubDesk.exe` at once in Task Manager. The bar of Windows comes back within about 10 s.

Step 10 passed on 2026-12-30 in the virtual machine: the bar of Windows came back after 4.2 s.

## Cycle 2, 2026-12-31

**No test of this cycle was run.** The code and its tests compile with no warning (`cargo check --tests`). The run of the four crates on this PC was stopped by a safeguard and was not tried in another way. "Not run" below means that a test is written and waits.

| What | How it was looked at | State | Note |
|---|---|---|---|
| Desktop on a UPS taken for a laptop (`engine::pc`) | Read; test `a_desktop_on_a_ups_is_not_a_laptop`, not run | changed and not proven | Same check as `fps::laptop`, written here: depending on `dh_hardware` would change `Cargo.lock` |
| Notice and "Try again" for a wallpaper that fell (`trouble`) | Test `a_wallpaper_that_fell_is_said_and_can_be_tried_again`, not run | changed and not proven | |
| "It did not fit on the main monitor" on the row of a widget (`mine::widgets`) | Same test, not run | changed and not proven | |
| No room for a video (`plain`, `no-room`) | Test `a_video_that_does_not_serve_says_why`, not run | changed and not proven | |
| Preferences brought from a file (`wake`, `app/src/carry.rs`) | Read | ok | They are put in place when DarkHub starts, before any page reads them, and `wake` tells the engine |
| Page in pictures, both languages, 1366x820 and 960x600 | Not done | open | The new notices were not seen on the page |

## Cycle 3, second look, 2026-12-31

The tests of `desk_model`, `desk_engine`, `dh_files` and `dh_desk` were not run: a safeguard refuses them on this PC. They are only built. "Not run" below means that a test waits for the virtual machine.

| What | How it was looked at | State | Note |
|---|---|---|---|
| Page in pictures, five tabs, both languages, 1366x820 and 960x600 | 20 pictures, and 8 tall ones (1366x1920) to see below the fold; all looked at | ok | Closes the open item of cycle 2. The last rows of "Bar and widgets" are still below the tall picture and were not seen |
| "The one of Windows" in Portuguese | Picture | fixed | The text was cut ("Deixa a barra de tarefas como ..."). Now "Deixa a barra como está", seen whole in a new picture |
| Notices of a scene that fell, no room, widget that did not fit | Read; they only show with the engine alive, and none may be started here | open | Their tests wait for the VM (`page.rs`, `mine.rs`) |
| Tests of the crate | Each one read | ok | They use `engine::fake` and temporary folders: none reaches the registry, the theme or the sounds |
