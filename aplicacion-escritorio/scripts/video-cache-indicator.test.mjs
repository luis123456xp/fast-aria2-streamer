import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { runInNewContext } from 'node:vm'

const player = {
  style: { position: '' },
  append: (element) => { player.bar = element },
}
const listeners = new Map()
const video = {
  src: 'https://example.com/video.mp4', currentSrc: 'https://example.com/video.mp4',
  isConnected: true, currentTime: 0, paused: true, autoplay: false, mediaKeys: null,
  getAttribute: () => 'https://example.com/video.mp4',
  setAttribute: (_name, value) => { video.src = value },
  addEventListener: (name, fn) => listeners.set(name, fn),
  removeEventListener: (name) => listeners.delete(name),
  closest: () => player, load() {},
}
const document = {
  addEventListener() {}, querySelectorAll: () => [video],
  createElement: () => ({
    style: {}, attributes: {},
    setAttribute(name, value) { this.attributes[name] = value },
    remove() { this.removed = true },
  }),
}
const window = {}
window.top = window
const location = { href: 'https://example.com/', origin: 'https://example.com' }
runInNewContext(readFileSync('src-tauri/src/video_adapter.js', 'utf8'), {
  window, document, location, URL, getComputedStyle: () => ({ position: 'static' }),
  setTimeout: () => 1, clearTimeout() {},
})
const adapter = window.__fastAriaVideo
const original = video.src
const local = 'https://example.com/video.mp4?local=1'
assert.equal(adapter.apply(original, local, location.origin), true)
assert.equal(adapter.status(local, 0.25), 'pending')
assert.equal(player.bar, undefined)
video.currentSrc = local
listeners.get('loadedmetadata')()
assert.equal(adapter.status(local, 0.25), 'active')
assert.equal(player.bar.style.width, '25%')
assert.equal(player.bar.attributes['aria-valuenow'], '25')
assert.equal(player.style.position, 'relative')
adapter.status(local, 1)
assert.equal(player.bar.style.width, '100%')
adapter.status(local, 0)
assert.equal(player.bar.style.width, '0%')
adapter.restore(local)
assert.equal(player.bar.removed, true)
assert.equal(player.style.position, '')
console.log('Indicador de caché: correcto')
