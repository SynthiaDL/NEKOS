import fs from 'node:fs'
import path from 'node:path'
import type { CDPSession, Page } from 'playwright-core'

// Use the installed browser, including command names supplied on CI.
function systemBrowser() {
  const configured = process.env.CHROME_PATH || process.env.CHROME
  if (configured && path.isAbsolute(configured)) return { executablePath: configured }
  const windows = process.platform === 'win32'
  const names = configured ? [configured] : ['google-chrome', 'chromium', 'chromium-browser', 'chrome', 'msedge']
  for (const name of names) {
    const file = windows && !path.extname(name) ? name + '.exe' : name
    for (const dir of (process.env.PATH ?? '').split(path.delimiter)) {
      const candidate = path.resolve(dir, file)
      if (dir && fs.statSync(candidate, { throwIfNoEntry: false })?.isFile()) return { executablePath: candidate }
    }
  }
  if (configured) return { executablePath: path.resolve(configured) }
  if (windows) {
    const bases = [process.env.ProgramFiles, process.env['ProgramFiles(x86)'], process.env.LOCALAPPDATA]
    const installed = (name: string) => bases.some((dir) => dir && fs.existsSync(path.join(dir, name)))
    if (!installed('Google/Chrome/Application/chrome.exe') && installed('Microsoft/Edge/Application/msedge.exe'))
      return { channel: 'msedge' }
  }
  return { channel: 'chrome' }
}

export interface BrowserSession {
  page: Page
  cdp: CDPSession
  setViewport(width: number, height: number, device?: { dpr?: number; mobile?: boolean }): Promise<void>
  errors: { consoleErrors: string[]; pageErrors: string[] }
}

export async function withBrowser<T>(
  work: (session: BrowserSession) => Promise<T>,
  { signal, ignoreHTTPSErrors = false }: { signal?: AbortSignal; ignoreHTTPSErrors?: boolean } = {},
) {
  signal?.throwIfAborted()
  const { chromium } = await import('playwright-core')
  signal?.throwIfAborted()
  const browser = await chromium.launch({
    ...systemBrowser(),
    chromiumSandbox: process.env.CHROME_NO_SANDBOX !== '1',
    // Only the local HTTPS fixture opts in. Service-worker downloads
    // happen outside the page's certificate handling.
    args: ignoreHTTPSErrors ? ['--ignore-certificate-errors'] : [],
    handleSIGINT: false,
    headless: true,
    timeout: 30_000,
  })
  let closing: Promise<void> | undefined
  const close = () => closing ??= browser.close()
  const abort = () => { void close().catch(() => {}) } // Always awaited in finally.
  signal?.addEventListener('abort', abort, { once: true })
  try {
    signal?.throwIfAborted()
    const page = await browser.newPage({ viewport: { width: 1280, height: 840 }, ignoreHTTPSErrors })
    const cdp = await page.context().newCDPSession(page)
    const pageErrors: string[] = [], consoleErrors: string[] = []
    page.on('pageerror', (error) => pageErrors.push(error.message))
    page.on('console', (message) => {
      if (message.type() === 'error') consoleErrors.push(message.text())
    })
    const setViewport: BrowserSession['setViewport'] = async (width, height, { mobile = false, dpr = 1 } = {}) => {
      // Keep Playwright's screenshot dimensions in sync with Chromium.
      // Switching device type on the same page must retain unsaved edits.
      await page.setViewportSize({ width, height })
      await cdp.send('Emulation.setDeviceMetricsOverride', { width, height, mobile, deviceScaleFactor: dpr })
      await cdp.send('Emulation.setTouchEmulationEnabled', { enabled: mobile })
      await page.evaluate(() => new Promise<void>((done) => requestAnimationFrame(() => requestAnimationFrame(() => done()))))
    }
    const result = await work({ page, cdp, setViewport, errors: { pageErrors, consoleErrors } })
    signal?.throwIfAborted()
    return result
  } catch (error) {
    signal?.throwIfAborted()
    throw error
  } finally {
    signal?.removeEventListener('abort', abort)
    await close()
  }
}
