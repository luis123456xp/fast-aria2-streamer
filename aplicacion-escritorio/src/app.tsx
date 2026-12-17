import {
  ArrowDownToLine, ArrowLeft, ArrowRight, ArrowUpRight, AudioLines, Globe2, House, Link2,
  Maximize, Minimize, PanelRight, Plus, RotateCw, Settings2, Shield, ShieldCheck, Star, X, Zap,
} from 'lucide-react'
import { useCallback, useEffect, useRef, useState } from 'react'
import type { FormEvent } from 'react'
import { toast } from 'sonner'
import { backend, message } from './backend'
import type { Action, Page, Snapshot } from './backend'
import { Button, IconButton } from './components/ui/primitives'
import { SettingsDialog } from './settings'
import { host, Sidebar } from './sidebar'
import type { Panel } from './sidebar'

function Brand({ large = false }: { large?: boolean }) {
  return <div className={large ? 'brand brand-large' : 'brand'} aria-hidden="true">
    <AudioLines size={large ? 39 : 20} strokeWidth={2.3} />
  </div>
}

function Home({ favorites, navigate }: { favorites: Page[]; navigate: (url: string) => void }) {
  const [url, setUrl] = useState('')
  function submit(event: FormEvent) {
    event.preventDefault()
    if (url.trim()) navigate(url)
  }
  return <div className="home">
    <div className="home-content">
      <Brand large />
      <h1>Fast Aria2 Streamer</h1>
      <p>Abre una página o un enlace directo a un video.</p>
      <form className="home-address" onSubmit={submit}>
        <Link2 size={21} className="muted" />
        <input value={url} onChange={(event) => setUrl(event.target.value)} aria-label="Dirección en nueva pestaña"
          placeholder="https://…" spellCheck={false} autoComplete="off" />
        <Button variant="primary" type="submit" disabled={!url.trim()}>Abrir <ArrowUpRight size={16} /></Button>
      </form>
      {favorites.length > 0 && <div className="favorites-shortcuts">
        {favorites.slice(0, 4).map((page) => <Button key={page.url} variant="outline" size="small"
          onClick={() => navigate(page.url)}><Star size={14} /><span>{page.title || host(page)}</span></Button>)}
      </div>}
    </div>
  </div>
}

export function App() {
  const [snapshot, setSnapshot] = useState<Snapshot>()
  const [panel, setPanel] = useState<Panel>('stats')
  const [showPanel, setShowPanel] = useState(true)
  const [settings, setSettings] = useState(false)
  const [address, setAddress] = useState('')
  const [fatal, setFatal] = useState('')
  const addressBox = useRef<HTMLInputElement>(null)
  const viewport = useRef<HTMLElement>(null)
  const lastFocus = useRef(0)
  const tab = snapshot?.tabs.find((item) => item.id === snapshot.active)
  const url = tab?.url === 'about:blank' ? '' : tab?.url ?? ''
  const [editing, setEditing] = useState(false)
  const [editingTab, setEditingTab] = useState<string>()
  const refresh = useCallback(async () => {
    const next = await backend.snapshot()
    setSnapshot(next)
    setFatal('')
    if (next.addressFocus !== lastFocus.current) {
      lastFocus.current = next.addressFocus
      addressBox.current?.focus()
      addressBox.current?.select()
    }
  }, [])
  const action = useCallback((request: Action) => {
    void backend.action(request).then(refresh).catch((error: unknown) => toast.error(message(error)))
  }, [refresh])

  useEffect(() => {
    let closed = false
    let timer: number | undefined
    const poll = async () => {
      try { await refresh() } catch (error) { if (!closed) setFatal(message(error)) }
      if (!closed) timer = window.setTimeout(() => void poll(), 750)
    }
    void poll()
    return () => { closed = true; window.clearTimeout(timer) }
  }, [refresh])

  const theme = snapshot?.settings.theme ?? 'dark'
  useEffect(() => { document.documentElement.dataset.theme = theme }, [theme])

  const ready = Boolean(snapshot)
  useEffect(() => {
    const element = viewport.current
    if (!element || !ready) return
    const update = () => {
      const rect = element.getBoundingClientRect()
      void backend.layout({ x: rect.x, y: rect.y, width: rect.width, height: rect.height, hidden: settings })
        .catch((error: unknown) => setFatal(message(error)))
    }
    const observer = new ResizeObserver(update)
    observer.observe(element)
    window.addEventListener('resize', update)
    update()
    return () => { observer.disconnect(); window.removeEventListener('resize', update) }
  }, [settings, ready, showPanel])

  useEffect(() => {
    const keys = (event: KeyboardEvent) => {
      if (event.key === 'F11') { event.preventDefault(); action({ kind: 'fullscreen' }) }
      if (!event.ctrlKey || event.altKey) return
      switch (event.key.toLowerCase()) {
        case 'l': event.preventDefault(); addressBox.current?.focus(); addressBox.current?.select(); break
        case 't': event.preventDefault(); action({ kind: 'newTab' }); break
        case 'w': if (tab) { event.preventDefault(); action({ kind: 'closeTab', id: tab.id }) } break
        case 'r': event.preventDefault(); action({ kind: 'reload' }); break
      }
    }
    window.addEventListener('keydown', keys)
    return () => window.removeEventListener('keydown', keys)
  }, [action, tab?.id])

  function submitAddress(event: FormEvent) {
    event.preventDefault()
    const input = editing && editingTab === tab?.id ? address : url
    if (!input.trim()) return
    setEditing(false)
    addressBox.current?.blur()
    action({ kind: 'navigate', url: input })
  }

  const addressValue = editing && editingTab === tab?.id ? address : url
  let favorite = false
  try {
    const page = new URL(url)
    page.search = ''; page.hash = ''
    favorite = Boolean(snapshot?.favorites.some((item) => item.url === page.href))
  } catch { /* Empty address. */ }
  const enabled = snapshot?.settings.enabled ?? true
  const active = tab?.media === 'active'
  const adguard = snapshot?.adguard ?? 'loading'
  const adguardLabel = { active: 'AdGuard activo', disabled: 'AdGuard desactivado',
    loading: 'Cargando AdGuard', unavailable: 'AdGuard no disponible' }[adguard]
  const signal = !enabled ? 'Desactivada' : active ? 'Acelerando' : tab?.media === 'preparing' ? 'Preparando' : 'Aceleración'
  function openPanel(view: Panel) { setPanel(view); setShowPanel(true) }

  return <>
    <div className="shell">
      <div className="tab-bar">
        <div className="brand-slot" title="Fast Aria2 Streamer"><Brand /></div>
        <div className="tab-scroll" role="tablist" aria-label="Pestañas">
          {snapshot?.tabs.map((item) => <div className={item.id === tab?.id ? 'tab tab-active' : 'tab'} key={item.id}>
            <button type="button" className="tab-select" role="tab" aria-selected={item.id === tab?.id}
              onClick={() => { setEditing(false); action({ kind: 'selectTab', id: item.id }) }}>
              {item.loading ? <RotateCw className="spin" size={15} /> : <Globe2 size={15} />}
              <span>{item.title || item.url}</span>
            </button>
            <IconButton label={'Cerrar ' + (item.title || 'pestaña')} className="tab-close"
              onClick={() => action({ kind: 'closeTab', id: item.id })}><X size={14} /></IconButton>
          </div>)}
          <IconButton label="Nueva pestaña" onClick={() => action({ kind: 'newTab' })}><Plus size={18} /></IconButton>
        </div>
        <Button className={active ? 'signal signal-active' : 'signal'} size="small" onClick={() => openPanel('stats')}>
          <Zap size={15} /> <span>{signal}</span>
        </Button>
      </div>
      <div className="toolbar">
        <div className="nav-buttons">
          <IconButton label="Atrás" disabled={!tab?.back} onClick={() => action({ kind: 'back' })}><ArrowLeft size={19} /></IconButton>
          <IconButton label="Adelante" disabled={!tab?.forward} onClick={() => action({ kind: 'forward' })}><ArrowRight size={19} /></IconButton>
          <IconButton label={tab?.loading ? 'Detener' : 'Recargar'} disabled={!url} onClick={() => action({ kind: tab?.loading ? 'stop' : 'reload' })}>
            {tab?.loading ? <X size={19} /> : <RotateCw size={17} />}
          </IconButton>
          <IconButton label="Inicio" onClick={() => action({ kind: 'home' })}><House size={18} /></IconButton>
        </div>
        <form className="address" onSubmit={submitAddress}>
          <Globe2 className="muted" size={17} />
          <input ref={addressBox} aria-label="Barra de direcciones" value={addressValue}
            placeholder="Escribe una dirección" spellCheck={false} autoComplete="off"
            onFocus={() => { setAddress(url); setEditingTab(tab?.id); setEditing(true) }}
            onBlur={() => setEditing(false)} onChange={(event) => setAddress(event.target.value)} />
          <IconButton label={favorite ? 'Quitar de favoritos' : 'Añadir a favoritos'} disabled={!url}
            className={favorite ? 'favorite' : ''} onClick={() => action({ kind: 'favorite' })}><Star size={17} fill={favorite ? 'currentColor' : 'none'} /></IconButton>
        </form>
        <div className="tool-buttons">
          <IconButton label="Descargas" onClick={() => openPanel('downloads')}><ArrowDownToLine size={18} /></IconButton>
          <IconButton label="Panel lateral" aria-pressed={showPanel} onClick={() => setShowPanel((value) => !value)}><PanelRight size={18} /></IconButton>
          <IconButton label={adguardLabel} className={adguard === 'active' ? 'shield-active' : ''}
            onClick={() => setSettings(true)} disabled={!snapshot}>
            {adguard === 'active' ? <ShieldCheck size={18} /> : <Shield size={18} />}
          </IconButton>
          <IconButton label="Configuración" onClick={() => setSettings(true)} disabled={!snapshot}><Settings2 size={18} /></IconButton>
          <IconButton label={snapshot?.fullscreen ? 'Salir de pantalla completa' : 'Pantalla completa'}
            onClick={() => action({ kind: 'fullscreen' })}>{snapshot?.fullscreen ? <Minimize size={17} /> : <Maximize size={17} />}</IconButton>
        </div>
      </div>
      <div className="workspace">
        <main className="viewport" ref={viewport}>
          {fatal && <p className="failure" role="alert">{fatal}</p>}
          {!url && ready && <Home favorites={snapshot?.favorites ?? []} navigate={(value) => action({ kind: 'navigate', url: value })} />}
        </main>
        {showPanel && snapshot && <Sidebar snapshot={snapshot} panel={panel} tab={tab}
          onPanel={setPanel} action={action} onHide={() => setShowPanel(false)} />}
      </div>
    </div>
    {settings && snapshot && <SettingsDialog settings={snapshot.settings} onClose={() => setSettings(false)}
      onSaved={() => { setSettings(false); void refresh().catch((error: unknown) => toast.error(message(error))) }} />}
  </>
}

