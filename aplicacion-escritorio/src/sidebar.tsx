import { Activity, ArrowDownToLine, ArrowUpRight, AudioLines, Clock3, Database, FileText, Gauge, Globe2, Play, Star, X, Zap } from 'lucide-react'
import { formatBytes } from './backend'
import type { Action, Page, Snapshot, Tab } from './backend'
import { Button, IconButton } from './components/ui/primitives'

export type Panel = 'stats' | 'downloads' | 'history' | 'favorites' | 'logs'
const panels = [
  { id: 'stats', label: 'Estadísticas', icon: Activity },
  { id: 'downloads', label: 'Descargas', icon: ArrowDownToLine },
  { id: 'history', label: 'Historial', icon: Clock3 },
  { id: 'favorites', label: 'Favoritos', icon: Star },
  { id: 'logs', label: 'Registro', icon: FileText },
] as const
const levels = { debug: 'Depuración', info: 'Información', warn: 'Advertencia', error: 'Error' }

export function host(page: Page) {
  try { return new URL(page.url).hostname }
  catch { return page.url }
}

export function Sidebar({ snapshot, panel, tab, onPanel, action, onHide }: {
  snapshot: Snapshot; panel: Panel; tab: Tab | undefined; onPanel: (value: Panel) => void
  action: (action: Action) => void; onHide: () => void
}) {
  const transfer = snapshot.transfers.find((item) => item.owner.split(':')[0] === tab?.id)
  const completion = transfer?.bufferTarget ? Math.round(100 * transfer.bufferBytes / transfer.bufferTarget) : 0
  const cached = transfer ? Math.floor(100 * transfer.cachedBytes / transfer.size) : 0
  const title = panels.find((item) => item.id === panel)?.label
  const records = panel === 'history' ? snapshot.history : snapshot.favorites
  const hls = !transfer ? snapshot.hls : null
  const mediaLabel = !snapshot.settings.enabled ? 'Desactivada'
    : hls ? !hls.enabled ? 'Precarga HLS desactivada'
      : hls.connections > 0 || hls.hits > 0 || hls.cachedBytes > 0 ? 'Precarga HLS'
        : hls.compatible ? 'HLS listo para precargar'
          : hls.attempted ? 'Reproducción convencional' : 'En espera de segmentos HLS'
    : tab?.media === 'active'  ? 'Acelerando'
      : tab?.media === 'preparing' ? 'Preparando'
        : tab?.media === 'fallback' ? 'Reproducción convencional' : 'En espera'
  return <aside className="sidebar" aria-label="Panel del navegador">
    <div className="panel-header"><h2>{title}</h2>
      <IconButton label="Ocultar panel" onClick={onHide}><X size={18} /></IconButton>
    </div>
    <nav className="panel-navigation" aria-label="Vistas del panel">
      {panels.map(({ id, label, icon: Icon }) => <IconButton key={id} label={label} aria-pressed={panel === id}
        className={panel === id ? 'selected' : ''} onClick={() => onPanel(id)}><Icon size={18} /></IconButton>)}
    </nav>
    <div className="panel-body">
      {panel === 'stats' && <>
        <div className="stats-status">
          <span className="status-icon"><Zap size={19} /></span>
          <div><h3>Aceleración</h3><p data-media={tab?.media ?? 'idle'}>{mediaLabel}</p></div>
        </div>
        {hls ? <dl className="metrics">
          <div><dt><AudioLines size={16} /> Precargas activas</dt><dd>{hls.connections}</dd></div>
          <div><dt><Database size={16} /> Segmentos en memoria</dt><dd>{formatBytes(hls.cachedBytes)}</dd></div>
          <div><dt><Play size={16} /> Segmentos servidos desde memoria</dt><dd>{hls.hits}</dd></div>
          <div><dt><Clock3 size={16} /> Vídeo disponible por delante</dt><dd>{hls.bufferSeconds.toFixed(1)} s</dd></div>
        </dl> : <>
        <dl className="metrics">
          <div><dt><Gauge size={16} /> Velocidad</dt><dd>{formatBytes(transfer?.speed ?? 0)}/s</dd></div>
          <div><dt><AudioLines size={16} /> Conexiones activas</dt><dd>{transfer?.connections ?? 0}</dd></div>
        </dl>
        <div className="buffer">
          <div><span>Búfer disponible</span><strong>{completion}%</strong></div>
          <progress value={completion} max="100" aria-label="Búfer disponible" />
          <p>{formatBytes(transfer?.bufferBytes ?? 0)} / {formatBytes(transfer?.bufferTarget ?? 0)}</p>
        </div>
        {transfer && <div className="buffer">
          <div><span>Video en caché</span><strong>{transfer.fullyCached ? 'Completo' : `${cached}%`}</strong></div>
          <progress value={cached} max="100" aria-label="Video en caché" />
          <p>{formatBytes(transfer.cachedBytes)} / {formatBytes(transfer.size)}</p>
        </div>}
        </>}
        <div className="cache">
          <div><Database size={16} /><span>Caché</span><strong>{formatBytes(snapshot.cacheBytes)}</strong></div>
          <Button variant="outline" size="small" disabled={snapshot.cacheBytes === 0}
            onClick={() => action({ kind: 'clearCache' })}>Limpiar caché</Button>
        </div>
      </>}
      {panel === 'downloads' && <>
        {hls?.compatible && <div className="buffer">
          <Button variant="outline" size="small" disabled={hls.download?.state === 'active'}
            onClick={() => action({ kind: 'downloadHls' })}>Descargar video</Button>
          <p>Guarda el video de esta pestaña en formato TS.</p>
        </div>}
        {hls?.download && <div className="buffer">
          <div><span>Video HLS</span><strong>{hls.download.completed} / {hls.download.total} segmentos</strong></div>
          {hls.download.total > 0 && <progress value={hls.download.completed} max={hls.download.total} aria-label="Descarga del video" />}
          <p>{hls.download.message}</p>
          {hls.download.state === 'active' && <Button variant="outline" size="small" onClick={() => action({ kind: 'cancelHlsDownload' })}>Cancelar</Button>}
        </div>}
        {!snapshot.transfers.length && !snapshot.downloads.length && !hls?.compatible && <p className="empty">Todavía no hay descargas.</p>}
        {snapshot.transfers.map((item) => <div className="record" key={item.id}>
          <Play size={17} />
          <div><strong>{item.host}</strong><small>{formatBytes(item.cachedBytes)} / {formatBytes(item.size)}
            {item.fullyCached ? ' · Completo en caché' : ' · ' + formatBytes(item.speed) + '/s'}</small></div>
          <IconButton label="Cancelar aceleración" onClick={() => action({ kind: 'cancelTransfer', id: item.id })}><X size={16} /></IconButton>
        </div>)}
        {snapshot.downloads.map((item) => <div className="record" key={item.id}>
          <ArrowDownToLine size={17} />
          <div><strong title={item.file}>{item.file}</strong><small>{formatBytes(item.bytes)}{item.total > 0 ? ' / ' + formatBytes(item.total) : ''}
            {item.state === 'complete' ? ' · Completada' : item.state === 'interrupted' ? ' · Interrumpida' : ''}</small></div>
          {item.state === 'active' && !item.id.startsWith('hls-') && <IconButton label="Cancelar descarga" onClick={() => action({ kind: 'cancelDownload', id: item.id })}><X size={16} /></IconButton>}
        </div>)}
      </>}
      {(panel === 'history' || panel === 'favorites') && <>
        {!records.length && <p className="empty">{panel === 'history' ? 'Todavía no hay páginas visitadas.' : 'Guarda páginas con la estrella de la barra de direcciones.'}</p>}
        {panel === 'history' && records.length > 0 && <Button variant="outline" size="small" className="clear-history"
          onClick={() => action({ kind: 'clearHistory' })}>Borrar historial</Button>}
        {records.map((page) => <button className="record record-link" type="button" key={page.url}
          onClick={() => action({ kind: 'navigate', url: page.url })}>
          <Globe2 size={17} /><div><strong>{page.title || host(page)}</strong><small>{host(page)}</small></div><ArrowUpRight size={15} />
        </button>)}
      </>}
      {panel === 'logs' && <>
        {!snapshot.logs.length && <p className="empty">Todavía no hay eventos en este nivel.</p>}
        {snapshot.logs.map((entry, index) => <div className="log-record" key={index}>
          <div data-level={entry.level}><strong>{levels[entry.level]}</strong>
            <time>{new Date(entry.time * 1000).toLocaleTimeString('es-MX')}</time></div><p>{entry.message}</p>
        </div>)}
      </>}
    </div>
  </aside>
}

