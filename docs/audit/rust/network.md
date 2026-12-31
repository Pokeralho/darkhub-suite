# Network, sharing, Hub and SSH

Files: `rust/crates/network` (pages `downloads`, `networktools`, `ssh`, `share`, `kakugan`, `presets`, and the pages with a site inside: `luluflix`, `juuzou`, `anteiku`). Cycle 1, 2026-12-30, over 1.2.

On this PC nothing of the network was changed: no DNS, adapter, firewall or registry of Windows. Servers were small ones inside the tests, on 127.0.0.1. Nothing was uploaded and no account was used. What changes Windows is proved over a plan that is not applied, or goes to `VM` at the end.

## Downloads

| Function | How it was tested | Result | What changed |
|---|---|---|---|
| Link expired in the middle of a download | `a_half_is_kept_when_the_answer_is_another` | fixed | The login page that came instead was taken for a new file: the half that was there was deleted and a page of a few KB came out as finished. Now it stops, says that the link opens a page, and the half waits for a new link |
| Server that stops taking parts for a while | Same test | fixed | It also threw the half away and started again. Now it says so and keeps it |
| Disk full, disk that went away, file in use | `a_file_that_cannot_be_written_is_told_at_once` | fixed | It was treated as a failure of the network: it asked the server again and again, and the words of Windows with a number. Now it stops at once with a plain sentence, and what came is kept |
| Windows takes only a part of a write | Read | fixed | The count of bytes was ignored. Everything is written, or it is an error |
| File that cannot go on (server with no parts) and failed for good | Read, `server_without_ranges` | improved | What came is of no use and stayed on the disk. The room is given back |
| File that changed on a server that gives no tag | `the_date_says_that_the_file_is_another` | fixed | Halves of two versions of the same size could be joined. The date of the file now counts |
| Name when the server gives none | `a_link_without_a_name_still_gives_one` | improved | `/get?id=1` was saved as `get`, that Windows does not open. Now the name comes from the address where the redirects end, or the extension from the kind of file |
| Names from the server | `names_and_plans` | fixed | `COM¹`, `CONIN$` and a space left at the end by the cut were let through. No name leaves the folder |
| Pause, close DarkHub, go on | `pieces_resume_and_checksum`, `what_closing_stopped_goes_on`, `paused_at_the_end_does_not_start_again` | ok | |
| New link for a stopped download | `a_new_link_goes_on_from_where_it_stopped` | ok | |
| Silent server, busy server, no internet | `a_silent_connection_is_left_and_asked_again`, `a_refused_connection_does_not_stop_the_others`, `what_began_waits_for_the_network` | ok, real cable `VM` | |
| Wrong checksum | `pieces_resume_and_checksum` | ok | Nothing is left behind |
| A page came and not the file | `a_page_is_not_the_file` | ok | |
| Damaged list, list of the Electron edition | `a_list_that_cannot_be_read_is_not_replaced`, `electron_list` | ok | |
| Several links pasted, notices together, hours | `links_in_a_pasted_text`, `what_ended_is_told_together`, `names_and_plans` | ok | |

## Kakugan

| Function | How it was tested | Result | What changed |
|---|---|---|---|
| Any change while the disk is slow | `the_window_does_not_wait_for_the_disk` | fixed | The file was written with the state held, and the window waits for the state on every frame: a slow disk froze DarkHub |
| Close the code and ask for another | `a_late_answer_does_not_touch_the_new_code` | fixed | The answer or the failure of the first attempt erased or marked as failed the code of the second. The first attempt also went on asking the service |
| Session, pause while a game is open, resume | `session_and_pause`, `games_that_are_open` | ok | The session is sealed by Windows (DPAPI) |
| Warnings | `warnings_come_once` | ok | |
| Damaged file | `a_file_that_cannot_be_read_is_not_replaced` | ok | |
| Service that answers with something else | `cookies`, `session_and_pause` | ok | |

## Network tools and DNS

| Function | How it was tested | Result | What changed |
|---|---|---|---|
| List of DNS servers | `the_dns_in_use_is_found_in_the_list` | fixed | UncensoredDNS left the list: it does not answer from many networks |
| A server that does not answer | Same test | ok | The reason comes in both languages and says that nothing was changed |
| Set DNS, undo, changes of TCP and adapter | `changes_are_planned_and_reversible`, `reset_protects_what_was_typed_by_hand` | ok, real one `VM` | |
| Latency, loss, route, speed | `the_connection_in_one_word`, `the_hop_that_adds_the_time`, `tests_of_speed_are_kept`, `the_time_nobody_looked_is_a_gap_and_not_a_loss`, `it_stops_asking_when_nobody_looks`, `both_loops_rest_together` | ok | |
| Drops of the week | the 5 tests of `drops.rs` | ok | |
| Ports, names, adapters | `local_echo_and_ports`, `hosts_and_ports`, `dns_packets`, `adapters_match_windows` | ok | |

## Share, screenshots and vault

| Function | How it was tested | Result | What changed |
|---|---|---|---|
| Enlarge a picture with AI, and it cannot be saved | `a_picture_of_the_ai_that_cannot_be_used_is_not_left` | fixed | `<name>_ultra.tmp.png` stayed among the pictures of the person |
| Send a file, a long upload, a link that ends | `upload_to_a_local_server`, `what_changes_is_written_and_how_long_a_link_lasts` | ok | |
| Key of the screenshot, keys that Windows uses | `hotkeys_and_plans`, `records_what_is_pressed`, `the_keys_of_windows_and_the_ones_of_the_user` | ok | |
| Screenshot: areas, formats, drawing | `monitors_and_areas`, `real_screen_and_drawing`, `files_formats_and_sound`, `squares` | ok, window left out `VM` | |
| Damaged history | `a_file_that_cannot_be_read_is_not_replaced` | ok | |
| Send the vault to another PC | `round_trip`, `opens_what_electron_sealed` | fixed | The code that opens the vault came out whole in a debug print of the answer. No place printed it today |
| Who can abuse it on the local network | Read | ok | Neither sharing nor the vault opens a port here; the vault leaves already sealed |

## Hub, extensions and MCP

| Function | How it was tested | Result | What changed |
|---|---|---|---|
| Question before an AI or an extension changes something | `questions_need_a_click` | fixed | "Allow" worked in the instant the question appeared, and a double click also approved the next one, not seen. It now waits 0.8 seconds; "Deny" works at once |
| Notifications of an extension | `notifications_come_one_at_a_time` | fixed | No limit: a script in a loop opened a window and a thread for each. One every 3 seconds for each extension, and the script is told |
| Update a package after an installation that died | `a_change_that_died_does_not_block_the_next` | fixed | "Another installation is running" for ever, until DarkHub was opened again |
| Save a package to a file | Read | fixed | A full disk left the old file cut. It is replaced only when the new one is whole |
| Install and remove | `install_and_remove_put_everything_back`, `a_package_of_electron_is_undone_here` | ok | |
| What no package may touch | `what_no_package_may_touch`, `schema_messages` | ok | |
| Catalogue and its signature | `signed_downloads_from_a_local_server` | ok | |
| Extension: permissions, storage, addresses, files | `bridge`, `frames_cannot_break_out`, `extension_from_a_folder` | ok | |
| Extension in a real browser | `an_extension_in_the_real_browser` (ignored, opens a window) | read only | |
| MCP: protocol and refusals | `protocol_and_refusals` | ok | Listens only on 127.0.0.1, asks for a token and refuses web pages |
| `darkhub://` links | `links_only_open_previews` | ok | |
| Lists shipped, drawings, this PC | `shipped_lists`, `previews_of_what_ships`, `every_package_has_a_drawing`, `this_pc_and_presets` | ok | |

## SSH

| Function | How it was tested | Result | What changed |
|---|---|---|---|
| "Reconnect" on a terminal that was scrolled back | `reading_the_history_while_output_arrives` | fixed | The count of lines went below zero: the panel died, or stopped following the output |
| Small form of the files (new folder, rename) and Enter | Read | fixed | Enter with nothing typed was accepted, although the button was grey |
| First connection, changed key of the server | `host_keys_are_never_accepted_silently` | ok | |
| Password, key, agent, jump server | `logins`, `jump_host_and_terminal`, `a_password_that_worked_is_remembered` | ok, Windows sshd `VM` | |
| Files: send, receive, edit outside, conflicts | `files`, `a_copy_open_outside_does_not_go_over_the_change_of_someone_else`, `names_and_protected_folders`, `text_keeps_its_format` | ok | Names of the server do not leave the folder |
| Tunnels | `tunnels` | ok | 127.0.0.1 unless the person types another address, and then the form warns |
| Terminal: paste, search, history, keys | `history_selection_and_search`, `answers_and_log`, `keys_mouse_and_paste`, `alt_letter_is_typed_once` | ok | |
| Vault | `vault_keeps_secrets_and_a_damaged_one_is_not_replaced`, `reading_never_waits_for_a_change`, `electron_vault_is_imported` | ok | |
| Import of OpenSSH and PuTTY, snippets | `ssh_config`, `sessions_of_putty`, `snippets_cannot_inject` | ok | |

## Pictures

Pages and tabs (`networktools`, `ssh`, `downloads`, `share`, `kakugan`, `presets`) in Portuguese at the normal size and in English at 960x600, opened with nothing saved. The tab of drops was seen only in English, and the terminal tab of SSH not at all (it needs a session). Nothing cut, nothing over another thing, no text of the other language except the plans of Kakugan (below). SSH and Kakugan with real data were not drawn again in this cycle: `ssh::tests::screen` and `pages_draw_and_controls_have_names` cover the drawing. `luluflix`, `juuzou` and `anteiku` were only read.

## Open

- `hub.darkhub.ink` has no address in the DNS (2026-12-30, seen from this PC): the catalogue on the internet never answers. The page says so and shows the packages that come with DarkHub. It is for the owner to put the server on or take the address out.
- The plans of Kakugan (name, lines) come from the service only in Portuguese, also with DarkHub in English.
- A short message of an extension (`toast`) is a notification of Windows and does not ask for the `notifications` permission. `docs/hub/EXTENSIONS.md` says that it shows inside DarkHub. Inside, it would be behind the page of the extension. Now it is at least limited.
- A folder deleted over SFTP stops at the first file that cannot be deleted. It is told, and the rest stays.
- Copies of files of a server opened outside stay in `%TEMP%\DarkHub SSH` if DarkHub is killed.
- The proxy of Windows given by a setup script (PAC) is not followed. A proxy that asks for a password is told, not signed in.
- Level3 (209.244.0.3) is in the DNS list and answers, but its owner does not say that it is for the public.

## Round 2

| Function | How it was tested | Result | What changed |
|---|---|---|---|
| A half when the server answers something else | `a_half_is_kept_when_the_answer_is_another` | fixed | The half was kept only for a page of a site. Any answer that no longer accepts parts deleted it. Now it waits and the reason is said |
| The file changed on the server in the middle | `two_versions_are_not_joined`, `the_date_says_that_the_file_is_another` | fixed | Each piece checks the size and the version (ETag). Before, the start of one version could be joined with the end of another and come out as finished |
| The final address stops working in the middle | `an_address_that_ends_in_the_middle_is_asked_again` | fixed | The address after the redirects was asked until the attempts ended. Now the original link is asked again |
| The disk of the half is unplugged | `a_half_on_a_disk_that_is_away_is_not_forgotten` | fixed | It started again from zero in another folder. Now it says that the disk is away |
| The last step, giving the file its name | `a_name_that_cannot_be_given_keeps_the_file` | fixed | If Windows refused, the item kept a name that was not on the disk. The bytes stay and it can be tried again |
| Waiting for the hours | `what_waits_for_the_hours_can_be_paused` | fixed | It could not be paused |
| Folder chosen with the settings closed | Read | fixed | It was thrown away. Now it is applied |
| 3000 downloads in the list | `a_very_long_list_is_light` (960x600, accents and emoji) | improved | Every line was drawn on every frame. Above 60, only the lines near the screen: 9 lines, 2 ms a frame. The time before was not measured. Pictures with 1200 items in both languages at 960x600: nothing cut |
| SSH, form of keys | `a_secret_does_not_change_its_kind` (both languages, 960x600) | fixed | A password typed, then the kind changed to "command" or "key": what was typed stayed there, in a field that shows it. Now it is cleared |
| SSH, import of OpenSSH with `Include` | `ssh_config` | improved | It says that the other files were not read |
| SSH: vault, connection, SFTP, terminal; what round 1 changed | Read; tests of `ssh::` | ok | No secret in a log or in a debug print |
| Hub, extensions, Kakugan, share, transfer of the vault, network tools, DNS; what round 1 changed | Read; tests of each | ok | Not drawn again in round 2 |

## Cycle 2, 2026-12-31

| Function | How it was tested | Result | What changed |
|---|---|---|---|
| Proxy of Windows (downloads, updates, Susuya, DarkHub services) | `web::tests::the_proxy_of_windows` (a local proxy that refuses with 407) | fixed | On a PC whose internet goes through a proxy set in Windows, everything that DarkHub downloads failed. Now the proxy and its exceptions are read from Windows. A setup script (PAC) is not followed |
| Download, busy server (429, 503) | `a_busy_server_says_how_long_to_wait` | fixed | The time that the server asks for (`Retry-After`) was not read: DarkHub came back early and was refused again. Up to 10 minutes are respected |
| Download, wrong certificate | `a_bad_certificate_in_plain_words`, `bad_certificates_of_the_internet` | fixed | A raw message of Windows. Now: expired, of another address, or of an unknown issuer |
| Download, captive portal (511), proxy with password (407) | same | fixed | Said in words |
| Messages of Windows in this area | `what_is_not_ssh_is_told_in_words` | fixed | "(os error 10061)" at the end of the messages is gone |
| DNS list | Each address asked from this PC; page of each owner | fixed | UncensoredDNS was already out of the list (its addresses do not answer). Hurricane Electric is out: its second address never answered. "Verisign" is now UltraDNS Public, its owner since 2020 |
| Main adapter on an IPv6 only network | `the_way_out_is_found_by_ipv6_too` | fixed | No adapter was the main one, so the page had no adapter to measure or change |
| Drops and history on an IPv6 only network | Read; tests of `drops` | fixed | It was told as no internet. An IPv6 address is tried too |
| Speed test and latency under load, errors | Read; tests of `net` | fixed | The reason came raw, in English |
| Interrupt moderation, power saving of the card, QoS | Microsoft (Network Adapter Performance Tuning), Intel (ITR values: 0.5 to 0.9 ms at most) | ok | The texts are true |
| Flow control, ECN | Same sources; RFC 3168 is TCP | improved | The cards promised more than it is. Flow control: packets may be lost in exchange. ECN: for downloads and sites, almost no game uses TCP |
| Names of the Optimizer cited at the end of Adjustments | Compared with `about.rs` | fixed | They did not exist any more |
| Undo of the adjustments and of DNS | Read; `changes_are_planned_and_reversible` on the pretend Windows | ok | By the GUID of the adapter, read back after it is written |
| Videos: errors | Real yt-dlp 2026.12.12 against 17 local addresses that fail (cut, slow, 401, 407, 429, 5xx, certificate, no answer); `errors_and_sums`, "every failure has its words" | fixed | Server with problems, certificate, proxy or portal and a cut download were "unknown error" |
| Videos: own update, playlist, cookies, partial, names | Read; tests of `ytdlp`, `ytlogin`, `youtube` | ok | |
| SSH, what is not an SSH server, a server that hangs up, old encryption | `what_is_not_ssh_is_told_in_words` | fixed | "Disconnected" or a list of algorithms. Now the port and the block are explained |
| SSH, import of OpenSSH with `Include` | `ssh_config_in_several_files` | fixed | The named files are followed, also `config.d/*` |
| SFTP, tunnels, terminal, serial | Read; tests of `ssh::` | ok | |
| Whole screen that comes out all black | `files_formats_and_sound` (how black is recognized); the message only read | fixed | A black picture was saved with no word (exclusive full screen, protected video). Now it is not saved and the reason is said |
| Kakugan, session that Windows did not seal | Read | fixed | The page warns that the login lasts until DarkHub closes |
| Kakugan with no internet | Read | improved | The real reason is said |
| Server that hangs up in the middle of a download | Local server, picture | fixed | The card said "Peer disconnected". Now: the server closed the connection in the middle |
| Kakugan, session that ended, 960x600 in English | Picture; `a_session_that_ended_fits_in_the_card` | fixed | The last line went out of the card |
| Pictures: Network (every tab but Ports), Downloads with eight failures from a local server, Videos (429, certificate), SSH with servers, Kakugan signed in and out, Susuya | Each one in Portuguese at 1366x820 or in English at 960x600 (Downloads and Kakugan in Portuguese and in English) and looked at | ok | One text of the tunnels was cut and is shorter now. Not drawn: that text and the new line about the Optimizer, after the change |
| LuluFlix, Juuzou, Anteiku | Each site answered by HTTP (200 or 302, 0.1 s); picture of the bar above the site | ok | The site itself does not come out in the picture (it is a window of its own), so it was not seen |

## Cycle 3, second look, 2026-12-31

| Function | How it was tested | Result | What was wrong |
|---|---|---|---|
| Proxy left on by a program that is closed (Fiddler, a VPN, Clash) (`web.rs`, `proxy`) | the test of the proxy, with a port open, closed and `localhost` | fixed | Until 1.2.1 DarkHub went direct and worked; with the new proxy it had no internet at all. One on this PC that nobody answers is ignored (0.4 s) |
| Setting with only `http=` or `socks=` (`proxy_of`) | same test | fixed | The one for `http` was used for `https`, and a SOCKS address as if it were HTTP |
| Addresses of the home network (`downloads.rs`, `near`) | `a_busy_server_says_how_long_to_wait` | fixed | `http://nas/file` went to the proxy |
| `Retry-After` | read and same test: up to 10 min, can be stopped, a date is ignored | ok | |
| SSH `Include` (`vault.rs`, `whole`) | `ssh_config_in_several_files`: a file that includes itself, `*`, `~`, names with spaces | fixed | `Include *` in a folder with several files read them over and over, more at each level. Folders and files over 1 MB are skipped |
| Import of SSH servers and of the Electron edition | read | ok | |
| Shares, pictures, connection drops, Kakugan, DNS and adapter | the whole diff read | ok | |
| Tests that write outside their folder (`lib.rs`, `home`) | list of Downloads, Pictures, Documents, Desktop and `.ssh` before and after the tests: none of 2843 files changed | fixed | The defaults of downloads, shares and SSH came from the real folder of the person. In tests that folder is the temporary one |

Open: a proxy that refuses `CONNECT` to port 80 fails for plain `http`; automatic configuration (PAC) is not read, as before; a proxy of the network that is off stops DarkHub as it stops the browsers.

## VM

In the test VM, as administrator, with the test program of `cargo test -p dh_network --no-run`, run as `<test>.exe <name> --exact --ignored --nocapture`.

1. `net::tests::vm_dns_and_tweaks_go_and_come_back`: DNS and each change of the adapter are applied, read back from Windows and undone.
2. `net::tests::vm_records_of_the_previous_version_and_of_the_optimizer`: what an older version saved can be undone.
3. `net::tests::vm_repairs`: clear the DNS cache, renew the address, reset the network.
4. `downloads::tests::vm_a_real_download_survives_a_dead_network`: the network is taken away in the middle and comes back.
5. `shot::tests::vm_a_window_stays_out_of_the_picture`.
6. `hub::import::tests::vm_a_service_of_electron_goes_back`.
7. `ssh::tests::vm_windows_sshd`: with the OpenSSH server of Windows on and a local user `dhssh`, its password in `DH_SSH_PASS`.
8. By hand, disk really full: a small disk (200 MB) as the folder of Downloads, a file of 150 MB coming, then fill the rest with `fsutil file createnew`. The download stops with "The disk is full. Free some space and try again.", and goes on from the same point after room is made.
9. By hand, DNS that does not answer: `New-NetFirewallRule -DisplayName dhtest -Direction Outbound -RemoteAddress 9.9.9.9,149.112.112.112 -Action Block`, then click Quad9 in Network, DNS. It is refused saying that nothing changed, and `ipconfig /all` shows the DNS from before. Then `Remove-NetFirewallRule -DisplayName dhtest`.
10. By hand, network with only IPv6: `Disable-NetAdapterBinding -Name <adapter> -ComponentID ms_tcpip` on a network that gives IPv6. The Network page still marks the main adapter and the history does not say that the internet is out. `Enable-NetAdapterBinding` puts it back.
11. By hand, proxy: Settings, Network, Proxy, manual `127.0.0.1:9` and a new download. It downloads all the same (cycle 3: a proxy on this PC that does not answer is ignored). With the address of another PC that is off, it says that the proxy did not answer. Turn the proxy off.
12. By hand, black picture: a game in exclusive full screen, capture of the whole screen. No black file, and the reason on the screen.

## Ideas for the owner

- A download whose link expired could show "Change the link" on its card. Today it is in the menu of the item.
- The DNS page could mark the two fastest servers of the list after it measures all.

## Added by the coordinator

| Function | How it was tested | Result | What changed |
|---|---|---|---|
| List of installed packages (`Hub::write`) | `the_list_is_free_while_it_is_written` | fixed | The window does not wait for the disk while the list is saved |
