// Post-install hub queue: installs each selected app and reports what really happened to every one of them.
import { wingetOutcome } from './wingetFallback.js'

// "+" is part of real ids (Notepad++.Notepad++, Xournal++.Xournal++)
const WINGET_ID_RE = /^[A-Za-z0-9][A-Za-z0-9.+_-]{0,127}$/

export function isValidWingetId(id) {
  return typeof id === 'string' && WINGET_ID_RE.test(id.trim())
}

/**
 * deps: isGithubApp(repo), installGithub(repo), runWinget(args) -> { code, text }, installFromOfficialUrl(id),
 * progress(line). Both installers resolve to 'reboot' when Windows must restart to finish.
 * Returns { ok, installed, already, reboot, failed }: lists of ids; ok only when nothing failed.
 */
export async function runInstallQueue(appIds, { isGithubApp, installGithub, runWinget, installFromOfficialUrl, progress }) {
  const res = { ok: false, installed: [], already: [], reboot: [], failed: [] }
  const ids = [...new Set(appIds.map((id) => String(id ?? '').trim()))]
  const isGh = (id) => id.startsWith('gh:') && isGithubApp(id.slice(3))
  const ghIds = ids.filter(isGh)
  const wingetIds = ids.filter((id) => !isGh(id) && isValidWingetId(id))
  const invalid = ids.filter((id) => !isGh(id) && !isValidWingetId(id))
  if (!ghIds.length && !wingetIds.length) return { ...res, failed: invalid, error: 'Nenhum ID de aplicativo válido informado' }
  for (const id of invalid) progress(`[AppStore] FALHA: ID inválido ignorado: ${id}`)
  res.failed.push(...invalid)

  progress(`[AppStore] Iniciando fila de ${ghIds.length + wingetIds.length} aplicativos...`)
  const done = (id, how) => {
    if (how === 'reboot') {
      res.reboot.push(id)
      progress(`[AppStore] ${id} instalado. Reinicie o PC para concluir.`)
    } else {
      res.installed.push(id)
      progress(`[AppStore] ${id} instalado com sucesso!`)
    }
  }
  const fail = (id, why) => { res.failed.push(id); progress(`[AppStore] FALHA: ${why}`) }

  for (const id of ghIds) {
    const repo = id.slice(3)
    progress(`[AppStore] Preparando: ${repo} (GitHub)...`)
    try { done(id, await installGithub(repo)) } catch (err) { fail(id, `${repo}: ${err?.message ?? err}`) }
  }

  for (const id of wingetIds) {
    progress(`[AppStore] Preparando: ${id}...`)
    // ids without a dot are Microsoft Store products (e.g. WhatsApp); they need the Store
    const source = id.includes('.') ? 'winget' : 'msstore'
    const r = await runWinget(['install', '-e', '--id', id, '--source', source, '--accept-package-agreements', '--accept-source-agreements', '--silent', '--disable-interactivity'])
    const outcome = wingetOutcome(r.code, r.text)
    if (outcome === 'ok' || outcome === 'reboot') done(id, outcome)
    else if (outcome === 'installed') { res.already.push(id); progress(`[AppStore] ${id} já está instalado e atualizado.`) }
    else if (outcome === 'hash') {
      progress(`[AppStore] O fabricante trocou o instalador de ${id} antes do catálogo do winget ser atualizado. Baixando do endereço oficial e conferindo a assinatura digital...`)
      try { done(id, await installFromOfficialUrl(id)) } catch (err) { fail(id, `${id}: ${err?.message ?? err}`) }
    }
    else if (outcome === 'rebootFirst') fail(id, `${id} só pode ser instalado depois de reiniciar o PC. Reinicie e tente de novo.`)
    else if (outcome === 'store') fail(id, `${id} vem da Microsoft Store, que não está disponível neste Windows. Instale a Loja (Pós-Formatação > Restaurar componentes) ou baixe o app no site oficial.`)
    else if (outcome === 'notFound') fail(id, `${id} não existe mais no catálogo do winget.`)
    else fail(id, `não foi possível instalar ${id} (winget ${r.code ? '0x' + (r.code >>> 0).toString(16).toUpperCase() : 'erro'}).`)
  }

  progress('[AppStore] Fila concluída.')
  return { ...res, ok: res.failed.length === 0 }
}
