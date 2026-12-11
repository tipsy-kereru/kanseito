#!/usr/bin/env node
// Deterministic app & tray icon generator for seal-timer.
// Renders SVG sources via headless Chrome (DevTools pipe) to PNGs (16–1024),
// then packs Windows multi-res .ico (16–256), macOS AppIcon.icns (icp4–icp6, ic07–ic14),
// and tray icon PNG/ICO sets. Re-running produces identical SHA-256 hashes.
//
// Usage:
//   node tools/icons/build_icons.mjs [--sheet <out.png>] [--verify]

import { spawn } from 'node:child_process'
import { createHash } from 'node:crypto'
import { existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs'
import { homedir, tmpdir } from 'node:os'
import { dirname, join, resolve } from 'node:path'
import { fileURLToPath } from 'node:url'

const __dirname = dirname(fileURLToPath(import.meta.url))
const ROOT = resolve(__dirname, '..', '..')
const ICON_DIR = join(ROOT, 'assets', 'icons')
const PNG_DIR = join(ICON_DIR, 'png')

const APP_SIZES = [16, 20, 24, 32, 40, 48, 64, 128, 256, 512, 1024]
const ICO_SIZES = [16, 20, 24, 32, 40, 48, 64, 128, 256]
const TRAY_ICO_SIZES = [16, 20, 24, 32]
const ICNS_ENTRIES = [
  ['icp4', 16],
  ['icp5', 32],
  ['icp6', 64],
  ['ic07', 128],
  ['ic08', 256],
  ['ic09', 512],
  ['ic10', 1024],
  ['ic11', 32],
  ['ic12', 64],
  ['ic13', 256],
  ['ic14', 512],
]

function findChrome() {
  const home = homedir()
  const win = [process.env.PROGRAMFILES, process.env['PROGRAMFILES(X86)'], process.env.LOCALAPPDATA].filter(Boolean)
  const candidates = [
    process.env.CHROME_PATH,
    ...win.flatMap((d) => [
      join(d, 'Google/Chrome/Application/chrome.exe'),
      join(d, 'Microsoft/Edge/Application/msedge.exe'),
      join(d, 'BraveSoftware/Brave-Browser/Application/brave.exe'),
    ]),
    ...['Google Chrome', 'Chromium', 'Microsoft Edge'].flatMap((n) => [
      `/Applications/${n}.app/Contents/MacOS/${n}`,
      `${home}/Applications/${n}.app/Contents/MacOS/${n}`,
    ]),
    '/usr/bin/google-chrome',
    '/usr/bin/chromium',
    '/usr/bin/chromium-browser',
  ]
  return candidates.find((p) => p && existsSync(p)) ?? null
}

async function withChrome(fn) {
  const chrome = findChrome()
  if (!chrome) throw new Error('Chrome/Chromium/Edge not found. Set CHROME_PATH.')
  const profile = mkdtempSync(join(tmpdir(), 'seal-icons-'))
  const browser = spawn(
    chrome,
    [
      '--headless=new',
      `--user-data-dir=${profile}`,
      '--remote-debugging-pipe',
      '--no-first-run',
      '--no-default-browser-check',
      '--disable-extensions',
      '--disable-gpu',
      '--force-color-profile=srgb',
      '--hide-scrollbars',
      '--mute-audio',
      'about:blank',
    ],
    { stdio: ['ignore', 'ignore', 'ignore', 'pipe', 'pipe'] },
  )
  const input = browser.stdio[3]
  const output = browser.stdio[4]
  const pending = new Map()
  let id = 0
  let buf = []
  let session

  output.on('data', (chunk) => {
    let from = 0
    for (let at = chunk.indexOf(0); at >= 0; at = chunk.indexOf(0, from)) {
      buf.push(chunk.subarray(from, at))
      const msg = JSON.parse(Buffer.concat(buf).toString('utf8'))
      buf = []
      from = at + 1
      const p = msg.id === undefined ? undefined : pending.get(msg.id)
      if (!p) continue
      pending.delete(msg.id)
      if (msg.error) p.fail(new Error(msg.error.message))
      else p.ok(msg.result ?? {})
    }
    buf.push(chunk.subarray(from))
  })

  const raw = (method, params = {}, sessionId) =>
    new Promise((ok, fail) => {
      pending.set(++id, { ok, fail })
      input.write(JSON.stringify({ id, method, params, sessionId }) + '\0')
    })
  const send = (method, params = {}) => raw(method, params, session)

  try {
    const { targetId } = await raw('Target.createTarget', { url: 'about:blank' })
    session = (await raw('Target.attachToTarget', { targetId, flatten: true })).sessionId
    await send('Page.enable')
    await send('Runtime.enable')
    return await fn(send)
  } finally {
    browser.kill()
    await new Promise((r) => setTimeout(r, 250))
    try {
      rmSync(profile, { recursive: true, force: true })
    } catch {}
  }
}

// Keep only critical PNG chunks (IHDR, PLTE, tRNS, IDAT, IEND) for strict byte determinism.
function normalizePng(buf) {
  const sig = Buffer.from([137, 80, 78, 71, 13, 10, 26, 10])
  if (!buf.subarray(0, 8).equals(sig)) throw new Error('Invalid PNG signature')
  const keep = new Set(['IHDR', 'PLTE', 'tRNS', 'IDAT', 'IEND'])
  const out = [sig]
  let pos = 8
  while (pos < buf.length) {
    const len = buf.readUInt32BE(pos)
    const type = buf.subarray(pos + 4, pos + 8).toString('ascii')
    const end = pos + 12 + len
    if (keep.has(type)) out.push(buf.subarray(pos, end))
    pos = end
    if (type === 'IEND') break
  }
  return Buffer.concat(out)
}

async function renderSvgToPng(send, svgText, size) {
  await send('Emulation.setDefaultBackgroundColorOverride', { color: { r: 0, g: 0, b: 0, a: 0 } })
  await send('Emulation.setDeviceMetricsOverride', { width: size, height: size, deviceScaleFactor: 1, mobile: false })
  const html = `<!doctype html><html><head><meta charset="utf-8"><style>html,body{margin:0;padding:0;width:${size}px;height:${size}px;overflow:hidden;background:transparent}svg{display:block;width:${size}px;height:${size}px}</style></head><body>${svgText}</body></html>`
  const frameTree = await send('Page.getFrameTree')
  await send('Page.setDocumentContent', { frameId: frameTree.frameTree.frame.id, html })
  await send('Runtime.evaluate', { expression: 'new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r)))', awaitPromise: true })
  const { data } = await send('Page.captureScreenshot', {
    format: 'png',
    clip: { x: 0, y: 0, width: size, height: size, scale: 1 },
  })
  return normalizePng(Buffer.from(data, 'base64'))
}

function packIco(entries) {
  // entries: [{ size, png: Buffer }]
  const header = Buffer.alloc(6)
  header.writeUInt16LE(0, 0)
  header.writeUInt16LE(1, 2) // ICON
  header.writeUInt16LE(entries.length, 4)

  const dir = Buffer.alloc(entries.length * 16)
  let offset = 6 + dir.length
  entries.forEach(({ size, png }, i) => {
    const base = i * 16
    dir.writeUInt8(size >= 256 ? 0 : size, base)
    dir.writeUInt8(size >= 256 ? 0 : size, base + 1)
    dir.writeUInt8(0, base + 2)
    dir.writeUInt8(0, base + 3)
    dir.writeUInt16LE(1, base + 4)
    dir.writeUInt16LE(32, base + 6)
    dir.writeUInt32LE(png.length, base + 8)
    dir.writeUInt32LE(offset, base + 12)
    offset += png.length
  })
  return Buffer.concat([header, dir, ...entries.map((e) => e.png)])
}

function packIcns(entries) {
  // entries: [{ type: 'ic07', png: Buffer }]
  const chunks = entries.map(({ type, png }) => {
    const hdr = Buffer.alloc(8)
    hdr.write(type, 0, 4, 'ascii')
    hdr.writeUInt32BE(8 + png.length, 4)
    return Buffer.concat([hdr, png])
  })
  const total = 8 + chunks.reduce((a, b) => a + b.length, 0)
  const fileHdr = Buffer.alloc(8)
  fileHdr.write('icns', 0, 4, 'ascii')
  fileHdr.writeUInt32BE(total, 4)
  return Buffer.concat([fileHdr, ...chunks])
}

function parseIco(buf) {
  const count = buf.readUInt16LE(4)
  const items = []
  for (let i = 0; i < count; i++) {
    const base = 6 + i * 16
    const w = buf.readUInt8(base) || 256
    const h = buf.readUInt8(base + 1) || 256
    const bytes = buf.readUInt32LE(base + 8)
    const off = buf.readUInt32LE(base + 12)
    const isPng = buf.subarray(off, off + 4).equals(Buffer.from([137, 80, 78, 71]))
    items.push({ width: w, height: h, bytes, format: isPng ? 'PNG' : 'BMP' })
  }
  return items
}

function parseIcns(buf) {
  if (buf.subarray(0, 4).toString('ascii') !== 'icns') throw new Error('Invalid ICNS magic')
  const items = []
  let pos = 8
  while (pos < buf.length) {
    const type = buf.subarray(pos, pos + 4).toString('ascii')
    const len = buf.readUInt32BE(pos + 4)
    const payload = buf.subarray(pos + 8, pos + len)
    const isPng = payload.subarray(0, 4).equals(Buffer.from([137, 80, 78, 71]))
    const w = isPng ? payload.readUInt32BE(16) : 0
    const h = isPng ? payload.readUInt32BE(20) : 0
    items.push({ type, width: w, height: h, bytes: payload.length, format: isPng ? 'PNG' : 'RAW' })
    pos += len
  }
  return items
}

async function renderSheet(send, outPath, appPngs, trayPngs) {
  const b64 = (buf) => `data:image/png;base64,${buf.toString('base64')}`
  const appStrip = (bg, fg, label) => `
    <div class="strip" style="background:${bg};color:${fg}">
      <div class="lbl">${label}</div>
      <div class="row">${[16, 20, 24, 32, 40, 48, 64, 128, 256]
        .map(
          (s) =>
            `<figure><img src="${b64(appPngs.get(s))}" width="${s}" height="${s}" style="image-rendering:${s <= 40 ? 'pixelated' : 'auto'}"><figcaption>${s}</figcaption></figure>`,
        )
        .join('')}</div>
    </div>`
  const trayStrip = (bg, fg, label) => `
    <div class="tstrip" style="background:${bg};color:${fg}">
      <div class="lbl">${label}</div>
      <div class="trow">${['tray', 'tray-pending', 'tray-failed']
        .map(
          (k) => `<div class="tgroup">
            <span class="tk">${k}</span>
            <img src="${b64(trayPngs.get(`${k}-16`))}" width="16" height="16" style="image-rendering:pixelated">
            <img src="${b64(trayPngs.get(`${k}-32`))}" width="32" height="32" style="image-rendering:pixelated">
            <img src="${b64(trayPngs.get(`${k}-16`))}" width="48" height="48" style="image-rendering:pixelated" title="16px 3x">
          </div>`,
        )
        .join('')}</div>
    </div>`

  const html = `<!doctype html><html><head><meta charset="utf-8"><style>
    *{box-sizing:border-box}
    body{margin:0;padding:24px;background:#141414;color:#ededed;font:500 13px/18px "Segoe UI",system-ui,sans-serif;width:1160px}
    h1{margin:0 0 4px;font:700 20px/26px "Segoe UI",system-ui,sans-serif}
    p{margin:0 0 16px;color:#a1a1a1}
    .strip,.tstrip{padding:16px 20px;border-radius:4px;margin-bottom:12px;border:1px solid rgba(128,128,128,.25)}
    .lbl{font:600 12px/16px monospace;opacity:.75;margin-bottom:12px;text-transform:uppercase}
    .row{display:flex;align-items:flex-end;gap:20px;flex-wrap:nowrap}
    figure{margin:0;display:grid;justify-items:center;gap:6px}
    figcaption{font:500 11px/14px monospace;opacity:.8}
    .trow{display:flex;gap:32px;align-items:center}
    .tgroup{display:flex;align-items:center;gap:12px}
    .tk{font:600 12px/16px monospace;min-width:96px}
  </style></head><body>
    <h1>seal-timer App &amp; Tray Icon Visual Verification Sheet</h1>
    <p>Sizes 16–40 from seal-timer-small.svg (16px pixel grid); sizes 48–1024 from seal-timer.svg (eva-hud tokens). Tray icons shown at 16px (1x), 32px (2x), and 16px zoomed 3x.</p>
    ${appStrip('#000000', '#ededed', 'App Icon · Pure Black (#000000)')}
    ${appStrip('#1c1c1c', '#ededed', 'App Icon · Dark Windows Taskbar (#1c1c1c)')}
    ${appStrip('#f3f3f3', '#1a1a1a', 'App Icon · Light Windows Taskbar (#f3f3f3)')}
    ${trayStrip('#1c1c1c', '#ededed', 'Tray Icons · Dark Taskbar (#1c1c1c) — 16px / 32px / 16px@3x')}
    ${trayStrip('#f3f3f3', '#1a1a1a', 'Tray Icons · Light Taskbar (#f3f3f3) — 16px / 32px / 16px@3x')}
  </body></html>`

  await send('Emulation.setDefaultBackgroundColorOverride', { color: { r: 20, g: 20, b: 20, a: 1 } })
  await send('Emulation.setDeviceMetricsOverride', { width: 1160, height: 1400, deviceScaleFactor: 2, mobile: false })
  const frameTree = await send('Page.getFrameTree')
  await send('Page.setDocumentContent', { frameId: frameTree.frameTree.frame.id, html })
  await send('Runtime.evaluate', { expression: 'new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r)))', awaitPromise: true })
  const h = (await send('Runtime.evaluate', { expression: 'document.body.scrollHeight', returnByValue: true })).result.value
  const { data } = await send('Page.captureScreenshot', {
    format: 'png',
    captureBeyondViewport: true,
    clip: { x: 0, y: 0, width: 1160, height: h, scale: 1 },
  })
  mkdirSync(dirname(outPath), { recursive: true })
  writeFileSync(outPath, normalizePng(Buffer.from(data, 'base64')))
}

const sha256 = (buf) => createHash('sha256').update(buf).digest('hex')

async function main() {
  const args = process.argv.slice(2)
  const sheetIdx = args.indexOf('--sheet')
  const sheetPath = sheetIdx >= 0 ? resolve(args[sheetIdx + 1]) : null

  const mainSvg = readFileSync(join(ICON_DIR, 'seal-timer.svg'), 'utf8')
  const smallSvg = readFileSync(join(ICON_DIR, 'seal-timer-small.svg'), 'utf8')
  const traySvgs = {
    tray: readFileSync(join(ICON_DIR, 'tray.svg'), 'utf8'),
    'tray-pending': readFileSync(join(ICON_DIR, 'tray-pending.svg'), 'utf8'),
    'tray-failed': readFileSync(join(ICON_DIR, 'tray-failed.svg'), 'utf8'),
  }

  mkdirSync(PNG_DIR, { recursive: true })
  const appPngs = new Map()
  const trayPngs = new Map()
  const written = []

  await withChrome(async (send) => {
    for (const size of APP_SIZES) {
      const svg = size <= 40 ? smallSvg : mainSvg
      const png = await renderSvgToPng(send, svg, size)
      appPngs.set(size, png)
      const p = join(PNG_DIR, `seal-timer-${size}.png`)
      writeFileSync(p, png)
      written.push([`assets/icons/png/seal-timer-${size}.png`, png])
    }

    for (const [name, svg] of Object.entries(traySvgs)) {
      const icoEntries = []
      for (const size of TRAY_ICO_SIZES) {
        const png = await renderSvgToPng(send, svg, size)
        trayPngs.set(`${name}-${size}`, png)
        icoEntries.push({ size, png })
        if (size === 16 || size === 32) {
          const p = join(ICON_DIR, `${name}-${size}.png`)
          writeFileSync(p, png)
          written.push([`assets/icons/${name}-${size}.png`, png])
        }
      }
      const ico = packIco(icoEntries)
      writeFileSync(join(ICON_DIR, `${name}.ico`), ico)
      written.push([`assets/icons/${name}.ico`, ico])
    }

    const appIco = packIco(ICO_SIZES.map((size) => ({ size, png: appPngs.get(size) })))
    writeFileSync(join(ICON_DIR, 'seal-timer.ico'), appIco)
    written.push(['assets/icons/seal-timer.ico', appIco])

    const appIcns = packIcns(ICNS_ENTRIES.map(([type, size]) => ({ type, png: appPngs.get(size) })))
    writeFileSync(join(ICON_DIR, 'AppIcon.icns'), appIcns)
    written.push(['assets/icons/AppIcon.icns', appIcns])

    if (sheetPath) {
      await renderSheet(send, sheetPath, appPngs, trayPngs)
    }
  })

  const icoInfo = parseIco(readFileSync(join(ICON_DIR, 'seal-timer.ico')))
  const icnsInfo = parseIcns(readFileSync(join(ICON_DIR, 'AppIcon.icns')))
  const summary = {
    files: Object.fromEntries(written.map(([rel, buf]) => [rel, { bytes: buf.length, sha256: sha256(buf) }])),
    icoEntries: icoInfo,
    icnsEntries: icnsInfo,
    sheet: sheetPath,
  }
  console.log(JSON.stringify(summary, null, 2))
}

main().catch((err) => {
  console.error(err)
  process.exit(1)
})
