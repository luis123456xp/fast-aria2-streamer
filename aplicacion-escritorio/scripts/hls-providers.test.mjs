import assert from 'node:assert/strict'
import { readFile } from 'node:fs/promises'
import test from 'node:test'
import vm from 'node:vm'

test('configura ambos reproductores autorizados y rechaza otros orígenes', async () => {
  const source = await readFile(new URL('../src-tauri/src/hls_adapter.js', import.meta.url), 'utf8')
  const messages = []
  const listeners = new Map()
  const frames = ['https://pervl10.xtremestream.xyz', 'https://j2.xtremestream.xyz', 'https://otro.example']
    .map(origin => ({ src: origin + '/player', contentWindow: {
      postMessage: (message, destination) => messages.push({ origin, message, destination }),
    } }))
  const page = 'https://tube.perverzija.com/video/'
  const window = {}
  window.top = window
  vm.runInNewContext(source, {
    window, location: { origin: 'https://tube.perverzija.com', href: page }, URL, performance,
    document: { querySelectorAll: () => frames },
    addEventListener: (type, callback) => listeners.set(type, callback),
  })
  window.__fastAriaHlsConfigure(page, 'https://pervl10.xtremestream.xyz', 6, 1024)
  assert.deepEqual(messages.map(item => item.destination), frames.slice(0, 2).map(frame => new URL(frame.src).origin))
  const stats = { compatible: true, hits: 2 }
  listeners.get('message')({ origin: 'https://j2.xtremestream.xyz', source: frames[1].contentWindow,
    data: { type: 'fast-aria-hls-metrics', stats } })
  assert.equal(window.__fastAriaHlsStatus(page), stats)
  messages.length = 0
  window.__fastAriaHlsDownload(page, false, 'test')
  assert.deepEqual(messages.map(item => item.destination), frames.slice(0, 2).map(frame => new URL(frame.src).origin))
  listeners.get('message')({ origin: 'https://otro.example', source: frames[2].contentWindow,
    data: { type: 'fast-aria-hls-metrics', stats: { compatible: false } } })
  assert.equal(window.__fastAriaHlsStatus(page), stats)
})

test('detecta segmentos j2 aun antes de activar la precarga y rechaza otros CDN', async () => {
  const source = await readFile(new URL('../src-tauri/src/hls_adapter.js', import.meta.url), 'utf8')
  const messages = []
  const parent = { postMessage: message => messages.push(message) }
  const window = { top: parent, parent }
  const listeners = new Map()
  let tick
  const origin = 'https://j2.xtremestream.xyz'
  vm.runInNewContext(source, {
    window, parent, location: { origin, hostname: 'j2.xtremestream.xyz', pathname: '/player/index.php',
      ancestorOrigins: ['https://tube.perverzija.com'] }, URL, performance,
    document: { querySelector: () => null },
    addEventListener: (type, callback) => listeners.set(type, callback),
    setInterval: callback => { tick = callback; return 1 }, clearInterval() {},
  })
  class Loader {
    constructor() { this.stats = { loading: {} } }
    load() {}
    destroy() {}
    abort() {}
  }
  class Hls {
    static Events = { DESTROYING: 'destroying' }
    config = { loader: Loader }
    media = {}
    levels = []
    once() {}
  }
  window.Hls = Hls
  const hls = new window.Hls()
  const fragment = { type: 'main', sn: 0, level: 0, url: 'https://j2.xspcdn01.click/segment' }
  hls.levels = [{ details: { live: false, startSN: 0, fragments: [fragment], encryptedFragments: [] } }]
  new hls.config.fLoader().load({ frag: fragment, url: fragment.url, responseType: 'arraybuffer' }, {}, {})
  tick()
  assert.equal(messages.at(-1).stats.enabled, false)
  assert.equal(messages.at(-1).stats.compatible, true)
  fragment.url = 'https://otro.example/segment'
  new hls.config.fLoader().load({ frag: fragment, url: fragment.url, responseType: 'arraybuffer' }, {}, {})
  tick()
  assert.equal(messages.at(-1).stats.compatible, false)
})
