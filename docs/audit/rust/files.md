# files: the file explorer of DarkHub (`rust/files`, `DarkHubFiles.exe`)

Round 1, 2026-12-30. "Test" names a test in `rust/files/src`; "picture" is a `--shot` looked at (1180x740, 1000x640, 700x450, Portuguese and English); "probe" is a throwaway test, run and removed. The tests press keys and the mouse in the real interface without a window; the file operations are the real ones of Windows, in a temp folder.

| Function | How it was tested | Result | What changed |
|---|---|---|---|
| Rename: one | tests `a_new_name_a_new_folder_and_back`, `a_name_that_cannot_be_is_written_again` | fixed | Reserved names (NUL, COM1, LPT9.old) and control characters did nothing or made a file that other programs cannot open: refused with the reason, and what was written stays. A name being written when the field went out of sight or the file was gone left the keyboard dead. Another tab or folder now takes the name instead of dropping it |
| Rename: another ending | same test | improved | Says that the file may open in another program, with Undo |
| Rename: only capitals | test `only_the_capitals_change_and_go_back_and_many_at_once` | fixed | Had no undo |
| Rename: several at once, Tab to the next | test `many_names_at_once_and_one_after_the_other` | improved | New: `name (1).ext`, each keeps its ending, never over one that exists. A click on another file ends the name and does not touch that file |
| New folder, new file | tests `a_new_name_a_new_folder_and_back`, `a_search_lives_through_what_happens_to_it` | fixed | Out of a search the new one was not in sight and could not get its name |
| Copy, cut, paste, move, duplicate | tests `files_are_copied_moved_named_binned_and_all_goes_back`, `the_same_disk_moves`, `undo_goes_one_at_a_time_and_is_not_lost` | fixed | Cut and paste cleared the clipboard before the move: given up, the cut was lost (this part read only). A move says so, with Undo |
| Choice after a long operation | test `what_ends_later_does_not_take_the_choice_away` | fixed | The end of a copy took the choice away from what the person chose meanwhile: Delete would have hit other files |
| Conflicts (replace, skip, both) | probe: nothing is replaced in silence | VM | The dialogs are the ones of Windows |
| Undo | test `undo_goes_one_at_a_time_and_is_not_lost` | fixed | Given up in the middle it said "Desfeito" and was lost; two quick Ctrl+Z ran together, the second before what it needed |
| Delete, delete for ever | tests `files_are_copied_moved_...`, `long_places_and_files_in_use`; probe | ok | A file in use stays, and it says so |
| Links and junctions | tests `deleting_a_link_never_touches_where_it_leads`, `a_link_is_told_and_not_followed` | improved | The target always stayed. The kind column now says "Link de pasta" |
| Paths over 260 characters | test `long_places_and_files_in_use` | ok | |
| Cursor after the folder changes | test `the_cursor_stays_on_its_file_and_a_folder_that_goes_says_so` | fixed | It kept the number of the line, so another file was under it |
| Folder deleted, disk taken out | same test (deleted folder) | fixed | Files that were gone stayed on the screen. Now it says why, and comes back alone when the folder does |
| Folder changed by another program | same test | ok | |
| Search in the folder and below | tests `search_goes_down_and_forgets_accents`, `a_search_lives_through_what_happens_to_it`, `the_end_of_a_disk_is_the_end_of_its_list` | fixed | F5 or Ctrl+H in a search left it turning for ever. A disk taken out in the middle repeated the error for ever. Over 5000 results it stopped without a word: now it says there are more. After a change only the results are looked at again, not the whole disk |
| Back, forward, up, places, recents | tests `in_and_out_of_folders_and_tabs`, `what_is_written_in_the_address` | fixed | Folders that do not exist went into the recents |
| Address | tests `what_is_written_becomes_a_place`, `what_is_written_in_the_address` | improved | The disk was asked on the thread of the window (another computer that is off would freeze it): now aside. `~`, real capitals of the path. `cmd`, `powershell`, `wt` open there (read only) |
| Errors in words | test `words_and_commands`; picture `gone` | improved | Was "(os error 5)" |
| Tabs: open, close, drag, reopen, others | test `tabs_close_come_back_and_change_places` | improved | New: drag to another place, Ctrl+Shift+T, menu of the tab |
| Many tabs | test `forty_tabs_stay_beside_the_buttons_of_the_window` | fixed | From 10 tabs at 700 wide (20 at 1180) they went under the window buttons |
| Six views | pictures of list, tiles, medium, large, huge; test `the_wheel_with_ctrl_and_the_cursor_alone` | improved | Ctrl and the wheel change the view |
| Sort and group, kept per folder | tests `folders_come_first_and_numbers_count`, `together_by_what_they_have_in_common`, `each_folder_keeps_its_way_and_groups_are_walked`; probe with 400 thousand triples of names | ok | |
| Click, Ctrl, Shift, arrows, letters | tests `the_mouse_and_the_arrows_choose`, `the_wheel_with_ctrl_and_the_cursor_alone` | improved | Ctrl+arrows and Ctrl+Space. The first arrow after a delete begins where the file was |
| Rectangle of the mouse | test `the_rectangle_of_the_mouse_and_the_other_keys` | ok | |
| Other keys: Alt+D, F4, F3, Ctrl+E, Ctrl+Shift+C | same test | improved | New, as in the explorer of Windows. Ctrl+D (delete) read only |
| Drag inside | test `a_file_is_dragged_into_a_folder` | ok | |
| Drag to and from other programs | read only | VM | |
| Right menu | test `the_menu_has_its_size_and_leaves_with_escape`, `an_archive_is_made_and_opened_from_the_menu` | improved | New: rename all, open as administrator, properties and the menu of Windows for places and disks, empty the Recycle Bin (Windows asks). The new entries that call Windows are read only |
| Opening | test `a_disguised_program_is_asked_about`, `a_shortcut_to_a_folder_leads_there`, `too_much_is_not_opened_at_once` | improved | A disguised program is asked about first. A shortcut to a folder opens here. Over 20 files or 12 folders at once is refused with the reason |
| Disguised names | test `a_program_that_hides_what_it_is`; pictures: double ending, 60 spaces, reversed letters (RTLO) | improved | More kinds of programs known (scr, com, pif, jar, vbs...) |
| Hidden files and endings in sight | test `hidden_files_are_in_sight` | improved | While Ctrl+H hides them the foot says so, with a button (picture); it is never kept for the next time |
| Details panel | picture; test `a_text_is_read_and_a_program_is_not` | fixed | Text in the old Windows alphabet had wrong accents. A file that changed kept the old look (read only) |
| Small pictures | test `a_picture_and_the_icon_of_a_program`; pictures: broken, 12000x9000, 20x20 | ok | |
| Memory of the pictures | test `pictures_that_went_by_leave_the_memory` | fixed | Grew with every picture seen; now up to 256 MB, and those that went by are not made |
| Videos | picture: mp4 and mkv made for it, one cut in the middle, webm | ok | The cut one, and webm VP9 on this PC, show the icon: Windows makes no picture of them |
| Compress | tests `in_and_out_again`, `what_could_not_be_read_is_told` | fixed | A file in use stayed out of the archive and it said nothing: whoever deleted the original lost it |
| Extract | tests `in_and_out_again`, `a_password_is_asked_and_what_is_broken_says_so`, `a_tar_inside_another_comes_out_whole`, `nothing_comes_out_beside_its_folder` | ok | With several parts chosen, only the first is opened (test `names`) |
| Bombs, no space | test `it_stops_before_the_disk_is_full` | improved | Stops while 300 MB are left |
| Disks | tests `the_disks_of_others_come_later`, `the_cursor_stays_...` | fixed | A network disk that does not answer held all the others. A disk plugged in appears within a second, a locked one says so (both read only) |
| 100 thousand files | probe with real files | ok | Read 0.1 s, open 0.6 s, sort up to 0.37 s, worst picture 11 ms (84 ms when a reload arrives) |
| At rest | test `at_rest_nothing_is_drawn` | ok | Nothing is drawn |
| 700x450, both languages | pictures | fixed | The date in English was in the Brazilian order |
| Scale 125 to 200 % | not tested | VM | |

## Open

- Paste of files that are not on a disk (an attachment of Outlook, a picture of a browser) does nothing.

## Only in the virtual machine

1. Conflicts: copy `a.txt` over another `a.txt`, answer replace, skip and keep both, then Ctrl+Z after each.
2. Elevation: delete and create a file in `C:\Program Files`, accept and then refuse; the file stays when refused and no "Desfeito" shows.
3. Close the window in the middle of a copy of 5 GB and with the conflict dialog open: no half file may stay without a warning.
4. USB stick: open a folder in it, take it out, put it back; delete a file in it (Windows warns that it is for ever); "Mais opções do Windows" on the disk, eject.
5. Network disk: map one, turn the other computer off, open Home and write its path in the address: the window must not freeze.
6. BitLocker: a locked disk says "Trancado pelo BitLocker"; its folder says why it does not open and offers "Abrir no Windows", which asks for the password.
7. OneDrive: a file that is only in the cloud is not downloaded by the list nor by the panel.
8. Drag a file to and from the explorer of Windows and a browser, with Ctrl and Shift; copy here and paste there, and the opposite; cut, paste, refuse, paste again.
9. Scale 100, 125, 150 and 200 %, and the window taken from one screen to another with another scale.
10. Menu entries that call Windows: open as administrator, open with, properties, empty the Recycle Bin, `cmd` in the address.

## Ideas for the owner

- Redo (Ctrl+Y).
- Paste and drop of files that are not on a disk, through Windows.
- Column with the date of creation.
- Name of the folder in the title of the window: needs `rust/desk/engine/src/shell/swap.rs` to accept it (it compares the exact title).
- Reconnect the network disks that Windows remembers.

Added later by the coordinator: a Linux archive with links failed whole for whoever is not administrator (7-Zip ends with code 2). Now the files come out and the page says that the links stayed out (`the_links_of_linux_do_not_keep_the_files_in`, in `pack.rs`).

## Round 2

2026-12-30. Every test named here is in `rust/files/src`. The ones of a line that says `fixed` were seen failing without the fix, but for the ones that say in their line how it was seen, or `read only`.

| Function | How it was tested | Result | What changed |
|---|---|---|---|
| Drag in the results of a search | test `a_result_let_go_on_the_list_stays_where_it_was` | fixed | The empty part of the list was a place to drop: a hand that shook over a result moved the file out of its folder, into the one where the search began. In a search only the folders in sight take files |
| Undo: a part does not go back | tests `what_did_not_go_back_can_still_go_back`, `what_is_said_is_what_happened` | fixed | With one file in use it said "Desfeito" and forgot that file. Now what still can go back stays for the next Ctrl+Z, and it says that only a part went; what is not there any more is counted |
| Undo: two with the same name | test `two_with_the_same_name_do_not_change_places` | fixed | Of `x\a.txt` and `y\a.txt` moved together, the second in the place of the first, Undo had two ways back for one file |
| Undo: Ctrl+Z held | test `a_key_that_is_held_counts_once` | fixed | One key press with four repeats took back all three operations that there were; it could be up to 40. A key that is held counts once for undo, delete, new folder, new tab, close tab, open and rename; arrows go on, and writing too |
| Delete pressed twice | same test | fixed | The second one looked for the same files, and its error could take the place of the message with Undo (the error was seen in the operation, not in the window) |
| Words after a move, a delete, an extraction | test `what_is_said_is_what_happened` | fixed | It said how many were asked for, and offered Undo for all, also for the ones that joined a folder or took the place of a file. Now: how many went, and how many of them do not come back |
| Folder that joins another, only to read, into itself, where there is nothing | test `what_joins_a_folder_is_kept_and_nothing_goes_into_itself` | ok | Nothing was lost |
| Copy that ends while the person writes in the search | test `what_ends_later_does_not_take_the_search_away` | fixed | What was written was wiped |
| Extract: names that differ only by capitals | test `two_that_are_one_here_both_come_out` | fixed | `A.txt` and `a.txt` of a Linux archive: one took the place of the other in silence. Both come out, one as `a_1.txt` |
| Extract: links that lead out | test `a_link_does_not_let_anything_out` | ok | Symbolic with `..` and with a whole path, and hard ones: nothing is written outside |
| Extract: Windows names, very long places, emoji | test `strange_names_and_long_places_come_out` | ok | |
| Extract, compress: given up in the middle | test `given_up_in_the_middle_nothing_stays` | ok | All or nothing, and nothing in the temporary folder |
| Extract: what was left in the temporary folder by one that was ended in the middle | read only | improved | With the same number of process, its files would have come out with the new ones. A folder that exists is not used |
| Extract: which one is bad | test `what_is_said_is_what_happened` | fixed | Of several, it said "este arquivo está danificado" and not which |
| Extract, compress: errors | test `what_goes_wrong_is_told_in_words` | fixed | "ERROR:" and nothing else, "ERROR: CRC Failed". Damaged, cut, empty and with a part missing say that they are damaged |
| Compress: two with the same name, of a search | same test | fixed | It said "ERROR:". Now it says which name and what to do |
| Compress and extract on a small disk | test `a_small_disk_takes_archives_too` | fixed | It stopped with less than 300 MB free: a stick of 256 MB never took one. Now also up to 5 % of the disk (by the numbers, no real stick) |
| Stop, with two archives at once | read only | fixed | It stopped all; the foot shows one. Now only that one |
| Long messages | test `a_long_message_stays_in_the_window` | fixed | They were in one line and went out of the window on both sides: of the links of Linux and of what stayed out of an archive, only the middle was read |
| Rename several of different folders | test `a_result_let_go_on_the_list_stays_where_it_was` | fixed | F2 did nothing (seen in the code). It says why |
| Rename, and the tab is closed | test `a_name_that_cannot_be_is_written_again` | fixed | The name was lost; another tab already took it |
| Drop over the bars, with the first page or the side scrolled | read only | fixed | A card that the wheel took under the bar still received files there |
| Results of a search, in icons or with long names | pictures 960x600 and 640x420, English | improved | The folder of each one was nowhere: the details panel now has a line for it (this line was compiled, not seen in a picture) |
| Details panel: a file that changes, a folder; Ctrl+D | test `the_panel_follows_the_file_and_ctrl_d_bins_it` | ok | Were read only in round 1 |

Open:

- Files dragged out of a program that deletes them as soon as they are let go (7-Zip, WinRAR, some mail programs): the copy runs aside and may find them gone. Not proven, it needs a real drag: step 11.
- Ctrl+Z while a long copy is still running takes back what was done before it (read only).
- Compressing without 7-Zip (only the `tar` of Windows), with files of several folders: the command was changed and tried by hand, not through the program.

More for the virtual machine:

11. Drag a file out of the window of 7-Zip and of WinRAR into a folder here: it arrives whole.
12. Move three files with one open in Word: "Ignorar" in the window of Windows, and the message says 2; Ctrl+Z with that same file open: "Só uma parte voltou", close Word, Ctrl+Z again brings the rest.
13. A stick of 256 MB or less: compress and extract in it; a full one: "Parado", and nothing stays.
14. Cut on C:, paste on another disk, cancel in the middle: each file is in one of the two places, whole.

## Round 3 (2026-12-30): the windows of files, dragging out and copying

Asked by the owner. Virtual machine: Windows 11, one monitor, the build of this tree.

| What | How it was checked | Result |
|---|---|---|
| Dragging to a program and to a page in Edge: beside, in front of our window, and from an elevated copy | VM, 6 of 6 arrived | fixed: with the other window in front of ours the pointer still counted as inside |
| Maximized, over the dock, one window and two | VM: the window came, and the file arrived | new (`desk/engine/src/shell/carry.rs`) |
| Picture that goes with the mouse | VM, seen | was a yellow folder on a white square |
| Same name: replace, skip, keep both, the same for the others, cancel | tests in `task.rs` and `app.rs`; VM, seen | new window (`tell.rs`), step 1 done |
| How far it is, pause, stop | `a_large_copy_waits_and_stops`, 600 MB; VM, seen | new |
| Closing in the middle | VM: "Fechar quando terminar" minimized, 12,000 files whole, the program ended | new, step 3 done |
| In use, no permission, disk full, over 4 GB in FAT32 | `what_could_not_be_done_is_told_and_tried_again`, `one_in_use_inside_a_folder`; the others only read | new |
| Protected folder: refuse, copy, replace, bin, undo, new folder | VM, with the shield set to accept by itself | step 2 done; the shield itself, refused by hand, was not tried |
| Many small files | `many_small_files`: 4,000 files, 11.4 s with the engine of Windows, 1.4 s with ours; replacing them, 29 s and 3.7 s | `swift.rs`; links and what fails are left for Windows |
| Another disk | `moving_to_another_disk` (C: to D:) and back with undo | ok |
| Delete on a stick or a network disk | read only | now asks before, since there is no bin |

Still for the virtual machine: steps 4 to 14, and a copy to a disk that fills up.

## Cycle 2, 2026-12-31

**No test of this cycle was run.** The code and its tests compile with no warning (`cargo check --tests`). The run of the four crates on this PC was stopped by a safeguard and was not tried in another way. "Not run" below means that a test is written and waits.
The tests of this crate put files in the real Recycle Bin of who runs them and take them out by name (`Sweep`): run them in the virtual machine.

| What | How it was looked at | State | Note |
|---|---|---|---|
| Ctrl+Z during a long copy (`Act::Undo`, `done`) | Read only, no test written | changed and not proven | It took back what was done before the copy. Now it asks to wait or stop; for a quick one it waits and takes that one back |
| Paste and drop of files that are on no disk (`loose.rs`) | Tests `a_name_never_leaves_its_folder` and `what_a_mail_program_gives_is_written_and_goes_back`, not run | new and not proven | Attachments, remote desktop, 7-Zip. A name cannot leave the folder. The question about equal names and Undo are the ones of any copy |
| A large one dropped (`Target::Drop`) | Read | open | The window waits until it is written: the other program lets go of it right after. Paste does not have this |
| `swift`, `task`, `pack`, most of `app` | Read | read only | Nothing else found |
| Pictures of the explorer, cloud files, disk full, network folders | Not done | open | |

VM (Windows 11 only):

15. Drag from an open 7-Zip archive and from a mail to a folder, copy a file in a remote desktop and paste it here: they arrive whole, with the question for equal names, and Ctrl+Z takes them out.
16. Ctrl+Z during a copy of 5 GB: it says to wait, and nothing goes back. After the end, Ctrl+Z takes that copy back.

## Cycle 3, second look, 2026-12-31

The tests of `desk_model`, `desk_engine`, `dh_files` and `dh_desk` were not run: a safeguard refuses them on this PC. They are only built. "Not run" below means that a test waits for the virtual machine.

| What | How it was looked at | State | Note |
|---|---|---|---|
| Dropping what is on no disk (`loose::Held`, `Target::Drop`) | Test `a_mail_a_folder_in_two_ways_and_who_waits`, not run | changed and not proven | When the other program can wait (`IDataObjectAsyncCapability`), the files are written away from the window, with progress and stop. One that cannot wait still holds the window: that is the rule of OLE |
| A folder `DarkHubFiles-loose-*` that is not of this run (`loose::home`) | Same test, not run | changed and not proven | Copying from a folder left behind by an earlier run would delete it whole. Now only folders made by this run are deleted |
| Attached messages (`.msg`, ISTORAGE) | Same test, not run | changed and not proven | They were refused |
| Mark of the internet (`ZoneIdentifier`) | Same test, not run | changed and not proven | It was lost: a program from a mail opened without the warning of Windows |
| Long names, equal names, a file and a folder with one name (`safe`, `fill`) | `a_name_never_leaves_its_folder` and the test above, not run | changed and not proven | A name over 255 made the paste fail. Case is compared as Windows does |
| What the other program did not hand over | Read | changed and not proven | The reason is said. Before, nothing happened |
| Ctrl+Z while something is extracted or compressed (`Act::Undo`) | `undo_goes_one_at_a_time_and_is_not_lost` (extended), not run | changed and not proven | It says to wait or stop, as with a copy |
| Copy, move, undo, conflicts, cancel, another disk (`shell.rs`, `task.rs`, `swift.rs`) | Diff read line by line | read only | No loss of data found |
| Window in pictures: home, list, icons, tiles, huge, search, name, password, copying, leaving, empty | 46 pictures, both languages, 1366x820 and 960x600 (tiles and huge in one of each), all looked at | ok | Closes the open item of cycle 2. The right-click menu is not in them: the word `menu` of `--shot` does nothing |
| English words | Pictures | fixed | "left 10 s" is now "10 s left", and "Picture PNG" is "PNG Picture", seen in a new picture |
| Tests that put files in the real Recycle Bin | Each test read | fixed | 15 are now `#[ignore]`, `vm_` and `only_in_vm()`; `Sweep` checks it too. The rest use a temporary folder, but renaming and moving there still adds to the undo list of Explorer |
| Files left in the temporary folder when the program is ended in the middle | Read | open | Cleaning of Windows takes them |
| Cloud files, disk full, network folders | Read only | open |  |

VM (Windows 11 only):

17. `cargo test -p dh_files`, then `-p dh_files -- --ignored vm_ --test-threads=1` (it needs a second disk for `vm_moving_to_another_disk`). The 15: `vm_files_are_copied_moved_named_binned_and_all_goes_back`, `vm_only_the_capitals_change_and_go_back_and_many_at_once`, `vm_deleting_a_link_never_touches_where_it_leads`, `vm_two_with_the_same_name_do_not_change_places`, `vm_what_did_not_go_back_can_still_go_back`, `vm_what_joins_a_folder_is_kept_and_nothing_goes_into_itself`, `vm_a_folder_that_joined_another_goes_back_whole`, `vm_moving_to_another_disk`, `vm_stopped_on_the_way_to_another_disk`, `vm_the_window_asks_about_two_with_the_same_name`, `vm_what_could_not_be_done_is_told_and_tried_again`, `vm_the_panel_follows_the_file_and_ctrl_d_bins_it`, `vm_a_key_that_is_held_counts_once`, `vm_what_is_said_is_what_happened`, `vm_what_a_mail_program_gives_is_written_and_goes_back`.
18. Drag a file of 2 GB from a program that waits (a zip folder of Windows): the window goes on answering, shows progress, and Stop leaves nothing behind. From one that does not wait, it arrives whole.
19. A mail from Outlook to a folder: a `.msg` that opens. A program attached to a mail: Properties shows "came from another computer".
20. Ctrl+Z while a large zip is extracted: it says to wait, and nothing goes back.
