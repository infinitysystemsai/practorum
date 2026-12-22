import './lib/renamed.ts'   // first: moves settings saved under the app's earlier name
import { StrictMode } from 'react'
import { createRoot } from 'react-dom/client'
import './index.css'
import App from './App.tsx'
import { RuntimeGate } from './components/runtime-gate.tsx'
import { ErrorBoundary } from './components/error-boundary.tsx'
import { installShortcutGuard, installTabStops } from './lib/shortcuts.ts'
import { recordSlowUi } from './lib/slow-ui.ts'
import { invoke } from './lib/tauri.ts'

installTabStops()
installShortcutGuard()   // before any other key listener
recordSlowUi()           // long tasks and frames, for Diagnostics → Slow UI

createRoot(document.getElementById('root')!).render(
  <StrictMode>
    <ErrorBoundary><RuntimeGate><App /></RuntimeGate></ErrorBoundary>
  </StrictMode>,
)
// the window starts hidden: show it once the first frame is drawn, so its empty frame never shows first
requestAnimationFrame(() => requestAnimationFrame(() => { invoke("window_ready").catch(() => {}) }))
