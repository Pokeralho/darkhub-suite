import { app, BrowserWindow, dialog, ipcMain, shell, protocol, clipboard, globalShortcut, Menu, Tray } from 'electron'
import log from 'electron-log'
import path from 'node:path'
import { fileURLToPath } from 'node:url'
import os from 'node:os'
import fsRaw from 'node:fs'
import dgram from 'node:dgram'
import { spawn } from 'node:child_process'
import { EventEmitter } from 'node:events'
import crypto from 'crypto'
import {
  buildKdf,
  decryptVaultData,
  derivePasswordFromRecoveryWords,
  encryptVaultData,
  generateRecoveryWords,
  unwrapVaultKeyWithPassword,
  wrapVaultKeyWithPassword
} from './vaultCrypto.js'
import { 
  activateLicense, 
  getLicenseStatus, 
  isPro, 
  canClaimTrialOnThisMachine,
  deactivateLicense 
} from './licenseManager.js'
import { registerNetworkIPC } from './networkIPC.js'
registerNetworkIPC()

// Setup structured logging
log.transports.file.level = 'info'

const fs = fsRaw.promises
const __filename = fileURLToPath(import.meta.url)
const __dirname = path.dirname(__filename)

log.info(`[startup] process started isPackaged=${app.isPackaged} argv=${process.argv.join(' ')}`)

let autoUpdaterPromise = null
let systemInformationPromise = null
let sharpPromise = null
let ytdlPromise = null
let tesseractPromise = null
let exiftoolPromise = null
let exiftoolInstance = null
let ffmpegStaticPromise = null
let libraryStorePromise = null
let ytdlpToolsPromise = null

async function getAutoUpdater() {
  autoUpdaterPromise ||= import('electron-updater').then((mod) => {
    const updater = (mod.default ?? mod).autoUpdater
    updater.logger = log
    return updater
  })
  return autoUpdaterPromise
}

async function getSystemInformation() {
  systemInformationPromise ||= import('systeminformation').then((mod) => mod.default ?? mod)