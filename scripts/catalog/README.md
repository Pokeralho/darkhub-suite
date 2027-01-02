# Catalogue of the Post Install Hub

To add a program:

1. In `rust/crates/system/assets/apps.json`, add `id`, `name` and `desc` (Portuguese, up to about 60 characters) to its category. The id is winget's, with the exact letters (`winget search`).
2. In `rust/core/assets/i18n/pt-BR.json` and `en-US.json`, add `app.desc.<id>`.
3. `python3 scripts/catalog/icons.py --sheet <folder>` (needs Pillow; SVG sources need Node with playwright). Look at the sheets: wrong, generic or invisible icons are common.
4. No icon, or a bad one: add the id to `overrides.json`. The picture comes from the program's own site or repository, or from Wikimedia Commons.
5. `python3 scripts/catalog/check.py`. The `Catalog` workflow runs it too, on pull requests and weekly.

If Windows lists the program under another name, or the name ends in a version number, add it to `CALLED` in `rust/crates/system/src/setup.rs`.

`overrides.json`, per id: `url` (the source); `file` (a picture kept in this folder, used instead of downloading, with `url` saying where it came from); `note` (licence or rights); `plate` (colour of a rounded square behind a dark mark); `clear` (true: a white background becomes transparent); `crop` ([left, top, right, bottom] of the source).

`icons.py` keeps an icon that is already in the package while its override does not change (a dead link does not break an old program); `--refresh` downloads all of them again.

The icons are the logos and trademarks of their makers, used only to identify each program. `app-icons.json` records where each one came from.
