# DarkOS: the page, the module, the place in the program, the installer and the image

Files: `rust/crates/system/src/darkos.rs`, `darkos_page.rs`, `electron/services/darkos/DarkOS.Recovery.psm1`, `rust/crates/hardware/src/driver/darkos.rs`, `rust/osetup`, and what asks `is_darkos`. The lines of cycle 1 are in [system.md](system.md).

## Cycle 2, 2026-12-31

Base 1.2.1 (`f9c228b`). Nothing of Windows was changed. "Fake Windows" is the module itself, run for real by Windows PowerShell with `-DryRun` over a temporary folder: it reads and writes its record there and only pretends to touch services, registry and apps. Seen with eyes means pictures on this PC, a real DarkOS 1.0. The page on another Windows was drawn by pointing `ProgramData` at an empty folder. The image was only read.

### The record and the module

| Function | How it was tested | Result | What changed |
|---|---|---|---|
| Record empty or cut in half (power cut) | `a_damaged_record_gives_way_to_the_one_before_it`; the module of 1.2.1 in the same folder answered with a new, empty record | fixed | Everything DarkOS knew how to undo was forgotten, in silence. Now the copy from before (`manifest.json.bak`) is read; with both bad it says so and writes nothing over them |
| Removed apps | `an_app_without_a_copy_is_still_a_removed_app`; the record of this PC: 25 removed, 5 with a copy; the module of 1.2.1 answered `[]` | fixed | The list had only the 5 with a saved copy. Those that come from the Store are there too, and marked "Microsoft Store" |
| A change that waits for a restart | `a_point_and_a_profile_see_what_waits_for_a_restart` | fixed | It waited for ever: "restart" never went away. After the restart it counts as in use |
| Go back to a restore point | same test | fixed | What waited for a restart was not undone, and the profile of the point was not put back |
| Change of profile with something waiting for a restart | read only, same helper as the point | fixed | Was left behind in the old profile |
| Change of profile on a laptop, or on a Ryzen of two dies | `a_profile_leaves_out_what_does_not_fit_the_pc` | fixed | It brought back the maximum power plan and took hibernation away, which the first logon had undone. Processors of two dies of the 9000 series were not known |
| Change of profile and what is of no profile (light look, default browser) | same test | fixed | It was undone without a word: the list shown before the change did not have it. It stays |
| First visit on another Windows | `six_questions_at_once_on_the_first_visit`; seen on a picture: "Could not be read" | fixed | Six questions at once each made the record, and some failed on the file of another |
| Items that did nothing: `perf.powerThrottling.off`, `ui.widgets.taskbar.off`, `perf.prioritySeparation.foreground` | `the_contract_with_the_image`; `Power.admx:667`, `NewsAndInterests.admx:15` of this Windows | fixed | Out of the profiles, with a text that says so |
| `perf.startupDelay.off` | read | open | Said to need one more value since 24H2; no official source. Steps in INTEGRATION.md |
| Module gone (antivirus, cleaner) | `a_darkos_without_its_module_is_still_darkos` | fixed | DarkHub took it for an ordinary Windows and offered changes with no way back to the record. The record is enough now, and the bundled module is used |
| Catalogue gone | read only | fixed | Every answer was an error. The bundled catalogue is used, also when a camera is repaired (`driver/darkos.rs`) |
| Reason of a failure without a list of results | `results_are_only_good_when_verified` | fixed | "Something failed", with no reason. Nothing to change was a failure too |
| Which module is used, and trust in the installed one | `darkosInstalledTrust`, `darkosModuleCache` (vitest), `the_real_module_answers_read_commands` | ok | |
| The tests of the old edition over the new module | `npx vitest run tests/darkos`: 48 pass | ok | |

### The page

| Function | How it was tested | Result | What changed |
|---|---|---|---|
| Top of the page | seen in both languages, 1366x820, 960x600 and 640x546 (960x820 with 1.5x text) | improved | The eclipse of the DarkOS wallpaper, with what is in effect as its light |
| Changes undone by Windows, "Reapply" | read | improved | An app that the person installed again was counted as undone and would be taken out. Not any more |
| Removed apps | seen; `a_removed_app_has_the_name_people_know` | improved | "Photos", not "Microsoft.Windows.Photos" |
| Overview and recovery tabs | seen | ok | |
| Changes, profiles, failures, versions, system tabs | cycle 1 | ok | Not looked at again |
| A change that weakens the protection | `a_change_that_weakens_security_needs_the_box` | ok | |
| Update 1.0 to 1.1 | `an_older_darkos_is_offered_the_update`; the plan read on this PC | ok | Real update: VM |
| Restore everything, profiles, apps, for real | fake Windows only | VM | |
| Create the USB drive | cycle 1 | ok | Not run again: nothing changed |

### Its place in the program

| Function | How it was tested | Result | What changed |
|---|---|---|---|
| Menu | `darkos_has_its_own_place`; seen, also at 960x540, where the last entry touched the search until the buttons got a little lower | improved | DarkOS has its own place, right under Home, and one click opens it. The page id is the same, so links, search and the guide still work |
| Card on the home page, on DarkOS | seen with the update waiting and without administrator; the states "all in effect" and "Bring back" need an administrator: VM | improved | New: version, what is in effect, what was undone with "Bring back", and the update. Reads two files and asks the module one question, once |
| Card on the home page, on another Windows | seen; "Do not show" clicked, and `darkos-invite.json` kept it | improved | New: one line, the page, the site and "Do not show", which is kept |
| Welcome screen | read | ok | Still the six areas in one line |

### What asks "is this DarkOS"

| Where | How it was tested | Result |
|---|---|---|
| Camera repair (`camera.rs:124,162`) | read; `the_module_knows_the_items` on the fake Windows | ok; the real undo is VM |
| Restore after an image that removed parts (`restore.rs`) | `what_the_darkos_image_takes_out_comes_back` | ok |
| Presets "only on DarkOS" (`network/hub`) | read; test `darkos true` of `preview.rs` | ok |
| Optimizer record (`optimizer_page.rs:452`) | read | ok |
| Defender turned off by the image (`defender.rs:207-210`) | read against `Build-Golden-Offline.ps1:225-240`: same names | ok; bringing it back is VM |
| Edge removed by the image | read against `Invoke-AuditProvisioning.ps1:138` | ok; VM |
| First logon, `--drivers` | read against `First-Logon.ps1:14-16` | ok; VM |

### The installer of DarkOS (`rust/osetup`)

| Function | How it was tested | Result |
|---|---|---|
| Partitions: whole disk, beside Windows, by hand, old table, too small, disk that changed | its own 18 tests; the code read | ok |
| Applying the image, rescue partition, extras, first logon | read against `Build-Golden-Media.ps1` | read only |
| The cover of the first logon | read | read only: at most 150 s, and it goes away alone |

## Cycle 3, second look, 2026-12-31

Everything of the module was run with `-DryRun` over folders of our own (path with an accent and spaces). No real record was opened for writing.

### The module (`DarkOS.Recovery.psm1`, 12 to 13)

| Function | How it was tested | Result | What was wrong |
|---|---|---|---|
| Reading the record while an antivirus or a backup has it (`Read-DkJsonFile`) | `a_record_in_use_is_waited_for`; the same script against the released module 11 | fixed | 11 stopped at once; 12 (read, not run) went to `.bak`, which is one change behind, and the next save would write that over the good record. Now it waits up to 3 s, then stops and changes nothing |
| Saving the record while somebody reads it (`Write-DkJsonFileAtomic`) | same script | fixed | 11: the change was made on the PC, the save failed, and the value from before was lost. It is tried again now, and goes to the disk before it takes the place of the old one |
| Record empty, `{}`, `[]`, a number, a text, half, only NUL, UTF-8 and UTF-16 with BOM | 11 forms, with a good `.bak`, a bad one and none | fixed | Empty with a good `.bak` began a new record in 11. Empty with a bad `.bak` did in 12. Now: the good `.bak`, or an error; a new record only when there was none |
| Batch cut halfway (error, time limit, PC off) | `a_batch_that_stops_halfway_is_on_record` | fixed | What was already done had no line in the history, and a long batch kept everything for the end. Now it saves every 5 s and always at the end |
| Items out of every profile, in Windows mode | `what_left_the_profiles_can_still_be_undone` | fixed | They left the list together with their undo |
| Change waiting for a restart: laptop and Ryzen rules, update, count of "mine" | same test, read | fixed | Counted as not applied, so an update or the first logon could miss it |
| Records written by 11, 10 and DarkOS 1.0 | the 1.0 record of the lab and one of each version | ok | |
| Two callers at once | mutex, second one waits; released also after an error | ok | |
| Standard user | refused before the module starts (`the_real_module_answers_read_commands`) | ok | |
| 5000 changes and 500 lines of history (4.1 MB) | dry run | ok, slow | 14 s for a read or a save. The real one has about 190 |
| StrictMode, ASCII, PowerShell 5.1 | `the_contract_with_the_image`, vitest `tests/darkos` (96) | ok | |

### Catalogue: undo against what the image applies

192 items; the 188 of 1.0 are all still there. The 28 of `retire` are the right 28. The way back does not match in these:

| Item | What happens | Result |
|---|---|---|
| All 29 of the scope `defaultUser` (theme, taskbar, mouse, Game Mode, Game DVR...) | The image writes them also to the account of the person; the module only to the profile of new accounts. Undoing changes nothing for who is logged on | fixed, see "The account at the desktop" |
| `onedrive.preventSetup.defaultUser` | The entry was removed offline: undo does nothing | harmless, stays: a missing entry says nothing about who removed it |
| `sec.defender.realtimeOff` | The policies were there before the record. DarkHub's own repair did it when this item was undone alone, not in "restore everything" | fixed (`Act::Original`), `VM` |
| `privacy.startWebSearch.off` with `privacy.webSearch.policy`; `privacy.contentSuggestions.off` with `ui.notifications.quieter` | Share one value each. Undone one by one in the order they were applied, the value stays 0. "Restore everything" goes backwards and is right | fixed, see "Two changes, one value" |
| `svc.lean.edgeupdate`, `edgeupdatem`, elevation service of Edge | Off in the image before the record | ok after the update; Edge repair in the page |

### Update 1.0 to 1.1, and the three items out of the profiles

| What | How it was tested | Result |
|---|---|---|
| Who has them applied sees them, with "Undo" | `what_left_the_profiles_can_still_be_undone`, both modes | ok on DarkOS, fixed on Windows |
| The update and a change of profile leave them alone; only the person (or "restore everything") undoes them | same test | ok |
| Which catalogue counts, the installed one or ours (`catalog`) | `the_catalogue_that_counts`; both catalogues of 1.1.0 compared (only 3 profiles and descriptions differ); pictures of this PC, a 1.0 with the new module | fixed: the installed one always won, and an installed 1.1.0 has no update to replace it, so a profile would bring the three back. With the same version ours counts now; a 1.0 keeps its own until its update |
| "In effect" count | same test: they count while they are applied | ok |
| The page offered again what a profile leaves out of this PC (laptop, Ryzen of two dies) | `a_profile_leaves_out_what_does_not_fit_the_pc` | fixed (`unfit`) |

### `docs/darkos/INTEGRATION.md`

Every line number, argument, exit code and hash was read again on both sides. Wrong and corrected: what stops with a wrong hash (nothing until the audit VM), the module of the image being used
(it never is: any user can write to its folder, read with `Get-Acl` on this PC), the signatures of ClamAV, the version of the module, the line of `First-Logon.ps1`. Steps 1 to 3 are one block of
PowerShell now, run here on copies of the real files: only the version, name and hash of DarkHub changed in the two lists.

### The look

Pictures, each one looked at, with states that need an administrator drawn by a pretend DarkOS (`DARKHUB_DARKOS=fine|lost|update|invite`, development builds only, `nav::pretend`): home card in its four states, and the page
(overview, changes, profiles, recovery, failures, versions, system), in Portuguese and English, 1366x820, 960x600 and everything at 1.5 (`DARKHUB_ZOOM=1.5`). Not every state in every combination. Nothing cut.

| Where | Result | What changed |
|---|---|---|
| Home card | improved | The ring stopped at 73 % beside "all of them in effect". Now it is whole when nothing was lost. The empty middle has the six areas as icons, one click to each |
| Lines of the changes | improved | "(TaskbarAl=0)", "(new users)" and names of policies left 28 texts. "(new users)" was also wrong on a Windows without DarkOS, where they change the account in use |
| Menu entry, page, invitation, pretend states | ok | |

The three pictures of `docs/darkos/preview/` are of the pretend state: its numbers are not of a real PC.

### Open

- The update of an installed DarkOS writes to the real registry: only the VM proves it.

### The account at the desktop (module 13 to 14)

DarkHub tells the module who is at the desktop (`-Person <SID>`, from `user::at_desktop()`; only to a module of version 14 or more). The module accepts it only when it is the SID of a person whose hive Windows has open,
never looks for one itself and never opens the hive of anybody. Nobody there: only the profile of new accounts, as before.

| Rule | Test (`dh_system`, `darkos::tests`, made-up registry) |
|---|---|
| Undo writes in the account only where the value, with its kind, is exactly what DarkOS writes | `an_undo_reaches_who_is_at_the_desktop_and_no_choice_of_theirs` |
| It goes back to what was there before our own apply (`accounts[SID]` in the record, one per account); without that (the image, modules up to 13) to the "before" of the profile; absent = the value is deleted | the same, and `what_we_write_in_the_account_goes_back_as_it_was` |
| No other account; not a SID of the system; not one that is not signed in | the first one |
| Undone by someone else, or by a DarkHub that only reached the profile: the line says "still in effect in your account", with Undo; "restore everything" takes it too, once | both |
| A profile, a restore point and the DarkOS update do not write over a choice of the person in what is in use already. Asking for that very change does, and it goes back to the choice | the second one |
| An account that refuses a write, loudly or not: both places back as they were, and the change is "failed" | `real_values_go_back_with_their_kind`: the real registry functions, on two folders of a key of the test, which it deletes |
| The page: in effect in both, "your account has another choice", "in effect in your account, not in new ones", "for new accounts on this PC" only with nobody at the desktop | `each_change_says_where_it_is_in_effect` |

What the person sees changes when they sign in again (Explorer reads most of it only then); the question before the change says so.

### Two changes, one value

The one that is undone first passes on to the other what was there before both, and while the other is in use the value stays as it needs. It holds for any two changes of the catalogue that write one registry value, also in
the account. `a_value_of_two_changes_ends_as_it_was_before_both`: both pairs, both orders, recorded by the image and by the module, applied twice, and the half that a module up to 13 had undone without passing it on.
Pairs of services (`svc.x.manual` and `svc.lean.x`) are not covered: the first of each is in no profile and in no record of an image.

Each of the 21 guards of both parts was broken once in a private copy of the module (`resources` beside a copy of the test program): every time the test named above failed. Two were not noticed at first (SID of the system,
account not signed in) and the tests were made stricter; looking at a third one showed a real fault, a value of the person that did not come back when the other change of the pair was in use.

Not run: `vm_darkos_account` (written, only compiled), the whole suite of `dh_system`, and a reading of the real state of this PC with module 14 (the session refused it).

## VM

Together, in the machine of `docs/audit/rust/README.md` with DarkOS and a restore of its disk at the end:

1. `cargo test -p dh_system -- --ignored vm::vm_darkos --test-threads=1` and `cargo test -p dh_hardware -- --ignored driver::darkos::tests::vm_darkos_items`.
2. DarkOS 1.0: open DarkHub. The home card says "Update to 1.1.0". Run it from the page, restart, open again: 1.1.0, no "restart" notice, nothing undone.
3. DarkOS 1.1: Recovery lists some 25 apps. Bring back one with internet from the Store, and one with a copy without internet.
4. Undo `svc.lean.trkwks`, apply it, do not restart: the page asks for a restart. Restart: it does not ask.
5. Make a restore point, change to Maximum Performance, go back to the point: the old profile is marked.
6. Damage: open `manifest.json` in a program that locks it and undo a change (it waits, then says so and changes nothing); empty `manifest.json` (keep `.bak`) and open the page; then rename `bin` and open it; then rename `Recovery\policy`. The page works each time.
7. Undo one change by hand in the registry, open DarkHub: the home card has "Bring back"; click: it says what was done and the card is green again.
8. Windows 11 without DarkOS: the home card invites, "Do not show" lasts after reopening; the page opens and explains.

9. The account at the desktop: `cargo test -p dh_system -- --ignored vm::vm_darkos_account --test-threads=1`, on the 1.1 image with somebody signed in: undoes all that belongs to the account, looks in `HKEY_USERS`, applies it again.
10. The same by hand, for what the eyes see: undo `ui.taskbar.left`, `ui.explorer.showExt` and `ui.theme.dark`, sign out and in: centre, no extensions, light. Apply, sign out and in: back. Then change the taskbar in Settings, apply the profile again: the choice stays, and the line says so.
11. Two accounts: make a second one, sign in, open DarkHub with the password of the first, undo `ui.taskbar.left`: it changes for the second and not for the first. In the first, the line says "still in effect in your account"; Undo.
12. Pairs: undo `privacy.startWebSearch.off`, then `privacy.webSearch.policy`: `ConnectedSearchUseWeb` in `HKLM\SOFTWARE\Policies\Microsoft\Windows\Windows Search` stays 0 after the first and is gone after the second.

## Ideas for the owner

- Ranked improvements of DarkOS itself, with evidence and risk, are in [docs/darkos/INTEGRATION.md](../../darkos/INTEGRATION.md).
- A DarkOS that says at the first opening of DarkHub that its account has no password and Defender is off, with one button for each.
- `DarkOS-Setup.exe` in English: it is Portuguese only.

## In the VM, 2026-12-31 (stock Windows 11, module 14)

- Changes one by one: 115 of 116 applied, in force and undone, nothing left behind. `privacy.widgets.off` is refused by Windows itself, is told so and rolled back.
- Profile Maximum Performance: 119 applied, 119 in force, 120 undone, `NOT BACK []` on the second try. The first one found two faults of the undo outside DarkOS, both fixed in the module and kept by `an_undo_outside_darkos_gives_back_what_was_there`:
  - who already had the value of `privacy.location.off` or `ui.transparency.on` got the opposite (`off` of the catalogue is for the image only);
  - who undid a change, chose something else by hand and applied it again got back the older value (the record is now taken again).
- Not run: `vm_darkos_account`, which needs an installed DarkOS 1.1 with somebody signed in.
