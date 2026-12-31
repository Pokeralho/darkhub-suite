# media: converter, metadata, text from pictures, YouTube, text editor, summarizer (`rust/crates/media`)

Round 1, 2026-12-30. "Test" names a test in `rust/crates/media/src`. "By hand" means that the problem was seen with the real ffmpeg, ExifTool, 7-Zip or LibreOffice outside of DarkHub before the change; the new tests were written together with the fixes and were not run against the old code, except where it says "failed before". All samples were made for this, in temporary folders. No sound, no window, no download, no login.

## Converter: videos and sound (`media.rs`)

| Function | How it was tested | Result | What changed |
|---|---|---|---|
| A video of a phone, filmed standing | by hand; test `a_video_of_a_phone_stands` (10 formats, with the graphics card, without it and at 180p) | fixed | With the NVIDIA card doing everything the video came out lying down, and it said "Done". A turned video is copied only to MP4, MOV and MKV, which write that it is turned; the others are encoded standing |
| Sound of six speakers | by hand; test `surround_and_studio_sound` | fixed | Opus and WMA refused the usual 5.1 of films, and the file failed. Opus keeps the six speakers, at 384 kbps; WMA, MP3 and AVI go in stereo |
| Recordings of 24 bits and 96 kHz | same test | fixed | WAV and AIFF came out with 16 bits without a word. WMA does not take 96 kHz: goes to 48 |
| Names of the song, from OGG and Opus | by hand; test `surround_and_studio_sound` | fixed | Title and artist were lost on the way to MP3, M4A and FLAC |
| A cover that has no place in the format | test `every_format_works` | improved | Was lost without a word in OGG, Opus, WAV and others: the list says it now |
| A file that is cut short | by hand; test `a_file_that_ends_too_soon_is_told` | fixed | Half of a video came out as "Done". Now it says how much came: "3:10 of 10:00" |
| Copy without encoding that the format refuses | read only | improved | Tries once more, encoding |
| Subtitles that do not fit in MKV | read only | improved | Counted as lost, and said |
| DVD and other videos with pixels that are not square, to GIF | by hand; test `a_file_that_ends_too_soon_is_told` | fixed | The GIF came out squashed |
| "1080p" of a standing video | test `a_video_of_a_phone_stands` | fixed | Took the height for the size: a phone video came out at 607x1080. It is the shorter side |
| Every format, with and without the card | test `every_format_works` | ok | |
| Video for a chat | tests `a_video_for_a_chat_never_passes_the_limit`, `reads_and_plans` | ok | |
| HDR to a common screen | test `hdr_becomes_the_colours_of_a_common_screen` | ok | |
| Picture of a video in the list | test `a_video_of_a_phone_stands` (failed before) | fixed | FLV shorter than two seconds had no picture |
| Stop in the middle | test `a_stopped_video_leaves_nothing` | ok | The queue ends, ffmpeg goes away, the folder stays empty, the original is the same byte by byte |
| Original in use by another program, destination that is not a folder | same test | ok | Said in plain words, nothing left behind |

## Converter: pictures (`img.rs`, `heif.rs`)

| Function | How it was tested | Result | What changed |
|---|---|---|---|
| Animated GIF, WebP or PNG to a format that stands still | test `what_a_picture_loses_is_said` | improved | Only the first picture came, without a word: now it is said. Animated PNG is read as one |
| "Fit in" with a picture that is smaller | same test | fixed | It was made bigger, and blurred. The option says so too |
| Names with `%`, as `foto%03d.tga` | by hand; same test | fixed | ffmpeg took them for a series of files and failed |
| WebP wider than 16383 | same test (failed before) | fixed | The error was of the encoder, in English. Now it says that the picture is too large and where to make it smaller |
| RAW of a camera in a folder with other letters (Japanese, emoji) | by hand | fixed | The program that reads RAW cannot open them. Goes through a temporary folder |
| "Keep metadata" | read only | improved | The switch was shown for formats that cannot keep any, and did nothing there |
| Every format, sizes, rotation, SVG, animation | tests `every_output_opens_again`, `sizes_rotation_svg_animation` | ok | |
| Scans of several pages | test `every_page_of_a_scan` | ok | |
| HEIC, broken and in tiles | tests `broken_containers_never_panic`, `tiles_come_together` | ok | |

## Converter: archives and the queue (`converter.rs`, `tool.rs`)

| Function | How it was tested | Result | What changed |
|---|---|---|---|
| Extract | by hand; test `archives_of_other_programs` (7z, tar, xz, bz2, names in Russian, Japanese and emoji) | fixed | The `tar` of Windows garbled names and refused several archives. The 7-Zip that comes with DarkHub opens them |
| Archive with a password, damaged, cut short | same test | fixed | Says which: it asks for a password, or it is damaged, instead of the text of the program |
| Archive of Linux with links | same test | fixed | Failed whole without administrator. The files come and the list says that the links stayed out |
| Progress of compress and extract | test `archives_of_other_programs` (the reading of it) | improved | Had none: a big folder looked stuck |
| Name of the archive of a folder "Projeto 1.2" | test `archives_go_and_come_back` | fixed | Was "Projeto 1.zip" |
| Same name already there | tests `a_queue_never_replaces_and_survives_a_bad_file`, `names_never_collide` | fixed | "FOTO.png" and "foto.png" are one name for Windows, and were taken for two in the same queue. Also with accents (that part read only) |
| Path of more than 260 letters | test `a_very_long_place` | fixed | The result could not be put in its place |
| `.ts` of TypeScript | test `typescript_is_not_a_video` | fixed | Was taken for a video and failed. Goes with the other files |
| Mark of the internet | test `the_mark_of_the_internet_goes_along` | ok | |
| Mixed queue, a bad file in the middle, the whole screen | tests `a_mixed_queue_is_sorted_by_itself`, `a_queue_never_replaces_and_survives_a_bad_file`, `screen_converts` | ok | |
| Disk full, file in use | read only | improved | Own sentences, with what to do |
| Leftovers of a DarkHub that was closed by force | test `leftovers_go_and_the_rest_stays` | ok | Folders of the converter go at the next start |

## Converter: documents (`docs.rs`, `pdf.rs`)

| Function | How it was tested | Result | What changed |
|---|---|---|---|
| CSV to a spreadsheet | by hand; tests `data_goes_and_comes_back`, `every_route_works` | fixed | `01310` became 1310, a number of 20 digits lost the last ones and +55 lost the plus. Columns with such codes stay as text; values and dates are still numbers |
| Document of Office with a password | test `a_document_with_a_password_says_so` | improved | Said only that LibreOffice could not open it. Tested with the signs of such files, not with one made by Office |
| Text of a PDF | by hand; test `words_cut_at_the_end_of_a_line` | fixed | A word cut at the end of a line kept the hyphen: "docu-mento". Also in Text from pictures and in the summarizer |
| Every route between formats | test `every_route_works` | ok | |
| Alike names, two sheets, broken JSON | tests `alike_names_go_apart`, `every_route_works` | ok | |
| Pages do not reach the internet | tests `pages_are_harmless_and_readable`, `prints_only_what_the_page_may_use` | ok | |

## Metadata (`meta.rs`, `metadata.rs`, `kind.rs`)

| Function | How it was tested | Result | What changed |
|---|---|---|---|
| Remove personal data from a video of a camera | by hand; test `nothing_is_lost_without_a_word` | fixed | GoPro and some phones write the place in a track of its own. It stayed in the file after "Remove", which said that all was clean. It is found, shown as GPS and removed |
| Clean an MKV with fonts for its subtitles | same test | fixed | Always failed |
| Languages of the tracks when cleaning | same test | fixed | Were lost: a film with two languages had two unnamed tracks |
| Edit the title of a song that has stars or links | same test | improved | ffmpeg does not carry the rating nor the page of the artist. They still go, and now the page names what was lost |
| Tracks that cannot be written | same test | improved | Went broken into the new file. Stay out, and it is said |
| MP4 that is a MOV inside | same test (failed before) | fixed | Could not be edited nor cleaned, with the message "QuickTime MOV -> MP4" |
| A value that ExifTool does not take | by hand; test `a_value_that_was_not_taken` | fixed | Said that it was saved and checked, with the old value still there |
| RAW of Canon CR3, Olympus, Panasonic, Fujifilm; AAC; text in UTF-16 | test `detection` (the last one failed before) | fixed | CR3 was taken for a video, and ffmpeg would have written over it |
| Many files at once | test `the_same_change_in_many_files_never_overwrites` | improved | The list looked for each file from the start: slow with thousands |
| A folder instead of a file | read only | improved | Has its sentence |
| Pictures, sound, video and Office documents | tests `picture_in_place`, `sound`, `video`, `office`, `dates` | ok | The original is only replaced by a file that was read back and checked |
| The only copy left | test `the_only_copy_left_is_not_removed` | ok | |
| DarkHub closed by force while it writes | test `an_unfinished_file_goes_at_the_next_start` | fixed in round 2 | A `.dhmeta-` file stayed beside the original, which is whole. It is removed at the next start |

## Text from pictures (`ocr.rs`, `recognize.rs`, `region.rs`, `tesseract.rs`)

| Function | How it was tested | Result | What changed |
|---|---|---|---|
| A very tall picture, as a whole conversation in one strip | test `a_very_tall_strip_is_read_whole` (720 x 16200, 270 lines) | fixed | Was made so small to fit that it could not be read. It is read in pieces, cut where nothing is written, and each word keeps its place |
| Same with Tesseract | read only | improved | Same pieces; not tested because its languages would have to be downloaded |
| Light, dark, small, tables, columns | tests `reads_light_dark_small_and_tables`, `a_table_is_seen_and_an_article_stays_in_columns`, `words_find_their_place_and_letters_without_spaces_stay_together` | ok | |
| Corrected text, search in the picture, several pages | tests `a_corrected_text_is_not_lost`, `a_word_of_the_picture_is_found_in_the_text`, `a_scan_of_several_pages_is_one_text` | ok | |
| Piece of the screen | test `selection_and_pixels` | VM | Only the arithmetic is tested: choosing it with the mouse opens a window over the screen |
| Changed program | test `a_changed_file_never_runs` | ok | |

## YouTube (`youtube.rs`, `ytdlp.rs`, `ytlogin.rs`)

| Function | How it was tested | Result | What changed |
|---|---|---|---|
| Folder of the downloads | test `errors_and_sums` | fixed | Was always `C:\Users\<name>\Downloads`, also for who moved it to another disk |
| Turn a very long video into MP3 | read only | fixed | ffmpeg is silent while it works, and after five minutes DarkHub took it for stuck and stopped it. Three hours now; a site that does not answer is still dropped by yt-dlp itself |
| The site refuses (403) | test `errors_and_sums` | improved | Says what to do; every failure has its own sentence (test) |
| Addresses, playlists, part of a video, names, progress | tests `urls`, `a_video_inside_a_playlist`, `a_part_of_the_video`, `names_tell_downloads_apart`, `progress_never_goes_back`, `arguments` | ok | |
| Session of the login | tests `only_google_and_youtube`, `session_is_locked_lent_renewed_and_forgotten` | ok | With a made up session |
| A real download, a real login | not run | VM | Needs the internet |

## Text editor (`texteditor.rs`, `coderun.rs`, `colours.rs`, `textfile.rs`)

| Function | How it was tested | Result | What changed |
|---|---|---|---|
| Save in a file that is read-only, in use or protected | read only | improved | Showed "os error 5". Says why, and to use Save as |
| A folder dropped on it | read only | improved | Has its sentence |
| Open, edit, save, every encoding | tests `open_edit_save_keeps_the_bytes`, `every_encoding_comes_back_the_same`, `save_as_is_not_save`, `save_takes_letters_typed_in_the_same_frame` | ok | |
| Tabs, closing with text not saved | tests `tabs_close_and_each_one_keeps_its_output`, `text_that_could_not_be_kept_makes_closing_ask` | ok | |
| Find and replace, undo | tests `find_and_replace`, `a_replacement_is_undone` | ok | |
| Run a program | test `examples_run_in_every_installed_language` | ok | |

## Summarizer (`summarizer.rs`)

| Function | How it was tested | Result | What changed |
|---|---|---|---|
| Subtitles (SRT) | test `a_word_document_gives_its_paragraphs` | fixed | Numbers and times entered in the summary as if they were said |
| Choice of the sentences, text that was replaced, Word | tests `splits_like_a_reader`, `keeps_what_matters_in_order`, `the_summary_follows_the_text_and_a_replaced_text_comes_back`, `a_word_document_gives_its_paragraphs` | ok | |

## Pictures looked at

The first opening of the six pages at 960x600 in Portuguese; YouTube also in English; and the queue of the converter with four files (a standing video with a long name, FLV, CSV, TypeScript). Nothing cut or out of place. The new orange line of a result that lost something was not seen in a picture, only its text in the code.

## For the `VM`, or for a person

1. YouTube, with internet: a video in Full HD, the same as MP3, a playlist of three, and Stop in the middle of one. Each ends in the folder of the downloads, and after Stop no `yt-dlp.exe` nor `ffmpeg.exe` stays in the Task Manager.
2. Text from pictures, "Capture the screen": with two monitors of different scale, choose a piece on the second one. The text is of that piece.
3. A real document of Word with a password, to PDF: it says that it asks for a password.
4. A real video of a GoPro or of a DJI with the place on: Metadata shows GPS, "Remove" takes it away, and the video still plays.
5. End DarkHub in the Task Manager in the middle of a long video, open it again: the hidden folder `.darkhub-...` beside the result is gone, and no `ffmpeg.exe` is running.

## Round 2

The whole diff of round 1 was read again, and what it had marked `read only` or `open` was looked at. Tests: `cargo test -p dh_media --lib`, 99 pass, 2 are ignored (one needs the internet, the other a folder of samples).

| Function | How it was tested | Result | What changed |
|---|---|---|---|
| Metadata and text editor: DarkHub ended while it writes | `an_unfinished_file_goes_at_the_next_start` | fixed | The `.dhmeta-` file is written down like the folders of the converter, and goes at the next start. It stays when the original is not there, because it may be the only copy. The editor used `<file>.dh-new`, which nobody removed: now it is the same thing |
| Metadata and text editor: a path over 260 letters | `meta::tests::a_very_long_place` (JPEG and MP3, 330 letters, name of 240, emoji) | fixed | "The system cannot find the path": the file could be read but never saved |
| Metadata of a WAV with marks, loops or notes of a recorder | `the_marks_of_a_recording` | fixed | They went away in silence, and the backup was the only copy. Now the page says which parts the file did not keep, as it does for songs and videos |
| Save over a file that another program has open | `a_file_in_use` (metadata and editor, two ways of having it open) | improved | The original was always safe, but the sentence made for this case never came, because the error had no number. That part is from reading: the test was written with the fix. Metadata also has its own sentences for a file in use and a full disk; the full disk was not tested |
| Extract: two names that differ only in capitals ("Makefile", "makefile") | `archives_of_other_programs`, and 7-Zip by hand | fixed | The second replaced the first in silence. It now gets another name |
| Extract: `.gz` or `.tar.gz` with something after its end | the same test, and by hand | fixed | "Damaged or incomplete", with everything already extracted. One that is really cut is still refused |
| Extract: names that Windows does not accept (`a:b`, `con`, `../up`, a point at the end), data after a ZIP, 7z or TAR, an empty ZIP, a damaged one | by hand, with the 7-Zip of DarkHub | ok | Nothing leaves the folder, and the damaged one is refused |
| Metadata of a damaged video or song | by hand with ffmpeg, seven formats, cut, with zeros or with noise | ok | The new file has the same length as the damaged one: nothing else is cut |
| Diffs of `media.rs`, `img.rs`, `pdf.rs`, `recognize.rs`, `youtube.rs`, `ytdlp.rs`, `summarizer.rs` | read only | ok | Nothing found |
| CSV with more than about 4,000 columns of codes (postal codes, cards), to a sheet | read only | open | The order to LibreOffice would pass the limit of Windows and fail with an error; the original is not touched. Nobody was seen with such a file |
| Orange line of a result that lost something | read only | open | Still not seen in a picture: `--shot` cannot convert a file |

## Ideas for the owner

- Edit MP3 without ffmpeg, so that the stars and the links of a song stay. Now the page only says that they were lost.
- "Remove" of a photo with an HDR gain map (new iPhones and Pixels) may leave it without HDR. Not checked: there was no such photo to test.

## Cycle 2, 2026-12-31

Over 1.2.1. What rounds 1 and 2 proved was not repeated: this looked at `open`, at `read only`, at the ideas that were certain, at wrong input, and at every page in pictures. The YouTube pages belong to another area in this cycle.

| Function | How it was tested | Result | What changed |
|---|---|---|---|
| Converter: files that are empty, cut in half or full of noise, 14 kinds of picture, GIF, JPEG XL, 11 of video, 10 of sound, 10 of document, ZIP and TAR.GZ | `strange_files`; the table of what each one answered was read line by line | fixed | Most damaged pictures, several sounds and videos and all damaged Office files showed the raw text of ffmpeg or LibreOffice ("Decode error rate 1 exceeds maximum", "source file could not be loaded"). They now say that the file is damaged |
| Converter: a DOCX, XLSX, ODT or RTF whose inside is not a document | same test: 20 KB of noise gave a PDF of 626 KB and "Done" | fixed | LibreOffice printed the bytes as text. Now it fails, with a sentence. An empty one (what "New document" of Windows may make) still gives an empty page |
| Converter: a video with a side under 128 pixels (sticker) to WebM or AV1, without a card that makes AV1 | `a_very_long_place` (64x48); each size by hand with ffmpeg | fixed | Failed always: the encoder was asked for four tiles, and refuses it on so small a picture |
| Converter: names of 251 letters, folder deeper than 260 | `a_very_long_place` (sound, video, document), `names_never_collide` | fixed | The result failed with "os error 123" when the new name passed the 255 letters of Windows. The name is cut to fit |
| Converter: CSV with the other decimal mark, and the line `sep=;` of Excel | `data_goes_and_comes_back` | fixed | "1,5" in a Windows that uses points (and the other way) became text or another number, and `sep=;` became a line of the sheet |
| Converter: CSV with more columns of codes than the order to LibreOffice takes | `every_route_works` | fixed | Was `open`. Says so, and to split the file |
| Converter: JSON or YAML with an error | `every_route_works`, `strange_files` | improved | Says the line and the column in the language of the app |
| Converter and text from pictures: a PDF with one damaged page | read with the change | improved | Showed "PDF: 3". Says which page. No real damaged PDF of this kind was found to try |
| Errors of Windows (full disk, file in use, denied) in a Windows of any language | `errors_in_the_words_of_this_windows` | fixed | Some programs give only the words and not the number, so the sentences of DarkHub came only in English and Portuguese |
| Stop in a queue of documents, compress, extract | `a_stopped_queue_of_documents_and_archives` (157 MB, five orders) | ok | What was ready stays, nothing else is left |
| Text editor: file changed, or gone, while open | `a_file_that_changes_outside` | improved | Was an idea for the owner. Without edits it is read again by itself; with edits it asks; a file that is gone counts as not saved |
| Text editor: Tab in a text that uses tabs | same test | fixed | Put spaces between lines with tabs |
| Text editor: large texts | `how_long_a_large_text_takes` (ignored; prints the times) | ok | 5 MB in lines: opens in 0.06 s, 8 ms a frame, a letter 0.06 to 0.08 s |
| Text editor: one single line of 4.8 MB (a minified file) | same test | open | Opens in 1.4 s, but each frame takes 0.2 to 0.3 s and a letter 1.3 s. Slow, not frozen. Breaking the line only for the eyes would solve it, and is work for an owner's choice |
| Summarizer: Word documents with text boxes and stops of the ruler | `a_word_document_gives_its_paragraphs` | fixed | The text of a box came twice, and the paragraph began with tabs that are not there |
| Metadata, text from pictures, HEIC, notes of code | read only over the tests of rounds 1 and 2, which pass | ok | Nothing found. Not read again: the last part of `ocr.rs`, and `metadata.rs` from line 700 |
| Pictures: converter (four mixed files), metadata (a photo with GPS), text from a picture, text editor (JSON), summarizer, YouTube | `--shot`, Portuguese 1366x820 and English 960x600 | ok | Nothing cut, covered or in the wrong language |

Tests on the final code: `cargo test -p dh_media --lib`, 103 pass, 3 are ignored; `strange_files` and `a_very_long_place` also pass alone.

Still `open`: a JPEG, JPEG XL or QOI cut in half converts with the lower part gray and no warning; sound and video that do not say their own length (TS, MPG, OGV, WAV, MP3) also give no warning when cut. The orange line of a result that lost something was not seen in a picture.

**VM.** The five steps above, and one more: 6. A full disk. As administrator make a VHD of 60 MB with a letter, fill it until 2 MB are left, and choose it as the folder of the results: convert a video, compress a folder of 20 MB, extract a ZIP of 20 MB, and save a text of 5 MB with the text editor. Each says that the disk is full, nothing is left on the VHD, and the original text is whole.

## Cycle 3, second look, 2026-12-31

The diff of cycle 2 was read line by line, and its `open` points were taken up. "Broken on purpose" means: in a copy of the project outside the tree, the line was undone and the test named here failed.

| Function | How it was tested | Result | What changed |
|---|---|---|---|
| Converter: a video or song cut before its end that says no length, or a wrong one | `a_file_that_ends_too_soon_is_told`: each of 16 formats whole and cut in half, made by the ffmpeg of DarkHub | fixed | TS, M2TS, MPG, OGV, OGG, OPUS, AVI, WMV, WMA, WAV, MP3 and AIFF came out short and "Done". The size that the file says, the last piece of it, or where the sound ended now give the orange line. A whole WAV of a program that never wrote its size gives no false warning (in the test) |
| Converter: a JPEG, JPEG XL or QOI cut in half | `what_a_picture_loses_is_said`; broken on purpose | fixed | The picture still comes, with the orange line. A whole JPEG that only lacks the mark of its end, as some cameras write, gives no warning |
| The orange line | A picture of the page with three results that lost something (sound cut, video cut, animation), five sizes, both languages, drawn by a temporary test that was removed | ok | Seen: "O arquivo original está incompleto: falta o fim dele." Nothing cut |
| Text editor: one line of 4.8 MB | `how_long_a_large_text_takes`, before and after; `a_very_long_line_is_folded`; a picture | fixed | A frame took 0.2 to 0.3 s and now takes 2 to 3 ms. The line is folded only on the screen: the text and the numbers of the lines are the same. Opening takes 1.3 s and a letter 1 s, as before |
| Text editor: save in a file that is read-only or in use, a folder dropped on it | `open_edit_save_keeps_the_bytes`, with these three cases (were `read only`) | ok | The file and the text stay, and the message says to use Save as |
| Text editor: a file changed outside, with edits here | `a_file_that_changes_outside`; broken on purpose | fixed (test) | The edits are never replaced: two guards see to it, and either one alone is enough. The second, for letters typed while the file is being read again, had no test: now it has |
| Names that exist, or are too long | `a_queue_never_replaces_and_survives_a_bad_file` and others; broken on purpose | ok | |
| A DOCX or XLSX whose inside is noise | `strange_files` | ok | |
| An XLS of Excel 2, which programs of shops still write, to CSV | one more case in `every_route_works` | ok | |
| End of `ocr.rs` and `metadata.rs` from line 690 | read only | ok | Nothing found |

Open: an EXR cut in half (ffmpeg says nothing), an MP3 without the header of its length, a bare AAC or AC3: nothing in the file tells that it is cut.

Tests on the final code: `cargo test -p dh_media --lib`, 104 pass, 3 are ignored.
