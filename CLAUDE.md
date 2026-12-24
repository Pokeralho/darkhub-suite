# DarkHub Suite: instruções para o Claude

Electron 41 + React 19 + Vite + TypeScript + Tailwind 4. Utilitário para Windows e para o DarkOS (o Windows customizado do dono).

## Antes de procurar código: use o mapa (não varra o projeto)

1. Rode `npm run map:find -- <termo>` (tela, canal IPC, item do otimizador ou nome de função; aceita português, ex.: `telemetria`, `hags`, `dns`). Ele devolve `arquivo:linha`.
2. Se precisar de contexto, leia **só** a seção relevante de:
   - `docs/PROJECT_MAP.md`: guia escrito à mão (fluxo tela → IPC → serviço, tabela de rotas, camadas do Otimizador, DarkOS).
   - `docs/map/FEATURES.md`: por tela, a lista de API → canal → handler (linha) → serviço.
   - `docs/map/CATALOG.md`: todos os itens do Otimizador e os tweaks de registro, com o nome em português.
   - `docs/map/IPC.md` / `docs/map/SYMBOLS.md`: canais IPC e índice de funções.
   - `graphify explain "<Nome>"` ou `graphify-out/GRAPH_REPORT.md`: quem chama quem.
3. Abra apenas os arquivos apontados. Use Grep/varredura ampla só se o mapa não tiver a resposta.

Os números de linha podem estar desatualizados por alguns commits; confirme com Grep pelo nome. **Depois de mudar código, rode `npm run map`** (~15 s, sem custo de IA) para manter o mapa em dia.

## Verificação

- `npx tsc --noEmit -p .` (deve dar 0 erros)
- `npx vitest run`
- `npx vite build`
- Binários nativos: `npm run build:native` (C#) e `npm run build:pacer` (Rust; precisa do cargo)

## Regras do projeto

- Toda função nova passa por: serviço → handler IPC → `electron/preload.js` + `src/global.d.ts` → tela → i18n (pt-BR **e** en-US) → teste.
- PowerShell embutido: escape com os helpers de `electron/services/optimizer/OptimizerUtils.js`. Prefira `execFile`/`spawn` com array de argumentos a strings de shell.
- `DarkOS.Recovery.psm1`: compatível com PowerShell 5.1 e só ASCII. **Suba o `# ModuleVersion: N` (linha 2) a cada mudança de comportamento**: o app usa o mais novo entre o módulo instalado em `C:\ProgramData\DarkOS\bin` e o embutido.
- Recursos exclusivos do DarkOS devem degradar com elegância no Windows comum (`darkos:isDarkOS`).
- Fora de escopo, não reintroduzir: Steam Lua, SteamUnlocker, Goldberg, Steamless.

## graphify

This project has a knowledge graph at graphify-out/ with god nodes, community structure, and cross-file relationships.

Rules:
- When graphify-out/graph.json exists, use the graph before your first grep, search or source-file read for a codebase question, and put this rule in every subagent prompt that explores code. For a precise structural lookup, run a terse `file:line` command — `graphify def NAME`, `graphify callers NAME` / `graphify callees NAME` (add `--depth 3` for callers of callers), `graphify chain FROM TO`, `graphify importers FILE`, `graphify tests NAME`, or `graphify outline FILE`; `callers` already cross-checks with rg, so do not grep again to confirm. Use `graphify query "<question>"` for a broad question about how a feature spans files. Read raw files only for the lines these commands point to. Use `graphify path "<A>" "<B>"` for relationships and `graphify explain "<concept>"` for focused concepts. When the answer is under a Markdown heading, `graphify section "<heading>"` prints that section's text, so the .md need not be opened. These return a scoped subgraph, usually much smaller than GRAPH_REPORT.md or raw grep output.
- If graphify-out/wiki/index.md exists, use it for broad navigation instead of raw source browsing.
- Read graphify-out/GRAPH_REPORT.md only for broad architecture review or when query/path/explain do not surface enough context.
- After modifying code, run `graphify update .` to keep the graph current (AST-only, no API cost).
- A committed graphify-out/graph.json is rewritten whole on every build, so a large diff to it in a pull request is expected. Do not flag it as churn or suggest skipping the graph rebuild or its hooks.
