import './lib/renamed.ts'   // first: moves settings saved under the app's earlier name
import { StrictMode } from 'react'
import { createRoot } from 'react-dom/client'
import './index.css'
import App from './App.tsx'
import { RuntimeGate } from './components/runtime-gate.tsx'
import { ErrorBoundary } from './components/error-boundary.tsx'
import { installShortcutGuard } from './lib/shortcuts.ts'
import { recordSlowUi } from './lib/slow-ui.ts'

installShortcutGuard()   // before any other key listener
recordSlowUi()           // long tasks and frames, for Diagnostics → Slow UI

createRoot(document.getElementById('root')!).render(
  <StrictMode>
    <ErrorBoundary><RuntimeGate><App /></RuntimeGate></ErrorBoundary>
  </StrictMode>,
)
