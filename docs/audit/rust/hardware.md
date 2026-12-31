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

## Cycle 2, overclock

2026-12-31. Tables against the pages of Intel and technical reviews; behaviour on paper drivers and fakes, nothing on the real card, fans or lights. AMD's site did not answer: its numbers were checked against reviews.

| Function | How it was tested | Result | What changed |
| --- | --- | --- | --- |
| `know::processor`: Ryzen 5 5600GT, 5500GT, 5600T | `each_part_gets_the_numbers_of_its_own_family` | fixed | They had "no checked numbers". `bios::platform` did not know the 5600T, the 9950X3D2 and the 270K Plus either |
| Ryzen 8400F and 8700F | The same; `nothing_that_the_board_or_the_model_does_not_have` | fixed | They were told to raise the clock of integrated graphics that they do not have (Tom's Hardware). Now with the Ryzen 7000 |
| Integrated graphics of the Ryzen 8000G | Reviews: 2900 MHz on the 8700G, 2800 on the 8600G and 8500G, 2600 on the 8300G | fixed | One number, 3000 MHz, was 400 over the normal of an 8300G. Now over the clock of the factory: +50 and +100 |
| "105 W" of the 65 W Ryzen 9000 | `nothing_that_the_board_or_the_model_does_not_have` | fixed | It was also offered to the 9900X and 9950X, which have 120 and 170 W |
| Power of the Core Ultra 200S | ark: 250K Plus 159 W, 270K Plus 250 W | fixed | 250 W stood for all; Ultra 5 is 159 W |
| Intel boards that hold the memory: `bios::held`, `Scan::reach`, `memory_goal` | `the_chipset_says_what_the_board_does_not_do`, `the_board_may_hold_the_memory`; ark: H610 and H810 "No", B560 "Yes"; Tom's Hardware for the 400 series | fixed | On a B460 or H610, DarkHub asked for a profile and speeds that the board cannot run. Now it says that the memory is at its top. H510 rests on a report from before its launch |
| Intel K on a board that is not Z; Ryzen on A320, A520, A620: `bios::locked` | The same two tests | improved | "All-core clock" is not offered on the first, and the page says what may not show up in the BIOS |
| Intel Core of 6th and 7th generation | `each_part_gets_the_numbers_of_its_own_family` | improved | They had no numbers. K: 4.6 and 4.8 GHz at 1.30 V at most, what reviews held; the others with the family without K. Skylake-X stays with none |
| `know::card`: GTX 980M, RX 6600M, RX 6800S | The same | fixed | They got the numbers of the desktop card when Windows did not call the PC a laptop |
| `fps::laptop` | `a_ups_does_not_make_a_laptop` | fixed | A desktop on a UPS counted as a laptop and got no suggestions; a laptop with its battery out counted as a desktop |
| `dies::profile`, `of_part` | `each_line_of_the_table_is_reached`, `the_part_number_tells_when_it_has_it` | fixed | Any DDR5 revision of Hynix got the numbers of A-die and M-die; now only those. Samsung M378A1G43 is of 4 Gb, not 16 |
| Levels from light to enthusiast | `the_levels_only_go_up`: all cards and processors | ok | |
| Voltage ceilings, `timings`, the other lines of the tables | `no_table_asks_for_more_than_the_daily_limit`, `the_same_time_at_any_speed`; read | ok | The text for the highest temperature of the Ryzen 5000 was not confirmed |
| `Tuner`: 1500 random steps (yes, no, driver down, no heat, fans that refuse, another card, start) | `nothing_that_happens_leaves_the_card_in_danger` | ok | |
| `Tuner`: the card with the saved tune was taken out | `a_card_that_is_gone_does_not_give_its_numbers_to_another` | ok | |
| ADLX and IGCL with 1500 random tunes | `paper_radeon`, `paper_arc` over `target/paper` | ok | |
| `fps::scan`: scheduling by the graphics card (HAGS) | `the_driver_may_turn_the_scheduling_on_by_itself` | fixed | With no value in the registry the page said nothing. Now the kernel answers, and a card without it gets no offer |
| Helper of the sensors: missing, ends, silent, sleep; `fans`, `fan_chart`, `watch`, `rgb`; one card taken out of two | Read again, their tests | ok | Lost readings give the fans back to the motherboard |
| Paper Radeon: the curve of fans that the driver keeps at other temperatures | `paper_radeon` | ok | Only the new check was too strict: the curve comes back between the points, never colder at the end |
| Pages at 960 x 600 and tall, pt, and two in en: gpuoc, card, processor, memory, BIOS, fans, RGB | Pictures of this PC | ok | Levels are labelled OVERCLOCK, ENTHUSIAST, UNDERVOLT; an unknown path in the BIOS says so |

Open:
- Driver of NVIDIA updated with DarkHub open: the handle of NVML is kept, and nobody saw what it answers after that. Needs a real update.
- Old Radeon (HD 5000 to R9), TITAN and GT have no checked numbers, and the page says so.
- Real Radeon and Arc cards, real fans and real lights: still only on paper.
- The menu words of the BIOS were not checked one by one against the manuals this time.

VM: `fps::tests::vm_fps_turns_on_and_goes_back` again, because `fps::scan` changed. Nothing new to run.

## Cycle 3, second look, 2026-12-31

By somebody who did not write cycle 2. The files of "Cycle 2, overclock" were read again, with the ones it had left: `gpu_oc/nvidia.rs`, `DarkHub.HwSensors.cs` and the paper drivers in C.

| Function | How it was tested | Result | What changed |
|---|---|---|---|
| Highest temperature of the Ryzen 5000 | Pages of AMD: [5600](https://www.amd.com/en/support/downloads/drivers.html/processors/ryzen/ryzen-5000-series/amd-ryzen-5-5600.html) and [5500](https://www.amd.com/en/support/downloads/drivers.html/processors/ryzen/ryzen-5000-series/amd-ryzen-5-5500.html) 90 °C; [5600X](https://www.amd.com/en/products/processors/desktops/ryzen/5000-series/amd-ryzen-5-5600x.html), 5600XT, 5600T, 5600F and 5500F 95 °C; 5800X, 5900X, 5950X 90 °C | fixed | The page said 95 °C for every Ryzen 5 |
| Boards that hold the memory: H510, B365 | Intel: [H510](https://www.intel.com/content/www/us/en/products/sku/196646/intel-h510-chipset/specifications.html) and [B365](https://www.intel.com/content/www/us/en/products/sku/189763/intel-b365-chipset/specifications.html), "Supports Memory Overclocking: No" | ok | The code was right |
| H810 with a Core Ultra 200S Plus | [ASUS PRIME H810M-A](https://www.asus.com/motherboards-components/motherboards/prime/prime-h810m-a-csm/techspec/): 7200 with the Plus, 6400 with the others; `the_chipset_says_what_the_board_does_not_do` (failed before) | fixed | 6400 stood for all |
| Paths in the BIOS | Manuals of the makers read: MSI X570, ASRock B550M Pro RS, ASUS ROG STRIX B450-F II and the ASUS PRIME/TUF 400 series | improved | The rows of those agree. The manual of ASRock itself says that its screens "may not exactly match", so now every path says that the names may vary with the model and the version. The site of Gigabyte refused the reading: its rows were not confirmed |
| XMP, DOCP, EXPO in the BIOS tab | Read as a player | improved | It did not say that it is an overclock, outside the warranty of the processor |
| Curve Optimizer, voltage of the card (Portuguese) | Read | improved | "reinicia parado" and "gasta" said something else |
| The speed a memory kit was sold for, on a board that overclocked it | The picture of the Memory tab of this PC: kits of 2400 at 2667 were "sold for 2667"; `finds_what_a_badly_set_pc_loses`, new lines | fixed | The board writes the overclocked speed as the module's own, and the greater one won. When both are the same, the name of the kit is right: the page now says that the memory runs over the kit, and to test it |
| `gpu_oc/nvidia.rs`: sizes, places and order of what is written | Read whole | ok | What asks for less goes first, then power and clock |
| `DarkHub.HwSensors.cs`: obey, hold, give back, 12 s of silence, 15 s of watch, end of the session | Read whole | ok | |
| Paper drivers in C and C#, against the Rust side | Read | ok | |
| "Other tuning programs open" | Read, `gpu_oc` tests | ok | The page asks to close MSI Afterburner and the like, and `No::Fought` stops insisting when another program changes the numbers. Finding them by name would only guess |
| `fps::laptop` | `a_ups_does_not_make_a_laptop`, moved with it | ok | Now `dh_optimizer::win::laptop` |

Open:
- Core i3 on B560 and H570: Tom's Hardware says that the memory stays at 2666, users say that it depends on the board. Nothing official, so the page still offers the profile; at worst the memory stays as it is.
- i5-14600 without K: 4800 or 5600 on an H610 was not confirmed. The page holds the lower.
- Records that 1.2.1 made in `undo.rs` while open with the password of another account go back to the person at the desktop. Rare; the file belongs to the area of devices.

Broken on purpose, in a copy: the 7200 of the "Plus", the 2400 of the i3, the scheduling of the card that the driver turns on by itself. The test of each one failed.

Pictures looked at: Max FPS in English (this PC, Memory) and in Portuguese (BIOS), fans and RGB in English. The headline "This PC already gives all it can" stood beside pages that offer an overclock: it says now "Nothing is left to turn on in this PC".

VM: nothing in this section writes to the PC but what cycle 2 already lists: `fps::tests::vm_fps_turns_on_and_goes_back`.

## Cycle 2, drivers, disks and devices

2026-12-31. Read again function by function, on the code of 1.2.1. Nothing was written to a disk, a driver, the registry of the PC or a power plan: pretend disks, image files and a test key only. The page of the catalogue and the search of NVIDIA were asked a few light questions.

| Function | How it was tested | Result | What changed |
| --- | --- | --- | --- |
| `undo::place`, `key`, `now`, `write` | `a_person_has_their_own_keys`, `changes_and_comes_back` | fixed | When DarkHub is opened with the password of another account, HKCU was the administrator's. Now it is the key of who signed in (`dh_optimizer::win::person`) |
| `startup`: `approved`, `run`, `folders`, `store`, `services`, `set` | `cargo test startup`; `this_pc` only reads | fixed | The same: the list and the switch were those of the administrator's account. Also the Startup folder and the apps of the Store |
| `startup::care` | `what_needs_care` | improved | Antiviruses that are not Microsoft's (McAfee, Avira, Trend Micro, Webroot, F-Secure, Panda, CrowdStrike...) came with no warning. It also looks at the maker, not only the name |
| `startup::ours` | `the_two_tasks_of_darkhub_are_told_apart`; seen in a picture | fixed | The program and the desktop both were "DarkHub" in the list of tasks, so nobody knew which one a switch was for. Now "DarkHub" and "DarkHub Desk" |
| Startup: undo, tasks, services, delay, search, filters | Read; `cargo test startup` | ok | |
| `driver::camera::consent` | Read | fixed | The same account problem: it said that the camera was allowed or refused by reading the administrator |
| `driver::plan::plan` | `working_devices` | fixed | Windows Update offers an older driver at times (a laptop card, a maker that gave up a number): for a device that works, a step back is not offered. For one without a driver it still is |
| `driver::plan::board_partner` | `working_devices`; every number checked in pci.ids | improved | XFX (new number), HIS, Surface, LG, Sony, Toshiba, Huawei, Xiaomi and Fujitsu had no maker, so no link of the laptop |
| `driver::catalog::floor`, `wanted` | `windows_versions`, `order_and_queries`; 4 searches and 3 details on the site | fixed | 26H2 was not known and its packages were treated as for any Windows. "Extension" and "Software component" packages, which are not the driver, no longer enter the list |
| `driver::search::Pc::read` | `a_ups_does_not_make_a_laptop` (in `dh_optimizer::win`) | fixed | Only the role "mobile" counted: a tablet (role "slate") got the drivers of a desktop card. Now the same check as the overclock pages |
| NVIDIA: right driver by card | 12 light questions: RTX 5060 and 4060 Laptop, GTX 1650 with 621.47; GTX 1060 and 970 with 582.78; GTX 780 with 475.14; T1000 and RTX A2000 with the RTX driver | ok | |
| AMD and Intel card that works: `page::pc::shape` | `cargo test driver` | improved | "Up to date" was more than DarkHub knows: only Windows Update was asked. It says so and points to the page of the maker |
| No internet and no Wi-Fi driver: `updates::by_phone`, first sign-in | `the_first_logon` | improved | It said to connect and not how. Now: an Android phone on the USB cable, with USB tethering on |
| Backup, versions, repair of Windows Update, going back, installer, `pnp` | Read; `cargo test driver` | ok | |
| DarkOS with the delivery service off | Read: `Wu` tells and the catalogue takes its place | ok | Turning the service on again is the owner's choice |
| Disk Studio, health in words (SATA, NVMe, USB) | `cargo test disk`; pictures | ok | A USB adapter that hides the health is "No reading", never "Healthy" |
| Copy of a disk: `disk_page::copy` | `a_copy_cannot_choose_a_disk_that_starts_a_system` | improved | Copying the disk of the running Windows gave no warning that it changes during the copy. The target is still refused when it starts a system |
| Recovery by content: engine `carve` | `carve_tells_the_family_of_mp4` | fixed | AVIF photos were saved as videos, and 3GP recordings of most phones too. The page now lists AVIF, 3GP and M4A |
| Recovery only to another disk, surface test, tables, sector editor | Read; tests of `native_disk` | ok | |
| Partitions: name of an exFAT volume | `cargo test partition` | fixed | The page allowed 15 letters; the field has room for 11 |
| Partitions: letters in use | The line of PowerShell run alone here; VM for the rest | fixed | Network drives of the person were not seen when DarkHub runs as another account, and the letter was offered |
| Partitions: rules (a disk with EFI is read only), order of the steps | Read; `cargo test partition` | ok | Not relaxed in anything |
| `disk_map`, `engine_text` | Read, their tests | ok | |
| Monitor: all tabs, alerts, recording, end a program | Read; `cargo test monitor` | ok | |
| `usb_page::fitting` | `the_numbers_stay_when_the_line_is_short` | fixed | Leftover of the app audit: "Keyboard and mouse 480 Mb/s" lost its "500 mA". The word of the kind, which the icon already says, gives way first |
| `usb`, `usb_hub`: list, eject, off for 20 seconds, rules, undo | Read; `cargo test usb` | ok | |
| Display: rates, HDR, trial of 15 seconds, full screen tests | Read; `cargo test -p dh_devices` | ok | No key of the person is written. The English line said "2.8 times more" for 2.8 times as many |
| Sound: devices, programs, microphone, shortcut | Read; the same | ok | No sound was played and no microphone opened |
| Controllers, keyboard, mouse | Read; the same | ok | |
| Pages in pictures: driver (4 tabs), Disk Studio (8 views), monitor (6 tabs), startup (3), USB (2), display (3 states), sound (2), controllers, keyboard, mouse | 41 pictures at 1366 x 820 and 960 x 600, pt and en, of this PC or of made-up devices | ok | Without administrator, as the pictures run, Windows does not open the disks nor give the times of startup, and the sensor reader does not answer. The messages say so |

Decided alone, easy to take back:
- The word of the kind of a USB device goes away before its numbers when the line is short.
- An older driver from Windows Update is hidden only for a device that works.

Open:
- Real cards of AMD and Intel, a tablet, a laptop of each maker, a 3GP from a real old phone: only in tests.
- Recovery does not know camera RAW, AVI, WAV or WebP. An idea, not a fault.
- What 1.2.1 noted in `undo.rs` for a person's key, while open with the password of another account, does not say whose it was, and now goes back to the person at the desktop. Rare, and the old note has nothing to tell them apart.
- Repairs and the sector editor still work on a disk with EFI that is not the one of Windows, as decided before.

VM (nothing of this ran here). The files that changed ask for these again:
- `cargo test -p dh_hardware <name> -- --ignored --nocapture`: `vm_startup`, `vm_camera`, `vm_partition_life`, `vm_partition_life_then_delete`, `vm_partition_usb_mbr`, `vm_partition_windows_disk_is_refused`, `vm_rescue`.
- Not changed, when there is time: `vm_edit_sector`, `vm_unplugged`, `vm_drivers`, `vm_backup_and_restore`, `vm_change_and_back`, `vm_restore_point`, `vm_update_left_on`, `vm_update_from_zero`, `vm_usb`, `vm_usb_safety_net`, `vm_usb_suspend_of_another_plan`; and in `dh_devices`: `vm_volumes_defaults_and_silence`, `vm_real_keys_and_mouse_are_heard`, `vm_a_mode_goes_back_by_itself_and_stays_when_kept`.
- By hand: sign in as a standard account that has a program in `HKCU\...\Run`, open DarkHub with the password of an administrator, and turn that program off in Startup. The change must be in `StartupApproved` of the standard account, not of the administrator, and "What I changed" must put it back.
- By hand, in the same session: map a network drive with "reconnect at sign-in" on the standard account. Partitions must not offer its letter.

## Cycle 3, second look, 2026-12-31: drivers, disks and devices

The diff of cycle 2 was read line by line. "Broken on purpose" means: in a copy of the project outside the tree, the line was undone and the test named here failed. Nothing was written to a disk, a driver or the registry of the PC (one test key), and no image was mounted.

| Function | How it was tested | Result | What changed |
| --- | --- | --- | --- |
| Partitions, copy and restore: a disk with an EFI partition is only read | `whole_disk_rules`, `what_may_be_written_to`, `a_copy_cannot_choose_a_disk_that_starts_a_system`; in `native_disk`: `copies_are_refused_on_disks_with_an_efi_partition`. The page, the rules and the engine broken on purpose, each one apart | ok | Not relaxed in anything. Three doors, and each has its own test |
| Never over the disk of Windows | `guard_refuses_system_disk_and_unconfirmed_writes`, `the_windows_disk_is_refused_by_the_engine`; broken on purpose | ok | |
| Recovery: AVIF, 3GP, M4A | `carve_tells_the_family_of_mp4`; broken on purpose | ok | |
| `undo::place`, `key`, `revert` | `a_person_has_their_own_keys`, `changes_and_comes_back`; broken on purpose | ok | Of what 1.2.1 may have noted from another account, only allowing or refusing the camera can go back to the wrong person: rare, and one switch puts it right |
| Startup: turning off, and what is noted | Read: the item is looked for again before and after, and when Windows refuses it the note goes away | ok | |
| `startup::care`: ESET and AVG by their name | `what_needs_care` | fixed (test) | The test passed also without that rule, because of the program it used. It now has a case that only the name decides |
| Startup: the question before turning off an antivirus, a part of Windows or of a driver | Read in both languages; `cargo test startup` | improved | Said the risk and not the way back. Now: turn it on again there or in "What I changed" |
| Drivers: no step back, 26H2 | `working_devices`, `windows_versions`; both broken on purpose | ok | |
| Drivers: no network driver, internet from the phone | Read in both languages | improved | In Portuguese it named only "Ancoragem USB"; many phones call it "Tethering USB". Both now |
| Drivers: every other recommendation | Read in both languages, as a player | ok | Clear, true and short. Windows Update is said to be often behind the makers, and nothing is promised in FPS |
| Copies of drivers: out, back, the last packages of NVIDIA | Read whole (`backup.rs`); `copies_each_one_to_its_folder`, `reads_a_folder_of_copies`, `the_way_back_stays` | ok | Going back copies to a folder of administrators first, and the signature is checked there |
| `usb_page::fitting` | `the_numbers_stay_when_the_line_is_short`; broken on purpose | ok | |
| Display, sound, controllers | `cargo test -p dh_devices`; the diff is one text | ok | |

VM: nothing new. The list and the two steps by hand of cycle 2 stay.

Tests on the final code: `cargo test --lib`: `dh_hardware` 262 pass, 28 are ignored; `dh_devices` 33 pass, 6 are ignored; `native_disk`, 31 pass.

## After the audit, 2026-12-31: undervolt, monitor tests, fans

| Function | How it was looked at | Verdict | Notes |
|---|---|---|---|
| `undervolt::{levels, pulled, show}` | `every_card_has_its_way_down`, `on_and_off_leave_the_rest_alone`, `a_point_of_the_curve_is_a_clock_at_a_voltage`, `the_undervolt_stays_as_it_was_chosen`; the real curve of an RTX 5060, read only | new | It was hidden behind an offset and a top clock. Now a card with a switch, three levels and the voltage at a clock. Not written to a real card with these numbers |
| `undervolt::steps` | `the_undervolt_stays_as_it_was_chosen` | fixed (test) | The slider of egui rounds a value as soon as it shows it: 2790 MHz became 2785 and the level lost its mark |
| `gpu_oc::nvidia::volts::hold` (GTX 10) | `paper_old_geforce`, a GTX 1080 on paper | new | These cards refuse the lock of clocks, so the points above are lowered. Reads back, and undoes it if the card did not keep it. Nobody confirmed it on a real card |
| `proof::Open`: Esc and click in the full screen tests | VM, the real 1.2.1: the motion test stayed open with both, the others closed | fixed | The window repaints without a pause, and the main one, which takes it away, got no frame. Now it hides itself first |
| Fans of the board and of the card | Read whole; `fans_page`, `fan_chart`, `the_fans_follow_the_heat_and_go_back_to_the_card`, `the_fans_go_back_when_darkhub_is_ended_by_force`, `..._signs_out` | ok | Still never tried on a real motherboard |
