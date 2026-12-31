# Tools

Files: `rust/crates/tools` (pages `passwords`, `decryption`, `autoclicker`, `cleaner`, `spacesniffer` and `devtools`). Cycle 1, 2026-12-30, over 1.2.0.

There is no text editor, notes page nor compressor in this crate: the notes are those of each password, and what "compacts" is the Cleaner, over the data of the browsers.

On this PC no key, click or copy was sent to Windows, nothing went to the real Recycle Bin and nobody opened the owner's vault: vaults, folders and lists were samples in the temporary folder, the clipboard was a pretend one, and the engine of the autoclicker ran over its `Fake`. What only a real Windows proves is `VM`, with the steps at the end. Names in `code` are tests.

## Passwords: the vault

| Function | How it was tested | Result | What changed |
|---|---|---|---|
| Open with the right password, file damaged inside | `a_damaged_vault_is_not_a_wrong_password` (key data, seal and salt of the content changed, by password and by words), and on the page in `create_unlock_add_and_lock` | fixed | It said "wrong password", so the person would look for another one for ever. Now it says that the password is right and the file is damaged, and unfolds the way back to a kept copy |
| Open a file cut short, empty or of something else | The same test | improved | The message was right; now the ways back open by themselves too |
| Wrong password, wrong words | `opens_and_keeps_what_the_electron_edition_wrote`, `create_unlock_add_and_lock` | fixed | One wrong letter in the 16 words threw all of them away. They stay in the field to be mended, and go away when the vault opens or the page is left |
| Save something huge in the notes | `a_vault_too_big_to_open_is_not_saved` (50 MB of notes) | fixed | It wrote a vault over the 64 MB that DarkHub accepts to read, and the vault never opened again. Refused before writing, with what to do |
| Save, with the disk refusing or the file in use | `a_failed_write_changes_nothing` | ok | In one step: the old file stays whole |
| Two DarkHubs, or another program, over the same vault | `two_copies_do_not_lose_what_the_other_saved` | ok | |
| What was being typed when it locks, or when DarkHub closes | `a_draft_survives_the_lock_encrypted`, `editing_opens_the_entry_that_was_asked_for`, `create_unlock_add_and_lock` | ok | |
| Previous passwords of an entry | `the_previous_passwords_are_kept` | ok | |
| New master password, new words | `copies_of_another_vault_stay_and_new_words_change_the_key`, `life_of_a_vault` | ok | Copies that the old password opens go away; the ones that could not are said |
| Stronger protection for old vaults | `old_protection_is_upgraded_with_a_backup`, `a_file_cannot_ask_for_absurd_work` | ok | |
| Import, merge, copies kept | `life_of_a_vault`, `merging_adds_what_is_missing_and_removes_nothing` | ok | |
| Vault of the Electron edition | `the_electron_vault_is_adopted_and_followed` | ok | It is only read |
| Copy a password | `a_copied_password_is_always_taken_back`, over a pretend clipboard | fixed | When another program was holding the clipboard after the 20 seconds, DarkHub gave up and the password stayed there. Now it tries every second, and a few times when DarkHub closes. What somebody else copied meanwhile is not touched |
| How strong a password is, and the warning of weak ones | `generated_passwords` | fixed | "12345678901234" and "aaaaaaaaaaaaaaaaaaaa" passed as fair or strong. What repeats or only counts up no longer adds to the length |
| Repeated passwords, list, search | `repeated_passwords_are_grouped`, `the_list_says_what_is_known_of_each_entry` | ok | |
| Make a password, codes of two steps | `generated_passwords`, `codes_of_rfc_6238` | ok | |
| Import from a CSV | `a_csv_brings_only_what_is_new`, `what_each_program_exports` | fixed | A list opened and saved again by Excel (Windows-1252) or by PowerShell (UTF-16) with one accent in it was refused as "not a CSV". Both are read now |
| Export | `a_failed_write_changes_nothing` | ok | The file stays encrypted |
| Send to another PC through Susuya | Read only: nothing is uploaded in an audit | ok | Only the encrypted file leaves, and the code has the key of the trip |
| Lock after a while, with the session or before sleep | Read; the reading of the session in `the_question_shows_what_is_being_allowed` | ok, real one `VM` | |
| Extension of the browser | `a_browser_pairs_reads_and_saves`, `which_entry_fits_which_page`, `frames_from_outside_are_checked`, `limits_refill`, `a_question_is_given_up_when_the_extension_cancels`, `registration_keeps_and_restores_what_was_there` (test key of the registry) | ok | |

## Autoclicker, points and recorder

| Function | How it was tested | Result | What changed |
|---|---|---|---|
| Play a list of points | `a_macro_made_on_the_way`, `points_become_a_loop` | fixed | The moves (more than a million in a long list) were made on the thread of the window, which stopped. They are made on the thread that plays them, and stopping meanwhile plays nothing |
| Mouse set for the left hand | `a_left_handed_mouse_still_clicks_with_the_left` (only the rule) | fixed, real one `VM` | "Left" came out as a right click, because Windows swaps what programs send |
| Stop, Pause and Scroll Lock, and nothing left held | `macros_play_stop_and_let_go`, `waits_for_the_keys_of_the_hotkey_to_go_up` | ok | Whatever was down is released, also when it ends in the middle |
| Clicks and their pace, over the window of DarkHub | `clicks_keep_the_pace_and_wait_over_our_window` | ok | |
| Hotkeys | `hotkey_names`, `a_press_counts_once_and_only_with_the_same_modifiers`, `the_first_press_of_a_hotkey_counts` | ok | |
| Record | `records_what_happens_outside_darkhub`, `a_recording_that_ended_alone_is_still_taken`, `a_macro_is_drawn_without_its_keys` | ok | The page warns that a password typed meanwhile is in the macro, and does not show the keys |
| Macro kept, and the one before it | `a_new_macro_keeps_the_one_before`, `the_first_time_reads_the_electron_settings` | ok | Damaged settings are put aside, not written over |
| Open and save .rec, make .exe | `rec_files` | ok | In one step |
| Start and stop on the page, DarkHub closing | `starts_and_stops` | ok | |

## Disk map

| Function | How it was tested | Result | What changed |
|---|---|---|---|
| Move the folder of DarkHub, or the vault, to the bin | `system_places_are_refused` | fixed | One click took all the passwords away. Refused, like the folders of Windows; the rest of what is in that folder may still go |
| Save a report | `a_report_that_fails_costs_nothing`, `totals_and_reports` | fixed | A full disk left half a report and cost the older one with that name, and a folder that was gone from the map gave an empty file with "saved". It takes its place only when it is whole |
| Read again while something moves to the bin | `reading_again_while_something_moves_ends_right` | fixed | Its size could count twice, and the item could stay on the new map. It reads once more |
| Move to the bin | `what_is_moved_stays_as_space_of_the_bin`, `only_a_bin_that_takes_it`, `places_and_records_of_the_bin` | ok, real one `VM` | Where the bin does not take it, it is refused and never deleted for good |
| Links and junctions | `links_are_counted_once` | ok | Not followed and not shown, so nothing past them can be chosen |
| Reading, pause, folders without access, names that others cannot open | `a_pause_keeps_what_is_to_come`, `a_place_that_cannot_be_read_says_why`, `names_that_other_programs_cannot_open`, `sizes_add_up_and_follow_what_leaves`, `records_of_windows` | ok | |
| Files only in the cloud | `what_is_in_the_cloud_stays_there` | ok | Never asked for, and the question warns before moving them |
| Blocks, plan, path, menus | `walks_the_map`, `everything_has_its_place`, `blocks_glide_from_where_they_are`, `the_path_ends_before_the_buttons` and the others of `diskplan` | ok | |
| Filter | `clauses`, `categories` | ok | |
| Drives, network, folders | `drives_know_their_disk`, `this_pc_answers`, `a_place_that_is_not_there_says_so` | ok | |
| Colours that the person gives to an item | Read only | ok | They last while the map is open: see the ideas |

## Cleaner

| Function | How it was tested | Result | What changed |
|---|---|---|---|
| Count, tick, ask, clean, a file in use | `counts_asks_and_then_deletes` in a pretend Windows, `the_sum_follows_what_is_ticked` | ok | Only what was there when it was counted goes |
| What starts ticked | `only_harmless_own_items_start_ticked`, `what_an_update_needs_is_not_ticked` | ok | |
| List of the community | `the_list_is_checked_before_it_is_used` | ok | |
| Leftovers in the registry and their backup | `a_backup_writes_only_where_the_page_cleans`, `one_app_paths_key_is_not_two`, `backups_of_older_versions_are_still_there` | ok, real one `VM` | Nothing of the registry was written here |
| What the registry shows as left over | `one_app_paths_key_is_not_two`; seen in a picture of this PC | fixed | Entries that Windows itself is installed with (files of .NET 1.0) came ticked as "left over from removed programs". They are no longer shown |
| Compact the data of the browsers | `browser_vacuum_shrinks_and_keeps_rows` of the engine | ok | The question asks to close them; an open one is skipped |
| Write over the files before deleting | `shred_overwrites_before_unlink`, `shred_never_overwrites_through_hard_links` of the engine | ok | It says that on an SSD this hardly helps |
| Recycle Bin that got more since it was counted | `vm_a_bin_that_got_more_is_not_emptied` | `VM` | |

## Encrypt and hashes

| Function | How it was tested | Result | What changed |
|---|---|---|---|
| Find out what a text is | `guesses`, `what_can_be_read_comes_first`, `a_pasted_text_opens_by_itself` | ok | |
| Encode and decode | `every_text_mode_goes_and_comes_back`, `bad_input_is_an_error`, `html_names_are_read_as_written` | ok | |
| Encrypt with a password | `opens_what_cryptojs_encrypted` | ok | Wrong password is an error, never garbage, in the format that DarkHub makes |
| Hash of a file | `files_are_hashed_and_compared`, `a_pasted_text_opens_by_itself` | fixed | A published SHA-384 was called "Different from all" when it had only not been worked out, which reads as a file that was tampered with. And a folder dropped there said "access denied" |
| Leaving the page | `a_pasted_text_opens_by_itself` | ok | Text, key and result go, also from Ctrl+Z |

## DevTools

| Function | How it was tested | Result | What changed |
|---|---|---|---|
| Make a password | `text_tools`, `every_tool_draws` | fixed | It was copied into the history of Windows and stayed in the clipboard. Now it is copied like those of the vault. The bits of "aaaaaaaaaaaaaaaaaaaa" also said "strong" |
| JSON | `json_is_moved_not_rewritten` | fixed | A text with thousands of levels asked for gigabytes of spaces. It stops at 500 levels and says so; to minify there is no limit |
| Cron | `cron` | fixed | "*/90" was explained as "every 90 minutes", and it runs once an hour |
| Regular expression, difference, lorem | `regex_marks_what_it_finds`, `text_tools` | ok | A pattern that explodes gives an error, not a frozen window |
| Units, numbers, bases, dates, colours, rule of three | `units`, `typed_numbers`, `bases`, `dates`, `colors` | ok | |
| QR code | `a_qr_code_that_a_phone_reads` | ok | |
| JWT, identifiers, what a pasted text is | `round_trips`, `ids`, `what_is_pasted_chooses_the_tool`, `secrets_do_not_wait_for_the_next_person` | ok | |

## Pictures

Every page and tab was photographed with an empty data folder, in Portuguese at 1366x820 and in English at 960x600, and the disk map also over a sample folder with accents and quotes in its names. Looked at, except the browser tabs of Passwords and Cleaner and the cron tool: nothing cut, covered or in the wrong language. At 960x600 the words "one every" of the autoclicker sat higher than the number beside them (fixed). The states after a vault is opened were only seen by the tests, not in pictures.

## For the virtual machine

1. **Mouse for the left hand.** Settings, Mouse, primary button: right. Autoclicker over Notepad with the button "Left": the text cursor has to move, with no menu. With "Right" the menu opens. Record a click made with the primary button and play it: the same thing happens again.
2. **Move to the Recycle Bin.** Disk map of a folder with `a.bin`, `ação 'x'.bin` and a junction to another folder. Move each file: it has to be in the bin of Windows and be restored from there with its content. The junction must not be on the map and what it points to must stay. Then choose `%APPDATA%\DarkHub Native`: refused.
3. **Lock of the vault.** Open the vault, Win+L, come back: locked. Open it again, put the PC to sleep and wake it: locked.
4. **Clipboard.** Copy a password, look at Win+V: it is not there. Wait 20 seconds and paste in Notepad: nothing comes.
5. **Registry of the Cleaner.** Create `HKCU\Software\Microsoft\Windows\CurrentVersion\Run\Test` = `C:\no\such.exe`, clean it, then "Undo": the value comes back the same.
6. **Bin.** `cargo test -p dh_tools --lib vm_a_bin_that_got_more_is_not_emptied -- --ignored`.

## Round 2

The cleaner had most of the attention, with its engine, which is another crate (`native_cleaner`) and was changed too. Tests: `cargo test -p darkhub_cleaner --lib`, 22 pass; `cargo test -p dh_tools --lib`, 117 pass, 5 are ignored (one empties the real bin, four read or measure this PC).

| Function | How it was tested | Result | What changed |
|---|---|---|---|
| Downloaded list: a rule over the folder of DarkHub | `what_darkhub_keeps_is_never_reached`, in a pretend Windows. Before the fix the vault was deleted in it | fixed | "darkhub" was protected and "DarkHub Native", where the vault, the settings and the clips are, was not. Everything that starts with "darkhub" is, and `.dhv` files in any folder. No real list was seen with such a rule |
| Downloaded list: another way of writing a protected folder (`Vault.`, `DARKHU~1`) | the same test | fixed | Windows opens the same folder, and the check compared the letters (that it got through before is from reading: the test stopped at the line above). Such names are refused, with the reason in both languages |
| What browsers keep beside the databases of passwords and bookmarks (`-wal`, `-shm`, `-journal`) | `what_is_beside_a_protected_database_stays` | fixed | A wide rule could delete it, and with it the newest passwords and bookmarks |
| Registry: "left over from removed programs" | `scan_backup_clean_and_restore`, with one more case | fixed | A program that is there, written in App Paths with an argument after its name, was shown as removed, and came ticked |
| Registry: a drive that is not connected, a path that cannot be read, apps of the Store, the backup | the same test and reading | ok | None is taken for a missing file; without a backup nothing is removed |
| DarkHub closed while the Cleaner counts | Seen on this PC: 84 files `dh-cleaner-<letters>.json` in the temporary folder, since December 24 | fixed | The list of what to count went through a file, removed only at the end. It is now given straight to the engine, with no file. The old ones go with the temporary files |
| `ExcludeKey` of the list with a file name | read only | ok | Keeps the whole folder: it errs to the safe side |
| Count, tick, clean, stop, count again | read only (`cleaner.rs`, `engine.rs`), over the tests of round 1 | ok | What came after the count stays; half a count is not used |
| Diffs of the other pages (`clicker`, `autoclicker`, `csv`, `convert`, `decryption`, `devtools`, `diskbin`, `diskmap`, `passwords`, `vault`) | read only | ok | Nothing found |

`DarkHub.Cleaner.exe`, the same engine as a program apart, was not built again: it only has these fixes after `npm run build:cleaner` and `npm run integrity`. The Rust edition has the engine inside.

## Ideas for the owner

- The colours given to items of the disk map are lost with the map. They could be kept for each drive.
- The vault warns of weak and repeated passwords. It could also warn of the ones nobody changed for years, with the date it already has.

Added later by the coordinator: a file called `=...` no longer runs as a formula when the CSV of the disk map is opened in a spreadsheet (`totals_and_reports`); DarkHub waits for a registry backup that is going back before it closes (read only); the macro recorder uses Ctrl+Shift+F3 and F4 when nobody chose others, because F7 and F8 are of the clips. Who already saved F7 and F8 keeps them. The text typed in the hash and JSON tools of DevTools stays after leaving the page, on purpose: only passwords, tokens and keys are cleared.

## Cycle 2, 2026-12-31

Over 1.2.1. What rounds 1 and 2 proved was not repeated: this looked at `read only`, at the ideas that were certain, at wrong input, and at every page in pictures.

| Function | How it was tested | Result | What changed |
|---|---|---|---|
| Cleaner, registry: "left over from removed programs" | Seen on this PC with `--shot cleaner ... registry`; `scan_backup_clean_and_restore`, with one more case | fixed | Windows 11 brings an entry in App Paths for a file that it does not ship (`SystemApps\MicrosoftWindows.Client.Core_...\ShellMcpServers.Packaging.exe`). It was shown as left by a removed program, already ticked. What is inside a package of Windows or of the Store is of Windows, and is left alone. After the fix the same page on this PC says that nothing is left |
| Cleaner: every built-in rule | `every_builtin_rule_in_a_whole_tree`: a made-up Windows with documents, saves, passwords and bookmarks among the junk, each rule counted and then cleaned | ok | The bytes counted are the bytes that went, and everything else stays |
| Ciphers: open data that OpenSSL encrypted | `opens_what_openssl_encrypted`, with texts made by OpenSSL 4.1 (AES and 3DES, plain and with `-pbkdf2`). Checked first by hand that the old way gives another result | fixed | "AES-256-CBC (OpenSSL)" only opened what CryptoJS or OpenSSL before 1.1.0 (2016) made; anything newer said "wrong password". The three ways are tried. What it writes did not change. `-iter` with another number is not opened: the data does not say it |
| Hashes and HMAC | `every_hash_against_another_program`: against Python, with a key longer than a block | ok | |
| Disk map: colours given to items | `colours_stay_with_the_place` | improved | They were lost with the map, also after five minutes on another page. They are kept for each place read (the last 20) |
| Cleaner: registry backup and undo, orphans of the bin | read only (`registry.rs`, `recycle.rs`, `cleaner/parts.rs`) | ok | Without a whole backup nothing is removed; links are never followed |
| Passwords, bridge of the browser, autoclicker page, developer tools | read only over the tests of rounds 1 and 2, which pass | ok | Nothing found. The real vault was never opened |
| Pictures: passwords, passwords/browser, ciphers, ciphers/aes, ciphers/hash, autoclicker, autoclicker/recorder, cleaner, cleaner/registry, cleaner/browsers, disk map (with a folder of accents and Japanese), developer tools | `--shot` with an empty data folder. The first view of each page in Portuguese at 1366x820 and in English at 960x600; each tab in one of the two | ok | Nothing cut, covered or in the wrong language |

Tests on the final code: `cargo test -p dh_tools --lib`, 120 pass, 5 are ignored; `native_cleaner`, 23 pass.

Decided not to do: warn of passwords nobody changed for years. Age alone is not a reason to change a password (NIST SP 800-63B), so the warning would send people to do work for nothing.

`DarkHub.Cleaner.exe`, the same engine as a program apart, was not built again (`npm run build:cleaner` and `npm run integrity`). The Rust edition has the engine inside.

**VM.** Nothing new. The steps under "For the virtual machine" stay, with `vm_a_bin_that_got_more_is_not_emptied`.

## Cycle 3, second look, 2026-12-31

The diff of cycle 2 was read line by line. "Broken on purpose" means: in a copy of the project outside the tree, the line was undone and the test named here failed.

| Function | How it was tested | Result | What changed |
|---|---|---|---|
| Developer tools: JSON with a mistake | Used through the page; `a_mistake_in_json_is_told_in_words` | improved | The message came only in English, also with DarkHub in Portuguese. Line, column and what is wrong are now in the language of the app |
| Disk map: network drives | Read; not run as another account | fixed | With DarkHub opened by the password of another account, it listed the drives of that account. Now those of who is at the desktop |
| Passwords: browser, with DarkHub opened by the password of another account | Read: the browser looks in the registry of its own account, and could not open the folder of the other | improved | The switches said "on" and nothing ever came to the browser. The page now says why. Making it work across accounts would open the vault of one account to another, and was not done |
| Passwords: list, warnings, browser, safety, new password | Used by `create_unlock_add_and_lock`; five views of a made-up vault in pictures, five sizes, both languages | ok | |
| Bridge of the browser: a page without encryption, a token of another browser | `which_entry_fits_which_page`, `a_browser_pairs_reads_and_saves`; both broken on purpose | ok | |
| Import from a CSV: only what is new | `a_csv_brings_only_what_is_new`; broken on purpose | ok | |
| Autoclicker: clicker, points, recorder | `starts_and_stops` with a pretend mouse; pictures of the three tabs | ok | |
| Developer tools: the 16 tools | `every_tool_draws` and the tests of each; a picture of each at 1366x820 in Portuguese | ok | |
| Ciphers of the newer OpenSSL | `opens_what_openssl_encrypted`; broken on purpose | ok | |
| Disk map: colours kept for a place | `colours_stay_with_the_place`; broken on purpose | ok | |
| Cleaner: entries of the packages of Windows | `scan_backup_clean_and_restore`; broken on purpose | ok | |

VM, by hand: as a standard account, open DarkHub with the password of an administrator. Passwords, Browser must show the notice, and the disk map must list the network drives of the standard account.

Tests on the final code: `cargo test -p dh_tools --lib`, 121 pass, 5 are ignored; `native_cleaner`, 23 pass.
