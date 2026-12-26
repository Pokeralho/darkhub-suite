# DarkHub "Eclipse" design system

> This file is the design of the Electron edition (0.9). The native edition (`rust/`, 1.0) follows the "Screen" part of
> [rust/PORTING.md](../rust/PORTING.md): same mark and colours, its own icons and shapes, one tint per section.

DarkHub is a Windows power tool (Operate mode): people come to finish a task fast. Beauty lives in precision, not decoration. The identity comes from the brand mark, a ring of light around a dark body with one bead on its thinnest point: **near-black graphite, one ivory light, round geometry, mono numerals, and colour only when it means something.**

The mark is drawn once, in `scripts/brand-icons.mjs` (run it to rebuild every icon; SVGs in `docs/brand/`) and as `DarkHubMark` in `src/components/icons`. `<EclipseGauge>` uses it as a dial: the bead shows the value. Use it once per screen at most.

## Foundations (already global, do not re-declare)

- **Palette** (`src/style.css`): Tailwind palettes are remapped.
  - `zinc-*` = Graphite neutrals: `950` page, `900` raised, `800` borders.
  - `blue-*` = Corona, the ivory light and the only accent. Fills from 300 to 500 take dark text (`text-zinc-950`), never white. `indigo`, `violet`, `purple`, `sky` and `cyan` alias to it, but **write `blue-*` in new code**.
  - Semantic colours stay meaningful: `emerald` = ok/success, `amber` = warning, `red`/`rose` = error/destructive. Never use them as decoration or for a neutral primary action.
- **Type:** Red Hat Text (UI), Red Hat Display (`font-display`, already on `h1`/`h2`/`dh-section-title`) and Red Hat Mono (`font-mono`, tabular figures) for every number, path, ID, version or technical tag.
- **Radius:** one scale: `rounded-md` (8) for controls, `rounded-lg` (10) for small blocks, `rounded-xl` (14) for cards/panels. No `rounded-2xl`/`3xl` and no pills except true status dots.
- **Motion:** 150 to 220 ms, `ease-out` curve (`--ease-out`). Buttons already press to `scale(.97)` globally. Pages fade-slide in once (`.dh-page`). Nothing loops except real progress/loading indicators. Respect `prefers-reduced-motion`.
- **Icons:** only `src/components/icons` (custom Eclipse set). Never import an icon library. `size={16}` in UI, `14` inline with text, `18`-`20` for a page-level glyph. Colour `text-zinc-400/500`, `text-blue-300` when active/selected.
- **Native controls** (checkbox, radio, select, range) are styled globally: do not add `accent-*` or custom checkbox CSS.

## Component vocabulary (CSS classes in `src/style.css`, React in `src/components/ui`)

| Need | Use |
|---|---|
| Page title + context + actions | `<PageHeader title subtitle actions>` from `src/components/ui/PageHeader` |
| Card / panel | `dh-card p-4` (or `p-5`) |
| Section heading inside a page | `<h2 className="dh-section-title">` sentence case + optional `<p className="dh-help">` under it |
| Field label / helper | `dh-label` / `dh-help` |
| Buttons | `dh-btn` (secondary, outlined) · `dh-btn dh-btn-primary` (ivory, the ONE main action of a view) · `dh-btn dh-btn-accent` (ivory tint, for "apply/run" when a primary already exists) · `dh-btn dh-btn-danger` (destructive) · `dh-btn dh-btn-ghost` · add `dh-btn-sm` for compact |
| Text input / select | `dh-input` (+ `w-full`) |
| Technical tag | `<span className="dh-tag">DXGI</span>`, mono, no box, lowercase or the real casing |
| Status | small coloured text, or a 6px dot **only for a real live state** |

## Rules (what makes it look designed, not generated)

1. **No icon chips.** Remove `p-1.5 bg-X-500/10 border border-X-500/20 rounded` boxes around icons; render the icon bare in `text-zinc-400` (or the semantic colour when it encodes state).
2. **No uppercase headings or eyebrows.** Replace `uppercase tracking-wider` section titles with `dh-section-title` in sentence case. Small tables and column headers may use `text-[11px] text-zinc-500`, still not uppercase.
3. **No hype pills.** Badges like `AI FRAME GEN`, `CHART`, `FREE UP`, `AUDIT`, `NEW`, `PRO` go away or become a quiet `dh-tag` when they carry real technical info.
4. **One primary action per view.** Use `dh-btn-primary` for that one; everything else is `dh-btn`/ghost. Red is only for destructive actions.
5. **No rainbow.** One accent. Per-card colours (green card, amber card, purple card) are banned; differences come from layout and copy.
6. **Hierarchy by weight and space, not size.** Page title 25px semibold; section 14.5px semibold; body 12.5-13px; meta 11-12px. Line length for prose ≤ 75ch.
7. **Group with space and hairlines** (`divide-y divide-zinc-800/80`, `border-zinc-800/80`). A card only when it groups a real unit. Do not nest cards inside cards more than once.
8. **Every async view has loading, empty and error states.** Loading = skeleton blocks (`bg-zinc-900 animate-pulse`) shaped like the content, not a lone spinner. Empty = one sentence + the action that fills it. Error = inline, red text, with retry.
9. **Numbers in `font-mono`**, units dimmer (`text-zinc-500`).
10. **No em dash (—) in UI copy.** No emoji. No fake data or always-green status indicators.
11. **Density:** controls 32px tall (28 compact), 12-16px gaps, page padding from the shell. Do not add page-level `p-*`/`max-w` wrappers that fight the shell; use `max-w-6xl` only for reading-heavy pages.

## Do not change

Behaviour, IPC calls, state logic, i18n keys or copy meaning. Visual layer only, unless a state (loading/empty/error) is missing.
