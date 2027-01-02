import cp from 'node:child_process'
import fs from 'node:fs'
import path from 'node:path'
import HAL from '../hal/HardwareHAL.js'
import HardwareService from './HardwareService.js'
import { normalizeConf