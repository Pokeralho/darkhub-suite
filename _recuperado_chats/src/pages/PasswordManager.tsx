    setError(null)
    if (!window.darkhub?.vault || !window.darkhub?.dialog) return
    setBusy(true)
    try {
      const folder = await window.darkhub.dialog.selectFolder({ title: t('passwords.export') })
      if (folder?.canceled || !folder?.folderPath) return
      const targetPath = `${folder.folderPath}\\darkhub_vault_backup.dhv`
      const res = await window.darkhub.vault.export({ targetPath })
      if (!res?.ok) setError(res?.error ?? t('passwords.errExport'))
    } catch (err: any) {
      setError(err?.message ?? String(err))
    } finally {
      setBusy(false)
    }
  }

  const handleImport = async () => {
    setError(null)
    if (!window.darkhub?.vault || !window.darkhub?.dialog) return
    setBusy(true)
    try {
      const picked = await window.darkhub.dialog.selectFiles({
        title: t('passwords.import'),
        filters: [{ name: 'DarkHub Vault', extensions: ['dhv'] }]
      })
      const sourcePath = picked?.filePaths?.[0]
      if (picked?.canceled || !sourcePath) return
      const res = await window.darkhub.vault.import({ sourcePath })
      if (!res?.ok) setError(res?.error ?? t('passwords.errImport'))
      await refreshStatus()
    } catch (err: any) {
      setError(err?.message ?? String(err))
    } finally {
      setBusy(false)
    }
  }

  const showInit = status && !status.initialized
  const showLocked = status && status.initialized && status.locked
  const showUnlocked = status && status.initialized && !status.locked
  const vaultAvailable = Boolean(window.darkhub?.vault)

  const iconBtn = 'inline-flex h-7 w-7 items-center justify-center rounded-md text-zinc-500 hover:text-zinc-100 hover:bg-zinc-800 transition-colors disabled:opacity-40'

  return (