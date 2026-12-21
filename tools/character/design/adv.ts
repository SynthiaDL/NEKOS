import fs from 'node:fs'
import type { Server } from 'node:http'
import path from 'node:path'
import os from 'node:os'
import type { Page } from 'playwright-core'
import { withBrowser } from '../../../scripts/browser.ts'
import { validateRect } from '../contracts/manifest-boundary.ts'
import { type Box, bounds, foreground } from '../image/matte.ts'
import { decodePng, encodePng } from '../image/png.ts'
import type { Camera } from './types.ts'

export type ViewInput = {
  png: string
  background: string
  out: string
  camera: Camera
  lines: readonly [string, string]
  regions?: readonly Box[]
  signal?: AbortSignal
}

const screens = [
  { name: 'desktop', width: 1440, height: 900, mobile: false },
  { name: 'mobile', width: 844, height: 390, mobile: true },
] as const
// Calibration in the registered source canvas, independent of the pose.
// Do not fit a new silhouette to the window on each page.
export const cuts = { thigh: 0.57, waist: 0.46 } as const

export function frameView(
  camera: Exclude<Camera, 'full'>,
  screen: { width: number; height: number },
  source: { width: number; height: number },
  top: number,
  bottom: number,
  boxes: [number, number],
) {
  const margin = screen.height * 0.056
  const anchor = Math.min(source.height * 0.05, top)
  const target = source.height * cuts[camera]
  const guard = Math.max(bottom, source.height * 0.4)
  const requested = (boxes[0] - margin) / (target - anchor)
  const limit = (Math.min(...boxes) - margin - 12) / (guard - anchor)
  const scale = Math.min(requested, limit, screen.width / source.width)
  if (!Number.isFinite(scale) || scale <= 0) throw new Error('ADV 没有可用的取景空间')
  return { top: margin - anchor * scale, height: source.height * scale, clamped: scale < requested }
}

async function geometry(page: Page, index: number, hidden: boolean) {
  const frame = await page.evaluate(() => {
    const { left, top, width, height } = document.querySelector('.adv-actor')!.getBoundingClientRect()
    const adv = document.getElementById('adv')!
    const controls = ['.adv-box', '.adv-head', '.adv-tools'].map((key) => document.querySelector(key)!)
    return {
      left, top, width, height, boxTop: controls[0].getBoundingClientRect().top,
      index: adv.dataset.index, complete: adv.dataset.complete,
      hidden: controls.every((el) => !el.getClientRects().length),
      text: document.querySelector('.adv-line')!.textContent,
    }
  })
  if (
    frame.index !== String(index) ||
    frame.complete !== 'true' ||
    frame.hidden !== hidden ||
    frame.height <= 0 ||
    (!hidden && frame.boxTop <= 0)
  )
    throw new Error('ADV 取景、文字或盲审界面状态不符')
  return frame
}

function measure(region: Box, frame: Awaited<ReturnType<typeof geometry>>, scale: number) {
  const bottom = frame.top + (region.top + region.height) * scale
  return {
    region,
    screenLeft: frame.left + region.left * scale,
    screenWidth: region.width * scale,
    screenTop: frame.top + region.top * scale,
    screenBottom: bottom,
    clearance: frame.boxTop - bottom,
    occludedHeight: Math.max(0, Math.min(region.height * scale, bottom - frame.boxTop)),
  }
}

async function advance(page: Page) {
  await page.evaluate(() => {
    const line = document.querySelector('.adv-line')!
    line.scrollTop = line.scrollHeight
    document.querySelector<HTMLElement>('.adv-stage')!.click()
  })
}

export async function renderViews(
  input: ViewInput,
): Promise<{ blind: string[]; game: string[]; metrics: unknown }> {
  const { camera, lines, signal } = input
  signal?.throwIfAborted()
  if (
    (camera !== 'full' && !Object.hasOwn(cuts, camera)) ||
    !Array.isArray(lines) ||
    lines.length !== 2 ||
    lines.some((t) => typeof t !== 'string' || !t.trim())
  )
    throw new Error('无效的 ADV 镜头或对白')
  const out = path.resolve(input.out)
  const png = decodePng(fs.readFileSync(input.png))
  const { width, height } = png
  const regions = (input.regions ?? []).map((r) => validateRect(r, png, '取景保护区域'))
  const body = foreground(png)
  const figure = bounds(
    Uint8Array.from({ length: width * height }, (_, i) => Number(body[i * 4 + 3] > 0)),
    width,
  )
  const upperBound = Math.min(figure.top, ...regions.map((r) => r.top))
  const lowerBound = Math.max(figure.top, ...regions.map((r) => r.top + r.height))
  const blind = screens.map((s) => path.join(out, s.name + '-blind.png'))
  const game = screens.flatMap((s) =>
    ['short', 'long'].map((label) => path.join(out, s.name + '-' + label + '.png')),
  )
  const files = [...blind, ...game]
  if (files.some((f) => fs.existsSync(f))) throw new Error('已有 ADV 预览，请使用独立输出目录')
  // Serve only a synthetic story and anonymous asset names on loopback.
  const work = fs.mkdtempSync(path.join(os.tmpdir(), 'nekos-framing-'))
  const assetDir = path.join(work, 'assets')
  const story = path.join(work, 'story.json')
  const metrics: {
    camera: Camera
    viewport: string
    width: number
    height: number
    line: string
    actorLeft: number
    actorWidth: number
    actorTop: number
    actorHeight: number
    boxTop: number
    sourceCutoffY: number
    clamped: boolean
    figure: ReturnType<typeof measure>
    regions: ReturnType<typeof measure>[]
  }[] = []
  try {
    fs.mkdirSync(assetDir)
    fs.writeFileSync(path.join(assetDir, 'actor.png'), encodePng(width, height, body))
    fs.copyFileSync(input.background, path.join(assetDir, 'background.png'))
    const pages = lines.map((text, i) => ({
      id: 'frame' + i,
      turn: 1,
      player: '',
      speaker: '角色',
      text,
      silent: false,
      motion: 'cut',
      background: './assets/background.png',
      actors: [{ id: 'actor', src: './assets/actor.png', x: 50, focus: true }],
    }))
    fs.writeFileSync(story, JSON.stringify({ title: '镜头预览', pages }))
    const { preview }: { preview: (options: { story: string }) => Promise<{ server: Server; url: string }> } =
      await import(new URL('../../../scripts/adv-preview.mjs', import.meta.url).href)
    signal?.throwIfAborted()
    const { server, url } = await preview({ story })
    try {
      const deadline = AbortSignal.timeout(120_000)
      await withBrowser(
        async ({ page, setViewport, errors }) => {
          await page.goto(url)
          await page.waitForFunction(() => {
            if (document.body.dataset.ready === 'error') throw new Error(document.body.innerText)
            return document.getElementById('adv')?.dataset.ready === 'yes' &&
              ['.adv-actor', '.adv-bg'].every((selector) => {
                const image = document.querySelector<HTMLImageElement>(selector)
                return image?.naturalWidth && !image.hidden
              })
          })
          await page.locator('[data-speed]').selectOption('instant')
          await page.locator('#adv[data-complete=true]').waitFor()
          const stage = page.locator('#adv')
          for (const [n, s] of screens.entries()) {
            signal?.throwIfAborted()
            await setViewport(s.width, s.height, { mobile: s.mobile, dpr: 1 })
            const first = await geometry(page, 0, false)
            await advance(page)
            const second = await geometry(page, 1, false)
            await stage.press('ArrowLeft')
            // The actual full shot is anchored to the floor. Raising the
            // feet above the dialogue would make the actor float.
            const pose =
              camera === 'full'
                ? null
                : frameView(camera, s, png, upperBound, lowerBound, [first.boxTop, second.boxTop])
            if (pose) {
              await page.locator('.adv-actor').evaluate((img: HTMLElement, { height, top }) => {
                img.style.bottom = 'auto'
                img.style.height = height + 'px'
                img.style.top = top + 'px'
              }, pose)
            }
            await stage.press('h')
            const clean = await geometry(page, 0, true)
            await page.screenshot({ path: path.join(work, path.basename(blind[n])) })
            await stage.press('h')
            for (const [i, line] of ['short', 'long'].entries()) {
              if (i) await advance(page)
              const frame = await geometry(page, i, false)
              if (
                frame.height !== clean.height ||
                frame.top !== clean.top ||
                frame.left !== clean.left ||
                frame.text !== lines[i]
              )
                throw new Error('ADV 预览中人物位置或对白不一致')
              const scale = frame.height / height
              metrics.push({
                camera,
                viewport: s.name,
                width: s.width,
                height: s.height,
                line,
                actorLeft: frame.left,
                actorWidth: frame.width,
                actorTop: frame.top,
                actorHeight: frame.height,
                boxTop: frame.boxTop,
                sourceCutoffY: (frame.boxTop - frame.top) / scale,
                clamped: pose?.clamped ?? false,
                figure: measure(figure, frame, scale),
                regions: regions.map((r) => measure(r, frame, scale)),
              })
              await page.screenshot({ path: path.join(work, path.basename(game[n * 2 + i])) })
            }
            await stage.press('ArrowLeft')
          }
          if (errors.consoleErrors.length || errors.pageErrors.length)
            throw new Error('ADV 预览出错 ' + JSON.stringify(errors))
        },
        { signal: signal ? AbortSignal.any([signal, deadline]) : deadline },
      )
    } finally {
      server.close()
    }
    signal?.throwIfAborted()
    fs.mkdirSync(out, { recursive: true })
    for (const file of files)
      fs.copyFileSync(path.join(work, path.basename(file)), file, fs.constants.COPYFILE_EXCL)
    return { blind, game, metrics }
  } finally {
    if (path.dirname(work) === path.resolve(os.tmpdir()) && path.basename(work).startsWith('nekos-framing-'))
      fs.rmSync(work, { force: true, recursive: true, maxRetries: 3 })
  }
}
