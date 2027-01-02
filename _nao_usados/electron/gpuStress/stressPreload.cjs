// Preload of the GPU stress test window: the page can only report progress and results to its own process.
const { contextBridge, ipcRenderer } = require('electron')

contextBridge.exposeInMainWorld('gpuStress', {
  report: (msg) => ipcRenderer.send('gpustress:report', msg)
})
