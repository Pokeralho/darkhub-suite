# AGENTS.md

AI coding assistants: the full instructions are in **[docs/AGENTS.md](docs/AGENTS.md)**. Read it first; it covers the
three usual tasks (a DarkHub package, a change to the app, a DarkHub extension) and the rules for each.

Quick reference:

- Stack: Electron 41, React 19, Vite, TypeScript, Tailwind 4, plus Rust (`native_*`) and C# helpers (`electron/services/*.cs`). Windows 10/11.
- Find code with the map instead of scanning the tree: `npm run map:find -- <term>` (see `docs/PROJECT_MAP.md`).
- Before finishing a change: `npx tsc --noEmit -p .`, `npx vitest run` and `npm run map`.
- Packages: `npm run hub:validate -- <file>`; specification in [docs/hub/README.md](docs/hub/README.md).
- Never try to bypass the package security rules (Defender, UAC, firewall, Windows Update and the rest of
  docs/hub/README.md §5), and never commit `.env`, signing certificates or keys.
- Security reports: [.github/SECURITY.md](.github/SECURITY.md).

Project site: <https://darkhub.ink>.
