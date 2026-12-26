// The locally installed FreeMote SDK exposes C bindings. One heap and one
// WebGL context serve the whole stage, including shots with eight actors.
interface Driver {
  GL: {
    init(): void
    createContext(canvas: HTMLCanvasElement, options: WebGLContextAttributes): number
    makeContextCurrent(handle: number): void
    contexts: {GLctx: WebGLRenderingContext}[]
  }
  EmoteDevice_Initialize(): void
  EmoteDevice_Finish(): void
  EmoteDevice_ChangeFrameBufferSize(width: number, height: number): void
  EmoteDevice_SetMaskMode(mode: number): void
  EmoteDevice_SetProtectTranslucentTextureColor(enabled: boolean): void
  EmoteDevice_SetMaskRegionClipping(enabled: boolean): void
  EmoteDevice_CreateEmoteTexture2(width: number, height: number): number
  EmoteDevice_DeleteEmoteTexture2(texture: number): void
  EmoteDevice_GetEmoteTexture2Tex(texture: number): WebGLTexture
  EmotePlayer_Initialize(files: Uint8Array[]): number
  EmotePlayer_GetCharaProfile(player: number, label: string): number
  EmotePlayer_SetMeshDivisionRatio(player: number, ratio: number): void
  EmotePlayer_SetCoord(player: number, x: number, y: number, duration: number, ease: number): void
  EmotePlayer_SetScale(player: number, scale: number, duration: number, ease: number): void
  EmotePlayer_SetColor(player: number, r: number, g: number, b: number, a: number, duration: number, ease: number): void
  EmotePlayer_SetVariable(player: number, label: string, value: number, duration: number, ease: number): void
  EmotePlayer_PlayTimeline(player: number, name: string, flags: number): void
  EmotePlayer_Update(player: number, frames: number): void
  EmotePlayer_DrawToTexture2(player: number, texture: number): void
  EmotePlayer_Finish(player: number): void
}

type Loader = HTMLScriptElement & {createDevice?: (config: {TOTAL_MEMORY: number}) => Driver}
function instantiate(create: (config: {TOTAL_MEMORY: number}) => Driver) {
  try { return create({TOTAL_MEMORY: 1024 ** 3}) }
  catch { return create({TOTAL_MEMORY: 512 * 1024 * 1024}) }
}

function loadDriver(url: string, signal: AbortSignal, doc: Document) {
  return new Promise<NonNullable<Loader['createDevice']>>((resolve, reject) => {
    signal.throwIfAborted()
    const script: Loader = doc.createElement('script')
    const timeout = setTimeout(fail, 60_000)
    function remove() {
      clearTimeout(timeout)
      signal.removeEventListener('abort', fail)
      script.onload = script.onerror = null
      script.remove()
    }
    function fail() {
      remove()
      reject(Error('待机驱动不可用'))
    }
    script.onload = () => {
      remove()
      if (signal.aborted || !script.createDevice) return reject(Error('待机驱动不可用'))
      resolve(script.createDevice)
    }
    signal.addEventListener('abort', fail, {once: true})
    script.onerror = fail
    script.src = url
    doc.head.append(script)
  })
}

// Blit the SDK's straight-alpha texture to the premultiplied drawing buffer.
// Each actor gets a separate 2D canvas so all existing CSS tracks still apply.
function blitter(gl: WebGLRenderingContext) {
  const createdProgram = gl.createProgram()
  if (!createdProgram) throw Error('无法初始化待机着色器')
  const program: WebGLProgram = createdProgram
  function attach(kind: number, source: string) {
    const shader = gl.createShader(kind)
    if (!shader) throw Error('无法初始化待机着色器')
    gl.shaderSource(shader, source)
    gl.compileShader(shader)
    gl.attachShader(program, shader)
    gl.deleteShader(shader)
  }
  attach(gl.VERTEX_SHADER, `
    attribute vec2 pos;
    varying vec2 uv;
    void main() {
      uv = pos * .5 + .5;
      gl_Position = vec4(pos, 0., 1.);
    }`)
  attach(gl.FRAGMENT_SHADER, `
    precision mediump float;
    varying vec2 uv;
    uniform sampler2D sprite;
    void main() {
      vec4 color = texture2D(sprite, uv);
      gl_FragColor = vec4(color.rgb * color.a, color.a);
    }`)
  gl.bindAttribLocation(program, 0, 'pos')
  gl.linkProgram(program)
  if (!gl.getProgramParameter(program, gl.LINK_STATUS)) throw Error('无法初始化待机着色器')
  const vertices = gl.createBuffer()
  if (!vertices) throw Error('无法初始化待机着色器')
  gl.bindBuffer(gl.ARRAY_BUFFER, vertices)
  gl.bufferData(gl.ARRAY_BUFFER, new Float32Array([-1,-1, 3,-1, -1,3]), gl.STATIC_DRAW)
  if (gl.isContextLost() || gl.getError() !== gl.NO_ERROR) throw Error('无法初始化待机着色器')
  return (texture: WebGLTexture) => {
    gl.bindFramebuffer(gl.FRAMEBUFFER, null)
    gl.viewport(0, 0, gl.drawingBufferWidth, gl.drawingBufferHeight)
    gl.disable(gl.SCISSOR_TEST)
    gl.disable(gl.BLEND)
    gl.disable(gl.STENCIL_TEST)
    gl.useProgram(program)
    gl.bindBuffer(gl.ARRAY_BUFFER, vertices)
    gl.enableVertexAttribArray(0)
    gl.vertexAttribPointer(0, 2, gl.FLOAT, false, 0, 0)
    gl.activeTexture(gl.TEXTURE0)
    gl.bindTexture(gl.TEXTURE_2D, texture)
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MIN_FILTER, gl.LINEAR)
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MAG_FILTER, gl.LINEAR)
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_S, gl.CLAMP_TO_EDGE)
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_T, gl.CLAMP_TO_EDGE)
    gl.drawArrays(gl.TRIANGLES, 0, 3)
    gl.bindTexture(gl.TEXTURE_2D, null)
  }
}

export type IdleTimelines = { main: string, waiting: string }
export type IdleFrame = { eyeX: number, eyeY: number, scale: number, timelines: IdleTimelines }
export type Device = Awaited<ReturnType<typeof createDevice>>
export type Player = ReturnType<Device['open']>

function driverFrame() {
  // Removing a script alone does not stop its request. Discard its document
  // on abort. The SDK also checks WebGL objects against its own constructors,
  // so create the rendering context in that same document.
  const host = document.createElement('iframe')
  host.hidden = true
  document.body.append(host)
  const doc = host.contentDocument
  if (!doc) {
    host.remove()
    throw Error('待机驱动不可用')
  }
  return {host, doc}
}

// The driver must run in its own same-origin document. Download the script
// without allocating the SDK heap or WebGL context until an actor needs it.
export async function prepareDriver(url: string, signal: AbortSignal) {
  signal.throwIfAborted()
  const {host, doc} = driverFrame()
  const discard = () => host.remove()
  signal.addEventListener('abort', discard, {once:true})
  const release = () => signal.removeEventListener('abort', discard)
  try {
    const factory = await loadDriver(url, signal, doc)
    signal.throwIfAborted()
    return {host, doc, factory, release}
  } catch (error) {
    release()
    discard()
    throw error
  }
}

export async function createDevice(url: string, source: {width: number, height: number}, signal: AbortSignal,
    prepared?: Awaited<ReturnType<typeof prepareDriver>>) {
  signal.throwIfAborted()
  prepared?.release()
  const {host, doc} = prepared ?? driverFrame()
  const canvas = doc.createElement('canvas')
  const options: WebGLContextAttributes = {
    powerPreference: 'high-performance',
    alpha: true, depth: false, stencil: true, antialias: true
  }
  const context = canvas.getContext('webgl', options)
  if (!context) {
    host.remove()
    throw Error('WebGL 不可用')
  }
  const gl: WebGLRenderingContext = context
  let lost = false
  let closed = false
  let initialized = false
  let sdk: Driver | undefined
  const onContextLost = (event: Event) => {
    event.preventDefault()
    lost = true
  }
  canvas.addEventListener('webglcontextlost', onContextLost)
  const close = () => {
    if (closed) return
    closed = true
    lost = true
    if (!gl.isContextLost()) gl.getExtension('WEBGL_lose_context')?.loseContext()
    host.remove()
  }
  signal.addEventListener('abort', close, {once: true})
  try {
    const factory = prepared?.factory ?? await loadDriver(url, signal, doc)
    signal.throwIfAborted()
    sdk = instantiate(factory)
    sdk.GL.init()
    const handle = sdk.GL.createContext(canvas, options)
    sdk.GL.makeContextCurrent(handle)
    if (sdk.GL.contexts[handle]?.GLctx !== gl) throw Error('无法绑定待机画布')
    const blit = blitter(gl)
    sdk.EmoteDevice_Initialize()
    initialized = true
    sdk.EmoteDevice_SetMaskMode(1)
    sdk.EmoteDevice_SetProtectTranslucentTextureColor(true)
    sdk.EmoteDevice_SetMaskRegionClipping(true)
    const driver = sdk
    let texture = 0
    let destroyed = false
    function resize(width: number) {
      if (texture && canvas.width === width) return
      if (texture) driver.EmoteDevice_DeleteEmoteTexture2(texture)
      canvas.width = width
      canvas.height = Math.round(width * source.height / source.width)
      driver.EmoteDevice_ChangeFrameBufferSize(width, canvas.height)
      texture = driver.EmoteDevice_CreateEmoteTexture2(width, canvas.height)
      if (!texture || lost || gl.isContextLost() || gl.getError() !== gl.NO_ERROR) throw Error('待机纹理分配失败')
    }
    function open(data: Uint8Array, frame: IdleFrame, target: HTMLCanvasElement) {
      const ctx = target.getContext('2d')
      if (!ctx) throw Error('无法创建立绘图层')
      const id = driver.EmotePlayer_Initialize([data])
      if (!id) throw Error('待机型号不可用')
      const finish = () => driver.EmotePlayer_Finish(id)
      try {
        const eye = driver.EmotePlayer_GetCharaProfile(id, 'eye')
        driver.EmotePlayer_SetMeshDivisionRatio(id, 1)
        for (const channel of 'RGBA') driver.EmotePlayer_SetVariable(id, '_global' + channel, 255, 0, 0)
        driver.EmotePlayer_SetColor(id, .5, .5, .5, 1, 0, 0)
        driver.EmotePlayer_PlayTimeline(id, frame.timelines.main, 1)
        driver.EmotePlayer_PlayTimeline(id, frame.timelines.waiting, 3)
        let pixels = 0
        return {finish, draw(ms: number) {
          if (lost || gl.isContextLost()) throw Error('待机绘制失败')
          if (pixels !== canvas.width) {
            target.width = pixels = canvas.width
            target.height = canvas.height
            ctx.globalCompositeOperation = 'copy'
            const ratio = pixels / source.width
            driver.EmotePlayer_SetScale(id, frame.scale * ratio, 0, 0)
            driver.EmotePlayer_SetCoord(id, (frame.eyeX - source.width / 2) * ratio,
              (frame.eyeY - source.height / 2 - eye * frame.scale) * ratio, 0, 0)
          }
          driver.EmotePlayer_Update(id, ms * 60 / 1000)
          driver.EmotePlayer_DrawToTexture2(id, texture)
          blit(driver.EmoteDevice_GetEmoteTexture2Tex(texture))
          if (lost || gl.isContextLost()) throw Error('待机绘制失败')
          ctx.drawImage(canvas, 0, 0)
        }}
      } catch (error) {
        finish()
        throw error
      }
    }
    function destroy() {
      if (destroyed) return
      destroyed = true
      canvas.removeEventListener('webglcontextlost', onContextLost)
      signal.removeEventListener('abort', close)
      try {
        if (texture) {
          driver.EmoteDevice_DeleteEmoteTexture2(texture)
          texture = 0
        }
        driver.EmoteDevice_Finish()
      } finally {
        close()
      }
    }
    return {open, resize, destroy}
  } catch (error) {
    if (initialized && sdk) {
      try { sdk.EmoteDevice_Finish() } catch { /* device lost */ }
    }
    canvas.removeEventListener('webglcontextlost', onContextLost)
    signal.removeEventListener('abort', close)
    close()
    throw error
  }
}
