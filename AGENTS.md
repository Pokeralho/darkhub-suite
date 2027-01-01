# Instructions for AI agents (Claude Code and others)

DarkHub Suite is an open-source (GPL-3.0) Windows optimizer built with Electron 41, React 19, Vite, TypeScript and
Tailwind 4. Most people who open this repository with an AI agent want one of two things. Find yours below and follow
it exactly.

---

## A. Create or change a DarkHub package (module or preset)

A package is a JSON file (`<id>.darkhub.json`) that describes Windows changes as data. You do **not** need to touch the
app's code for this.

1. Read [docs/hub/README.md](docs/hub/README.md) completely. It is the specification.
2. Look up built-in tweaks in [docs/hub/BUILTIN.md](docs/hub/BUILTIN.md) and prefer `{ "use": "darkhub:tweak:<id>" }`
   over raw registry items whenever one does the job.
3. Start from a file in [docs/hub/examples/](docs/hub/examples/). Keep `"$schema": "https://darkhub.ink/schema/v1.json"`
   and `"schemaVersion": 1`.
4. Save the package as `docs/hub/examples/<id>.darkhub.json` unless the user asked for another place.
5. Validate and iterate until it passes:
   ```
   npm run hub:validate -- docs/hub/examples/<id>.darkhub.json
   ```
   The output lists each error with its location (e.g. `items.3: falta o campo "value"`), or a plain-language summary
   of every change when the file is valid. Show the user that summary.
6. Tell the user how to try it: DarkHub Suite → **Presets e módulos** → **Abrir arquivo**. DarkHub shows the current
   and the new value of every item before installing, and removing the package restores everything.

Rules you must follow for packages:

- Never try to work around the security rules in docs/hub/README.md §5 (Defender, UAC, firewall, Windows Update,
  startup programs, services written through the registry, and so on). If the user asks for something on that list,
  explain that community packages cannot do it and why.
- No scripts, programs or downloads: packages have no item type for them, and none should be invented.
- Every item gets a `note` unless it is self-explanatory. Never promise FPS numbers; use `expects` only for metrics the
  benchmark measures.
- `id` is `<github-user-lowercase>.<name>`; ask the user for their GitHub user if you do not know it.
- In JSON, every backslash in a registry path or task path is written twice.
- Give `name` and `description` in both `pt-BR` and `en-US` when you can.

## B. Change the application itself

1. Read [CLAUDE.md](CLAUDE.md) (project rules, in Portuguese) and [CONTRIBUTING.md](CONTRIBUTING.md).
2. Locate code with the map instead of scanning the tree: `npm run map:find -- <term>` and
   [docs/PROJECT_MAP.md](docs/PROJECT_MAP.md).
3. Every new feature goes: service → IPC handler → `electron/preload.js` + `src/global.d.ts` → screen → i18n (pt-BR
   and en-US) → test.
4. Before finishing: `npx tsc --noEmit -p .`, `npx vitest run`, and `npm run map`. When you change the built-in tweaks
   in `electron/services/optimizer/DeepTweaksEngine.js`, run `npm run hub:docs` to regenerate docs/hub/BUILTIN.md.
5. Embedded PowerShell must be escaped with the helpers in `electron/services/optimizer/OptimizerUtils.js`; elevated
   scripts are ASCII only.

## Useful commands

| Command | What it does |
|---|---|
| `npm run hub:validate -- <files>` | Validates DarkHub packages exactly like the app does and explains them. |
| `npm run hub:docs` | Regenerates docs/hub/BUILTIN.md from the code. |
| `npm run map:find -- <term>` | Finds screens, IPC channels, optimizer items and functions. |
| `npx vitest run` | Runs the test suite. |
| `npx tsc --noEmit -p .` | Type-checks the renderer. |
