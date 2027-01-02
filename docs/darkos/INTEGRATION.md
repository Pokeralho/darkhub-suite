# DarkHub inside DarkOS

What each side promises the other. DarkHub is this repository; DarkOS is the image built in `D:\Backup\ISOLab` (read only from here).
State read on 2026-12-31: DarkHub 1.2.1 (`f9c228b`) with the changes of audit cycles 2 and 3, DarkOS 1.1.0 (image of 2026-12-28).
`rust/crates/system/src/darkos.rs`, test `the_contract_with_the_image`, fails when the DarkHub side of this page stops being true.

## The contract

### Which version goes in

| | Today in the ISO | To embed |
|---|---|---|
| File | `Apps\DarkHubSuite\DarkHub-Setup-1.1.0.exe` | the newest `rust\dist\DarkHub-Setup-<version>.exe` |
| SHA-256 | `8EB1299C...55BC21` | the line of `rust\dist\SHA256SUMS.txt` |
| Written in | `Build-Config.json:153` and `Payload\OEM\$1\ProgramData\DarkOS\Apps\apps.json:34-44` | the same two places, both (what each one stops is below) |

Embed 1.2.7: `DarkHub-Setup-1.2.7.exe`, `e9ad2f1fcf39c5e3515f95d73820765106aa167f80c3eabf4b3b24dd1de805d0`, 260692189 bytes. 1.2.2 is the first
with the DarkOS fixes of cycles 2 and 3 (module 14, home card, own place in the menu); 1.2.1 does **not** have them.

Only the folder `Apps\DarkHubSuite` holds the installer. `Build-Golden-Media.ps1:73` copies the whole of `Apps` to the media, so an old
installer left there goes in too. What a mistake does:

| Mistake | What happens |
|---|---|
| The file of `apps.json` is not in `Apps` | `Build-Golden-Media.ps1:80` stops at once |
| The hash in `Build-Config.json` is not the one of the file | `Build-Golden-Media.ps1:83` stops at once |
| The hash in `apps.json` is wrong, or the file is not in `Build-Config.json` | **nothing stops here.** Hours later, in the audit VM, `Install-Applications.ps1:89` refuses the installer and `Capture-Golden.ps1:58` stops because DarkHub is missing |

### Silent install

`DarkHub-Setup-<version>.exe /S`, as administrator. No window, no question, no restart asked.

| Exit code | Meaning |
|---|---|
| 0 | installed |
| 2 | nothing changed: another setup open, a file in use, a damaged installer, or a `--functions` or `--lang` that is not understood. Without administrator Windows does not even start it |
| 3 | installed, but what `--functions` or `--lang` asked was not kept: DarkHub starts as after `/S` alone. Only when one of the two was given |
| 1 | only with the window: closed before the end |

It never returns 3010. `Install-Applications.ps1:94` accepts 0 and 3010 and stops at anything else, which is right.
`--uninstall` removes with a window; `Uninstall.exe /S` removes in silence. `--updated` and `--force-run` are for DarkHub updating itself.

Two optional arguments say how DarkHub starts for who has nothing of it yet. `/S` alone is exactly as before: nothing is written.

| Argument | What it does |
|---|---|
| `--functions=<x>` | what works in the background: `recommended`, `all`, `minimal`, or the ids that stay on, with commas (the others go off) |
| `--lang=<x>` | `pt-BR` or `en-US`. Without it, the language of Windows |

The value may also come after a space (`--lang pt-BR`). A name that is not known, an empty value or the same argument twice ends with code 2
before anything is unpacked or changed.

```
DarkHub-Setup-<version>.exe /S --functions=recommended --lang=pt-BR
DarkHub-Setup-<version>.exe /S --functions=desk,overlay,share
DarkHub-Setup-<version>.exe /S --lang=en-US
```

| Value | Turns on |
|---|---|
| `recommended` | `desk`, `overlay`, `monitor`, `savebackup`, `networktools`, `share`, `maintenance`, `autoclicker`. Nothing that records or needs a driver. On Windows 10, without `desk` |
| `all` | also `clips` (records the screen), `realtime` and `sound`. Never `pawnio` nor `fans` |
| `minimal` | nothing |
| ids | any of those, plus `pawnio` (driver of the sensors) and `fans`, which brings `pawnio` with it |

They are read at the first opening of each account that has nothing of DarkHub, and applied only after that person sees the welcome screen.
So with `--drivers` at the first logon nothing of it is applied, and the desktop does not open while the drivers install. An account that
already has DarkHub settings (this edition or the Electron one) neither gains nor loses anything.

**Recommendation for the image** (only that; the owner decides): `/S --functions=recommended --lang=pt-BR`, the same start as somebody who
installs by hand and accepts what is offered.

### What it leaves on the PC

| Where | What |
|---|---|
| `C:\Program Files\DarkHub` | `DarkHub.exe`, `DarkHubDesk.exe`, `DarkHubFiles.exe`, `Remove.exe`, `Uninstall.exe`, `libEGL.dll`, `libGLESv2.dll`, `resources\` |
| `...\resources\electron\services\darkos` | the module, its command line, the catalogue and the update package of DarkOS |
| Start menu of all users | `DarkHub.lnk`, `DarkHub Files.lnk` |
| Desktop of all users | `DarkHub.lnk`, on the first install only |
| `HKLM\...\Uninstall\DarkHubNative` | name, version, how to remove |
| `HKLM\Software\Classes\darkhub` | the address `darkhub://` |
| `%APPDATA%\DarkHub Native` | settings, made when each person first opens it. Nothing is made by the installer |
| `C:\ProgramData\DarkHub-Choices\choices.json` | only with `--functions` or `--lang` (or the questions of the window, on a new PC): what was chosen. Only administrators and SYSTEM write there. Removing DarkHub removes it; an update leaves it |

No service and no scheduled task. The silent install does **not** make DarkHub start with Windows; the window of the installer does.
The path `C:\Program Files\DarkHub\DarkHub.exe` is fixed: the image pins `DarkHub.lnk` (`LayoutModification.xml:16`, catalogue item
`ui.start.pins`), checks the exe (`apps.json:44`, `Capture-Golden.ps1:38`) and starts it (`First-Logon.ps1:15-16`).

### Arguments the image may use

| Argument | What it does |
|---|---|
| `--drivers` | first logon: opens on Drivers, waits for the internet and installs what has no driver, the graphics card first. The welcome screen waits for the next opening |
| `--tray` | opens beside the clock, no window |
| `--lang <pt-BR\|en-US>` | opens in this language and keeps it, also over what the person had. The installer uses it when it opens DarkHub |

Everything else (`--desk`, `--give-back`, `--shot`) belongs to DarkHub and may change.

### What DarkHub reads from DarkOS

| Where | Used for |
|---|---|
| `C:\ProgramData\DarkOS\bin\DarkOS.Recovery.psm1` | "this is DarkOS", and the module when it is at least as new as the bundled one **and** only administrators can write to the folder. In the images up to 1.1.0 they are not the only ones (difference 3), so DarkHub always uses its own |
| `C:\ProgramData\DarkOS\Recovery\manifest.json` (and `.bak`) | "this is DarkOS" too; the version, the profile, each change and what was there before |
| `...\Recovery\policy\catalog.json` | the list of changes, while this DarkOS is older or newer than the update package of DarkHub. When it is of the same version, or the file is gone, DarkHub uses its own: an installed 1.1.0 gets the corrections of the catalogue with the update of DarkHub |
| `...\Recovery\AppPackages\index.json` | apps that come back without internet. The others come from the Microsoft Store by the `storeId` of the catalogue |
| `HKLM\SOFTWARE\DarkOS` | `DefenderServiceStart`, `DefenderRemovedOffline` (bringing Defender back), `EdgeRemoved` (bringing Edge back). DarkHub writes `Version` after an update |

The image must not rename any of these. `HKLM\SOFTWARE\DarkOS\ImageBuilt`, `ImageProfile` and `GoldenBase` are not read.

### Updates

- **DarkHub** updates itself: `latest.yml` of the release, hash checked, then `/S --updated`.
- **DarkOS** updates from inside DarkHub, without internet. The package is `electron/services/darkos/update`. DarkHub offers it when
  `update.json` is newer than `darkosVersion` of the record; it makes a restore point named "Antes do DarkOS <version>" first, keeps
  the old files in `Recovery\Files\DarkOS-<old>`, and an update cut in the middle goes on from there.
- The version is written in three places that must be equal: `update.json`, `$script:DK.Version` of the module (what a new image is
  born with) and `Invoke-AuditProvisioning.ps1:268`. The test compares the first two.
- A DarkHub update alone does not change `C:\ProgramData\DarkOS\bin`. It does not have to: the newest `# ModuleVersion` is used.

### Recovery without internet

Works: undoing any change (each one keeps the value from before, and what belongs to an account also goes back in the one in use), restore points, profiles, "restore everything", the apps with a saved
copy (5 families in the image). Needs internet: apps from the Store, Edge, drivers, Defender signatures.

If the record is damaged (power cut), the module takes `manifest.json.bak`. If both are bad it says so and writes nothing over them.
If another program has it open (antivirus, backup), the module waits up to 3 seconds, and then stops with an error and changes nothing.
If the module is gone, DarkHub still knows it is on DarkOS and uses its own.

## Checklist for the ISO session

What each step needs: 1 to 4 no administrator, 5 no administrator (QEMU), 6 administrator, 7 and 8 a VM. The base image
(`Checkpoints\40-install-golden-base.wim`, made by `Build-1.1-Admin.ps1`) does not depend on DarkHub and is used again as it is.

Before anything: release DarkHub, so that `rust\dist` has the installer and `SHA256SUMS.txt` of the version to embed. Check with
`Get-Content 'D:\Workspace\DarkHub Suite\rust\dist\SHA256SUMS.txt'`.

### 1 to 3. Files of the payload

One block for Windows PowerShell. Set `$new` first. It stops at the first error, keeps what it replaces in
`Checkpoints\before-darkhub-<version>`, and prints `True`, the changed lines (`Build-Config.json:153`, `apps.json:37` and `:40`), the
version of the module (14 or more) and `False` (Extras is gone). Tried on 2026-12-31 on copies of these files, never on the real folder.

```powershell
$ErrorActionPreference = 'Stop'
$repo = 'D:\Workspace\DarkHub Suite'; $W = 'D:\Backup\ISOLab'
$new  = '<version>'                                 # the DarkHub to embed: the one of rust\dist\SHA256SUMS.txt
$oem  = "$W\Payload\OEM\`$1\ProgramData\DarkOS"   # `$1 is a real folder name
$exe  = "DarkHub-Setup-$new.exe"
$undo = "$W\Checkpoints\before-darkhub-$new"      # everything that these lines change, as it was
if (Test-Path -LiteralPath $undo) { throw "already there: $undo" }

# the installer is the released one
$hash = (Get-FileHash -LiteralPath "$repo\rust\dist\$exe" -Algorithm SHA256).Hash
if ((Get-Content "$repo\rust\dist\SHA256SUMS.txt" -Raw) -notmatch "(?im)^$hash\s+$([regex]::Escape($exe))\s*$") { throw 'not the hash of SHA256SUMS.txt' }

# copies to go back to
New-Item -ItemType Directory -Force "$undo\DarkOS\Apps" | Out-Null
Copy-Item "$W\Build-Config.json", "$W\Scripts\Invoke-AuditProvisioning.ps1" $undo
Copy-Item -LiteralPath "$oem\Apps\apps.json" "$undo\DarkOS\Apps"
foreach ($d in 'bin', 'Recovery', 'Guides', 'Branding') { Copy-Item -LiteralPath "$oem\$d" "$undo\DarkOS" -Recurse }

# 1. installer: the new one in, the old one out, version, name and hash in the two lists
Move-Item "$W\Apps\DarkHubSuite" "$undo\DarkHubSuite"
New-Item -ItemType Directory "$W\Apps\DarkHubSuite" | Out-Null
Copy-Item -LiteralPath "$repo\rust\dist\$exe" "$W\Apps\DarkHubSuite"
$utf8 = New-Object Text.UTF8Encoding($false)
foreach ($f in "$W\Build-Config.json", "$oem\Apps\apps.json") {
  $t = [IO.File]::ReadAllText($f)
  # from the name of the program to its hash, and nothing after it
  $re = [regex]'(?s)("name": "DarkHub Suite",\s*"version": ")[^"]+(".*?DarkHub-Setup-)[\d.]+(\.exe".*?"sha256": ")[0-9A-Fa-f]{64}'
  if ($re.Matches($t).Count -ne 1) { throw "DarkHub not found once in $f" }
  $t = $re.Replace($t, { param($m) $m.Groups[1].Value + $new + $m.Groups[2].Value + $new + $m.Groups[3].Value + $hash })
  $null = $t | ConvertFrom-Json
  [IO.File]::WriteAllText($f, $t, $utf8)
}

# 2. nothing old over the new image: Extras is newer only than the image of 1.1.0
Move-Item "$W\Payload\Extras" "$undo\Extras"

# 3. module, command line, catalogue, guide and pictures of this DarkHub
$src = "$repo\electron\services\darkos"
Copy-Item "$src\DarkOS.Recovery.psm1", "$src\DarkOS.Cli.ps1" -Destination "$oem\bin" -Force
Copy-Item "$src\policy\catalog.json" -Destination "$oem\Recovery\policy" -Force
Copy-Item "$src\update\Guides\*" -Destination "$oem\Guides" -Force
Copy-Item "$src\update\Branding\*" -Destination "$oem\Branding" -Force

# look at the result
(Get-FileHash "$W\Apps\DarkHubSuite\*.exe").Hash -eq $hash
Select-String -LiteralPath "$W\Build-Config.json", "$oem\Apps\apps.json" -Pattern "DarkHub-Setup-|$hash" | ForEach-Object { '{0}:{1}' -f (Split-Path $_.Path -Leaf), $_.LineNumber }
Select-String -LiteralPath "$oem\bin\DarkOS.Recovery.psm1" -Pattern '^# ModuleVersion|^\s*Version\s*=' | ForEach-Object Line
Test-Path "$W\Payload\Extras"
```

- Step 2 moves all of `Extras`, not only DarkHub: its module, catalogue and `First-Logon.ps1` are the same files the payload already had,
  and the pictures are the same as in `OEM`. The media and both installers work without that folder (`Build-Golden-Media.ps1:107`, `osetup\src\install.rs:155`).
- Three catalogue items left every profile (see "Changes of the catalogue"), so a new image has three less.
- To go back: put each thing of `Checkpoints\before-darkhub-<version>` where it was.

### 4. Two lines for the folders (recommended)

In `Scripts\Invoke-AuditProvisioning.ps1`, right before the line `Banner 'SYSPREP /generalize /oobe /shutdown'`. They close difference 3; without them
nothing breaks, but the ClamAV signatures of the image go on being ignored.

```powershell
foreach ($d in "$env:ProgramData\DarkOS", "$env:ProgramData\DarkHub") {
    & icacls.exe $d /inheritance:r /grant:r '*S-1-5-18:(OI)(CI)F' '*S-1-5-32-544:(OI)(CI)F' '*S-1-5-32-545:(OI)(CI)RX' | Out-Null
}
```

`DarkOS-Setup.exe` needs a rebuild only if `rust/osetup` changed: it did not since 1.1.0 (`git log --oneline -1 -- rust/osetup` says `4339f78`).
If this image is a new version of DarkOS, raise the three places of "Updates" together and write what is new in `update.json`. If only DarkHub
changes, leave 1.1.0: PCs that have 1.1.0 are then not offered an update, and get the same fixes with the update of DarkHub.

### 5 and 6. Build

```powershell
$S = 'D:\Backup\ISOLab\Scripts'; $run = '-NoProfile', '-ExecutionPolicy', 'Bypass', '-File'
powershell @run "$S\Build-Golden-Media.ps1" -Mode Audit      # Work\DarkOS_audit.iso; the log says which hash it checked
powershell @run "$S\Run-GoldenQemu.ps1" -Action Destroy      # the audit VM of last time
powershell @run "$S\Run-GoldenQemu.ps1" -Action Create
powershell @run "$S\Run-GoldenQemu.ps1" -Action Start        # installs, runs the audit script, sysprep, and turns itself off
powershell @run "$S\Run-GoldenQemu.ps1" -Action Status       # QEMU also ends at each restart of the guest: Start again until sysprep has turned it off
powershell @run "$S\Run-GoldenQemu.ps1" -Action ToVhd        # Work\golden-capture.vhd
```

Then, as administrator, `Finish-Golden.ps1` (boot image, capture, final media):

```powershell
powershell -NoProfile -ExecutionPolicy Bypass -File D:\Backup\ISOLab\Scripts\Finish-Golden.ps1
```

The capture log must say `verificacao DarkHub OK` and `ClamAV assinaturas OK`. The result is `Work\DarkOS_golden.iso`, its hash in `Logs\DarkOS_golden.iso.sha256.txt`.

### 7. The final ISO in a clean VM

1. First logon opens DarkHub on Drivers, and `C:\ProgramData\DarkOS\Logs\First-Logon.log` ends with `DarkHub --drivers aberto`.
2. These lines, in PowerShell of the VM, say the embedded version, the module, and three times the same version:

```powershell
(Get-Item 'C:\Program Files\DarkHub\DarkHub.exe').VersionInfo.FileVersion
(Get-ItemProperty HKLM:\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\DarkHubNative).DisplayVersion
Select-String 'C:\ProgramData\DarkOS\bin\DarkOS.Recovery.psm1', 'C:\Program Files\DarkHub\resources\electron\services\darkos\DarkOS.Recovery.psm1' -Pattern '^# ModuleVersion' | % Line
(Get-Content C:\ProgramData\DarkOS\Recovery\manifest.json -Raw | ConvertFrom-Json).darkosVersion
(Get-ItemProperty HKLM:\SOFTWARE\DarkOS).Version
```

3. The home page has the DarkOS card, with the right version and "all of them in effect"; the DarkOS page lists some 25 removed apps, not 5.
4. In the DarkOS page, undo "taskbar on the left" (`ui.taskbar.left`) and "file extensions" (`ui.explorer.showExt`), sign out and in: the taskbar is in the centre and the extensions are hidden, in this account.
   Apply both, sign out and in: as the image had them. The image needs nothing for this: its record has no values of the account, and the module uses those of the profile.
5. Undo one service, restart, apply it again. Make a point, switch profile, go back to the point. Cut `manifest.json` in half and open the page: it still lists everything.

### 8. An installed DarkOS 1.0 with this DarkHub

The card offers the update. Run it, restart, look again: the card says 1.1.0, and undoing "Widgets" and the other two items that left the profiles still works.
What the person changed in Settings after installing (dark theme, taskbar) must be the same after the update, and the line of the item says "your account has another choice".

## Differences found (ISO side, not changed)

Ranked by what they break.

1. **The old DarkHub comes back over the new one.** `Build-Golden-Media.ps1:107-110` copies `Payload\Extras` over `C:\` at installation, and
   `Extras\Program Files\DarkHub` has `DarkHub.exe`, `Remove.exe`, the module, the catalogue and two pictures of 1.1.0. With 1.2.x embedded, the PC would have a program of 1.1.0
   beside libraries, `DarkHubDesk.exe` and an uninstall entry of 1.2.x, and module 11.
2. **112 MB that nobody reads, up to DarkHub 1.2.1.** The image ships ClamAV signatures in `C:\ProgramData\DarkHub\ClamAV\db` (`Payload\OEM\$1\ProgramData\DarkHub`,
   checked by `Capture-Golden.ps1:41`), but DarkHub read only `%APPDATA%\DarkHub Native\clamav\db` and downloaded them again. The next DarkHub copies them on
   first use (`clam.rs`, `bring`), but **only when no one but administrators can write to those folders**, which needs step 4 of the checklist.
3. **Any user can add files to `C:\ProgramData\DarkOS` and `C:\ProgramData\DarkHub`.** Folders made by the installation inherit the rights of `ProgramData`, where
   `Users` may create files and folders. Read on this PC (DarkOS 1.0): `DarkOS\bin` and `DarkOS\Recovery` give `Users` Write, inherited. `DarkOS` holds the
   module that runs as administrator. DarkHub defends itself (it does not run a module from an open folder), at the price of never using the one of the image. Step 4 closes it.
4. **The installer embedded is not the one released.** 250562897 bytes in the ISO, 249653049 in `rust\dist` for 1.1.0.
5. **ClamAV versions differ**: 1.5.5 in `Build-Config.json:152`, 1.5.4 in DarkHub. DarkHub only installs its own when there is none, so nothing breaks.
6. **`Docs\CONTRACT.md` is from the first iteration**: `C:\ISOLab` (6-10), account "Memory" with a password (62) while `autounattend-golden.xml` makes
   "DarkOS" without one, Defender always on (58) while the image turns it off, version 1.0.0 (50), SetupComplete (27). Nothing about `--drivers`, Extras or `DarkOS-Setup.exe`.
7. **Scripts of 0.5.0**: `Make-Manifests.ps1:10,23` (`/S /allusers`), `Rebuild-DarkHub.ps1:2,28`, `Commit-DarkHubModule.ps1:1` (repository in `C:\Workspace`).
   They would put the wrong thing in the image if run. Delete them.
8. **VM tests of the old edition**: `Invoke-DarkOSVmTests.ps1:271-272` look for `DarkHub.url`, which the image itself deletes (`Invoke-AuditProvisioning.ps1:123`).
9. `Invoke-AuditProvisioning.ps1:190` cleans caches `darkhub*-updater` of the Electron edition. The Rust edition has none. Harmless.

## Changes of the catalogue

Checked against the policy files of Windows (`C:\Windows\PolicyDefinitions`) and the module, on 2026-12-31. The first three are done on this side
and reach the image with step 3 of the checklist: they are in no profile any more, and who has them applied can still undo them.

| Item | Found | Done |
|---|---|---|
| `perf.powerThrottling.off` | It writes under `SOFTWARE\Policies\...\Power\PowerThrottling`. `Power.admx:667` uses `SYSTEM\CurrentControlSet\Control\Power\PowerThrottling`: it never had an effect | Out of the profiles. The real switch is in the Optimizer, where it is explained: it is for recording and streaming, not for FPS |
| `ui.widgets.taskbar.off` | No policy file of Windows knows `TaskbarDa`. `privacy.widgets.off` (`NewsAndInterests.admx`) already turns Widgets off | Out of the profiles |
| `perf.prioritySeparation.foreground` | 38 is what a client Windows does with its default, 2 | Out of the profiles; the text no longer promises a gain |
| `power.ultimate.active`, `power.hibernate.off` | Undone at the first logon on laptops and on Ryzen of two dies, but a change of profile brought them back, and the list had only four processors | A profile leaves them out on those PCs; the list is the one of the Optimizer (all of the 9000 series with two dies too) |
| `perf.startupDelay.off` | Reported to need `WaitForIdleState` = 0 as well since 24H2. No official source found and not measured | **Open.** Measure in the VM: time from logon to the first startup program, with and without it. If true it must be a new item: adding an entry to this one would show as "undone" on every DarkOS already installed, and its undo would not take the new value back |

For the next version of DarkOS: put the first three in `retire` of `update.json`, to clean the PCs that have them.

## Proposed improvements for DarkOS

Ranked by gain for the person against the risk.

| # | What | Evidence | Risk |
|---|---|---|---|
| 1 | Embed the next DarkHub, empty Extras and close the two folders | differences 1 to 3 | low; the VM steps above cover it |
| 2 | Ask about protection at the first logon: Defender on, or off as today | `Build-Golden-Offline.ps1:225-240` turns off Defender, its services and Smart App Control. ClamAV only looks when asked, so a new PC has nothing watching files | low for the image, DarkHub already brings Defender back (`defender.rs:207`); some FPS for who turns it on |
| 3 | A password, or at least a warning, on a PC that leaves the house | `autounattend-golden.xml`: administrator account without password and permanent automatic logon | none if it is only a notice in DarkHub |
| 4 | English in `DarkOS-Setup.exe` and in the image | the installer has Portuguese only (`welcome.rs`, `Lang::Pt`) and the image is pt-BR | medium: a second language pack makes the ISO larger |
| 5 | A silent switch in the DarkHub installer to start with Windows, or the question at first opening | after `/S` it does not start with Windows, so clips and the overlay are off until it is opened | low; more memory in use from the start, so it is the owner's choice |
| 6 | Retire the documents and scripts of 0.5.0 (differences 6 to 8) | they contradict the image | none |
| 7 | One file with the version of DarkOS, read by the module, the image and the update | three places today | low |

Undoing a change of DarkOS gives back what was there before, with these exceptions, found by comparing every catalogue item with the scripts of the image:

| Item | What undoing does not do |
|---|---|
| Items of the scope `defaultUser` (dark theme, taskbar, mouse acceleration, Game Mode, Game DVR, notifications...) | From module 14 on they go back in the profile of new accounts **and** in the account at the desktop, where only a value that is still exactly the one DarkOS wrote is touched. Other accounts of the PC keep theirs until they open DarkHub themselves. The module used without DarkHub (no `-Person`) changes the profile only |
| `onedrive.preventSetup.defaultUser` | The start entry was removed offline; nothing to give back. In the account, a missing entry says nothing about who removed it, so it stays missing |
| `sec.defender.realtimeOff` | The image wrote the same policies before the record existed. DarkHub covers it when this item is undone by itself and in "restore everything" (`defender.rs`, `restore`), not when the module is used without DarkHub |
| Defender tasks, reserved storage, removed Windows features, Smart App Control | Not in the catalogue: no way back in DarkHub |

Not proposed: removing more services or packages. DarkOS 1.1 already gives back 28 of the changes of 1.0 (`update.json`, `retire`: printing, Xbox,
diagnostics, location, discovery of devices), and nothing measured here says that removing more gives FPS.
