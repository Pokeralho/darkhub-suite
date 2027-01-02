# 📦 DarkHub Suite — Developer Handoff & Architecture Guide

> **Documento Oficial de Contexto, Arquitetura, Regras de Versionamento e Comandos de Auditoria para Novos Chats.**  
> **Versão do Projeto:** `v0.4.5` | **Repositório:** [Pokeralho/darkhub-suite](https://github.com/Pokeralho/darkhub-suite)

---

## 1. 🏗️ Visão Geral & Arquitetura do Sistema

O **DarkHub Suite** é uma suíte all-in-one para Windows 10/11 x64 voltada para **otimização de sistema operacional, diagnóstico avançado de hardware, segurança/privacidade, gerenciamento de upscalers e ferramentas gamers de ultra-baixa latência**.

```
┌────────────────────────────────────────────────────────────────────────┐
│                        DarkHub Suite (v0.4.5)                          │
├───────────────────────────────────┬────────────────────────────────────┤
│         Frontend (Renderer)       │         Backend (Electron/Main)    │
│  • React 19 + TypeScript + Vite 8 │  • Electron 41 (ESM)               │
│  • Tailwind CSS + Lucide Icons    │  • Node.js 24+ Runtime             │
│  • i18n Engine (pt-BR / en-US)    │  • IPC Handlers & Secure Preload   │
│  • React Error Boundary System    │  • Local Hardware HAL & WMI Bridge │
├───────────────────────────────────┴────────────────────────────────────┤
│                       Serviços Nativos & Motores                       │
│  • DarkPacer (FPS Limiter DXGI)       • OptiScaler Manager (DLL Engine)│
│  • Setup Hub (Winget + WMI Sensors)   • PGE Portable (On-Demand Zip)   │
│  • Ultra Low Latency (Timer 0.5ms)    • Password Vault (AES-256-GCM)   │
│  • System Optimizer & App Manager     • Network Tools & Diagnostics    │
└────────────────────────────────────────────────────────────────────────┘
```

### 📁 Estrutura de Diretórios Padronizada
- `build/`: Ícones oficiais (`icon.ico`, `icon.png`) e script do instalador NSIS (`installer.nsh`).
- `docs/`: Documentação técnica e capturas de tela (`preview.png`).
- `electron/`: Processo principal do Electron, controladores IPC, HAL de hardware, gerenciador do OptiScaler e serviços de otimização.
  - `electron/hal/`: Camada de abstração de hardware modular.
  - `electron/services/`: Motores de otimização, limitador DXGI C++, pacers e logging.
- `src/`: Código-fonte da interface do usuário (React/Vite).
  - `src/components/`: Componentes reutilizáveis (incluindo `ErrorBoundary.tsx` e `HelpTip.tsx`).
  - `src/hooks/`: Hooks customizados para telemetria, sensores e estados reativos.
  - `src/i18n/`: Dicionários de internacionalização (`messages.ts`) e contexto (`I18nProvider.tsx`).
  - `src/pages/`: 18 módulos funcionais (Home, Dashboard, SetupHub, OptiScalerManager, etc.).
- `install.ps1`: Script PowerShell de instalação rápida e silenciosa sem comentários `#`.
- `package.json`: Configurações de dependências, scripts de build e `electron-builder` NSIS.

---

## 2. 🔑 Credenciais, Repositório & Deploy

- **Repositório Oficial:** `https://github.com/Pokeralho/darkhub-suite`
- **Branch Principal:** `main`
- **Proprietário (Owner):** `Pokeralho`
- **E-mail do Autor:** `luisfernandoproenca12@gmail.com`
- **Tag da Release Atual:** `v0.4.5` (marcada como **Latest**)
- **Atalho de Instalação Web:**  
  ```powershell
  irm darkhub.ink/win | iex
  ```
  *(Aponta diretamente para `https://raw.githubusercontent.com/Pokeralho/darkhub-suite/main/install.ps1`)*

### 🚀 Fluxo de Publicação e Atualização de Releases
1. Compilação do instalador executável:
   ```cmd
   npm run build
   ```
   *(Gera os artefatos `DarkHub Setup <versao>.exe`, `.blockmap` e `latest.yml` na pasta `dist_app/`)*
2. Criação/Atualização da tag local e remota:
   ```bash
   git tag -f v<versao>
   git push origin v<versao> --force
   ```
3. Upload de binários na API do GitHub Releases (`/repos/:owner/:repo/releases`) e marcação com `make_latest: "true"`.
4. Sanitização de credenciais na URL remota do Git após uploads.

---

## 3. 📜 Regras Operacionais e Boas Práticas Estritas

### ⚠️ REGRA FUNDAMENTAL DE CONTROLE DE VERSÃO
> **NUNCA execute `git commit` ou `git push` sem antes apresentar as modificações e receber a aprovação explícita do usuário.**

### 🏷️ 1. Padrão SemVer & Conventional Commits
- Seguir o padrão de Versionamento Semântico (`MAJOR.MINOR.PATCH`).
- Utilizar mensagens de commit convencionais:
  - `feat:` Novos recursos, telas ou integrações.
  - `fix:` Correções de bugs, traduções e estabilidade de execução.
  - `perf:` Otimizações de tempo de carregamento, tamanho de instalador ou consumo de RAM.
  - `refactor:` Reorganização de código sem alteração de funcionalidade.
  - `chore:` Ajustes de build, dependências ou scripts internos.

### 🧹 2. Higiene de Código Aberto (Open Source)
- **Zero Comentários Ruído:** Proibido deixar comentários informais (`// TODO`, `// teste`, `// FIXME`, `// 0ms`, anotações pessoais). Manter apenas JSDoc de APIs públicas.
- **`install.ps1` 100% Limpo:** O script de instalação final nunca deve conter comentários com `#`.

### ⚡ 3. Desempenho de Instalação (~5 Segundos)
- O `PGE Portable` **NÃO DEVE** ser enviado descompactado com milhares de arquivos soltos em `extraResources`.
- Ele deve permanecer empacotado como arquivo único `PGEPortable.zip` em `extraResources` e ser descompactado sob demanda na primeira execução via `electron/main.js`.

### 🌐 4. Internacionalização Obrigatória (i18n)
- **100% dos textos visíveis** (títulos, botões, placeholders, badges e descrições de apps) devem ser vinculados via `{t('chave', 'Fallback')}` em `src/i18n/messages.ts` para os idiomas `pt-BR` e `en-US`.
- Todo componente funcional que chamar `t(...)` deve obrigatoriamente declarar `const { t } = useI18n();` em seu corpo.

### 🛡️ 5. Blindagem contra Falhas e Tela Preta
- Todas as rotas lazy do React devem ser envolvidas pelo componente `<ErrorBoundary>` (`src/components/ErrorBoundary.tsx`).
- Todas as comunicações IPC no Electron devem estar em blocos `try/catch` defensivos retornando `{ ok: boolean, data?: any, error?: string }`.
- O `install.ps1` deve iniciar o app com `UseShellExecute = $true`, `CreateNoWindow = $true` e encerrar o console imediatamente com `[System.Diagnostics.Process]::GetCurrentProcess().Kill()`.

---

## 4. 🔍 Comandos de Auditoria para Obter Contexto Rápido no Novo Chat

No início de uma nova sessão, você pode solicitar ao assistente para executar estes comandos rápidos para varrer e mapear 100% do estado atual do código:

### 📊 1. Varrer a Árvore de Arquivos e Estrutura Geral:
```powershell
node -e "
import fs from 'node:fs';
import path from 'node:path';

function list(dir) {
  let res = [];
  for (const f of fs.readdirSync(dir, { withFileTypes: true })) {
    if (['node_modules', '.git', 'dist', 'dist_app'].includes(f.name)) continue;
    const p = path.join(dir, f.name);
    if (f.isDirectory()) res = res.concat(list(p));
    else res.push(path.relative(process.cwd(), p));
  }
  return res;
}
const all = list('.');
console.log('Total de arquivos rastreados:', all.length);
all.forEach(f => console.log(' -', f));
"
```

### 🔎 2. Auditar se Há Algum Componente com `t()` Faltando `useI18n`:
```powershell
node -e "
import fs from 'node:fs';
import path from 'node:path';

function walk(dir) {
  let res = [];
  for (const f of fs.readdirSync(dir, { withFileTypes: true })) {
    if (['node_modules', '.git', 'dist', 'dist_app'].includes(f.name)) continue;
    const p = path.join(dir, f.name);
    if (f.isDirectory()) res = res.concat(walk(p));
    else if (/\.tsx?$/.test(f.name) && !f.name.includes('I18n') && !f.name.includes('messages')) res.push(p);
  }
  return res;
}

const files = walk('src');
let errors = [];
for (const f of files) {
  const c = fs.readFileSync(f, 'utf8');
  if (/\bt\s*\(/.test(c) && !/useI18n/.test(c)) errors.push(f);
}
console.log('Arquivos com problemas de useI18n:', errors.length ? errors : 'NENHUM (100% SEGURO)');
"
```

### 🧹 3. Verificar Limpeza de Comentários no `install.ps1`:
```powershell
node -e "
import fs from 'node:fs';
const c = fs.readFileSync('install.ps1', 'utf8');
const comments = c.split('\n').filter(l => l.trim().startsWith('#'));
console.log('Comentários restantes no install.ps1:', comments.length);
"
```

### ⚡ 4. Testar a Compilação do Renderer e do Instalador:
```cmd
npm run build:renderer
npm run build
```
