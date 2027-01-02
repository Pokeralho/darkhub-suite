// Presets & modules screen. pt-BR texts are the inline defaults; this file adds en-US. Merged into `messages`.
export const hubMessages: Record<'pt-BR' | 'en-US', Record<string, string>> = {
  'pt-BR': {
    'nav.presets': 'Presets e módulos',
    'hub.risk.low': 'risco baixo', 'hub.risk.medium': 'risco médio', 'hub.risk.high': 'risco alto',
    'hub.type.module': 'módulo', 'hub.type.preset': 'preset'
  },
  'en-US': {
    'nav.presets': 'Presets & modules',
    'hub.title': 'Presets & modules',
    'hub.subtitle': 'Packages that describe Windows changes as data: you see each one first, DarkHub keeps the original value and removes everything with one click.',
    'hub.open': 'Open file', 'hub.paste': 'Paste JSON', 'hub.exportMine': 'Create a preset from my PC', 'hub.myPc': 'My PC',
    'hub.thisPc': 'This PC for package conditions', 'hub.hw.laptop': 'Laptop', 'hub.hw.desktop': 'Desktop', 'hub.hw.dedicated': 'dedicated',
    'hub.pasteHint': 'Paste the content of a .darkhub.json file (for example, one Claude generated).',
    'hub.check': 'Check', 'hub.cancel': 'Cancel', 'hub.close': 'Close',
    'hub.exportTitle': 'Create a preset from my PC',
    'hub.exportHint': 'Collects the DarkHub tweaks active on this PC into a preset you can keep, share or publish. Security tweaks are left out.',
    'hub.exportName': 'Preset name', 'hub.exportGithub': 'Your GitHub user name', 'hub.generate': 'Generate', 'hub.copy': 'Copy', 'hub.copied': 'Copied.',
    'hub.saveFile': 'Save file', 'hub.openAsPackage': 'Open as a package',
    'hub.reading': 'Reading the package and the current state of this PC...',
    'hub.invalid': 'This package cannot be installed',
    'hub.by': 'by', 'hub.tierLocal': 'local file · not reviewed', 'hub.notFor': 'Not for this PC', 'hub.isInstalled': 'Installed',
    'hub.col.what': 'What changes', 'hub.col.now': 'Now', 'hub.col.after': 'After', 'hub.col.status': 'Status',
    'hub.absent': '(does not exist)', 'hub.on': 'on', 'hub.off': 'off', 'hub.already': 'already like this', 'hub.willChange': 'will change',
    'hub.skipped': 'Not for this PC', 'hub.evidence': 'Evidence',
    'hub.install': 'Install', 'hub.uninstall': 'Remove and restore', 'hub.changes': 'changes',
    'hub.safety': 'Before changing anything, DarkHub saves the current value of each item. Removing the package puts exactly those values back.',
    'hub.installed': 'Installed', 'hub.skippedN': 'skipped by conditions', 'hub.missingTasks': 'tasks that do not exist on this Windows',
    'hub.removed': 'Package removed: everything is back to how it was before it.',
    'hub.installedTitle': 'Installed',
    'hub.none': 'No package installed. Open a .darkhub.json file, paste one Claude made or create one from this PC.',
    'hub.howto': 'To create packages with Claude, ask: "Create a DarkHub package following docs/hub/README.md in the Pokeralho/darkhub-suite repository". The format, examples and the list of tweaks are in docs/hub.',
    'hub.risk.low': 'low risk', 'hub.risk.medium': 'medium risk', 'hub.risk.high': 'high risk',
    'hub.type.module': 'module', 'hub.type.preset': 'preset'
  }
};
