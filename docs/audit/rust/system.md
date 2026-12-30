# System: home page, security, real time, maintenance, PowerShell, post-install, crashes, DarkOS

Files: `rust/crates/system` (pages `dashboard`, `security`, `realtime`, `maintenance`, `powershell`, `setuphub`, `crashes`, `darkos`). Cycle 1, 2026-12-29 and 30, over 1.2.0.

Nothing of Windows was changed. What writes was tried on files in the temporary folder, or over a pretend state; a "fake Windows" is a folder of the test. What only a real Windows can prove is `VM`, with the steps at the end. Pictures were taken of every page and tab in Portuguese at 1366x820 and of most in English at 960x600, not as administrator, with the program as it was before these changes: they show the problems. The DarkOS overview and the optimizer tab of Real time were taken again after them.

The tests named for a `fixed` line were written together with the correction. They were not run against the old code.

## Quarantine and its way back (`quarantine.rs`, `acl.rs`)

| Function | How it was tested | Result | What changed |
|---|---|---|---|
| Isolate: scrambled copy, read back, then the original goes | `goes_in_scrambled_and_comes_back_equal` | ok | |
| Isolate through a link | `a_folder_that_is_a_link_does_not_lead_an_administrator_into_windows` | fixed | The file was read through the link and then deleted by its name: of a link only the link went, and the threat stayed while DarkHub said "isolated". Now the open file itself is deleted, and its real place is recorded. A link into Windows or Program Files is refused |
| Isolate a file that changed since it was recognised | `only_the_file_that_was_recognised_goes` | fixed | It was hashed, closed and opened again: another file with the same name could go in its place. Now the hash is of the same open file, and another one stays |
| Isolate a read-only file, or one in use | same test, `it_comes_back_with_its_rights_dates_and_attributes` | fixed | Read-only failed. In use still says so, and leaves nothing half done |
| Give back: bytes | `goes_in_scrambled_and_comes_back_equal` | ok | |
| Give back: rights, owner, dates, attributes | `it_comes_back_with_its_rights_dates_and_attributes`, `only_the_rights_of_the_file_itself_are_carried` | fixed | The file came back with the rights of the folder and the date of today. Now it has its own rights, dates and attributes. In another folder it takes the rights of that folder. Records of 1.2.0 still work, without these |
| The folder is changed for a link while the file comes back | `the_rights_of_a_threat_go_to_no_other_file` | ok | Rights, dates and attributes are given to the open file, not to a name: the rights of a threat may let everybody in |
| Give back into a folder that became a link to Windows | `a_folder_that_is_a_link_does_not_lead_an_administrator_into_windows` | fixed | The refusal only looked at the words of the path |
| A forged record in the old folder, open to everybody | `a_record_that_anybody_can_change_does_not_write_into_windows` | ok | Rights are not taken from such a record |

## Cleaning (`temp.rs`, `pstools.rs`)

| Function | How it was tested | Result | What changed |
|---|---|---|---|
| Temporary files: never follows links, keeps what is open and what is of today | `deletes_files_keeps_open_ones_and_never_follows_links`, `a_folder_being_cleaned_cannot_be_swapped` | ok | |
| TEMP that points at the folders of the person | `refuses_folders_with_the_users_things`, `the_folders_of_the_person_are_known` | fixed | Documents, Desktop, Pictures, Music, Videos or Downloads moved to another drive were not known: with TEMP set to one of them, or to the folder over it, their files over a day old would have gone |
| Stop, two at once, the number that is kept | `the_sum_only_grows_up_to_the_end_and_can_be_stopped`, `a_cleaning_takes_the_place_of_a_count`, `the_saved_number_comes_back` | ok | |
| "Clean old files" tool: refusals | `important_folders_are_never_cleaned`, `the_folders_of_the_person_are_known` | fixed | The same moved folders are refused. Downloads stays allowed on purpose: it goes to the Recycle Bin, after a preview and a question |
| "Clean old files", large files, duplicates | `file_tools_on_a_test_folder` | ok, the real send to the bin `VM` | The last two only list, and delete nothing |
| Recycle Bin, leftovers of Windows Update | Read | read only, `VM` | |

## Hosts file (`hosts.rs`)

| Function | How it was tested | Result | What changed |
|---|---|---|---|
| Lists and trackers together, and out in any order | `blocks_leave_in_any_order_and_the_file_comes_back` | fixed | With both on, applying the lists again joined the first line of the trackers to the last line of the person: the trackers could never be taken out. Now the text of the person comes back byte by byte, and a file already joined by 1.2.0 comes apart |
| Write: copy, change in one step, read back | `the_file_is_copied_replaced_and_locked_again` | fixed | A file in the letters of an old Windows was changed well and then told as "not written". A read-only file lost its lock, and its own rights. In use says so and changes nothing |
| The last twenty copies and the first one are kept | same test | ok | |
| Editing by hand while something else changes it | Read (`powershell.rs`) | read only | |

## Real time (`realtime.rs`, `realtime_page.rs`, `pulse.rs`, `memory.rs`, `clam.rs`, `feeds.rs`)

| Function | How it was tested | Result | What changed |
|---|---|---|---|
| A threat that the antivirus or the person already took away | `a_threat_that_is_gone_is_not_a_warning_for_ever`, `every_event_has_words` | fixed | The warning "could not be isolated" and the line in the history stayed for ever, and "Try to isolate" only failed. Now the page says it is gone, and the history too |
| Isolating from the warning | `history_is_read_back_and_isolating_changes_it` | fixed | That button did not know what had been recognised, and isolated whatever had the name |
| Programs whose memory only grows | `a_program_that_gave_memory_back_is_not_a_leak`, `who_only_grows_is_said_once` | fixed | A program that gave a lot back and climbed again made the number wrap around: a false leak of millions of GB, or a stop in the test build |
| Lists of known viruses | Read | fixed | Empty files are never a threat, also when a list has them |
| ClamAV: updating the signatures | Read | fixed, `VM` | It ran as administrator with settings from a folder that any program of the person can write, and those settings can start programs. Now it runs without administrator |
| Watching folders, trust, holding programs back, giving priorities back | tests of `realtime.rs`, `pulse.rs`, `memory.rs` | ok, real load `VM` | |
| Chart and "Free memory" card | Pictures | improved | The scale jumped to 150% with the processor full, and the card said "of --" before the first reading |

## DarkOS (`darkos.rs`, `darkos_page.rs`, `media.rs`)

| Function | How it was tested | Result | What changed |
|---|---|---|---|
| Overview before the answers, and when they fail | `the_overview_says_nothing_that_was_not_read` | fixed | Said "All good" and "None left" while still reading, and "0" when the reading failed. Now "Reading" or "Could not be read" |
| "Changes are no longer in effect" without administrator | `what_could_not_be_seen_is_not_lost`, seen in a picture | fixed | It said 55 changes were lost, and offered to apply them again: the module answers "no" for what it cannot open. The installed DarkHub is always administrator and did not show it |
| USB drive: the ISO is inside the drive to erase | `an_iso_on_the_drive_to_erase_is_seen` | fixed | The drive was erased first and the ISO was lost. Now the page says it and has no button, and the writing refuses it too |
| USB drive changed between the choice and the click | Read | fixed, `VM` | Only its number and size were compared, and two equal drives passed. Now the name and the letters too, right before writing |
| Changes, profiles, snapshots, apps, update, Defender | tests of `darkos.rs` and `darkos_page.rs`, pictures | ok, real ones `VM` | |
| On an ordinary Windows | Read | read only, `VM` | |

## The rest

| Function | How it was tested | Result | What changed |
|---|---|---|---|
| Home page: junk, memory, restore point, repair, drivers, recent | tests of `dashboard.rs`, pictures | ok | |
| Security score: each item, its undo, what was accepted | tests of `score.rs` | ok, real ones `VM` | |
| Security: sites, attacks, files, hardening | tests of `security`, `feeds.rs`, `hardening.rs`, pictures | ok, real ones `VM` | |
| Open programs: ends only the program that was shown | `ends_only_the_program_shown` | ok | |
| Links, connections, own rules | `a_scam_link_is_explained`, tests of `links.rs`, `net.rs`, `feeds.rs` | ok | |
| Maintenance, turning off at a time, power plan | tests of `maintenance.rs`, `turnoff.rs`, `power.rs`, pictures | ok, `open` items below | |
| PowerShell: tools, own script, kept scripts | `own_script_runs_only_after_yes`, `a_kept_script_is_only_lost_after_asking`, `scripts_only_from_inside_the_folder`, `every_reading_tool_works_on_this_pc` | ok | |
| Post-install: programs, parts and drivers, parts of Windows | `picking_programs_asks_before_installing`, tests of `winget.rs`, `restore.rs`, `setup.rs`, pictures | ok, installing `VM` | |
| Crashes: verdict, days, cards, files | tests of `crashes.rs` and `crashes_words.rs`, pictures | ok | A log emptied a day ago is told as such |
| Every tab draws, with a name on every control | `every_tab_draws_with_named_controls` | ok | |

## Open

- `security/dns.rs`: a network card removed for ever keeps the message "connect this one and undo again" on every undo. Nothing is lost.
- `turnoff.rs`: a count made before turning the PC off by hand may still show after a start with Fast Startup, although Windows forgot it (VM 9).
- `clam.rs`: `clamscan` reads unknown files as administrator. Without administrator it would stop at files that only an administrator reads, and one of them loses the answer for its whole group. It needs ClamAV with its signatures to be tried (VM 5).
- The real program was not clicked: only pictures and the tests above.

## VM

With the test program of `cargo test -p dh_system --no-run`, under the exact name that cargo gives it; each one runs as `<test>.exe <name> --exact --ignored --nocapture`, as administrator.

1. `vm::vm_hosts`. Then by hand: Security, Dangerous sites, a list on; Trackers on; the list off and on; Trackers off; the list off. `C:\Windows\System32\drivers\etc\hosts` must be equal to a copy from before (`fc /b`). Once more with `attrib +r` on it: the `R` is still there at the end.
2. `vm::vm_realtime`. Then by hand: a program in Downloads with a right of its own (`icacls x.exe /deny *S-1-1-0:(X)`) and `attrib +r`, its SHA-256 in Own rules, Files; it goes to the quarantine. Give it back: `icacls`, `attrib` and the date are as before.
3. Real time with "Isolate by itself" off: a recognised file, delete it by hand in the Explorer, click "Isolate" in Activity: it says that it is no longer there, and the line changes.
4. `vm::vm_optimizer`.
5. ClamAV: install it from the page and download the signatures. In the Task Manager, `freshclam.exe` is not elevated and ends well; then `vm::vm_realtime` with `DH_STEP=clam`.
6. DarkOS, Versions: a USB drive of 8 GB with the ISO inside it, chosen as ISO: the page says so and there is no button. With the ISO on the PC, write it. Then choose a drive, change it for an equal one with another name, and click: "changed", and nothing is erased.
7. `vm::vm_firewall_and_dns`, `vm::vm_hardening`, `score::tests::vm_fix_and_undo`, `score::tests::vm_realtime_there_and_back`.
8. `vm::vm_tools`, `vm::vm_components`, `vm::vm_wu_back`, `vm::vm_winget` with `DH_STEP=7zip.7zip`, `vm::vm_darkos`, `vm::vm_maintenance_and_power`. "Clean old files" for real on a test folder: what it calls Recycled is in the Recycle Bin and can be given back.
9. `turnoff::tests::vm_a_shutdown_is_scheduled_and_cancelled`. Then turn off in 60 minutes, shut down by hand with Fast Startup on, start, open Maintenance: if it still counts, `shutdown /a` answers 1116 and the item above is real.
10. An ordinary Windows 11: the DarkOS page opens, nothing says that it failed, and Post-install has its three tabs.

## Ideas for the owner

- The home page counts "2 to fix" for a DarkOS with Defender off, which is how DarkOS comes. "Fine as it is" takes it out, but many will not find it.
- The quarantine could say how old each file is, and offer to delete for ever what is there for more than a month.

## What the virtual machine showed (2026-12-30)

`vm_optimizer` ok (the first failure was of the test: it asked for less memory than the VM had free), `vm_winget` ok, and the rest of the list as in `optimizer.md`. By hand: ClamAV, the USB of DarkOS and the scheduled shutdown with Fast Startup were not run.

## Round 2

"Fakes" means the real script in PowerShell with every command that changes Windows replaced by a function over a list of names.

| Function | How it was tested | Result | What changed |
|---|---|---|---|
| Attack addresses: update of the Firewall rules | `a_failure_while_barring_leaves_the_rules_of_before`; the script of before run with the same fakes | fixed, real one `VM` | The old rules went away first: a failure in the middle left the PC with half of the new ones. Now the new ones are made first; on failure they are taken out and the old ones stay |
| Power plan: go back | `a_plan_that_was_deleted_does_not_hold_the_way_back` | fixed, real one `VM` | If the plan of before was deleted, going back failed for ever. Now it goes to Balanced, as in the Optimizer |
| DNS that filters: what is recorded | `filter_dns_covers_ipv6_and_old_records_still_undo` | fixed | On, then the person typed another DNS in Windows, then on again: undoing gave the oldest DNS back and not the one the person chose. Now the newer choice is recorded |
| Windows Update during the restore of a part (`wu`, `wuBack`) | Read again, `policies_come_back_even_from_a_restore_cut_in_the_middle` | ok | It already asks Windows first and records before each change |
| Hosts, quarantine, rights of a file, real time, cleaning | Read the diff again, tests of each | ok | |
| Hardening, score, maintenance, scheduled shutdown | Read the diff again, tests of each | ok | |
| DarkOS page and module, how it changes services | Read again, picture of this DarkOS | ok | The module asks Windows first. Its update writes `edgeupdate` and `edgeupdatem` only in the registry, and says that a restart is needed |
| DarkOS, Maintenance, Security, English, 960x600 | pictures | ok | Nothing cut |

For the VM, as in the list above:

1. `vm::vm_firewall_and_dns` again: after two updates in a row there is one set of rules in the group, and none after turning it off.
2. `vm::vm_maintenance_and_power`, then by hand: choose High performance on the page, `powercfg /delete` on the plan of before, go back: Balanced, with no error.
3. Items 5, 6, 9 and 10 of the list above were not run in round 1 nor in this one.
