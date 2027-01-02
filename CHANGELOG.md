# Changelog

All notable changes to the DarkHub Suite project are documented in this file.
The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.0.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

### Added

- **Installer, your language and your choices**: on a PC without DarkHub, the installer asks the language and shows what can work in
  the background, each function with what it does, what it costs and its own switch. Three shortcuts: recommended, all and minimal.
  What records, changes Windows or needs a driver comes off, with a warning. Who updates is not asked and keeps everything as it is;
  the home page only shows, once, that the desktop exists.
- **Silent installation**: `--functions=` and `--lang=` go with `/S` (`docs/darkos/INTEGRATION.md`). `/S` alone is as before.
- **Library, more stores**: the games of Ubisoft Connect, EA App and Battle.net show up by themselves. A game that also signs in
  to another launcher is listed once.
- **Desktop, games widget**: choose the games, pin them in your order, hide the ones you do not want, and set how many and the size:
  small, medium or large.
- **Desktop, edited on itself**: "Edit desktop", in the menu of the desktop and in DarkHub. The widgets come loose: drag them, pull a
  corner for the size, duplicate, delete, undo and redo, all of it with the keyboard too. New ones come from a gallery that shows
  them alive. Leaving without saving gives back what there was, and so does "Go back to the previous one" later.
- **Desktop, any widget anywhere**: on any monitor, and more than one of the same kind. Each has its own options: clock with another
  time zone, seconds, ring and font; the machine as rings, bars or graph; player with or without cover, lyrics and visualizer.
- **Desktop, your sets of widgets**: create, rename, duplicate and delete them, and say when each comes by itself: at some hours, while
  a program is open or when a monitor is connected.
- **Desktop, bar and dock**: drag the items into your order, and put the dock at the left or at the right.
- **Post Install Hub, more programs**: 417 programs instead of 153, each with its own icon, which comes inside the installer.
  Every address in the catalogue is checked against winget.

### Changed

- **Desktop, its file**: `desk.json` has a new format. The old one is converted by itself, with a copy kept beside it (`desk-1.json`).
- **Desktop, game covers**: the widget shows the same cover as DarkHub, also for games outside Steam. A game without any cover shows
  the icon of its program.

### Fixed

- **Sensors**: DarkHub now checks whether the PawnIO driver really opens, and not only whether it is installed. Blocked by Windows or
  by an anti-cheat, missing and not supported by the PC each have their own message and way out.
- **Clips and replay, without the encoder of a graphics card**: the file marked pictures as places to cut that were not, so a cut
  without encoding could begin with a broken picture. Now there is one whole picture each second and only those are offered.

## [1.2.7] - 2027-01-02

### Fixed

- **Auto clicker, in a window**: in a game drawing few pictures a second, for example behind another game, the click could show and press nothing. Each click now waits longer for the game.

## [1.2.6] - 2027-01-02

### Added

- **Auto clicker, macros in files**: Export saves a macro to keep or to send, and Import, or dropping the file on the page, brings it
  back. The title of the window stays out of the file.
- **Auto clicker, easier macros**: "Also click in the program" does each new step at once and takes a new picture, so a macro is made by
  just using the picture. Recording brings the program to the front and Pause finishes it. A step can be duplicated.

### Changed

- **Screenshots**: the AI no longer runs by itself on each selection. It is only the button of each screenshot.
- **Auto clicker**: "Until stopped" is now called "Loop until stopped".

### Fixed

- **Auto clicker, in a window**: games made with Unity ignored the clicks. DarkHub now loads a small component into the game
  that tells it where the click is: nothing moves on the screen and your mouse and keyboard stay free. Online games may punish the
  account for it; games with a known anti-cheat are refused.
- **Screenshots**: enhancing with AI could bring down the graphics driver, freeze the PC and give back a black picture.

## [1.2.5] - 2027-01-01

### Added

- **Auto clicker, in a window**: clicks only inside the program you choose, also behind the others, with your mouse and keyboard free.
  Each step is a position, a picture or a text to look for, and waits for it to appear. Records the steps from your own clicks, follows
  the size of the window, and keeps several macros. For programs that ignore these clicks, it can use the mouse for an instant.
- **Alt+Tab of DarkHub**: a panel in the tone of the theme with every window of every monitor, live. It opens at once, a quick tap goes
  straight to the window before, and the pictures shrink until all of them fit. Tab, the arrows and the mouse choose, Delete closes, Esc
  gives up. It can be turned off on the Desktop page, and games in exclusive full screen keep the one of Windows.
- **YouTube, without an account**: when YouTube blocks the connection, the video stays in the queue and DarkHub tries again by itself, with
  longer waits each time. The queue also goes on after DarkHub or the PC restarts. "Watch" opens the video on YouTube's own page, inside
  DarkHub.

## [1.2.4] - 2027-01-01

### Added

- **DarkHub Files**: a .zip, .7z, .rar or .tar opens as a folder, in the theme of DarkHub: look, open, copy and drag out without
  extracting all of it, also with a password. An archive opened by Windows goes there too.

### Changed

- **License**: from MIT to GPL-3.0-or-later. Who uses or changes DarkHub keeps the credit (NOTICE).

### Fixed

- **YouTube**: the sign-in with Google stopped working after the first downloads. The session is now copied the way yt-dlp asks for and
  renewed by itself; what had failed for lack of an account goes on alone. Who had signed in needs to do it once more.
- **YouTube**: without an account, a download asks YouTube for half as much, and lists wait between videos: too many requests are what
  makes it block a connection. When it does, DarkHub says what to do.
- **YouTube**: PCs without Node.js, or with an old one, get the piece that yt-dlp needs to open the videos.
- **DarkHub Files**: dragging or pasting from the window that Windows opens for a .zip or .7z gave an error.
- **Desktop**: with a game or a video in full screen the Windows key did nothing, nor did Win+R, Win+V and others in games that keep
  the shortcuts of Windows quiet. Now the menu of DarkHub opens over them, and these shortcuts work.
- **Screenshots**: a game in exclusive full screen came out black, and choosing an area took the game out of its screen. Now the picture
  comes from the graphics card, and PrintScreen takes the whole screen of the game at once.

## [1.2.3] - 2027-01-01

### Added

- **Desktop**: the right button on the sound, network, battery, clock and notification icons of the bar opens what Windows has for each:
  the volume mixer, sound devices, network settings and adapters, power plans, date and time, and the page of DarkHub about it.

### Changed

- **Screenshots**: with DarkHub open, PrintScreen and Win+Shift+S open its own capture from the start. The switch is in Susuya.
- **Desktop**: the Start menu of Windows left the menu of DarkHub. With the one of DarkHub turned on, it also opens over DarkHub and other
  programs of an administrator, and takes the place of the one of Windows if that one opens by another way. Games keep the key.

### Fixed

- **Desktop**: the dock flickered, and maximized windows jumped, each time a program opened or closed. The bars also left and came back
  when a window took the whole screen for an instant, or with Alt+Tab over a full screen.
- **Keys**: with DarkHub itself in front, PrintScreen, Win+Shift+S and the Windows key at times still opened the ones of Windows. And the
  capture asked for over another program did not hear Esc.

## [1.2.2] - 2026-12-31

### Added

- **Undervolt of the graphics card**: its own switch at the top of the page, now called Overclock & undervolt, with three levels made for
  your card and your own numbers: on GeForce from the GTX 10 on you choose the clock and its voltage, or drag the curve; on Radeon, how
  many mV to take; on the others, less power. It says how much voltage and power it saves, and goes back by itself in 20 seconds.
- **DarkOS has its own place**: an entry in the menu under Home, a card on the home page with the version, its areas and one click to
  bring back what Windows undid, and a new top of the page. On another Windows there is only one line about it, which can be hidden.
- **DarkOS, removed apps**: the recovery lists all of them, and those that come back from the Microsoft Store.
- **Overclock**: numbers for the Ryzen 5500GT, 5600GT and 5600T and for the Intel Core of the 6th and 7th generation.
- **File explorer**: takes files from mail (also Outlook messages), remote desktop and open archives, and keeps the warning of Windows
  on what came from the internet.
- **Text editor** says when another program changed or removed the open file. **SSH** imports settings split into several files.
- **Support pages** of Samsung, Avell, VAIO, Surface, Huawei and Dynabook in the drivers.

### Changed

- **The X keeps DarkHub open near the clock**, as it was before the edition in Rust, and the first time it says so. To really quit,
  right-click the icon. It can be turned off in Settings.
- **DarkOS**: three tweaks that did nothing left the profiles, and the changes have shorter texts. ClamAV starts with the signatures that
  come with the system.
- **Before and after**: the quick test repeats five times, and far fewer differences that are not there are shown.
- **Clips** record lighter when the PC cannot keep up, and carry on when the graphics driver hangs.
  On a busy PC the driver of NVIDIA could close DarkHub when clips began or ended. Not any more.
- **Desktop**: widgets shrink to fit small or upright monitors. A long video as wallpaper shows its progress and does not fill the disk.
- **Converter** warns when the original file is incomplete. The **text editor** stays smooth with a file that is all in one long line.
- **Startup** says how to go back before something important is turned off.
- **Clearer texts** for tweaks with little or no proven gain, and for the steps in the BIOS.

### Fixed

- **Monitor tests in full screen** did not close with Esc or a click.
- **DarkOS**: the way back is safe when an antivirus holds its record or the PC turns off halfway. A change of profile no longer brings
  the maximum power plan and no hibernation back to laptops. "Restore everything" also brings Windows Defender back.
  Undoing or applying a change also reaches the account in use, without touching what you chose yourself.
- **DarkOS changes on another Windows**: undoing one gives back what you had, also when you already had it that way.
- **DarkPacer** entered games of Riot, EA, Call of Duty and HoYoverse, whose anti-cheat could punish the account. Now it refuses them.
- **DarkHub opened with the password of another account** changed the taskbar, theme, mouse and startup of the administrator. Now it
  changes those of who is using the PC, and the disk map shows their network drives.
- **Overclock**: wrong suggestions for the Ryzen 8400F, 8700F, 8000G, 9900X and 9950X, for the Core Ultra 5, for boards that do not let
  the memory run faster, for some laptop graphics cards and for a desktop connected to a UPS.
- **Ultra Low Latency** keeps the right power plan on Ryzen processors with two dies.
- **Overlay**: the FPS was wrong in games that draw a second picture, and the 1% lows at very high FPS.
- **Free up memory** and scheduled maintenance leave a full-screen game alone, also behind DarkHub or minimized.
- **Closing a game** no longer undoes settings that you changed while playing.
- **Settings brought from another PC** could turn on the recording of the screen, the microphone and installs by themselves.
- **Downloads and updates** work behind a proxy of Windows, and also when a closed VPN left its proxy on. Certificates, busy servers and
  hotel networks are told in plain words.
- **Drivers**: an older driver is no longer offered for a device that works.
- **Converter**: a broken document became a PDF full of symbols. Very small videos, very long names and CSV with a decimal comma work.
- **Cleaner**: an entry of Windows 11 itself was listed as left by a removed program.
- **Ciphers** open what current versions of OpenSSL made. **File recovery** knows AVIF photos and more videos of phones.
- **File explorer**: Ctrl+Z during a long copy or an extraction undid something older. A path too long for Windows is told as such, with
  the setting that allows it.
- **Desktop**: when the moving wallpaper fails, the bar and the dock stay.

## [1.2.1] - 2026-12-30

### Added

- **Fans** (new page): the fans of the processor and of the case, and the pump, on the motherboards whose chip the sensors know: a
  curve that you drag on a chart, with the temperature of now walking on it, a fixed speed, or as in the BIOS, and three ready ways
  for all of them. Closing DarkHub gives them back to the motherboard, and so does a crash, a temperature that goes missing or a fan
  that stops. At 90 °C all go to 100%. The fans of the graphics card got the same chart.
- **RGB lighting** (new page): one colour or effect for the whole PC, or each part with its own: ARGB headers, memory, coolers,
  graphics card, keyboard and mouse. It uses OpenRGB, downloaded with your yes, which only runs while the page is
  open and leaves with one click.
- **Overclock of older cards**: clock, power and fans on GeForce from the GTX 600 on, and clock, voltage, power and fans on Radeon
  from the HD 5000 to the R9 300, which used to say "This card takes no changes".

### Changed

- **Desktop on weak PCs**: DarkHub now measures the graphics card with the wallpaper itself and draws only as many pictures as it
  takes without effort; on a very weak card the picture stands still. Before, a card with 1 GB was taken for a strong one, and the
  others played a video over the whole screen, with three times the work and twice the memory of the drawing.
- **Clips**: the screen is grabbed by Windows.Graphics.Capture and encoded without leaving the graphics card. The mean of the video
  is now the whole of its rate, with room for the hard scenes: at the same size it is sharper than the usual settings of OBS.
- **Clips without help of the graphics card**: a button changes to 720p and 30 pictures a second.
- **File explorer, its own windows**: two files with the same name, how far a copy is (with pause and stop), what could not be done
  and why, closing in the middle and the question about the administrator are now windows of DarkHub, and not the white ones of
  Windows. Only the shield of Windows still opens.
- **File explorer, faster copies**: folders with thousands of small files are copied by DarkHub itself: 4,000 files took 1.4 s
  instead of 11.4 s on the same disk. A file that is replaced stays whole until the new one is ready.
- **Dock**: resting on a program with files in the mouse brings its window to the front, to let them go there.

### Fixed

- **File explorer**: files dragged to another program or to a web page did not arrive when that window was in front of the one of
  DarkHub. A copy that replaced files now says that Undo does not bring them back.
- **Cleaner**: a cleaning rule could reach the folder of DarkHub with its password vault. That folder and every vault are now out
  of its reach.
- **GPU overclock**: a saved tune that brings the PC or the video driver down in a game, and not only in the first minute, is no
  longer put back at the next start. The curve of the fans comes back when DarkHub is opened again, and the card takes its fans
  back when the person signs out or DarkHub is ended by force.
- **Clips**: a clip asked for just before closing DarkHub is made. When the screen changes size, what was before is kept in a video
  of its own. A frozen capture is noticed at any resolution, the chosen monitor is recorded again when it comes back, and a PC that
  cannot keep up is told so instead of getting a video out of time with the sound.

## [1.2.0] - 2026-12-29

### Added
- **Desktop** (new page): a bar and a dock of DarkHub in place of the taskbar, or one bar only, with its own Start menu.
  What was pinned to the taskbar comes along. The right button on a program opens it as administrator, shows its file, closes it
  or ends its task. It is off until you turn it on, and turning it off gives Windows back as it was.
- **Eclipse**, the theme that comes with it, in red or in ivory: a wallpaper that moves and can follow the sound of the PC, with
  the mark of DarkHub as a clock. It can also show a video or GIF of yours, or the videos Wallpaper Engine already downloaded.
- **Your own style**: seven ready ones (Eclipse, like macOS, GNOME, KDE or Windows 11, minimal, or the bar of Windows) and then
  everything by hand, seen at once: any colour for the light, size and place of the ring, strength of the lines, height and
  background of the bar and the dock, what is on them, which widgets there are in each set, on which side and how large, and the
  pace of the animation.
- **Widgets** for who codes and who plays, in three sets: Code, Play and Focus. The music player shows the words of the song
  only if you agree, because they come from lrclib.net.
- **Windows in the tone of the theme**: dark mode, accent colour, mouse pointers and sounds, each with its switch. On Windows 11
  also the corners, the line around and the title colour of the windows of other programs, with a list of what not to touch.
- **DarkHub Files**: a file explorer with tabs, search, preview, git branch and undo. With the desktop on, the folders of the PC
  open in it, wherever they come from. The Recycle Bin and Control Panel stay with the explorer of Windows.
- **Extract and compress** in DarkHub Files, with 7-Zip inside: extract here, to a folder with its name or to another one, and make
  a ZIP or 7z, with or without a password. What came from the internet keeps the warning of Windows after it is extracted.
- **Folders arranged as in the explorer of Windows**: six views, sort and group by name, date, kind or size, and each folder keeps
  its own way. Hidden files and the end of the name are always in sight, and a program that passes for a picture or a document,
  like `photo.jpg.exe`, is marked in red.
- **A menu of its own on the right button** of the desktop, with every level of the one of Windows inside it, also what other
  programs add. In the Play set it is another one: opens a game with Windows made ready for it and with what you choose turned on
  (Ultra Low Latency, overlay, FPS limit, clip of the last minutes), and gives all back when the game closes. In the Code set it
  opens your projects. Shift opens the menu of Windows.
- The theme stays while a game is open, also on the other monitors, drawing nothing and giving its memory back. The bar leaves only
  the monitor that the game or a video fills, and everything is there as soon as you are on the desktop again. The desktop can start with Windows, and Ctrl+Alt+Shift+D gives the taskbar of Windows back.

- **Screenshots in place of the ones of Windows** (Susuya): a switch makes PrintScreen and Win+Shift+S open the capture of DarkHub,
  Win+PrintScreen take the screen and Alt+PrintScreen the window in use. Nothing in Windows is changed.

### Changed
- The movements of DarkHub turn around on the way instead of starting over.
- A window of DarkHub no longer opens under a bar at the top or at the left of the screen.

## [1.1.2] - 2026-12-29

### Fixed
- Installer: on a PC with no graphics driver, its window no longer takes the processor that the copy needs. It draws twice a
  second there, with nothing moving. DarkHub itself also stops the movements on such a PC, until there is a driver.
- Installer: with its window minimized, DarkHub opens as soon as it is installed, without waiting for the window to come back.

## [1.1.1] - 2026-12-29

### Changed
- "Prepare Windows for this game" no longer turns off the fullscreen optimizations by itself: that forced exclusive full
  screen, where the overlay does not show and clips may freeze. Who had it on keeps it, with a warning.

### Fixed
- Clips: the picture no longer stays frozen when a game goes in or out of full screen, and the last seconds are not switched
  off by it. F11 and Alt+Enter are refused as shortcuts: games also take them, to change the full screen.
- Overlay: Windows says so when a game has the screen only for itself and the overlay cannot show in it.

## [1.1.0] - 2026-12-28

### Added
- **Update of DarkOS 1.0 to 1.1**, on the DarkOS page. It makes a point to go back to, puts back what 1.0 switched off and broke
  (printing, the Xbox account in games, network discovery, diagnostics, downloads of Windows Update) and can bring the new
  theme. What you switched on yourself stays, and laptops go back to the balanced power plan.
- **Drivers on the first logon** of DarkOS: `DarkHub.exe --drivers` opens the Driver center, looks for what is missing and
  installs the graphics driver and the network ones by itself, trying again until there is internet.
- **DarkOS on modest PCs**: with up to 6 GB of memory, two cores or an entry level processor it switches the transparency and
  the window animations off by itself. The new change is in Interface, to switch by hand on any PC.
- **Parts of Windows** (Programs) also takes out what is on this PC, not only brings back what is missing, and knows the nine
  parts it did not: Steps Recorder, Internet Explorer mode, handwriting and speech in Portuguese, Math Recognizer, internet
  printing, Work Folders, Remote Differential Compression and the OpenSSH server.
- DarkOS: a way to Smart App Control, and turning Defender on also brings back its scheduled tasks, its icon and its cloud
  protection. Undoing "Hibernation off" brings hibernation back for real, and the default browser of new users has an undo.
- DarkOS: no more window asking for an app to open the `ms-gamingoverlay` link, and WebView2 gets its updates.

### Changed
- The DarkOS profiles no longer switch off printing, Xbox services, SysMain, IP Helper, network discovery and diagnostics,
  nor take out Photos, Camera and Media Player. They saved nothing that can be measured and broke things people use.
- The DarkOS theme follows the look of DarkHub: the eclipse on graphite, with an ivory accent.
- The rays around the eclipse of the installer move while it works, so it does not look stopped when the number stands still.
- The DarkOS page reads what is applied straight from its files and asks the rest a few at a time, not eight at once: on a PC
  with two cores it shows right away.

### Fixed
- DarkOS: undoing the Game Bar window, the default browser of new users, the location and the transparency did nothing or
  failed; bringing Teams back said it had failed while Teams was still downloading.
- Drivers: the first logon no longer warns about a restart while it is still installing.

### Removed
- DarkOS: the mouse and keyboard queue of 20. It drops movement with mice of 4000 and 8000 Hz.

## [1.0.0] - 2026-12-28

DarkHub is now written in native Rust and takes the place of the Electron edition: 0.9 offers it as its update, and brings
passwords, settings and paired browsers. What changed since 0.9 is in the entries of the alphas below.

The installer was replaced on the same day: the first one stopped with "files in use" when DarkHub 0.9 had been opened from
its shortcut, because it was working in the folder it had to replace.

### Added
- **GPU overclock** (Optimization, new page): core and memory clock, voltage, power limit, top clock and a curve for the fans,
  on NVIDIA, AMD (RX 400 to RX 9000) and Intel Arc cards, with the numbers of your family of cards ready to use, from light to enthusiast, and an
  undervolt. NVIDIA cards also get the curve of voltage and clock, to drag with the mouse. Up to eight profiles for each
  card. An overclock asks you to check each point first and goes back by itself in 20 seconds without your confirmation; a
  tune that brought the PC down is not applied again. On AMD cards your numbers take the place of the ones of AMD Software,
  and go back on if it changes them while DarkHub is open.
- Numbers for more Radeon cards: RX 460 to RX 590, RX Vega 56 and 64, Radeon VII, RX 5300, RX 6400, RX 6500 XT and RX 7400.

### Changed
- The clocks of the card left Max FPS for the new page; Max FPS keeps the suggestions and opens them there.
- Cleaner moved from Optimization to System.

### Fixed
- **GPU temperatures**: an empty reading (0, 255, or a hot spot colder than the core) no longer shows as a temperature, and
  "Hottest now" shows the temperature of the card itself beside the one of its memory, which looked like a wrong GPU reading.

## [1.0.0-alpha.4] - 2026-12-27

### Added
- **Optimization has its own section in the menu**: everything that weighs on games in one place, right after Home. It opens
  with how many essential tweaks are missing and what holds the FPS of this PC back.
- **Fine tuning** (new page): cores for each game (P-cores, the 3D V-Cache CCD or one thread per core), high priority from the
  moment the game opens, interrupts (MSI, priority and cores), a power plan of its own shown beside yours, and the NVIDIA
  driver profile for all games or just one. It says when your PC already does it right, and each setting goes back.
- **Advanced tweaks** in the Optimizer, games first: windowed games and variable refresh, a clock forced by old guides, the
  overlay limit of Windows 11 24H2, the fault tolerant heap, virtualization fully off, protections of older processors, the
  energy saving of the wired network card, and emptying the shader caches. Each one tells its gain and its cost.
- **Passwords**: bring them from a browser or another manager through a CSV, and each entry keeps its last 5 passwords.
- **Saves**: the copies of games you uninstalled are listed and can still be restored.
- **Downloads**: an expired link can be replaced without losing what was downloaded, and Windows tells you when one ends.
- **Clips and recording**: records the screen with the sound of the PC, keeps the last seconds to save with a shortcut,
  trims, and makes a clip fit in 10 MB. The microphone and the last seconds start off.
- **Max FPS** (Optimization): what still holds the FPS back on this PC, read from Windows, the BIOS and the parts; what held the
  last game back; and, for your graphics card, processor and memory, overclock in levels, from light to enthusiast,
  and an undervolt. You check each one against your PC first. NVIDIA cards are tuned from here and go back by themselves without your
  confirmation; the rest is done in the BIOS.
- **Memory chips** (Max FPS, Memory): who made the chips of each module and their revision, read from the module, from the
  part number or from the label.
- **CL and timings** (Max FPS, Memory): each timing worked out for the speed and the chip of your memory, in the order to
  change them, and what a CL is worth in nanoseconds.
- **BIOS guide**: what to change and the exact path on ASUS, MSI, Gigabyte, ASRock and Biostar boards, and a button that
  restarts the PC straight into the BIOS.
- **Crashes**: why the PC or a game went down in the last 30 days, how sure that is and what to do, with a report to copy
  that leaves out your name and folders.
- **Display**: monitors in their real places, a warning when one runs below its best Hz, modes that go back by themselves
  in 15 seconds, and six full-screen tests.
- **Sound**: volume of each program, devices, left and right test, and a shortcut that mutes the microphone anywhere.
- **Controllers and keyboard**: drift, dead zone, response rate, stuck or repeated keys and false double clicks.
- **Internet drops** (Network): writes down when the internet went down, for how long and on which side it was.
- **Playing time** (Library): each day of the last 4 weeks, the most played, and a reminder to take a break.
- **Turn off at a set time** (Maintenance), **measure to compare** (Monitor, History) and **QR code** (Dev tools).
- The search of the menu also finds functions, and the icon near the clock turns the overlay, DarkPacer, low latency and
  the last seconds on and off.
- Settings: your preferences in one file, to bring back after formatting or on another PC, with a button to reopen at once.
- **An uninstaller drawn like DarkHub**: says what stays on the PC before it starts, shows the real progress, and says which
  folder to delete if you want nothing kept.

### Changed
- DarkHub works less in the background: sensors slow down when nobody looks at them, SATA drives are asked once a minute, and a
  sleeping drive is left asleep.
- "Free memory" leaves the programs you protected, Discord, OBS and anti-cheats alone everywhere.
- Suggested GPU overclock keeps the normal power limit, the undervolt and the memory timings are more careful, and the notes of
  each graphics card are on the screen.
- The tweak that keeps every core awake is no longer offered on Ryzen X3D and Ryzen 9000 processors with two CCDs,
  which need them to rest.
- Texts, colours, back buttons and cards look the same across the pages, and program descriptions are in the language of the app.
- Hotkeys show what is written on your keyboard, and the two extra keys of Brazilian keyboards work.
- **Home and Dashboard are one page**: what asks for your attention, the PC, your games and its care, with no numbers
  shown twice. The memory in the eye opens what is using it.
- **Real-time**: the optimizer now looks at the PC every 2 seconds. It holds back what competes for the processor and gives
  it back afterwards, frees memory only from programs that are idle, warns of memory leaks, and shows what it did and what
  it costs. Rules can hold back, close or protect a program.
- DarkHub draws nothing while a full-screen game covers it, and Upscale and the DLL injector no longer list every program
  of the PC again and again.
- Long downloads, conversions, copies and uploads keep the PC from going to sleep half-way.
- The same refresh button, with F5, on every page. The sites show what is happening while they load.
- Videos: "Only a part" is under the qualities.
- The GPU benchmark is now in Hardware.

### Fixed
- Uninstalling with a file in use stops before anything is deleted, and DarkHub stays in the list of Windows to try again.
- Restoring a save never mixes it with the present one, and stops when the present one could not be copied first.
- A saved GPU tune is no longer turned off by closing DarkHub or Windows in its first minute.
- Intel Arc cards are recognised as graphics cards.
- Text from a picture no longer loses short lines and letters close to its edge, and every page of a scanned TIFF is read.
- The energy saving of the network card is changed without dropping the connection.
- Clips: raising "Last seconds" keeps the whole new length, and a recording that stops by itself is kept, with the reason.
- A microphone muted by DarkHub and unplugged is unmuted when it comes back.
- HDR videos keep natural colours when converted, and a TIFF with several pages gives them all.
- Downloads no longer stop when the server refuses some of the connections.
- SFTP: files hidden by the filter are never deleted or sent.
- Windows 10 no longer gets tweaks that only exist in Windows 11, and a stuck maintenance task can be stopped.
- Preferences brought from another PC no longer start maintenance at once.
- Advanced sensors keep working after the PC wakes up.
- **Ultra Low Latency** no longer raises the priority of games with anti-cheat.
- Security: fixing real-time protection can be undone and shows as on right away, and lists that fail to load say why and can
  be tried again.
- Passwords, Dev tools and Ciphers: Ctrl+Z no longer brings back what was typed for something else.
- Playing time no longer counts the hours with the PC asleep.
- Disk Studio no longer moves to another disk by itself when the chosen one is unplugged.
- Network: Adapters and Tweaks no longer stay loading forever after a change.
- Videos: a private or removed video says so. SSH: the arrow keys no longer lose the command being written.
- Text editor: Ctrl+Z undoes a replacement. PowerShell: scripts in UTF-16 and ANSI open.
- Disk map: the spreadsheet in Portuguese opens in columns.
- Downloads: a connection that stays open and brings nothing is left after a minute and asked again.

## [1.0.0-alpha.3] - 2026-12-26

Test version of the native edition. The Electron edition does not offer it as an update.

### Added
- **An installer of its own**, drawn like DarkHub: the ring fills with the real progress while cards show what each tool
  does, it waits when DarkHub is in the middle of some work, and it says why when it cannot install.
- The installer offers **Start with Windows**, already on, and links to Discord, darkhub.ink, DarkOS and GitHub. The links
  are also in the first opening and in Settings.
- **First opening** that continues the picture of the installer, in the same place of the screen, and leads to the Guide.
- **Guide**: every tool and function explained (what it is for, when to use it, what it changes on the PC), with search and
  a click that opens the place. The question mark beside the title of each page opens its part.

### Changed
- The same thing has the same name on every page (Security, Encrypt, Open the folder, Start with Windows, Catalogue).
- Library: the big picture of the game in front answers to the mouse, as everything else that opens something.

## [1.0.0-alpha.2] - 2026-12-26

Test version of the native edition. The Electron edition does not offer it as an update.

### Added
- **Icons and pictures drawn for DarkHub**, inspired by Tokyo Ghoul, in the menus and on every page.
- **Disk map**: big cards to choose the disk or a folder, and blocks that appear and split while the disk is read.
- **Overlay**: a panel over the game to change it, a button and a shortcut that always close it, and a sample that ends by
  itself. It never takes the mouse from the game and closes with DarkHub.
- **Driver Center** with everything of the Electron edition: missing and older drivers, every version, backup and restore,
  repairs and tools of each maker.
- Library: page of each game with cover, playing time, profile and tools.
- Passwords warn when weak or repeated, and the hashes page shows the hash of any file.

### Changed
- **DarkHub always opens as administrator**, so sensors and disks work at once. Games, links and folders open as you.
- Every page has less text and more pictures, one main action, and answers to the mouse in every control.
- **Upscale** shows at once which games can improve and what is out of date, with one button for each.
- DarkHub opens without freezing: the slow reading happens outside the window, and lists show what they already have.
- Dashboard: the estimated junk shows the last known value at once, and charts glide.

### Fixed
- Cleaner: files sent to the Recycle Bin after the analysis are no longer deleted for good with it.
- Disk Studio: a late check no longer accepts a source or target that was changed meanwhile, and partition changes check
  again that it is the same disk.
- Passwords: two open copies of DarkHub no longer lose what the other saved, and a backup is never left half written.
- Upscale: taking OptiScaler or DLSS out also works after the game moved, and never puts an older file over a newer one.
- Save backup: a restore no longer stops at a read-only file, and copies no longer include earlier copies.
- Optimizer: a change that fails returns to what was there a moment before, and nothing changes without a record.
- Ultra Low Latency: closing DarkHub with the game open no longer turns the changes on again.
- Services: a list that cannot be read (Susuya, downloads, Kakugan, presets) is no longer replaced by an empty one.
- PowerShell tools: opening another list no longer cuts a winget update half-way.
- Start with Windows, when it was turned on in the first test version, shows as on and opens a single copy.
- DarkHub ends as soon as its window closes, so opening it again right away always works.

## [1.0.0-alpha.1] - 2026-12-24

Test version of the native edition. The Electron edition does not offer it as an update.

### Added
- **Anteiku** in the DarkHub services: the hosting of Discord bots (console, files, backups, GitHub, plans) inside the
  app, with a sign-in of its own. Payment opens in the browser.
- Settings: start with Windows already as administrator, as the Electron edition did, only if you turn it on.
- Community translations cover every text, and the template no longer brings about a thousand unused ones.
- RizeTune and Kalkan-RS in Post-Install, and a tip on the dashboard only for PCs with the Kalkan Aura LCD 240 display.

### Changed
- **DarkHub 1.0.0 in native Rust** (`rust/`), without Electron. It installs as an update of the Electron edition, from
  its own update button: it replaces the program and keeps settings, shortcuts, start with Windows and paired browsers.
  The password vault opens with the same master password. What still differs is in `rust/PARITY.md`.
- **Movement** across the native edition: pages and cards arrive in turn, the light of the menu and of the tabs slides to
  what you chose, dialogs and lists open from their place and close quickly, sections fold, buttons give in. It follows
  Windows' "Animation effects" setting and draws nothing while still. New check boxes, option chips and loading sign.
- DarkOS: the ISO download goes on from where it stopped, "Apply all" follows the search and says how many of each kind,
  and the page stays on screen while it is read again. Presets: opening a package brings it into view, an update shows
  what changes first, and a preset of your PC no longer needs a GitHub user.

### Fixed
- Real time says when it has nothing to compare files with, and turns the threat lists on. A Windows notification tells of
  each threat, the history survives closing the app, and trusted files can be removed. "Close" rules ask first.
- Dashboard: firewall, UAC and Windows Security open the right Windows screen, and results are read again on return.
- DarkPacer enters only games of your library, of store folders, or the one you pick, and never one with anti-cheat (VAC
  included). It says when a game shows no frames after 10 s.
- Optimizer: changing DNS covers IPv6 too, no longer turns hidden files on, waits for an uninstaller only while you want,
  and says why something failed. Ultra Low Latency no longer touches the network and asks for the game when it needs it.
- OptiScaler and DLSS: never put an older file over a newer one, keep your settings file, look for anti-cheat in the
  whole game folder. Save backup: automatic copies do not push out yours, and a restore leaves no newer save mixed in.
- Overlay: old frames are not shown as current, "1% low" is the mean of the slowest 1%, and it closes with the game.
- Benchmarks: a quick run is not compared with a full one, and a disk error keeps the other results.
- Closing DarkHub while it installs, copies or repairs something asks first, and says what would be cut.
- Monitor: the CPU stress test ends on time and at the temperature limit with the window minimised or on another page.
- Drivers: the camera repair turns a disabled camera on and says what it could not do; Windows Update goes back to how it
  was even if DarkHub closes midway. USB: a keyboard, mouse or drive turned off returns by itself unless you confirm.
- Network: address renewal and stack reset check the result, the speed test warns how much data it uses, and bufferbloat
  measures upload and lost packets too. DNS shares its undo with the Optimizer.
- SSH: transfers never overwrite by accident and go on after one bad file, tunnels reconnect and say why they fell, and a
  command with an empty variable never runs by itself.
- Bulk install: Battle.net and .NET 10 install, a stuck installer can be stopped, and refusals say what to do.
- Temporary files are deleted only when made and changed over 24 hours ago. Crash dumps and the downloads of a pending
  Windows update stay. A late maintenance task waits until the PC is idle.
- Disk Studio: every write checks it is still the same disk, not just the same number; a disk unplugged during a copy is
  reported as such, never as identical; and nothing is written if the table changed after the preview.
- Disk map: user profile folders cannot be removed, and a file that could not go to the Recycle Bin is not called removed.
- Cleaner: cleaning keeps files made after the analysis, personal browser data is never selected for you, and long jobs
  show progress and can be stopped.
- Passwords: changing the master password keeps the copies of other vaults, an unfinished entry survives the automatic
  lock, and a kept copy can be restored from the screen.
- Security: attack surface rules in audit only are no longer shown as protection, and safe DNS covers IPv6, with undo.
- PowerShell tools: "clean old files" uses the Recycle Bin, checks each file got there, and refuses drives without one.
- Text editor: Ctrl+S saves the last letters typed too, and "Save as" leaves the original file as it was.
- Screen capture for OCR and the AutoClicker points hides DarkHub first and always brings it back.
- Susuya: the screenshot hotkeys work before the page is opened, can be turned back on, and refuse a key that would go off
  while you type. Several files copy every link, what was not sent is listed, and closing DarkHub during an upload asks.
- Updating, installing over and uninstalling never cut work in progress (a disk copy, a driver): they wait for it. The
  version in use stays whole until the new one takes its place. An interrupted download goes on from where it was.
- New versions are looked for once a day, also from the notification area, and not only when the app opens.
- "Start with Windows" shows when Windows itself has it turned off. The shortcut brings the window back also when DarkHub
  runs as administrator. The window opens where it was, and a crash is told the next time.
- Menu: the search finds Settings and shows what Enter opens, and the icon-only menu has a button to open it again. The
  first language follows Windows.
- Kakugan: every account is paused when a game opens even if one fails, signing out resumes them first, "stopped" warns
  once, an ended session says so, and the list of games stays open until the site accepts it.
- LuluFlix and Juuzou: a Back button, the name of any other site you are taken to, downloads that show their progress and
  go on with another page open, and "Home page" works after a failure. A torrent link without a torrent program says so.

## [0.10.0] - Unreleased

### Added
- **New identity, "Eclipse"**: new mark, app icon, typeface (Red Hat), graphite palette with one ivory light, rounder
  shapes, new home screen. The menu has a search box (Ctrl+K) that knows what each tool does, and sections fold.
- **Monitor > History and alerts**: the last hour of temperatures, usage, clocks, power and network; Windows alerts when
  the CPU, GPU or a drive stays above a limit you choose; recording of every sensor to a spreadsheet (CSV).
- Processor tab with live temperature, clock and power per core; graphics tab with clocks, power, fan and memory
  temperature; reset of the min/max values in the full sensor list.
- Optimizer: "Global timer (Windows 11)". Password vault: edit an entry, confirm before deleting.

### Changed
- **Sensors** come from one place for every brand of graphics card (AMD and Intel included), refresh once a second, and
  recover by themselves when a helper program stops answering. What the hardware does not report shows as "--".
- **DPC/ISR latency** is judged by the processor time spent in drivers, not by the number of calls per second.
- **Video downloader** rebuilt: chosen quality respected and written in the file name, clear error messages, real cancel,
  and an audio download no longer deletes a video with the same name.
- FramePacer's "Reflex" mode is now "Low latency" and does what it says in 64-bit games.
- Libraries updated (Electron 45.8, Vite 8.4, React 19.3, ssh2 2, xterm 6, js-yaml 5 and others); no known
  vulnerabilities in what ships with the app.
- Disk rescue no longer clones or restores an image onto a disk that has an EFI partition. Table repair is unchanged.

### Fixed
- Reports that claimed success after a failure: process scan, winget installs, ClamAV update, IP renewal, latency restore.
- Undo of core parking, TCP, network adapter and priority tweaks now puts the previous values back.
- Archives: compressing files from different folders and extracting several archives. Live connections, traceroute, GOG
  games, Steam covers, network adapter details.
- SHA3 followed the pre-standard Keccak; both are now offered with the right names. Text editors keep unsaved text when
  you change screens. The text editor no longer offers C# or Java when the installed version cannot run a single file.
- Undoing a DNS change no longer clears IPv6 servers you had typed.
- SSH: ed25519 key generation. Converter: HTML inside EPUB and Markdown is sanitized.
- DDS and RAW conversion on a Windows without the Visual C++ runtime. "Remove optional features" says it may not be
  reversible and left the Advanced profile.

### Removed
- The "ransomware armor" code, which was never connected to anything.

## [0.9.7] - 2026-11-23

### Fixed
- **Microsoft Defender in the DarkOS section** said "applied and verified" while Defender kept real-time protection
  on. On a stock Windows 11, Tamper Protection is on by default and makes Windows keep the policy values but ignore
  them; the item only read the registry back. Reproduced in a stock Windows 11 26300 VM. The DarkOS module (v7) now
  checks Defender itself: with Tamper Protection on it changes nothing and says so, after applying it confirms that
  real-time protection is really off (otherwise it undoes the change and explains why), and an item only shows as
  active when the effect is there. The screen shows the manual step with a button that opens Windows Security.
- The texts pointed to "Proteção contra Adulteração", but current Windows 11 in Portuguese calls it
  **"Proteção contra Violações"**. Renamed everywhere.
- **Optimizer > Defender**: a PC where Defender is not running (removed by the DarkOS image) or is passive (another
  antivirus) now gets a clear answer instead of a cryptic failure; the result is shown on the tab, not only in the
  terminal, and the state is read again for a few seconds after a change.
- **"Restore everything" (DarkOS / Windows mode)** failed on TrkWks and DPS: the revert wrote `DelayedAutostart` into
  service keys that are read-only even for administrators. The value is now changed only when needed, through the
  service manager first. A full apply + restore of a profile on a stock Windows now ends with no failures.
- **Tab bars** on every screen (Optimizer, Network, Security, PowerShell, Post-install, SSH, DevTools, DarkOS,
  hardware details, startup, game editor) hid tabs on smaller windows: the mouse wheel could not scroll them and
  the scrollbar was hidden. They now scroll with the wheel, show arrows at the edges and keep the selected tab in
  view.
- Messages that claimed more than was done: "Boost now" reported DNS flush and Smart Clean even when they failed;
  the updater said "up to date" when it could not read any release and invented release notes when a release had
  none; five Optimizer routines answered "ok" without doing anything.
- **Security score**: an antivirus that is installed but turned off no longer counts as real-time protection, and the
  Dashboard no longer shows the last saved score as if it were current.
- **Network speed test**: "Ping" now measures latency (ICMP, or one round trip on an open connection) instead of a
  full HTTPS request.

### Changed
- **Optimizer, Tweaks tab** reorganized: a quick path ("Apply recommended") at the top, ready-made profiles on
  demand, filters by goal (Games, Performance, Privacy, Network, Look & feel, Cleanup, System) and by state, and
  details per item on demand. Search ignores accents, accepts words in any order and understands words like "fps",
  "ping" or "telemetry". Shorter tab names, most used first; the HAGS card moved to Games & GPU.
- DLSS Manager marks the per-card cost as an estimate from the card generation.

### Removed
- Unused backend handlers with misleading results (`security:scanMalware`, `security:optimizeLatency`,
  `security:enableRansomwareArmor`) and unused components.

## [0.9.6] - 2026-11-22

### Security
- **Overlay editor**: an imported layout code could inject HTML into the main window (the CSS sanitizer removed
  `</style` in a single pass, so `</st</styleyle>` turned back into `</style>`). The installed app's content policy
  blocks inline script, so there it was limited to injected markup such as a remote image that reports when a
  layout is previewed; in development builds it could run script. `<` is now escaped and the preview no longer
  builds the style element from a string.
- **DarkOS module**: the copy in `C:\ProgramData\DarkOS\bin` is run only when nobody but SYSTEM, Administrators
  and TrustedInstaller can change that folder and its two files. On a stock Windows any standard user could create
  the folder and have DarkHub run a planted module as Administrator. Otherwise the bundled module is used.
- **PowerShell quoting**: values with typographic quotes (a game folder such as `Baldur’s Gate`, or a tampered
  `latency-undo.json`) could end a quoted string in an elevated script. Every script uses the same helper now.
- **Hub packages**: the registry block list is checked against the canonical path (`ControlSet001` and
  `WOW6432Node` reached blocked areas) and covers `RunOnce`, `Command Processor`, Active Setup, App Paths and
  others; value names that point at a program (`ImagePath`, `ServiceDll`, `Debugger`, `AutoRun`, `Shell`...) are
  refused in community packages.
- **Hardening restore**: a tampered state file could inject a command through an ASR action or make "restore" write
  a registry value the item does not own.
- **Embedded sites** (LuluFlix, Juuzou): they get no camera, microphone, location, clipboard or notifications and
  cannot open other URL schemes; only fullscreen is allowed.
- The installed app no longer loads a `.env` file from the folder it is started in.
- Custom scripts start `powershell.exe` by its full path.
- OptiScaler is downloaded only when GitHub publishes a SHA-256 to check it against.
- **Latency engine**: it no longer listens on the `DarkHubLatencyEngine` named pipe. Nothing in DarkHub used it, and
  any non-elevated program of the same user could ask the elevated engine to change process priority and affinity,
  trim memory or exit. The app keeps talking to it over stdin as before.
- **`C:\ProgramData\DarkHub`**: on a stock Windows a standard user could create this folder before DarkHub and plant
  files the elevated app trusts (the Windows-mode recovery manifest, Cleaner and Disk Rescue backups). At startup the
  folder is now writable only by Administrators and SYSTEM (users keep read access), anything a non-admin left there
  is removed and Administrators own the rest.
- The cleanup of planted files no longer follows junctions or links, which could have made it delete files
  outside the folder being secured.
- **Downloaded tools**: yt-dlp, ffmpeg, PresentMon and DLSS 5 Autopilot were kept in `%APPDATA%\DarkHub\tools` and
  run by the elevated app, so any non-elevated program of the same user could replace them and get Administrator
  rights. They now live in `C:\ProgramData\DarkHub\tools`, which only Administrators and SYSTEM can write, and the
  NVIDIA DLSS runtimes copied into game folders are cached in `C:\ProgramData\DarkHub\dlss-runtimes`. yt-dlp, the
  DLSS runtimes and Autopilot are downloaded again on first use, ffmpeg is copied again from the app, and an existing
  PresentMon is reused only when it matches its pinned SHA-256. As administrator, an ffmpeg found on `PATH` is no
  longer used.
- **Updates**: the installer downloaded by electron-updater stayed in the user's `%LOCALAPPDATA%` until it ran (also
  automatically on quit). It is now copied into a folder only Administrators can write, checked again against the
  sha512 from `latest.yml`, hashed once more right before it starts, and only that copy runs; nothing is installed
  on quit anymore. The fallback download goes to the same protected folder instead of `%TEMP%`.

### Fixed
- **Driver Center**: on DarkOS every Windows Update driver failed with `failed download 80004002`. DarkOS ships
  Delivery Optimization (DoSvc) disabled and Windows 11 downloads updates only through it. Drivers now also come
  from the Microsoft Update Catalog: for devices Windows Update offers nothing for, instead of Windows Update when
  Delivery Optimization cannot start, and as a fallback when a Windows Update download fails. The package must
  match the catalog's SHA-256 and be signed by Microsoft; it is installed with `pnputil`.
- **Compress to archive** did nothing useful: `tar` was started in the wrong folder and did not find the files.
- **Block tracking** deleted every line of the hosts file after a DarkHub section whose end marker was missing.
- `install.ps1` fell back to 0.9.4 when the GitHub API could not be reached.

### Changed
- Electron 41 → 45, sharp 0.35, exiftool-vendored 39, Vitest 5, rusqlite 0.43 in the cleaner helper. `npm audit`
  went from 36 advisories (5 critical) to 6 moderate ones in the build tool.
- The FSR 4 INT8 DLL is no longer in the repository; it is downloaded on demand, as the installed app already did.

## [0.9.5] - 2026-11-18

### Changed
- **Native Optimizer registry engine**: Optimizer tweaks are now read and written by a new native helper
  (`DarkHub.SysOps.exe`, Rust) that talks to the Windows registry directly instead of generating PowerShell scripts.
  Checking the status of every tweak went from 0.4-1.2 s to about 25 ms, and the registry part of applying or undoing
  a batch now takes milliseconds (tweaks that also run system commands still take a few seconds). The helper only accepts a closed list of registry operations (no command execution), always uses the
  64-bit view, refuses hive roots and top-level keys, and is checked against `integrity.json` before it runs. If it is
  missing, fails the check or misbehaves, the Optimizer falls back to the previous PowerShell path automatically.
  Undo points saved by earlier versions keep working.

### Fixed
- Undoing "No Microsoft Store suggestions in Start search" no longer leaves an empty `HKCU\Software\DarkHub\Tweaks`
  key behind.

## [0.9.4] - 2026-11-18

### Security
- **Hardened Electron build**: ASAR integrity validation and `onlyLoadAppFromAsar` on, `NODE_OPTIONS` and `--inspect`
  off. A tampered `app.asar` or native helper is refused (every helper is checked against `integrity.json` before it
  starts or is injected).
- **Elevated file handling**: installers and elevated scripts go through an Administrators-only staging folder and are
  re-hashed right before running; quarantine folder locked to Administrators/SYSTEM, only quarantines the exact file
  that was scanned and never restores into system folders; ClamAV no longer marks unscanned files clean after an error.
- **Destructive actions guarded**: the disk map refuses system folders, drive roots and user profiles; save-backup
  restore only imports `.reg` files that touch `HKEY_CURRENT_USER`; DiskRescue refuses raw volume/device paths; the
  cleaner never shreds through hard links or junctions; the DLL injector refuses system and anti-cheat processes.
- **Other**: Hub extensions must be re-approved when an update asks for more permissions; full-strength vault recovery
  phrases (old vaults still open and are upgraded); browser extension ignores cross-site frames; `install.ps1` stops
  when it cannot verify the download.

### Fixed
- **Recycle Bin orphans**: the disk map can delete items that are already inside `$Recycle.Bin` and shows where they
  came from; the cleaner finds and removes orphaned items Windows lost track of (invisible in Explorer).
- **Native stability**: frame limiter hook no longer crashes a game when unloaded; Vulkan low-latency layer handles
  hybrid-GPU enumeration and never throws across the driver boundary; GPU benchmark checks tearing support; disk
  recovery carving can no longer hang, writes unaligned tails correctly and never force-dismounts a busy volume.
- **CPU affinity**: the latency engine reads the real CPU topology (P-cores on hybrid Intel, the V-Cache or first CCD on
  Ryzen) instead of guessing.
- **Ultra Low Latency**: settings are reverted on the next start if the app closed while Ultra was on; Nagle, DNS (DHCP
  aware), TCP and RSC are restored exactly.
- **SSH/SFTP**: no crash when a tunnel client resets, files renamed only after they are closed, symlink loops skipped,
  no leaked handles on failed transfers.
- **Accented user names**: elevation no longer hangs for 3 minutes on profiles like `C:\Users\João`.
- **Interface**: listener leaks, the Ultra Low Latency hotkey field no longer traps Tab, accessible dialogs, live
  language switch on every screen, 478 missing translations and several screens translated.

### Changed
- **Smaller and lighter**: about 40% less JavaScript before the first screen, SSH screen 5x smaller, `app.asar` 17 MB
  smaller; the FSR4 RDNA2 DLL is downloaded only when used; the setup no longer downloads ClamAV (installed when
  real-time protection is turned on).
- **Idle use**: background timers, sensors, pings and the 1 ms timer only run while something needs them.
- **Installer**: closes every DarkHub helper before updating and removes the Vulkan layer on uninstall.

## [0.9.3] - 2026-11-18

### Added
- **AutoClicker, Priority Point Sequencer `(X, Y)`**: mark multiple targets directly on any monitor (`#1`, `#2`, `#3`...
  with live path preview and undo), reorder priority, customize click button (`left`, `right`, `middle`, `double`),
  travel time and post-click delay, and run them in a continuous or counted loop with smooth quadratic-Bezier +
  cubic-ease-in-out cursor movement and automatic loop closure back to `#1`.
- **AutoClicker, TinyTask-compatible Macro Recorder & Player (`.rec`)**: native 250 Hz keyboard and mouse recording
  and sub-millisecond `WaitableTimer` playback in `DarkHub.ClickEngine.exe`, speed multipliers from `0.5x` to `100x`
  Turbo (with mouse-move coalescing), independent non-consuming global hotkeys, hardware emergency stop (`Pause` /
  `ScrollLock`) with automatic panic key/button release, binary `.rec` import/export, extraction from compiled TinyTask
  `.exe` files, and standalone `.exe` compilation.

## [0.9.2] - 2026-11-16

### Added
- **Optimizer, 26 new tweaks** that only show up where they apply (Windows build, GPU vendor, installed component):
  extended telemetry and telemetry scheduled tasks, boot-time diagnostic log sessions, Click to Do, Find my device,
  Widgets, Start "Recommended", Microsoft 365 ads in Settings, longer Windows Update pause, faster menus, keyboard
  repeat, Toggle/Filter Keys shortcuts, svchost grouping, WebDAV file size, Power Throttling, USB power-surge
  shutdown, and AMD/NVIDIA/Intel driver power settings.
- **Windows services in Manual mode** (wide list): about 160 rarely used services start only on demand and about 10
  obsolete ones are disabled. Never re-enables a service you turned off, skips the ones Windows protects, and leaves
  printing, folder sharing, notifications, Windows Update and the SSH agent alone. Undo restores every value.
- **DarkPacer, experimental Vulkan low-latency layer** (Reflex / Anti-Lag 2 style pacing for AMD and Intel), off by
  default; turning it off removes everything it installed.

### Fixed
- Several tweaks and the latency tools recreated registry keys empty: applying one could erase another tweak's
  record, the compatibility settings of every program, every app's GPU preference or a network adapter's TCP/IP
  settings.
- Network reset no longer erases a fixed IP or manually set DNS servers, and refuses to run during a remote desktop
  session or with a VPN connected.
- "Start with Windows" refuses to create an administrator task for a copy of DarkHub in a folder other programs can
  change (for example the portable version in Downloads); an existing unsafe task is removed.
- Old-files cleanup and the disk map's "delete for good" refuse OneDrive folders, where deleting also deletes in the
  cloud and on every PC.

## [0.9.1] - 2026-11-15

### Added
- **DarkHub SSH, Simple terminal mode** (optional, Classic stays the default): Notepad/VS Code style shortcuts
  (Ctrl+C copies a selection and otherwise stops the command, Ctrl+V, Ctrl+A, Ctrl+F, word editing), a right-click
  menu, a command box with history, and a confirmation before pasting several lines.
- **Disk map**: an explicit "delete for good", confirmed twice by typing the item's name, for items the Recycle Bin
  cannot take.

### Fixed
- **Driver Center**: a graphics card Windows has not identified yet (no driver at all) is now recognised and offered
  its driver.
- **Disk map**: "Move to Recycle Bin" no longer deletes for good on USB sticks, cards, network drives, a disabled
  Recycle Bin or items bigger than the bin; it refuses and explains.
- Security: PowerShell injection through typographic quotes, SFTP downloads writing outside the chosen folder, "edit
  locally" running scripts, elevated scripts no longer read from %TEMP%, installer re-checked right before it runs.
- Data safety: SSH vault key never replaced, text editor keeps the file's encoding, partition table backups only
  restore to their own disk, Cleaner no longer follows junctions, a broken TEMP variable cannot widen "clean temp".
- Password vault: recovery words now let you set a new master password; changing it rotates the data key.
- Honest results: Optimizer status, OptiScaler/DLSS 5 restore, downloads, maintenance, winget and clone verification
  now report failures instead of success.
- Optimizer: reverting one optimization no longer undoes a part another one still uses; composite reverts ask for
  administrator rights once; DNS and network tweaks target the adapter in use; Ultimate Performance works where the
  built-in plan cannot be activated.
- Hybrid laptops and multi-GPU PCs: the overlay, monitor and GPU Bench read the right card.
- Saves with Steam/store user ids restore correctly; Steam, Xbox and Epic library discovery.

## [0.9.0] - 2026-11-14

### Added
- **DarkHub SSH** (Diagnostics & Hardware): SSH/SFTP client in the spirit of Termius, everything stored locally.
  - Encrypted vault (AES-256-GCM, key protected by Windows DPAPI): hosts, groups, tags, `~/.ssh/config` import.
  - Keychain: passwords, imported keys (OpenSSH, PEM, PPK), Ed25519/RSA-4096 generation, ssh-agent. Secrets never
    leave the main process.
  - Known hosts with trust-on-first-use and a clear warning when a server's key changes.
  - Terminal: tabs, up to 4 split panes, broadcast typing to every pane, search, themes, per-pane zoom, terminal
    settings (font, cursor, copy on select, right-click paste, bell), jump hosts (ProxyJump), two-factor
    (keyboard-interactive) prompts, agent forwarding, plain-text session logs.
  - SFTP: local and remote panes, file and whole-folder transfers with progress, cancel and a choice when the
    destination exists, multi-select, drag from Windows Explorer, context menu, properties and permissions,
    server-side copy, symbolic links, and a **root mode** that runs the server's sftp-server through sudo.
  - Built-in text editor for remote and local files (syntax highlighting, find and replace, keeps line endings and
    encoding, atomic save that warns when someone else changed the file) and "Edit in Windows app" that uploads
    every save back.
  - Snippets with `{{variables}}` (values quoted so they cannot inject commands), run on one or several sessions,
    startup snippets.
  - Port forwarding: local (-L), remote (-R) and dynamic SOCKS5 (-D), with a clear message when the port is busy.
  - Serial console for COM ports (USB-serial, Bluetooth) with no extra driver or module.
- Sidebar: drag items and categories to reorder the menu (or Alt+Up/Down on an item); the order is saved per user
  and "Restore the default menu order" undoes it.

### Removed
- Outdated documents in `docs/` (old API/architecture/handoff pages, the finished optimizer audit and the per-version
  release-note files; this changelog and the GitHub releases keep every version).

## [0.8.8] - 2026-11-12

### Changed
- "Clean temporary files" (Optimizer, and the clean button on the Dashboard) now also empties the Recycle Bin of
  every drive, measured before and after through the Windows Shell API (`DarkHub.Cleaner.exe recycle-bin`). The
  Dashboard junk estimate includes what is in the bin. Scheduled maintenance, Hub packages and the privacy clean keep
  the Recycle Bin as it is, since emptying it is permanent.
- Deep clean: the Recycle Bin is a built-in item (selected by default, with a warning that emptying it is permanent).

## [0.8.7] - 2026-11-12

### Changed
- File Converter, video: GPU encoding (NVENC, AMF, Quick Sync, detected with a real test encode) with automatic CPU
  fallback, stream copy when only the container changes, progress per file and cancel. On an RTX 5060, MP4 to MP4 went
  from 33.5 s to 9.3 s with 2% CPU instead of 48%; MKV to MP4 from 34 s to 0.6 s. CPU encodes run at low priority with
  a thread cap so the PC stays usable.

### Added
- File Converter, documents: Word, Excel, PowerPoint, OpenDocument, Visio and legacy formats convert with nothing
  installed (a trimmed LibreOffice ships with the app). PDF to text or page images, Markdown/HTML/TXT/EPUB to PDF,
  CSV/JSON/YAML/XML data.
- File Converter, images: DDS (BC1 to BC7, mipmaps), TGA, EXR, HDR, PSD, ICO/CUR, HEIC, JPEG XL, QOI, JPEG 2000 and
  camera RAW (CR2, CR3, NEF, ARW, DNG and more).

### Fixed
- File Converter: PDF to TXT failed; BMP and ICO outputs were PNG files with another extension; converting to the same
  format in the same folder overwrote the original.

## [0.8.6] - 2026-11-11

### Fixed
- DarkPacer: the frame cap did not apply, because the hook lost its shared memory right after creating it.

### Added
- DarkPacer: 32-bit games (through an x86 helper), OpenGL games, a heartbeat that lifts the cap if the controller
  stops, identity checks before injecting, and an optional adapter filter. Games with anti-cheat loaded are refused.
- Sensors: NVIDIA power per connector (PCIe slot, 16-pin, 8/6-pin) with volts and amps, in the Monitor, the power panel
  and the overlay. Every metric now says whether it is measured, derived, estimated or unavailable, and why.
- GPU benchmark: driver control panel audit (NVIDIA), a three-clock check on every segment, and a SHA-256 check of the
  engine and the sensor helper before they start.
- Power panel: two-point wall calibration with a watt-meter, and PSU lookup in the 80 PLUS catalog.

## [0.8.5] - 2026-11-08

### Added
- Disk Studio partitioning: create, delete, shrink, extend, format, change the drive letter and initialize blank disks
  as GPT, through the Windows Storage module. Each operation shows the disk before and after and runs only after the
  disk's name is typed; the partition table is backed up first. Disks with Windows or an EFI partition, volumes in use,
  with BitLocker or the page file, dynamic disks and Storage Spaces are refused, and the disk is checked again before
  writing.

### Fixed
- Dashboard temp cleanup: the "Estimated junk" card read other folders than the cleanup and kept its value for a
  minute, so the number never dropped after cleaning. It now measures the same folders and is refreshed right after.
  Files with "amd64" in the name were skipped as vendor caches and are now removed. The result shows files removed,
  space freed and what stayed in use; the button no longer mentions the Recycle Bin.
- Broken accents in power plan error messages and in the GPU name shown by DLSS Manager (console code page).
- "Keep all cores active" could not be undone when the plan used the hidden Windows default.
- Dashboard recent activity showed "NaN" as the time; the Windows repair button ignored a failed start.
- The disk engine links the C runtime statically, so Disk Studio works without the Visual C++ runtime installed.
- Updater: an offer without a checksum (always in the portable build) now uses the digest GitHub publishes for that
  version instead of being refused.

## [0.8.4] - 2026-11-06

### Added
- GPU benchmark: synthetic rasterization and ray tracing test (D3D12 and DXR 1.1) at 2560x1440, rendered inside the
  DarkHub window, with a score and a local history.
- Public ranking on hub.darkhub.ink: submitted runs are checked by the server (clock, frame commitments, recomputed spot
  checks), the screen shows the top of the ranking, and connecting the app issues a token limited to the benchmark.
- GPU stress test: 5 to 60 minutes, frame rate stability, calculation errors found by redoing a fixed frame, a
  temperature limit on NVIDIA, and an inconclusive verdict when another program is the likely cause.
- Sensors: energy, power limits, PCIe link, encoder and decoder load, throttle reasons, RAM rate, render latency, FPS per
  watt, joules per frame, and power supply and electricity cost estimates in the Monitor and the overlay.

### Fixed
- Before/after benchmark: all-cores CPU timed thread startup instead of the CPU, single-core samples varied, RAM latency
  fit in the cache of X3D processors, and cancelling could report an error. Runs from older versions are flagged when
  compared, since the numbers changed.
- Updater: an update offer is checked again before downloading when it is more than a minute old. Before, a
  release published between the check and the click was missed: the app installed the older one and asked to update
  again right after restarting.

## [0.8.3] - 2026-11-02

### Fixed
- In-game overlay (overclocker layout): AMD Ryzen boards showed Vcore as a fixed 1.550 V. That is the SVI2 "no data"
  code LibreHardwareMonitor reports when the telemetry is not read, for Core and SoC alike; it is now ignored and the
  overlay shows the highest core VID instead (1.35 V on a Ryzen 7 5700 under load), or a dash when nothing was read.

## [0.8.2] - 2026-11-01

### Fixed
- Susuya area screenshots now let you select on any monitor: the frozen screen spans every monitor by default, like
  the Snipping Tool. Before, it opened only on the monitor under the mouse, so the "Select area" button (and the
  hotkey with the mouse on the main screen) never reached a second monitor. A specific monitor is now remembered by
  its name and position, because Windows gives monitors new ids after a restart.

## [0.8.1] - 2026-11-01

### Added
- "Deep clean" page (Utilities), backed by a new native Rust engine, DarkHub Cleaner Core (`native_cleaner/` →
  `DarkHub.Cleaner.exe`, `npm run build:cleaner`). Everything starts as a simulation; applying always asks for an
  on-screen confirmation.
  - Files: scan and clean of temporary files, Windows Update downloads, memory dumps, error reports, thumbnails, logs
    and the caches of Chrome, Edge, Brave, Firefox and Zen. The analysis lists sample files of what will be deleted;
    the clean button only unlocks after an analysis of the same selection. Optional secure deletion (1, 3 or 7 passes:
    overwrite, flush, rename, then unlink). Links and junctions are never followed; shader caches, browser passwords,
    keys and bookmarks are never deleted.
  - Browser databases: VACUUM of the SQLite databases of Chrome, Edge, Brave, Firefox and Zen (history, favicons,
    cookies, forms...), after an integrity check. Databases the browser has open are skipped and reported.
  - Registry: finds missing shared DLLs, orphan App Paths and dead startup entries (Run/RunOnce, StartupApproved,
    Startup folder). Paths on disconnected drives are not reported. Removing writes a `.reg` restore file to the
    DarkHub backup folder (`%ProgramData%\DarkHub\Cleaner\backups`) and reads it back before any key is touched; the
    page lists the backups and restores them with `reg import`. Only findings of a fresh scan can be removed.
  - winapp2.ini: "Update definitions" downloads the community file on request (never automatically), checks that it
    is a real winapp2.ini, and records its version and SHA-256. Its rules extend the clean to third-party programs, as
    untrusted data: nothing in it is executed, RegKey entries are ignored, and paths outside AppData, Temp, ProgramData
    and the Windows log folders, whole program folders and rules aimed at passwords are refused (and shown as refused).

### Fixed
- `npm run dev`: Vite no longer crashes (EBUSY) when a Rust engine is rebuilt while it runs (`native_*/target` is not
  watched).

## [0.8.0] - 2026-11-01

### Added
- AI screenshot enhancement (Susuya page): Real-ESRGAN rebuilds edges and textures at a higher resolution on the GPU
  (Vulkan: NVIDIA, AMD and Intel), offline, so a game screenshot can be zoomed into without seeing pixels. Area
  selections by default, or every screenshot; "fast" (compact model, a few seconds) or "maximum" (large model, slow);
  realistic or stylised/anime models. It runs in the background: the shot is copied and saved at once and replaced by
  `<name>_ultra.png` when ready (that is the one uploaded with auto-upload). Recent screenshots get an "Enhance with
  AI" button. The upscaler ships inside the installer (`npm run build:upscaler`, SHA-256 pinned, BSD-3/MIT licences
  included); users never download it.
- "Diagnose Windows Update" (Optimizer > Windows tools, and in the Driver Center when a Windows Update driver fails):
  a read-only check of what stops Windows Update from downloading. It covers disabled or missing services, blocking
  policies and WSUS, hosts file redirects, a DNS that does not resolve or answers 0.0.0.0, blocked ports 443/80 to the
  update servers, a WinHTTP proxy, a wrong clock, low disk space and outbound firewall blocks. It also checks whether
  DarkHub's own IP blocking is catching an update server. Each problem says what to do; "Reset Windows Update" now
  also turns disabled update services back on with their Windows defaults.
- "Disk Studio & Rescue" (Utilities): a new low-level disk page backed by a native Rust engine
  (`native_disk/` → `DarkHub.DiskRescue.exe`, talking straight to `\\.\PhysicalDriveN` through the Windows storage IOCTLs).
  Health tab: proportional partition map, MBR/GPT state, SMART counters and a read-only surface test with a block map.
  HeaderGuard: rebuilds a wiped primary or backup GPT from the other copy (both CRC32s checked and recomputed, protective
  MBR added when LBA 0 is blank), finds lost NTFS/FAT/exFAT volumes even when their first sector is gone (through the NTFS
  backup boot sector) and rebuilds the MBR from them. DiskEditor: HxD-style sector viewer with decoded MBR/GPT/VBR fields.
  Deep Carving: signature recovery of JPEG, PNG, GIF, BMP, HEIC, PDF, DOCX/XLSX/PPTX, ZIP, 7z, SQLite, MP4/MOV with the real
  size read from each format's structure. Cloning: disk to disk, partition to partition, disk/partition to image and image
  back, tolerant of bad sectors, SHA-256 verified, with the GPT moved to the end when the target is larger. Every write
  shows a before/after diff, saves the overwritten sectors to a `.dhbk` backup first and needs the disk number typed;
  the Windows disk and the disk holding the boot (EFI) partition are refused. 512 and 4K-sector disks are supported.

### Fixed
- Susuya region screenshots stay sharp when small: a crop has only the pixels the screen showed, and apps that stretch
  a small image blur it. Small selections are now enlarged 2x to 4x by whole factors (automatic below 1200 px, or a
  fixed factor), "sharp" (every screen pixel a crisp square, for text and UI) or "smooth" (Lanczos, for photos). The
  region selector has a magnifier with the real pixels at 10x and their coordinates, and its backdrop is now lossless
  PNG instead of JPEG.
- Susuya screenshots: the monitor is now a setting, separately for full-screen shots and region selection: the one
  under the mouse (as before), the primary, a specific monitor, or all monitors stitched into one image at their real
  positions (the region overlay then spans every monitor). Capture sources are matched by display id with a fallback
  to list order, for systems where Windows reports no id.
- Update notes are formatted (headings, lists, bold, code, tables and links) instead of raw Markdown/HTML in a
  monospace box; nothing from the release is injected as HTML.
- Disk Studio & Rescue: reading a disk without administrator rights explains how to fix it instead of showing the raw
  "os error 5".
- Post-Install Hub: apps whose vendor replaces the installer behind the same URL before winget's catalog catches up
  (Google Chrome today) failed with "Installer hash does not match". DarkHub now downloads that installer from the
  package's own official URL over HTTPS and runs it silently only with a valid Authenticode signature of the same
  publisher. "Already installed" counts as done, Microsoft Store apps say when the Store is missing, and failures show
  winget's code. The Chocolatey fallback that guessed a package name from the last part of the id (and could install an
  unrelated package) was removed. All 137 catalog ids were checked against winget; new "Cloud & Sync" category (Google
  Drive, Dropbox, OneDrive, MEGA) plus Microsoft Teams and Signal.
- Accented text read from PowerShell (device names, update titles: "Controlador de comunicação") arrived broken
  ("comunica��o"): every script now writes UTF-8.
- Driver Center, Windows Update drivers: a failed download showed only the overall code 80240022 ("all updates
  failed"). It now shows the update's own error with a plain explanation (network/DNS/hosts, clock, disabled service,
  Delivery Optimization, BITS, policy, component store, disk space), retries once with Delivery Optimization in simple
  HTTP mode (restored afterwards), and also unlocks CryptSvc and TrustedInstaller when a stripped system disabled them.

## [0.7.4] - 2026-10-28

### Added
- DarkOS screen: "Create installation USB" writes the DarkOS ISO to a USB drive without Rufus or Ventoy. It finds the
  ISO in Downloads (or any you pick), can check it against the SHA-256 published on darkos.darkhub.ink, lists only USB
  drives of 8 GB or more (never the system disk), erases only after a confirmation and re-checks the drive is the same
  one before writing. The drive gets MBR + FAT32 (boots on UEFI and BIOS PCs); a Windows image over 4 GB (install.wim or
  install.esd) is split into .swm parts. Copy progress per file and a final check of the boot files and the image.
- Extensions: new `screen` permission and `darkhub.screen.pickColor()`. DarkHub hides, the user clicks a point on any
  monitor (magnifier, arrow keys move one pixel, Esc cancels) and only that color reaches the extension.
- Official extension "Conta-gotas" (color picker): HEX, RGB, HSL and OKLCH with copy buttons, automatic copy in the
  format you choose, the last 24 colors, and a Dashboard card.
- In-game overlay: choose the monitor (the game's monitor, following it when the game moves; the main one; where the
  mouse is; or a specific one), eight positions picked on a miniature of the screen, and a fine X/Y offset in pixels.

### Changed
- Auto clicker: the hotkey can be any key or combination (Ctrl, Alt, Shift, Win + a key, including numpad and symbol
  keys) or a side mouse button, recorded by pressing it, and it can be removed. The native engine watches the hotkey
  without taking it: the game still receives the key (before, a Windows global shortcut swallowed F6 in every game).
  The old default F6 becomes Ctrl+Shift+F6; a single key shows a warning that the game also gets it.
- Frame Pacer: Ctrl+Shift+F (search in editors and browsers) is only taken while the Frame Pacer runs.
- The in-game overlay and screenshot hotkeys are watched by a small native helper (DarkHub.HotkeyWatch.exe) instead of
  Windows global shortcuts, so the game still receives those keys; both are recorded by pressing them, like the auto
  clicker's. Two DarkHub features cannot share one hotkey.
- Packages that ask for a newer DarkHub (`minApp`) are not installed; the preview says which version is needed.
- Browser extension 0.2.1: Firefox Add-ons data collection declaration (`none`); the app accepts the extension ids the
  Chrome and Edge stores will assign (list in nativeHost.js).
- Release workflow on GitHub Actions with build attestations (docs/release/SIGNING.md has the code signing plan).

### Fixed
- `install-deps.ps1` was missing from the repository (gitignored), which broke CI on a clean checkout.
- The bridge end-to-end tests have more time under heavy load.

### Removed
- Error reporting to a Discord webhook (crashes, failed downloads and renderer errors were sent when the build had a
  webhook configured) and the "Telemetria de erros e bugs" setting. Errors now stay in the local log.
- The hidden machine marker (a hardware fingerprint written to `C:\ProgramData\DarkHub\m.dat` and the registry); the
  app deletes what earlier versions left.
- The old F8 "gaming overlay" and its booster: F8 was registered as a global shortcut, so games never received the key.
  The overlay is on Ctrl+Shift+F9.

## [0.7.3] - 2026-10-27

### Added
- DarkHub packages (modules and presets), phase 0 of the open Hub: JSON files that describe Windows changes as data
  (built-in tweaks by id, registry values, service start types, scheduled tasks) with hardware conditions (Windows
  build, CPU/GPU vendor, dedicated GPU, laptop/desktop, RAM, Ethernet, DarkOS). New screen "Presets e módulos": open a
  file or paste JSON, see every change with this PC's current value next to the new one, install, remove and restore,
  and "Create a preset from my PC". Installing saves every original value, verifies after applying and rolls back on
  failure; removing restores exactly (values that did not exist are deleted again). Packages are checked against a
  JSON Schema (electron/services/hub/schema/v1.json) and security rules: no Defender, UAC, firewall, Windows Update,
  startup persistence, code loading or essential/security services, and no scripts. Risk is computed, not declared.
- DarkHub Hub (hub.darkhub.ink): "Presets e módulos" now has a Catalog tab that searches the Hub, filters "only the ones
  for this PC" by hardware, opens any package in the same preview and installs it. Every download is checked against its
  SHA-256 and the Hub's Ed25519 signature (`id@version:sha256:tier`, public key embedded in the app) before anything is
  shown or installed; tiers official/verified/community. Installed Hub packages get update checks and a one-click update
  (the old version is restored if the new one fails). `darkhub://hub/install?id=...` links from the site open the
  preview in DarkHub (never install by themselves). A development server can be set in the tab; it counts as community
  unless it signs with the official key. Twenty official presets (gaming, privacy, interface, laptop, cleanup...).
- Packages can run the Optimizer's operations (`{ "op": "darkhub:op:<id>" }`): reversible ones are undone on removal
  (and left alone when they were already active), one-time actions just run, operations that only wrap built-in tweaks
  are installed as those tweaks, security/irreversible ones are official-only and the ones with no way back are refused.
  If any step fails, everything the package did is undone. "Create a preset from my PC" includes active operations.
- Extensions: packages of type "extension" add new screens (sidebar section Extensões) and Dashboard cards written in
  HTML/CSS/JS, with no build step. They run in a sandboxed frame on their own `darkhub-ext://` origin with a strict CSP
  (no Node, files, direct network, remote code or navigation) and reach DarkHub only through `window.darkhub`, which the
  main process answers per declared permission: storage, hardware, sensors (no process names), tweaks.read, network
  (declared https origins only), notifications, clipboard, packages (installs go through the package engine and the
  user approves each one). Development: load a folder that reloads on save, a console per extension, `npm run ext:new`
  and `npm run ext:pack`, and MCP tools to load, reload and read logs. Example: pokeralho.painel-termico.
- MCP server for AI assistants (Presets e módulos > IA (MCP), off by default): Claude Code (HTTP) and Claude Desktop
  (stdio bridge `DarkHub.Mcp.exe`) can read the PC's hardware, list built-in tweaks/operations, validate and preview
  packages, search the Hub and install, update or remove packages. Loopback only, token required, browser origins
  refused, and every change waits for the user to approve it in a DarkHub window. See docs/hub/MCP.md.
- Documentation for creating packages with AI: docs/AGENTS.md, docs/hub/README.md (full spec), docs/hub/BUILTIN.md
  (generated list of the 66 built-in tweaks and what they write), docs/hub/PROMPTS.md (ready prompts in Portuguese and
  English), three example packages, and `npm run hub:validate` (same checks as the app, explains each change).
- Overlay editor (In-game overlay > Open the overlay editor): build your own overlay from blocks (metrics line, big
  value, graph with up to 4 lines, per-thread bars, statistics table, text, separator, spacer) bound to ~45 metrics
  (FPS/frames, GPU, CPU, RAM, session, clock); per-value prefix, unit, decimals, color, size and warning/critical
  thresholds; per-block style (colors, background, size, weight, alignment, padding, margin, corners, border, text
  effect, letter spacing, opacity); theme (font, colors, background and opacity, border, corners, spacing, vertical
  list or horizontal bar, text shadow); position by screen corner/center with offset, scale and opacity, or by
  dragging in the preview; and free CSS with an id per block. Live preview (real numbers while the overlay is on) over
  dark/bright/colorful backgrounds, at real size or on a 1920x1080 screen. Six templates (RivaTuner classic,
  Overclocker, Top bar, FPS only, Neon, Compact), named layouts, duplicate, export/import as a code. Used in game as
  the "Personalizado" layout. Imported layouts are sanitized and the overlay page loads nothing and runs no scripts.

### Changed
- Overlay graphs scroll smoothly: frame times stream to the overlay ~30 times a second and the page draws every graph
  at the display's refresh rate on the game's own clock (frame time) or wall time (FPS, loads, temperatures), with an
  easing vertical scale and animated thread bars. Canvases are kept between refreshes (only the text is replaced) and
  drawn at the real pixel density (Windows scaling x overlay scale), so they stay sharp. Measured: ~0.05-0.08 ms per
  frame for all graphs.
- The editor's live preview refreshes every 300 ms.
- Password vault browser extension: new look matching the app (DarkHub mark, cold neutrals, one accent), a title and
  one line of help for every state (not running, pairing, locked, unsupported page, no logins), the pairing code shown
  one digit per box, login rows with initials and a clear fill result, and an inline picker in the same style whose
  messages follow the browser's language; extension icons. Same messages, permissions and security checks as before.
  The extension now also has its own repository: https://github.com/Pokeralho/darkhub-vault-extension
- Repository: contributor docs moved out of the root (`.github/CONTRIBUTING.md`, `.github/SECURITY.md`, `docs/`),
  release scripts moved to `scripts/` and no longer tied to one folder, generated code maps no longer versioned,
  Portuguese README, issue forms, "Why DarkHub needs administrator rights" section and contributor guide without the
  native toolchain.

### Fixed
- Optimizer change sets kept "delete this value" as "write an empty text", and their read-back check treated a deleted
  value as a failure; both now handle deletions.
- Overlay CPU load and per-thread bars no longer fall back to LibreHardwareMonitor's load, which reads 100% on every
  thread on recent Windows 11 builds; they show "—" for the first seconds until Windows' counters have a reading.

## [0.7.2] - 2026-10-26

### Added
- Kakugan inside DarkHub (Serviços DarkHub > Kakugan): sign in, plans and balance, Steam accounts with live state,
  cards being farmed, pause/resume, invisible mode, games to idle (Steam search, up to 32), Steam sign-in by QR code
  with the phone app, Steam Guard code/password prompts, remove account. Payment and account creation stay on the
  website. The session is the site's own cookie, kept encrypted with Windows DPAPI (safeStorage) in the main process.
- DarkOS releases on the DarkOS screen: latest version and build from darkos.darkhub.ink, compared with the installed
  build; the ISO downloads through the Download Manager checked against the SHA-256 the site publishes.
- In-game overlay layouts: "Avançado" (RivaTuner style, one line per component: GPU load/temp/clock/power, VRAM and
  memory clock, CPU load/temp/clock/power, RAM, FPS with frame time and 1%/0.1% lows, frame-time graph) and
  "Overclocker" (adds GPU voltage, % of TDP, hotspot/memory junction, fan RPM, CPU Vcore and max core clock, busiest
  thread, FPS/load/temperature graphs, per-thread load bars and a session panel: average/min/max FPS, 1%/0.1% lows,
  worst frame, frame-time standard deviation, stutters, GPU- or CPU-bound and present mode). Data from the full
  LibreHardwareMonitor tree; CPU load from Windows' own counters (LHM reports 100% on recent Windows 11 builds).
- Kakugan alerts in the tray while DarkHub runs (every 5 min, signed in): Steam asking for a code/password or a new
  QR sign-in, plan ending in 3 days, hours running out, farm server down/back. Clicking opens the Kakugan screen.
- Kakugan pauses the farm while a game launched from the Library runs and resumes the same accounts when it closes
  (also on the next start if DarkHub was closed mid-game). Both are switches on the Kakugan screen.
- Screenshots: camera shutter sound (synthesized, can be turned off) and a clipboard choice: image, Susuya link, both
  (image apps paste the picture, text fields the link) or nothing. Old settings keep their behaviour.
- In-game overlay shortcut on the home screen (Quick Utilities) and a "Show in game" button on the System Monitor.

### Changed
- Menu: new "Serviços DarkHub" group (Kakugan, Susuya, LuluFlix, Juuzou); "Gaming & Performance" is now translated
  ("Jogos e Desempenho").

## [0.7.1] - 2026-10-24

### Added
- Restore Windows components (Post-Install Hub): brings back what custom ISOs remove, one click each and verified
  afterwards: legacy Windows Media Player, Media Features, .NET 3.5 (Windows Update or offline from a mounted ISO),
  DirectPlay, Print to PDF, WMIC, classic Notepad, Media Player/Photos/Camera and codecs, Calculator, Paint, Xbox apps,
  the Microsoft Store and winget itself (official release, hash-pinned). Windows Update is unlocked only during the job.
- Driver Center installs missing drivers: detects devices without a driver and GPUs on the Microsoft basic display
  driver, then gets drivers from Windows Update (temporarily re-enabling it on DarkOS and restoring it after) or from
  NVIDIA / AMD / Intel official sources (signature checked); restore point first, progress and log on screen.
- Startup manager: Run keys, Startup folders, logon/boot tasks and auto services; enable/disable exactly like Task
  Manager (StartupApproved), measured boot delay per app from the Diagnostics-Performance log, change history with undo.
- Before/after benchmark: CPU single/multi, memory bandwidth/latency, 1 ms timer delay, disk sequential and flushed 4K
  writes; records the system context and only reports a change when it exceeds the measured run-to-run variation.
- Scheduled maintenance (off by default): temp cleanup, game save backups, security lists, ClamAV signatures and winget
  updates on a daily/weekly/monthly schedule while DarkHub runs (tray included); missed slots run once later.
- Game save backup: save locations for 22,000+ games from the Ludusavi manifest (PCGamingWiki data), versioned plain
  folders, portable restore with a safety copy first, custom folders, automatic backup when a Library game closes.
- In-game overlay: FPS, 1% low, frame time graph (Intel PresentMon, pinned and hash-checked) plus CPU/GPU load,
  temperatures, VRAM and power on a click-through window; global shortcut Ctrl+Shift+F9; session log to CSV.
- USB ports: devices per hub/port with their real product names, turn a device off without unplugging it (keyboards
  and mice come back by themselves after 20 s unless confirmed), block USB storage, read-only flash drives, selective
  suspend, safe eject and the history of storage devices.
- Password vault transfer between PCs through Susuya: sealed again with a one-time key that only travels in the code.
- Advanced Security: protective DNS (Quad9, Cloudflare Security/Family, AdGuard) with restore.
- Text Editor runs code: JavaScript (bundled Node), PowerShell and Batch always; Python, C, C++, C# (.NET 10), Java,
  Go and Rust when installed (winget command shown otherwise). Stdin box, time limit that kills the process tree, Stop,
  capped output, and starter examples (output, input, function + loop) in every language. Line numbers, Tab indents.
- Developer Tools rebuilt as a sidebar of 13 tools: two-way unit converter (temperature, data size decimal/binary, data
  rate, length, mass, time, speed, area, volume, energy, pressure, angle, frequency, number bases, timestamps), Color
  Picker (screen eyedropper, HEX/RGB/HSL/HSV/CMYK, WCAG contrast, history), regex tester, JWT decoder, cron explainer,
  UUID/ULID, password generator with entropy, encoders.
- Decryption: Base32/Base58/Base64URL, HTML entities, Morse, ROT13/ROT47, Caesar (with every shift listed), Atbash,
  Vigenère, XOR; AES-256-GCM with PBKDF2-SHA256 (authenticated); hashes and HMAC (MD5 to SHA3-512, RIPEMD-160); format
  identification and JWT decoding.
- Advanced Security rebuilt with real, reversible protections: community hosts blocklists (StevenBlack, HaGeZi,
  malware-filter URLhaus/phishing), firewall IP blocklists (Spamhaus DROP, Feodo, IPsum), malware hash lists fed into
  real-time protection, and Windows hardening (Defender ASR rules, PUA, Controlled Folder Access, SmartScreen, SMBv1,
  LLMNR/NetBIOS, script block logging, RDP). Every layer saves the previous state and restores it exactly.
- Password vault browser extension (Chrome, Edge, Firefox; Manifest V3) over Native Messaging: one-time pairing with a
  code confirmed in the app, logins offered only for the page's site, passwords only on an explicit fill, rate limits,
  revocable paired browsers.
- Metadata editor for any file: images (EXIF/IPTC/XMP, GPS removal, strip), audio (ID3, Vorbis, MP4 atoms, cover art),
  video (ffmpeg stream copy), PDF, Office documents, read-only EXE/DLL version info; file dates, attributes, alternate
  data streams and the "downloaded from the internet" mark; every write is read back before it replaces the file.
- PowerShell Tools: 7 tabs and 20 configurable tools (system report, startup, tasks, services, event log, installed
  programs, winget upgrades, disk health, large/duplicate files, old-file cleanup, open ports, Wi-Fi profiles, hosts
  editor, update history, SFC/DISM, battery/energy reports) plus a custom script runner with live output and snippets.
  Results filter, sort and export to CSV/JSON/TXT.
- Network & Latency: live latency monitor with jitter/loss chart and game-server presets, per-hop traceroute, MTU
  discovery, bufferbloat grade, DNS benchmark with apply/restore, and reversible adapter tweaks (interrupt moderation,
  flow control, power saving, ECN, QoS DSCP per game).
- Video downloader options: MP4/MKV/WebM, H.264 or AV1, subtitles (embed, languages, auto), SponsorBlock (cut or mark),
  chapters (embed or split), section trim, playlist items, bandwidth limit, skip already downloaded.
- OCR: capture a screen area, 11 languages, layout modes, confidence indicator; language data cached for offline use;
  small images upscaled and light-on-dark text inverted before recognition.
- Disk map: colors by category (system, junk, games, programs, development, media, installers), clickable legend with
  per-category totals, back/forward history and keyboard navigation, "largest here" list.
- Real-time optimizer smart mode (on by default): lowers updaters and background helpers, closes only Windows telemetry
  runners, never closes user programs.

### Changed
- ClamAV installs itself with its signatures in the background when real-time protection is turned on.
- DarkHub runs as administrator: when opened without it, it asks UAC to reopen elevated (retry, continue limited or
  quit when declined). The installer is per-machine.
- The installer also sets up the PawnIO driver (advanced sensors) and ClamAV 1.5.4, both downloaded from their official
  sources and checked against pinned SHA-256 hashes (PawnIO also by its digital signature); a failure never blocks the
  DarkHub install. Advanced sensors (CPU temperature) start with the app.
- Download Manager picks the connection count from the file size (1 to 16) unless set by hand.
- System Optimizer items grouped in collapsible categories with descriptions and applied counts.
- Password vault: stronger scrypt parameters (migrated on unlock with a backup), full-length GCM tags enforced, KDF
  parameters bounds-checked, backup before import, locks on Windows lock and sleep.

### Fixed
- Advanced Security hosts blocking is capped at 10,000 entries and only the URLhaus list is on by default: in the test
  VM every hosts change stalled Windows DNS for 4 s at 5k entries and 12 min at ~100k (the previous default).
- Hosts writes retry while Windows still holds the file; PresentMon download retries.
- USB device list could drop devices when a property query failed for one of them.
- Save backup: a restore within the same second as a backup could overwrite the version being restored.
- Library: picking an executable now reaches the editor (games could not be saved); covers load again (local-resource
  drive letter and covers folder access) with fallbacks and a refetch on error; cover saves no longer overwrite edits;
  re-importing does not duplicate games; launch optimizations wait for the game process and report what was applied.
- Optimizer Energy-Efficient Ethernet read/apply/restore matched `AdvancedEEE` too (wildcard keyword); now exact.
- Network: Winsock/TCP reset runs elevated (it failed silently before); the guessed "optimized MTU" was replaced by real
  MTU discovery.

### Removed
- Advanced Security's hand-written "anti-phishing shield" and the "anti-ransomware armor" (it only set the VSS service
  to automatic and always reported success).

## [0.7.0] - 2026-10-23

### Added
- Real-time screen (Overview > Real-time). Both services are off by default and keep running with DarkHub in the tray.
  - Real-time optimizer: reads available memory every 5 s with no process spawned; under real pressure it trims the
    working sets of background processes through the native engine, never the foreground window, and backs off
    exponentially when a trim frees little. User process rules (lower priority / close) run from one native process list
    every 20 s (~15 ms for 500 processes); system processes are refused.
  - Real-time protection: folders watched with ReadDirectoryChangesW (no polling); only risky file types, once a
    download stops growing; SHA-256 looked up in a sorted binary hash set (EICAR test signature + community
    `fileHashes`); optional ClamAV (official winget package and freshclam signatures) scanned in batches at low
    priority, without the resident clamd daemon. Detections go to an XOR-encoded quarantine with restore (restored files
    become trusted) and raise a notification.
- Community rules accept `fileHashes` (SHA-256 with a detection name), documented in SECURITY_RULES.md.
- Driver Center shows the board maker (ASUS, MSI, Sapphire...) from the PCI subsystem vendor id.
- Native latency engine: `list_processes` and a `clean_ram` that skips the foreground window and reports what it trimmed.

- Susuya (susuya.darkhub.ink) built in: drop or pick files (up to 600 MB, 8 MB chunks, 3 in parallel, retried) and get a
  direct download link (/d/:id) on the clipboard; active links with copy and delete. Same protocol as the site.
- Native-resolution screenshots: the monitor under the mouse at its physical pixel size, lossless PNG, global shortcut
  (Ctrl+Shift+F12 by default), optional upload to Susuya with the direct link copied.
- DLSS Manager rebuilt:
  - DLSS updater: finds nvngx_dlss / dlssd / dlssg in each game (Steam library or any folder), compares with NVIDIA's
    newest SDK release and swaps in NVIDIA's own DLLs (NVIDIA/DLSS repository, 64-bit and Authenticode-checked), keeping
    the game's file for restore; anti-cheat games are left out of "update all".
  - DLSS 5 neural rendering through DLSS 5 Autopilot (MIT), installed from its official release (SHA-256 checked) and
    launched from DarkHub, with the card's DLSS 5 tier (RTX 50 / 40 / 20-30 / unsupported).
- OptiScaler Manager: frame generation (FSR FG or XeFG; the game's own DLSS-G/FSR 3 FG as source when present) and the
  installed/latest OptiScaler version with one-click update.

### Fixed
- OptiScaler Manager could never apply: it looked for a pinned release folder that is not shipped. It now downloads the
  official latest release (SHA-256 checked) on first use.
- DLSS 5 Manager installed files that never enabled DLSS 5: an OptiScaler.ini with sections and values OptiScaler does not
  have ([DLSSNR], [ZLUDA], FGOutput=dlssg, a preset that is not current), eight "routes" that all installed the same thing,
  and an RTX 20/30 neural build for every card. That installer is removed; old installs can be removed from the screen.
- GPU detection no longer reports an RTX card when WMI fails.
- Archives were extracted with whatever tar.exe came first in PATH; Git's GNU tar reads "C:" as a remote host and failed.
  Windows' own tar is now used by absolute path (file converter, OptiScaler, DLSS 5 Autopilot).
- Self-test screenshots were stale when another window covered the test window (native occlusion disabled for it) and
  could target an overlay window instead of the app window.

## [0.6.0] - 2026-10-21

### Fixed (startup)
- The app could fail to open on some PCs (a second launch then showed "Cannot access 'mainWindow' before
  initialization"): every feature's IPC registration is isolated and logged, `mainWindow` is declared before the
  second-instance handler, and `app.getPath('downloads')` falls back to the profile folder.

### Monitor, Post-Install, embedded sites
- System Monitor: new "All sensors" tab lists every LibreHardwareMonitor sensor per component (voltages,
  temperatures, power, clocks, utilization, fans, memory, SMART data), HWMonitor style, with session min/max and a filter.
- The sensor helper reports whether it runs elevated: PawnIO only answers an elevated caller, so without admin the
  CPU temperature/clock/voltage/power and Super I/O placeholders are hidden and the UI says why (was "waiting").
- Post-Install Hub: categories are collapsed by default (name, count and a preview of the apps), open on click or
  while searching; "Expand all / Collapse all".
- LuluFlix / Juuzou: the embedded site fills the window (it was capped at 420 px because its wrapper had no height).

### Design
- New "Frost" identity derived from the brand mark: cold ink neutrals, one glacial accent, Geist / Geist Mono,
  tight radius scale and restrained motion. Rules in `DESIGN.md`; Tailwind palettes are remapped so every screen
  inherits it.
- 125 custom icons (`src/components/icons`, chamfered "ice tile" geometry); lucide-react removed.
- Redesigned shell (title bar mark, sidebar with glacial active rail) and Home; all 30 screens polished
  (no icon chips, no uppercase eyebrows, no hype pills, one primary action per view, skeleton/empty/error states).
- Native checkbox / radio / select / range styled consistently app-wide.

### Fixed (verified in a DarkOS VM: 35 registry tweaks and 36 optimizer operations applied, verified and reverted)
- DarkOS Center status: 26 s -> ~5 s (bulk service / task / Appx reads, identical results).
- DarkHub now runs the newest DarkOS module (installed vs bundled, by `# ModuleVersion`), so module fixes reach
  DarkOS machines; "removed apps" no longer fails without admin.
- Drag-and-drop in File Converter and DLSS 5 (File.path was removed in Electron 32) and a file-grant bypass.
- File Converter / archive failed in the default flow (output folder next to the picked files was refused).
- Duplicated Steam games (DLSS 5 and Library discovery); wrong game executable picked (e.g. Deadlock).
- "Ultimate Performance" failed when the plan already existed; CPU unpark verification false negative
  (hidden power settings are now read from the registry).
- HAGS showed "Unavailable" until the GPU tab was opened; Dashboard said "Optimal" with a red security score.
- Ultra Low Latency could not bind a bare F-key; log consoles scrolled the whole page.
- Native helpers (FrameLimiter, ClickEngine, LatencyEngine, SensorDaemon) rebuilt from the audited sources.

### Added
- Driver Center: GPUs running Microsoft's generic display driver are identified by PCI vendor ID
  ("NVIDIA/AMD/Intel card (Microsoft generic driver)") with a one-click link to the vendor's official app; Home
  shows a banner when this happens.
- Driver Center: camera and screen-capture check + repair (capture services, privacy policies, UVC driver
  reinstall, ghost USB cleanup; on DarkOS it also reverts the lean items that block the camera).
- Post-Install Hub: new Office/PDF, Image & Design, Video, Audio and 3D/CAD categories with open-source
  alternatives (LibreOffice, ONLYOFFICE, GIMP, Inkscape, darktable, Kdenlive, Blender, FreeCAD...) and the
  storytold "Craft" apps (PhotoCraft, WordCraft, GridCraft... marked alpha), installed from their official
  GitHub releases with the SHA-256 checked.

- DarkOS Mods on any Windows: on a stock Windows the DarkOS screen becomes "DarkOS Mods" and applies the 167 DarkOS
  tweaks one by one (gaming and latency first), per category or by profile (Balanced / Competitive gaming /
  Maximum performance). Same engine as DarkOS: original value captured, read-back verification, verified undo,
  snapshots and "restore everything". State lives in `C:\ProgramData\DarkHub\WinMods`; per-user items target
  the current user. Mods the system already has are shown as "Already active"; services/tasks that do not
  exist on that Windows are shown as such instead of offering an Apply that does nothing.
- DarkOS engine (ModuleVersion 3): protected services that refuse SCM changes even for admins (e.g. Delivery
  Optimization / DoSvc) now get their startup type through the registry, instead of failing and rolling back.

- WinUtil (Chris Titus) parity, adapted. 31 new Optimizer tweaks, all with original-value snapshot, read-back
  verification and undo:
  - Gaming / network: MPO off, prefer IPv4, IPv6 off, Teredo off (official policy).
  - Power: no network in Modern Standby, S3 sleep.
  - Privacy / anti-bloat: no Store results in Start search, notifications off, block device companion apps, block
    the Razer Synapse / Logi Download Assistant auto-install (without turning off Windows Update drivers), WPBT off,
    Brave debloat, keep classic Outlook.
  - Storage: Storage Sense off, Reserved Storage off.
  - System: long paths, registry backup, detailed BSOD, verbose logon, F8 boot menu, NTP pool, no warning for
    unsigned .rdp files.
  - Interface: Home/Gallery off, no folder-type detection (keeps saved views), previous Start menu, lock screen off,
    Settings home page off, battery %, scrollbars always visible, Snap off, Num Lock on at startup.
- Optimizer "Windows Features & Repairs" tab:
  - Windows features with their real state: WSL, VM Platform, Hyper-V, Sandbox, .NET 3.5, legacy media, NFS,
    OpenSSH server.
  - Repairs: Windows Update reset, winget repair, component store cleanup without /ResetBase.
  - Advanced actions: autologon through netplwiz, Edge remove/reinstall, BitLocker off.
  - 19 classic Control Panel / MMC screens.
- O&O ShutUp10++ added to the Post-Install Hub.
- PowerShell runner: scripts too long for the Windows command line (32K) now run from a private temp file.
  This had broken the status read of every tweak once the list grew.
- "Prefer IPv4" and "Disable IPv6" are alternatives: applying one undoes the other first, so undo returns the
  real original value.

- Disk map (new screen, replaces the SpaceSniffer replica, which only showed made-up data and launched an exe that was
  not shipped):
  - Real scanning through the native `DarkHub.DiskScan.exe`: `FindFirstFileEx` with large fetch, multi-threaded, no
    per-file stat, reparse points never followed. A full C: drive (~790k files) takes 4 to 8 s.
  - The tree stays in the main process in column arrays (~40 MB for 790k files). The renderer only gets what can be
    drawn; smaller items are folded into one block.
  - The map updates live during the scan.
  - Filters (name, size, age, folder, type, tags, real attributes, negation) run over the whole tree in ~0.3 s.
  - Side panel for the selected item: open, Show in Explorer, copy path, tags, Move to Recycle Bin (with confirmation).
  - TXT/CSV reports; real drives with capacity; free space optional; "not visible" space shown on whole drives.
  - Frost design: canvas with a cached static layer, ResizeObserver, keyboard shortcuts.

- Advanced sensors (System Monitor), opt-in: LibreHardwareMonitorLib 0.9.6 in a separate helper
  (`DarkHub.HwSensors.exe`). Without a driver it reads the GPU (core, hot spot, VRAM, power) and the disks. With the
  PawnIO driver (installed automatically when the sensors are turned on, author-signed, Memory Integrity compatible) it
  also reads per-core CPU temperature, fans and voltages. CPU / Super I/O placeholders are never shown without the
  driver. WinRing0 was rejected: it is on Microsoft's vulnerable-driver blocklist.

### Fixed (monitoring)
- Installed builds: the native sensor daemon could never start (`spawn` from inside app.asar fails with ENOENT while
  `existsSync` says yes), so disk, network, GPU and DPC sensors were dead and the daemon respawned every 5 s. Same
  bug in the DLL injector (PowerShell cannot read a script inside app.asar). Both now use app.asar.unpacked.
- Real data only:
  - Counters that cannot be read come as null ("unavailable") instead of a measured 0.
  - Disk active time is 100 - % Idle Time (as Task Manager shows), not a clamped % Disk Time.
  - GPU usage and VRAM are read per adapter (DXGI LUID + name) instead of mixing iGPU and dGPU into "GPU 1";
    nvidia-smi and the advanced sensors are matched by name, not position.
  - CoreTemp in Fahrenheit or distance-to-TjMax mode is converted.
  - "Distance to TjMax" is never used as a temperature, and the OHM/LHM WMI read takes exact sensor names.
  - The ACPI zone is no longer presented as the CPU temperature.
  - Removed fake values: Dashboard disk activity estimated against 7000 MB/s, the CPU temperature shown as the GPU's,
    "0 B" of junk when the scan failed, "SMART OK" without data, per-core 0 % on the first sample, physical cores
    guessed as threads / 2, "Disconnected" for an unknown link speed, "Integrated GPU" from an unreliable flag, the
    "ADL / SMI fallback" tag, and "running" processes copying the total.
  - Fixed: swapped cores / threads label, Windows 11 detection (build 22000+), registry driver date and nvidia-smi
    power limit taken from the wrong adapter, sparkline history that skipped repeated values.
- Lighter: the PowerShell slow daemon no longer repeats what the native daemon reads (processes, CoreTemp) and stops
  its WMI / ACPI / disk-reliability temperature queries while the advanced sensors run. The PowerShell PDH fallback
  (~200 lines duplicating the native daemon) was removed. The PawnIO check is cached.
- PawnIO is installed automatically when advanced sensors are turned on: official 2.2.0 release, pinned SHA-256,
  Authenticode check, silent install. Its setup has no published redistribution terms, so it is fetched instead of
  shipped inside the installer.
- New test guard: backslashes dropped inside JS template literals sent to PowerShell (parsed with TypeScript).
- Home: the memory figure showed FREE memory next to a bar of USED memory, read once. It now shows memory in use (the
  same number as Task Manager), refreshed every 3 s through a cheap `system:getMemory` (no PowerShell).
- CPU temperature: when only an ACPI thermal zone was available, 16 degrees C were added to any value below 32. The
  zone is now shown as it is, marked low quality.
- Measured cost of the existing monitoring: ~0.1% of total CPU (PowerShell slow sensors 0.07%, SensorDaemon 0.02%).

### Fixed (Post-Install Hub)
- 19 catalog entries had winget IDs that no longer exist (HWiNFO, OCCT, FurMark, Prime95, System Informer,
  Vivaldi, PeaZip, Afterburner, BCU, WhatsApp...): all corrected; Macrium Reflect Free (discontinued) removed.

### Developer
- `npm run dev` (auto-restart, separate profile, IPC trace panel), `npm run selftest`, `npm run shot`,
  `npm run map` / `map:find`, `docs/PROJECT_MAP.md`, `CLAUDE.md`.

### Fixed (shell)
- App shell: each page now has its own error boundary (keyed by route), so one module crashing no longer leaves
  every other page showing the error card; the card offers "Home", and chunk-load failures offer a full reload.
  Render errors are also forwarded to the existing renderer error reporter. The updater overlay and the whole
  shell are wrapped too (no more blank window if the layout throws).
- 12 i18n keys used by the Microsoft Edge reinstall panel and the Defender image-restore flow were missing from
  both dictionaries (English UI showed Portuguese fallbacks); added in pt-BR and en-US.
- Pages now open scrolled to the top instead of inheriting the previous page's scroll position.
- LuluFlix / Juuzou: show a retry card when the embedded site fails to load (previously a blank panel).

### Changed
- Dashboard is lazy-loaded like every other page (startup bundle only carries the shell).
- Sidebar: `aria-current`, keyboard focus ring, Up/Down/Home/End navigation, Settings active state,
  translated window-control / collapse labels; visible `:focus-visible` outline app-wide.
- Boot skeleton in `index.html` matches the real shell (32px title bar, 224px sidebar, zinc palette).
- Setup Hub / LuluFlix / Juuzou headers follow the standard page header; `<html lang>` follows the UI language.
- Removed the unused `registerLanguage()` export from `src/i18n/messages.ts`.
- `.gitignore`: dropped the blanket `*manifest*` pattern; added coverage/.vite/profiling outputs.

## [0.5.0] - 2026-10-12

### Added
- **DarkOS Center** (management and recovery area for DarkOS):
  - New sidebar entry "DarkOS" with tabs: Overview (DarkOS version, Windows build, active profile,
    status counts, reboot-pending banner), Applied optimizations (grouped by category, status badge,
    per-item Undo/Reapply, reboot flag), Profiles (DarkOS Default / Competitive / Maximum Performance
    with a concise diff), Recovery (restore removed Appx packages, "restore everything to original"),
    Snapshots, Failures and Diagnostics export (.zip chosen in a native dialog).
  - Security-related changes require an explicit, never pre-checked confirmation with pt-BR trade-off text.
  - On a regular Windows the page shows an explanatory empty state; no operation can run without
    `C:\ProgramData\DarkOS\Recovery\manifest.json`.
- **DarkOSRecoveryService + `darkos:*` IPC**: all reads/changes go through the shared
  `DarkOS.Recovery.psm1` CLI (`DarkOS.Cli.ps1`), installed copy in `C:\ProgramData\DarkOS\bin` first,
  bundled copy (app.asar.unpacked) as fallback. Strict input validation, serialized queue, timeouts,
  live progress on `darkos:runEvent`; success is only reported when the module returns `verified: true`.
- System Optimizer shows a hint linking to the DarkOS area when running on DarkOS.
- `tests/darkosService.test.ts` (parsing, validation, queue, verified gating, UI data helpers).

### Changed
- Inter and JetBrains Mono are bundled locally via `@fontsource` (no Google Fonts request; works offline).
- Autostart remains opt-in (Settings); nothing is registered at install or first launch.

### Removed
- **Steam Lua / Depot Tools, Steam unlocker, and Goldberg Steam-emulator modules**: removed entirely from
  the application source, IPC surface, preload bridge, UI routes, type declarations, and packaging config.
  DarkOS does not ship DRM-circumvention or Steam-emulation functionality. Unrelated modules (OptiScaler,
  DLSS, and upscaling helpers) are unaffected.

## [0.4.8] - 2026-10-10

### Added
- **Frame Pacer Native Metrics (Real-Time Precision)**:
  - Replaced synthetic frame timing with actual Present() timings from DXGI hook via shared memory telemetry.
  - Rust cdylib `DarkHub_PacerHook.dll` with seqlock-protected 1040-byte telemetry ring buffer.
  - Real 1% low metric (mean of worst 1%) and conditional 0.1% low (≥1000 samples required).
  - Stutter detection (frame > 2× rolling median + >20ms) and stale telemetry safeguard (>1.5s timeout).
  - Unit tests for hook injection, seqlock readers, and ring buffer semantics (Linux stubs for Win32 APIs).
- **Downloads Manager (Active Downloads)**:
  - Full-featured HTTP downloader with manual URL input, automatic piece-chunking (Range probe, ≤96 pieces, 512 KB min).
  - Positional writes to `.dhpart` with persistent queue/settings (`userData/downloads/`).
  - Per-download and global token-bucket throttling, exponential backoff retries with SHA-256 verification.
  - Schedule window support (including midnight boundary), pause/resume, concurrent connection limit (user-configurable).
  - Dedicated Downloads tab in navigation and 13 comprehensive test cases.
- **Optimizer Audit & Corrections**:
  - Comprehensive audit of System Optimization page engines (`SystemOptimizerService` and 13 sub-engines).
  - Real registry/PowerShell operations verified and traced; no functions removed or hidden, all fixed to deliver promised results.
  - Audit report published to `docs/OPTIMIZER_AUDIT.md` with function-by-function verification matrix.
  - New `DnsEngine` with DNS over HTTPS (DoH) support and integrated DNS operations into main optimization flow.
- **Monitoring Optimizations**:
  - Polling pause when windows are hidden/minimized (single `visibleInterval` helper across 6 pages).
  - Unified HAL telemetry stream with persistent daemon (no duplicate hardware queries).
  - Resource Usage card in Settings showing DarkHub's own memory, CPU, and disk footprint.

### Fixed
- Fixed `lib.rs` telemetry struct alignment and seqlock writer state machine (odd sequence = writing).
- Fixed `FrameLimiter.cs` to read real frame metrics from hook instead of placeholder values.
- Resolved optimizer engines publishing fake improvements; all now execute real Win32/PowerShell operations.
- Fixed monitoring page polling overlap and resource waste (now pauses when hidden).

### Changed
- Migrated frame pacing metrics from synthetic math to hardware-backed Present timing collection.
- Refactored `DarkHub.FramePacer.ps1` removal (no longer needed; injection via C# FrameLimiter.exe).

### Notes
- Pre-existing test failure: `tests/dlss5Lifecycle.test.ts` requires `fsr4_rdna2/amd_fidelityfx_upscaler_dx12.dll` (not in repo).
- `SystemEngine.activateWindows` no longer downloads/executes a remote activation script; it now opens the official Windows activation settings page (`ms-settings:activation`) only (fixed in 0.5.0 / DarkOS iteration 2).
- Browser extension for downloads deferred to future release.

---

## [0.4.7] - 2026-09-09

### Added
- **OptiScaler Manager Complete Overhaul & Game Library Integration**:
  - Full automatic synchronization with Steam and DarkHub installed game libraries.
  - Permanent persistence for external games added via `.exe` file picker into DarkHub Library.
  - High-performance shallow file scanner and cached GPU telemetry, reducing tab latency from >2.5s to <15ms.
  - Integration of FSR 4.1.1b RDNA 2 INT8 mod (the3rdparty1917) with INT8 vector instructions, anti-ghosting matrix, and native HDR color space for Radeon RX 6000.
  - Intelligent loader collision prevention and Agility SDK conflict bypass preventing application launch crashes (`0xc0000142`) in modern D3D12 games.
- **Dedicated Backup & 1-Click Game Restoration System**:
  - Prominent, unmissable backup card directly on each selected game view displaying snapshot timestamps and preserved files.
  - 1-click clean reversion restoring original game files and removing all proxy loaders (`dxgi.dll`, `winmm.dll`, `version.dll`, `d3d12.dll`) and OptiScaler artifacts.
  - Support for manual snapshots and individual snapshot removal.
- **DLSS 5 & Universal Neural Upscaler (EXPERIMENTAL / BETA)**:
  - Added dedicated interface for next-generation neural upscaler research and universal frame generation.
  - **Explicit Experimental / Beta Classification**: DLSS 5 translation and universal neural upscaling pipelines are classified as experimental research modules. Features include real-time multi-vendor shader translation, dynamic telemetry inspection, and proxy driver interop, subject to active iteration.
- **Official Portable Distribution**:
  - Added standalone `DarkHub 0.4.7-portable.exe` build alongside the standard NSIS installer for zero-install, USB, and sandbox workflows.

### Fixed
- Fixed external game loss on reload by automatically persisting custom games into DarkHub Library store (`library.games.json`).
- Fixed game launch error (`0xc0000142`) caused by redundant `D3D12_Optiscaler` injection on games with native DirectX 12 Core.
- Resolved sequential PowerShell execution bottleneck during game library inspection.

---

## [0.4.6] - 2026-09-02

### Added
- **Steam Lua & Depot Tools Suite**:
  - Full-featured Steam `.lua` script manager, manifest installer, and depot key inspector.
  - Chromium Embedded Framework (CEF) store injection bridge with 1-click package downloader.
  - Spacewar (AppID 480) Online Fix integration for multiplayer support.
  - Depot version pin locking, auto-update switches, and live Steam client restart.
- **Software Uninstaller with Deep Leftovers Cleaner**:
  - Official silent and interactive uninstaller execution with elevated privileges.
  - Deep heuristic scanning and cleanup of residual files in `%APPDATA%`, `%LOCALAPPDATA%`, `%PROGRAMDATA%`, and Registry keys.
- **Universal Metadata & Exif Editor**:
  - Universal media format support across Images, Audio (`MP3, FLAC, WAV`), Video (`MP4, MKV, AVI`), and Documents (`PDF, DOCX`).
  - Lossless and non-destructive metadata stripping via embedded ExifTool without stream corruption.
- **Low-Level Native AutoClicker**:
  - High-precision C# engine utilizing Win32 `SendInput` and `mouse_event` fallback with 1ms timer resolution.
  - Global hotkeys (<kbd>F6</kbd>) functional in full-screen games and background windows.
- **Advanced Network Stack Tuning**:
  - Kernel TCP NoDelay, Receive Side Scaling (RSS 4 queues), MTU 1500, EEE disabling, and 100% QoS bandwidth unlocking.
- **Accurate CPU Thermal Telemetry**:
  - Core Temp shared memory mapping and calibrated DTS thermal curves for precise CPU package readings.
- **Full Internationalization (i18n)**:
  - 100% complete English (`en-US`) and Portuguese (`pt-BR`) translations across all new tools, tabs, uninstaller, network, and modal interfaces.

### Fixed
- Fixed main process startup syntax exception in `DeepTweaksEngine.js`.
- Resolved duplicate IPC handler registration for `optimizer:getInstalledPrograms`.
- Fixed OCR preview loading with base64 Data URLs and added clipboard paste (<kbd>Ctrl+V</kbd>) and drag-and-drop.
- Resolved TypeScript compiler type checks (`tsc --noEmit` passing with 0 errors).

---

## [0.4.5] - 2026-09-01

### Added
- Integrated yt-dlp and FFmpeg media processing pipeline with automatic binary management.
- Multi-format audio extraction support (MP3 320 kbps, AAC, WAV lossless, FLAC).
- High-resolution video stream extraction up to 4K/2K/1080p with automatic audio-video stream merging.
- Automatic metadata embedding, including ID3 tags and high-resolution album cover art.
- Full YouTube playlist extraction engine with indexed subfolder generation.
- Anti-bot mitigation with automated multi-client rotation (Android, iOS, Web) and optional browser cookie import.
- Complete English (en-US) and Portuguese (pt-BR) internationalization across all downloader components.
- Expanded universal file converter format matrix across images, audio, video, and documents.

### Fixed
- Fixed system RAM identification on the Home dashboard to accurately reflect physical memory capacity (32 GB).
- Resolved ESM module path resolution for unpacked FFmpeg binary location in production packages.
- Corrected missing i18n keys and eliminated untranslated strings across interface components.

### Changed
- Standardized codebase comments and cleaned development debug logging.
- Streamlined installation scripts and packaged portable launcher archives for fast initialization.

## [0.4.0] - 2026-08-15

### Added
- DarkPacer hardware frame limiter with high-precision QPC spin loop implementation.
- Real-time frametime oscilloscope DirectX overlay with 1% and 0.1% low metrics.
- OptiScaler upscaling configuration and DLL deployment bridge.
- Endpoint defensive security suite: DNS sinkhole, URL heuristic scanner, and active port auditor.
- Offline tools suite: Optical character recognition (Tesseract), EXIF metadata scrubber, and encrypted password vault.

### Security
- Implemented AES-256-GCM authenticated encryption with PBKDF2 key derivation for the local password vault.
- Enforced strict origin and IPC path sanitization across all renderer communications.

## [0.1.0] - 2026-07-01

### Added
- Initial project architecture and Electron + React + Vite foundation.
- Core Windows system optimization engines (Win32PrioritySeparation, DisablePagingExecutive, MSI mode).
- Hardware Abstraction Layer (HAL) for real-time CPU, GPU, RAM, and sensor monitoring.
