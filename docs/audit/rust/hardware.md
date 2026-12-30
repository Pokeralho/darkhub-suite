# Hardware and devices

Files: `rust/crates/hardware` (pages `monitor`, `gpuoc`, `maxfps`, `disk-rescue`, `usb`, `driver`, `startup`), `rust/crates/devices` (pages `display`, `sound`, `inputs`) and the disk engine that hardware links, `native_disk/src`. Cycle 1, 2026-12-30, over 1.2.0.

On this PC nothing was written: no disk, partition, driver, clock, sound device or mode of a monitor. What writes was proved over files in the temporary folder (`FileDevice`, the same code that writes to a disk), over a pretend card or driver, or over a pretend page. What only a real Windows proves is `VM`, with the steps at the end. The engine that already ships in the Electron edition was not rebuilt.

## Disk Studio: the engine

| Function | How it was tested | Result | What changed |
|---|---|---|---|
| Restore an image over a disk | `an_image_is_not_restored_over_the_disk_it_is_on` | fixed | Nothing refused an image that lives on the very disk it was going to overwrite: the copy would have eaten its own source. Refused before the first write, also in the dry run (`image_inside`) |
| Make an image, and it fails or is cancelled | `an_image_takes_no_more_room_than_what_it_has`, `a_new_image_that_does_not_fit_keeps_the_old_one` | fixed | The file kept the size of the whole disk, all zeros after the stop. Now only what was written stays, and an empty new file goes away |
| Destination full in the middle | `a_full_destination_has_its_own_code`, `a_full_or_wrong_place_in_words` | fixed | It came out as a read or write failure of the disk, which scares. Now it says that there is no room and that the copy is incomplete |
| Recover deleted files, destination full | Read; no test fills a disk | fixed | A file cut in half stayed there with a good name. The half file is removed and the search stops with the reason |
| Search for lost partitions, disk pulled out in the middle | `a_disk_that_goes_away_is_not_an_empty_one` | fixed | It ended well with "nothing found". Now it says that the disk is gone |
| Damaged GPT with absurd numbers | `a_table_with_absurd_numbers_does_not_bring_the_page_down` | fixed | The arithmetic overflowed and the engine died. Such entries are left out |
| Restore a backup of the table | `a_forged_backup_is_refused`, `backup_refuses_other_disk` | fixed | A damaged backup file could overflow the position. Refused |
| Clone, image, one partition, verify | `clone_to_larger_image_moves_gpt_backup_and_verifies`, `partition_region_and_image_roundtrip`, `an_mbr_copy_does_not_bring_back_the_old_gpt`, `an_image_of_a_4k_disk_is_read_as_such` | ok, real one `VM` | |
| Bad sectors and a disk that disappears during a clone | `a_bad_sector_is_zeroed_and_a_missing_disk_stops_the_copy` | ok, real one `VM` | |
| Disk with Windows or with an EFI partition | `guard_refuses_system_disk_and_unconfirmed_writes`, `copies_are_refused_on_disks_with_an_efi_partition`, `the_windows_disk_is_refused_by_the_engine` | ok | |
| Repair of the table and of the boot sector | `restores_wiped_primary_gpt_and_protective_mbr`, `rebuilds_backup_gpt_from_primary`, `scan_finds_ntfs_from_backup_boot_sector_and_rebuilds_mbr`, `only_the_reviewed_plan_is_written`, `dry_run_plan_does_not_write` | ok | |
| Surface test | `surface_test_maps_whole_image` | ok | Only reads |

## Disk Studio: the page

| Function | How it was tested | Result | What changed |
|---|---|---|---|
| Another disk takes the number of the chosen one | `a_swapped_disk_is_seen_after_a_failed_list` | fixed | One failed list in between hid the exchange, and the choice stayed on the new disk. It is now dropped |
| Review before a write, 960x600, pt and en | `the_review_fits_in_the_smallest_window` | ok | |
| Recovered files | `the_files_are_where_they_went` | fixed | After the end the folder shown was the one in the field, not the one used. The number of files is now the one the engine counted |
| Name offered for an image | Read | improved | `disco.img` in Portuguese, `disk.img` in English |
| After a clone of a whole disk | Read | improved | One line says why the copy may stay offline while both are plugged in |
| Copy to a disk that starts a system | `a_copy_cannot_choose_a_disk_that_starts_a_system`, `what_may_be_written_to` | ok | |
| Check of an earlier choice arriving late | `a_check_of_another_choice_is_thrown_away` | ok | |
| Two long jobs, or leaving the page | `one_long_job_at_a_time`, `a_running_job_is_always_in_sight` | ok | |
| Sector editor and table repair | `edits_a_sector_from_the_screen`, `repairs_an_image_from_the_screen`, `diff_shows_what_changes_and_its_neighbours` | ok, real one `VM` | |
| Messages of the engine in English | `english_keeps_the_values`, `results_in_a_sentence` | ok | |
| Health, wear, map of the disks | `a_drive_in_words`, `every_piece_can_be_clicked_and_all_fit`, `health_of_this_pc` (reads) | ok | |

## Partitions

| Function | How it was tested | Result | What changed |
|---|---|---|---|
| Review of a change, 960x600 | `the_review_fits_in_the_smallest_window` | fixed | With several warnings the buttons were under the edge of the window, with no way to reach them. The middle scrolls; result and buttons stay |
| Map while Windows is asked, on a disk that could not be read | `a_disk_that_was_not_read_is_not_free`, picture | fixed | It drew the whole disk as "Unallocated", also the one with Windows. Now it waits for the answer |
| Create in FAT32 | `fat32_stops_at_32_gb` | fixed | The size went over 32 GB, which Windows does not format, and only failed after the partition existed. The limit is in the control now. Resizing one is still only refused in the review |
| Refusals: EFI in use, Windows, recovery, BitLocker, dynamic, read-only | `partition_rules`, `whole_disk_rules`, `bitlocker_blocks_what_it_must`, `only_a_blank_disk_is_initialised`, `a_disk_with_an_efi_partition_offers_nothing` | ok | |
| Order: preview, typed name, read again, same disk, backup of the table, change, check | `runs_only_what_was_previewed_and_confirmed`, `success_is_checked_on_the_disk`, `predicts_and_verifies`; `partition-ops.ps1` read whole | ok, real one `VM` | |
| Logical partitions, gaps | `logical_is_what_lies_inside_the_extended`, `gaps_drop_alignment_leftovers` | ok | |

## Monitor, sensors and stress test

| Function | How it was tested | Result | What changed |
|---|---|---|---|
| List of programs with a very long name | `a_long_name_does_not_cover_the_numbers` | fixed | The name ran over the number of the process and the CPU. It is cut with "..." |
| No sensor, no driver of the card, no administrator | `what_cannot_be_read_says_why`, `every_part_of_a_complete_pc` | ok | |
| End a program | `ends_only_the_chosen_program`, `the_list_of_programs_holds_still_under_the_pointer` | ok | |
| Alerts, spreadsheet, rest while a game runs | `alerts_wait_rearm_and_repeat`, `spreadsheet`, `readings_may_slow_down_only_with_nothing_going_on` | ok | |
| Stress test of the processor | `ends_by_time_by_hand_and_by_heat`, `a_ryzen_may_work_at_its_own_limit` | ok | |

## Maximum FPS

| Function | How it was tested | Result | What changed |
|---|---|---|---|
| "What held the game back" on a processor made to work at 95 °C | `a_processor_at_work_is_not_a_hot_one` | fixed | A fixed 95 °C called a healthy Ryzen 7000 too hot. The limit is now the one of the processor, as in the stress test |
| Which program counts as a game | The same test | fixed | The desktop and the file explorer of DarkHub, Spotify, Vivaldi and other players were measured as games |
| Suggestions and their questions | `no_table_asks_for_more_than_the_daily_limit`, `each_part_gets_the_numbers_of_its_own_family`, `a_suggestion_is_checked_by_the_person_first` | ok | |
| BIOS paths by board | `every_board_finds_its_own_menus`, `the_table_has_no_line_that_nobody_reaches` | ok | |
| Restart into the BIOS | `the_restart_asks_first_and_warns_of_the_encrypted_drive` | ok, real one `VM` | |
| Memory: chip, timings | `the_part_number_tells_when_it_has_it`, `the_same_time_at_any_speed` | ok | |

## Overclock of the graphics card

| Function | How it was tested | Result | What changed |
|---|---|---|---|
| Live readings at 960x600 | Picture | improved | Six cards fell as five and one alone. They now fill the lines |
| Questions before the first overclock, 960x600, pt and en | `the_questions_fit_in_the_smallest_window` | ok | |
| 20 seconds to confirm, refusal, crash, closing | `a_new_clock_stays_only_with_a_yes`, `what_the_driver_refuses_leaves_nothing_behind`, `a_tune_that_killed_the_pc_is_not_put_again`, `closing_takes_off_what_nobody_confirmed` | ok | |
| Fans | `the_fans_follow_the_heat_and_go_back_to_the_card` | ok | |
| Two cards, another program of the maker | `each_card_keeps_its_own_numbers`, `the_program_of_the_maker_does_not_win` | ok | |
| AMD and Intel | `paper_radeon`, `paper_arc`, `the_table_of_a_radeon_and_an_arc_becomes_numbers` | read only | Never tried on a real card of theirs |

## Driver Center

| Function | How it was tested | Result | What changed |
|---|---|---|---|
| An update that was ignored | `an_ignored_driver_is_quiet_everywhere` | fixed | The view of the PC still asked for it, while the list hid it. The device now says which version was ignored |
| Who is trusted, hash, signature, private folder | `who_is_trusted`, `only_microsoft_files_with_a_hash`, `who_signed`, `private_folder_and_sweep`, `shared_packages` | ok, real one `VM` | |
| Search stopped, no internet, a source that does not answer | `a_search_that_was_stopped`, `a_request_is_left_behind_when_the_person_stops`, `one_old_card_does_not_stop_the_other` | ok | |
| Install, restore point, cancel | `an_installation_on_screen`, `how_an_installation_ended`, `installer_codes`, `room_for_the_package` | ok, real one `VM` | |
| Backup and restore, going back a version | `copies_each_one_to_its_folder`, `the_way_back_stays`, `only_what_makes_sense` | ok, real one `VM` | |
| Repair of Windows Update, camera, first logon | `folders_go_aside_and_come_back`, `puts_back_only_its_own`, `what_the_repair_can_do`, `the_first_logon` | ok, real one `VM` | |

## USB and startup

| Function | How it was tested | Result | What changed |
|---|---|---|---|
| Kind of a device | `a_headset_with_a_disk_inside_is_a_headset` | fixed | A headset or camera with a small internal disk was shown as a flash drive |
| Turn a port off, safety net | `asks_before_turning_off`, `the_only_one_of_its_kind`, `a_change_is_shown_while_it_settles`, `script_survives_odd_names` | ok, real one `VM` | |
| Storage rules | `rules_go_back`, `old_notes_still_open` | ok, real one `VM` | |
| Startup: switch, care, delays of Windows | `same_bytes_as_task_manager`, `writes_and_reads_back` (key of the test), `what_needs_care`, `boot_log`, `asks_before_turning_off_what_protects`, `what_was_asked_is_shown_before_it_is_done` | ok, real one `VM` | |

## Display, sound and controllers

| Function | How it was tested | Result | What changed |
|---|---|---|---|
| Refresh rates of a monitor with many | `the_rate_in_use_is_always_there` | fixed | Only the ten highest were shown, and the one in use could be missing |
| Change of mode, 1 to 5 monitors | `a_change_lasts_only_with_a_yes`, `a_refusal_a_deaf_driver_and_the_end_of_the_program`, `the_desk_is_drawn_as_it_is` | ok, real one `VM` | |
| Pictures to test a monitor | `every_way_out_closes_it`, `frames_are_counted_and_lanes_move_in_their_own_steps` | ok | |
| Another sound device | `a_refused_device_is_not_in_the_history` | fixed | The history said that it had changed even when Windows refused. It is written only when it is in use |
| Volume, mute, shortcut of the microphone, tone | `everything_is_on_the_page_and_the_handle_stays`, `the_shortcut_mutes_all_and_opens_its_own`, `what_is_still_owed`, `the_tone_is_soft_at_the_ends` | ok, real one `VM` | |
| Mouse wheel | `a_fine_wheel_counts_whole_notches`, `a_wheel_that_jumps_back` | fixed | Mice with a fine wheel and touchpads counted up to 8 notches for each one, and a half step back could count as a fault |
| Mouse buttons, keyboard, rate | `a_worn_contact_is_told_from_a_fast_hand`, `every_key_has_its_own_place_and_code`, `the_keys_do_not_work_the_page`, `reports_are_counted_only_while_they_come` | ok, real one `VM` | |
| Controllers | `what_xinput_says`, `what_the_controllers_of_sony_say`, `the_way_a_stick_rests_and_its_edge` | ok | No controller plugged in here |

## Open

- AMD and Intel overclock: only on paper. It needs one card of each, on a PC that may crash.
- `partition-ops.ps1` and the engine of the Electron edition do not have the fixes of `native_disk`: the shipped binary was not rebuilt.
- Buttons that wait for another long job on a disk are grey without saying why. The line of the running job is on the same page.
- Startup without administrator says the times could not be read with the words of Windows. DarkHub always runs as administrator, so it was left.

## Round 2

| Function | How it was tested | Result | What changed |
|---|---|---|---|
| Start of a service (`undo::run`) | `a_service_is_waited_for`, `reads_services` | fixed | It said "started" for a service that was still closing, that gave up, or that was still not there after 15 s. It waits up to 30 s, starts again one that had just closed, and gives the error of Windows. The real services: `VM` |
| Stop of a service (`undo::stop`) | Read | fixed | It came back while the service was still closing and holding its files. Now it waits until it has stopped, up to 10 s. `VM` |
| Windows Update from zero, leftover folders | `folders_go_aside_and_come_back` | fixed | A leftover that is in use no longer stops the repair: the next one gets another number, and all are swept later |
| Restore of an image cut in half | `half_an_image_is_not_restored` | fixed | An image that was cancelled or cut was restored without a word, over the whole disk, with files cut in half. It is refused before the first byte. One partition that is whole can still be restored |
| Image with no room for it | `no_room_for_an_image_is_not_a_copy_cut_in_half`, `a_full_or_wrong_place_in_words` | fixed | It said not to use the copy, when nothing had been written and the older image with that name was still good |
| The wrong disk: identity, plan, EFI, system disk, number typed, disk changed in the middle | Whole diff and the path of each write, read; tests of `native_disk` and `disk_page` | ok | All are checked again before the first byte |
| Partitions, disk map, FAT32 | Read; tests of `partition` | ok | Only NTFS is resized, so the old line about FAT32 over 32 GB could not happen. It was taken out of "Open" |
| Maximum FPS, monitor, USB, graphics card, pages of drivers; what round 1 changed | Read; tests of each | ok | |
| Sound, display, controllers; what round 1 changed | Read; tests of `dh_devices` | ok | |

For the VM again, because of `undo::run` and `undo::stop`: `driver::repair::tests::vm_update_from_zero` (says done only with the service running), `driver::tests::vm_update_left_on` and `driver::camera::tests::vm_camera` (the camera works and everything goes back).

## VM

From an administrator prompt in the test VM, with the test programs of `cargo test -p dh_hardware --no-run` and `cargo test -p dh_devices --no-run`; each one runs as `<test>.exe <name> --exact --ignored --nocapture`. Disks: the one of Windows, a blank one of 6 GB, and a USB stick. Keep the name that cargo gave to each program, and set `APPDATA` to a temporary folder: with another name it once used the real data folder.

1. `disk::tests::vm_rescue` and `disk::tests::vm_edit_sector`: on the blank disk. Files come back with the right hash, the image restores it byte by byte.
2. `disk::tests::vm_unplugged`: pull the USB disk in the middle of an image, then plug another one. The job stops, and the new disk is not taken for the first.
3. New in this cycle, by hand: make an image of the stick into the blank disk, then restore that image over the same blank disk. It must be refused with nothing written. Then make an image into a disk with less room than the source: the message is about room, and the file is no larger than the free space was.
4. `partition::tests::vm_partition_life`, `vm_partition_life_then_delete`, `vm_partition_usb_mbr`, `vm_partition_windows_disk_is_refused`.
5. `driver::install::tests::vm_drivers`, `vm_restore_point`, `vm_intel_package` (`DH_INTEL` with a real package), `driver::versions::tests::vm_change_and_back`, `driver::backup::tests::vm_backup_and_restore`, `driver::repair::tests::vm_update_from_zero`, `driver::tests::vm_update_left_on`, `driver::camera::tests::vm_camera`, and on DarkOS `driver::darkos::tests::vm_darkos_items`.
6. `usb::tests::vm_usb`, `vm_usb_safety_net`, `vm_usb_suspend_of_another_plan`.
7. `startup::tests::vm_startup`; `fps::tests::vm_fps_turns_on_and_goes_back`, `vm_restarts_into_the_firmware` (it restarts the VM).
8. `trial::tests::vm_a_mode_goes_back_by_itself_and_stays_when_kept`.
9. `audio::tests::vm_volumes_defaults_and_silence`, with `-device intel-hda -device hda-duplex` in QEMU.
10. `raw::tests::vm_real_keys_and_mouse_are_heard`, with keys and mouse sent from QEMU for 25 seconds.

## Ideas for the owner

- A copy of a disk has the same identity as the original. A button "give the copy an identity of its own" would let both work at the same time.
- The stress test could stop by itself when a laptop leaves the charger.
- "What held the game back" could keep the last ten games, to compare before and after a change.

## What the virtual machine showed (2026-12-30)

| Step | Result | What changed |
|---|---|---|
| `vm_partition_usb_mbr`, `vm_partition_windows_disk_is_refused` | ok | |
| `vm_usb`, `vm_usb_safety_net` | ok | |
| `vm_update_from_zero` | fixed | It said "done" while the service was still starting, and would not notice one that gave up. It now waits for it (`undo::run`), and a leftover folder that does not go no longer stops it for ever |
| `vm_change_and_back` | not possible there: no device with a second driver | |
| `trial::vm_a_mode_goes_back...` | not possible there: one mode only | The test says so |
| `vm_unplugged`, `vm_restarts_into_the_firmware` | not run | |

## Round 3: fans, lights, old graphics cards (2026-12-30)

Asked by the owner: control of the processor, case and pump fans and of ARGB on every motherboard, and overclock of old cards.

| What | How it was checked | State |
|---|---|---|
| Rules of the helper on the headers (`DarkHub.HwSensors.cs`): limits, back to the BIOS, silence, sleep, bus taken by another program, forced end | `paper/fans.cs`, headers of paper: 10 rules | ok |
| The whole way DarkHub to helper and back | `paper_fans` with `paper/sensors.cs` | ok |
| Curves, 90 degrees, no thermometer, a fan that stands still, a pump by its given name, a header that was lost | tests of `core/src/sensors/fans.rs` | ok |
| The chart: drag from beside a point, keyboard, points that push the others | tests of `fan_chart.rs`, picture | ok |
| Lights: protocol of OpenRGB, order by the key of the part, one conversation at a time | server of paper | ok |
| Old GeForce (NVAPI) and Radeon (ADL Overdrive 5/6) | drivers of paper; NVAPI ranges equal NVML on the RTX 5060 | ok on paper |
| Real fans, real lights, a real GTX 600/700 or Radeon HD/R5 | nobody yet | **open: only a person with the part can say** |

An independent review of the first version found nine defects, all corrected: among them, a helper ended by force left the header at
the last speed (now DarkHub keeps a safe curve until Windows restarts, and says so), and a fixed speed without a thermometer.

In the virtual machine (2026-12-30) the installer of OpenRGB (.msi) failed with 1603: it puts a service of its own in Windows, set to
start with it, and undoes everything where that service does not start. Where it works it would leave a program always open, against
what the page says. DarkHub now takes the loose files (.zip, checked by SHA-256) into `%ProgramData%\DarkHub-OpenRGB`, with a button to
remove them. `vm_the_real_one`: installs, finds the parts of paper of the real OpenRGB, changes colour and size, closes and removes: ok.
It needs Visual C++, which that machine did not have; the page leads to Install programs in that case.

## Round 4: fans, lights and overclock again, function by function (2026-12-30)

Every line marked "fixed" has a test that failed before the change. Nothing here touched real fans, lights or clocks.

| What | How it was checked | Result | What changed |
|---|---|---|---|
| `fans::speed` around 90 degrees | `what_was_burning_is_not_slow_a_second_later` | fixed | At 89 after a long time at 95 the fan fell from 100% to 62%, and a fixed one to 20%, because the mean was of before the fire. It stays at 100% until 3 degrees less, and goes on from the heat of now |
| `fans::speed`, a curve that follows the graphics card with no thermometer of the processor | `a_fan_of_the_card_also_needs_the_processor` (`nothing_burns_in_silence` said the opposite, and was changed) | fixed | The motherboard takes the fan after 6 readings, as it already did with a fixed speed |
| `lhm::Client::keep`: the helper crashes three times while it turns a fan | `a_fan_left_behind_by_a_crash_is_not_given_up` | fixed | Nobody started it again, and the fan stayed at the last speed. With a fan left behind it goes on once a minute |
| `lhm::Client::read_from`: a helper that only writes nonsense | `a_helper_that_makes_no_sense_is_not_waited_for_ever` | fixed | Only a reading counts as an answer: 30 seconds without one and it is started again |
| `fans_page`: no processor thermometer, over 90 degrees, a curve under the least of a pump | `says_what_the_fan_really_does` | fixed | The card says who has the fan and why, and the numbers are the ones that the chip gets |
| `fans_page::blank` after the helper failed | `a_helper_that_failed_can_be_tried_again` | fixed | "Try again" did nothing |
| `Tuner::start` after a PC or a driver that fell more than a minute later | `a_tune_that_fell_in_a_game_does_not_come_back_at_the_next_start` | fixed | Only the first minute counted. Now the hour of the tune is kept, and an event 41 (sudden end) or 4101 (driver back) after it takes the tune off, also when a Radeon driver kept it by itself |
| `Tuner::start` when DarkHub opens again with the clocks still on | `the_curve_of_the_fans_comes_back_with_darkhub` | fixed | The clocks stayed and the chosen curve did not come back |
| `Tuner::ending` (sign out) | `the_fans_go_back_when_the_person_signs_out` | fixed | The fans of a GeForce or old Radeon stayed at the last speed |
| `amd_old::put` with a driver that refuses the power | `paper_old_radeon` | fixed | The power came first and its refusal left the clocks, never confirmed, on the card. They go back to normal anyway |
| `gpu_page`: the card on the screen leaves and another takes its place | `the_numbers_of_a_card_never_go_to_another` | fixed | The numbers and the open question of the first were kept for the second |
| `Tuner::turn` when the card stops telling its heat | `the_fans_follow_the_heat_and_go_back_to_the_card` | fixed | The page said "this card does not have this control"; now it says that the card has its fans back |
| `rgb::Link`: one byte at a time | `an_answer_that_never_ends_is_given_up` | fixed | Each byte renewed the wait, with the lock held: nobody could remove or close OpenRGB. 30 seconds for a whole answer |
| `rgb::Link::devices`: a part leaves while the list is read | `a_part_that_goes_away_while_the_list_is_read` | fixed | An error page. The list is read once more, and an answer only counts for the part that was asked |
| `rgb::work`: the server changes its list later | `a_colour_goes_to_its_part_after_the_list_changed` | fixed | The colour went to the part that had taken the number |
| `rgb::restore` with the page in use | `the_start_does_not_bring_old_colours_back` | fixed | The colours of the start came over the ones just chosen |
| `rgb::write_text` with a huge name | `answers_that_make_no_sense`, with cut and hostile blocks | fixed | The size wrapped around. The rest of the hostile answers were already refused |
| `rgb_page`: a colour marked as if it were there; pressing it; the brightness of all; a header that got its size; back to the page with OpenRGB installed | `no_colour_is_marked_before_one_is_known`, `the_colour_that_is_marked_can_be_chosen`, `the_brightness_of_all_keeps_the_colour_of_each`, `a_header_that_got_its_size_lights_up`, `what_was_missing_is_looked_for_again` | fixed | Red was marked on parts whose colour nobody knows; its button did nothing; the brightness painted the whole PC red; the new LEDs stayed dark; the page did not look again |
| Order of the writes of NVIDIA, ADLX and Intel, `attempt`, `guard`, `close`; `Group` and `Server`; `install`, `unpack`, `remove`; the chart | Read, their tests | ok | |
| DarkHub ended by force while it turns the fans of a GeForce or of an old Radeon | `the_fans_go_back_when_darkhub_is_ended_by_force`; the process itself run beside a harmless program: ends 54 ms after it | fixed | They stayed at the last speed until DarkHub opened again. While DarkHub turns them, a second copy without a window (3.8 MB, no processor) waits for its end and gives them back. It does not exist while no curve is on. If both are ended together, the next start does it. Never seen on a real card |
| Helper: clock of Windows set back | `paper/fans.cs`, 10 of 10 | fixed | The 12 s of silence were counted on the clock of the wall. Now on one that only goes forward |
