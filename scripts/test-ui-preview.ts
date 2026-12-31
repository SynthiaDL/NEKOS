import assert from 'node:assert/strict'
import { test } from 'node:test'
import { withBrowser } from './browser.ts'
import { localAddress } from './preview-server.ts'
import { uiPreview } from './ui-preview.ts'

test('组件预览仅提供本机样例和构建资源，不开放游戏或源码', async t => {
  const {server, url} = await uiPreview()
  t.after(() => server.close())
  assert.equal(localAddress(server).address, '127.0.0.1')
  for (const name of ['', 'sample', 'index.js', 'app.css', 'adv/adv.css', 'ui.css']) {
    const res = await fetch(url + name)
    assert.equal(res.status, 200, name)
    assert.match(res.headers.get('content-security-policy')!, /default-src 'none'/)
    assert((await res.text()).length > 0)
  }
  for (const name of ['sw.js', 'api/state', 'api/history', 'runtime.toml', 'preview/index.tsx',
    'app.js', 'adv/replay.js', 'ui.css.map', 'licenses.md', 'index.js?v=1'])
    assert.equal((await fetch(url + name)).status, 404, name)
  assert.equal((await fetch(url, {method: 'POST'})).status, 404)
})

test('组件预览跨主题、短长内容、加载与错误，独立视口保留真实布局', async t => {
  const {server, url} = await uiPreview()
  t.after(() => server.close())
  await withBrowser(async ({page, setViewport, errors}) => {
    const requests = new Set<string>()
    page.on('request', req => requests.add(req.url().split('#')[0]))
    await setViewport(1280, 800)
    await page.goto(url)
    const frame = page.frameLocator('iframe')
    const sample = frame.locator('#panel[open]')
    await sample.locator('[data-page=ideas]').waitFor()
    assert.equal(await sample.getAttribute('data-theme'), 'adv')
    await page.getByLabel('主题').selectOption('dark')
    await frame.locator('[data-scheme=dark] #panel[data-theme=text][open]').waitFor()
    await page.getByLabel('主题').selectOption('light')
    await frame.locator('[data-scheme=light] #panel[open]').waitFor()
    await page.getByLabel('视口').selectOption('landscape')
    await page.getByRole('button', {name:'建议'}).click()
    await sample.getByRole('button', {name:'编辑第 2 条建议'}).click()
    await sample.getByRole('button', {name:'替换草稿'}).click()
    await sample.getByText('已模拟替换').waitFor()
    await page.getByLabel('主题').selectOption('adv')
    const stageChoices = frame.locator('dialog#stage-choices[open]')
    await stageChoices.waitFor()
    assert.equal(await sample.count(), 0)
    await stageChoices.getByRole('button', {name:'写方向'}).click()
    await stageChoices.locator('#hint').waitFor()
    await stageChoices.getByRole('button', {name:'看建议'}).click()
    await stageChoices.getByRole('button', {name:'编辑第 2 条建议'}).click()
    await sample.getByRole('button', {name:'替换草稿'}).click()
    await stageChoices.getByText('已模拟替换').waitFor()
    await stageChoices.locator('[data-action=close]').click()
    const reopen = frame.getByRole('button', {name:'重新打开'})
    await reopen.click()
    await stageChoices.waitFor()
    // Tab never focuses underlying elements outside the native modal dialog; Escape closes it cleanly.
    let dialogFocuses = 0
    for (let i = 0; i < 12; i++) {
      await page.keyboard.press('Tab')
      const state = await stageChoices.evaluate(el => {
        const active = el.ownerDocument.activeElement
        return { inside: el.contains(active), body: active === el.ownerDocument.body }
      })
      assert.equal(state.inside || state.body, true)
      if (state.inside) dialogFocuses++
    }
    assert(dialogFocuses >= 6)
    await stageChoices.locator('[data-action=close]').focus()
    await page.keyboard.press('Escape')
    await reopen.waitFor()
    assert.equal(await stageChoices.count(), 0)
    await reopen.click()
    await stageChoices.waitFor()
    await page.getByLabel('主题').selectOption('light')
    await sample.waitFor()
    await page.getByRole('button', {name:'故事回看'}).click()
    await sample.locator('[data-page-index]').first().waitFor()
    assert.equal(await sample.evaluate(el => el.ownerDocument.defaultView!.innerWidth), 844)
    await page.getByLabel('内容').selectOption('long')
    await sample.locator('[data-scroll-area][data-more]').waitFor()
    await sample.locator('[data-page-index]').last().click()
    assert.equal(await sample.locator('[data-page-index]').last().getAttribute('aria-current'), 'page')
    await page.getByRole('button', {name:'基础控件'}).click()
    await page.getByLabel('状态').selectOption('busy')
    await sample.locator('#cancel').waitFor()
    assert.equal(await sample.locator('textarea').isDisabled(), true)
    await sample.locator('#cancel').click()
    await sample.locator('textarea:enabled').waitFor()
    await page.getByLabel('状态').selectOption('error')
    await sample.getByRole('alert').waitFor()
    await sample.locator('[data-action=close]').click()
    await frame.getByRole('button', {name:'重新打开'}).click()
    await sample.waitFor()
    await page.getByLabel('视口').selectOption('follow')
    await page.getByLabel('状态').selectOption('ready')
    for (const [width, height] of [[568, 320], [390, 844]]) {
      await setViewport(width, height, {mobile: true, dpr: 2})
      const frameBox = await page.locator('iframe').boundingBox()
      assert(frameBox && frameBox.y + frameBox.height <= height)
      assert(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth))
      await sample.locator('[data-action=close]').click()
      await frame.getByRole('button', {name:'重新打开'}).click()
    }
    assert.deepEqual(errors.pageErrors, [])
    assert.deepEqual(errors.consoleErrors, [])
    assert.equal(await page.evaluate(async () => (await navigator.serviceWorker.getRegistrations()).length), 0)
    for (const req of requests) assert(req.startsWith(url) && !req.startsWith(url + 'api/'), req)
  })
})
