# Optimizer, Ultra Low Latency and Fine tuning

Files: `rust/crates/optimizer` (pages `optimizer`, `ultra-latency`) and `rust/crates/tuning` (page `tuning`). Cycle 1, 2026-12-29 and 30, over 1.2.0.

Nothing was applied to a real Windows in this cycle. "Pretend Windows" is the engine over values in memory (`engine::tests::Fake`), which fails when asked to. What only a real Windows can prove is `VM`, with the steps at the end. Pictures were taken in Portuguese at 1366x820 and in English at 960x600, not as administrator: what needs that shows "could not be read".

## The engine

| Function | How it was tested | Result | What changed |
|---|---|---|---|
| Every tweak turns on and goes back exactly | `every_item_applies_and_undoes_exactly`: each item alone on the pretend Windows, value absent before, other value before | ok, real one `VM` | |
| Failure or crash in the middle | `a_failure_or_a_crash_in_the_middle_goes_back`, `a_failure_reports_and_restores_at_once` | ok | |
| Turning on a tweak that excludes another, and failing | `a_failure_gives_the_excluded_one_back` | fixed | The one that was on had been undone first and stayed off, with no word about it. Now it comes back |
| Undo when the power plan of before was deleted | `a_deleted_plan_gives_way_to_balanced` | fixed | It failed for ever and the PC stayed on high performance. It happens with the DarkHub plan of Fine tuning: turn on a power tweak or Ultra Low Latency over it, remove the plan, undo. Now Balanced comes and nothing stays pending |
| Settings that DarkHub no longer writes | `records_of_dropped_settings_are_undone`, `a_dropped_setting_does_not_lose_the_tweak` | improved | Three were taken out (below). Who has them on from 1.2.0 still gets the old value back |
| A tweak with one more setting than when it was turned on | `a_tweak_that_grew_is_completed_and_undone` | ok | Shows as partly on; turning on completes it, and undo still gives the first value |
| Record damaged, unread, held by another window, or forged | `a_broken_journal_is_kept_aside`, `without_a_record_nothing_changes`, `a_forged_journal_cannot_reach_other_settings` | ok | |
| DarkHub opened with the password of another account | `another_account_is_told` | fixed | Taskbar, Explorer, theme and mouse changed in the account of the administrator, and the page said "on". Now the page warns at the top. Writing to the right account is `open` |

## The catalogue, tweak by tweak

All 141 items were read: what is written, how it is detected, how it goes back, risk, Windows version, restart, conflicts and both texts. Those not listed here had nothing to correct (`read only`, plus the pretend round trip above).

| Tweak | How it was tested | Result | What changed |
|---|---|---|---|
| Dark mode | Pretend Windows | fixed | It also turned transparency on. That is another choice, and it is out |
| No Windows ads | [Spotlight](https://learn.microsoft.com/en-us/answers/a/12705410), [338387](https://learn.microsoft.com/en-au/answers/questions/5658625/lock-screen-status-setting) | fixed | It turned off the Spotlight pictures of the lock screen. Now only the tips over the picture (`SubscribedContent-338387Enabled`) |
| Quick TCP answer | Read | fixed | `NonBestEffortLimit` is out: it only frees bandwidth reserved by a program that asks for it, a known myth. Title and text say that only TCP changes and that most shooters use UDP |
| Shift 5 times, Num Lock and right Shift | `who_uses_sticky_keys_keeps_them` | fixed | It wrote a fixed number over the options of the person and could turn off Sticky Keys for who needs them. Now only the bit of the shortcut changes |
| Faster menus | [Windows Latest](https://www.windowslatest.com/2026/11/13/your-pc-isnt-slow-to-start-windows-11-is-quietly-holding-your-apps-back-on-purpose-and-one-tweak-cut-a-users-wait-from-2-5-minutes-to-30-seconds/), [NinjaOne](https://www.ninjaone.com/blog/enable-or-disable-delay-of-running-startup-apps-in-windows-11/), [ElevenForum](https://www.elevenforum.com/posts/199015/) | fixed | On Windows 11 24H2 and newer `StartupDelayInMSec` alone does not take the wait away: `WaitForIdleState` too |
| USB with the screen off | [Microsoft](https://learn.microsoft.com/en-us/microsoftteams/troubleshoot/teams-rooms-and-devices/usb-peripheral-power-drain-status-unhealthy), [ElevenForum](https://www.elevenforum.com/t/turn-on-or-off-usb-battery-saver-in-windows-11.7745) | fixed | The text spoke of something else. It is the option "Stop devices when my screen is off"; risk is now safe and the standard value is known |
| No Teredo | [Microsoft](https://learn.microsoft.com/en-us/answers/a/4553681) | fixed | No word about Xbox. Now it warns: party chat and multiplayer of the Xbox app may stop |
| No search nor tracking (services) | [ElevenForum](https://elevenforum.com/t/turn-on-or-off-night-light-in-windows-11.2300) | improved | The warning also names Night light |
| Priority for games, game scheduling (MMCSS), copy of the registry | [MMCSS](https://learn.microsoft.com/en-us/windows/win32/procthread/multimedia-class-scheduler-service), [RegBack](https://learn.microsoft.com/en-us/troubleshoot/windows-client/installing-updates-features-roles/system-registry-no-backed-up-regback-folder) | fixed | They only count after a restart, and did not say so |
| No internet while the laptop sleeps | Pretend Windows with and without Modern Standby | fixed | Offered on every PC; now only where there is Modern Standby |
| Battery percentage | The same, with and without battery | fixed | Offered on a PC without a battery |
| Settings without Home | Read | fixed | Offered on builds that do not have that page (needs 22621) |
| Windows does not delete by itself (Storage Sense) | [Policy](https://learn.microsoft.com/en-us/windows/client-management/mdm/policy-csp-storage) | fixed | "Back to the standard" turned Storage Sense on for who never had it on |
| .rdp files | [Microsoft](https://learn.microsoft.com/en-us/windows-server/remote/remote-desktop-services/remotepc/understanding-security-warnings) | improved | Text and title say that it takes protection away, and that an update may ignore it |
| Program in use first (scheduler and clock) | [bcdedit](https://learn.microsoft.com/en-us/windows-hardware/drivers/devtest/bcdedit--set), [BitLocker](https://learn.microsoft.com/en-us/windows/security/operating-system-security/data-protection/bitlocker/bcd-settings-and-bitlocker) | improved | The warning tells of the battery and that Microsoft keeps that option for debugging |
| MPO | [SageInfinity](https://sageinfinity.github.io/docs/FAQ/mpo), [TechPowerUp](https://www.techpowerup.com/forums/threads/disabling-mpo-multiplane-overlay-in-2025.331858/page-2) | improved | Says that on 24H2 and newer it does not always work |
| AMD: constant power, recording | Read | improved | Say which cards ignore it (from RX 5000 on, recording changes nothing) |
| Old features, no inventory | Read | improved | Say what really stops: Mail and Calendar sync, voice typing, "Most used" and the history of Run |
| Core isolation, hypervisor | [FACEIT](https://support.faceit.com/hc/en-us/articles/8546882512284-Enabling-Memory-Integrity-HVCI) | ok | The warning about anti-cheat is true: FACEIT asks for it on some accounts |

## The page of the Optimizer

| Function | How it was tested | Result | What changed |
|---|---|---|---|
| Home, areas, advanced | Pictures pt and en, `every_view_draws`, `everything_has_a_place`, room for the words of each line and tile | ok | |
| Essentials and profiles | Pictures of the list before applying, cancel, `areas_and_profiles_count_what_applies` | ok | Everything at once on a real Windows: `VM` |
| Profile with a failure in the middle, stop | `the_queue_goes_on_and_can_be_stopped`, `a_round_in_few_words` | ok | |
| Search | `finds_what_people_type`, `the_name_of_an_area_finds_it_whole`; a word that is nowhere | ok | |
| Escape and the side button of the mouse | `back_a_strange_word_and_undo_everything` | improved | Uses `ui::back_keys`: a question closes first, then the view |
| What DarkHub changed: undo one and all | `apply_and_undo_through_the_screen`, `back_a_strange_word_and_undo_everything` (values equal to before) | ok | |
| Restore point | Read, `a_round_in_few_words` | fixed | It turned System Protection on without a word. The answer now says so. Real one: `VM` |
| Windows apps | Pictures, `apps_have_a_name_in_each_language` | fixed | "Groove Music" is Media Player today, Get Help carries the troubleshooters with it, and the text no longer promises that everything returns from the Store |
| Uninstall OneDrive | `the_onedrive_of_the_whole_pc`; [Microsoft](https://learn.microsoft.com/en-us/sharepoint/per-machine-installation), [Winaero](https://winaero.com/uninstall-onedrive) | fixed | The one installed for the whole PC was not removed. The switch `/allusers` for removal comes from the community, not from Microsoft: `VM` |
| Uninstall programs | Pictures, `uninstall_commands`, `leftovers_stay_inside_the_program` | ok | Real one: `VM` |
| Priority | Picture, `priority_of_our_own_child` | ok | |
| Defender | Picture, `never_goes_around_tamper_protection`, `all_values_go_or_none` | ok | |
| Repair: reset Windows Update | `a_failed_reset_starts_the_services_again`, all commands pretended | fixed | A failure in the middle left Windows Update and its services stopped. Real one: `VM` |
| Repair: find out why, winget, old updates, features, panels | Pictures, `update_findings_have_texts`, `every_tool_is_complete` | ok | |
| DNS: change to a server that does not answer | `a_silent_server_is_never_used`, over an address that belongs to nobody | fixed | It was applied and "checked", and the PC lost the internet. Now DarkHub asks the two servers first; with no answer nothing changes and the page says why. Also for typed addresses, and for the Network page, which uses the same function |
| DNS: the list | Each server asked three times, twice in all. [UncensoredDNS](https://blog.uncensoreddns.org/blog/39-the-unfriendly-internet-turning-off-cleartext-lookups-in-september/) | fixed | UncensoredDNS closed its common DNS in 2022: out of the list. DNS.Watch answers, but in over 200 ms from here |
| Graphics card of each program | Pictures, `graphics_preference_keeps_the_other_switches` | ok | |

## Ultra Low Latency

| Function | How it was tested | Result | What changed |
|---|---|---|---|
| On, off, on again | `everything_comes_back` | ok | Real one: `VM`, new test |
| DarkHub killed in the middle | The same, second round: the next start gives all back | ok | Real one: `VM` |
| Something cannot be given back | `a_failed_restore_is_kept` | ok | Stays recorded for another try |
| Automatic, turned off by hand during the game | Read | read only | `VM` |
| Close what runs behind | Read, `the_switch_of_the_background_list` | fixed | The text said that Windows opens all again. OneDrive stops syncing until it is opened |
| Cloudflare DNS where the provider blocks it | `everything_comes_back` | fixed | The game would stay without DNS. Now only that part is refused and the rest turns on |
| Shortcut, ping, panel, choices one by one | `a_shortcut_is_what_was_pressed`, `hotkeys_and_hosts`, `choosing_one_by_one_and_going_back`, pictures | ok | |

## Fine tuning

| Function | How it was tested | Result | What changed |
|---|---|---|---|
| Cores per game | `a_rule_from_the_start_of_the_game_to_its_end`, `a_real_process_takes_the_cores_and_gives_them_back`, pictures with 7950X3D | ok | |
| Program chosen by hand | `a_chosen_program_leaves_the_list` | fixed | There was no way to take one off the list. Now it has an X |
| List of processes | Read | fixed | If Windows answered "too small" five times, half a list would be read as whole. Now that look is skipped. Not reproduced |
| Priority of a game | `a_priority_always_has_a_way_back`, `on_and_off_leaves_nothing_behind` | ok | Real one: `VM` |
| Interrupts | `interrupts_only_after_the_yes_and_back`, `goes_back_exactly`, pictures | fixed | After "Back to what it was" nothing said that a restart was needed. Real one: `VM` |
| Power plan | `made_used_and_gone`, `a_failure_leaves_the_plan_of_before`, pictures with a laptop | ok | Real one: `VM` |
| NVIDIA profile | `for_all_games_and_back`, `for_one_game`, `what_the_person_changed_since_stays`, picture | ok | The tests never save in the real driver |

## Open

- DarkHub opened with the password of another account: the page warns, but the tweaks of an account still go to the one of the administrator.
- Who turned on "Faster menus" in 1.2.0 sees it as partly on until it is turned on again.
- Using the real program off screen, with clicks, was not allowed in this session. The clicks above are of the page over the pretend Windows.
- The list of the Network page still has UncensoredDNS (`rust/crates/network/src/net.rs:578`), of another area. Choosing it is refused now.

## VM

From an administrator prompt in the test VM, with the test programs of `cargo test -p dh_optimizer --no-run` and `cargo test -p dh_tuning --no-run`; each one runs as `<test>.exe <name> --exact --ignored --nocapture`.

1. `vm::vm_every_item`, with nothing set: each item on and off, compared by reg, sc, bcdedit and powercfg. It must end with `bad 0`.
2. `vm::vm_every_item` with `DH_ITEMS=fasterMenus,StickyKeys,AccessibilityHotkeys,blockAdsAndSuggestions,darkMode,usbNoPower,advancedNetwork,kernelExtreme`: what changed in this cycle.
3. `vm::vm_all_together`: `DH_STEP=apply`, restart, `DH_STEP=check`, `DH_STEP=undo`, restart. Compare exports of `HKLM\SYSTEM\CurrentControlSet`, `HKLM\SOFTWARE\Policies` and `HKCU` from before and after. Open the Store, print to PDF, open a shared folder.
4. `vm::vm_deleted_plan` (new): ends on Balanced with nothing recorded.
5. `latency::tests::vm_ultra_killed_and_back` (new): `DH_STEP=on`, restart, `DH_STEP=back`. Then once without `DH_STEP`.
6. Ultra Low Latency automatic, by hand: choose `C:\dh\testgame.exe`, turn on "Turn on by itself", open the game (on in 2 s), turn off by hand (stays off), close and open the game (on again), end `DarkHub.exe` in the Task Manager, open DarkHub: off, and the plan and the mouse as before.
7. `vm::vm_action` with `DH_STEP=item:deepCleanOneDrive`, once with the OneDrive of the account and once after `OneDriveSetup.exe /allusers`. No `OneDrive.exe` left in `Program Files\Microsoft OneDrive`.
8. `vm::vm_action` with `DH_STEP=tool:resetWindowsUpdate`: `sc query wuauserv`, `bits`, `cryptsvc` and `usosvc` can start after it, and Windows Update searches.
9. `vm::vm_action` with `DH_STEP=point` on a VM with System Protection off: the point is there.
10. `vm::vm_every_item` with `DH_ITEMS=disableHibernation` on a VM without S4: `bad 0`.
11. Tuning: `vm::vm_priority_there_and_back`, `vm::vm_plan_there_and_back`, `vm::vm_interrupts_there_and_back` (`DH_STEP=stay`, restart, `DH_STEP=back`, restart).

## Ideas for the owner

- "Advanced" is the name of a ready profile and also of the list of deep tweaks, both on the opening view. Another name for one of them would avoid the doubt.
- The small panel of Ultra Low Latency keeps its size on a screen with a larger scale: it gets tiny on a 4K monitor.

## What the virtual machine showed (2026-12-30)

| Step | Result | What changed |
|---|---|---|
| `vm_all_together`: apply, restart, check, undo | ok: 25 recorded, none "not on", 0 left | |
| `vm_ultra_killed_and_back`, `vm_interrupts` with restarts | ok | |
| `deepCleanOneDrive`, restore point | ok | |
| Reset Windows Update, services disabled | fixed | It wrote in the registry that the service is no longer disabled, but Windows only reads that at the next start: it failed with "cannot be started". Now it asks Windows (`sc config`). A second try failed because of the folder left by the first; now that folder is waited for, removed, or left aside with another name. Run twice in a row: ok |

## Round 2

"Fakes" means the real script in PowerShell with every command that changes Windows replaced by a function that only writes its name.

| Function | How it was tested | Result | What changed |
|---|---|---|---|
| Reset Windows Update: services that were disabled | `a_reset_turns_the_services_on_for_windows_and_not_only_in_the_registry`; the script of before run with the same fakes | fixed | The first service that refuses a change (`trustedinstaller`) stopped the end of the script: the services after it stayed disabled and none of the four stopped ones started again. Now a refusal holds nobody back. The test of before never reached this part |
| Reset Windows Update: the answer | same test | fixed | A service that takes the change only in the registry (`dosvc`) is on after a restart, and the page said only "Done". Now it says that it takes effect after restarting |
| Reset Windows Update: over its time limit | `a_reset_over_its_time_leaves_the_end_to_somebody_else` | fixed | PowerShell is killed at the limit and its end does not run, so the update services stayed stopped. DarkHub starts them itself. Leftovers `.dh-old<number>` of a try that failed are cleaned too |
| Services of the catalogue, on and undo | `how_a_service_starts_is_told_to_windows`, `every_item_applies_and_undoes_exactly` | fixed, real one `VM` | Same pattern as the reset: only the registry was written, on and on the way back, so Windows went on with the old start type until a restart. Now Windows is asked first (start type only, the delayed start stays as it was), and the registry is the way when it refuses |
| Undo, failure in the middle, an item that gives way to another, temporary owners | Read the diff again, tests of `engine.rs` | ok | |
| DNS, Defender, restore point, OneDrive, old TCP | Read the diff again, tests of each | ok | Defender only writes the registry because Windows refuses its services, and the page says to restart |
| Page of the Optimizer and Fine tuning, English, 960x600 | pictures | ok | Nothing cut |
| Fine tuning: cores, interrupts, power plan, NVIDIA | Read the diff again, all tests of `dh_tuning` | ok | |

Open:

- Restore point: if PowerShell is killed at its limit, `SystemRestorePointCreationFrequency` stays 0 (Windows allows more than one point a day). Nothing else depends on it. `read only`.
- The reset gives `usosvc` and `dosvc` back as automatic, not as delayed automatic.

For the VM, as in the list above:

1. `vm::vm_services_are_told_at_once` (new): after on and after undo, with no restart, `sc qc` and the registry say the same for each service of `servicesManual`, and at the end the start type and the delayed start are the ones of before.
2. `vm::vm_action` with `DH_STEP=tool:resetWindowsUpdate`, after `sc config wuauserv start= disabled`, the same for `bits` and `usosvc`, and `Start=4` in the registry for `DoSvc`: `sc query` shows `wuauserv` running, and the answer asks for a restart if `DoSvc` refused. Once more right after.
3. `vm::vm_every_item` and `vm::vm_all_together` again: the way services are written changed.

## What the virtual machine showed, round 2 (2026-12-30)

| Step | Result | Note |
|---|---|---|
| `vm_action` reset of Windows Update, with `wuauserv`, `bits` and `usosvc` disabled | ok, 11 s | The try before it says nothing: disk D of the host stopped answering (storahci 129 at 11:28 and 12:23) and the whole VM stood still with it |
| `vm_services_are_told_at_once` | ok | 148 services, 7 changed, none waits for a restart, on and on the way back |
| `vm_all_together`: apply, restart, check, undo, restart | ok | 25 recorded, 0 left |
| `vm_every_item` | 118 ok, 13 not on this PC, 1 guarded | `tweak:disableWidgets`: Windows refuses the write (5) and nothing is left half done. The page says that Windows protects the setting. The test now counts it apart |

## Cycle 2, 2026-12-31

Over the tree after 1.2.1. Nothing was applied to a real Windows. The state of all 141 items was read on this PC (DarkOS, build 26300, without administrator) with `win::tests::reads_this_pc`. Only lines with news are here: the other items were read again and nothing was found (`read only`).

### Engine

| Function | How it was tested | Result | What changed |
|---|---|---|---|
| Any mix, undone in any order | `any_mix_undone_in_any_order_goes_back` (new): 120 seeds of tweaks, ready profiles over each other and Ultra Low Latency on top, undone in another order, on the pretend Windows | ok | No fault found. The test stays |
| DarkHub opened with the password of another account (was `open`) | `each_account_keeps_its_own`, `the_keys_of_the_person_at_the_desktop` (a private key), `another_account_is_told` | fixed, real one `VM` | Taskbar, theme, mouse and the rest of an account are now written to the person at the desktop (`HKEY_USERS\<SID>`), with the Store apps and folders of that person (from the list of profiles, where only administrators write). The record says whose each value is; the ones of a third account are kept and only shown when that person is at the desktop. The notice says who the changes are for |
| Undo when the service, card or device is gone (update, new card) | `what_is_gone_leaves_no_shell_behind` | fixed | Undo wrote the old value into a key that no longer existed and left an empty shell of a service or driver. Now it is taken as done |

### Detection

| Function | How it was tested | Result | What changed |
|---|---|---|---|
| Scheduler (`Win32PrioritySeparation`) | `the_same_result_written_another_way_counts`; [Microsoft](https://learn.microsoft.com/en-us/archive/blogs/embedded/master-your-quantum) | fixed | The default, 2, already gives on a desktop what 0x26 gives. It showed as off |
| Kernel always in memory | same test | fixed | Not asked for below 16 GB: Microsoft documents it for debugging, and it takes memory from who has little |
| Telemetry | same test; [Policy](https://learn.microsoft.com/en-us/windows/client-management/mdm/policy-csp-system) | fixed | 0 counts only on Enterprise, Education and Server; Home and Pro treat it as 1. A PC with 1 there showed as off |
| Grouping of services (svchost) | same test, this PC | fixed | Any value of the memory of the PC or more groups them all. The number of another program showed as off |
| Settings without Home | `hiding_the_home_of_settings_keeps_the_other_pages` | fixed | It wrote over the list of pages that the person or the company had hidden. Now it joins it |
| S3 sleep | `reads_this_pc` | fixed | Offered on PCs without Modern Standby, where it does nothing |
| HAGS | `win::hags`, d3dkmthk.h of the Windows SDK (`KMTQAITYPE_WDDM_2_7_CAPS`), read on this PC | improved | Without a value in the registry the page said "Default" and not what happens. Now it says whether HAGS is really on since the start, or that the card does not have it |

### Who it suits

| Function | How it was tested | Result | What changed |
|---|---|---|---|
| Ultra Low Latency on a Ryzen with two dies | `everything_comes_back` (new part) | fixed | "Full power" put the high performance plan on, which wakes the die that has to rest in a game ([Notebookcheck](https://www.notebookcheck.net/AMD-Ryzen-9-9950X3D-Review-Ryzen-7-9800X3D-levels-of-gaming-performance-and-power-efficiency-for-50-markup-over-the-Ryzen-9-9950X.976049.0.html) quotes the advice of AMD; the page of AMD was not found). The Optimizer already knew it. Now the plan stays and the line says why |
| Hibernation off, in the Advanced profile | `only_what_is_good_for_any_pc_goes_in_bulk` | fixed | It was marked beforehand, also on a laptop, where a battery that runs out asleep would lose the open work. Now it asks, says it, and starts without a mark |
| Razer and Logitech installers, WPBT | same test | improved | Out of the essentials: who has such a mouse, or the anti-theft of a laptop, may want them |
| Priority for games and MMCSS | [Microsoft](https://learn.microsoft.com/en-us/windows/win32/procthread/multimedia-class-scheduler-service) | improved | Only counts for programs that ask Windows for it, and the text says so |
| Program in use first | sources above | improved | "A small gain, and none on many PCs" |
| Quick TCP answer | [KB328890](https://learn.microsoft.com/en-us/troubleshoot/windows-server/networking/registry-entry-control-tcp-acknowledgment-behavior) | improved | "Only for games on TCP; most use UDP" |
| NVIDIA async P-states, AMD power gating, ULPS, ASPM, Intel async flips | No document of the makers was found | improved | The texts promised less stutter. Now: "Undocumented; undo if nothing changes" |
| NVIDIA always at full speed, no power throttling | Read | improved | A word for laptops and for processors with efficient cores |

### Rest

| Function | How it was tested | Result | What changed |
|---|---|---|---|
| Restore point stopped at its time (was `open`) | Read | fixed, not run | The limit of one point a day goes back from DarkHub when PowerShell did not reach its end |
| Reset of Windows Update (was `open`) | `a_reset_turns_the_services_on_for_windows_and_not_only_in_the_registry` | fixed, real one `VM` | `usosvc` and `dosvc` go back as delayed automatic |
| "Already on" on DarkOS | Read | improved | The tip says that turning it off puts the Windows default, and not the choice of DarkOS |
| Fine tuning: cores, interrupts, power plan, NVIDIA, priority | Read (the views only by picture), all tests | ok | Nothing found |
| Pages Optimizer, Graphics card, Advanced profile, Ultra Low Latency, Fine tuning (7950X3D and laptop) | Pictures, Portuguese 1366x820 and English 960x600; click tests over the pretend Windows (`apply_and_undo_through_the_screen` and the others) | ok | Nothing cut. The new notice of the other account and the line of a Ryzen with two dies were not seen in a picture |

Tests at the end: `dh_optimizer` 111 and 1, `dh_tuning` 44, all passed; the 12 of the VM were not run.

### Open

- Whether VBS is really running is read only from the registry here. The page of FPS asks the kernel.
- `HideRecommendedSection`, the Copilot button and the old Start menu depend on the edition and build; the texts already say that they may do nothing.
- Undocumented values of graphics cards were not measured on a card of AMD or Intel.

### VM

1. `vm::vm_every_item` (must end with `bad 0`), `vm::vm_all_together` (`DH_STEP=apply`, restart, `check`, `undo`, restart), `latency::tests::vm_ultra_killed_and_back`, `vm::vm_services_are_told_at_once`.
2. `vm::vm_action` with `DH_STEP=tool:resetWindowsUpdate` after `sc config usosvc start= disabled`: `sc qc usosvc` says `AUTO_START (DELAYED)`.
3. Two accounts, by hand: sign in with a standard account, open DarkHub with the password of the administrator. The notice names the case. Turn on "taskbar to the left", dark mode and mouse without acceleration: they change for the person at the desktop, and `HKCU` of the administrator stays. Close, open again, undo all: as before. Then sign in as the administrator and open DarkHub: nothing of the other person is listed.

### Ideas for the owner

- The power mode of Settings ("Best performance") is another way to more speed on laptops without another plan. Microsoft documents no function for programs to change it, so it was left out.

## Cycle 3, second look, 2026-12-31

By somebody who did not write cycle 2. The whole difference since 1.2.1 of `optimizer`, `tuning` and `core/src/user.rs` was read line by line; the checks marked "broken on purpose" were run in a copy of the sources, so nobody else saw the broken code.

| Function | How it was tested | Result | What changed |
|---|---|---|---|
| `Engine::import`, `import_ultra`: what the Electron edition left, with DarkHub open with the password of another account | `an_old_edition_does_not_speak_for_another_person` (failed before) | fixed | Those records are of the account that has the file, and were taken for the ones of the person at the desktop: an undo would have written there. They now wait for their owner, like the ones of 1.2.1 |
| Fine tuning, interrupts: a desktop on a UPS | `a_ups_changes_nothing_in_the_interrupts` (failed before) | fixed | It was taken for a laptop and lost the suggestion of cores. `laptop` lives now in `dh_optimizer::win`, one copy for the optimizer, fine tuning and the hardware pages |
| Fine tuning, power plan: a desktop on a UPS | Read | ok | Here any battery counts, on purpose: on the UPS the plan keeps what the person had |
| `maint::trim_ram` (Free up memory, Ultra Low Latency, the phone) with a game behind DarkHub or minimized | `what_fills_the_screen_is_in_use` | fixed | It emptied the game. It asks `dh_system::memory::covering` through a hook set beside `SPARED`, so no crate depends on another in a circle, and the program in front is always spared |
| The CCD notices of the power plan | Read | improved | "CCD" said nothing to a player; it now says "blocks of cores" |
| Journal of 1.2.1 read by this version | `each_account_keeps_its_own`, `records_of_dropped_settings_are_undone`, `a_tweak_that_grew_is_completed_and_undone`; read | ok | Same format: a record with `HKCU` is of the account of the file |
| `Win32PrioritySeparation`, HAGS, OneDrive, reset of Windows Update, services told at once | Read against the documents of Microsoft named in cycle 2 | ok | |
| DNS list: 64.6.64.6 | Read: `Act::Dns`, the mark of the one in use, the journal and the import of the Electron edition all go by address, never by name | fixed | "Verisign" is called "UltraDNS Public" today, as on the network page. Who had chosen it still sees it as chosen and can undo it |
| Names and lines of the 122 tweaks in both languages, as a player | Read | ok | Short, true, with the cost where there is one; everything has a way back but the ones that clean, and those say so |

Open:
- `hideSettingsHome` on a PC where a school or company already set `showonly:home` would leave an empty Settings. Never seen, and undo brings it back.

Broken on purpose, in a copy: the records of the Electron edition, the way back of 1.2.1 records, the program that fills the screen, the UPS in the check of laptops and in the interrupts. The test of each one failed.

Pictures looked at: the notice of another account in both languages (forced on in a copy), power plan of a Ryzen 9 9950X (two dies) in Portuguese and English and of a 7950X3D, cores of a 9950X, the DNS list in English.

VM:
- `vm::vm_every_item`, `vm::vm_all_together`, `latency::tests::vm_ultra_killed_and_back` (dh_optimizer); `vm::vm_interrupts_there_and_back`, `vm::vm_plan_there_and_back` (dh_tuning).
- By hand: a full screen game open and DarkHub in front, "Free up memory": the game keeps its memory in the Task Manager.
- By hand, two accounts: a standard account opens DarkHub with the password of an administrator who used the Electron edition; what that one had turned on does not show as on, and an undo writes nothing in the standard account.
