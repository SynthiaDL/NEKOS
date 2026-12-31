import { For, Show } from 'solid-js'
import type { JSX } from '@solidjs/web'
import { COLOR_THEMES, colorTheme, FONT_SIZES, fontSize, setColorTheme, setFontSize, temporaryPreferences } from '../display.ts'
import { Button } from '../ui/Button.tsx'
import { Select } from '../ui/Field.tsx'
import { turnName, type MenuProps } from './index.tsx'
import styles from './menus.module.css'

function SettingRow(props: { title: string; children: JSX.Element; action: JSX.Element }) {
  return <section class={styles.settingRow}>
    <div><h3>{props.title}</h3>{props.children}</div>
    {props.action}
  </section>
}

export function Settings(props: MenuProps) {
  const { client } = props
  return <section class={styles.settings} id="settings">
    <label>阅读字号<Select id="size" value={fontSize()} onChange={event => setFontSize(event.currentTarget.value)}>
      <For each={FONT_SIZES}>{v => <option value={v}>{v} 像素</option>}</For>
    </Select></label>
    <label>主题<Select id="theme" value={colorTheme()} onChange={event => setColorTheme(event.currentTarget.value)}>
      <For each={Object.entries(COLOR_THEMES)}>{([value, text]) => <option value={value}>{text}</option>}</For>
    </Select></label>
    <p class={styles.sample}>晨光洒在窗台，门铃轻响。</p>
    <Show when={temporaryPreferences()}>
      <small role="status">浏览器限制了本地存储，显示偏好仅在当前页面生效。</small>
    </Show>
    <Show when={client.session()}>{s => <>
      <SettingRow title="场景背景" action={
        <Button id="retry-image" aria-describedby="image-help"
          disabled={props.imageTurn <= 0 || client.busy()} onClick={props.retryImage}>
          {props.imageTurn > 0 ? '重试第 ' + props.imageTurn + ' 回合的背景…' : '重试生成背景'}
        </Button>
      }>
        <small id="image-help">背景没显示时，先在 ADV 里重新播放本页。<Show when={props.imageTurn > 0} fallback="开场无需重新生成。">仍缺图时可在这里重新生成，可能再次收费。切换存档或角色会停止生成。</Show>
        </small>
      </SettingRow>
      <SettingRow title="下载当前分支" action={
        <Button id="export" disabled={!client.online() || client.downloading()}
          onClick={client.download}>{client.downloading() ? '正在下载…' :
            s().count ? '下载 Markdown' : '下载空白记录（0 回合）'}</Button>
      }>
        <small>{s().scene || '自由故事'} · {turnName(s().count)}</small>
        <small>文件不含开场和草稿，请妥善保管。</small>
      </SettingRow>
    </>}</Show>
    <div class={styles.connection}>
      <span id="connection">{client.connection()}</span>
      <Show when={client.state()}><Button variant="danger" id="logout" onClick={() => props.logout()}
        disabled={!client.online()}>解除配对</Button></Show>
    </div>
  </section>
}
