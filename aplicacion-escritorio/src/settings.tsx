import { Folder, RotateCcw } from 'lucide-react'
import { useState } from 'react'
import type { FormEvent, ReactNode } from 'react'
import { toast } from 'sonner'
import { backend, message } from './backend'
import type { Level, Settings, Theme } from './backend'
import { Button, Dialog, DialogContent, DialogTitle, IconButton } from './components/ui/primitives'

function Field({ children, label }: { children: ReactNode; label: string }) {
  return <label className="field"><span>{label}</span>{children}</label>
}

function Toggle({ checked, label, onChange }: {
  checked: boolean; label: string; onChange: (value: boolean) => void
}) {
  return <label className="toggle-row">
    <span>{label}</span>
    <input className="switch" type="checkbox" role="switch" checked={checked}
      onChange={(event) => onChange(event.currentTarget.checked)} />
  </label>
}

export function SettingsDialog({ settings, onClose, onSaved }: {
  settings: Settings; onClose: () => void; onSaved: () => void
}) {
  const [draft, setDraft] = useState(settings)
  const [working, setWorking] = useState(false)
  const update = <K extends keyof Settings>(field: K, value: Settings[K]) => {
    setDraft((current) => ({ ...current, [field]: value }))
  }
  const numeric = (field: 'connections' | 'bufferMib' | 'speedKib' | 'cacheMib' | 'timeoutSeconds' | 'retries',
    label: string, min: number, max: number) => (
    <Field label={label}>
      <input type="number" min={min} max={max} required
        value={Number.isNaN(draft[field]) ? '' : draft[field]}
        onChange={(event) => update(field, event.currentTarget.valueAsNumber)} />
    </Field>
  )
  async function submit(event: FormEvent) {
    event.preventDefault()
    setWorking(true)
    try {
      await backend.save(draft)
      toast.success('Configuración guardada')
      onSaved()
    } catch (error) { toast.error(message(error)) }
    finally { setWorking(false) }
  }
  async function selectFolder() {
    try {
      const choice = await backend.directory()
      if (choice !== null) update('directory', choice)
    } catch (error) { toast.error(message(error)) }
  }
  return <Dialog open onOpenChange={(open) => { if (!open && !working) onClose() }}>
    <DialogContent>
      <DialogTitle className="dialog-title">Configuración</DialogTitle>
      <form className="settings-form" onSubmit={(event) => void submit(event)}>
        <div className="settings-scroll">
          <section>
            <h3>Navegador</h3>
            <Field label="Página de inicio">
              <input value={draft.home} placeholder="https://…" onChange={(event) => update('home', event.currentTarget.value)} />
            </Field>
            <Field label="Tema">
              <select value={draft.theme} onChange={(event) => update('theme', event.currentTarget.value as Theme)}>
                <option value="dark">Oscuro</option><option value="light">Claro</option><option value="system">Sistema</option>
              </select>
            </Field>
            <Toggle label="Bloquear anuncios con AdGuard" checked={draft.adguardEnabled}
              onChange={(value) => update('adguardEnabled', value)} />
            <Toggle label="Bloquear ventanas emergentes" checked={draft.blockPopups} onChange={(value) => update('blockPopups', value)} />
          </section>
          <section>
            <h3>Motor de descarga</h3>
            <Toggle label="Aceleración automática" checked={draft.enabled} onChange={(value) => update('enabled', value)} />
            <div className="settings-grid">
              {numeric('connections', 'Conexiones por recurso', 1, 16)}
              {numeric('bufferMib', 'Búfer (MiB)', 1, 64)}
              {numeric('speedKib', 'Límite (KiB/s, 0 sin límite)', 0, 1048576)}
              {numeric('timeoutSeconds', 'Tiempo de espera (s)', 3, 120)}
              {numeric('retries', 'Reintentos', 0, 5)}
            </div>
          </section>
          <section>
            <h3>Almacenamiento y diagnóstico</h3>
            <div className="settings-grid">
              {numeric('cacheMib', 'Caché máxima (MiB)', 64, 1048576)}
              <Field label="Nivel de registro">
                <select value={draft.logLevel} onChange={(event) => update('logLevel', event.currentTarget.value as Level)}>
                  <option value="debug">Depuración</option><option value="info">Información</option>
                  <option value="warn">Advertencias</option><option value="error">Errores</option>
                </select>
              </Field>
            </div>
            <div className="field"><span>Carpeta de caché</span>
              <div className="directory">
                <span title={draft.directory ?? undefined}>{draft.directory ?? 'Carpeta de la aplicación'}</span>
                <Button variant="outline" size="small" onClick={() => void selectFolder()}><Folder size={15} /> Elegir</Button>
                {draft.directory && <IconButton label="Restaurar carpeta predeterminada"
                  onClick={() => update('directory', null)}><RotateCcw size={15} /></IconButton>}
              </div>
            </div>
            <Toggle label="Limpiar la caché al cerrar" checked={draft.autoClean} onChange={(value) => update('autoClean', value)} />
          </section>
        </div>
        <footer className="dialog-footer">
          <Button variant="outline" onClick={onClose} disabled={working}>Cancelar</Button>
          <Button variant="primary" type="submit" disabled={working}>{working ? 'Guardando…' : 'Guardar cambios'}</Button>
        </footer>
      </form>
    </DialogContent>
  </Dialog>
}

