# games: library, saves, upscalers, overlay, limiter, benchmarks, DLL (`rust/crates/games`)

Round 1, 2026-12-30. "Test" names a test in `rust/crates/games/src`; "picture" is a `--shot` looked at, with a library made for it (67 games, names of 170 letters, accents, Japanese, `CON`, one that moved, one on a disk that is off). "Cut" tests stop the work at every step, one step later each time, as a PC that goes off, and compare every byte afterwards. All files written are of the tests, in temp folders; no real game, save or copy of this PC was touched. "Read only" was read and not run.

## Saves (`saves.rs`, `saves_page.rs`)

| Function | How it was tested | Result | What changed |
|---|---|---|---|
| Restore, with a file that the game holds | test `a_restore_that_fails_leaves_the_game_as_it_was` (three files, one at a time; failed before) | fixed | It stopped half way: some saves old, others new. Now everything goes back as it was, and it says so with the name of the file |
| Restore, PC off in the middle | test `cut_at_any_moment_a_restore_can_be_undone` | ok | The copy made before it gives back the exact files from every step. The test needed the steps, new |
| Restore over files that the list of games does not know any more | test `what_a_restore_writes_over_is_kept_before` (failed before) | fixed | They were written over and were in no copy: lost |
| Restore of the registry | tests `the_registry_goes_back_as_it_was`, `registry_files_stay_in_their_place`, `what_a_restore_did_to_the_registry_is_taken_back` (keys of the test) | improved | Is taken back too when a restore fails |
| Restore of a game added by hand, still open | read only | improved | Looked for the open game only in games of the stores; now also when the library knows the program |
| A damaged copy | test `versions_rotate_and_restore` | ok | Nothing is written |
| Back up now | tests `backup_change_and_restore_on_the_screen`, `a_folder_that_does_not_open_stops_the_copy` | ok | |
| Back up all | test `all_of_them_can_be_stopped_and_a_missing_disk_is_told` | improved | New: Stop. The copy that is being made ends, the others do not begin |
| "Changed since the last copy" | test `the_same_save_written_again_is_up_to_date` (failed before) | fixed | A save dated in the future, or written again with the same contents, was told as changed for ever, also after "Back up now" |
| Keep the last N copies, delete one | tests `versions_rotate_and_restore`, `copies_of_read_only_saves_can_be_deleted` | ok | |
| Disk of the copies not connected | same test as Back up all; picture | fixed | It said that there was no copy. Now a notice names the disk, and copy, restore and delete say why they do not go on |
| Another copy at the same time | read only | fixed | After an error of the program in one, all the others said "another backup is running" until DarkHub was closed |
| Names | test `names` (failed before) | fixed | "Hollow Knight™" of a store was not the "Hollow Knight" of the list, so its saves were not found. A game called CON, NUL or COM1 could not have a folder of copies |
| Add a game: name, folder, cancel | test `a_name_that_was_typed_is_not_lost_with_the_dialog` | fixed | Closing the dialog of the folder lost the name. A whole disk was taken as a folder of saves: refused, with the reason. Enter goes on |
| From another page, for a game that is not in the library | same test | fixed | The sentence had a hole where the name goes |
| Copies of games that left | tests `copies_of_a_game_that_left_have_their_own_place`, `copies_of_games_that_left_are_still_found` | ok | |
| Keyboard only | test `the_keyboard_alone_opens_a_game_and_goes_back` | ok | Tab, Enter, Escape |
| Send all to the Recycle Bin | read only | VM | |
| When the game closes | read only | VM | |

## Upscalers (`dlss.rs`, `optiscaler.rs`, `fsx.rs`, `upscale.rs`, `upscale_page.rs`)

| Function | How it was tested | Result | What changed |
|---|---|---|---|
| Update the DLSS files, PC off in the middle | test `cut_at_any_moment_the_original_is_not_lost` (failed before) | fixed | Cut at the wrong moment, the next update took the half-written file for the original and the kept one was destroyed. Files now appear whole or not at all, and the record is written first |
| Update twice, back to the original | tests `swap_and_restore`, `an_update_takes_what_is_older_and_comes_back` | ok | |
| Read-only files of the game | tests `a_read_only_file_is_changed_and_comes_back_read_only`, `a_file_in_use_changes_nothing_and_read_only_ones_come_back_so` (failed before) | fixed | Windows refused, and a part was changed. They change, and come back read-only |
| OptiScaler in and out | test `install_twice_and_restore_gives_the_original_folder` | ok | |
| OptiScaler, PC off in the middle of putting in, putting in again or taking out | test `cut_at_any_moment_the_game_gets_its_own_files_back` (failed before) | fixed | After a cut second install, "back to the original" gave files that were not of the game |
| A file of the game in use | test `a_file_in_use_changes_nothing_and_read_only_ones_come_back_so` (failed before) | fixed | A file that had not changed was told as left to put back |
| Refused or changed copies, crafted records | tests `failed_install_rolls_back_and_a_changed_backup_is_refused`, `a_crafted_record_cannot_reach_outside` | ok | |
| OptiScaler.ini, both generations; a newer layout | tests `both_generations_of_the_ini_are_understood`, `ini_keeps_everything_else`, `a_newer_layout_goes_in_with_what_the_person_changed_and_comes_out` | ok | The file is written whole or not at all |
| Anti-cheat | tests `a_game_with_anti_cheat_is_asked_about_first`, `anti_cheat_asks_first_and_what_is_not_there_is_said`, `anticheat_is_found_from_the_binaries_folder` | ok | |
| Downloads: hash, signature, failing | tests `a_release_needs_a_published_hash`, `only_nvidia_signed_files_pass`, `a_download_that_fails_leaves_out_only_the_games_that_need_it` | ok | |
| Update all, stop, one that fails | test `a_batch_does_what_it_can_and_says_the_rest` | ok | |
| List, search, filters, no games, open game | tests `the_games_are_there_at_once_with_what_each_one_has`, `the_search_finds_games_without_an_upscaler_too`, `without_games_the_page_says_where_they_come_from`, `a_game_that_is_open_is_said_before_the_click` | ok | |
| Copy by hand, delete a copy | test `a_copy_is_made_by_hand_and_deleted_after_a_yes` | ok | |
| Sheet of a game and back (Escape, mouse) | test `a_game_opens_and_goes_back_to_its_own_files` | ok | Coordinator: `ui::back_keys` |
| DLSS 5 driver page, frame generation, folder of the game, OptiScaler.ini button | read only | ok | |

## Library (`library.rs`, `library_page.rs`, `game_page.rs`, `discover.rs`, `covers.rs`, `art.rs`, `launch.rs`, `playtime.rs`)

| Function | How it was tested | Result | What changed |
|---|---|---|---|
| Find games: Steam, Epic, GOG, Riot | tests `steam_manifests`, `epic_items`, `gog_folders`, `riot_products`, `the_game_is_told_from_its_helpers` | ok | |
| Find games: Xbox | tests `xbox_folders`, `the_folders_where_xbox_installs` | fixed | Only `X:\XboxGames` was read; the folder that the person chose in the Xbox app was not. Its file `.GamingRoot` is read now. No real one on this PC: the format is from its description |
| Games of the library in the other pages | read only | fixed | The folder was taken from "working folder", which the person may change to any other; now from the program |
| Add by hand, move, remove, ask before | tests `limits_and_required_fields`, `a_game_that_was_here_is_the_same_game`, `removing` | ok | |
| Library file cut or broken | tests `save_recover_and_import`, `a_file_of_before_the_stores_still_reads` | ok | |
| Many games, long names, accents, a game on a disk that is off | pictures | ok | |
| Mouse, arrows, Enter, Escape, tags | tests `the_page_by_mouse_and_keyboard`, `arrows_over_the_covers` | ok | |
| Order, search, filters, hidden, new | test `what_is_shown_and_in_which_order` | ok | |
| A program that is not there | test `the_page_by_mouse_and_keyboard` | ok | Says so |
| Details of a game | tests `what_is_typed_is_not_lost_when_the_hours_change`, `another_page_may_change_the_game_after_this_one_is_left` | ok | |
| Prepare Windows and undo it | tests `undo_is_kept_until_it_works`, `registry_round_trip_in_a_test_key`, `a_plan_only_reads` | fixed | With the record held by another program, a new game wrote over it and what was still to be undone was lost. Now nothing is changed, and it says why |
| Real change of plan, priority, mouse | read only | VM | |
| Playing time, clocks, sleep, midnight | tests of `playtime.rs`, `the_time_of_a_session_that_was_cut`, `a_session_counts_once` | ok | |
| Pictures: covers, logos, icons, none | tests of `art.rs`, `covers.rs`, `steam.rs` | ok | |

## Overlay, limiter, benchmarks, DLL

| Function | How it was tested | Result | What changed |
|---|---|---|---|
| Overlay: on, off, sample, states, shortcuts, tabs | tests of `overlay.rs`, `overlay_page.rs`, `hud.rs`, `hud_panel.rs`, `float.rs` | ok | |
| Overlay: layouts, editor, code to share, CSS | tests of `layout.rs`, `overlay_editor.rs`, `css.rs`, `raster.rs` | ok | |
| Overlay: sessions, records in CSV | tests `log_has_one_file_per_session`, `two_hands_on_the_list_of_sessions`, `a_session_is_kept_when_it_says_something` | ok | |
| Overlay: power, cost, power supply, calibration | tests of `power.rs`, `list_and_search`, `meter_readings` | ok | |
| Overlay over a real game | not run | VM | |
| Limiter: pages, refused games, configuration | tests of `pacer.rs` | ok | |
| Limiter holding a real window | not run | VM | |
| PC benchmark: guide, results, compare, delete | tests of `bench.rs`, `a_small_real_run` | ok | |
| PC benchmark, whole, and cancel | not run | VM | |
| GPU benchmark and stress: score, results, verdicts | tests of `gpubench.rs` | ok | The run itself is read only: it would load the card with the owner asleep |
| DLL: refused programs, list, choice, kinds | tests of `injector.rs` | ok | |
| DLL into a program | not run | VM | |

## Pictures

Looked at, and nothing cut or over something else: library, saves, upscale, overlay, DarkPacer, before and after, GPU benchmark, DLL (Portuguese, 1366x820); a game in library, saves and upscale; library and saves (Portuguese, 960x600); library with a game that is not there, saves, upscale, overlay "when" and "sessions", DarkPacer, before and after, stress test (English, 960x600). Not looked at: overlay editor, scale of 125 to 200 %.

## Only in the virtual machine

Each one is a test that is there. In the VM (with `C:\dh\vm-ok`), with the test program of `dh_games` that cargo made: `<program> --exact <name> --ignored --nocapture`.

1. `saves::tests::vm_copies_go_to_the_recycle_bin`: the copies of a game are in the Recycle Bin and come back.
2. `saves::tests::vm_real_folder_registry_and_exit`: save in the real place, with registry, copied when the game closes, restored.
3. `launch::tests::vm_profile_and_playing_time`: power plan, priority, mouse and compatibility change with the game and are back after it.
4. `optiscaler::tests::vm_real_release_in_and_out` and `dlss::tests::vm_update_an_older_release` (100 MB from NVIDIA): real releases in and out, the folder with the same bytes.
5. `overlay::tests::vm_measures_a_real_window`, `overlay::vm::vm_never_in_the_way`, `vm_the_sample_ends`, `vm_nobody_waits_for_it`, `vm_another_resolution`, `vm_a_killed_darkhub_leaves_nothing`.
6. `pacer::tests::vm_limits_a_real_window`.
7. `bench::tests::vm_full_run_and_cancel` (minutes, fills the disk).
8. `injector::tests::vm_x86_dll`, `injector::tests::vm_harmless_dll`.

## Ideas for the owner

- Games of Ubisoft Connect, EA App and Battle.net are not found by themselves; they are added by hand.
- Copies of saves on two places at once (a second disk, or a folder that a cloud follows).

## Round 2

2026-12-30. The whole change of round 1 in this area was read again as a hostile reviewer, and then what round 1 had only read. "Failed before": the same test was run with the old behaviour and it failed. All the tests of the crate pass.

| Function | How it was tested | Result | What changed |
|---|---|---|---|
| Restore over saves that are hidden or of the system | test `hidden_saves_come_back_and_stay_hidden` (accents and emoji in the path; failed before) | fixed | Windows refused to write over them ("access denied") and the whole restore was undone. They are written, and stay hidden. The same for the files that an upscaler replaces |
| Back up all, when every copy fails | test `copies_that_all_failed_are_not_up_to_date` (both languages; failed before) | fixed | It began with "Nothing changed since the last copies". Now "No new copy", and what failed |
| Back up all, when the disk of the copies goes away in the middle | code only | improved | The same error came once for each game. It stops at the first one |
| The disk of the copies comes back in the same session | test `a_disk_that_came_back_is_noticed` (failed before) | fixed | The copies in it went on missing from the list until "Look again" |
| Restore of a game added by hand, still open | test `a_game_added_by_hand_that_is_open_is_told` (a real program of the test, open) | ok | Refuses, names the program, changes nothing; goes on when it closes. The question before it said that DarkHub cannot know; now that it may not |
| Another copy after an error of the program | test `an_error_in_a_copy_does_not_stop_the_next` | ok | |
| Games of the library in the other pages | test `a_game_of_the_library_is_where_its_program_is` ("start in" another folder, accents, emoji, Unreal folders) | ok | |
| Several files let go over the library, one that is not a game | read only | improved | The good ones came in, but the message did not say which one was left out. It gives its path |
| 3000 games in the library | measured, test build: 1 to 3 ms for each frame, 8 to 10 ms for the frame of a new search | ok | Not measured: the list that saves, upscale and overlay make when each game is in a folder of its own |
| PC benchmark, cancel at the last moment | test `a_cancelled_measurement_is_not_kept` (failed before) | fixed | Pressed when the last part had just ended, the result was kept and the typed name was erased |
| Registry of a restore that fails | read again | open | When the key did not exist and Windows stops in the middle of the import, a part of the key may stay. Not seen, only possible from the code |
| Library, saves, upscale at 960x600 in English | pictures of the real program with a data folder of its own | ok | Nothing cut |

Only in the virtual machine: the same list as round 1, nothing new. `saves::tests::vm_copies_go_to_the_recycle_bin` and `saves::tests::vm_real_folder_registry_and_exit` matter most, since the way files are written changed.
