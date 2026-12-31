# games, second part: overlay, limiter, GPU benchmark and stress (`rust/crates/games`)

Round 1, 2026-12-30. "Test" names a test in `rust/crates/games/src`; "picture" is one drawn by the tests on the processor (`DH_RASTER=<folder>`), with no window. "Failed before" means that the new test was run against the old behaviour and failed. The overlay was not shown on the screen, nothing went into another program, and the GPU tests were not run: what only that proves is at the end. "Read only" was read and not run. The library, saves, upscalers and the rest are in `games.md`.

There is no sound equalizer in this crate, nor in `devices`. The only one in the code is the drawing of bars in `crates/system/src/pulse.rs`.

## What the overlay says (`frames.rs`, `overlay.rs`, `layout.rs`)

| Function | How it was tested | Result | What changed |
|---|---|---|---|
| Latency, render time and GPU time, when they stop coming | test `a_value_of_before_is_not_the_one_of_now` | fixed | A click of a minute before stayed as the latency of now. The average is of the last 5 seconds of frames for latency, and of the last second for the others; after that there is no number |
| Temperatures, load and power, when the sensors stop | test `sensors_that_stopped_are_not_the_ones_of_now` | fixed | The last numbers stayed for ever. After 10 seconds with nothing new they go away. The slowest normal reading, on battery, is 5 seconds |
| Graph of a sensor that failed for a moment | tests `a_line_has_holes_where_nothing_was_read`, `sensors_that_stopped_are_not_the_ones_of_now` | fixed | The missing seconds were joined, so the graph was shorter than the time it says. Now there is a hole |
| Width of the box | test `the_box_does_not_jump` (12 layouts, 6 states; failed before in 8 of them) | fixed | A reading that went away for a second moved the box: "Bar" from 838 to 710, "Broadcast" from 355 to 298, "Compact" from 228 to 204. The place of the number is kept. In all 12 the box now stays within 0.1 point |
| Height of a title with nothing beside it | same test ("Overclocker", 514 to 522) | fixed | A title with no number took 8 points more than one with a number |
| Following a game that refuses to be opened (anti-cheat) | test `a_protected_game_is_followed_without_its_handle` | improved | The list of all programs was read 4 times per second while it was open. Now once every 2 seconds |
| Frame numbers when the game stops drawing | tests of `frames.rs` | ok | They go after 2 seconds |
| Choice of the graphics card with two in the PC | read only | ok | |

## Where it is (`hud.rs`, `hud_panel.rs`, `float.rs`, `overlay.rs`)

| Function | How it was tested | Result | What changed |
|---|---|---|---|
| Layout and its line of text in the area of the game | test `nothing_leaves_the_area` (small windows, monitor on the left at 150 %, monitor in portrait, every corner, long names) | fixed | The line could be outside, and a layout bigger than the game's window was cut. The line stays inside, above or below by where there is room, a long name ends with "…", and a layout that does not fit is drawn smaller |
| Line of keys in a narrow window | same test (a window of 320 points) | fixed | Two shortcuts ask for 348 points and went outside. In a narrow window there is only the one that hides; the sample keeps its two buttons |
| Side of the line | test `the_line_goes_where_there_is_room` | ok | |
| Monitor chosen and then moved in the settings of Windows, or with another one put beside it | test `monitor_choice` | fixed | The choice was lost, because it was name and position. Now the only one with that name is still the one. With two of the same name, only the exact position counts |
| Monitor that was unplugged | test `a_monitor_that_was_unplugged`; picture | fixed | The page showed its name as if it were there. It says "Desconectado: name" and, under the mouse, that the overlay goes on the game's screen until it is back. The choice is kept |
| Panel over the game | tests `the_layout_in_use_is_there`, `fits_what_is_in_it`; pictures | fixed | With more than 3 layouts of one's own, the one in use could be missing from the list |
| Sample: its time, its X, its shortcut | tests of `hud.rs`; `the_sample_does_not_stay_for_a_mouse_that_rests` | ok | On the real screen: VM |
| Leaving with the game, with DarkHub, after an error of the program | tests of `overlay.rs`; read only for the window | VM | |
| Shortcuts: the same for two things, taken by another program, none | tests `there_is_always_a_shortcut`, `shortcuts_by_their_keys`, `hearing_a_shortcut_ends` | ok | The page says when another program or another function of DarkHub has it |

## Editor and page (`overlay_editor.rs`, `overlay_page.rs`)

| Function | How it was tested | Result | What changed |
|---|---|---|---|
| Opening a block of a layout that came from a code | test `looking_changes_nothing` (every tab and block of the 12 layouts, and values at both ends) | fixed | Looking was changing: a graph lower than 16 or a space higher than 120 got another height, an empty colour became none. Nothing is written until the person changes it |
| Hiding the unit of a number | same test | fixed | It could not be told from "use the normal unit". A hidden unit shows as a space, and the hint says so |
| A size out of range in a code | same test | fixed | The size of a block was not checked with the others; it goes from 6 to 160 |
| Sample at the top of the editor, 960x600 | picture | improved | It took more than half of the window, and the settings were under the edge. It is now 42 % of the height, 330 points at the most |
| The three skies under the sample | picture | improved | With the lower sample they were over the numbers of a layout on the right. They go to the other side |
| Theme at 960x600 | picture | fixed | The two columns were 4 points wider than the card has |
| Edit and use, drafts, dragging, code, CSS | tests `edit_and_use`, `a_link_does_not_lose_an_edit`, `css_is_drawn` | ok | |
| Tabs When, Sessions, Power | test `tabs_draw_without_touching_the_settings`; pictures | ok | |

## Limiter (`pacer.rs`)

| Function | How it was tested | Result | What changed |
|---|---|---|---|
| Limit of one game, opened from the desktop | test `a_limit_for_one_game_is_not_kept` | fixed | With the page of DarkPacer open, the limit of that game was written over the person's own, and stayed after the game. Now it is not written, the page says that it is only for that game and what comes back. Choosing another limit there is a choice, and is kept |
| Limiter that stops answering | test `a_limiter_that_went_silent_holds_nothing` | fixed | The page and the line in the overlay went on saying "held" with old numbers. After 10 seconds they stop. The limiter writes 12 lines per second |
| Configuration, refused games, ending the program | tests of `pacer.rs` | ok | |
| Holding a real game | not run | VM | |

## GPU benchmark and stress (`gpubench.rs`)

| Function | How it was tested | Result | What changed |
|---|---|---|---|
| "Best" and the percentage beside each result | test `results_stand_next_to_the_best_of_their_kind` | fixed | A quick test, or one of another version of the scene, was compared with a full one. Only the same kind is compared, and a result of another version says so |
| Stop at a temperature, when the card stops telling it | test `the_limit_does_not_fail_in_silence` | fixed | The test went on with the last number, so the limit protected nothing. After 15 seconds without a temperature that was there before, it stops and says why |
| Stop at a temperature, with two cards | same test | fixed | When the name was not exactly the same, the temperature of the other card was used. Names that contain one another are the same card; if none is, there is no temperature |
| Cancel at the last moment | read only | fixed | Pressed while the driver was being asked, the cancel was ignored and the result was kept |
| Ray tracing that draws no frame | read only | fixed | It was kept as a result with zero. It is an error, as it was for rasterization |
| Keeping and deleting results | test `a_result_not_shown_yet_is_kept_on_closing` | improved | The file was written on the window's thread. It is written on another, one at a time, and what is pending is kept on closing |
| Name typed for the next benchmark | read only | fixed | A stress test erased it |
| Temperature graph for a card that has no such reading | picture | fixed | There was an empty box |
| Score, verdicts, contract with the program that draws | tests of `gpubench.rs` | ok | |
| Whole benchmark, stress, and cancel | not run | owner's PC | It loads the card |

## Cost

Measured by the tests, on this PC, built for tests, on the processor only (the overlay does not use the card to draw): one frame of the overlay takes 1.1 to 1.6 ms as a whole. By layout, text and then pixels: Pill 0.05 + 0.2 ms, Bar 0.3 + 1.0, Compact 0.2 + 1.2, Smoothness 0.3 + 2.7, Broadcast 0.2 + 3.3, Complete 0.4 + 4.3, Overclocker (the biggest) 1.0 + 6.0. The panel, only while open, 4 + 9 ms. Other tests ran at the same time, so these are high. A picture equal to the last one is not painted again. What it costs to a game's FPS was not measured: VM or the owner's PC.

## Pictures

Drawn: 6 parts of the editor, 4 tabs of the overlay page, DarkPacer, GPU benchmark and stress (still and running), each at the size of a page at 1366x820 and 960x600, and the small one also at 125, 150 and 200 %, all in Portuguese and English: 150 pictures; and the 12 layouts over two skies, the line of text in its 5 forms, and the panel in both languages. Looked at: 46 of the 150 (every page and every part of the editor in both languages at 960x600, most at 1366x820, and one or more at each of 125, 150 and 200 %), the 12 layouts over one sky each, the 5 lines, the panel in Portuguese, and 6 pictures of the program itself (`--shot`). In the last ones nothing is cut or over something else. The other 104 were drawn and not looked at.

## Only in the virtual machine

In the VM (with `C:\dh\vm-ok`), with the test program of `dh_games` that cargo made: `<program> --exact <name> --ignored --nocapture`.

1. `overlay::tests::vm_measures_a_real_window`
2. `overlay::vm::vm_never_in_the_way`: does not take the keyboard nor the mouse, every way of taking it off the screen, and closing with the game.
3. `overlay::vm::vm_the_sample_ends`
4. `overlay::vm::vm_nobody_waits_for_it`
5. `overlay::vm::vm_another_resolution`
6. `overlay::vm::vm_a_killed_darkhub_leaves_nothing`
7. `pacer::tests::vm_limits_a_real_window`

The line under the sample can now be above it when there is no room below. If step 3 misses the X, the point it clicks (25 to the left and 15 up from the corner) is what to look at.

## Only on the owner's PC

1. GPU benchmark: Quick, wait for the end, look at the result. Again, and press Cancel in the middle and once more in the last seconds: no new result.
2. Stress test of 5 minutes, stop at 80 °C: it stops when the card gets there, and says so.
3. A second monitor on the left or in portrait: choose it in Overlay, Place, open a game, unplug it and plug it again. The overlay goes to the game's screen and comes back.
4. FPS of a game with the overlay on and off, with the layouts Pill and Complete.

## Closed later by the coordinator

- `bench.rs`: the PC benchmark writes its results on another thread, like the GPU one.
- The macro recorder no longer asks for the keys of the clips (see `tools.md`).

## Ideas for the owner

- The block of cost is called "R$" also in English.
- Sizes of the overlay are the same on every monitor; a scale of its own for each one would help with one 4K and one Full HD.

## Round 2

2026-12-30. The whole change of round 1 was read again as a hostile reviewer, and then what it had only read.

| Function | How it was tested | Result | What changed |
|---|---|---|---|
| Limit for the open game only, when the person had chosen another game | test `a_limit_for_one_game_is_not_kept` (failed before) | fixed | The limiter looks only at the chosen game, so the button said that it was limiting and nothing was. For that time it looks at any game; what was chosen comes back after it |
| Limiter that says nothing for 10 s | read in `DarkHub.FrameLimiter.cs` | ok | It writes a line every 80 ms also with no game, so it is not taken for dead |
| Name for the next benchmark, a cancelled one, a stress test before it, erase and give up | test `a_stress_test_and_a_benchmark_one_after_the_other` | ok | |
| Ray tracing that draws no frame; cancel while the driver is asked | read only | ok | Needs the program that draws, which loads the card: see "Only on the owner's PC" |
| Choice of the graphics card with two in the PC | read only | open | No second card here |
| Results written when DarkHub closes, lists taken out of the page | read again; test `a_result_not_shown_yet_is_kept_on_closing` | ok | The page is closed only once, on leaving |
| DarkPacer at 960x600 in English | picture of the real program with a data folder of its own | ok | Nothing cut |

Only in the virtual machine: the same list. For the first line, also `pacer::tests::vm_limits_a_real_window`.

## Clips against OBS (2026-12-30)

Same source, 1080p60, VMAF: hard scene 97.4 at 13.4 Mbit/s (usual settings of OBS, p5 CBR: 95.1 at 13.7); easy scene 99.89 against
99.53. Cost at 1440p60: 4% of one core, 148 MB, 3% of the 3D of the card. With the card full the loss of FPS is 2 to 3% (it was 20 to
30%). AMD and Intel were never tried on a real card.

## Clips, round 1 of the new capture (`rust/crates/clips`)

2026-12-30. `grab.rs` and `coder.rs` were read function by function, with what changed around them. "Failed before" was seen: with the
old code, or with the old rule put back for one run. No screen was recorded: the tests draw their own pictures and send them through the
real encoder of the card (RTX 5060), the real pipe and the real ffmpeg.

| Function | How it was tested | Result | What changed |
|---|---|---|---|
| Save a clip and at once close DarkHub or turn the last seconds off | test `a_clip_asked_for_is_made_before_the_end` (failed before) | fixed | No clip and no message. The session now ends after the clip that was asked for |
| Save after the screen changed its size (game to desktop) | test `the_game_before_the_screen_changed_is_saved_too` (failed before) | fixed | Only what came after the change was saved, and the moment of the game was lost. Each size is a video of its own now |
| Game that stops giving pictures (full screen of its own) | test `a_frozen_game_is_grabbed_again`, now at 2560x1440 (failed before with the old rule) | fixed | The rule looked at the size of the pieces, and a still 1440p picture of the new encoder is never that small: it never went off. The pictures that Windows gives are counted instead |
| Encoder slower than the video | test `it_does_not_fall_behind_for_ever` (failed before) | fixed | The video fell behind without end or a word. After 3 s of delay that does not get smaller it begins again from now, and the page says so. A disk that stops for a moment is still made up for |
| Capture that ended or lost the card, monitor taken out | tests `no_picture_is_not_the_end_of_them`, `what_went_wrong` (parts only) | fixed | Every error was "no new picture", so the last one would stay for ever. The error now ends the run, which begins again |
| Encoder of the card that fails once after working | test `what_went_wrong` (rule only) | fixed | It stayed off until DarkHub was opened again. Only one that fails in its first minute does now |
| Chosen monitor that comes back | test `the_monitor_that_was_chosen` (rule only) | fixed | The other one went on being recorded. It is looked for every 10 s |
| Record again while the last file ends | test `stopped_and_begun_again` (failed before); picture | fixed | The key did nothing, and the page showed a stop button that did nothing |
| Folder of the clips that is gone | test `a_folder_that_is_gone_only_stops_the_recording` (failed before) | fixed | It also turned off the last seconds. Only the recording ends, with the reason |
| Two files with the same name at once | test `names` (8 threads) | fixed | The name is taken when it is chosen. The collision was never seen in the engine itself |
| Page: pictures through the memory of the PC, PC that cannot keep up | test `it_draws_and_controls_have_names`; pictures in pt 1366x820 and en 960x600 | fixed | Neither was said. The 720p button is not there while recording, because it would cut the file in two |
| Open and close the encoder 24 times | throwaway probe | ok | Handles 380 to 382, memory 67 to 72 MB |
| Reader of the pipe that stops for 5 s | throwaway probe | ok | The encoder waits and goes on |
| Size of a still scene at 1440p60 | throwaway probe | ok | 4.8 of 24.3 Mbit/s, as the page says |
| Sound with the picture, crash in the middle, capture that dies | tests that were there | ok | |
| `Coder` let go in the middle of its work (monitor out, ffmpeg that dies, PC that cannot keep up) | ignored test `an_encoder_is_let_go_in_peace`, 60 s, and the dump of a crash read | fixed | **It brought the whole of DarkHub down** (0xC0000005 in a thread of nvEncMFTH264x): within 4 to 26 s before the change, none in 1,900 encoders after it. It waits for the encoder to end what it has; one that does not answer in 3 s is left in memory |
| `files::in_front`, a PC that says `C:\WINDOWS` in one place and `C:\Windows` in the other | seen in the virtual machine; test `names` | fixed | A clip of the desktop was called "Sistema Operacional Microsoft Windows"; now "Tela" |
| The screen of a real Windows, with sound and with a microphone, and the old way of Windows | virtual machine, `vm_records_the_screen`, `vm_the_old_way_of_windows`, `vm_a_clip_is_copied_and_recycled` | ok | No graphics card there: x264, 1280x800 at 60, 7 s of clip and 12 to 13 s of recording |
| A real monitor, 1080x1920 at 165 Hz, RTX 5060, with the yes of the owner | `every_monitor_of_this_pc`, without sound, erased at the end | ok | NVENC without leaving the card, 60 pictures a second, clip of 9 s and recording of 13 s read whole without an error. DarkHub takes 2 to 6% of one core of 16 and 115 MB, ffmpeg 0 to 2%; the card 0 to 1% more and 60 MB. The screen was nearly still |
| The main monitor, 2560x1440 at 165 Hz, the same PC and test | as above | ok | NVENC without leaving the card, 60 pictures a second, 9 s and 12 s read whole, 3.9 Mbit/s. DarkHub 1 to 3% of one core and 128 MB; memory of the card 70 MB more. Not measured with a game |
| `capture::plan` that chose a worse way because the PC was starting | `the_ways_of_this_pc` | fixed | It stayed until DarkHub was opened again. The best way is tried once more after two minutes, and taken when nothing is being recorded |

Not proven, and not changed:

- The first run is ended once for nothing when choosing the way takes more than 5 s.
- AMD and Intel: if one refuses to work without B-frames, the times of the pictures would be wrong.
- A driver that never returns would hold the end of the capture.

Only on a real screen or in the virtual machine: a game in full screen of its own that freezes, a full screen that really stands still for
minutes (it is grabbed again at longer and longer intervals: look for jumps), monitor taken out and put back, sleep and wake, driver reset
with Win+Ctrl+Shift+B, locked PC, HDR, two monitors with different rates.

## Cycle 2, 2026-12-31

| Function | How it was tested | Result | What changed |
|---|---|---|---|
| FPS of a program that draws more than one picture (a video, a launcher or a tool inside the game) | test `one_picture_is_measured` (failed before) | fixed | The times of all of them were put together: 60 FPS beside something at 2 FPS showed 31. Only the picture that moves the most is counted, and the new one is followed when the game makes it again |
| 1% and 0.1% low kept of a whole session | test `the_lows_are_exact`, against the plain way over 3,000 frames, 30 to 1000 FPS | fixed | Rounded to a tenth of a millisecond: 0.1 to 0.3% too high at 144 FPS, 0.8 to 0.9% at 500, 1.8 to 1.9% at 1000. Now exact for the 1%, and at most 0.5% away for the 0.1%. The live ones were already exact |
| 0.1% low with fewer than 1000 frames | read again | ok | It is the worst frame, as in the other programs |
| Exclusive full screen | read again | ok | The page and one notice of Windows say that nothing can be over it. The measure goes on |
| Clips: a card that refuses "no B-frames" (AMD, Intel) | test `pictures_in_another_order_are_refused` (the real encoder of this card, asked for B-frames) | fixed | Was `open`. It is asked for low latency, where Microsoft says that there is no other order; and if a picture still comes out of order, that way is left and ffmpeg makes the video. Never seen on a real AMD or Intel |
| Clips: a driver that never returns | test `a_driver_that_never_returns` | fixed | Was `open`. It held the end of the capture for ever. After 9 s it is left behind, the encoder of the card is not used again until DarkHub opens, and the next way takes its place |
| Clips: first run ended for nothing when choosing the way takes more than 5 s, or the disk stops | tests of `engine.rs`; the clock is only looked at where the wait should be short | fixed | Was `open` |
| Clips: PC that cannot keep up | test `a_pc_that_cannot_keep_up_gets_less_to_do`; picture | improved | Began again at the same size, and fell behind again. The second time it goes to half of the FPS, the third to 720p at 30, and the page says which until the settings change |
| Clips: choice of the card with two in the PC | read only | open | The card that owns the monitor captures and encodes, by its number, so nothing is copied between them; on a laptop it is the Intel or AMD one. No second card here |
| Cost of the overlay | the time that each layout takes to be drawn, in memory (`layout::tests::pictures`) | ok | 1.5 ms for the one that comes with DarkHub (Compact), 0.06 to 6.7 ms for the others, 4 times a second: 0.6% of one core, and 2.7% for the heaviest (Overclocker), with the PC busy with other builds. What Windows spends to put it over a game was not measured |
| Cost of the clips, all but the grabbing | `capture::tests::the_work_of_the_card`: drawn pictures, 2560x1440 at 60, encoder of the card (RTX 5060), PC busy with other builds | ok | 5.0% of one core in DarkHub and 2.7% of one in ffmpeg, 149 and 31 MB. The FPS lost in a game was not measured in this cycle |
| Encoder opened and let go | `grab::tests::an_encoder_is_let_go_in_peace` for a minute, 245 encoders | ok | No crash, none held |
| Pages overlay and clips | pictures looked at: clips in both languages, with the notice of the PC that cannot keep up; overlay in English at 960x600 | ok | |

### VM

In `dh_games`: `overlay::tests::vm_measures_a_real_window`, `overlay::vm::vm_*`. In `dh_clips`: `engine::tests::vm_records_the_screen`, `engine::tests::vm_the_old_way_of_windows`, `files::tests::vm_a_clip_is_copied_and_recycled`. By hand, while "last seconds" is on: put the PC to sleep and wake it, and restart the graphics driver (Win+Ctrl+Shift+B): it has to go on by itself, and the page has to say the size and FPS in use. A real AMD or Intel card is not in the VM: that line stays on paper.

## The encoder let go, again (2026-12-31)

The whole suite, run beside others, ended with 0xC0000005 once: a thread of `nvEncMFTH264x.dll` over an encoder that no longer existed (dump read). The fix of cycle 2 was not enough: an encoder that ended in good order also brought the program down, because it says so from a thread of its own that is still on its way out.

| What was run (12 processors kept busy, the 44 tests of `dh_clips` again and again) | Runs | Crashes |
|---|---|---|
| Before | 27 | 7 |
| Let go 2 s later (`coder::keep`) | 21 | 0 |
| The same, and told to end only once | 22 | 0 |

Only an RTX 5060 was tried. In DarkHub this would be at the start of the clips, when the encoder is tried, or at the end of a recording, on a busy PC.
