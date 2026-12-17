import assert from 'node:assert/strict'
import { execFileSync, spawn, spawnSync } from 'node:child_process'
import { once } from 'node:events'
import { mkdtemp, mkdir, readFile, realpath, rm, writeFile } from 'node:fs/promises'
import { createServer } from 'node:http'
import { tmpdir } from 'node:os'
import { basename, dirname, join, resolve } from 'node:path'
import { setTimeout as delay } from 'node:timers/promises'

const executable = resolve(process.argv[2] ?? 'src-tauri/target/debug/fast-aria2-streamer.exe')
const workspace = await mkdtemp(join(tmpdir(), 'fast-aria2-desktop-test-'))
const profile = join(workspace, 'profile')
const clip = join(workspace, 'fixture.mp4')
const generate = spawnSync('ffmpeg', ['-hide_banner', '-loglevel', 'error', '-f', 'lavfi',
  '-i', 'testsrc2=size=640x360:rate=24', '-t', '55', '-an', '-c:v', 'libx264', '-preset',
  'ultrafast', '-threads', '2', '-g', '48', '-b:v', '1400k', '-maxrate', '1400k',
  '-bufsize', '2800k', '-pix_fmt', 'yuv420p', '-movflags', '+faststart', clip])
assert.equal(generate.status, 0, generate.stderr?.toString() ?? 'No se encontró FFmpeg.')
const bytes = await readFile(clip)
assert.ok(bytes.length > 5 * 1024 * 1024)

const events = []
let allowSettingCookie = true
let blockedAdRequests = 0
const requests = []
const listen = async (server) => {
  server.listen(0, '127.0.0.1')
  await once(server, 'listening')
  return server.address().port
}
const fixture = createServer(async (req, res) => {
  const url = new URL(req.url, 'http://127.0.0.1')
  const name = url.pathname.split('/').filter(Boolean).at(-1)
  if (url.searchParams.has('__fast_aria2')) {
    events.push({kind: 'synthetic-leak'})
    res.writeHead(410).end()
    return
  }
  if (url.pathname === '/ads/desktop-test.js') {
    blockedAdRequests++
    res.writeHead(200, { 'Content-Type': 'application/javascript', 'Cache-Control': 'no-store' })
    res.end('window.fixtureAdRan = true')
    return
  }
  if (url.pathname === '/ad-test') {
    const mode = url.searchParams.get('mode')
    res.writeHead(200, { 'Content-Type': 'text/html', 'Cache-Control': 'no-store' })
    const script = 'http://ad.doubleclick.net:' + fixture.address().port + '/ads/desktop-test.js?mode=' + mode
    res.end('<!doctype html><title>Prueba de AdGuard</title><script>' +
      'const ad=document.createElement("script"); ad.src=' + JSON.stringify(script) + ';' +
      'ad.onload=()=>navigator.sendBeacon("/event",' + JSON.stringify(JSON.stringify({kind:'ad-loaded', mode})) + ');' +
      'ad.onerror=()=>navigator.sendBeacon("/event",' + JSON.stringify(JSON.stringify({kind:'ad-blocked', mode})) + ');' +
      'document.head.append(ad);</script>')
    return
  }
  if (url.pathname === '/watch') {
    const id = 'KxentXvGgGQ'
    const mode = url.searchParams.get('mode')
    res.writeHead(200, { 'Content-Type': 'text/html', 'Cache-Control': 'no-store',
      'Set-Cookie': 'fixture_session=valid; Path=/; HttpOnly; Max-Age=3600; SameSite=Lax' })
    if (mode === 'challenge') {
      res.end('<!doctype html><title>Verificación</title><h1>Verificación manual simulada</h1>')
      return
    }
    const progressive = { src: '/latest_version?id=' + id + '&itag=18', type: 'video/mp4' }
    const dash = { src: '/api/manifest/dash/id/' + id + '?local=true', type: 'application/dash+xml' }
    res.end(`<!doctype html><title>Invidious fixture</title><div id="player" class="video-js">
      <video controls muted preload="none"></video></div>
      <script type="application/json" id="video_data">${JSON.stringify({ id, params: {quality:'dash'} })}</script>
      <script>
      const video = document.querySelector('video');
      const progressive = ${JSON.stringify(progressive)}, dash = ${JSON.stringify(dash)};
      const sources = ${mode === 'no-mp4' ? '[dash]' : '[dash, progressive]'};
      let active = dash;
      const player = {
        currentSource: () => active,
        currentSources: () => sources,
        paused: () => video.paused,
        currentTime: (time) => time === undefined ? video.currentTime : (video.currentTime = time),
        playbackRate: (rate) => rate === undefined ? video.playbackRate : (video.playbackRate = rate),
        one: (type, listener) => video.addEventListener(type, listener, {once:true}),
        on: (type, listener) => video.addEventListener(type, listener),
        off: (type, listener) => video.removeEventListener(type, listener),
        play: () => video.play(),
        load: () => video.load(),
        src: (source) => {
          active = source;
          video.src = source === dash ? URL.createObjectURL(new MediaSource()) : source.src;
        },
      };
      videojs = { getPlayer: (id) => id === 'player' ? player : null };
      player.src(dash);
      </script>`)
    return
  }
  if (url.pathname === '/hls-test') {
    res.writeHead(200, { 'Content-Type': 'text/html', 'Cache-Control': 'no-store' })
    res.end(`<!doctype html><title>HLS fixture</title>
      <iframe src="${providerBase}/player"></iframe>`)
    return
  }
  if (url.pathname === '/latest_version') {
    const authorized = url.searchParams.get('id') === 'KxentXvGgGQ' && url.searchParams.get('itag') === '18'
      && req.headers.cookie?.includes('fixture_session=valid')
    events.push({kind: 'invidious-redirect', authorized: Boolean(authorized)})
    res.writeHead(authorized ? 302 : 403, {Location: '/videoplayback?mime=video%2Fmp4&token=synthetic-test',
      'Cache-Control': 'no-store'}).end()
    return
  }
  if (url.pathname === '/get_file/signed-on.mp4/') {
    const authorized = url.searchParams.get('token') === 'synthetic-test' && req.headers.cookie?.includes('fixture_session=valid')
    events.push({ kind: 'fixture-redirect', authorized: Boolean(authorized) })
    if (!authorized) {
      res.writeHead(403).end()
      return
    }
    res.writeHead(302, { Location: '/media/on.mp4/?token=synthetic-test', 'Cache-Control': 'no-store' }).end()
    return
  }
  if (url.pathname.startsWith('/movie/')) {
    const mode = name
    res.writeHead(200, {
      'Content-Type': 'text/html',
      'Cache-Control': 'no-store',
      'Content-Security-Policy': "media-src 'self'; script-src 'unsafe-inline'",
      ...(allowSettingCookie ? { 'Set-Cookie': 'fixture_session=valid; Path=/; HttpOnly; Max-Age=3600; SameSite=Lax' } : {}),
    })
    res.end('<!doctype html><meta charset="utf-8"><title>Video de prueba</title>' +
      '<style>body{font-family:system-ui;background:#151925;color:#f0f3fa;margin:0;padding:20px}video{width:100%;max-height:70vh}</style>' +
      '<h1>Video de prueba</h1><video controls autoplay muted src="' +
      (mode === 'on' ? '/get_file/signed-on.mp4/?token=synthetic-test' : '/media/' + mode + '.mp4') + '"></video>' +
      '<script>const v = document.querySelector("video"), mode = ' + JSON.stringify(mode) + ';' +
      'const s = performance.now(); let phase = 0;' +
      'function mark(kind){const u=new URL(v.currentSrc || location.href);' +
      'navigator.sendBeacon("/event",JSON.stringify({kind,mode,ms:Math.round(performance.now()-s),' +
      'mediaTime:v.currentTime,buffered:v.buffered.length?v.buffered.end(v.buffered.length-1):0,' +
      'accelerated:u.searchParams.has("__fast_aria2")}));}' +
      'v.addEventListener("playing",()=>mark("playing"));' +
      'Promise.race([Promise.resolve().then(()=>window.__TAURI_INTERNALS__?.invoke("snapshot")),' +
      'new Promise(resolve=>setTimeout(resolve,650))]).then(state=>mark(state?"ipc-exposed":"ipc-blocked"),()=>mark("ipc-blocked"));' +
      'v.addEventListener("error",()=>navigator.sendBeacon("/event",JSON.stringify({kind:"error",mode,code:v.error?.code,message:v.error?.message})));' +
      'document.addEventListener("securitypolicyviolation",(e)=>navigator.sendBeacon("/event",JSON.stringify({kind:"csp",mode,directive:e.violatedDirective})));' +
      'const check=()=>{' +
      'const accelerated=new URL(v.currentSrc || location.href).searchParams.has("__fast_aria2");' +
      'if(v.seeking || v.readyState<2 || (mode==="on" && !accelerated))return;' +
      'if(phase===0 && v.currentTime>0.2){phase=1;mark("seek-start");v.currentTime=42;}' +
      'else if(phase===1 && Math.abs(v.currentTime-42)<1){phase=2;mark("seek-forward");v.currentTime=4;}' +
      'else if(phase===2 && Math.abs(v.currentTime-4)<1){phase=3;mark("seek-back");}' +
      '};v.addEventListener("timeupdate",check);v.addEventListener("seeked",check);' +
      'v.addEventListener("canplay",check);' +
      '</script>')
    return
  }
  if (url.pathname === '/check-session') {
    const kind = req.headers.cookie?.includes('fixture_session=valid') ? 'session-valid' : 'no-session'
    events.push({ kind })
    res.end(kind)
    return
  }
  if (url.pathname === '/event' && req.method === 'POST') {
    let body = ''
    for await (const chunk of req) body += chunk
    events.push(JSON.parse(body))
    res.writeHead(204).end()
    return
  }
  if ((!url.pathname.startsWith('/media/') && url.pathname !== '/videoplayback') ||
      !req.headers.cookie?.includes('fixture_session=valid')) {
    res.writeHead(403).end()
    return
  }
  const match = /^bytes=(\d+)-(\d*)$/.exec(req.headers.range ?? '')
  const supportsRange = name !== 'fallback.mp4'
  const partial = supportsRange && Boolean(match)
  const start = partial ? Number(match[1]) : 0
  const end = partial && match[2] ? Math.min(bytes.length - 1, Number(match[2])) : bytes.length - 1
  if (start > end) { res.writeHead(416, { 'Content-Range': 'bytes */' + bytes.length }).end(); return }
  const request = { name, start, end, sent: 0, openedAt: performance.now(), closedAt: 0 }
  res.once('close', () => { request.closedAt = performance.now() })
  requests.push(request)
  res.writeHead(partial ? 206 : 200, {
    'Content-Type': name === 'on.mp4' ? 'application/octet-stream' : 'video/mp4',
    'Content-Length': end - start + 1, 'Cache-Control': 'no-store',
    ETag: '"fast-aria-fixture-v1"',
    ...(supportsRange ? { 'Accept-Ranges': 'bytes' } : {}),
    ...(partial ? { 'Content-Range': 'bytes ' + start + '-' + end + '/' + bytes.length } : {}),
  })
  if (req.method === 'HEAD') { res.end(); return }
  res.flushHeaders()
  if (start === end) { res.end(bytes.subarray(start, end + 1)); return }
  for (let pos = start; pos <= end && !res.destroyed; pos += 32768) {
    const chunk = bytes.subarray(pos, Math.min(pos + 32768, end + 1))
    request.sent += chunk.length
    res.write(chunk)
    await delay(32)
  }
  if (!res.destroyed) res.end()
})
const base = 'http://127.0.0.1:' + await listen(fixture)
const provider = createServer(async (req, res) => {
  const url = new URL(req.url, 'http://127.0.0.1')
  if (url.pathname === '/player') {
    res.writeHead(200, { 'Content-Type': 'text/html', 'Cache-Control': 'no-store' })
    res.end(`<!doctype html><script>
      const results = [], started = [];
      const delay = (ms) => new Promise((done) => setTimeout(done, ms));
      class OriginalLoader {
        constructor() {
          this.stats = { retry: 0, aborted: false, loading: { start:0, first:0, end:0 } };
          this.controller = new AbortController();
        }
        load(context, options, callbacks) {
          started.push(context.frag.level + ':' + context.frag.sn);
          const start = performance.now();
          fetch(context.url, { signal:this.controller.signal }).then(async (response) => {
            if (!response.ok) return callbacks.onError({code:response.status});
            const data = await response.arrayBuffer();
            this.stats.loading = {start, first:start, end:performance.now()};
            const result = {data, url:context.url};
            if (context.frag.level !== 0) result.code = response.status;
            callbacks.onSuccess(result, this.stats, context, context.frag.level !== 0 ? response : undefined);
          }).catch(() => { if (!this.controller.signal.aborted) callbacks.onError({code:500}); });
        }
        destroy() { this.controller.abort(); }
        abort() { this.destroy(); }
      }
      const makeDetails = (level) => ({ live:false, startSN:0, encryptedFragments:[],
        fragments:Array.from({length:10}, (_, sn) => ({ level, sn, type:'main',
          url:location.origin + '/seg/' + level + '/' + sn, duration:4 })) });
      window.Hls = class {
        static Events = {DESTROYING:'destroying'};
        config = {loader:OriginalLoader};
        media = {};
        levels = [makeDetails(0), makeDetails(1), makeDetails(2)].map((details) => ({details}));
        once() {}
      };
      const hls = new Hls();
      hls.levels[2].details.encryptedFragments = [hls.levels[2].details.fragments[0]];
      const load = (level, sn) => {
        const frag = hls.levels[level].details.fragments[sn];
        const Loader = hls.config.fLoader ?? hls.config.loader;
        const loader = new Loader(hls.config);
        return new Promise((resolve, reject) => loader.load({frag, url:frag.url, responseType:'arraybuffer'}, {}, {
          onSuccess: ({data}) => { results.push([level, sn, new Uint8Array(data)[0]]); loader.destroy(); resolve(); },
          onError: reject,
        }));
      };
      async function run() {
        try {
          await delay(500);
          await load(0, 0);
          await delay(500);
          await load(0, 1);
          await load(1, 0);
          await delay(500);
          // This prefetched segment's first normal request fails. Retrying through
          // the unmodified loader produces the requested segment.
          await load(1, 1);
          await load(2, 0);
          // Return to an eligible rendition before checking its current status.
          await load(1, 0);
          await delay(200);
          return { results, started, metrics:window.__fastAriaHlsMetrics };
        } catch (error) { return { error:String(error?.code ?? error), results, started }; }
      }
      run().then((report) => fetch(${JSON.stringify(base + '/event')}, {
        method:'POST', mode:'no-cors', body:JSON.stringify({kind:'hls-fixture', ...report}),
      }));
      </script>`)
    return
  }
  const segment = /^\/seg\/(\d)\/(\d)$/.exec(url.pathname)
  if (!segment) { res.writeHead(404).end(); return }
  const [_, level, index] = segment
  if (level === '1' && index === '1' && !events.some((event) => event.kind === 'hls-rejected')) {
    events.push({kind:'hls-rejected'})
    res.writeHead(403).end()
    return
  }
  await delay(40 + Number(index) * 20)
  res.writeHead(200, { 'Content-Type': 'video/mp2t', 'Cache-Control': 'no-store' })
  res.end(Buffer.from([Number(level) * 10 + Number(index)]))
})
const providerBase = 'http://127.0.0.1:' + await listen(provider)
const reserving = createServer()
const debugPort = await listen(reserving)
await new Promise((done) => reserving.close(done))
const debugAddr = 'http://127.0.0.1:' + debugPort
const reservingSite = createServer()
const sitePort = await listen(reservingSite)
await new Promise((done) => reservingSite.close(done))
const siteAddr = 'http://127.0.0.1:' + sitePort

async function waitFor(test, description, timeout = 24000) {
  const limit = Date.now() + timeout
  let failure
  while (Date.now() < limit) {
    try {
      const value = await test()
      if (value) return value
    } catch (error) { failure = error }
    await delay(120)
  }
  throw new Error('Tiempo agotado: ' + description + (failure ? ' (' + failure + ')' : ''))
}

let child
let diagnostics = ''
async function launch() {
  diagnostics = ''
  child = spawn(executable, [], {
    env: {
      ...process.env, FAST_ARIA2_TEST_DATA: profile,
      FAST_ARIA2_TEST_CHROME_PORT: String(debugPort), FAST_ARIA2_TEST_SITE_PORT: String(sitePort),
      FAST_ARIA2_INVIDIOUS_FIXTURE_PORT: String(fixture.address().port),
      FAST_ARIA2_HLS_FIXTURE_HOST: String(fixture.address().port),
      FAST_ARIA2_HLS_FIXTURE_PROVIDER: String(provider.address().port),
      FAST_ARIA2_HLS_TRACE: '1',
      WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS: '--no-proxy-server --host-resolver-rules="MAP ad.doubleclick.net 127.0.0.1"',
    },
    windowsHide: true,
  })
  child.stderr.on('data', (line) => { diagnostics += line })
  await waitFor(async () => {
    if (child.exitCode !== null) throw new Error('La aplicación terminó con ' + child.exitCode + '\n' + diagnostics)
    return (await fetch(debugAddr + '/json/list')).ok
  }, 'puerto DevTools de WebView2')
}

async function evaluate(target, expression, returnByValue = true) {
  const socket = new WebSocket(target.webSocketDebuggerUrl)
  await once(socket, 'open')
  try {
    const reply = new Promise((accept, reject) => {
      const timer = setTimeout(() => reject(new Error('CDP Runtime.evaluate sin respuesta')), 22000)
      socket.addEventListener('message', ({ data }) => {
        const message = JSON.parse(data)
        if (message.id !== 1) return
        clearTimeout(timer)
        if (message.error || message.result.exceptionDetails) reject(new Error(JSON.stringify(message.error ?? message.result.exceptionDetails)))
        else accept(message.result.result.value)
      })
    })
    socket.send(JSON.stringify({ id: 1, method: 'Runtime.evaluate',
      params: { expression, returnByValue, awaitPromise: true } }))
    return await reply
  } finally { socket.close() }
}

async function targets() {
  return await (await fetch(debugAddr + '/json/list')).json()
}

async function clickProgressive(page) {
  const { x, y, width, height } = await evaluate(page,
    'document.querySelector("[data-fast-aria-progressive]").getBoundingClientRect().toJSON()')
  const socket = new WebSocket(page.webSocketDebuggerUrl)
  await once(socket, 'open')
  try {
    for (const [id, type] of [[1, 'mousePressed'], [2, 'mouseReleased']]) {
      const result = once(socket, 'message')
      socket.send(JSON.stringify({ id, method: 'Input.dispatchMouseEvent', params: {
        type, x: x + width / 2, y: y + height / 2, button: 'left', clickCount: 1,
      }}))
      const [response] = await result
      assert.equal(JSON.parse(response.data).error, undefined)
    }
  } finally { socket.close() }
}

async function chrome() {
  return await waitFor(async () => (await targets()).find((page) => page.url.includes('tauri.localhost')
    || page.url.startsWith('tauri://localhost') || page.url.startsWith('http://127.0.0.1:1420')), 'interfaz de la aplicación')
}
const shell = (script) => execFileSync('powershell.exe',
  ['-NoProfile', '-NonInteractive', '-Command', script], { encoding: 'utf8', windowsHide: true }).trim()
function ariaProcesses() {
  return shell('@(Get-Process -Name aria2c -ErrorAction SilentlyContinue | ForEach-Object { "$($_.Id):$($_.MainWindowHandle)" }) -join ","')
    .split(',').filter(Boolean)
}
const beforeAria = new Set(ariaProcesses().map((process) => process.split(':')[0]))
const sidecars = () => ariaProcesses().filter((process) => !beforeAria.has(process.split(':')[0])).join(',')
async function stop() {
  if (!child || child.exitCode !== null) return
  const result = shell('(Get-Process -Id ' + child.pid + ' -ErrorAction Stop).CloseMainWindow()')
  assert.equal(result, 'True', 'El cierre debe pasar por la ventana nativa.')
  await waitFor(() => child.exitCode !== null, 'salida de la aplicación')
  assert.equal(child.exitCode, 0)
}

const findEvent = (mode, kind, predicate = () => true) => events.find((event) =>
  event.mode === mode && event.kind === kind && predicate(event))
const call = (page, command, payload = {}) => evaluate(page,
  'window.__TAURI_INTERNALS__.invoke(' + JSON.stringify(command) + ',' + JSON.stringify(payload) + ')')
const screenshot = async (page, destination) => {
  if (!destination) return
  const socket = new WebSocket(page.webSocketDebuggerUrl)
  await once(socket, 'open')
  try {
    const response = new Promise((accept) => socket.addEventListener('message', ({ data }) => {
      const parsed = JSON.parse(data)
      if (parsed.id === 1) accept(parsed)
    }))
    socket.send(JSON.stringify({ id: 1, method: 'Page.captureScreenshot', params: { format: 'png' } }))
    const output = await response
    await writeFile(destination, Buffer.from(output.result.data, 'base64'))
  } finally { socket.close() }
}

try {
  await mkdir(profile, { recursive: true })
  await launch()
  let page = await chrome()
  const snapshot = () => call(page, 'snapshot')
  const browse = (action) => call(page, 'browse', { action })
  const initial = await waitFor(async () => {
    const state = await snapshot()
    return state.tabs.length === 1 && await evaluate(page, 'document.querySelector("h1")?.textContent') ? state : null
  }, 'interfaz React y pestaña inicial')
  await screenshot(page, process.env.FAST_ARIA2_SCREENSHOT)
  assert.equal(initial.settings.enabled, true)
  assert.equal(initial.settings.adguardEnabled, true)
  await waitFor(async () => (await snapshot()).adguard === 'active', 'extensión oficial AdGuard activa')
  await browse({kind:'navigate',url:base + '/ad-test?mode=protected'})
  await waitFor(() => findEvent('protected', 'ad-blocked'), 'anuncio de prueba bloqueado de verdad')
  assert.equal(blockedAdRequests, 0)
  await call(page, 'save_settings', {settings: {...initial.settings, adguardEnabled: false}})
  await waitFor(async () => (await snapshot()).adguard === 'disabled', 'AdGuard desactivado')
  await browse({kind:'navigate',url:base + '/ad-test?mode=unprotected'})
  await waitFor(() => findEvent('unprotected', 'ad-loaded'), 'el anuncio simulado llega al origen al desactivar AdGuard')
  assert.equal(blockedAdRequests, 1)
  await call(page, 'save_settings', {settings: initial.settings})
  await waitFor(async () => (await snapshot()).adguard === 'active', 'AdGuard reactivado')
  await evaluate(page, 'document.querySelector("[aria-label=Configuración]").click()')
  await waitFor(() => evaluate(page, '!!document.querySelector("[role=dialog]")'), 'diálogo de configuración')
  await evaluate(page, 'document.querySelector("[aria-label=\\"Cerrar configuración\\"]").click()')

  await call(page, 'save_settings', { settings: { ...initial.settings, enabled: false } })
  await browse({ kind: 'navigate', url: base + '/movie/off' })
  const directPlay = await waitFor(() => findEvent('off', 'playing'), 'inicio convencional')
  const directBack = await waitFor(() => findEvent('off', 'seek-back'), 'salto de regreso convencional')
  const directSeek = findEvent('off', 'seek-forward')
  await waitFor(() => findEvent('off', 'ipc-blocked'), 'IPC inaccesible desde la página externa')
  assert.equal(findEvent('off', 'ipc-exposed'), undefined)
  assert.equal(sidecars(), '', 'Aria2 debe iniciar únicamente al recibir una pieza.')

  await browse({ kind: 'favorite' })
  await browse({ kind: 'newTab' })
  assert.equal((await snapshot()).tabs.length, 2)
  const newTab = (await snapshot()).active
  await browse({ kind: 'closeTab', id: initial.active })
  await call(page, 'save_settings', { settings: { ...initial.settings, enabled: true } })
  await browse({ kind: 'navigate', url: base + '/movie/on' })
  const acceleratedPlay = await waitFor(() => findEvent('on', 'playing', (event) => event.accelerated),
    'reproducción acelerada por WebView2', 35000)
  assert.ok(acceleratedPlay.buffered < 55)
  const active = await waitFor(async () => {
    const state = await snapshot()
    return state.tabs.find((tab) => tab.id === newTab)?.media === 'active' && state.transfers.length > 0 ? state : null
  }, 'estado y transferencia reales')
  assert.ok(active.cacheBytes > 0)
  const live = await waitFor(async () => (await snapshot()).transfers.find((transfer) =>
    transfer.owner.startsWith(newTab + ':') && transfer.speed > 0), 'velocidad de descarga medida')
  const aria = sidecars()
  assert.match(aria, /^\d+:0$/, 'Aria2 debe tener un PID y carecer de ventana visible.')
  const acceleratedBack = await waitFor(() => findEvent('on', 'seek-back', (event) => event.accelerated),
    'salto de regreso acelerado')
  const acceleratedSeek = findEvent('on', 'seek-forward', (event) => event.accelerated)

  await browse({ kind: 'navigate', url: base + '/movie/fallback' })
  const fallback = await waitFor(() => findEvent('fallback', 'playing'), 'fallback sin Range')
  assert.equal(fallback.accelerated, false)
  await waitFor(async () => (await snapshot()).tabs.find((tab) => tab.id === newTab)?.media === 'fallback',
    'confirmación de fallback')
  assert.ok((await snapshot()).history.length >= 3)
  await browse({ kind: 'back' })
  await waitFor(async () => (await snapshot()).tabs.find((tab) => tab.id === newTab)?.url.endsWith('/movie/on'), 'atrás')
  await browse({ kind: 'forward' })
  await waitFor(async () => (await snapshot()).tabs.find((tab) => tab.id === newTab)?.url.endsWith('/movie/fallback'), 'adelante')

  const watch = base + '/watch?v=KxentXvGgGQ'
  const watchPage = async (url) => {
    await browse({ kind: 'navigate', url })
    return waitFor(async () => (await (await fetch(siteAddr + '/json/list')).json())
      .find((target) => target.url === url), 'página Invidious')
  }
  const control = '[data-fast-aria-progressive]'
  const challengePage = await watchPage(watch + '&mode=challenge')
  await waitFor(() => evaluate(challengePage, 'document.readyState === "complete"'), 'verificación simulada')
  assert.equal(await evaluate(challengePage, 'Boolean(document.querySelector(' + JSON.stringify(control) + '))'), false)
  const noMp4 = await watchPage(watch + '&mode=no-mp4')
  await waitFor(() => evaluate(noMp4, 'document.querySelector(' + JSON.stringify(control) + ')?.textContent.includes("no ofrece MP4")'), 'estado sin MP4')
  const invidious = await watchPage(watch)
  await waitFor(() => evaluate(invidious, 'document.querySelector(' + JSON.stringify(control) + ')?.textContent === "Acelerar MP4"'), 'control explícito de MP4')
  assert.equal(await evaluate(invidious, 'videojs.getPlayer("player").currentSource().type'), 'application/dash+xml')
  assert.equal(events.some((event) => event.kind === 'invidious-redirect'), false)
  await clickProgressive(invidious)
  await waitFor(async () => (await snapshot()).tabs.find((tab) => tab.id === newTab)?.media === 'active',
    'MP4 de Invidious acelerado', 35000)
  assert.ok(events.some((event) => event.kind === 'invidious-redirect' && event.authorized))
  assert.equal(await evaluate(invidious, 'document.querySelector("video").paused'), true)
  const invidiousCached = await waitFor(async () => (await snapshot()).transfers.find((item) =>
    item.owner.startsWith(newTab + ':') && item.fullyCached), 'caché completa de Invidious estando en pausa', 35000)
  assert.ok(invidiousCached.cachedBytes >= bytes.length)
  await evaluate(invidious, 'document.querySelector("video").play()')
  await waitFor(() => evaluate(invidious, 'document.querySelector("video").currentTime > 0.2'), 'reproducción del MP4 acelerado')

  await browse({kind:'navigate', url:base + '/hls-test'})
  const hls = await waitFor(() => events.find((event) => event.kind === 'hls-fixture'), 'precarga HLS en iframe')
  assert.equal(hls.error, undefined)
  assert.deepEqual(hls.results, [[0, 0, 0], [0, 1, 1], [1, 0, 10], [1, 1, 11], [2, 0, 20], [1, 0, 10]])
  assert.equal(hls.started.filter((item) => item === '0:1').length, 1)
  assert.equal(hls.started.slice(0, hls.started.indexOf('2:0')).filter((item) => item === '1:1').length, 2)
  assert.deepEqual(hls.started.filter((item) => item.startsWith('2:')), ['2:0'])
  assert.ok(hls.metrics.cached > 0 && hls.metrics.hits > 0)
  const observedHls = await waitFor(async () => {
    const status = (await snapshot()).hls
    return status?.hits === hls.metrics.hits && status
  }, "metricas HLS en la interfaz")
  assert.equal(observedHls.enabled, true)
  assert.equal(observedHls.compatible, true)
  await waitFor(() => evaluate(page, 'document.body.textContent.includes("Segmentos servidos desde memoria")'),
    "metricas HLS renderizadas")

  await browse({ kind: 'navigate', url: base + '/movie/fallback' })
  await browse({ kind: 'newTab' })

  await stop()
  allowSettingCookie = false
  await waitFor(() => sidecars() === '', 'cierre de Aria2')
  await launch()
  page = await chrome()
  const restored = await waitFor(async () => {
    const state = await snapshot()
    return state.tabs.length === 2 && state.favorites.length === 1 && state.tabs.some((tab) => tab.url.includes('/movie/fallback')) ? state : null
  }, 'pestañas y favoritos restaurados')
  assert.equal(restored.settings.enabled, true)
  await waitFor(async () => (await snapshot()).adguard === 'active', 'AdGuard restaurado tras reiniciar')
  assert.equal(events.filter((event) => event.kind === 'synthetic-leak').length, 0)
  await browse({ kind: 'navigate', url: base + '/check-session' })
  // A real browser navigation supplies the persisted cookie, rather than a test client.
  const sessionRequest = await waitFor(() => events.find((event) => event.kind === 'session-valid'),
    'cookie persistente')
  assert.ok(sessionRequest)
  await stop()
  const intervals = requests.filter((request) => request.name === 'on.mp4'
    && request.end - request.start + 1 === 1024 * 1024 && request.closedAt > 0)
  const peakConnections = Math.max(...intervals.map((point) => intervals.filter((request) =>
    request.openedAt <= point.openedAt && point.openedAt < request.closedAt).length))
  assert.ok(peakConnections >= 2 && peakConnections <= initial.settings.connections)
  const report = {
    videoBytes: bytes.length, webViewClipSeconds: 55, perConnectionKiBs: 1000,
    sidecarPid: Number(aria.split(':')[0]),
    direct: { firstPlayMs: directPlay.ms, seekAheadMs: directSeek.ms - findEvent('off', 'seek-start').ms,
      seekBackMs: directBack.ms - directSeek.ms },
    accelerated: { firstPlayMs: findEvent('on', 'playing').ms, localPlayMs: acceleratedPlay.ms,
      peakConnections, observedSpeedKiBs: Math.round(live.speed / 1024),
      playableSecondsWhenSwitched: acceleratedPlay.buffered, seekAheadMs: acceleratedSeek.ms - findEvent('on', 'seek-start').ms,
      seekBackMs: acceleratedBack.ms - acceleratedSeek.ms,
      completeRangeRequests: requests.filter((item) => item.name === 'on.mp4' && item.sent === 1024 * 1024).length },
    fallback: true, persistedCookie: true, sidecarHiddenAndExited: true,
    officialAdGuardBlockedFixture: true, signedRedirectUnderContentSecurityPolicy: true,
    invidious: { challengeIgnored: true, dashPreservedUntilClick: true,
      extensionlessAuthorizedRedirect: true, pausedFullPreload: true, bytes: invidiousCached.cachedBytes },
    hls: { preservedRenditions: true, rejectedPreloadRetried: true,
      encryptedPlaylistIgnored: true, cacheHits: hls.metrics.hits },
  }
  if (process.env.FAST_ARIA2_REPORT) await writeFile(process.env.FAST_ARIA2_REPORT, JSON.stringify(report, null, 2))
  process.stdout.write(JSON.stringify(report, null, 2) + '\n')
} catch (error) {
  console.error('Eventos observados', JSON.stringify(events))
  console.error('Rangos observados', JSON.stringify(requests))
  console.error(diagnostics)
  throw error
} finally {
  if (child && child.exitCode === null) await stop().catch(() => child.kill())
  fixture.closeAllConnections()
  fixture.close()
  provider.closeAllConnections()
  provider.close()
  const absolute = await realpath(workspace)
  if (dirname(absolute) === await realpath(tmpdir()) && basename(absolute).startsWith('fast-aria2-desktop-test-')) {
    await rm(absolute, { recursive: true, force: true, maxRetries: 10, retryDelay: 150 }).catch((error) => {
      console.warn('No se pudo eliminar el perfil temporal:', error.message)
    })
  }
}







