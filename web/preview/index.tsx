import { createSignal, For, onSettled, Show } from 'solid-js'
import { render } from '@solidjs/web'
import { Button } from '../ui/Button.tsx'
import { Select } from '../ui/Field.tsx'
import { Theme } from '../ui/Theme.tsx'
import { Sample, examples, type Example } from './Sample.tsx'
import styles from './preview.module.css'

const themes = {adv: 'ADV', light: '文字 · 浅色', dark: '文字 · 深色'}
const states = {ready: '正常', busy: '等待中', error: '异常'}
const lengths = {short: '短内容', long: '长内容'}
const sizes = {
  follow: {label: '跟随窗口', width: undefined, height: undefined},
  desktop: {label: '桌面横屏', width: 1440, height: 900},
  tablet: {label: '平板横屏', width: 1024, height: 768},
  landscape: {label: '手机横屏', width: 844, height: 390},
  portrait: {label: '手机竖屏', width: 390, height: 844},
  keyboard: {label: '键盘占位', width: 844, height: 225},
}

function keyOf<T extends object>(values: T, key: string): key is keyof T & string {
  return Object.hasOwn(values, key)
}

// Only the preview's own, enumerated example states can enter the frame.
function readSample() {
  const [example, theme, state, length] = location.hash.slice(1).split('/')
  if (!keyOf(examples, example) || !keyOf(themes, theme) ||
      !keyOf(states, state) || !keyOf(lengths, length)) return null
  return {example, theme, state, long: length === 'long'}
}

function Frame() {
  const [sample, setSample] = createSignal(readSample())
  onSettled(() => {
    const update = () => setSample(readSample())
    window.addEventListener('hashchange', update)
    return () => window.removeEventListener('hashchange', update)
  })
  return <Show when={sample()} keyed fallback={<a href="/">返回组件预览</a>}>
    {value => <Sample {...value}/>}
  </Show>
}

function Picker<T extends Record<string, string>>(props: {
  label: string, values: T, value: keyof T & string, disabled?: boolean, pick: (key: keyof T & string) => void
}) {
  return <label>{props.label}<Select value={props.value} disabled={props.disabled} onChange={event => {
    const key = event.currentTarget.value
    if (keyOf(props.values, key)) props.pick(key)
  }}>
    <For each={Object.entries(props.values)}>{([key, label]) => <option value={key}>{label}</option>}</For>
  </Select></label>
}

function Gallery() {
  const [example, setExample] = createSignal<Example>('menu')
  const [theme, setTheme] = createSignal<keyof typeof themes>('adv')
  const [state, setState] = createSignal<keyof typeof states>('ready')
  const [length, setLength] = createSignal<keyof typeof lengths>('short')
  const [device, setDevice] = createSignal<keyof typeof sizes>('follow')
  const [area, setArea] = createSignal({width: 0, height: 0})
  let canvas!: HTMLDivElement
  onSettled(() => {
    const observer = new ResizeObserver(([entry]) => {
      setArea({width: entry.contentRect.width, height: entry.contentRect.height})
    })
    observer.observe(canvas)
    return () => observer.disconnect()
  })
  const width = () => sizes[device()].width ?? area().width
  const height = () => sizes[device()].height ?? area().height
  const scale = () => width() && height() ? Math.min(1, area().width / width(), area().height / height()) : 1
  return <Theme theme="text" scheme="light" class={styles.gallery}>
    <header class={styles.heading}>
      <h1><b>NEKOS</b>组件预览</h1>
      <span>本地示例 · 操作不写入存档</span>
    </header>
    <div class={styles.workspace}>
      <nav aria-label="组件" class={styles.navigation}>
        <For each={Object.entries(examples)}>{([key, label]) =>
          <Button variant="quiet" aria-pressed={example() === key ? 'true' : 'false'}
            onClick={() => { if (keyOf(examples, key)) setExample(key) }}>{label}</Button>
        }</For>
      </nav>
      <main class={styles.main}>
        <div class={styles.toolbar}>
          <Picker label="主题" values={themes} value={theme()} pick={setTheme}/>
          <label>视口<Select value={device()} onChange={e => {
            const key = e.currentTarget.value
            if (keyOf(sizes, key)) setDevice(key)
          }}>
            <For each={Object.entries(sizes)}>{([key, item]) =>
              <option value={key}>{item.label}{item.width ? ' ' + item.width + ' × ' + item.height : ''}</option>
            }</For>
          </Select></label>
          <Picker label="状态" values={states} value={state()} pick={setState}/>
          <Picker label="内容" values={lengths} value={length()} pick={setLength}
            disabled={example() === 'menu' || example() === 'help'}/>
        </div>
        <div class={styles.canvas} ref={canvas}>
          <iframe title="交互示例" src={'/sample#' + [example(), theme(), state(), length()].join('/')}
            width={width()} height={height()} style={{transform: 'translate(-50%, -50%) scale(' + scale() + ')'}}/>
        </div>
        <footer class={styles.footer}>
          <span>{examples[example()]} · {themes[theme()]}</span>
          <span>{Math.round(width())} × {Math.round(height())}　{Math.round(scale() * 100)}%</span>
        </footer>
      </main>
    </div>
  </Theme>
}

render(location.pathname === '/sample' ? Frame : Gallery, document.body)
