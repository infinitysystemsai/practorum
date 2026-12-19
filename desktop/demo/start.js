/* Opens the demo on its run, and keeps the visitor on it: the sidebar is for show and the window's tools are hidden (see demo.css),
   so what is left is the run's own page: its plan, Approve, the build, the checks and the changes. */
(() => {
  const open = () => {
    const app = window.practorum
    if (!app || !app.selectRun) return setTimeout(open, 100)
    app.setRepo("/demo/billing-service")
    app.selectRun("/demo/billing-service/.practorum/run-upgrades")
  }
  open()
})()
// no shortcut reaches what the page hides (the command palette, new run, settings): a key with ⌘ or Ctrl goes nowhere
addEventListener("keydown", (e) => { if (e.metaKey || e.ctrlKey) { e.stopPropagation(); e.preventDefault() } }, true)
