// UI regression checks for the desktop web UI, run in headless Chrome.
// Serves the built UI (../ui/dist), stubs the Tauri bridge (recording every invoke),
// then asserts behavior that plain syntax checks cannot see.
//   run: npm --prefix desktop/ui run build && node desktop/tests/ui-check.mjs   (set CHROME=/path/to/chrome if needed;
//   A check that fails runs once more on its own (its first line says RETRY); one that fails twice fails the run.
//   JOBS=n runs n checks at once, by default 2 fewer than the cores (2 to 12); ONLY=text runs the checks whose name holds it;
//   FILE=wave-2 runs only the checks of desktop/tests/checks/wave-2.mjs; a check that runs past LIMIT ms, 120000 by default, fails;
//   SHOTS=dir also runs the picture-only checks and saves their screenshots there)
import { spawn } from "node:child_process";
import fs from "node:fs";
import http from "node:http";
import os from "node:os";
import path from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

const DIST = path.join(path.dirname(fileURLToPath(import.meta.url)), "..", "ui", "dist");
const CHROME = process.env.CHROME || "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome";
const MIME = { ".html": "text/html", ".js": "text/javascript", ".css": "text/css", ".woff2": "font/woff2", ".svg": "image/svg+xml" };
// the policy the app serves the page under; every response here carries it too
const CSP = "default-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data:; media-src http://127.0.0.1:*; connect-src 'self' ipc: http://ipc.localhost; frame-src http://localhost:* http://127.0.0.1:*";
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

// Runs before any page script: fake Tauri bridge + small helpers.
const stub = (cfg) => `
window.__calls = []; window.__csp = 0; let liveReads = 0, logReads = 0; const cfg = ${JSON.stringify(cfg)};
window.__cspLog = []; document.addEventListener("securitypolicyviolation", (e) => { window.__csp++; window.__cspLog.push(e.violatedDirective + " " + e.blockedURI); });
localStorage.clear(); if (!cfg.keychainNote) localStorage.setItem("practorum.keychainNoted", "1");   // its one-time toast only where a check asks for it
for (const [k, v] of Object.entries(cfg.storage || {})) localStorage.setItem(k, v);
if (cfg.settingsRaw != null) localStorage.setItem("practorum.settings", cfg.settingsRaw);
else if (cfg.settings) localStorage.setItem("practorum.settings", JSON.stringify(cfg.settings));
window.__sleep = (ms) => new Promise((r) => setTimeout(r, ms));
// renders: count the components each commit drew again (React calls a devtools hook when one is there, a production
// build too); a subtree React skipped keeps its old child fibers and is not walked
if (cfg.renders) { window.__renders = 0; const walk = (f) => { for (; f; f = f.sibling) { if (typeof f.type === "function" && (f.flags & 1)) __renders++; if (!f.alternate || f.child !== f.alternate.child) walk(f.child); } };
  window.__REACT_DEVTOOLS_GLOBAL_HOOK__ = { isDisabled: false, supportsFiber: true, renderers: new Map(), inject: () => 1, checkDCE() {}, onScheduleFiberRoot() {},
    onCommitFiberUnmount() {}, onPostCommitFiberRoot() {}, onCommitFiberRoot: (_, root) => walk(root.current.child) }; }
// <html> as it is before the app's own script runs: what the first paint shows
document.addEventListener("readystatechange", () => { if (document.readyState !== "interactive" || window.__boot) return;
  const h = document.documentElement, cs = getComputedStyle(h);
  window.__boot = { dark: h.classList.contains("dark"), preset: h.dataset.preset, size: h.dataset.size, font: h.dataset.font, brand: h.style.getPropertyValue("--brand"),
                    appRan: !!(document.getElementById("root") || {}).childElementCount }; });
// wait until a condition holds (slow CI machines), at most ms
window.__until = async (fn, ms = 3000) => { for (const end = Date.now() + ms * ${process.env.CI ? 3 : 1}; !fn() && Date.now() < end;) await __sleep(25); return fn(); };
// time until the next painted frame after a DOM change under el (for the long-list budgets)
window.__painted = (el, cond) => new Promise((res) => { const mo = new MutationObserver(() => { if (!cond()) return; mo.disconnect();
  requestAnimationFrame(() => setTimeout(() => res(performance.now()))); }); mo.observe(el, { childList: true, subtree: true }); });
window.__longTasks = 0; try { new PerformanceObserver((l) => l.getEntries().forEach((e) => { window.__longTasks += e.duration; })).observe({ type: "longtask" }); } catch {}
// scroll like a reader: the position and its scroll event together (the browser sends the event a frame later)
window.__scrollTo = (el, top) => { el.scrollTop = top; el.dispatchEvent(new Event("scroll")); };
window.__count = (c) => window.__calls.filter((x) => x.cmd === c).length;
window.__q = (s) => document.querySelector(s);
window.__click = (s) => { const e = document.querySelector(s); if (!e) throw new Error("missing " + s); e.click(); };   // says which element is missing
// a switch's state, whichever of its parts carries the id
window.__sw = (s) => { const e = __q(s); return e.getAttribute("aria-checked") || String(e.hasAttribute("data-checked") || e.checked === true); };
// set a React-controlled field the way typing does
window.__set = (el, v) => { const d = Object.getOwnPropertyDescriptor(Object.getPrototypeOf(el), "value"); d.set.call(el, v); el.dispatchEvent(new Event("input", { bubbles: true })); };
window.__key = (el, key, mod) => el.dispatchEvent(new KeyboardEvent("keydown", { key, bubbles: true, cancelable: true, metaKey: !!mod }));
const chats = { c1: { title: "chat one", engine: cfg.chatEngine || "claude-code", messages: [{ event: "user", text: "hi" }] },
                c2: { title: "chat two", engine: "codex", messages: [{ event: "user", text: "second" }] } };
for (let i = 0; i < (cfg.chatLines || 0); i++) chats.c1.messages.push({ event: "agent_message", text: "line " + i });
chats.c1.messages.splice(1, 0, ...(cfg.chatHead || []));   // records right after the first message, above the lines
chats.c1.messages.push(...(cfg.chatTail || []));
if (cfg.chatSession) chats.c1.session = cfg.chatSession;
if (cfg.chatTrack) chats.c1.track = cfg.chatTrack;
if (cfg.chatLoop) chats.c1.loop = cfg.chatLoop;   // c1 repeats a prompt   // c1 is a track's orchestrator
// dictation: a stand-in recognizer that hears "hello there" (interim), final on stop; "none": no speech recognition at all
if (cfg.speech === "none") { window.webkitSpeechRecognition = undefined; window.SpeechRecognition = undefined; }
else if (cfg.speech) window.SpeechRecognition = window.webkitSpeechRecognition = class {
  start() { window.__rec = this; setTimeout(() => { this.onstart && this.onstart(); this.onresult({ resultIndex: 0, results: [{ 0: { transcript: "hello there" }, isFinal: false }] }); }, 20); }
  stop() { this.onresult({ resultIndex: 0, results: [{ 0: { transcript: "hello there." }, isFinal: true }] }); this.onend && this.onend(); }
};
window.__org = cfg.org || { pinned: [], archived: [], sections: [], views: [], snoozed: {} };
const skill = (name, source, extra) => ({ name, description: name + " skill", source, cli: source === "codex" ? "codex" : "claude", plugin: "",
  enabled: source === "user" || source === "project" ? true : null, dir: "/h/" + name, path: "/h/" + name + "/SKILL.md", ...extra });
window.__skills = { skills: [skill("writer", "user"), skill("quiet", "user", { enabled: false }), skill("deploy", "project"),
  skill("lint", "plugin", { plugin: "kit@mk" }), skill("tables", "codex"), skill("linked", "user", { linked: "/elsewhere/x", description: "" })],
  plugins: [{ id: "kit@mk", name: "kit", cli: "claude", scope: "user", project: "", version: "1.0.0", enabled: true, description: "A kit", path: "/p", skills: 1 },
            { id: "pics@bundled", name: "pics", cli: "codex", scope: "user", project: "", version: "2.0", enabled: false, description: "", path: "/c", skills: 0 }] };
if (cfg.open) window.__practorumOpen = cfg.open;   // what open_window gives a new window to start on
window.__cfg = cfg; window.__chats = chats;   // a check can change what the next read returns
let t0 = 0;   // the first list read: a live run ends liveDoneAt ms later, however slowly the page loaded
const statusOf = (n) => cfg.runStatus || (n.includes("old") || (n.includes("live") && (cfg.liveDoneAt ? Date.now() - (t0 || Date.now()) > cfg.liveDoneAt : liveReads > 2)) ? "done" : "running");
window.__notes = []; window.__noteExtras = [];
window.__on = {};   // event listeners the app registered, e.g. the native file drop
window.__opened = [];   // links sent to the system browser
window.__TAURI__ = { opener: { openUrl: async (u) => { window.__opened.push(u); } }, dialog: { open: async (o) => (o && o.multiple ? cfg.pick || null : o && o.directory ? cfg.pickDir || null : null) },
  event: { listen: async (name, cb) => { __on[name] = cb; return () => { delete __on[name]; }; } },
  notification: { isPermissionGranted: async () => true, requestPermission: async () => "granted",
                  sendNotification: (o) => { window.__notes.push(o.title + ": " + o.body + (o.sound ? " [" + o.sound + "]" : "")); window.__noteExtras.push(o.extra || null); } },
  core: { invoke: async (cmd, args) => {
  window.__calls.push({ cmd, args });
  const sp = (args || {}).space || "";
  switch (cmd) {
    case "list_runs": t0 = t0 || Date.now(); if (cfg.listDelay) await __sleep(cfg.listDelay); return ["run-a", "run-old"].concat(cfg.listLive ? ["run-live"] : [])
      .map((n, i) => ({ space: "/demo/.practorum/" + n, status: statusOf(n), features: cfg.runFeatures || 1, done: cfg.runDone || 0, modified: Math.floor(Date.now() / 1000) - 60 - i, ...(n === "run-a" && cfg.runExtra?.merges ? { merges: cfg.runExtra.merges.filter((m) => m.answered == null).map((m) => m.feature + "@" + m.commit) } : {}) }));   // a minute ago: a done run is not yet folded into Older
    case "read_run": {
      if (sp.includes("live")) liveReads++;
      const status = statusOf(sp), log = [{ ts: "2026-01-01T00:00:00Z", event: "plan_start" }];
      for (let i = 0, n = (cfg.logLines || 0) + (cfg.logGrow ? ++logReads : 0); i < n; i++)
        log.push({ ts: "2026-01-01T00:00:01Z", event: "agent_message", text: "line " + i });
      log.push(...(cfg.logTail || []));
      window.__readAt = performance.now();
      return { ...(cfg.runExtra || {}), space: sp, status, error: status === "failed" ? "worker crashed" : "", brief: "b", tree: { sessions: {} }, notes: cfg.notes || "", budgetUsd: cfg.budgetUsd ?? null,
               features: cfg.features || [{ id: "f1", description: "d", status: "validating", checks: [] }],
               // like the backend: a copy from this log generation gets only the records it has not seen
               ...(args.logGen === 7 && args.logFrom <= log.length
                 ? { log: log.slice(args.logFrom), logFrom: args.logFrom, logGen: 7 } : { log, logFrom: 0, logGen: 7 }) };
    }
    case "start_run": await __sleep(cfg.startDelay || 0);
      if (cfg.askTrust && !(cfg.askTrust in (cfg.folders || {}))) throw "trust-needed:" + cfg.askTrust;
      if (cfg.askTrust && !cfg.folders[cfg.askTrust]) throw "this folder is not trusted, so no run starts in it";
      return args.repo + "/.practorum/run-new";
    case "approve_run": cfg.runStatus = "running"; return null;   // the builder starts
    case "resume_run": cfg.runStatus = "running"; return null;
    case "ack_note": (window.__acks = window.__acks || []).push(args.key);   // like lib.rs: the last one resumes the run
      if (window.__acks.length < (cfg.ackCount || 2)) return false; cfg.runStatus = "running"; return true;
    case "wake_run": cfg.runStatus = "running"; return null;
    case "pause_run": cfg.runStatus = "paused"; return null;
    case "git_commits": return [{ sha: "c".repeat(40), parent: "b".repeat(40), subject: "second", when: "1 hour ago" },
                                { sha: "b".repeat(40), parent: "4b825dc642cb6eb9a060e54bf8d69288fbee4904", subject: "first", when: "2 hours ago" }];
    case "git_merge_base": return { branch: "origin/main", base: "a".repeat(40) };
    case "revise_run": return null;
    case "git_diff": if (cfg.diffDelay && __count("git_diff") > 1) await __sleep(cfg.diffDelay); return { diff: cfg.diff || "", truncated: false };
    case "git_commit": return "Committed abc1234";
    case "git_pr": return "https://example.test/pr/9";
    case "reject_run": cfg.runStatus = "failed"; return "rejected";
    case "list_chats": return Object.keys(chats).map((id) => ({ id, title: chats[id].title, engine: chats[id].engine, cwd: cfg.chatCwd || "", archived: !!chats[id].archived }));
    case "archive_chat": chats[args.id].archived = args.archived; return null;
    case "search_chats": { const q = args.query.toLowerCase(); return Object.keys(chats).filter((id) => chats[id].title.toLowerCase().includes(q)
      || chats[id].messages.some((m) => (m.text || "").toLowerCase().includes(q))).map((id) => ({ id, title: chats[id].title, snippet: "…" + q + "…" })); }
    case "fork_chat": chats.c9 = { ...chats[args.id], title: chats[args.id].title + " (fork)", messages: chats[args.id].messages.slice() }; return "c9";
    case "rewind_chat": { const c = chats[args.id], t = c.messages[args.index].text; c.messages = c.messages.slice(0, args.index); c.gen = (c.gen || 1) + 1; return t; }
    case "chat_tool": if (args.tool === "handoff") chats[args.id].messages.push({ event: "notice", kind: "handoff", chat: "c2", text: "Handed off" }); return null;
    case "new_chat": chats.c3 = { title: "New chat", engine: args.engine, messages: [] }; return "c3";
    case "delete_chat": delete chats[args.id]; return cfg.kept || null;
    case "gh_ref": return { kind: args.number === 12 ? "pr" : "issue", number: args.number, title: "Fix the export", url: "https://github.com/o/demo/pull/" + args.number };
    case "chat_send_check": if (cfg.askTrust && !(cfg.askTrust in (cfg.folders || {}))) return { kind: "trust", detail: cfg.askTrust }; return cfg.sendBlock || null;
    case "send_chat": if (cfg.sendError) throw cfg.sendError;
      if (cfg.askTrust && !(cfg.askTrust in (cfg.folders || {}))) throw "trust-needed:" + cfg.askTrust;   // like permissions.rs
      chats[args.id].sent = { at: Date.now(), message: args.message };
      if (chats[args.id].title === "New chat") chats[args.id].title = args.message.slice(0, 48); return null;   // like chat.py
    case "stop_chat": if (chats[args.id] && chats[args.id].sent) chats[args.id].sent.stopped = true; return null;
    case "steer_chat": (chats[args.id].late = chats[args.id].late || []).push({ event: "user", text: args.text, steer: true }); return null;
    case "starter_ideas": return cfg.ideas || null;
    case "side_to_chat": chats.c9 = { title: "chat one (side chat)", engine: "claude-code", messages: (window.__side || []).slice() }; return "c9";
    case "git_changed_count": return cfg.changed || 0;
    case "list_commands": return cfg.commands || [];
    case "side_chat": window.__side = [...(window.__side || []), { event: "user", text: args.question }, { event: "agent_message", text: "side answer" }, { event: "turn_done" }]; return null;
    case "read_side": return { records: window.__side || [], running: false };
    case "stop_side": if (args.clear) window.__side = []; return null;
    case "read_chat": {
      const c = chats[args.id]; window.__readAt = performance.now();
      await __sleep((cfg.readDelay || {})[args.id] || 0);
      let running = !!cfg.chatRunning; const messages = c.messages.slice();
      if (c.sent) {  // a turn: silent for replyDelay (unless turn_start is written at once), runs for turnMs, then ends
        const t = Date.now() - c.sent.at, d = cfg.replyDelay || 0;
        if (cfg.turnStart) messages.push({ event: "turn_start" });
        if (t >= d) messages.push({ event: "user", text: c.sent.message });
        running = !!cfg.turnStart || t >= d;
        messages.push(...(c.late || []));
        if (c.sent.stopped) { messages.push({ event: "turn_done", stopped: true }); running = false; }
        else if (!cfg.neverFinish && t >= d + (cfg.turnMs || 700)) { messages.push({ event: "agent_message", text: "reply" }, { event: "turn_done" }); running = false; }
      }
      // like lib.rs read_chat: only what the caller's copy lacks; a list that no longer starts with the last one is a new generation
      c.gen = c.gen || 1;
      if (c.last && JSON.stringify(messages.slice(0, c.last.length)) !== JSON.stringify(c.last)) c.gen++;
      c.last = messages;
      const from = args.msgGen === c.gen && args.msgFrom != null && args.msgFrom <= messages.length ? args.msgFrom : 0;
      return { id: args.id, meta: { title: c.title, engine: c.engine, model: c.model, effort: c.effort, cwd: cfg.chatCwd || "", session_id: c.session || "", archived: !!c.archived,
                                    branch: c.branch, worktree: c.worktree, track: c.track, shared_from: c.shared_from, loop: c.loop, agent: c.agent, read_at: c.read_at ?? cfg.chatReadAt }, running, died: !!cfg.died,
               messages: messages.slice(from), msgGen: c.gen, msgFrom: from, tail: running ? (window.__tail ?? cfg.chatLiveTail ?? "") : "" };
    }
    case "watch_run": case "watch_runs": case "watch_chat": return cfg.push ? true : null;   // true: the core pushes changes
    case "check_runtime": if (cfg.runtimeDelay) await __sleep(cfg.runtimeDelay);   // a slow check: the loading screen shows
      window.__runtimeChecks = (window.__runtimeChecks || 0) + 1;
      if (cfg.wslSetup && window.__runtimeChecks <= (cfg.runtimeBadChecks || 0))
        return { python: null, ok: false, title: "Practorum needs WSL 2", message: "In PowerShell as administrator run wsl --install.", url: "https://learn.microsoft.com/windows/wsl/install", setup: cfg.wslSetup, claude: false, codex: false, git: false, gh: false };
      return window.__runtimeChecks > (cfg.runtimeBadChecks || 0)
        ? { python: "3.12.1", ok: true, message: "", claude: true, codex: false, git: true, gh: true }
        : { python: "3.9.6", ok: false, message: "Practorum needs Python 3.11 or newer; this Mac has Python 3.9.6. Install Python 3.11 or newer from python.org or with brew install python, then click Retry.",
            claude: true, codex: true, git: true, gh: true, grok: true, min: { claude: "2.1.86", codex: "0.46.0", grok: "2.0.25" } };
    case "wsl_setup": await __until(() => window.__setupGo, 20000); if (cfg.setupError && !window.__setupFailed) { window.__setupFailed = 1; throw cfg.setupError; } return { restart: !!cfg.setupRestart };
    case "restart_windows": return null;
    case "running_work": return cfg.work || { runs: 0, chats: 0 };
    case "check_update": if (args.install && cfg.installError) throw cfg.installError; if (args.install) return cfg.installing ? new Promise(() => {}) : "0.2.0"; if (cfg.updateError) throw cfg.updateError; if (cfg.updateBadChecks-- > 0) throw "no network"; return cfg.update || null;
    case "list_files": return cfg.files || ["README.md", "src/app.tsx", "src/lib/util.ts"];
    case "read_file": return args.path.endsWith(".md") ? "# Read me\\n\\nSome **bold** text.\\n" : "const a = 1\\nexport default a\\n";
    case "read_image": return "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg";
    case "write_file": if (cfg.clash && !window.__clashed && args.expect) { window.__clashed = 1; throw "changed on disk since you opened it"; } return "s2";
    case "file_stamp": return "s1";
    case "render_pdf": { const total = cfg.pdfTotal || 2, from = args.from || 0;   // two pages a call, from where it is asked
      return { pages: Array.from({ length: Math.max(0, Math.min(2, total - from)) }, () => "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg"), from, total }; }
    case "pr_fix_status": if (cfg.fixError) throw cfg.fixError; return cfg.fix || { exists: false };
    case "pr_fix_push":   // like reviews.rs: the push needs everything the confirm showed
      if (!["branch", "remote", "url", "target"].every((k) => typeof args[k] === "string" && args[k])) throw "not what you confirmed: look again";
      return "Pushed to feature on origin";
    case "pty_open": return cfg.ptyNext ? cfg.ptyNext++ : 7;
    case "chat_workspace": chats[args.id].branch = "practorum/chat-" + args.id;
      if (args.mode === "worktree") chats[args.id].worktree = "/demo/.practorum/chat-" + args.id; return { cwd: chats[args.id].worktree || "/demo", branch: chats[args.id].branch, ...(cfg.wsPrompt ? { prompt: cfg.wsPrompt } : {}) };
    case "add_permission_rule": if (cfg.ruleError) throw cfg.ruleError; return null;
    case "list_permission_rules": return cfg.rules || [];
    case "remove_permission_rule": cfg.rules = (cfg.rules || []).filter((r) => !(r.tool === args.tool && r.pattern === args.pattern)); return cfg.rules;
    case "list_trusted_folders": return cfg.folders || {};
    case "pick_folder": return cfg.pickDir || null;   // permissions.rs: the core's own folder picker
    case "set_folder_trust": {   // permissions.rs: a grant is the answer to the core's native question (cfg.trustAnswer: true, false, or null for Cancel)
      cfg.folders = { ...(cfg.folders || {}) };
      const d = args.trusted === true && cfg.folders[args.folder] !== true ? ("trustAnswer" in cfg ? cfg.trustAnswer : true) : args.trusted;
      if (args.trusted === true && d == null) return cfg.folders[args.folder] ?? null;
      if (d == null) delete cfg.folders[args.folder]; else cfg.folders[args.folder] = d; return d ?? null; }
    case "open_pr": return "https://example.test/pr/7";
    case "list_automations": return cfg.autos || [];
    case "automation_history": return cfg.autoHistory || [];
    case "preview_schedule": return args.text.includes("minute") ? { error: "schedule: runs must be at least 5 minutes apart" }
      : { schedule: { cron: "0 9 * * 1,2,3,4,5", text: args.text }, next: ["2026-12-14T09:00", "2026-12-15T09:00", "2026-12-16T09:00"] };
    case "automation_agent": return args.action === "draft"
      ? { draft: { name: "pr-digest", kind: "cron", schedule: "every weekday at 9", brief: "Summarize the open pull requests.", description: "PR digest" } }
      : { proposal: { brief: "Check the build.\\nStop when it is green.", description: "Build check" }, why: "Two runs failed without saying why.",
          diff: "diff --git a/brief b/brief\\n--- a/brief\\n+++ b/brief\\n@@ -1 +1,2 @@\\n Check the build.\\n+Stop when it is green.\\n" };
    case "ci_workflow": return args.install ? { branch: "practorum/ci-" + args.template, commit: "abc", path: ".github/workflows/x.yml" }
      : { path: ".github/workflows/practorum-" + args.template + ".yml", command: "npm ci && npm test", exists: false,
          diff: "diff --git a/.github/workflows/x.yml b/.github/workflows/x.yml\\nnew file mode 100644\\n--- /dev/null\\n+++ b/.github/workflows/x.yml\\n@@ -0,0 +1,2 @@\\n+name: QA smoke\\n+on: pull_request\\n" };
    case "automation_health": if (args.degradedAfter !== undefined) window.__health = { degraded_after: args.degradedAfter, pause_after: args.pauseAfter };
      return window.__health || { degraded_after: 2, pause_after: 5 };
    case "automation_dashboard": return cfg.dashboardHtml ?? "<h1>Builds</h1>";
    case "rotate_automation_secret": return "http://127.0.0.1:4100/hook/new";
    case "read_worktree_profiles": return cfg.profiles || { profiles: [{ name: "Default", copy: [".env"], setup: "npm ci" }], default: "Default", keep: 20 };
    case "write_worktree_profiles": cfg.profiles = { profiles: args.profiles, default: args.default, keep: args.keep }; return null;
    case "read_services": return cfg.services || [{ name: "web", start: "npm run dev -- --port $PORT", health: "http://127.0.0.1:$PORT/", stop: "" }];
    case "write_services": return null;
    case "read_permissions": return args.repo ? { allow: ["git push"], ask: [], block: [] } : { allow: [], ask: ["npm publish"], block: ["rm -rf", "curl"] };
    case "write_permissions": return null;
    case "preview_proxy": return cfg.proxy ? cfg.previewBase + new URL(args.target).pathname + (cfg.proxyPass ? "?__practorum_pass=" + cfg.proxyPass : "") : null;   // a check's own page server stands in for the proxy
    case "preview_snapshot": return "/tmp/practorum-preview/preview-1.png";
    case "read_evidence_image": return "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==";
    case "read_connectors": return { mcpServers: {
      github: { command: "npx", args: ["-y", "@modelcontextprotocol/server-github"], env: { GITHUB_TOKEN: { keychain: true } } },
      linear: { type: "http", url: "https://mcp.linear.app/mcp", disabled: true, auth: cfg.linearAuth || "none" } } };
    case "connect_connector": await __until(() => window.__cancelled, 600);
      if (window.__cancelled) { window.__cancelled = false; throw "sign-in cancelled"; } cfg.linearAuth = "connected"; return null;
    case "cancel_connect": window.__cancelled = true; return null;
    case "disconnect_connector": cfg.linearAuth = "none"; return null;
    case "test_connector": await __sleep(100); return args.name === "github"
      ? { ok: true, tools: ["a", "b", "c"], error: "", stderr_tail: "" }
      : { ok: false, tools: [], error: "HTTP 401: bad key", stderr_tail: "denied" };
    case "scan_mcp_imports": return [
      { source: "cursor", label: "Cursor", path: "/h/.cursor/mcp.json", servers: [
        { name: "sentry", server: { command: "npx", args: ["@sentry/mcp-server"], env: { SENTRY_ACCESS_TOKEN: { keychain: true } } } },
        { name: "fs", server: { command: "mcp-fs" } }] },
      { source: "vscode", label: "VS Code", path: "/h/Code/User/mcp.json", servers: [{ name: "api", server: { type: "http", url: "https://api.test/mcp" } }] }];
    case "import_connectors": return args.list.map((x) => x.name);
    case "search_mcp_registry": return { next_cursor: null, servers: [{ name: "com.example/dissent", title: "Dissent", description: "A second opinion", version: "0.10.7",
      remotes: [{ type: "streamable-http", url: "https://dissent.example.test/v1/mcp", headers: ["Authorization"] }],
      packages: [{ registry: "npm", identifier: "dissent", version: "0.10.7", transport: "stdio", env: ["OPENROUTER_API_KEY"], args: ["mcp"] },
                 { registry: "pypi", identifier: "dissent-py", version: "1.0.2", transport: "stdio", env: [], args: [] }] }] };
    case "list_projects": if (cfg.projectsDelay) await __sleep(cfg.projectsDelay); return cfg.projects || [];
    case "save_project": { const l = (cfg.projects || []).filter((p) => p.name !== args.previous); l.push(args.project); return cfg.projects = l; }
    case "delete_project": return cfg.projects = (cfg.projects || []).filter((p) => p.name !== args.name);
    // like the core: snoozed items wait, done ones only in the All view, only the kinds Settings → Inbox lets in
    case "list_inbox": return (cfg.inbox || []).filter((i) => !(__org.snoozed[i.id] > Date.now()) && (args.all || !i.done) && (!args.kinds || args.kinds.includes(i.kind)))
      .map((i) => ({ ...i, done: !!i.done }));
    case "mark_inbox": for (const i of cfg.inbox || []) if (args.ids.includes(i.id)) { i.seen = !args.unread; if (args.done) i.done = true; if (args.restore) i.done = false; }
      return null;
    case "list_sessions": return cfg.sessions || [];
    case "get_organize": return JSON.parse(JSON.stringify(__org));
    case "set_organize": __org[args.key] = args.value; return JSON.parse(JSON.stringify(__org));
    case "list_skills": return JSON.parse(JSON.stringify(__skills));
    case "read_skill": return { name: "writer", description: "Writes", body: "# Writer\\n\\nUse **short** sentences." };
    case "create_skill": __skills.skills.push({ name: args.name, description: args.description, source: args.scope, cli: "claude", plugin: "", enabled: true,
      dir: "/h/.claude/skills/" + args.name, path: "/h/.claude/skills/" + args.name + "/SKILL.md" }); return "/h/.claude/skills/" + args.name + "/SKILL.md";
    case "answer_question": return null;
    case "read_providers": return { providers: cfg.providers || [] };
    case "save_provider": { const l = (cfg.providers || []).filter((p) => p.id !== (args.original || args.provider.id));
      l.push({ ...args.provider, ...(args.key ? { key: { keychain: true } } : {}) }); cfg.providers = l; return { providers: l }; }
    case "connect_openrouter": { const no = await new Promise((done) => { window.__signIn = done; }); if (no) throw no;
      cfg.providers = [...(cfg.providers || []), { id: "openrouter", name: "OpenRouter", kind: "openrouter", base_url: "https://openrouter.ai/api/v1", models: ["~z-ai/glm-latest"], key: { keychain: true } }];
      return { providers: cfg.providers, id: "openrouter" }; }
    case "cancel_openrouter": window.__signIn("sign-in cancelled"); return null;
    case "remove_provider": cfg.providers = (cfg.providers || []).filter((p) => p.id !== args.id); return { providers: cfg.providers };
    case "test_provider": await __sleep(100); return args.id === "openrouter" ? { ok: true, detail: "2 models available", error: "" }
      : { ok: false, detail: "", error: "HTTP 401: Bearer ••••" };
    case "pr_list": if (cfg.prError) throw cfg.prError; return (cfg.prs || []).filter((p) => args.filter !== "mine" || p.author === "me");
    case "pr_view": return cfg.pr;
    case "pr_diff_text": if (cfg.diffDelay && __count("pr_diff_text") > 1) await __sleep(cfg.diffDelay); return { diff: cfg.diff || "", truncated: false };
    case "pr_checks_list": return cfg.prChecks || [];
    case "pr_review": if (cfg.reviewDelay) await __sleep(cfg.reviewDelay); if (cfg.reviewError && !window.__reanchored) throw cfg.reviewError; return cfg.reviewSent || null;
    case "pr_merge": return "Merged #" + args.number;
    case "pr_fix_worktree": return "/demo/.practorum/pr-" + args.number;
    case "pr_summary": return { text: "## Walkthrough\\nIt adds **export**.", findings: cfg.findings || [], ...(cfg.layers ? { layers: cfg.layers } : {}), input_tokens: 1200, cached_tokens: 0, output_tokens: 300, cost_usd: 0.42,
      engine: args.engine, model: args.model, cached: !args.refresh, sha: "abc1234def" };
    case "pr_from_link": { const n = args.url.startsWith("https://github.com/o/demo/pull/") ? Number(args.url.split("/").pop()) : 0;
      if (!n) throw "that pull request is in evil/x, not in this project's repo (o/demo)"; return n; }
    case "pr_set_state": return "done: " + args.action;
    case "pr_pick_lists": return { labels: [{ name: "bug" }, { name: "docs" }], people: ["ann", "bob"], milestones: ["v1.0", "Next release"] };
    case "pr_edit_people": return null;
    case "pr_merge_status": return cfg.mergeStatus || { open: true, draft: false, mergeable: "MERGEABLE", state: "CLEAN", review: "", conflicts: false, ready: true,
      failing: [], pending: [], required: [], blockers: [], brief: "" };
    case "pr_stack": return cfg.stack || [];
    case "pr_threads": return cfg.threads || { viewer: "me", threads: [], reactions: {} };
    case "pr_comment_act": return null;
    case "pr_autofix": if (args.on !== undefined) window.__autofix = args.on;
      return { on: !!window.__autofix, log: __calls.filter((x) => x.cmd === "pr_autofix_record").map((x) => ({ time: 1, text: x.args.text })) };
    case "pr_autofix_list": return (window.__autofix ?? cfg.autofixOn) ? [{ repo: "/demo", number: 12 }] : [];
    case "pr_autofix_tick": if (cfg.autofixTick) return cfg.autofixTick;
      return __count("pr_autofix_tick") === 1 ? { action: "fix", cwd: "/demo/.practorum/pr-12", brief: "Pull request #12: the check test failed." } : { action: "none" };
    case "pr_autofix_take": return { cwd: "/demo/.practorum/pr-12", brief: "Pull request #12: eve commented: and z" };
    case "pr_autofix_record": return null;
    case "pr_qa": return { summary: "Tried the export", ok: false, recording: "1 screenshot(s)", input_tokens: 100, cached_tokens: 0, output_tokens: 50, cost_usd: 0.1,
      steps: [{ action: "start the app", expected: "it starts", observed: "it started", pass: true }, { action: "export", expected: "a file", observed: "error 500", pass: false }],
      shots: ["data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNkYPhfDwAChwGA60e6kgAAAABJRU5ErkJggg=="],
      engine: args.engine, model: args.model, cached: false, sha: "abc1234def", ...(cfg.qa || {}) };
    case "run_summary": return { text: "## Run\\nIt adds **things**.", input_tokens: 10, cached_tokens: 0, output_tokens: 5, cost_usd: null,
      engine: args.engine, model: args.model, cached: false, sha: args.to };
    case "read_stats": return cfg.stats || null;
    case "intake_keys": return window.__ikeys || (window.__ikeys = { "linear/api_key": false, "jira/api_token": false, "slack/token": true, "jira/site": "", "jira/email": "" });
    case "set_intake_key": if (args.account === "jira/site" && !args.value.startsWith("https://")) throw "the Jira site must start with https://";
      window.__ikeys[args.account] = args.account.startsWith("jira/s") || args.account === "jira/email" ? args.value : !!args.value; return window.__ikeys;
    case "project_readiness": return args.refresh ? (window.__ready = { ok: false, at: 1797000000, commands_from: "run-a", checks: [
      { name: "tool: git", ok: true, detail: "found" }, { name: "clean checkout", ok: false, detail: "uncommitted changes in a.txt: commit or stash them" },
      { name: "command: npm test", ok: true, detail: "starts (exit 1; nothing is built yet)" }] }) : (window.__ready || null);
    case "list_tracks": return (cfg.tracks || []).map((w) => ({ ...w }));
    case "read_track": { const w = (cfg.tracks || []).find((x) => x.id === args.id); if (!w) throw "no such track";
      return { meta: { ...w }, work: cfg.wsWork || [], tasks: cfg.wsTasks || [], logbook: cfg.wsLogbook || [], actions: cfg.wsActions || [], pending: (cfg.wsPending || []).map((r) => ({ ...r })), ...(cfg.wsRead || {}) }; }
    case "create_track": { const w = { id: "e" + ((cfg.tracks || []).length + 1), name: args.name, goal: args.goal, repo: args.repo, engine: args.engine, chat: "c1",
      template: args.template, approve_plan: true, max_parallel: 2, max_per_day: 6, created: 9 }; cfg.tracks = [...(cfg.tracks || []), w]; return w; }
    case "update_track": { const w = cfg.tracks.find((x) => x.id === args.id); Object.assign(w, args.patch); return { ...w }; }
    case "delete_track": cfg.tracks = cfg.tracks.filter((x) => x.id !== args.id); return null;
    case "take_track_requests": { const r = cfg.wsRequests || []; cfg.wsRequests = []; return r; }
    case "answer_track_request": cfg.wsPending = (cfg.wsPending || []).filter((r) => r.id !== args.id); return null;
    case "claim_track_request": { const r = (cfg.wsPending || []).find((x) => x.id === args.id); if (!r) throw "this request is no longer waiting";
      cfg.wsPending = cfg.wsPending.filter((x) => x !== r); return { ...r, ask: false }; }
    // wave 7: plugins, secrets, diagnostics, the setup checklist, worktree cleanup, bulk delete
    case "plugin_catalog": return cfg.catalog || null;
    case "plugin_action": if (cfg.pluginError) throw cfg.pluginError; return "done: " + args.action + " " + args.target;
    case "list_secrets": return cfg.secrets || [];
    case "replace_secret": return cfg.secrets;
    case "delete_secret": cfg.secrets = cfg.secrets.filter((x) => x.id !== args.id); return cfg.secrets;
    case "diagnostics": return cfg.diag || null;
    case "save_bug_report": return "/Users/me/Downloads/practorum-report-1.zip";
    case "setup_status": return cfg.setup || null;
    case "list_worktrees": return cfg.trees || { worktrees: [], branches: [], keep: 20 };
    case "remove_worktrees": if (!args.force && args.paths.some((p) => p.includes("chat-"))) throw "/demo/.practorum/chat-x has uncommitted changes (a.txt)";
      cfg.trees = { ...cfg.trees, worktrees: cfg.trees.worktrees.filter((w) => !args.paths.includes(w.path)), branches: cfg.trees.branches.filter((b) => !args.branches.includes(b.name)) }; return cfg.trees;
    case "delete_run": return null;
    case "run_unmerged": return (cfg.unmerged || {})[args.space] || [];
    case "branch_pr": return cfg.branchPr || null;
    case "list_agents": return cfg.agents || [];
    case "codex_models": return cfg.codexModels || [];
    case "set_chat_agent": chats[args.id].agent = args.agent; return null;
    case "save_download": return "/Users/me/Downloads/" + args.name;
${WAVE_STUBS}
    default: return null;
  }
} } };`;

// Accessibility: axe-core on each main screen; serious and critical problems fail the check.
const AXE = fs.readFileSync(path.join(DIST, "..", "node_modules", "axe-core", "axe.min.js"), "utf8");
const axeScan = `
  let screens = 0; const found = [], esc = async () => { __key(document.activeElement || document.body, "Escape"); await __sleep(300); };
  const scan = async (where) => {
    await __sleep(400);   // sheets and dialogs fade in: their colors are only final after that
    const r = await axe.run(document, { resultTypes: ["violations"] }); screens++;
    for (const v of r.violations) if (v.impact === "serious" || v.impact === "critical")
      found.push(where + ": " + v.id + " x" + v.nodes.length + " " + v.nodes.map((n) => n.target.join(" ") + (n.any[0] && n.any[0].data && n.any[0].data.contrastRatio ? " [" + n.any[0].data.fgColor + " on " + n.any[0].data.bgColor + " = " + n.any[0].data.contrastRatio + "]" : "")).join(" | "));
  };`;
const axeResult = `return { ok: found.length === 0, detail: found.length ? found.join(" ; ") : "no serious or critical problems on " + screens + " screens" };`;
const axeTour = axeScan + `
  practorum.setRepo("/demo"); practorum.selectRun("/demo/.practorum/run-a"); await __sleep(500); await scan("run view");
  __q('[data-tab="log"]').click(); await scan("run log");
  __q('[data-tab="changes"]').click(); await __until(() => __q("#diff-view .hljs-keyword")); await scan("run changes");
  __q('[data-layout="split"]').click(); await scan("run changes, split");
  __q("#review-run").click(); await __until(() => __q("#run-review .diff-file")); await scan("run review before its PR"); await esc();
  __q('[data-tab="notes"]').click(); await __until(() => __q("#arch-notes")); await scan("run notes");
  __q('[role="tab"]').click(); await __sleep(100); __q("#board .feat").click(); await scan("feature sheet");
  __q(".check-output").click(); await __until(() => __q("#evidence-text")); await scan("check output"); await esc(); await esc();
  for (const st of ["awaiting", "failed", "paused"]) { __cfg.runStatus = st; practorum.selectRun("/demo/.practorum/run-a"); await __sleep(300); await scan("run " + st); }
  __key(document.body, ";", true); await __until(() => __q("#nav-hints")); __key(document.body, "s"); await scan("keyboard navigation"); await esc();
  __q("#new").click(); await scan("new run dialog"); await esc();
  await practorum.openPalette(); await scan("command menu"); await esc();
  __key(document.body, "/", true); await scan("shortcuts"); await esc();
  __q('#runlist .row-menu').click(); await __until(() => __q(".row-pin")); await scan("run row menu"); await esc();
  __q('.mtab[data-mode="inbox"]').click(); await __until(() => __q(".inbox-item")); __q(".inbox-item").focus(); await scan("inbox");
  __q("#inbox-info-toggle").click(); await __until(() => __q("#inbox-info")); __q('#inbox-scope [data-scope="all"]').click(); await scan("inbox, all, details");
  __q('.mtab[data-mode="sessions"]').click(); await __until(() => __q(".session-row")); await scan("all sessions");
  __on["quit-requested"]({ payload: { runs: 1, chats: 1 } }); await __until(() => __q("#quit-dialog")); await scan("quit dialog"); await esc();
  __q('.mtab[data-mode="chat"]').click(); await __sleep(200); __q("#chatlist .run").click(); await __sleep(400); await scan("chat");
  __q("#chat-changes").click(); await __until(() => __q("#changes-sheet #diff-view")); await scan("chat changes sheet"); await esc();
  __set(__q("#chat-input"), "/"); await __until(() => __q("#slash-menu")); await scan("slash menu"); await esc();
  __q("#chat-tools").click(); await __until(() => __q('[data-tool="fork"]')); await scan("session menu"); await esc();
  __q("#chat-tools").click(); await __until(() => __q('[data-tool="cost"]')); __q('[data-tool="cost"]').click(); await __until(() => __q("#usage-dialog")); await scan("cost dialog"); await esc();
  __q("#chat-tools").click(); await __until(() => __q('[data-tool="details"]')); __q('[data-tool="details"]').click(); await __until(() => __q("#details-dialog")); await scan("details dialog"); await esc();
  __key(document.body, "f", true); await __until(() => __q("#find-bar")); __set(__q("#find-bar input"), "hi"); await scan("find bar"); __key(__q("#find-bar input"), "Escape");
  __q("#chat-side").click(); await __until(() => __q("#side-chat")); await scan("side chat"); await esc();
  document.querySelectorAll("#chatlist .run")[1].dispatchEvent(new MouseEvent("click", { bubbles: true, metaKey: true })); await __until(() => __q("#chat-tiles")); await scan("chat tiles");
  __q('.mtab[data-mode="automations"]').click(); await scan("automations");
  __q('.mtab[data-mode="reviews"]').click(); await __until(() => __q(".pr-row")); __q(".pr-row").click(); await __until(() => __q("#pr-conversation")); await scan("pull request");
  __q('[data-tab="pr-checks"]').click(); await __until(() => __q(".pr-check")); await scan("pull request checks");
  __q('[data-tab="pr-qa"]').click(); await __until(() => __q("#qa-run")); __q("#qa-run").click(); await __until(() => __q("#qa-dialog")); await scan("QA confirm");
  __q("#qa-confirm").click(); await __until(() => __q("#qa-steps")); await scan("pull request QA");
  __q("#pr-more").click(); await __until(() => __q("#pr-close")); await scan("pull request actions"); await esc();
  __q('[data-field="label"] .people-add').click(); await __until(() => __q(".people-option")); await scan("label picker"); await esc();
  __q('.mtab[data-mode="stats"]').click(); await __until(() => __q("#stats-days")); await scan("stats");
  __q('.mtab[data-mode="runs"]').click(); await __until(() => __q("#repo"));
  __q("#repo").click(); await __until(() => __q("#project-readiness")); __q("#project-readiness").click(); await __until(() => __q("#ready-check"));
  __q("#ready-check").click(); await __until(() => __q("#ready-checks")); await scan("readiness report");
  __q('.mtab[data-mode="settings"]').click(); await __sleep(100);
  for (const t of [...document.querySelectorAll("[data-tab]")].filter((b) => b.offsetParent).map((b) => b.dataset.tab)) { __q('[data-tab="' + t + '"]').click(); await scan("settings " + t); }
  __set(__q("#settings-search"), "sound"); await __until(() => __q(".settings-hit")); await scan("settings search"); __set(__q("#settings-search"), "");
  __q('[data-tab="connectors"]').click(); await __sleep(200); __q("#conn-new").click(); await scan("add connector dialog"); await esc();
  __q('[data-tab="skills"]').click(); await __until(() => __q(".skill-view")); __q(".skill-view").click(); await __until(() => __q("#skill-body strong")); await scan("skill sheet"); await esc();
  __q("#skill-new").click(); await __until(() => __q("#skill-name")); await scan("add skill"); await esc();
  return { ok: found.length === 0, detail: found.length ? found.join(" ; ") : "no serious or critical problems on " + screens + " screens" };`;
const READY_REC = { ts: "2026-01-01T00:00:00.5Z", event: "readiness", ok: false, mode: "warn", checks: [
  { name: "tool: git", ok: true, detail: "found" }, { name: "clean checkout", ok: false, detail: "uncommitted changes in a.txt: commit or stash them" }] };
const AXE_CFG = { runStatus: "done", chatCwd: "/demo", sessions: [
    { kind: "run", id: "/demo/.practorum/run-a", title: "run-a", status: "done", project: "demo", engine: "claude-code", updated: 3000, costUsd: 1.5 },
    { kind: "chat", id: "c2", title: "chat two", status: "idle", project: "", engine: "codex", updated: 2000, costUsd: null }],
  projects: [{ name: "demo", repo: "/demo", defaults: {} }],
  runExtra: { assertions: [{ id: "A1", text: "the list shows the new item" }, { id: "A2", text: "an empty title is refused" }] },
  org: { pinned: ["run:/demo/.practorum/run-old"], archived: [], sections: [{ name: "Release", items: ["run:/demo/.practorum/run-a"] }], views: [{ name: "Failing", mode: "runs", filter: "failed", q: "", project: "/demo" }], snoozed: {} }, chatTail: [{ event: "usage", input_tokens: 9, output_tokens: 3, cost_usd: 0.02 }, { event: "turn_done" }], features: [{ id: "f1", description: "d", status: "validated", checks: [{ id: "c1", kind: "tests_pass", status: "pass", params: { command: "npm test" }, assertions: ["A1"], log: "/demo/.practorum/run-a/evidence/f1-a1/c1.log" }] }],
  notes: "## Layout\n- `src/` holds the code", budgetUsd: 5,
  logLines: 5, logTail: [READY_REC, { ts: "2026-01-01T00:00:01Z", event: "spawn", feature: "f1", attempt: 1 },
    { ts: "2026-01-01T00:00:02Z", event: "tool_call", feature: "f1", id: "t1", name: "Bash", detail: "npm test", ok: true, output: "ok" }] };

// pick an option of a Select by the start of its text
const PICK = `const pick = async (sel, text) => { __q(sel).click(); const opt = () => [...document.querySelectorAll('[role="option"]')].find((o) => o.textContent.trim().startsWith(text));
  await __until(opt); opt().click(); await __until(() => !opt()); };`;
const AUTOS = [
  { name: "nightly", kind: "cron", repo: "/demo", engine: "claude-code", brief: "Check the build.", schedule: { cron: "0 9 * * 1,2,3,4,5", text: "every weekday at 9" },
    next: ["2026-12-14T09:00", "2026-12-15T09:00", "2026-12-16T09:00"], description: "Morning build check", effort: "high", cwd: "web",
    notes: "- 2026-12-11: handled issue 4\n", dashboard: true, health: { state: "degraded", fails: 2, since: "2026-12-12T09:00:00Z" },
    stats: { runs: 4, done: 2, failed: 2, awaiting: 0, noop: 1, did_work: 1, no_op: 1, last: "2026-12-12T09:00:00Z" } },
  { name: "hook", kind: "webhook", repo: "/demo", engine: "fake", brief: "b", ask: true, body: true, url: "http://127.0.0.1:4100/hook/tok",
    filter: { path: "action", op: "equals", value: "opened" }, per_hour: 5 }];
const PROPOSALS = [{ event: "proposal", kind: "automation", id: "p-1", automation: { name: "nightly-tests", kind: "cron", brief: "Run the tests", schedule: "every day at 7", ask: false } },
  { event: "proposal", kind: "automation", id: "p-2", automation: { name: "nightly", kind: "cron", brief: "New brief from the chat" } }];
const toAutos = `practorum.setRepo("/demo"); __q('.mtab[data-mode="automations"]').click(); await __until(() => __q('.auto-row[data-name="nightly"]'));`;
const axeAutos = axeScan + PICK + `
  ${toAutos} await scan("automations with a degraded one");
  __q('.auto-row[data-name="nightly"] .auto-open').click(); await __until(() => __q("#auto-notes")); await scan("automation overview: notes, health");
  __q('[data-tab="dashboard"]').click(); await __until(() => __q("#auto-dashboard")); await scan("automation dashboard");
  __q('[data-tab="config"]').click(); await __until(() => __q("#auto-schedule-next")); await scan("automation config: plain-word schedule, run options");
  await esc(); __q('.auto-row[data-name="hook"] .auto-open').click(); await __until(() => __q("#auto-rotate")); __q("#auto-rotate").click();
  await __until(() => __q("#auto-rotate-dialog")); await scan("rotate secret"); await esc(); await esc();
  __q('.auto-row[data-name="hook"] .auto-menu').click(); await __until(() => __q('[data-action="edit"]')); __q('[data-action="edit"]').click(); await __until(() => __q("#auto-filter-path")); await scan("webhook filter and cap"); await esc();
  __q("#auto-new").click(); await __until(() => __q("#auto-kind")); await pick("#auto-kind", "On GitHub"); await pick("#auto-event", "New commits"); await __until(() => __q("#auto-branch")); await scan("github events with a branch"); await esc();
  __q("#auto-describe").click(); await __until(() => __q("#auto-describe-text")); await scan("describe dialog"); await esc();
  __q('.auto-row[data-name="nightly"] .auto-menu').click(); await __until(() => __q('[data-action="improve"]')); __q('[data-action="improve"]').click();
  await __until(() => __q("#auto-improve .diff-file")); await scan("review and improve"); await esc();
  __q("#auto-more").click(); await __until(() => __q('[data-action="ci"]')); __q('[data-action="ci"]').click(); await __until(() => __q("#ci-preview"));
  __q("#ci-preview").click(); await __until(() => __q("#auto-ci .diff-file")); await scan("CI workflow diff"); await esc();
  __q("#auto-more").click(); await __until(() => __q('[data-action="health"]')); __q('[data-action="health"]').click(); await __until(() => __q("#health-degraded") && __q("#health-degraded").value); await scan("health settings"); await esc();
  __q('.mtab[data-mode="chat"]').click(); await __until(() => __q("#chatlist .run")); __q("#chatlist .run").click(); await __until(() => __q(".e-proposal")); await scan("a proposed automation in a chat");
  ` + axeResult;
const toChat = `__q('.mtab[data-mode="chat"]:not([aria-pressed="true"])')?.click(); await __sleep(200);
  __q("#chatlist .run").click(); await __sleep(400);`;
const openChat = `${toChat} __q("#chat-tools").click(); await __until(() => __q('[data-tool="rename"]')); __q('[data-tool="rename"]').click(); await __until(() => __q(".title-edit"));`;
// pick an item of the chat menu (⋯) by its data-tool
const chatMenu = (tool) => `__q("#chat-tools").click(); await __until(() => __q('[data-tool="${tool}"]')); __q('[data-tool="${tool}"]').click();`;
const say = (t) => `__set(__q("#chat-input"), "${t}"); await __sleep(20); __key(__q("#chat-input"), "Enter");`;
const runA = `practorum.setRepo("/demo"); practorum.selectRun("/demo/.practorum/run-a"); await __sleep(400);`;
const logTab = `__q('[data-tab="log"]').click(); await __sleep(150);`;
const red = `(() => { const p = document.createElement("i"); p.className = "text-destructive"; document.body.append(p); return getComputedStyle(p).color; })()`;
const PLAN = { runStatus: "awaiting", features: [{ id: "f1", description: "d", status: "pending", checks: [
  { id: "c1", kind: "tests_pass", params: { command: "npm test" } },
  { id: "c2", kind: "tests_pass", params: { command: "npm test" } },
  { id: "c3", kind: "file_contains", params: { path: "a.txt", needle: "b" } }] }] };
const startNew = `practorum.setRepo("/demo"); __q("#new").click(); await __sleep(300); __set(__q("#brief"), "x"); await __sleep(20); __q("#start").click(); await __sleep(300);
    const c = __calls.find((x) => x.cmd === "start_run");`;
const DIFF = "diff --git a/app.py b/app.py\nindex 1..2 100644\n--- a/app.py\n+++ b/app.py\n@@ -1,2 +1,2 @@\n def hello():\n-    return 1\n+    return 2\ndiff --git a/new.txt b/new.txt\nnew file mode 100644\n--- /dev/null\n+++ b/new.txt\n@@ -0,0 +1 @@\n+fresh\n";
const MERGED = [{ ts: "2026-01-01T00:00:02Z", event: "worker_start", feature: "f1", base: "aaaaaaa1111" },
  { ts: "2026-01-01T00:00:09Z", event: "merged", feature: "f1", commitId: "c1", head: "bbbbbbb2222" }];
// Reviews: two open PRs of /demo, one opened with a conversation; and the numbers of the Stats page
const PRS = [{ number: 12, title: "Add export", author: "ann", updated: "2026-12-10T10:00:00Z", head: "export", base: "main", draft: false, review: "REVIEW_REQUIRED", checks: "fail", sha: "abc1234def", url: "https://github.com/o/r/pull/12" },
  { number: 13, title: "Draft thing", author: "me", updated: "2026-12-09T10:00:00Z", head: "d", base: "main", draft: true, review: "", checks: "pass", sha: "def5678", url: "" }];
const PR = { ...PRS[0], body: "Adds **export** to the CLI.", state: "OPEN", mergeable: "MERGEABLE", additions: 3, deletions: 1, files: 2,
  thread: [{ author: "bob", body: "Please rename `x`.", time: "2026-12-10T11:00:00Z", kind: "changes_requested" },
           { author: "cy", body: "", time: "2026-12-10T12:00:00Z", kind: "approved" }] };
const PR_CHECKS = [{ name: "test", state: "FAILURE", bucket: "fail", link: "https://ci.test/1", workflow: "CI" }, { name: "lint", state: "SUCCESS", bucket: "pass", link: "", workflow: "CI" }];
const STATS = { runs: 7, done: 5, failed: 2, chats: 3, turns: 9, activeMs: 3723000, tokens: 1200000, costUsd: 7.5,
  models: [{ engine: "claude-code", model: "", tokens: 1000000, costUsd: 7.5 }, { engine: "codex", model: "gpt-x", tokens: 200000, costUsd: null }],
  longest: { name: "run-a", project: "demo", space: "/demo/.practorum/run-a", ms: 600000 },
  projects: [{ name: "demo", runs: 7, activeMs: 3000000, tokens: 1200000, costUsd: 7.5 }],
  results: { now: { perMerged: { count: 6, costUsd: 1.25 }, estimated: true, unpriced: 2, merged: 8, firstTime: 6, started: 9, redone: 3, ended: 7, alone: 5 },
    before: { perMerged: { count: 3, costUsd: 2.1 }, estimated: false, unpriced: 0, merged: 4, firstTime: 2, started: 4, redone: 2, ended: 5, alone: 2 } },
  days: Array.from({ length: 30 }, (_, i) => ({ day: "2026-11-" + String(i + 1).padStart(2, "0"), runs: i === 29 ? 3 : i % 7 === 0 ? 1 : 0, turns: i === 28 ? 2 : 0 })) };
const BLOCKED = { open: true, draft: false, mergeable: "CONFLICTING", state: "DIRTY", review: "CHANGES_REQUESTED", conflicts: true, ready: false,
  failing: [{ name: "test", link: "https://ci.test/1", required: true }], pending: ["lint"], required: ["test"],
  blockers: [{ id: "conflict:abc", text: "It has merge conflicts with main." }, { id: "ci:abc:test", text: "The check \"test\" failed." }],
  brief: "Pull request #12 \"Add export\". Fix what is listed below.\n- It has merge conflicts with main." };
const STACK = [{ number: 11, title: "Base work", head: "base", base: "main", draft: false, current: false },
  { number: 12, title: "Add export", head: "export", base: "base", draft: false, current: true }, { number: 14, title: "On top", head: "top", base: "export", draft: false, current: false }];
const THREADS = { viewer: "me", reactions: { IC_1: [{ content: "HEART", count: 1, me: true }] }, threads: [{ id: "PRRT_1", resolved: false, outdated: false, path: "app.py", line: 2,
  comments: [{ id: "PRRC_1", author: "dee", body: "Why 2?", time: "2026-12-10T11:00:00Z", mine: false, reactions: [] }] }] };
const REVIEW_CFG = { prs: PRS, pr: { ...PR, requested: ["ann"], assignees: [], labels: ["bug"] }, prChecks: PR_CHECKS, diff: DIFF, stats: STATS,
  mergeStatus: BLOCKED, stack: STACK, threads: THREADS };
// conversation comments with ids: one of the user's own, one by someone else
const PR_TALK = { ...REVIEW_CFG.pr, thread: [...PR.thread, { author: "me", body: "my note", time: "2026-12-10T13:00:00Z", kind: "comment", id: "IC_1", mine: true, reactions: [{ content: "HEART", count: 1 }] },
  { author: "dan", body: "their note", time: "2026-12-10T14:00:00Z", kind: "comment", id: "IC_2", mine: false, reactions: [] }] };
// whether the preview server was asked for `p` (a frame of /__seen posts what it saw)
const asked = (p) => `await new Promise((res) => { const f = document.createElement("iframe"); const m = (e) => { if (!e.data || !e.data.seen) return;
  removeEventListener("message", m); f.remove(); res(e.data.seen.includes(${JSON.stringify(p)})); }; addEventListener("message", m); f.src = __cfg.previewBase + "/__seen"; document.body.append(f); })`;
const toast = (text) => `[...document.querySelectorAll("[data-sonner-toast]")].some((t) => t.textContent.includes(${JSON.stringify(text)}))`;
const toReviews = `practorum.setRepo("/demo"); __q('.mtab[data-mode="reviews"]').click(); await __until(() => __q(".pr-row"));`;
const openPr = `${toReviews} __q('.pr-row[data-number="12"]').click(); await __until(() => __q("#pr-detail"));`;
const prTab = (t) => `__q('[data-tab="pr-${t}"]').click(); await __sleep(150);`;
const lineNote = (i, text) => `await __until(() => __q("#diff-view .comment-line")); document.querySelectorAll("#diff-view .comment-line")[${i}].click(); await __sleep(80);
    __set(__q("#diff-view textarea"), "${text}"); await __sleep(30); __q(".save-comment").click(); await __sleep(60); __q("#send-review").click(); await __sleep(150);`;
const shiftKey = (key) => `document.body.dispatchEvent(new KeyboardEvent("keydown", { key: "${key}", shiftKey: true, metaKey: true, bubbles: true, cancelable: true }));`;
const panelIs = (id) => `__until(() => __q("#side-panel") && !__q("#side-panel").hidden && __q("#side-panel").dataset.panel === "${id}")`;
const PNG1 = "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==";
const card = (o) => "```practorum-card\n" + (typeof o === "string" ? o : JSON.stringify(o)) + "\n```";
// background mode: the core's answers for chat c1 come from window.__desk (rows: desk_status, pic: desk_picture, known:
// desk_confirmed); __ask puts a question there, __tell says it changed, as the core does in every window
const DESK_Q = { app: { text: "Let the agent look at and work in “Notes”?", why: "Pictures of its windows go to the AI provider of this chat.", answers: ["allow_app", "deny"], mouse: false },
  once: { text: "Let the agent press “Send” in “Notes”?", why: "It asks because this may send something.", answers: ["allow_once", "deny"], mouse: false },
  unsure: { text: "Let the agent click at (120, 80) in “Notes”? There: “Share”, “More”.", why: "It asks because this control has no name.", answers: ["allow_once", "allow_unnamed", "deny"], mouse: false },
  mouse: { text: "Let the agent use your mouse and bring “Notes” to the front? It starts when you have not used mouse and keyboard for 3 seconds, and stops when you move the mouse.",
    why: "The agent says: “This app ignores clicks in the background.”", answers: ["allow_once", "deny"], mouse: true } };
const desk = `
  const DESK_Q = ${JSON.stringify(DESK_Q)}, deskOrig = __TAURI__.core.invoke;
  window.__comp = { c1: { on: true, apps: ["Notes", "Safari"] } };
  window.__desk = { rows: [], pic: null, n: 0, known: null, slow: 0, picSlow: 0, fail: {} };
  const deskKnown = (id) => __desk.known || { on: !!__comp[id]?.on, apps: __comp[id]?.apps || [], open: [], more: 0 };
  __TAURI__.core.invoke = async (cmd, args) => {
    if (cmd.startsWith("desk_") || cmd === "set_chat_computer" || cmd === "stop_computer") __calls.push({ cmd, args });
    if (cmd === "read_chat") { const r = await deskOrig(cmd, args); if (__comp[args.id]) r.meta.computer = { ...__comp[args.id] }; return r; }
    if (__desk.fail[cmd]) throw "no answer from the core";
    if (cmd === "desk_status") return __desk.rows.map((r) => ({ ...structuredClone(r), picture: r.chat === "c1" && __desk.pic ? [__desk.n, __desk.pic.arrow] : null }));
    if (cmd === "desk_picture") { const p = args.chat === "c1" ? __desk.pic : null; await __sleep(__desk.picSlow); return p; }
    if (cmd === "desk_confirmed") return { more: 0, ...deskKnown(args.chat) };
    if (cmd === "desk_answer") { await __sleep(__desk.slow); const r = __desk.rows.find((r) => r.question && r.question.id === args.id);
      if (!r) throw "this question is not open any more"; r.question = null; r.waiting = false; __tell(); return null; }
    if (cmd === "set_chat_computer") { __comp[args.id] = { on: args.on, apps: args.apps }; __desk.known = null; __tell(); return __comp[args.id]; }
    if (cmd === "stop_computer") { __desk.rows = []; __desk.known = null; for (const k in __comp) __comp[k].on = false; __tell(); return 1; }
    return deskOrig(cmd, args);
  };
  const __tell = () => __on["desk-changed"] && __on["desk-changed"]({ payload: null });
  const row = (extra) => ({ chat: "c1", app: "Notes", mode: "background", waiting: false, question: null, ...extra });
  const rows = (...l) => { __desk.rows = l; __tell(); };
  const ask = (id, q, extra) => rows(row({ waiting: true, question: { id, ...(typeof q === "string" ? DESK_Q[q] : q) }, ...extra }));
  const picture = (w, h, arrow) => { const c = document.createElement("canvas"); c.width = w; c.height = h; const g = c.getContext("2d");
    g.fillStyle = "#fff"; g.fillRect(0, 0, w, h); g.fillStyle = "#ddd"; g.fillRect(0, 0, w, 40); g.fillStyle = "#333"; g.font = "20px sans-serif"; g.fillText("Shopping list", 30, 90);
    __desk.n++; __desk.pic = { jpeg_base64: c.toDataURL("image/jpeg").split(",")[1], arrow: arrow || null, app: "Notes" }; };
  const file = (c) => { __comp.c1 = c; __on["chat-changed"]({ payload: "c1" }); };   // the chat's file changed
  const sets = () => __calls.filter((x) => x.cmd === "set_chat_computer").map((x) => x.args);
  const card = () => __q(".desk-card"), btn = (a) => __q('.desk-card [data-answer="' + a + '"]');
  const labels = () => [...document.querySelectorAll(".desk-card [data-answer]")].map((b) => b.textContent).join("|");
  const ready = (a = "deny") => __until(() => btn(a) && !btn(a).disabled);
  const allowed = () => __until(() => card() && [...document.querySelectorAll(".desk-card [data-answer]")].every((b) => !b.disabled), 5000);
  const answers = () => __calls.filter((x) => x.cmd === "desk_answer").map((x) => x.args.id + ":" + x.args.answer).join();
  ${toChat}
`;
const CARDS = [{ event: "agent_message", text: ["Here is what I found.",
  card({ type: "table", title: "Users", columns: ["name", "age"], rows: [["Ann", 31], ["Bob", 42]] }),
  card({ type: "json", data: [{ id: 1, ok: true }, { id: 2, ok: false }] }),
  card({ type: "chart", title: "Builds", series: [{ label: "Mon", value: 3 }, { label: "Tue", value: 5 }, { label: "Wed", value: 2 }] }),
  card({ type: "chart", kind: "line", series: [1, 4, 2, 8] }),
  card({ type: "image", src: PNG1, alt: "A dot" }),
  card({ type: "email", to: ["ann@example.test"], subject: "Release", body: "Hi Ann,\n<img src=x onerror=alert(1)>" }),
  card({ type: "setting", key: "theme", value: "light", reason: "Easier to read in daylight" }),
  card({ type: "setting", key: "sandbox", value: false }),
  card({ type: "image", src: "https://evil.test/x.png" }),
  card("{not json"),
  card({ type: "html", title: "Report", html: "<h1>Hi</h1><script>parent.__ran = 1</script>" })].join("\n\n") }];
const SPEC = [{ event: "agent_message", text: "plan" }, { event: "spec_ready" }, { event: "turn_done" }];
const SPEC_MD = [{ event: "agent_message", text: "# Plan\n\n1. Add a **theme** setting\n2. Test it" }, { event: "spec_ready", text: "# Plan" }, { event: "turn_done" }];
const option = (t) => `await __until(() => [...document.querySelectorAll('[role="option"]')].some((o) => o.textContent.startsWith("${t}")));
    [...document.querySelectorAll('[role="option"]')].find((o) => o.textContent.startsWith("${t}")).click(); await __sleep(200);`;
const USED = [{ event: "agent_message", text: "hello" }, { event: "usage", input_tokens: 10, cached_tokens: 5, output_tokens: 3, cost_usd: 0.25,
  context_tokens: 82000, context_window: 1000000 }, { event: "turn_done", at: "u1" }];

const PROJECTS = [{ name: "api", repo: "/api", defaults: {} },
  { name: "web", repo: "/web", defaults: { engine: "codex", effort: "high", approvePlan: false } }];
const INBOX = [
  { id: "plan:/demo/.practorum/run-a", kind: "plan", project: "demo", title: "run-a", time: 1, seen: false, space: "/demo/.practorum/run-a" },
  { id: "paused:/demo/.practorum/run-p", kind: "paused", project: "demo", title: "run-p", time: 1, seen: false, space: "/demo/.practorum/run-p" },
  { id: "failed:/demo/.practorum/run-f", kind: "failed", project: "demo", title: "run-f", time: 1, seen: true, space: "/demo/.practorum/run-f" },
  { id: "question:/demo/.practorum/run-q:q-1", kind: "question", project: "demo", title: "run-q", time: 1, seen: false, space: "/demo/.practorum/run-q",
    question: { id: "q-1", text: "Which db?", options: ["sqlite", "pg"], permission: false } },
  { id: "question:c1:q-2", kind: "question", project: "", title: "chat one", time: 1, seen: false, chat: "c1",
    question: { id: "q-2", text: "Go on?", options: [], permission: true } }];
const item = (id) => `__q('.inbox-item[data-id="${id}"]')`;
const pickProject = (name) => `__q("#repo").click(); await __until(() => __q('.project[data-name="${name}"]'));
    __q('.project[data-name="${name}"]').click(); await __sleep(200);`;

// the chat workspace: spec pane, trust question, file editor and Markdown preview, terminal tabs, tiles; then a permission card
const axeWorkspace = axeScan + `
  ${toChat} __q("#spec-review").click(); await __until(() => __q("#spec-body strong")); await scan("spec pane"); await esc();
  __q("#panel-files").click(); await __until(() => __q('#files-list [data-path="README.md"]')); __q('#files-list [data-path="README.md"]').click();
  await __until(() => __q("#preview-md strong")); await scan("markdown preview"); __q("#files-edit").click(); await __until(() => __q("#files-editor")); await scan("file editor");
  __q("#files-cancel").click(); __key(document.body, "j", true); await __until(() => __q("#term-new")); __q("#term-new").click(); await __until(() => document.querySelectorAll("#side-panel .term-tab").length === 2); await scan("terminal tabs");
  __key(document.body, "j", true); document.querySelectorAll("#chatlist .run")[1].dispatchEvent(new MouseEvent("click", { bubbles: true, metaKey: true })); await __until(() => __q("#chat-tiles .tile-move")); await scan("tiles");
  __q('.mtab[data-mode="settings"]').click(); await __until(() => __q('[data-tab="permissions"]')); __q('[data-tab="permissions"]').click(); await __until(() => __q(".rule-row")); await scan("permissions settings");
  ` + axeResult;
const axePermission = axeScan + `
  ${toChat} await __until(() => __q(".question-card .q-always")); __q(".question-card .q-always").click(); await __until(() => __q(".question-card .q-pattern")); await scan("permission card");
  ` + axeResult;
// a turn that hit the usage limit (reset in an hour) and one where the CLI was signed out
const LIMIT_RESET = Math.floor(Date.now() / 1000) + 3600;
const LIMIT_TAIL = [{ event: "turn_start" }, { event: "user", text: "build it" }, { event: "notice", kind: "limit", reset: LIMIT_RESET, text: "Usage limit reached" },
  { event: "error", text: "limit" }, { event: "turn_done" }];
const AUTH_TAIL = [{ event: "turn_start" }, { event: "user", text: "build it" }, { event: "notice", kind: "auth", engine: "claude-code", text: "Signed out" },
  { event: "error", text: "Not logged in" }, { event: "turn_done" }];
// one finished turn that wrote a file, then a running one: a todo step, grouped reads, a search row, links and a running call
const TURN_B = [{ event: "user", text: "write it" }, { event: "tool_call", id: "w1", name: "Write", diff: { path: "/demo/docs/r.md", old: "", new: "x" }, ok: true },
  { event: "agent_message", text: "Done." }, { event: "turn_done" },
  { event: "user", text: "now check" },
  { event: "tool_call", id: "t1", name: "TodoWrite", todos: [{ text: "Look around", status: "in_progress" }], ok: true },
  { event: "tool_call", id: "r1", name: "Read", detail: "a.ts", ok: true }, { event: "tool_call", id: "r2", name: "Read", detail: "b.ts", ok: true },
  { event: "tool_call", id: "g1", name: "Bash", detail: "rg foo src", searches: [{ cmd: "rg", pattern: "foo", path: "src" }], ok: false, output: "" },
  { event: "agent_message", text: "See `src/a.ts` and http://localhost:5173/ for it." },
  { event: "tool_call", id: "b1", name: "Bash", detail: "npm test", status: "running" }];
const QUOTE_TAIL = [{ event: "agent_message", text: "use port 8080 here" }, { event: "agent_message", text: "second reply" }, { event: "turn_done" }];
// select the first occurrence of a text inside the first element that matches a selector
const selectIn = (sel, text) => `{ const el = [...document.querySelectorAll(${JSON.stringify(sel)})].find((e) => e.textContent.includes(${JSON.stringify(text)}));
  const w = document.createTreeWalker(el, NodeFilter.SHOW_TEXT); let n = w.nextNode(); while (n && !n.textContent.includes(${JSON.stringify(text)})) n = w.nextNode();
  const i = n.textContent.indexOf(${JSON.stringify(text)}), r = document.createRange(); r.setStart(n, i); r.setEnd(n, i + ${JSON.stringify(text)}.length);
  const s = document.getSelection(); s.removeAllRanges(); s.addRange(r); }`;
const LATE_TAIL = [{ event: "question", id: "q-late1", text: "Which port?", options: ["8080", "3000"] }, { event: "answer", id: "q-late1", text: "", timeout: true }, { event: "turn_done" }];
const PERM_Q = [{ event: "question", kind: "permission", id: "q-a1", tool: "Bash", text: "Allow Bash?", input: { command: "rm -r build" }, risk: "deletes", pattern: "rm -r build", subject: "rm -r build" },
  { event: "question", kind: "permission", id: "q-a2", tool: "Edit", text: "Allow Edit?", input: { file_path: "/demo/a.ts" }, risk: "writes files", pattern: "/demo/a.ts", subject: "/demo/a.ts" },
  { event: "question", kind: "permission", id: "q-a3", tool: "WebFetch", text: "Allow?", input: { url: "https://x.test" }, risk: "network", pattern: "https://x.test", subject: "https://x.test" }];
// tracks: one with a run whose plan waits and an idle chat; tasks, a decision, tool calls (one refused)
const WS_CFG = { projects: [{ name: "demo", repo: "/demo", defaults: {} }], chatCwd: "/demo",
  tracks: [{ id: "w1", name: "Ship export", goal: "Ship the export feature", repo: "/demo", engine: "claude-code", chat: "c1", approve_plan: true,
    max_parallel: 2, max_per_day: 6, created: 1, working: 1, started: 2 }],
  wsWork: [{ at: 1797000000, kind: "run", id: "/demo/.practorum/run-a", title: "Add export", status: "awaiting", pr: "https://github.com/o/demo/pull/5" },
           { at: 1797000100, kind: "chat", id: "c2", title: "Why is CI red?", status: "idle" }],
  wsTasks: [{ id: "t1", title: "Review the export plan", state: "waiting" }, { id: "t2", title: "Write docs", state: "todo", detail: "after the merge" }],
  wsLogbook: [{ at: 1797000000, text: "Use the v2 API" }],
  wsActions: [{ at: 1797000000, tool: "start_run", args: { brief: "Add export" }, ok: true, result: "Started run" },
              { at: 1797000200, tool: "start_run", args: { brief: "More" }, ok: false, result: "The daily limit of this track is reached" }] };
// a chat's tool records: files written, edited twice, one edit that failed, codex changes, and a file outside the folder
const ARTIFACT_RECS = [
  { event: "tool_call", id: "a1", name: "Write", diff: { path: "/demo/README.md", old: "", new: "# Read me" } }, { event: "tool_result", id: "a1", ok: true },
  { event: "tool_call", id: "a2", name: "Edit", diff: { path: "/demo/src/app.tsx", old: "a", new: "b" } }, { event: "tool_result", id: "a2", ok: true },
  { event: "tool_call", id: "a3", name: "Edit", diff: { path: "/demo/src/bad.ts", old: "a", new: "b" } }, { event: "tool_result", id: "a3", ok: false, output: "no match" },
  { event: "tool_call", id: "a4", name: "Edit", diff: { path: "/demo/src/app.tsx", old: "b", new: "c" } }, { event: "tool_result", id: "a4", ok: true },
  { event: "tool_call", id: "a5", name: "Edit", status: "done", ok: true, detail: "delete old.txt, add notes.md" },
  { event: "tool_call", id: "a6", name: "Edit", diff: { path: "/etc/hosts", old: "", new: "x" } }, { event: "tool_result", id: "a6", ok: true },
  { event: "turn_done" }];
// the records the engine writes from a real claude stream with two subagents (one done, one still working)
const SUBAGENT_RECS = [
  { event: "tool_call", id: "toolu_A", name: "Agent", status: "running", detail: "Run echo pong", agent_type: "general-purpose" },
  { event: "subagent", id: "toolu_A", status: "running", type: "general-purpose", text: "Run echo pong", prompt: "Run echo pong and report it." },
  { event: "tool_call", id: "toolu_B", name: "Bash", status: "running", detail: "echo pong", parent: "toolu_A" },
  { event: "tool_result", id: "toolu_B", ok: true, output: "pong", parent: "toolu_A" },
  { event: "subagent", id: "toolu_A", status: "completed", summary: "pong", tools: 1 },
  { event: "tool_result", id: "toolu_A", ok: true, output: "pong" },
  { event: "tool_call", id: "toolu_C", name: "Agent", status: "running", detail: "Read the docs", agent_type: "Explore" },
  { event: "subagent", id: "toolu_C", status: "running", activity: "Running Read the docs", task: "t2" }];
// wave 7 fixtures
const CATALOG = { marketplaces: [{ name: "mk", source: "github", where: "o/mk" }],
  installed: [{ id: "kit@mk", version: "1.0.0", scope: "user", enabled: true, project: "" }],
  available: [{ id: "kit@mk", name: "kit", marketplace: "mk", version: "", description: "A kit", installs: 12 },
              { id: "pics@mk", name: "pics", marketplace: "mk", version: "", description: "Pictures for docs", installs: 7 }] };
const SECRETS = [{ id: "connector:github:GITHUB_TOKEN", name: "GITHUB_TOKEN", kind: "connector", used: "Connector github (variable)", replace: true },
  { id: "signin:linear", name: "Sign-in", kind: "sign-in", used: "Connector linear", replace: false },
  { id: "provider:router", name: "API key", kind: "model source", used: "Model source Router", replace: true },
  { id: "intake:slack/token", name: "token", kind: "issue link", used: "Issue links (Slack)", replace: true }];
const TREES = { keep: 20, worktrees: [
    { path: "/demo/.practorum/pr-12", branch: "", kind: "pr", size: 5 * 1024 * 1024, dirty: [], inUse: false, modified: 1797000000, missing: false },
    { path: "/demo/.practorum/chat-x", branch: "practorum/chat-x", kind: "chat", size: 2048 * 1024, dirty: ["a.txt"], inUse: false, modified: 1797000000, missing: false }],
  branches: [{ name: "practorum-work/run-1/f2-a1", merged: false }] };
const DIAG = { versions: { app: "0.1.0", system: "macOS 26.2", python: "Python 3.12.1", claude: "2.1.345 (Claude Code)", codex: null, gh: "gh version 2.79.0", git: "git version 2.44.0" },
  paths: { state: "~/.practorum", chats: "~/.practorum/chats", engine: "~/Projects/practorum" },
  runtime: { python: "3.12.1", ok: true, message: "", claude: true, codex: false, git: true, gh: true },
  logs: [{ name: "chat-c1.log", path: "~/.practorum/chats/c1/engine.log" }], errors: [{ source: "chat-c1.log", line: "Error: bad key [redacted]" }] };
const SETUP = { gh: { installed: true, signedIn: true }, claude: { installed: true, signedIn: false }, codex: { installed: false, signedIn: false } };
// a year: active the last 3 days, a gap, then 8 days in a row; one busy day
const STATS_YEAR = { ...STATS, runs: 12, chats: 2, tokens: 1500000, days: Array.from({ length: 365 }, (_, i) => {
  const d = new Date(Date.UTC(2025, 11, 13) + i * 86400000).toISOString().slice(0, 10);
  const on = i >= 362 || (i >= 350 && i < 358), busy = i === 351;
  return { day: d, runs: busy ? 9 : on ? 1 : 0, turns: on ? 1 : 0 };
}) };
const DIFF_WS = "diff --git a/style.css b/style.css\nindex 3..4 100644\n--- a/style.css\n+++ b/style.css\n@@ -1,2 +1,2 @@\n a {\n-  color: red;\n+    color:  red;\n";
const axeWave7 = axeScan + `
  __q('.mtab[data-mode="runs"]').click(); await __until(() => __q("#setup-next")); await scan("the next setup step"); __q("#setup-next").click();
  await __until(() => __q("#setup-checklist .setup-item")); await scan("the setup list on the Inbox");
  __q("#help-menu").click(); await __until(() => __q("#help-lessons")); await scan("help menu"); __q("#help-lessons").click(); await __until(() => __q("#academy .track")); await scan("lessons: tracks");
  __q('#academy [data-track="getting-started"]').click(); await __until(() => __q("#academy .lesson")); await scan("lessons: a track");
  __q('#academy [data-lesson="getting-started/03-the-inbox"]').click(); await __until(() => __q("#lesson-step")); await scan("lessons: a lesson with a step");
  __q("#academy-back").click(); await __until(() => __q("#track-quiz")); __q("#track-quiz").click(); await __until(() => __q("#academy-quiz .quiz-q"));
  __q('[data-q="getting-started/q1"] input[value="1"]').click(); __q('[data-q="getting-started/q2"] input[value="1"]').click(); await __sleep(50); await scan("lessons: quiz feedback"); await esc();
  __q('.mtab[data-mode="runs"]').click(); practorum.setRepo("/demo"); await __until(() => __q("#bulk-toggle")); __q("#bulk-toggle").click(); await __until(() => __q(".row-pick")); __q(".row-pick").click(); await scan("bulk bar");
  __q("#list-bulk .bulk-delete").click(); await __until(() => __q("#list-bulk-confirm")); await scan("bulk delete confirm"); await esc();
  __q('.mtab[data-mode="stats"]').click(); await __until(() => __q("#stats-heatmap")); await scan("stats heatmap and badges");
  __q('.mtab[data-mode="chat"]').click(); await __sleep(200); __q("#new-chat").click(); await __until(() => __q("#new-chat-hero")); await scan("new chat screen");
  __q('.mtab[data-mode="settings"]').click(); await __sleep(100);
  for (const t of [...document.querySelectorAll("[data-tab]")].filter((b) => b.offsetParent).map((b) => b.dataset.tab)) { __q('[data-tab="' + t + '"]').click(); await scan("settings " + t); }
  __q('[data-tab="plugins"]').click(); await __until(() => __q("#plugin-installed")); __q('#plugin-view [data-value="available"]').click(); await __until(() => __q(".plugin-install"));
  __q(".plugin-install").click(); await __until(() => __q("#plugin-confirm")); await scan("plugin install confirm"); await esc();
  __q('[data-tab="secrets"]').click(); await __until(() => __q(".secret-replace")); __q(".secret-replace").click(); await __until(() => __q("#secret-value")); await scan("secret replace");
  __q('[data-tab="worktrees"]').click(); await __until(() => __q(".wt-pick")); __q(".wt-pick").click(); __q("#wt-clean").click(); await __until(() => __q("#wt-confirm")); await scan("cleanup confirm"); await esc();
  __q('[data-tab="diagnostics"]').click(); await __until(() => __q("#diag-errors")); await scan("diagnostics with errors");
  ` + axeResult;

const CHECKS = [
  { name: "run limits from Advanced reach start_run and the project's defaults; the app lets the planner ask", cfg: { projects: PROJECTS, settings: { project: "api", readiness: "warn", maxAttempts: "5", readinessTests: true } }, body: `
    await __until(() => __calls.some((x) => x.cmd === "list_runs"));
    __q("#new").click(); await __until(() => __q("#run-advanced")); __q("#run-advanced").click(); await __until(() => __q("#limit-maxParallel"));
    const shown = __q("#limit-maxAttempts").value;
    __set(__q("#limit-maxParallel"), "2"); __set(__q("#limit-budgetMinutes"), "45"); __set(__q("#limit-budgetUsd"), "1.5"); await __sleep(20);
    __q("#save-defaults").click(); await __until(() => __count("save_project") > 0);
    const d = __calls.find((x) => x.cmd === "save_project").args.project.defaults;
    __set(__q("#brief"), "x"); await __sleep(20); __q("#start").click(); await __until(() => __count("start_run") > 0);
    const o = __calls.find((x) => x.cmd === "start_run").args.options;
    return { ok: shown === "5" && o.maxParallel === 2 && o.maxAttempts === 5 && o.budgetSeconds === 2700 && o.budgetSteps === undefined
               && o.questions === true && o.readiness === "warn" && o.budgetUsd === 1.5 && o.allowNoE2e === false
               && o.readinessBlockTests === true && o.allowNotes === false
               && d.maxParallel === 2 && d.budgetMinutes === 45 && d.maxAttempts === 5 && d.budgetUsd === 1.5 && d.budgetSteps === null,
             detail: JSON.stringify({ shown, o, d }) };` },
  { name: "a track's run in a project whose defaults were saved as strings sends numbers, and so does the dialog", cfg: {
      projects: [{ name: "demo", repo: "/demo", defaults: { maxParallel: "2", budgetMinutes: "5", idleMinutes: "", budgetUsd: "2.5", maxAttempts: "x" } }],
      settings: { project: "demo", idleMinutes: 7 },
      wsRequests: [{ ws: "w1", id: "r-000000000021", tool: "start_run", text: "Add it", title: "Add it", repo: "/demo", name: "W", approvePlan: true }] }, body: `
    await __until(() => __count("start_run") === 1, 5000);
    const w = __calls.find((x) => x.cmd === "start_run").args.options;
    __q("#new").click(); await __until(() => __q("#brief")); __set(__q("#brief"), "x"); await __sleep(20); __q("#start").click();
    await __until(() => __count("start_run") === 2);
    const o = __calls.filter((x) => x.cmd === "start_run")[1].args.options;
    const nums = (x) => ["maxParallel", "maxAttempts", "budgetSteps", "budgetSeconds", "budgetUsd", "idleMinutes"].every((k) => x[k] === undefined || typeof x[k] === "number");
    return { ok: nums(w) && nums(o) && w.maxParallel === 2 && w.budgetSeconds === 300 && w.budgetUsd === 2.5 && w.idleMinutes === undefined && w.maxAttempts === undefined
               && o.maxParallel === 2 && o.budgetSeconds === 300 && o.budgetUsd === 2.5 && o.idleMinutes === undefined,
             detail: JSON.stringify({ w, o }) };` },
  { name: "Settings → General → Run limits keeps the dialog's starting limits as numbers", cfg: {}, body: `
    __q('.mtab[data-mode="settings"]').click(); await __until(() => __q("#set-maxParallel"));
    const p = __q("#set-maxParallel"), m = __q("#set-budgetMinutes");
    __set(p, "3"); p.dispatchEvent(new FocusEvent("focusout", { bubbles: true })); __set(m, "45"); m.dispatchEvent(new FocusEvent("focusout", { bubbles: true }));
    const saved = await __until(() => { const s = JSON.parse(localStorage.getItem("practorum.settings") || "{}"); return s.maxParallel === 3 && s.budgetMinutes === 45; });
    __set(p, "99"); p.dispatchEvent(new FocusEvent("focusout", { bubbles: true }));
    const refused = await __until(() => JSON.parse(localStorage.getItem("practorum.settings")).maxParallel === undefined);
    return { ok: saved && refused && !!__q("#set-maxAttempts") && !!__q("#set-budgetSteps"), detail: localStorage.getItem("practorum.settings") };` },
  { name: "a run and a chat worktree pick a worktree profile; none picked sends none", cfg: { chatCwd: "/demo",
      profiles: { profiles: [{ name: "Default", copy: [], setup: "" }, { name: "Web", copy: [], setup: "npm ci" }], default: "Default", keep: 20 } }, body: PICK + `
    practorum.setRepo("/demo"); __q("#new").click(); await __until(() => __q("#run-advanced")); __q("#run-advanced").click(); await __until(() => __q("#run-profile"));
    await pick("#run-profile", "Web"); const kept = !!__q("#brief");
    __set(__q("#brief"), "x"); await __sleep(20); __q("#start").click(); await __until(() => __count("start_run") === 1);
    const web = __calls.find((x) => x.cmd === "start_run").args.options.worktreeProfile;
    await __until(() => !__q("#modal")); __q("#new").click(); await __until(() => __q("#brief")); __set(__q("#brief"), "y"); await __sleep(20); __q("#start").click(); await __until(() => __count("start_run") === 2);
    const none = !("worktreeProfile" in __calls.filter((x) => x.cmd === "start_run")[1].args.options);   // each open starts from the default
    await __until(() => !__q("#modal")); ${toChat} __key(document.body, "n", true); await __until(() => __q("#chat") && __q("#chat").dataset.chat === "c3" && __q("#chat-workspace"));
    await pick("#chat-workspace", "Work in an own worktree · Web"); await __until(() => __count("chat_workspace") === 1);
    const ws = __calls.find((x) => x.cmd === "chat_workspace").args;
    return { ok: kept && none && web === "Web" && ws.mode === "worktree" && ws.profile === "Web", detail: JSON.stringify({ kept, none, web, ws }) };` },
  { name: "a waiting plan shows the planner's questions with your answers and its assumptions", cfg: { ...PLAN,
      runExtra: { clarifications: [{ question: "Which database?", answer: "sqlite" }], assumptions: ["English text only", "No login"] } }, body: `
    ${runA} await __until(() => __q("#plan-assumptions"));
    const asked = __q("#plan-answers").textContent, assumed = [...document.querySelectorAll(".assumption")].map((l) => l.textContent.replace("•", "").trim());
    return { ok: asked.includes("Which database?") && asked.includes("sqlite") && JSON.stringify(assumed) === '["English text only","No login"]',
             detail: JSON.stringify({ asked, assumed }) };` },
  { name: "the planner's question shows while it plans and the answer goes to the run", cfg: { runStatus: "running", features: [],
      logTail: [{ ts: "2026-01-01T00:00:01Z", event: "question", id: "q-7", role: "planner", text: "Which database?", options: ["sqlite", "pg"] }] }, body: `
    ${runA} await __until(() => document.body.textContent.includes("Which database?"));
    const b = [...document.querySelectorAll("button")].find((x) => x.textContent.trim() === "sqlite"); b && b.click();
    await __until(() => __count("answer_question") > 0);
    const a = (__calls.find((x) => x.cmd === "answer_question") || {}).args || {};
    return { ok: !!b && a.id === "q-7" && a.text === "sqlite" && a.space === "/demo/.practorum/run-a", detail: JSON.stringify(a) };` },
  { name: "the contract shows which assertions a passing check proves; an old plan's expected lines count too", cfg: { runStatus: "running",
      runExtra: { assertions: [{ id: "A1", text: "saves the item" }, { id: "A2", text: "refuses an empty title" }, { id: "A3", text: "lists items" }] },
      features: [{ id: "f1", description: "d", status: "validated", checks: [{ id: "c1", kind: "tests_pass", status: "pass", params: { command: "npm test" }, assertions: ["A1"] }] },
                 { id: "f2", description: "e", status: "building", checks: [{ id: "c2", kind: "tests_pass", params: { command: "npm test" }, assertions: ["A2"] }] }] }, body: `
    ${runA} await __until(() => __q("#coverage"));
    const cov = __q("#coverage").textContent, rows = [...document.querySelectorAll(".assertion")].map((r) => r.dataset.proven + ":" + r.textContent);
    __cfg.runExtra = {}; __cfg.features = [{ id: "f9", status: "validated", expected: ["x shows", "y shows"], checks: [{ id: "k", kind: "file_equals", status: "pass", proves: [2] }] }];
    practorum.selectRun("/demo/.practorum/run-old"); await __until(() => __q("#coverage") && __q("#coverage").textContent.includes("/ 2"));
    const old = __q("#coverage").textContent, oldRows = [...document.querySelectorAll(".assertion")].map((r) => r.dataset.proven);
    return { ok: cov.includes("1 / 3") && rows[0].startsWith("true:A1") && rows[0].includes("by c1") && rows[1].startsWith("false:A2")
               && rows[2].includes("no check proves it") && old.includes("1 / 2") && JSON.stringify(oldRows) === '["false","true"]',
             detail: JSON.stringify({ cov, rows, old, oldRows }) };` },
  { name: "a run waiting for its notes: Acknowledge per left-undone note, none for issues; the last one resumes the run", cfg: { runStatus: "acknowledge",
      logTail: [{ event: "notes_pending", notes: [{ feature: "f1", kind: "left_undone", text: "dark mode", key: "f1.0", acked: false },
                { feature: "f1", kind: "left_undone", text: "edge case", key: "f1.1", acked: false }, { feature: "f2", kind: "issues_found", text: "flaky test" }] }] }, body: `
    ${runA} await __until(() => __q("#run-notes .ack-note"));
    const badge = __q("#run-badge").textContent, buttons = document.querySelectorAll("#run-notes .ack-note").length,
          issueButtons = document.querySelectorAll("#run-notes .issues_found .ack-note").length;
    __q('#run-notes [data-key="f1.0"] .ack-note').click(); await __until(() => __q('#run-notes [data-key="f1.0"]').dataset.acked === "true");
    const first = (__calls.find((x) => x.cmd === "ack_note") || {}).args || {}, stillAsking = __q("#run-badge").textContent;
    __q('#run-notes [data-key="f1.1"] .ack-note').click(); await __until(() => __q("#run-badge").textContent === "running", 4000);
    return { ok: badge === "notes to acknowledge" && buttons === 2 && issueButtons === 0 && first.key === "f1.0"
               && first.space === "/demo/.practorum/run-a" && stillAsking === "notes to acknowledge" && __q("#run-badge").textContent === "running",
             detail: JSON.stringify({ badge, buttons, issueButtons, first, stillAsking, now: __q("#run-badge").textContent }) };` },
  { name: "a finished run that did not wait for its notes shows the unacknowledged ones as warnings, without buttons", cfg: { runStatus: "done",
      logTail: [{ event: "run_done", notes: [{ feature: "f1", kind: "left_undone", text: "dark mode", key: "f1.0", acked: false },
                                             { feature: "f1", kind: "left_undone", text: "edge case", key: "f1.1", acked: true }] }] }, body: `
    ${runA} await __until(() => __q("#run-notes"));
    const rows = [...document.querySelectorAll("#run-notes .note")].map((r) => r.dataset.acked + ":" + !!r.querySelector('[aria-label="Not acknowledged"]'));
    return { ok: JSON.stringify(rows) === '["false:true","true:false"]' && !__q("#run-notes .ack-note"), detail: JSON.stringify(rows) };` },
  { name: "a readiness gate that blocked offers Build anyway, which resumes with the flag; a warning or another failure does not", cfg: { runStatus: "failed",
      logTail: [{ ...READY_REC, mode: "block" }, { event: "run_failed", reason: "not ready to build: clean checkout: uncommitted changes" }] }, body: `
    ${runA} await __until(() => __q("#proceed-anyway"));
    __q("#proceed-anyway").click(); await __until(() => __count("resume_run") > 0);
    const a = __calls.find((x) => x.cmd === "resume_run").args;
    __cfg.runStatus = "failed"; __cfg.logTail = [${JSON.stringify(READY_REC)}, { event: "run_failed", reason: "f1 failed after 3 attempts" }];
    practorum.selectRun("/demo/.practorum/run-old"); await __until(() => __q("#readiness") && __q("#run-title").textContent === "run-old");
    const warnOnly = !__q("#proceed-anyway");
    return { ok: a.proceed === true && a.space === "/demo/.practorum/run-a" && warnOnly, detail: JSON.stringify({ a, warnOnly }) };` },
  { name: "a failed readiness gate shows each check and why", cfg: { runStatus: "failed", logTail: [{ ...READY_REC, mode: "block" }] }, body: `
    ${runA} await __until(() => __q("#readiness"));
    const t = __q("#readiness").textContent, bad = [...document.querySelectorAll("#readiness .ready-check")].filter((r) => r.dataset.ok === "false").length;
    return { ok: t.includes("Not ready to build") && t.includes("uncommitted changes in a.txt") && bad === 1, detail: t };` },
  { name: "Skip in a running run's feature sheet names what waits on it and writes the skip", cfg: { runStatus: "running",
      features: [{ id: "f1", description: "a", status: "building", checks: [] }, { id: "f2", description: "b", status: "pending", deps: ["f1"], checks: [] },
                 { id: "f3", description: "c", status: "pending", deps: ["f2"], checks: [] }, { id: "f4", description: "d", status: "validated", checks: [] }] }, body: `
    ${runA} __q("#board .feat").click(); await __until(() => __q("#skip-feature"));
    __q("#skip-feature").click(); await __until(() => __q("#skip-confirm"));
    const msg = __q("#skip-confirm").textContent;
    __q("#skip-yes").click(); await __until(() => __q("#skip-asked"));
    const a = (__calls.find((x) => x.cmd === "skip_feature") || {}).args || {};
    __key(document.activeElement || document.body, "Escape"); await __until(() => !__q("#skip-asked"));
    document.querySelectorAll("#board .feat")[3].click(); await __until(() => __q('[role="dialog"]'));
    const merged = !__q("#skip-feature");
    return { ok: msg.includes("f2, f3") && a.space === "/demo/.practorum/run-a" && a.feature === "f1" && merged, detail: JSON.stringify({ msg, a, merged }) };` },
  { name: "issue link keys are saved one by one and a saved secret is never shown", cfg: {}, body: `
    __q('.mtab[data-mode="settings"]').click(); await __until(() => __q('[data-tab="connectors"]')); __q('[data-tab="connectors"]').click(); await __until(() => __q("#ik-linear-api_key"));
    const slack = __q("#ik-slack-token").placeholder, slackVal = __q("#ik-slack-token").value;
    __set(__q("#ik-linear-api_key"), "lin_secret"); await __sleep(20); __q('.ik-save[data-account="linear/api_key"]').click();
    await __until(() => __count("set_intake_key") > 0 && __q("#ik-linear-api_key").value === "");
    const c = __calls.find((x) => x.cmd === "set_intake_key").args;
    __set(__q("#ik-jira-site"), "http://acme"); await __sleep(20); __q('.ik-save[data-account="jira/site"]').click(); await __until(() => __count("set_intake_key") > 1);
    const kept = __q("#ik-jira-site").value;
    return { ok: slack === "Replace…" && slackVal === "" && c.account === "linear/api_key" && c.value === "lin_secret"
               && __q("#ik-linear-api_key").type === "password" && kept === "http://acme",
             detail: JSON.stringify({ slack, slackVal, c, kept }) };` },
  { name: "the readiness gate setting has Block, Warn and Off", cfg: {}, body: `
    __q('.mtab[data-mode="settings"]').click(); await __until(() => __q("#set-readiness"));
    const on = __q('#set-readiness [aria-pressed="true"]').dataset.value;
    __q('#set-readiness [data-value="warn"]').click(); await __until(() => (JSON.parse(localStorage.getItem("practorum.settings")) || {}).readiness === "warn");
    const saved = JSON.parse(localStorage.getItem("practorum.settings")).readiness;
    return { ok: on === "block" && saved === "warn", detail: JSON.stringify({ on, saved }) };` },
  { name: "the project menu opens its readiness report; Check now runs the checks and shows them", cfg: { projects: PROJECTS, settings: { project: "web" } }, body: `
    await __until(() => __calls.some((x) => x.cmd === "list_runs"));
    __q("#repo").click(); await __until(() => __q("#project-readiness")); __q("#project-readiness").click();
    await __until(() => __q("#ready-empty"));
    const first = __calls.find((x) => x.cmd === "project_readiness").args;
    __q("#ready-check").click(); await __until(() => __q("#ready-checks"));
    const again = __calls.filter((x) => x.cmd === "project_readiness").pop().args;
    const st = __q("#ready-status").textContent, from = __q("#ready-commands").textContent;
    return { ok: first.repo === "/web" && first.refresh === false && first.engine === "codex" && again.refresh === true
               && st.includes("1 of 3") && from.includes("run-a") && document.querySelectorAll("#ready-checks .ready-check").length === 3,
             detail: JSON.stringify({ first, again, st, from }) };` },
  { name: "side panels open and close with the header buttons and shortcuts, remembered per view", cfg: { chatCwd: "/demo" }, body: `
    ${runA} const closed0 = __q("#side-panel").hidden;
    __q("#panel-files").click(); const a = await ${panelIs("files")} && __q("#panel-files").getAttribute("aria-pressed") === "true";
    __key(document.body, "j", true); const b = await ${panelIs("terminal")};
    __key(document.body, "j", true); const c = await __until(() => __q("#side-panel").hidden);
    ${shiftKey("B")} const d = await ${panelIs("browser")};
    __q("#panel-dock").click(); await __sleep(50);
    const saved = JSON.parse(localStorage.getItem("practorum.panels") || "{}").runs || {};
    ${toChat} const chatClosed = __q("#side-panel").hidden && __q("#panel-files").getAttribute("aria-pressed") === "false";
    ${shiftKey("E")} const e = await ${panelIs("files")};
    __q('.mtab[data-mode="runs"]').click(); const back = await ${panelIs("browser")};
    __q("#panel-close").click(); const f = await __until(() => __q("#side-panel").hidden);
    return { ok: closed0 && a && b && c && d && saved.open === "browser" && saved.dock === "bottom" && chatClosed && e && back && f,
             detail: JSON.stringify({ closed0, a, b, c, d, saved, chatClosed, e, back, f }) };` },
  { name: "the terminal starts a shell in the repo, shows its output, sends typed input and offers a dev server URL", cfg: {}, body: `
    ${runA} __key(document.body, "j", true);
    await __until(() => __count("pty_open") === 1 && __on["pty-output"], 5000);
    const o = __calls.find((x) => x.cmd === "pty_open").args;
    __on["pty-output"]({ payload: { id: 7, data: "hello from the shell\\r\\n$ " } });
    __on["pty-output"]({ payload: { id: 8, data: "another terminal" } });
    // the screen's text from the terminal itself (its WebGL renderer draws no DOM text)
    const screen = () => { const b = __q("#terminal").term.buffer.active; return Array.from({ length: b.length }, (_, i) => b.getLine(i)?.translateToString(true) || "").join("\\n"); };
    const shown = await __until(() => screen().includes("hello from the shell"));
    const ta = __q("#terminal textarea"); ta.focus();
    ta.dispatchEvent(new InputEvent("input", { data: "ls", inputType: "insertText", bubbles: true }));
    await __until(() => __count("pty_write") > 0);
    const w = __calls.filter((x) => x.cmd === "pty_write");
    __on["pty-output"]({ payload: { id: 7, data: "  Local:   \\x1b[36mhttp://localhost:\\x1b[1m5173\\x1b[22m/\\x1b[39m\\r\\n" } });
    ${shiftKey("B")} await __until(() => __q("#browser-suggest"));
    const hint = __q("#browser-suggest") ? __q("#browser-suggest").textContent : "";
    return { ok: o.cwd === "/demo" && o.cols > 10 && o.rows > 2 && shown && !screen().includes("another terminal")
               && w.length > 0 && w.every((x) => x.args.id === 7) && w.map((x) => x.args.data).join("") === "ls" && hint.includes("http://localhost:5173/"),
             detail: JSON.stringify({ open: o, shown, writes: w.map((x) => x.args), hint }) };` },
  { name: "the files panel lists the repo as a tree, filters it and previews a file with line numbers", cfg: {}, body: `
    ${runA} __q("#panel-files").click(); await __until(() => document.querySelectorAll("#files-list .file-row").length > 0);
    const rows = () => [...document.querySelectorAll("#files-list .file-row")].map((b) => b.dataset.path);
    const top = rows().join();
    __q('#files-list [data-path="src"]').click(); await __until(() => __q('#files-list [data-path="src/app.tsx"]')); const expanded = rows().join();
    __set(__q("#files-filter"), "UTIL"); await __until(() => rows().join() === "src/lib/util.ts"); const hits = rows().join();
    __q('#files-list [data-path="src/lib/util.ts"]').click(); await __until(() => __q("#preview .preview-text"));
    const rf = __calls.find((x) => x.cmd === "read_file"), nums = __q("#preview .preview-lines").textContent;
    __q("#open-in-editor").click(); await __sleep(50);
    const of = __calls.find((x) => x.cmd === "open_file");
    return { ok: top === "src,README.md" && expanded === "src,src/lib,src/app.tsx,README.md" && hits === "src/lib/util.ts"
               && rf.args.root === "/demo" && rf.args.path === "src/lib/util.ts" && nums === "1\\n2" && __q("#preview .preview-text").textContent.startsWith("const a = 1")
               && !!of && of.args.root === "/demo" && of.args.path === "src/lib/util.ts",
             detail: JSON.stringify({ top, expanded, hits, nums, read: rf && rf.args, open: of && of.args }) };` },
  { name: "the browser panel loads only local dev servers; other addresses go to the system browser", cfg: {}, body: `
    ${runA} ${shiftKey("B")} await __until(() => __q("#browser-url"));
    const go = async (u) => { __set(__q("#browser-url"), u); await __sleep(20); __q("#browser-url").form.requestSubmit(); await __sleep(100); };
    await go("https://example.com/docs"); await go("http://192.168.1.5:3000");
    const refused = !__q("#browser-frame"), opened = __opened.slice();
    await go("localhost:5173"); const f = __q("#browser-frame");
    await __sleep(300);
    return { ok: refused && opened.join() === "https://example.com/docs,http://192.168.1.5:3000/" && !!f && f.getAttribute("src") === "http://localhost:5173/"
               && !f.sandbox.contains("allow-top-navigation") && !f.sandbox.contains("allow-popups") && __csp === 0,
             detail: JSON.stringify({ refused, opened, src: f && f.getAttribute("src"), sandbox: f && f.getAttribute("sandbox"), csp: __csp }) };` },
  { name: "browser tabs: each tab keeps its own page; switching shows it, closing one picks its neighbour", cfg: {}, body: `
    ${runA} ${shiftKey("B")} await __until(() => __q("#browser-url"));
    const go = async (u, want) => { __set(__q("#browser-url"), u); await __sleep(20); __q("#browser-url").form.requestSubmit(); await __until(() => __q("#browser-frame") && __q("#browser-frame").getAttribute("src") === want); };
    await go("localhost:5173", "http://localhost:5173/");
    __q("#browser-new-tab").click(); await __until(() => document.querySelectorAll(".browser-tab").length === 2);
    const emptySecond = !__q("#browser-frame") && __q("#browser-url").value === "";
    await go("127.0.0.1:3000/admin", "http://127.0.0.1:3000/admin");
    const tabsText = [...document.querySelectorAll(".browser-tab button[aria-pressed]")].map((b) => b.textContent + "=" + b.getAttribute("aria-pressed")).join();
    __q(".browser-tab button").click(); await __until(() => __q("#browser-url").value === "http://localhost:5173/");
    const first = __q("#browser-frame").getAttribute("src"), frames = document.querySelectorAll("#browser iframe").length;
    __q(".browser-tab-close").click(); await __until(() => document.querySelectorAll(".browser-tab").length === 1);
    const left = __q("#browser-url").value;
    return { ok: emptySecond && tabsText === "localhost:5173=false,127.0.0.1:3000=true" && first === "http://localhost:5173/" && frames === 2 && left === "http://127.0.0.1:3000/admin",
             detail: JSON.stringify({ emptySecond, tabsText, first, frames, left }) };` },
  { name: "browser device sizes: phone, tablet and desktop presets fit the panel and rotate", cfg: {}, body: `
    ${runA} ${shiftKey("B")} await __until(() => __q("#browser-url"));
    __set(__q("#browser-url"), "localhost:5173"); await __sleep(20); __q("#browser-url").form.requestSubmit(); await __until(() => __q(".browser-viewport"));
    const fill = __q(".browser-viewport").dataset.size, rotOff = __q("#browser-rotate").disabled;
    const pickDevice = async (d) => { __q("#browser-device").click(); await __until(() => __q('[data-device="' + d + '"]')); __q('[data-device="' + d + '"]').click(); };
    await pickDevice("phone"); await __until(() => __q(".browser-viewport").dataset.size === "390x844");
    const vp = __q(".browser-viewport").getBoundingClientRect(), stage = __q(".browser-viewport").parentElement.getBoundingClientRect();
    const w = __q("#browser-frame").style.width, fits = vp.height <= stage.height + 1 && vp.width <= stage.width + 1 && vp.height > 100;
    __q("#browser-rotate").click(); const turned = await __until(() => __q(".browser-viewport").dataset.size === "844x390");
    const pressed = __q("#browser-rotate").getAttribute("aria-pressed");
    await pickDevice("tablet"); const tablet = await __until(() => __q(".browser-viewport").dataset.size === "1180x820");
    await pickDevice("desktop"); __q("#browser-rotate").click(); const desktop = await __until(() => __q(".browser-viewport").dataset.size === "1440x900");
    const label = __q("#browser-device").getAttribute("aria-label");
    return { ok: fill === "fill" && rotOff && w === "390px" && fits && turned && pressed === "true" && tablet && desktop && label.includes("Desktop"),
             detail: JSON.stringify({ fill, rotOff, w, vp: [vp.width, vp.height], stage: [stage.width, stage.height], turned, tablet, desktop, label }) };` },
  { name: "the preview's script reports console lines and requests to the developer tools; the picker puts the element in the chat box", cfg: { proxy: true, chatCwd: "/demo" }, body: `
    ${toChat} ${shiftKey("B")} await __until(() => __q("#browser-url"));
    __set(__q("#browser-url"), "localhost:5173/page"); await __sleep(20); __q("#browser-url").form.requestSubmit();
    await __until(() => __q("#browser-frame"));
    const src = __q("#browser-frame").getAttribute("src"), call = __calls.find((x) => x.cmd === "preview_proxy").args;
    __q("#browser-devtools").click();
    await __until(() => document.querySelectorAll("#browser-console .console-row").length >= 3, 5000);
    const lines = [...document.querySelectorAll("#browser-console .console-row")].map((r) => r.dataset.level + ":" + r.textContent);
    const title = await __until(() => __q(".browser-tab button").textContent === "Demo page");
    __q("#browser-network-tab").click(); await __until(() => document.querySelectorAll("#browser-network .net-row").length >= 2, 5000);
    const reqs = [...document.querySelectorAll("#browser-network .net-row")].map((r) => r.textContent);
    const addr = __q("#browser-url").value;
    window.postMessage({ practorumPreview: 1, kind: "console", level: "error", text: "forged" }, "*");   // not from the tab's frame
    window.postMessage({ practorumPreview: 1, kind: "pick", selector: "#evil", text: "x" }, "*");
    __q("#browser-console-tab").click(); await __sleep(150);
    const forged = __q("#browser-console").textContent.includes("forged") || __q("#chat-input").value.includes("#evil");
    __q("#browser-pick").click(); await __until(() => __q("#browser-pick").getAttribute("aria-pressed") === "true"); const picking = __q("#browser-pick").getAttribute("aria-pressed");
    __q("#browser-frame").contentWindow.postMessage("test-click", "*");   // the page clicks its button, as a user would
    await __until(() => __q("#chat-input").value.includes("#save"), 3000);
    const box = __q("#chat-input").value, after = __q("#browser-pick").getAttribute("aria-pressed");
    return { ok: src === __cfg.previewBase + "/page" && call.target === "http://localhost:5173/page"
               && lines.some((l) => l === 'log:hello {"a":1}') && lines.some((l) => l === "warn:warncareful") && lines.some((l) => l.startsWith("error:") && l.includes("boom"))
               && title && reqs.some((r) => r.includes("/data.json") && r.includes("200")) && reqs.some((r) => r.includes("/missing") && r.includes("404"))
               && addr === "http://localhost:5173/page" && !forged && picking === "true" && after === "false"
               && box.includes("In the preview (http://localhost:5173/page)") && box.includes("\`#save\`") && box.includes('"Save changes"') && __csp === 0,
             detail: JSON.stringify({ src, call, lines, title, reqs, addr, forged, picking, box, after, csp: __csp }) };` },
  { name: "the developer tools say so when the preview proxy is missing; the picker is off then", cfg: {}, body: `
    ${runA} ${shiftKey("B")} await __until(() => __q("#browser-url"));
    __set(__q("#browser-url"), "localhost:5173"); await __sleep(20); __q("#browser-url").form.requestSubmit(); await __until(() => __q("#browser-frame"));
    __q("#browser-devtools").click(); await __until(() => __q("#browser-tools"));
    const note = __q("#browser-tools").textContent;
    return { ok: note.includes("proxy did not start") && __q("#browser-pick").disabled, detail: note };` },
  { name: "the screenshot button captures the preview's frame and attaches the picture to the chat", cfg: { chatCwd: "/demo" }, body: `
    ${toChat} ${shiftKey("B")} await __until(() => __q("#browser-url"));
    __set(__q("#browser-url"), "localhost:5173"); await __sleep(20); __q("#browser-url").form.requestSubmit(); await __until(() => __q("#browser-frame"));
    const box = () => __q("#browser-frame").getBoundingClientRect(), at = () => JSON.stringify(box());
    for (let was = ""; was !== at();) { was = at(); await __sleep(150); }   // the panel has stopped moving
    const r = box(); __q("#browser-shot").click(); await __until(() => __q(".attachment"));
    const a = __calls.find((x) => x.cmd === "preview_snapshot").args, chip = __q(".attachment").title;
    return { ok: Math.abs(a.width - r.width) < 1 && Math.abs(a.height - r.height) < 1 && Math.abs(a.x - r.left) < 1 && chip === "/tmp/practorum-preview/preview-1.png",
             detail: JSON.stringify({ a, r, chip }) };` },
  { name: "practorum-card blocks show as cards: table, JSON, charts, image, e-mail; bad ones as code", cfg: { chatCwd: "/demo", chatTail: CARDS }, body: `
    ${toChat} await __until(() => document.querySelectorAll(".rich-card").length);
    navigator.clipboard.writeText = async (t) => { window.__clip = t; };
    const cards = [...document.querySelectorAll(".rich-card")], bad = [...document.querySelectorAll(".rich-card-bad")].map((b) => b.textContent);
    const cells = (c) => [...c.querySelectorAll("th, td")].map((x) => x.textContent).join();
    const table = cells(cards[0]), json = cells(cards[1]);
    const bars = cards[2].querySelectorAll("svg.chart rect").length, barLabel = cards[2].querySelector("svg.chart").getAttribute("aria-label");
    const line = !!cards[3].querySelector("svg.chart polyline") && cards[3].querySelectorAll("svg.chart circle").length === 4;
    const img = cards[4].querySelector("img").getAttribute("src").startsWith("data:image/png;base64,");
    const email = cards[5], noHtml = !email.querySelector(".email-body img") && email.querySelector(".email-body").textContent.includes("<img src=x");
    email.querySelector(".email-copy").click(); await __until(() => window.__clip);
    return { ok: cards.length === 8 && bad.length === 3 && table === "name,age,Ann,31,Bob,42" && json === "id,ok,1,true,2,false" && bars === 3 && barLabel === "Mon: 3, Tue: 5, Wed: 2"
               && line && img && noHtml && window.__clip === "To: ann@example.test\\nSubject: Release\\n\\nHi Ann,\\n<img src=x onerror=alert(1)>"
               && bad[0].includes("cannot apply") && bad[1].includes("inline PNG") && bad[2].includes("not valid JSON"),
             detail: JSON.stringify({ n: cards.length, bad, table, json, bars, barLabel, line, img, noHtml, clip: window.__clip }) };` },
  { name: "a settings card applies only after the user says yes, through the app's own setter; other keys are refused", cfg: { chatCwd: "/demo", chatTail: CARDS, settings: { theme: "dark" } }, body: `
    ${toChat} await __until(() => __q(".setting-apply"));
    const card = __q(".setting-apply").closest(".rich-card"), shown = card.textContent;
    __q(".setting-apply").click(); await __until(() => __q("#setting-confirm"));
    const before = JSON.parse(localStorage.getItem("practorum.settings")).theme;
    __q("#setting-confirm-apply").click();
    await __until(() => JSON.parse(localStorage.getItem("practorum.settings")).theme === "light" && !document.documentElement.classList.contains("dark"));
    const after = JSON.parse(localStorage.getItem("practorum.settings")).theme, state = card.querySelector(".setting-state").textContent;
    dispatchEvent(new CustomEvent("practorum:apply-setting", { detail: { key: "sandbox", value: false, applied: false } }));   // not one an agent may change
    await __sleep(50);
    const sandbox = JSON.parse(localStorage.getItem("practorum.settings")).sandbox;
    return { ok: shown.includes("Theme: Dark → Light") && before === "dark" && after === "light" && state === "Applied" && sandbox === undefined,
             detail: JSON.stringify({ shown, before, after, state, sandbox }) };` },
  { name: "a tool's JSON output shows as a table (raw on demand) and its pictures show", cfg: { chatCwd: "/demo", chatTail: [
      { event: "tool_call", id: "t1", name: "mcp__db__query", detail: "select * from users" },
      { event: "tool_result", id: "t1", ok: true, output: JSON.stringify([{ id: 1, name: "ann" }, { id: 2, name: "bob" }]), images: [PNG1, "data:text/html;base64,PGI+"] }] }, body: `
    ${toChat} await __until(() => __q(".e-tool_call button"));
    const pics = [...document.querySelectorAll(".tool-images img")].map((i) => i.getAttribute("src").slice(0, 15));
    __q(".e-tool_call button").click(); await __until(() => __q(".e-tool_call .data-table"));
    const cells = [...document.querySelectorAll(".e-tool_call .data-table td")].map((x) => x.textContent).join();
    __q(".tool-raw").click(); await __until(() => __q(".e-tool_call pre"));
    const raw = __q(".e-tool_call pre").textContent.startsWith("[{");
    return { ok: pics.join() === "data:image/png;" && cells === "1,ann,2,bob" && raw, detail: JSON.stringify({ pics, cells, raw }) };` },
  ...["light", "dark"].map((theme) => ({ name: "no serious accessibility problems in the browser tools and rich cards, " + theme,
    cfg: { proxy: true, chatCwd: "/demo", chatTail: [...CARDS, { event: "agent_message", text: card({ type: "setting", key: "density", value: "compact" }) }], settings: { theme }, axe: true }, body: `   // the theme card is already applied in the light one
    let found = []; const scan = async (where) => { await __sleep(400);
      const r = await axe.run(document, { iframes: false, resultTypes: ["violations"] });
      for (const v of r.violations) if (v.impact === "serious" || v.impact === "critical") found.push(where + ": " + v.id + " " + v.nodes.map((n) => n.target.join(" ")).join(" | ")); };
    ${toChat} await __until(() => __q(".rich-card")); ${shiftKey("B")} await __until(() => __q("#browser-url"));
    __set(__q("#browser-url"), "localhost:5173/page"); await __sleep(20); __q("#browser-url").form.requestSubmit(); await __until(() => __q("#browser-frame"));
    __q("#browser-new-tab").click(); __q(".browser-tab button").click();
    __q("#browser-devtools").click(); await __until(() => document.querySelectorAll("#browser-console .console-row").length >= 3, 5000); await scan("console and cards");
    __q("#browser-network-tab").click(); await __until(() => __q("#browser-network .net-row"), 5000); await scan("network");
    __q("#browser-device").click(); await __until(() => __q('[data-device="phone"]')); await scan("device menu"); __key(document.activeElement, "Escape"); await __sleep(200);
    __q(".setting-apply").click(); await __until(() => __q("#setting-confirm")); await scan("settings confirm");
    return { ok: found.length === 0, detail: found.join(" ; ") || "clean" };` })),
  { name: "the saved project opens at start and switching it changes the run list and the new-run defaults", cfg: { projects: PROJECTS, settings: { project: "api" } }, body: `
    await __until(() => __calls.some((x) => x.cmd === "list_runs"));
    const first = __calls.filter((x) => x.cmd === "list_runs").pop().args.repo;
    ${pickProject("web")}
    const listed = __calls.filter((x) => x.cmd === "list_runs").pop().args.repo, label = __q("#repo").textContent;
    __q("#new").click(); await __sleep(300); __set(__q("#brief"), "x"); await __sleep(20); __q("#start").click(); await __sleep(300);
    const c = __calls.find((x) => x.cmd === "start_run"), a = c ? c.args : {};
    return { ok: first === "/api" && listed === "/web" && label.includes("web") && a.repo === "/web" && a.engine === "codex" && a.effort === "high" && a.approve === false,
             detail: "first=" + first + " listed=" + listed + " start=" + JSON.stringify(a) };` },
  { name: "new-run choices can be saved as the project's defaults", cfg: { projects: PROJECTS, settings: { project: "api" } }, body: `
    await __until(() => __calls.some((x) => x.cmd === "list_runs"));
    __q("#new").click(); await __sleep(300); __q("#run-approve").click(); await __sleep(50); __q("#save-defaults").click(); await __sleep(200);
    const c = __calls.find((x) => x.cmd === "save_project"), a = c ? c.args : {};
    return { ok: a.previous === "api" && a.project.repo === "/api" && a.project.defaults.approvePlan === false && a.project.defaults.engine === "claude-code",
             detail: JSON.stringify(a) };` },
  { name: "the first start turns the recent repos into projects and opens the latest", cfg: { settings: { recentRepos: ["/a", "/b"] } }, body: `
    await __until(() => __calls.some((x) => x.cmd === "list_runs"));
    const saved = __calls.filter((x) => x.cmd === "save_project").map((x) => x.args.project.name + "=" + x.args.project.repo).join(",");
    const listed = __calls.filter((x) => x.cmd === "list_runs").pop().args.repo;
    const migrated = JSON.parse(localStorage.getItem("practorum.settings")).projectsMigrated;
    return { ok: saved === "b=/b,a=/a" && listed === "/a" && migrated === true, detail: "saved=" + saved + " listed=" + listed };` },
  { name: "Add project takes a folder and a name", cfg: { pickDir: "/new/repo" }, body: `
    __q("#repo").click(); await __until(() => __q("#add-project")); __q("#add-project").click();
    await __until(() => __q("#project-name")); const pre = __q("#project-name").value;
    __set(__q("#project-name"), "New one"); await __sleep(20); __q("#project-save").click(); await __until(() => !__q("#project-dialog"));
    const c = __calls.find((x) => x.cmd === "save_project"), listed = (__calls.filter((x) => x.cmd === "list_runs").pop() || { args: {} }).args.repo;
    const picker = __count("pick_folder") === 1;   // the core's own picker (permissions.rs): the page names no folder of its own
    return { ok: pre === "repo" && !!c && c.args.project.name === "New one" && c.args.project.repo === "/new/repo" && listed === "/new/repo" && !__q("#project-dialog") && picker,
             detail: "prefill=" + pre + " saved=" + JSON.stringify(c && c.args) + " listed=" + listed + " picker=" + picker };` },
  { name: "a project folder the core refuses (not picked in its picker) says to choose it there, and nothing is added", cfg: { pickDir: "/new/repo" }, body: `
    const orig = __TAURI__.core.invoke; __TAURI__.core.invoke = async (cmd, args) => {
      if (cmd === "save_project") { __calls.push({ cmd, args }); throw "Practorum takes a new folder only from its own folder picker: /new/repo"; } return orig(cmd, args); };
    __q("#repo").click(); await __until(() => __q("#add-project")); __q("#add-project").click();
    await __until(() => __q("#project-name")); __q("#project-save").click();
    const said = await __until(() => __q("#project-dialog") && __q("#project-dialog").textContent.includes("Choose this folder in the folder picker first"));
    return { ok: said && __count("save_project") === 1, detail: (__q("#project-dialog") || {}).textContent };` },
  { name: "the inbox counts unread items and ⌘I opens it", cfg: { inbox: INBOX }, body: `
    await __until(() => __q("#inbox-count"));
    const count = __q("#inbox-count").textContent;
    __key(document.body, "i", true); await __until(() => __q("#inbox"));
    const rows = document.querySelectorAll(".inbox-item").length, unread = document.querySelectorAll(".inbox-item.unread").length;
    return { ok: count === "4" && rows === 5 && unread === 4 && __q('.mtab[data-mode="inbox"]').getAttribute("aria-pressed") === "true",
             detail: "badge=" + count + " rows=" + rows + " unread=" + unread };` },
  { name: "inbox actions approve, resume, answer and mark done", cfg: { inbox: INBOX }, body: `
    __q('.mtab[data-mode="inbox"]').click(); await __until(() => __q(".inbox-item"));
    ${item("plan:/demo/.practorum/run-a")}.querySelector(".inbox-approve").click(); await __sleep(100);
    ${item("paused:/demo/.practorum/run-p")}.querySelector(".inbox-wake").click(); await __sleep(100);
    [...${item("question:/demo/.practorum/run-q:q-1")}.querySelectorAll(".answer-option")].find((b) => b.textContent === "pg").click(); await __sleep(100);
    const q2 = ${item("question:c1:q-2")}; __set(q2.querySelector(".answer-text"), "yes, go"); await __sleep(20); q2.querySelector(".answer-send").click(); await __sleep(100);
    ${item("failed:/demo/.practorum/run-f")}.querySelector(".inbox-done").click(); await __sleep(300);
    const ap = __calls.find((x) => x.cmd === "approve_run"), wk = __calls.find((x) => x.cmd === "wake_run");
    const ans = __calls.filter((x) => x.cmd === "answer_question").map((x) => x.args), done = __calls.find((x) => x.cmd === "mark_inbox" && x.args.done);
    return { ok: ap && ap.args.space === "/demo/.practorum/run-a" && wk && wk.args.space === "/demo/.practorum/run-p"
               && JSON.stringify(ans) === JSON.stringify([{ space: "/demo/.practorum/run-q", chat: null, id: "q-1", text: "pg" }, { space: null, chat: "c1", id: "q-2", text: "yes, go" }])
               && done && JSON.stringify(done.args.ids) === '["failed:/demo/.practorum/run-f"]' && !${item("failed:/demo/.practorum/run-f")},
             detail: "answers=" + JSON.stringify(ans) + " done=" + JSON.stringify(done && done.args) };` },
  { name: "Open in the inbox shows the run and marks it seen", cfg: { inbox: INBOX }, body: `
    __q('.mtab[data-mode="inbox"]').click(); await __until(() => __q(".inbox-item"));
    ${item("plan:/demo/.practorum/run-a")}.querySelector(".inbox-open").click(); await __sleep(600);
    const seen = __calls.find((x) => x.cmd === "mark_inbox" && !x.args.done);
    const listed = __calls.filter((x) => x.cmd === "list_runs").pop().args.repo;
    return { ok: __q('.mtab[data-mode="runs"]').getAttribute("aria-pressed") === "true" && listed === "/demo" && !__q("#run").hidden
               && __calls.some((x) => x.cmd === "read_run" && x.args.space === "/demo/.practorum/run-a") && !!seen && seen.args.ids.includes("plan:/demo/.practorum/run-a"),
             detail: "listed=" + listed + " seen=" + JSON.stringify(seen && seen.args) };` },
  { name: "Draft PR is a menu item next to the PR action, for a run and for a chat", cfg: { runStatus: "done", chatCwd: "/demo" }, body: `
    ${runA} __q("#open-pr-more").click(); await __until(() => __q("#open-pr-draft")); __q("#open-pr-draft").click(); await __sleep(300);
    const run = __calls.find((x) => x.cmd === "open_pr");
    ${toChat} __q("#chat-changes").click(); await __sleep(400);
    __q("#git-pr-more").click(); await __until(() => __q("#git-pr-draft")); __q("#git-pr-draft").click(); await __sleep(300);
    const chat = __calls.find((x) => x.cmd === "git_pr");
    return { ok: !!run && run.args.draft === true && !!chat && chat.args.draft === true && chat.args.cwd === "/demo",
             detail: "run=" + JSON.stringify(run && run.args) + " chat=" + JSON.stringify(chat && chat.args) };` },
  { name: "Esc in the palette closes it and does not stop the run", cfg: {}, body: `
    ${runA} await practorum.openPalette(); await __until(() => __q("[cmdk-input]") === document.activeElement);
    __key(__q("[cmdk-input]"), "Escape"); await __until(() => !__q("[cmdk-input]"));
    return { ok: !__q("[cmdk-input]") && __count("stop_run") === 0, detail: "palette open=" + !!__q("[cmdk-input]") + " stop_run=" + __count("stop_run") };` },
  { name: "Esc in inline rename cancels it and does not stop the chat", cfg: { chatRunning: true }, body: `
    ${openChat} __key(__q(".title-edit"), "Escape"); await __sleep(150);
    return { ok: !__q(".title-edit") && __count("stop_chat") === 0 && __count("rename_chat") === 0,
             detail: "stop_chat=" + __count("stop_chat") + " rename_chat=" + __count("rename_chat") };` },
  { name: "Enter in inline rename saves exactly once", cfg: {}, body: `
    ${openChat} const i = __q(".title-edit"); i.value = "new name"; __key(i, "Enter"); await __sleep(150);
    return { ok: __count("rename_chat") === 1, detail: "rename_chat=" + __count("rename_chat") };` },
  { name: "auto-PR does not fire for an already finished run", cfg: { settings: { autoPr: true } }, body: `
    practorum.setRepo("/demo"); practorum.selectRun("/demo/.practorum/run-old"); await __sleep(500);
    return { ok: __count("open_pr") === 0, detail: "open_pr=" + __count("open_pr") };` },
  { name: "auto-PR fires once when a watched run finishes", cfg: { settings: { autoPr: true } }, body: `
    practorum.setRepo("/demo"); practorum.selectRun("/demo/.practorum/run-live"); await __sleep(2600);
    return { ok: __count("open_pr") === 1, detail: "open_pr=" + __count("open_pr") };` },
  { name: "status text is readable in both themes (contrast >= 4.5)", cfg: {}, body: `
    const lum = (c) => { const m = c.match(/\\d+(\\.\\d+)?/g).map(Number);
      const f = (v) => { v /= 255; return v <= 0.03928 ? v / 12.92 : Math.pow((v + 0.055) / 1.055, 2.4); };
      return 0.2126 * f(m[0]) + 0.7152 * f(m[1]) + 0.0722 * f(m[2]); };
    const ratio = (a, b) => { const [x, y] = [lum(a), lum(b)].sort((p, q) => q - p); return (x + 0.05) / (y + 0.05); };
    const out = []; let ok = true;
    for (const dark of [false, true]) {
      document.documentElement.classList.toggle("dark", dark);
      const card = document.createElement("div"); card.className = "bg-card"; document.body.append(card);
      for (const t of ["text-warning", "text-info", "text-brand", "text-destructive", "text-muted-foreground"]) {
        const s = document.createElement("span"); s.className = t; card.append(s);
        const r = ratio(getComputedStyle(s).color, getComputedStyle(card).backgroundColor);
        out.push((dark ? "dark " : "light ") + t.slice(5) + "=" + r.toFixed(2)); if (r < 4.5) ok = false;
      }
      card.remove();
    }
    return { ok, detail: out.join(" ") };` },
  { name: "a new automation uses the same default builder as Settings shows", cfg: {}, body: `
    practorum.setRepo("/demo"); practorum.openAutos(); await __sleep(400);
    __set(__q("#auto-name"), "n1"); __set(__q("#auto-brief"), "do x"); await __sleep(20);
    __q("#auto-add").click(); await __sleep(200);
    const c = __calls.find((x) => x.cmd === "create_automation");
    return { ok: !!c && c.args.engine === "claude-code" && c.args.repo === "/demo", detail: c ? "engine=" + c.args.engine + " repo=" + c.args.repo : "no call" };` },
  { name: "a weekday schedule sends the time and days; an interval sends minutes", cfg: {}, body: `
    practorum.setRepo("/demo"); practorum.openAutos(); await __sleep(400);
    __set(__q("#auto-name"), "n1"); __set(__q("#auto-brief"), "do x"); __set(__q("#auto-at"), "07:30"); await __sleep(20);
    [...document.querySelectorAll("button")].find((b) => b.textContent === "Weekdays").click(); await __sleep(20);
    __q('[data-day="wed"]').click(); await __sleep(20);
    __q("#auto-add").click(); await __sleep(300);
    const c = __calls.find((x) => x.cmd === "create_automation");
    practorum.openAutos(); await __sleep(400);
    __q("#auto-repeat").click(); await __sleep(200);
    [...document.querySelectorAll('[role="option"]')].find((o) => o.textContent.startsWith("Every")).click(); await __sleep(200);
    __set(__q("#auto-name"), "n2"); __set(__q("#auto-brief"), "do y"); __set(__q("#auto-every"), "45"); await __sleep(20);
    __q("#auto-add").click(); await __sleep(300);
    const d = __calls.filter((x) => x.cmd === "create_automation")[1];
    return { ok: !!c && c.args.kind === "cron" && c.args.at === "07:30" && c.args.days.join() === "mon,tue,thu,fri" && c.args.everyMinutes === undefined
               && !!d && d.args.everyMinutes === 45 && d.args.at === undefined && d.args.days === undefined && document.querySelectorAll("select").length === 0,
             detail: "first=" + JSON.stringify(c && [c.args.at, c.args.days, c.args.everyMinutes]) + " second=" + JSON.stringify(d && [d.args.at, d.args.everyMinutes]) };` },
  { name: "an automation shows its schedule, history, Run now and Pause", cfg: {
      autos: [{ name: "nightly", kind: "cron", repo: "/demo", engine: "fake", brief: "b", schedule: { at: "07:30", days: ["mon", "tue", "wed", "thu", "fri"] } },
              { name: "slow", kind: "cron", repo: "/demo", engine: "fake", brief: "b", paused: true, schedule: { every: 120 } }],
      autoHistory: [{ ts: "2026-01-02T09:00:00Z", outcome: "ran", space: "/demo/.practorum/run-a", status: "failed" },
                    { ts: "2026-01-01T09:00:00Z", outcome: "skipped", why: "paused" }] }, body: `
    practorum.setRepo("/demo"); __q('.mtab[data-mode="automations"]').click(); await __sleep(400);
    const rows = document.querySelectorAll(".auto-row"), whens = [...document.querySelectorAll(".auto-when")].map((x) => x.textContent);
    const paused = !!rows[1].querySelector(".auto-paused") && !rows[0].querySelector(".auto-paused") && rows[1].querySelector(".auto-run").disabled;
    rows[0].querySelector(".auto-run").click(); await __sleep(150);
    const run = __calls.find((x) => x.cmd === "run_automation");
    const menu = rows[0].querySelector(".auto-menu");
    menu.click(); await __sleep(300);
    __q('[data-action="pause"]').click(); await __sleep(200);
    const pause = __calls.find((x) => x.cmd === "set_automation_paused");
    rows[0].querySelector(".auto-history").click(); await __sleep(400);
    const h = __q("#auto-hist"), text = h ? h.textContent : "";
    __q(".hist-open").click(); await __sleep(500);
    return { ok: whens[0].startsWith("Weekdays at 07:30") && whens[1].startsWith("Every 2 h") && paused
               && !!run && run.args.name === "nightly" && !!pause && pause.args.name === "nightly" && pause.args.paused === true
               && text.includes("failed") && text.includes("run-a") && text.includes("skipped") && text.includes("paused")
               && __q('.mtab[data-mode="runs"]').getAttribute("aria-pressed") === "true" && __calls.some((x) => x.cmd === "read_run" && x.args.space === "/demo/.practorum/run-a"),
             detail: "whens=" + JSON.stringify(whens) + " paused=" + paused + " run=" + !!run + " pause=" + JSON.stringify(pause && pause.args) + " history=" + text.slice(0, 120) };` },
  { name: "an automation's detail has Overview, Events and Config tabs", cfg: {
      autos: [{ name: "nightly", kind: "cron", repo: "/demo", engine: "fake", brief: "b", schedule: { at: "07:30", days: ["mon"] },
                stats: { runs: 5, done: 3, failed: 2, awaiting: 0, noop: 4, last: "2026-01-02T09:00:00Z" } },
              { name: "hook", kind: "webhook", repo: "/demo", engine: "fake", brief: "b", ask: true, body: true, url: "http://127.0.0.1:4100/hook/tok" }],
      autoHistory: [{ ts: "2026-01-02T09:00:00Z", outcome: "ran", space: "/demo/.practorum/run-a", status: "awaiting", via: "a webhook request" }] }, body: `
    practorum.setRepo("/demo"); __q('.mtab[data-mode="automations"]').click(); await __sleep(400);
    document.querySelector('.auto-row[data-name="nightly"] .auto-open').click(); await __until(() => !!__q("#auto-stats"));
    const stat = (k) => __q('[data-stat="' + k + '"] .stat-n').textContent;
    const stats = ["runs", "done", "noop", "failed"].map(stat).join(), next = __q("#auto-next").textContent;
    __q('[data-tab="events"]').click(); await __until(() => !!__q("#auto-hist .hist-row"));
    const ev = __q("#auto-hist").textContent;
    __q('[data-tab="config"]').click(); await __until(() => !!__q("#auto-name"));
    const name = __q("#auto-name"), ask = __sw("#auto-ask");
    __set(__q("#auto-brief"), "edited"); await __sleep(20); __q("#auto-add").click(); await __sleep(300);
    const c = __calls.find((x) => x.cmd === "create_automation");
    document.querySelector('.auto-row[data-name="hook"] .auto-open').click(); await __sleep(400);
    const url = (__q("#auto-url") || {}).value;
    return { ok: stats === "5,3,4,2" && next.startsWith("Mon") && ev.includes("waiting") && ev.includes("a webhook request")
               && name.value === "nightly" && name.disabled && ask === "false"
               && !!c && c.args.name === "nightly" && c.args.brief === "edited" && c.args.ask === false && c.args.at === "07:30"
               && url === "http://127.0.0.1:4100/hook/tok" && !!__q('.auto-row[data-name="hook"] .auto-asks'),
             detail: "stats=" + stats + " next=" + next + " events=" + ev.slice(0, 60) + " ask=" + ask + " saved=" + JSON.stringify(c && c.args) + " url=" + url };` },
  { name: "New from template fills the form; Ask before building is on by default", cfg: {}, body: `
    practorum.setRepo("/demo"); __q('.mtab[data-mode="automations"]').click(); await __sleep(400);
    __q("#auto-template").click(); await __until(() => document.querySelectorAll(".tpl").length > 0);
    const n = document.querySelectorAll(".tpl").length;
    __q('.tpl[data-id="fix-failing-ci"]').click(); await __until(() => !!__q("#auto-name"));
    const name = __q("#auto-name").value, brief = __q("#auto-brief").value, ask = __sw("#auto-ask");
    __q("#auto-add").click(); await __sleep(300);
    const c = __calls.find((x) => x.cmd === "create_automation");
    practorum.openAutos(); await __until(() => !!__q("#auto-ask"));
    const blank = __q("#auto-name").value === "" && __sw("#auto-ask") === "true";
    __set(__q("#auto-name"), "n1"); __set(__q("#auto-brief"), "do x"); __q("#auto-ask").click(); await __sleep(50);
    __q("#auto-add").click(); await __sleep(300);
    const d = __calls.filter((x) => x.cmd === "create_automation")[1];
    return { ok: n >= 16 && name === "fix-failing-ci" && brief.includes("CI failed") && ask === "true" && blank
               && !!c && c.args.kind === "github" && c.args.event === "ci-failed" && c.args.everyMinutes === 10 && c.args.ask === true
               && !!d && d.args.ask === false && d.args.kind === "cron",
             detail: "templates=" + n + " name=" + name + " ask=" + ask + " blank=" + blank + " first=" + JSON.stringify(c && c.args) + " second ask=" + (d && d.args.ask) };` },
  { name: "a schedule in plain words or cron shows its next three runs and is sent as text", cfg: {}, body: PICK + `
    practorum.setRepo("/demo"); practorum.openAutos(); await __until(() => __q("#auto-repeat"));
    await pick("#auto-repeat", "Plain words");
    __set(__q("#auto-schedule"), "every minute"); await __until(() => __q("#auto-schedule-err"));
    const err = (__q("#auto-schedule-err") || {}).textContent || "";
    __set(__q("#auto-schedule"), "every weekday at 9"); const next = await __until(() => __q("#auto-schedule-next"));
    const text = next ? next.textContent : "";
    __set(__q("#auto-name"), "n1"); __set(__q("#auto-brief"), "do x");
    __q("#auto-add").click(); await __until(() => __calls.some((x) => x.cmd === "create_automation"));
    const c = __calls.find((x) => x.cmd === "create_automation");
    return { ok: err.includes("5 minutes") && text.split(" · ").length === 3 && text.includes("Mon")
               && !!c && c.args.extra.schedule === "every weekday at 9" && c.args.at === undefined && c.args.everyMinutes === undefined,
             detail: JSON.stringify({ err, text, args: c && c.args }) };` },
  { name: "the list and Overview show the words, three next runs, notes, outcomes, health; Config keeps the run options", cfg: { autos: AUTOS }, body: `
    ${toAutos}
    const row = __q('.auto-row[data-name="nightly"]'), when = row.querySelector(".auto-when").textContent, badge = (row.querySelector(".auto-health") || {}).textContent;
    row.querySelector(".auto-open").click(); await __until(() => __q("#auto-notes"));
    const next = __q("#auto-next").textContent, out = __q("#auto-outcomes").textContent, health = __q("#auto-health-note").textContent;
    const notes = __q("#auto-notes").textContent, desc = __q("#auto-description").textContent;
    __q('[data-tab="config"]').click(); await __until(() => __q("#auto-schedule"));
    const sched = __q("#auto-schedule").value, cwd = __q("#auto-cwd").value, d = __q("#auto-desc").value;
    __set(__q("#auto-cwd"), "web/app"); __q("#auto-add").click(); await __until(() => __calls.some((x) => x.cmd === "create_automation"));
    const c = __calls.find((x) => x.cmd === "create_automation");
    return { ok: when.startsWith("Every weekday at 9") && row.textContent.includes("Morning build check") && badge === "Failing" && next.split(" · ").length === 3 && next.startsWith("Mon")
               && out === "1 did work · 1 nothing to do" && health.includes("last 2 runs failed") && notes.includes("handled issue 4") && desc === "Morning build check"
               && sched === "every weekday at 9" && cwd === "web" && d === "Morning build check"
               && !!c && c.args.extra.schedule === "every weekday at 9" && c.args.extra.cwd === "web/app" && c.args.extra.effort === "high" && c.args.extra.description === "Morning build check",
             detail: JSON.stringify({ when, badge, next, out, health, sched, cwd, args: c && c.args.extra }) };` },
  { name: "a draft, its files and queued messages come back after a restart, the queue held", cfg: { storage: {
      "practorum.kept:c1:text": JSON.stringify("half a thought"), "practorum.kept:c1:files": JSON.stringify(["/tmp/a.png"]),
      "practorum.kept:c1:queue": JSON.stringify([{ id: 1, text: "later", files: [] }]) } }, body: `
    ${toChat}
    const input = __q("#chat-input").value, chips = document.querySelectorAll("#chat-chips .attachment").length;
    const queued = [...document.querySelectorAll("#chat-queued .queued")].map((x) => x.textContent).join();
    await __sleep(1000); const sent = __count("send_chat");
    __set(__q("#chat-input"), ""); await __sleep(100);
    const cleared = localStorage.getItem("practorum.kept:c1:text") === null;
    __set(__q("#chat-input"), "new words"); await __sleep(100);
    const saved = localStorage.getItem("practorum.kept:c1:text") === JSON.stringify("new words");
    return { ok: input === "half a thought" && chips === 1 && queued.includes("later") && sent === 0 && cleared && saved,
             detail: JSON.stringify({ input, chips, queued, sent, cleared, saved }) };` },
  { name: "a restored queue is held only on the first open after a restart; its hold is never saved", cfg: { storage: {
      "practorum.kept:c1:queue": JSON.stringify([{ id: 1, text: "first", files: [] }, { id: 2, text: "second", files: [] }]) } }, body: `
    ${toChat}
    const heldText = () => (__q("#chat-queued") || {}).textContent || "";
    const heldAtStart = heldText().includes("paused");
    __q("#chat-queued .send-now").click(); await __until(() => __count("send_chat") >= 1);
    await __sleep(300); const heldKey = localStorage.getItem("practorum.kept:c1:held");
    // in this session, leaving the chat and coming back must not hold what is still queued
    localStorage.setItem("practorum.kept:c1:queue", JSON.stringify([{ id: 3, text: "third", files: [] }]));
    document.querySelectorAll("#chatlist .run")[1].click(); await __sleep(300); document.querySelectorAll("#chatlist .run")[0].click(); await __sleep(400);
    const heldAfterSwitch = heldText().includes("paused");
    return { ok: heldAtStart && heldKey === null && !heldAfterSwitch, detail: JSON.stringify({ heldAtStart, heldKey, heldAfterSwitch, sent: __count("send_chat") }) };` },
  ...["light", "dark"].map((theme) => ({ name: "no serious accessibility problems in grouped rows, steps, links and deliverables, " + theme,
    cfg: { chatRunning: true, chatCwd: "/demo", chatTail: TURN_B, axe: true, settings: { theme } }, body: axeScan + `
    ${toChat} await __until(() => __q("#chat-thread .e-group") && __q("#chat-thread .e-deliverables") && __q("#chat-activity"));
    __q("#chat-thread .e-group button").click(); await __sleep(100); await scan("grouped rows, step, search row, links, deliverables, activity");
    __q("#chat-thread .ref-menu").click(); await __until(() => __q('[role="menuitem"]')); await scan("reference link menu");
    ` + axeResult })),
  ...[["Opus 5.5 · High effort", "Safe commands", "Low effort"]].map(([modelText, autoText, lowText]) => ({
    name: "the composer has one model control with the effort in it, and what the agent may do shows as words with an icon",
    cfg: { settings: { chat: { "claude-code": { model: "claude-opus-5-5", effort: "high", autonomy: "medium" } } }, width: 1280, height: 800 }, body: `
    ${toChat} await __until(() => __q("#chat-model"));
    const noEffort = !__q("#chat-effort"), m = __q("#chat-model").textContent, a = __q("#chat-auto").textContent;
    const icon = !!__q("#chat-auto [data-slot=select-value] svg");
    const bar = __q("#chat-input").closest(".rounded-xl").lastElementChild, fits = bar.scrollWidth <= bar.clientWidth;
    let sent = null;
    if (${JSON.stringify(lowText)}) {
      __q("#chat-model").click(); __key(await __until(() => __q('#model-effort input[type="range"]')), "Home");
      await __until(() => __q("#chat-model").textContent.includes(${JSON.stringify(lowText)})); __key(document.activeElement, "Escape"); await __sleep(150);
      __set(__q("#chat-input"), "x"); await __sleep(20); __key(__q("#chat-input"), "Enter"); await __until(() => __count("send_chat") === 1);
      sent = __calls.find((x) => x.cmd === "send_chat").args;
    }
    const want = ${JSON.stringify([modelText, autoText])};
    return { ok: noEffort && (!want[0] || m === want[0]) && (!want[1] || (a.includes(want[1]) && !a.includes("·"))) && icon && fits
               && (!sent || (sent.effort === "low" && sent.model === "claude-opus-5-5")),
             detail: JSON.stringify({ noEffort, m, a, icon, fits, sent: sent && { effort: sent.effort, model: sent.model } }) };` })),
  { name: "answering a timed-out question starts a turn with the question and the answer", cfg: { chatTail: LATE_TAIL }, body: `
    ${toChat} await __until(() => __q('.question-card[data-id="q-late1"]'));
    const note = __q(".question-card").textContent.includes("stopped waiting");
    [...document.querySelectorAll(".question-card .q-option")].find((b) => b.textContent === "8080").click();
    await __until(() => __count("send_chat") === 1); const msg = __calls.find((x) => x.cmd === "send_chat").args.message;
    const gone = await __until(() => !__q(".question-card"), 3000);
    return { ok: note && msg.includes("Which port?") && msg.includes("8080") && __count("answer_question") === 0 && !!gone,
             detail: JSON.stringify({ note, msg, answers: __count("answer_question"), gone: !!gone }) };` },
  { name: "three open questions show one card as 1 of 3; a non-blocking one shows context and a recommended answer and steers its answer", cfg: { chatRunning: true, chatTail: [
      { event: "user", text: "pick a db" },
      { event: "question", id: "q-w1", text: "Which DB?", options: ["SQLite", "Postgres"], wait: false, context: "Uses **SQLite** today", recommended: "SQLite" },
      { event: "question", id: "q-n1", text: "Which port?", options: ["3000", "8080"] },
      { event: "question", id: "q-n2", text: "Which name?", options: ["web", "app"] }] }, body: `
    ${toChat} await __until(() => __q(".question-card")); await __sleep(100);
    const one = document.querySelectorAll(".question-card").length, pos = (__q(".question-card .q-pos") || {}).textContent, first = __q(".question-card").dataset.id;
    const opt = (text) => [...document.querySelectorAll(".question-card .q-option")].find((b) => b.textContent.startsWith(text));
    opt("3000").click(); await __until(() => __q('.question-card[data-id="q-n2"] .q-option:not([disabled])'));   // a card in the place of one just answered takes clicks after a moment
    opt("web").click();
    const w = await __until(() => __q('.question-card[data-id="q-w1"] .q-option:not([disabled])'));   // a card in the place of one just answered takes clicks after a moment
    const ctx = (__q(".question-card .q-context strong") || {}).textContent, rec = !!opt("SQLite")?.querySelector(".q-rec");
    const note = (__q(".question-card .q-late") || {}).textContent || "";
    opt("SQLite").click(); await __until(() => __count("steer_chat") === 1); const st = __calls.find((x) => x.cmd === "steer_chat").args.text;
    return { ok: one === 1 && pos === "1 of 3" && first === "q-n1" && !!w && ctx === "SQLite" && rec && note.includes("goes on meanwhile")
             && st.includes("Which") && st.includes("SQLite") && __count("answer_question") === 2,
             detail: JSON.stringify({ one, pos, first, w: !!w, ctx, rec, note, st, answers: __count("answer_question") }) };
  ` },
  { name: "a late answer while a turn runs goes into the turn", cfg: { chatRunning: true, chatTail: LATE_TAIL }, body: `
    ${toChat} await __until(() => __q('.question-card[data-id="q-late1"] .q-answer'));
    const box = __q(".question-card .q-answer"); __set(box, "3000"); await __sleep(20); __key(box, "Enter");
    await __until(() => __count("steer_chat") === 1); const s1 = __calls.find((x) => x.cmd === "steer_chat").args.text;
    return { ok: s1.includes("Which port?") && s1.includes("3000") && __count("send_chat") === 0, detail: JSON.stringify({ s1, sent: __count("send_chat") }) };` },
  { name: "a late answer to a deleted chat keeps the question", cfg: { chatTail: LATE_TAIL, sendError: "no such chat" }, body: `
    ${toChat} await __until(() => __q('.question-card[data-id="q-late1"]'));
    [...document.querySelectorAll(".question-card .q-option")].find((b) => b.textContent === "8080").click();
    await __until(() => __count("send_chat") === 1); await __sleep(300);
    return { ok: !!__q(".question-card") && __q("#chat-err").textContent.includes("no such chat"), detail: JSON.stringify({ card: !!__q(".question-card"), err: __q("#chat-err").textContent }) };` },
  { name: "a timed-out question is not offered after the user has moved on", cfg: { chatTail: [...LATE_TAIL, { event: "user", text: "never mind" }] }, body: `
    ${toChat} await __sleep(500);
    return { ok: !__q(".question-card"), detail: "cards=" + document.querySelectorAll(".question-card").length };` },
  { name: "several open questions show one card at a time as 1 of N, and number keys answer", cfg: { chatRunning: true, chatTail: [
      { event: "question", id: "q-n1", text: "Which database?", options: ["SQLite", "Postgres"] },
      { event: "question", kind: "permission", id: "q-n2", tool: "Bash", text: "Allow Bash?", input: { command: "ls" }, risk: "read-only", pattern: "ls", subject: "ls" }] }, body: `
    ${toChat} await __until(() => __q(".question-card"));
    const cards = document.querySelectorAll(".question-card").length, pos = (__q(".question-card .q-pos") || {}).textContent;
    __set(__q("#chat-input"), "1"); __key(__q("#chat-input"), "1"); await __sleep(100); const typed = __count("answer_question") === 0;
    __q(".question-card .q-option").focus(); __key(document.activeElement, "2"); await __until(() => __count("answer_question") === 1);
    const a1 = __calls.filter((x) => x.cmd === "answer_question")[0].args;
    await __until(() => __q('.question-card[data-id="q-n2"] .q-allow:not([disabled])'));   // a card in the place of one just answered takes clicks after a moment
    const noPos = !__q(".question-card .q-pos");
    __q(".question-card .q-allow").focus(); __key(document.activeElement, "2"); await __until(() => __count("answer_question") === 2);
    const a2 = __calls.filter((x) => x.cmd === "answer_question")[1].args;
    return { ok: cards === 1 && pos === "1 of 2" && typed && a1.id === "q-n1" && a1.text === "Postgres" && noPos && a2.id === "q-n2" && a2.text === "deny",
             detail: JSON.stringify({ cards, pos, typed, a1, noPos, a2 }) };` },
  { name: "a /btw answer goes to the main box and continues as a new chat", cfg: {}, body: `
    ${toChat} ${say("/btw what is X")} await __until(() => __q(".side-a"));
    __q(".side-a .side-to-main").click(); await __until(() => !__q("#side-chat"));
    const box = __q("#chat-input").value, notSent = __count("send_chat") === 0;
    __q("#chat-side").click(); await __until(() => __q("#side-continue")); __q("#side-continue").click();
    await __until(() => __count("side_to_chat") === 1); const arg = __calls.find((x) => x.cmd === "side_to_chat").args;
    const opened = await __until(() => __q("#chat") && __q("#chat").dataset.chat === "c9", 3000);
    return { ok: box === "> side answer\\n\\n" && notSent && arg.id === "c1" && !!opened, detail: JSON.stringify({ box, notSent, arg, open: __q("#chat") && __q("#chat").dataset.chat }) };` },
  { name: "selecting reply text offers Reply, and the sent message starts with the quote", cfg: { chatTail: QUOTE_TAIL }, body: `
    ${toChat} ${selectIn(".msg.agent", "port 8080")}
    await __until(() => __q("#reply-tools")); __q("#reply-tools .sel-reply").click();
    const bar = await __until(() => __q("#chat-quote") && __q("#chat-quote").textContent.includes("port 8080"));
    ${say("why?")} await __until(() => __count("send_chat") === 1);
    const msg = __calls.find((x) => x.cmd === "send_chat").args.message; await __sleep(100);
    return { ok: !!bar && msg === "> port 8080\\n\\nwhy?" && !__q("#chat-quote"), detail: JSON.stringify({ bar: !!bar, msg, left: !!__q("#chat-quote") }) };` },
  { name: "a selection across two replies or in a user message shows no reply toolbar", cfg: { chatTail: QUOTE_TAIL }, body: `
    ${toChat} const [a, b] = document.querySelectorAll(".msg.agent"), r = document.createRange();
    const ta = document.createTreeWalker(a, NodeFilter.SHOW_TEXT).nextNode(), tb = document.createTreeWalker(b, NodeFilter.SHOW_TEXT).nextNode();
    r.setStart(ta, 4); r.setEnd(tb, 3); const sel = document.getSelection(); sel.removeAllRanges(); sel.addRange(r);
    await __sleep(200); const across = !__q("#reply-tools");
    ${selectIn(".msg.user, .msg-user, [data-role=user]", "hi")} await __sleep(200); const user = !__q("#reply-tools");
    return { ok: across && user, detail: JSON.stringify({ across, user }) };` },
  { name: "Add to chat and Ask side chat put the quote in the box without sending", cfg: { chatTail: QUOTE_TAIL }, body: `
    ${toChat} ${selectIn(".msg.agent", "port 8080")}
    await __until(() => __q("#reply-tools")); __q("#reply-tools .sel-add").click(); await __sleep(100);
    const box = __q("#chat-input").value;
    ${selectIn(".msg.agent", "port 8080")}
    await __until(() => __q("#reply-tools")); __q("#reply-tools .sel-side").click(); await __until(() => __q("#side-input"));
    await __sleep(100); const side = __q("#side-input").value;
    return { ok: box === "> port 8080\\n\\n" && side === "> port 8080\\n\\n" && __count("side_chat") === 0 && __count("send_chat") === 0,
             detail: JSON.stringify({ box, side, sideAsked: __count("side_chat"), sent: __count("send_chat") }) };` },
  { name: "the chat header shows Side chat and one menu, the environment card shows Changes with its count; the rest is in the menu (axe clean)", cfg: { chatCwd: "/demo", changed: 3, axe: true, height: 800 }, body: axeScan + `
    ${toChat} await __until(() => __q("#chat-changes") && __q("#chat-changes").textContent.includes("3"));
    const buttons = __q("#chat header").querySelectorAll("button").length, label = __q("#chat-changes").textContent;
    __q("#chat-tools").click(); await __until(() => __q('[data-tool="delete"]'));
    const tools = ["rename", "loop", "computer", "fork", "delete"].filter((x) => __q('[data-tool="' + x + '"]'));
    await scan("chat menu");
    const del = __q('[data-tool="delete"]'); del.scrollIntoView(); const reach = del.getBoundingClientRect().bottom <= innerHeight;
    const r = ${axeResult.replace("return ", "")};
    return { ok: buttons <= 4 && label.includes("3 changed files") && tools.length === 5 && reach && r.ok, detail: JSON.stringify({ buttons, label, tools, reach, axe: r.detail }) };` },
  { name: "deleting a chat asks first and says what is lost", cfg: { axe: true }, body: axeScan + `
    ${toChat} const menu = async () => { __q("#chat-tools").click(); await __until(() => __q('[data-tool="delete"]')); __q('[data-tool="delete"]').click(); await __until(() => __q("#chat-delete")); };
    await menu(); const text = __q("#chat-delete").textContent, before = __count("delete_chat");
    await scan("delete dialog");
    __key(document.activeElement || document.body, "Escape"); await __until(() => !__q("#chat-delete")); await __sleep(150);
    const after = __count("delete_chat");
    await menu(); __q("#chat-delete-yes").click(); await __until(() => __count("delete_chat") === 1);
    const r = ${axeResult.replace("return ", "")};
    return { ok: text.includes("goes to the Trash") && before === 0 && after === 0 && __count("delete_chat") === 1 && r.ok, detail: JSON.stringify({ text, before, after, axe: r.detail }) };` },
  ...["Win32", "Linux x86_64"].map((platform) => ({ name: "where the core has no bin, a deleted chat is said to be gone for good: " + platform, cfg: { platform }, body: `
    ${toChat} __q("#chat-tools").click(); await __until(() => __q('[data-tool="delete"]')); __q('[data-tool="delete"]').click(); await __until(() => __q("#chat-delete"));
    const text = __q("#chat-delete").textContent; __q("#chat-delete-yes").click(); const told = await __until(() => document.body.textContent.includes("Chat deleted for good"));
    return { ok: text.includes("It is deleted for good") && !text.includes("Trash") && told, detail: JSON.stringify({ text, told }) };` })),
  { name: "renaming from the menu puts the focus in the title field", cfg: {}, body: `
    ${toChat} __q("#chat-tools").click(); await __until(() => __q('[data-tool="rename"]')); __q('[data-tool="rename"]').click();
    const ok = await __until(() => document.activeElement && document.activeElement.classList.contains("title-edit"), 2000);
    return { ok: !!ok, detail: "focus=" + (document.activeElement && (document.activeElement.id || document.activeElement.className)) };` },
  { name: "an empty chat centres the composer with three starter ideas; a chip fills the box, and the box docks after the first send", cfg: { chatCwd: "/demo", ideas: ["review", "pr", "tests"], width: 1280, height: 800 }, body: `
    ${toChat} __key(document.body, "n", true); await __until(() => __q("#new-chat-hero .starter-idea"));
    const chips = [...document.querySelectorAll("#new-chat-hero .starter-idea")], c = __q("#chat").getBoundingClientRect(), b = __q("#chat-input").getBoundingClientRect();
    // the hero and the box sit together in the middle: the group (hero top to box bottom) is centred
    const h = __q("#new-chat-hero").getBoundingClientRect(), centred = Math.abs((h.top + b.bottom) / 2 - (c.top + c.bottom) / 2) <= c.height * 0.1;
    const call = __calls.find((x) => x.cmd === "starter_ideas");
    chips[0].click(); await __sleep(150);
    const filled = __q("#chat-input").value, focus = document.activeElement === __q("#chat-input"), notSent = __count("send_chat") === 0;
    __key(__q("#chat-input"), "Enter"); await __until(() => !__q("#new-chat-hero"), 3000); await __sleep(150);
    const c2 = __q("#chat").getBoundingClientRect(), b2 = __q("#chat-input").getBoundingClientRect(), docked = c2.bottom - b2.bottom <= 80;
    return { ok: chips.length === 3 && chips[0].querySelector(".idea-label").textContent === "Review my changes" && centred && !!call && call.args.cwd === "/demo"
               && filled === "Review my uncommitted changes" && focus && notSent && docked,
             detail: JSON.stringify({ n: chips.length, first: chips[0] && chips[0].textContent, centred, call: call && call.args, filled, focus, notSent, gap: c2.bottom - b2.bottom, chat: [c.top, c.bottom], input: [b.top, b.bottom], th: (() => { const r = __q("#chat-thread"); return r ? [Math.round(r.getBoundingClientRect().top), Math.round(r.getBoundingClientRect().bottom)] : null })() }) };` },
  { name: "starter ideas fall back to three fixed ones", cfg: { chatCwd: "/demo" }, body: `
    ${toChat} __key(document.body, "n", true); await __until(() => __q("#new-chat-hero .starter-idea"));
    const texts = [...document.querySelectorAll("#new-chat-hero .idea-label")].map((x) => x.textContent);
    return { ok: texts.join("|") === "Explain this project|Fix failing tests|Review my changes", detail: JSON.stringify(texts) };` },
  { name: "the starter ideas fit a 1280x800 window", cfg: { chatCwd: "/demo", ideas: ["review", "pr", "tests"], width: 1280, height: 800 }, body: `
    ${toChat} __key(document.body, "n", true); await __until(() => __q("#new-chat-hero .starter-idea"));
    const row = __q('#new-chat-hero [role="list"]'), fits = row.scrollWidth <= row.clientWidth;
    return { ok: fits, detail: JSON.stringify({ sw: row.scrollWidth, cw: row.clientWidth }) };` },
  { name: "⌘F on a run view highlights a word from the plan and Enter moves to the next hit", cfg: { features: [
      { id: "f1", description: "parse the config", status: "validating", checks: [] }, { id: "f2", description: "load the config", status: "pending", checks: [] }] }, body: `
    ${runA} const both = document.body.textContent.includes("parse the config") && document.body.textContent.includes("load the config");
    __key(document.body, "f", true); await __until(() => __q("#find-bar input"));
    __set(__q("#find-bar input"), "config"); const c1 = await __until(() => (__q("#find-count") || {}).textContent === "1 of 2");
    const size = CSS.highlights.get("find") ? CSS.highlights.get("find").size : 0;
    __key(__q("#find-bar input"), "Enter"); const c2 = await __until(() => __q("#find-count").textContent === "2 of 2");
    __key(__q("#find-bar input"), "Escape"); const closed = await __until(() => !__q("#find-bar"));
    const cleared = !CSS.highlights.get("find");
    return { ok: both && c1 && size === 2 && c2 && closed && cleared, detail: JSON.stringify({ both, c1, size, c2, closed, cleared, count: (__q("#find-count") || {}).textContent }) };` },
  { name: "⌘F in the inbox and a PR finds only that page's text", cfg: { inbox: INBOX, features: [
      { id: "f1", description: "parse the config", status: "validating", checks: [] }] }, body: `
    ${runA} __key(document.body, "i", true); await __until(() => __q(".inbox-item"));
    __key(document.body, "f", true); await __until(() => __q("#find-bar input"));
    __set(__q("#find-bar input"), "waiting"); const some = await __until(() => /^1 of \\d+$/.test((__q("#find-count") || {}).textContent));
    __set(__q("#find-bar input"), "config"); const none = await __until(() => __q("#find-count").textContent === "No matches");
    __q('.mtab[data-mode="reviews"]').click(); const closed = await __until(() => !__q("#find-bar"));
    __key(document.body, "f", true); const again = await __until(() => __q("#find-bar input"));
    return { ok: some && none && closed && !!again, detail: JSON.stringify({ some, none, closed, again: !!again, count: (__q("#find-count") || {}).textContent }) };` },
  { name: "a tool image loads only when scrolled into view", cfg: { chatLines: 80, chatHead: [
      { event: "tool_call", id: "toolu_1", name: "Read", detail: "shot.png" },
      { event: "tool_result", id: "toolu_1", ok: true, output: "", images: ["/h/.practorum/chats/c1/images/toolu_1-0.png"] }] }, body: `
    ${toChat} const th = __q("#chat-thread"); await __sleep(300);
    const before = __count("read_image");
    __scrollTo(th, 0); const img = await __until(() => __q('.tool-images img[src^="data:image/png"]'), 3000);
    const calls = __calls.filter((x) => x.cmd === "read_image").map((x) => x.args);
    return { ok: before === 0 && !!img && calls.length === 1 && calls[0].root === "/h/.practorum/chats/c1/images" && calls[0].path === "toolu_1-0.png",
             detail: JSON.stringify({ before, img: !!img, calls }) };` },
  { name: "a finished turn shows its deliverables with Reveal", cfg: { chatCwd: "/demo", chatTail: [
      { event: "user", text: "write the report" },
      { event: "tool_call", id: "w1", name: "Write", diff: { path: "/demo/docs/report.md", old: "", new: "x" }, ok: true },
      { event: "tool_call", id: "e2", name: "Edit", diff: { path: "src/a.ts", old: "a", new: "b" }, ok: true },
      { event: "tool_call", id: "e3", name: "Edit", diff: { path: "src/b.ts", old: "a", new: "b" } }, { event: "tool_result", id: "e3", ok: false, output: "no" },
      { event: "agent_message", text: "Written." }, { event: "turn_done" },
      { event: "user", text: "and test" }, { event: "tool_call", id: "b1", name: "Bash", detail: "npm test", ok: true }, { event: "agent_message", text: "ok" }, { event: "turn_done" }] }, body: `
    ${toChat} await __until(() => __q("#chat-thread .e-deliverables"));
    const cards = document.querySelectorAll("#chat-thread .e-deliverables"), text = cards[0] ? cards[0].textContent : "";
    const row = [...document.querySelectorAll(".deliverable")].find((r) => r.textContent.includes("docs/report.md"));
    row.querySelector('[data-act="reveal"]').click(); await __until(() => __count("reveal_file") === 1);
    row.querySelector('[data-act="open"]').click(); await __until(() => __count("open_file") === 1);
    const rv = __calls.find((x) => x.cmd === "reveal_file").args, op = __calls.find((x) => x.cmd === "open_file").args;
    row.querySelector('[data-act="open-panel"]').click(); await __until(() => (__q("#preview-path") || {}).textContent === "docs/report.md");
    return { ok: cards.length === 1 && text.includes("docs/report.md") && text.includes("src/a.ts") && !text.includes("src/b.ts")
               && rv.root === "/demo" && rv.path === "docs/report.md" && op.root === "/demo" && op.path === "docs/report.md"
               && (__q("#preview-path") || {}).textContent === "docs/report.md",
             detail: JSON.stringify({ n: cards.length, text, rv, op, pv: (__q("#preview-path") || {}).textContent }) };` },
  { name: "a path in a reply opens the Files panel and a localhost link opens the Browser panel", cfg: { chatCwd: "/demo", chatTail: [{ event: "agent_message",
      text: "See `src/lib/util.ts:12`, `/demo/README.md` and `/etc/hosts`; open [the app](http://localhost:5173/), [docs](https://example.com) or `C:\\x\\y.ts`; `os.path` is code. Also http://localhost:5174/x" }] }, body: `
    ${toChat} navigator.clipboard.writeText = async (t) => { window.__clip = t; };
    await __until(() => __q('.ref-link[data-path="src/lib/util.ts"]'));
    __q('.ref-link[data-path="src/lib/util.ts"]').click();
    await __until(() => __q('#side-panel[data-panel="files"]') && (__q("#preview-path") || {}).textContent === "src/lib/util.ts");
    const read1 = __calls.some((x) => x.cmd === "read_file" && x.args.root === "/demo" && x.args.path === "src/lib/util.ts");
    __q('.ref-link[data-path="/demo/README.md"]').click(); await __until(() => (__q("#preview-path") || {}).textContent === "README.md");
    const readme = (__q("#preview-path") || {}).textContent;
    __q('.ref-link[data-path="/etc/hosts"]').click(); await __sleep(200);
    const outside = !__calls.some((x) => x.cmd === "read_file" && String(x.args.path).startsWith("/"));
    __q('.ref-link[data-url^="http://localhost:5173"]').click();
    await __until(() => __q('#side-panel[data-panel="browser"]') && __q("#browser-frame"));
    const frame = __q("#browser-frame").getAttribute("src"), notOpened = __opened.length === 0;
    const bare = !!__q('.ref-link[data-url^="http://localhost:5174"]');
    [...document.querySelectorAll("#chat-thread a")].find((a) => a.textContent === "docs").click(); await __sleep(100);
    const docs = __opened.includes("https://example.com/") || __opened.includes("https://example.com");
    const noRef = !document.querySelector('.ref-link[data-path*="C:"]') && ![...document.querySelectorAll(".ref-link")].some((x) => x.textContent === "os.path");
    __q('.ref-link[data-path="src/lib/util.ts"]').parentElement.querySelector(".ref-menu").click();
    await __until(() => [...document.querySelectorAll('[role="menuitem"]')].some((x) => x.textContent.includes("Show in Finder")));
    [...document.querySelectorAll('[role="menuitem"]')].find((x) => x.textContent.includes("Show in Finder")).click();
    await __until(() => __count("reveal_file") === 1);
    const rv = __calls.find((x) => x.cmd === "reveal_file").args;
    __q('.ref-link[data-url^="http://localhost:5173"]').parentElement.querySelector(".ref-menu").click();
    await __until(() => [...document.querySelectorAll('[role="menuitem"]')].some((x) => x.textContent.includes("Copy link")));
    [...document.querySelectorAll('[role="menuitem"]')].find((x) => x.textContent.includes("Copy link")).click(); await __sleep(100);
    return { ok: read1 && readme === "README.md" && outside && frame === "http://localhost:5173/" && notOpened && bare && docs && noRef
               && rv.root === "/demo" && rv.path === "src/lib/util.ts" && window.__clip === "http://localhost:5173/",
             detail: JSON.stringify({ read1, readme, outside, frame, notOpened, bare, docs, noRef, rv, clip: window.__clip }) };` },
  { name: "tool calls nest under the todo step in progress", cfg: { chatTail: [
      { event: "user", text: "build the parser" },
      { event: "tool_call", id: "t1", name: "TodoWrite", todos: [{ text: "Write the parser", status: "in_progress" }, { text: "Add tests", status: "pending" }], ok: true },
      { event: "tool_call", id: "b1", name: "Bash", detail: "mkdir p", ok: true }, { event: "tool_call", id: "e1", name: "Edit", detail: "p/a.ts", ok: true },
      { event: "tool_call", id: "t2", name: "TodoWrite", todos: [{ text: "Write the parser", status: "completed" }, { text: "Add tests", status: "in_progress" }], ok: true },
      { event: "tool_call", id: "b2", name: "Bash", detail: "npm test", ok: true }, { event: "agent_message", text: "Tests pass." },
      { event: "tool_call", id: "t3", name: "TodoWrite", todos: [{ text: "Write the parser", status: "completed" }, { text: "Add tests", status: "completed" }], ok: true },
      { event: "agent_message", text: "Done." }] }, body: `
    ${toChat} await __until(() => document.querySelectorAll("#chat-thread .e-step").length === 2);
    const [a, b] = document.querySelectorAll("#chat-thread .e-step");
    const done = [...document.querySelectorAll("#chat-thread .msg.agent")].find((x) => x.textContent.includes("Done."));
    return { ok: !!a && a.textContent.includes("Write the parser") && a.querySelectorAll(".e-tool_call").length === 2
               && b.querySelectorAll(".e-tool_call").length === 1 && b.textContent.includes("Tests pass.") && !!done && !done.closest(".e-step"),
             detail: JSON.stringify({ n: document.querySelectorAll(".e-step").length, a: a && a.textContent.slice(0, 80), b: b && b.textContent.slice(0, 80) }) };` },
  { name: "a todo list with no step in progress nests nothing", cfg: { chatTail: [
      { event: "user", text: "go" }, { event: "tool_call", id: "t1", name: "TodoWrite", todos: [{ text: "A", status: "completed" }, { text: "B", status: "pending" }], ok: true },
      { event: "tool_call", id: "b1", name: "Shell", detail: "ls", ok: true }] }, body: `
    ${toChat} await __until(() => document.querySelectorAll("#chat-thread .e-tool_call").length === 2);
    return { ok: !__q("#chat-thread .e-step"), detail: "steps=" + document.querySelectorAll(".e-step").length };` },
  { name: "a running turn shows the activity line and finished reads collapse into one row", cfg: { chatRunning: true, chatTail: [
      { event: "user", text: "look around" },
      ...[1, 2, 3, 4].flatMap((i) => [{ event: "tool_call", id: "r" + i, name: "Read", detail: "src/f" + i + ".ts" }, { event: "tool_result", id: "r" + i, ok: true, output: "x" }]),
      ...[1, 2].flatMap((i) => [{ event: "tool_call", id: "g" + i, name: "Grep", detail: "needle" + i }, { event: "tool_result", id: "g" + i, ok: true, output: "a:1" }]),
      { event: "tool_call", id: "b1", name: "Bash", detail: "npm test", status: "running" }] }, body: `
    ${toChat} const g = await __until(() => __q("#chat-thread .e-group"));
    const groups = document.querySelectorAll("#chat-thread .e-group").length, label = g ? __q("#chat-thread .e-group").textContent : "";
    const outside = [...document.querySelectorAll("#chat-thread .e-tool_call")].filter((x) => !x.closest(".e-group")).map((x) => x.textContent);
    __q("#chat-thread .e-group button").click(); await __until(() => __q("#chat-thread .e-group").querySelectorAll(".e-tool_call").length === 6);
    const inside = __q("#chat-thread .e-group").querySelectorAll(".e-tool_call").length, act = (__q("#chat-activity") || {}).textContent || "";
    return { ok: groups === 1 && label.includes("Explored 4 files, 2 searches") && outside.length === 1 && outside[0].includes("npm test") && inside === 6
               && act.includes("2 searches") && act.includes("4 files read") && act.includes("1 command") && act.includes("npm test"),
             detail: JSON.stringify({ groups, label, outside, inside, act }) };` },
  { name: "a lone read stays its own row and a finished chat has no activity line", cfg: { chatTail: [
      { event: "user", text: "q" }, { event: "tool_call", id: "r1", name: "Read", detail: "a.ts" }, { event: "tool_result", id: "r1", ok: true, output: "x" },
      { event: "agent_message", text: "ok" }, { event: "tool_call", id: "r2", name: "Read", detail: "b.ts" }, { event: "tool_result", id: "r2", ok: true, output: "y" }] }, body: `
    ${toChat} await __until(() => document.querySelectorAll("#chat-thread .e-tool_call").length === 2);
    return { ok: !__q("#chat-thread .e-group") && !__q("#chat-activity"), detail: "groups=" + document.querySelectorAll(".e-group").length };` },
  { name: "three thousand tool calls render quickly", cfg: { chatTail: Array.from({ length: 1500 }, (_, i) => [
      { event: "tool_call", id: "t" + i, name: i % 3 ? "Read" : "Grep", detail: "f" + i }, { event: "tool_result", id: "t" + i, ok: true, output: "o" }]).flat() }, body: `
    const t0 = performance.now(); ${toChat} await __until(() => __q("#chat-thread .e-group"), 5000);
    const ms = performance.now() - t0;
    return { ok: !!__q("#chat-thread .e-group") && ms < 1500, detail: "ms=" + Math.round(ms) };` },
  { name: "a grep with exit 1 and no output shows no matches", cfg: { chatTail: [
      { event: "tool_call", id: "s1", name: "Bash", detail: "rg -n foo src && ls", searches: [{ cmd: "rg", pattern: "foo", path: "src" }, { cmd: "ls" }] },
      { event: "tool_result", id: "s1", ok: true, output: "src/a.ts:1:foo" },
      { event: "tool_call", id: "s2", name: "Shell", searches: [{ cmd: "grep", pattern: "zzz" }], ok: false, output: "" }] }, body: `
    ${toChat} await __until(() => __q("#chat-thread .e-group"));   // two finished searches fold into one group: open it
    __q("#chat-thread .e-group button").click(); await __until(() => document.querySelectorAll("#chat-thread .e-tool_call").length === 2);
    const [a, b] = document.querySelectorAll("#chat-thread .e-tool_call");
    const lines = a.querySelectorAll(".search-line").length, at = a.textContent, bt = b.textContent;
    return { ok: lines === 2 && at.includes("foo") && at.includes("in src") && bt.includes("No matches") && !at.includes("rg -n foo src && ls"),
             detail: JSON.stringify({ lines, at, bt }) };` },
  { name: "a model change shows as a divider and a retry shows as a live line until the next record", cfg: { chatRunning: true, chatTail: [
      { event: "notice", kind: "model", model: "claude-opus-5", text: "x" }, { event: "notice", kind: "retry", attempt: 2, max: 10, text: "x" }] }, body: `
    ${toChat} const r = await __until(() => __q("#chat-retry"));
    const divider = [...document.querySelectorAll("#chat-thread .e-notice")].some((n) => n.textContent.includes("Model changed to claude-opus-5"));
    const line = r ? __q("#chat-retry").textContent : "", noAttempt = ![...document.querySelectorAll("#chat-thread .e-notice")].some((n) => n.textContent.includes("attempt"));
    __chats.c1.messages.push({ event: "agent_message", text: "ok" });
    const gone = await __until(() => !__q("#chat-retry"), 3000);
    return { ok: divider && line.includes("2") && line.includes("10") && noAttempt && gone, detail: JSON.stringify({ divider, line, noAttempt, gone }) };` },
  { name: "a usage limit shows a banner with its reset time", cfg: { chatTail: LIMIT_TAIL }, body: `
    ${toChat} const b = await __until(() => __q('#chat-banner[data-kind="limit"]'));
    const said = b ? __q("#chat-banner").textContent : "", when = new Date(LIMIT_RESET * 1000).toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" });
    const inThread = [...document.querySelectorAll("#chat-thread .e-notice")].some((n) => n.textContent.includes("Usage limit"));
    __q(".banner-at-reset").click(); await __until(() => __count("start_loop") === 1);
    const a = (__calls.find((x) => x.cmd === "start_loop") || { args: {} }).args;
    return { ok: !!b && said.includes(when) && !inThread && a.prompt === "build it" && a.max === 1 && a.at === LIMIT_RESET,
             detail: JSON.stringify({ said, when, inThread, a }) };`.replaceAll("LIMIT_RESET", String(LIMIT_RESET)) },
  { name: "a signed-out chat shows Sign in and Resend; Resend sends the last message", cfg: { chatTail: AUTH_TAIL }, body: `
    ${toChat} const b = await __until(() => __q('#chat-banner[data-kind="auth"]'));
    const said = b ? __q("#chat-banner").textContent : "";
    __q(".banner-signin").click(); const toast = !!(await __until(() => document.body.textContent.includes("claude auth login"), 3000));
    __q(".banner-resend").click(); await __until(() => __count("send_chat") === 1);
    const sent = (__calls.find((x) => x.cmd === "send_chat") || { args: {} }).args.message;
    return { ok: said.includes("Claude Code") && toast && sent === "build it", detail: JSON.stringify({ said, toast, sent }) };` },
  ...["light", "dark"].map((theme) => ({ name: "no serious accessibility problems in the chat banners, " + theme, cfg: { chatTail: LIMIT_TAIL, axe: true, settings: { theme } }, body: axeScan + `
    ${toChat} await __until(() => __q("#chat-banner")); await scan("limit banner");
    ` + axeResult })),
  { name: "reasoning is folded by default and expands on click", cfg: { chatTail: [
      { event: "reasoning", text: "Look at a.ts\nthen b.ts", ms: 2781 }, { event: "reasoning", text: "Then test" }, { event: "agent_message", text: "done" }] }, body: `
    ${toChat} await __until(() => __q(".e-reasoning"));
    const rows = document.querySelectorAll(".e-reasoning"), r = rows[0], b = r.querySelector("button");
    const folded = b.getAttribute("aria-expanded"), t0 = r.textContent;
    b.click(); await __until(() => r.querySelector("button").getAttribute("aria-expanded") === "true");
    const t1 = r.textContent;
    return { ok: rows.length === 1 && folded === "false" && t0.includes("Thought for 3 s") && t0.includes("Look at a.ts") && !t0.includes("then b.ts") && !t0.includes("Then test")
               && t1.includes("then b.ts") && t1.includes("Then test"), detail: JSON.stringify({ n: rows.length, folded, t0, t1 }) };` },
  { name: "a running reply shows its live tail before the turn ends", cfg: { chatRunning: true, chatLiveTail: "## Plan\n\nFirst **bold** step.\n\nhalf a sen" }, body: `
    ${toChat} const lt = await __until(() => __q(".live-tail"));
    const h2 = (__q(".live-tail h3") || {}).textContent   /* ## renders as h3 in replies */, strong = (__q(".live-tail strong") || {}).textContent;
    const rest = __q(".live-tail .tail-rest"), restText = rest && rest.textContent, restKids = rest ? rest.children.length : -1;
    window.__tail = "Intro.\\n\\n\u0060\u0060\u0060js\\nconst a = 1\\n";
    await __until(() => __q(".live-tail .tail-rest") && __q(".live-tail .tail-rest").textContent.startsWith("\u0060\u0060\u0060js"), 3000);
    const fenceRest = __q(".live-tail .tail-rest").textContent, pre = !!__q(".live-tail pre"), intro = (__q(".live-tail p") || {}).textContent;
    window.__tail = ""; const gone = await __until(() => !__q(".live-tail"), 3000);
    return { ok: !!lt && h2 === "Plan" && strong === "bold" && restText === "half a sen" && restKids === 0
               && fenceRest.startsWith("\u0060\u0060\u0060js") && !pre && intro === "Intro." && gone,
             detail: JSON.stringify({ h2, strong, restText, restKids, fenceRest, pre, intro, gone }) };` },
  { name: "a chat poll asks only for new records and keeps the thread's nodes", cfg: { chatRunning: true, chatLines: 20 }, body: `
    ${toChat} const th = await __until(() => __q("#chat-thread")) && __q("#chat-thread"); const first = th.firstChild;
    await __sleep(1400);
    const reads = __calls.filter((x) => x.cmd === "read_chat" && x.args.id === "c1").map((x) => x.args), last = reads[reads.length - 1];
    return { ok: reads.length > 1 && reads[0].msgFrom == null && last.msgGen === 1 && last.msgFrom === 21 && th.firstChild === first && th.children.length === 21,
             detail: JSON.stringify({ n: reads.length, first: reads[0], last, kids: th.children.length, same: th.firstChild === first }) };` },
  { name: "a new install starts chats at Safe commands", cfg: {}, body: `
    ${toChat} await __until(() => __q("#chat-auto"));
    const shown = __q("#chat-auto").textContent, saved = JSON.parse(localStorage.getItem("practorum.settings") || "{}");
    __q('.mtab[data-mode="settings"]').click(); await __sleep(100); __q('[data-tab="chats"]').click(); await __until(() => __q("#chat-claude-code-auto"));
    const inSettings = __q("#chat-claude-code-auto").textContent;
    return { ok: shown.includes("Safe commands") && inSettings.includes("Safe commands") && saved.chatDefaultSet === true && !(saved.chat && saved.chat["claude-code"] && saved.chat["claude-code"].autonomy),
             detail: JSON.stringify({ shown, inSettings, saved }) };` },
  { name: "an existing install keeps chats at Full access", cfg: { settings: { theme: "dark" } }, body: `
    ${toChat} await __until(() => __q("#chat-auto"));
    const shown = __q("#chat-auto").textContent, saved = JSON.parse(localStorage.getItem("practorum.settings") || "{}");
    return { ok: shown.includes("Full access") && saved.chatDefaultSet === true && saved.chat["claude-code"].autonomy === "high" && saved.chat.codex.autonomy === "high",
             detail: JSON.stringify({ shown, saved }) };` },
  { name: "a dialog taller than the window scrolls and keeps its title in view; the backdrop dims without blur", cfg: { width: 1400, height: 600 }, body: `
    __key(document.body, "/", true); const d = await __until(() => __q("#shortcuts"));
    await __sleep(300);
    const r = __q("#shortcuts").getBoundingClientRect(), el = __q("#shortcuts-list");   // the list scrolls under the title and the filter
    const overlay = [...document.querySelectorAll("[data-slot=dialog-overlay], .fixed.inset-0")].find((x) => x !== el && !el.contains(x));
    const blur = overlay ? getComputedStyle(overlay).backdropFilter : "no overlay";
    return { ok: !!d && r.top >= 0 && r.bottom <= innerHeight && el.scrollHeight > el.clientHeight && (blur === "none" || blur === ""),
             detail: JSON.stringify({ top: r.top, bottom: r.bottom, h: innerHeight, sh: el.scrollHeight, ch: el.clientHeight, blur }) };` },
  { name: "removing an automation asks first and says what is lost", cfg: { autos: AUTOS }, body: `
    ${toAutos}
    const menu = async () => { __q('.auto-row[data-name="nightly"] .auto-menu').click(); await __until(() => __q('[data-action="remove"]')); __q('[data-action="remove"]').click(); };
    await menu(); const dlg = await __until(() => __q("#auto-remove")); const text = dlg ? __q("#auto-remove").textContent : "";
    const before = __count("delete_automation");
    __key(document.activeElement || document.body, "Escape"); await __until(() => !__q("#auto-remove")); await __sleep(100);
    const afterCancel = __count("delete_automation");
    await menu(); await __until(() => __q("#auto-remove-yes")); __q("#auto-remove-yes").click(); await __until(() => __count("delete_automation") > 0);
    const c = __calls.find((x) => x.cmd === "delete_automation");
    return { ok: !!dlg && text.includes("nightly") && text.includes("notes") && text.includes("history") && before === 0 && afterCancel === 0
               && __count("delete_automation") === 1 && c.args.name === "nightly",
             detail: JSON.stringify({ dlg: !!dlg, text, before, afterCancel, n: __count("delete_automation") }) };` },
  { name: "a run's dashboard shows in a frame with every sandbox restriction: no scripts, no same origin", cfg: { autos: AUTOS,
      dashboardHtml: "<h1>Builds</h1><script>parent.__pwned = 1</script><form action='http://x.invalid/'><button>go</button></form>" }, body: `
    ${toAutos} __q('.auto-row[data-name="hook"] .auto-open').click(); await __until(() => __q('[data-tab="events"]'));
    const noTab = !__q('[data-tab="dashboard"]');   // the webhook has no dashboard
    __q('.auto-row[data-name="nightly"] .auto-open').click(); await __until(() => __q('[data-tab="dashboard"]'));
    __q('[data-tab="dashboard"]').click(); const f = await __until(() => __q("#auto-dashboard"));
    await new Promise((r) => { f.addEventListener("load", r, { once: true }); setTimeout(r, 1500); });
    return { ok: noTab && f.getAttribute("sandbox") === "" && f.srcdoc.includes("<h1>Builds</h1>") && f.contentDocument === null && window.__pwned === undefined && __csp === 0,
             detail: JSON.stringify({ noTab, sandbox: f.getAttribute("sandbox"), doc: f.contentDocument === null, pwned: window.__pwned, csp: __csp }) };` },
  { name: "a webhook keeps a payload filter and a cap; Rotate secret asks first", cfg: { autos: AUTOS }, body: PICK + `
    ${toAutos} __q("#auto-new").click(); await __until(() => __q("#auto-kind"));
    await pick("#auto-kind", "On a web request"); await __until(() => __q("#auto-filter-path"));
    __set(__q("#auto-filter-path"), "pull_request.base.ref"); await pick("#auto-filter-op", "contains"); __set(__q("#auto-filter-value"), "main"); __set(__q("#auto-per-hour"), "3");
    __set(__q("#auto-name"), "w1"); __set(__q("#auto-brief"), "do x");
    __q("#auto-add").click(); await __until(() => __calls.some((x) => x.cmd === "create_automation"));
    const c = __calls.find((x) => x.cmd === "create_automation");
    __q('.auto-row[data-name="hook"] .auto-open').click(); await __until(() => __q("#auto-rotate"));
    const said = __q("#auto-detail").textContent.includes("Runs only when action equals “opened”. At most 5 runs an hour.");
    __q("#auto-rotate").click(); await __until(() => __q("#auto-rotate-confirm"));
    const before = __count("rotate_automation_secret");
    __q("#auto-rotate-confirm").click(); await __until(() => __count("rotate_automation_secret") === 1);
    const r = __calls.find((x) => x.cmd === "rotate_automation_secret");
    return { ok: !!c && c.args.kind === "webhook" && c.args.extra["filter-path"] === "pull_request.base.ref" && c.args.extra["filter-op"] === "contains"
               && c.args.extra["filter-value"] === "main" && c.args.extra["per-hour"] === "3" && said && before === 0 && !!r && r.args.name === "hook",
             detail: JSON.stringify({ extra: c && c.args.extra, said, rotate: r && r.args }) };` },
  { name: "GitHub offers 13 events; a push event sends its branch", cfg: {}, body: PICK + `
    practorum.setRepo("/demo"); practorum.openAutos(); await __until(() => __q("#auto-kind"));
    await pick("#auto-kind", "On GitHub"); await __until(() => __q("#auto-event"));
    __q("#auto-event").click(); await __until(() => document.querySelectorAll('[role="option"]').length > 3);
    const texts = [...document.querySelectorAll('[role="option"]')].map((o) => o.textContent.trim());
    const n = ["A new issue", "An issue gets a label", "A new comment on an issue or PR", "An issue is closed", "A pull request is opened", "Your review is requested",
      "A review is submitted", "A review comment on code", "A pull request is merged", "CI fails", "A release is published", "A new discussion", "New commits on a branch"]
      .filter((t) => texts.includes(t)).length;
    [...document.querySelectorAll('[role="option"]')].find((o) => o.textContent.startsWith("New commits")).click();
    await __until(() => __q("#auto-branch")); __set(__q("#auto-branch"), "release"); __set(__q("#auto-name"), "g1"); __set(__q("#auto-brief"), "do x");
    const noLabel = !__q("#auto-label");
    __q("#auto-add").click(); await __until(() => __calls.some((x) => x.cmd === "create_automation"));
    const c = __calls.find((x) => x.cmd === "create_automation");
    return { ok: n === 13 && noLabel && !!c && c.args.event === "push" && c.args.extra.branch === "release" && c.args.ask === true,
             detail: JSON.stringify({ n, noLabel, args: c && c.args }) };` },
  { name: "Describe it drafts the automation into the form; nothing is saved until Add", cfg: {}, body: `
    practorum.setRepo("/demo"); __q('.mtab[data-mode="automations"]').click(); await __until(() => __q("#auto-describe"));
    __q("#auto-describe").click(); await __until(() => __q("#auto-describe-text"));
    __set(__q("#auto-describe-text"), "every weekday at 9 summarize the open PRs"); __q("#auto-describe-go").click();
    await __until(() => __q("#auto-name") && __q("#auto-name").value === "pr-digest");
    const call = __calls.find((x) => x.cmd === "automation_agent");
    const sched = __q("#auto-schedule").value, brief = __q("#auto-brief").value, ask = __sw("#auto-ask"), saved = __count("create_automation");
    return { ok: !!call && call.args.action === "draft" && call.args.repo === "/demo" && sched === "every weekday at 9" && brief.startsWith("Summarize") && ask === "true" && saved === 0,
             detail: JSON.stringify({ call: call && call.args, sched, brief, ask, saved }) };` },
  { name: "Duplicate opens a copy in the form; Review and improve shows a diff and Accept fills the Config form", cfg: { autos: AUTOS }, body: `
    ${toAutos}
    __q('.auto-row[data-name="nightly"] .auto-menu').click(); await __until(() => __q('[data-action="copy"]')); __q('[data-action="copy"]').click();
    await __until(() => __q("#auto-name") && __q("#auto-name").value === "nightly-copy");
    const copy = !__q("#auto-name").disabled && __q("#auto-brief").value === "Check the build." && __q("#auto-cwd").value === "web";
    [...document.querySelectorAll("button")].find((b) => b.textContent === "Cancel").click(); await __until(() => !__q("#auto-name"));
    __q('.auto-row[data-name="nightly"] .auto-menu').click(); await __until(() => __q('[data-action="improve"]')); __q('[data-action="improve"]').click();
    await __until(() => __q("#auto-improve .diff-file")); const why = __q("#auto-improve-why").textContent;
    __q("#auto-improve-accept").click(); await __until(() => __q("#auto-proposed"));
    const brief = __q("#auto-brief").value, saved = __count("create_automation");
    __q("#auto-add").click(); await __until(() => __count("create_automation") === 1);
    const c = __calls.find((x) => x.cmd === "create_automation");
    return { ok: copy && why.includes("Two runs failed") && brief === "Check the build.\\nStop when it is green." && saved === 0 && c.args.name === "nightly"
               && c.args.brief === "Check the build.\\nStop when it is green." && c.args.extra.description === "Build check",
             detail: JSON.stringify({ copy, why, brief, saved, args: c && c.args }) };` },
  { name: "a failing automation's Inbox item opens it; health settings are saved", cfg: { autos: AUTOS,
      inbox: [{ id: "automation:nightly:2026-12-12T09:00:00Z:degraded", kind: "automation", project: "demo", title: "nightly is failing: 2 failed runs in a row", time: 1, seen: false, automation: "nightly" }] }, body: `
    practorum.setRepo("/demo"); __q('.mtab[data-mode="inbox"]').click(); await __until(() => __q('.inbox-item[data-kind="automation"] .inbox-open'));
    const label = __q('.inbox-item[data-kind="automation"]').textContent;
    __q('.inbox-item[data-kind="automation"] .inbox-open').click(); const opened = await __until(() => __q("#auto-health-note"));
    const autos = __q('.mtab[data-mode="automations"]').getAttribute("aria-pressed");
    await __key(document.activeElement || document.body, "Escape"); await __until(() => !__q("#auto-detail"));
    __q("#auto-more").click(); await __until(() => __q('[data-action="health"]')); __q('[data-action="health"]').click();
    await __until(() => __q("#health-degraded") && __q("#health-degraded").value === "2");
    __set(__q("#health-degraded"), "3"); __set(__q("#health-pause"), "6"); __q("#health-save").click();
    await __until(() => __calls.some((x) => x.cmd === "automation_health" && x.args.degradedAfter !== undefined));
    const h = __calls.find((x) => x.cmd === "automation_health" && x.args.degradedAfter !== undefined);
    return { ok: label.includes("Automation failing") && !!opened && autos === "true" && h.args.degradedAfter === 3 && h.args.pauseAfter === 6,
             detail: JSON.stringify({ label, opened: !!opened, autos, h: h && h.args }) };` },
  { name: "an automation a chat proposes opens in the form, asks first, and is never saved by itself", cfg: { autos: AUTOS, chatTail: PROPOSALS }, body: `
    practorum.setRepo("/demo"); __q('.mtab[data-mode="chat"]').click(); await __until(() => __q("#chatlist .run")); __q("#chatlist .run").click();
    await __until(() => document.querySelectorAll(".e-proposal").length === 2);
    const card = __q(".e-proposal").textContent;
    __q(".e-proposal .proposal-review").click(); await __until(() => __q("#auto-name") && __q("#auto-name").value === "nightly-tests");
    const sched = __q("#auto-schedule").value, ask = __sw("#auto-ask"), brief = __q("#auto-brief").value;
    [...document.querySelectorAll("button")].find((b) => b.textContent === "Cancel").click(); await __until(() => !__q("#auto-name"));
    __q('.mtab[data-mode="chat"]').click(); await __until(() => document.querySelectorAll(".e-proposal").length === 2);
    document.querySelectorAll(".e-proposal .proposal-review")[1].click(); await __until(() => __q("#auto-proposed"));
    const edit = __q("#auto-name").value === "nightly" && __q("#auto-name").disabled && __q("#auto-brief").value === "New brief from the chat" && __q("#auto-cwd").value === "web";
    return { ok: card.includes("not saved yet") && card.includes("every day at 7") && sched === "every day at 7" && ask === "true" && brief === "Run the tests" && edit
               && __count("create_automation") === 0, detail: JSON.stringify({ card, sched, ask, brief, edit }) };` },
  { name: "a CI workflow is shown as a diff first, then committed on a new branch", cfg: {}, body: PICK + `
    practorum.setRepo("/demo"); __q('.mtab[data-mode="automations"]').click(); await __until(() => __q("#auto-more"));
    __q("#auto-more").click(); await __until(() => __q('[data-action="ci"]')); __q('[data-action="ci"]').click(); await __until(() => __q("#ci-template"));
    await pick("#ci-template", "QA smoke"); await __until(() => __q("#ci-command"));
    const off = __q("#ci-install").disabled;
    __q("#ci-preview").click(); await __until(() => __q("#auto-ci .diff-file"));
    const cmd = await __until(() => __q("#ci-command").value === "npm ci && npm test");
    __q("#ci-install").click(); await __until(() => __calls.some((x) => x.cmd === "ci_workflow" && x.args.install));
    const i = __calls.find((x) => x.cmd === "ci_workflow" && x.args.install);
    return { ok: off && cmd && i.args.template === "qa-smoke" && i.args.repo === "/demo" && i.args.command === "npm ci && npm test",
             detail: JSON.stringify({ off, cmd, args: i && i.args }) };` },
  { name: "no serious accessibility problems in the automation tools, light", cfg: { autos: AUTOS, chatTail: PROPOSALS, axe: true, settings: { theme: "light" } }, body: axeAutos },
  { name: "no serious accessibility problems in the automation tools, dark", cfg: { autos: AUTOS, chatTail: PROPOSALS, axe: true, settings: { theme: "dark" } }, body: axeAutos },
  { name: "a waiting plan lists its user tests; results show under the stage", cfg: { ...PLAN,
      logTail: [{ event: "plan_ready", commands: [], user_tests: { "": ["open / and see the greeting"] } },
                { event: "user_test", milestone: "", ok: false, results: [{ scenario: "open / and see the greeting", ok: false, evidence: "got a 500" }] }] }, body: `
    ${runA} const listed = [...document.querySelectorAll("#approve-user-tests .user-test")].map((x) => x.textContent);
    const row = __q(".user-tests .utest"), text = row ? row.textContent : "";
    return { ok: JSON.stringify(listed) === '["•open / and see the greeting"]' && text.includes("Failed") && text.includes("got a 500") && row.dataset.ok === "false",
             detail: "listed=" + JSON.stringify(listed) + " result=" + text };` },
  { name: "the PR link stays visible in the run view", cfg: {}, body: `
    practorum.setRepo("/demo"); practorum.selectRun("/demo/.practorum/run-old"); await __sleep(400);
    __q("#open-pr").click(); await __sleep(300);
    const a = __q("#pr-link");
    return { ok: !!a && a.textContent.includes("example.test/pr/7"), detail: a ? a.textContent : "no #pr-link" };` },
  { name: "checks run in the normal desktop layout", cfg: {}, body: `
    return { ok: innerWidth === 1280 && innerHeight === 860, detail: innerWidth + "x" + innerHeight };` },
  { name: "the page loads with no content security policy violations", cfg: {}, body: `
    ${runA} __q('.mtab[data-mode="settings"]').click(); await __sleep(150);
    const atLoad = __csp; new Image().src = "http://csp-probe.invalid/x.png"; await __sleep(150);
    return { ok: atLoad === 0 && __csp === 1, detail: "at load=" + atLoad + " after one blocked probe=" + __csp };` },
  { name: "no native dropdowns anywhere", cfg: {}, body: `
    ${runA} __q("#new").click(); await __sleep(300); const inRun = document.querySelectorAll("select").length;
    __key(document.activeElement, "Escape"); await __sleep(300);
    __q('.mtab[data-mode="settings"]').click(); await __sleep(100); __q('[data-tab="engines"]').click(); await __sleep(100);
    const inSettings = document.querySelectorAll("select").length;
    ${toChat} const inChat = document.querySelectorAll("select").length;
    const combos = document.querySelectorAll('[role="combobox"]').length;
    const menu = !!__q('#chat-model[aria-haspopup="dialog"]');   // model and effort share one panel; autonomy is a custom select
    return { ok: inRun + inSettings + inChat === 0 && combos >= 1 && menu, detail: "native selects: new run=" + inRun + " settings=" + inSettings + " chat=" + inChat + " custom pickers=" + combos + " model menu=" + menu };` },
  { name: "a chat reply shows up even when the turn is slow to start", cfg: { replyDelay: 1500, turnMs: 600 }, body: `
    ${toChat} ${say("hello")} await __sleep(3600);
    const t = __q("#chat-thread").textContent;
    return { ok: t.includes("hello") && t.includes("reply") && !__q("#chat-stop"),
             detail: "thread ends with '" + t.slice(-12) + "' reads=" + __count("read_chat") };` },
  { name: "a turn that reports its start at once is followed to its end", cfg: { turnStart: true, replyDelay: 800, turnMs: 600 }, body: `
    ${toChat} ${say("hello")} await __sleep(300);
    const early = !!__q("#chat-stop") && __q("#chat-send").disabled; await __sleep(2300);
    const th = __q("#chat-thread");
    return { ok: early && th.children.length === 3 && th.textContent.includes("reply") && !__q("#chat-stop"),
             detail: "running at once=" + early + " nodes=" + th.children.length + " reads=" + __count("read_chat") };` },
  { name: "one poll chain per chat", cfg: { chatRunning: true }, body: `
    ${toChat} for (let i = 0; i < 3; i++) { __q("#chat-stop").click(); __q("#chatlist .run").click(); } await __sleep(300);
    const n = __count("read_chat"); await __sleep(3000);
    const d = __count("read_chat") - n;
    return { ok: d >= 4 && d <= 6, detail: "reads in 3 s=" + d };` },
  { name: "a late read of the previous chat does not replace the open chat", cfg: { readDelay: { c1: 600 } }, body: `
    __q('.mtab[data-mode="chat"]').click(); await __sleep(200);
    document.querySelectorAll("#chatlist .run")[0].click(); await __sleep(50);
    document.querySelectorAll("#chatlist .run")[1].click(); await __sleep(1000);
    const title = __q("#chat-title").textContent, t = __q("#chat-thread").textContent;
    return { ok: title === "chat two" && t.includes("second") && !t.includes("hi"), detail: "title=" + title + " thread=" + t };` },
  { name: "while a turn is pending or running messages queue up in order; they can be reordered, edited and removed", cfg: { replyDelay: 800, neverFinish: true }, body: `
    ${toChat} ${say("one")} await __sleep(100); ${say("two")} await __sleep(300); ${say("three")} await __sleep(100); ${say("four")}
    const texts = () => [...document.querySelectorAll("#chat-queued .queued")].map((x) => x.textContent);
    const first = await __until(() => texts().join() === "two,three,four") && __count("send_chat") === 1 && __q("#chat-input").value === "";
    __q('#chat-queued .queued [aria-label="Move down"]').click(); await __until(() => texts()[0] === "three");
    document.querySelectorAll('#chat-queued .queued [aria-label="Edit message"]')[2].click();
    const ed = await __until(() => __q('[aria-label="Edit the queued message"]'));
    __set(__q('[aria-label="Edit the queued message"]'), "four!"); await __sleep(20); __key(__q('[aria-label="Edit the queued message"]'), "Enter");
    await __until(() => texts()[2] === "four!");
    __q('#chat-queued .queued [aria-label="Remove from the queue"]').click(); await __until(() => texts().length === 2);
    return { ok: first && ed && texts().join() === "two,four!" && __count("send_chat") === 1,
             detail: JSON.stringify({ first, texts: texts(), sent: __count("send_chat") }) };` },
  { name: "a chat's queued messages and draft wait for it while another chat is open", cfg: { turnStart: true, neverFinish: true }, body: `
    ${toChat} ${say("one")} await __until(() => __q("#chat-stop")); ${say("two")}
    const texts = () => [...document.querySelectorAll("#chat-queued .queued")].map((x) => x.textContent);
    const queued = await __until(() => texts().join() === "two");
    __set(__q("#chat-input"), "half a thought"); await __sleep(20);
    __on["notification-open"]({ payload: { chat: "c2" } }); const away = await __until(() => (__q("#chat-title") || {}).textContent === "chat two" && texts().length === 0);
    const otherEmpty = __q("#chat-input").value === "";
    __on["notification-open"]({ payload: { chat: "c1" } });
    const back = await __until(() => (__q("#chat-title") || {}).textContent === "chat one" && texts().join() === "two" && __q("#chat-input").value === "half a thought");
    return { ok: queued && away && otherEmpty && back && __count("send_chat") === 1, detail: JSON.stringify({ queued, away, otherEmpty, back, texts: texts(), box: __q("#chat-input").value }) };` },
  { name: "a lead agent chat shows it only reads, locked, and sends off", cfg: { chatTrack: "w1" }, body: `
    ${toChat} await __until(() => __q("#chat-auto-locked"));
    const t = __q("#chat-auto"), locked = t.hasAttribute("disabled") || t.hasAttribute("data-disabled") || t.getAttribute("aria-disabled") === "true";
    const shown = t.textContent.includes("Read only"), described = t.getAttribute("aria-describedby") === "chat-auto-locked";
    dispatchEvent(new KeyboardEvent("keydown", { key: "p", metaKey: true, shiftKey: true, bubbles: true, cancelable: true })); await __sleep(100);
    ${say("plan it")} await __until(() => __count("send_chat") === 1);
    const sent = __calls.find((x) => x.cmd === "send_chat").args.autonomy;
    return { ok: locked && shown && described && sent === "off" && __q("#chat-auto").textContent.includes("Read only"), detail: JSON.stringify({ locked, shown, described, sent }) };` },
  { name: "a message's attachments show in the transcript, an image as a thumbnail", cfg: { chatTail: [
      { event: "user", text: "look at these", attachments: ["/c/attachments/shot.png", "/c/attachments/notes.txt"] }] }, body: `
    ${toChat} await __until(() => document.querySelectorAll(".msg.user .attachment").length === 2 && __q(".msg.user .attachment img"));
    const names = [...document.querySelectorAll(".msg.user .attachment")].map((a) => a.textContent.trim());
    const img = __q(".msg.user .attachment img"), read = __calls.filter((x) => x.cmd === "read_image").map((x) => x.args);
    return { ok: names.join() === "shot.png,notes.txt" && img.src.startsWith("data:image/") && img.alt === "shot.png"
               && read.length === 1 && read[0].root === "/c/attachments" && read[0].path === "shot.png", detail: JSON.stringify({ names, read }) };` },
  { name: "send now puts a queued message into the running claude turn; it leaves the queue once the agent took it", cfg: { turnStart: true, neverFinish: true }, body: `
    ${toChat} ${say("one")} await __until(() => __q("#chat-stop")); ${say("two")} ${say("three")}
    await __until(() => document.querySelectorAll("#chat-queued .queued").length === 2);
    __q("#chat-queued .send-now").click();
    await __until(() => __count("steer_chat") === 1);
    const st = __calls.find((x) => x.cmd === "steer_chat").args;
    const gone = await __until(() => document.querySelectorAll("#chat-queued .queued").length === 1, 5000);
    const shown = await __until(() => __q("#chat-thread").textContent.includes("Sent during the turn"));
    return { ok: st.id === "c1" && st.text === "two" && gone && shown && __count("send_chat") === 1 && __count("stop_chat") === 0,
             detail: JSON.stringify({ st, gone, shown, send: __count("send_chat") }) };` },
  { name: "send now in a codex chat stops the turn, then sends that message next", cfg: { turnStart: true, neverFinish: true }, body: `
    __q('.mtab[data-mode="chat"]').click(); await __sleep(200); document.querySelectorAll("#chatlist .run")[1].click(); await __until(() => __q("#chat-title") && __q("#chat-title").textContent === "chat two");
    ${say("one")} await __until(() => __q("#chat-stop")); ${say("two")} ${say("three")}
    await __until(() => document.querySelectorAll("#chat-queued .queued").length === 2);
    const label = document.querySelectorAll("#chat-queued .send-now")[1].getAttribute("aria-label");
    document.querySelectorAll("#chat-queued .send-now")[1].click();
    const sent = await __until(() => __count("send_chat") === 2, 6000);
    const last = __calls.filter((x) => x.cmd === "send_chat").pop().args;
    return { ok: sent && __count("stop_chat") === 1 && __count("steer_chat") === 0 && last.message === "three" && /stop/i.test(label),
             detail: JSON.stringify({ sent, stops: __count("stop_chat"), last: last.message, label }) };` },
  { name: "Stop asks first, and a second Esc or click stops; the setting turns the question off", cfg: { chatRunning: true }, body: `
    ${toChat} __q("#chat-stop").click(); await __sleep(100);
    const asked = __count("stop_chat") === 0 && __q("#chat-stop").textContent.includes("?");
    __key(document.body, "Escape"); const stopped = await __until(() => __count("stop_chat") === 1);
    __q('.mtab[data-mode="settings"]').click(); await __sleep(100); __q('[data-tab="chats"]').click(); await __until(() => __q("#set-confirm-stop"));
    __q("#set-confirm-stop").click(); await __sleep(50);
    const saved = JSON.parse(localStorage.getItem("practorum.settings")).confirmStop;
    ${toChat} await __until(() => __q("#chat-stop")); __q("#chat-stop").click(); const once = await __until(() => __count("stop_chat") === 2);
    return { ok: asked && stopped && saved === false && once, detail: JSON.stringify({ asked, stopped, saved, once }) };` },
  { name: "Esc Esc clears the box; Tab steps the reasoning level from High, and Esc then Tab leaves the box", cfg: {}, body: `
    ${toChat} const i = __q("#chat-input"); __set(i, "draft"); await __sleep(20);
    __key(i, "Escape"); __key(i, "Escape"); const cleared = await __until(() => i.value === "");
    const tab = new KeyboardEvent("keydown", { key: "Tab", bubbles: true, cancelable: true }); i.dispatchEvent(tab);
    const low = await __until(() => __q("#chat-model").textContent.includes("Extra high effort"));   // model and effort share one control
    __key(i, "Escape"); const out = new KeyboardEvent("keydown", { key: "Tab", bubbles: true, cancelable: true }); i.dispatchEvent(out); await __sleep(50);
    return { ok: cleared && tab.defaultPrevented && low && !out.defaultPrevented && __q("#chat-model").textContent.includes("Extra high effort"),
             detail: JSON.stringify({ cleared, cycled: tab.defaultPrevented, low, leaves: !out.defaultPrevented, effort: __q("#chat-model").textContent }) };` },
  { name: "a chat starts from the Settings defaults of its engine; spec mode uses its own model", cfg: { settings: { chat: { "claude-code": { autonomy: "low", effort: "high", model: "claude-haiku-5-5", specModel: "claude-opus-5-5" } } } }, body: `
    ${toChat} await __until(() => __q("#chat-auto").textContent.includes("Low")); ${say("a")}
    await __until(() => __count("send_chat") === 1); const a = __calls.find((x) => x.cmd === "send_chat").args;
    await __until(() => !__q("#chat-stop") && !__q("#chat-send").getAttribute("aria-label").includes("Queue"), 5000); await __until(() => __q("#chat-thread").textContent.includes("reply"), 5000);
    __q("#chat-spec").click(); await __sleep(50); ${say("b")}
    await __until(() => __count("send_chat") === 2, 6000); const b = __calls.filter((x) => x.cmd === "send_chat")[1].args;
    return { ok: a.autonomy === "low" && a.effort === "high" && a.model === "claude-haiku-5-5" && !a.spec && b.spec && b.model === "claude-opus-5-5",
             detail: JSON.stringify({ a: [a.autonomy, a.effort, a.model, a.spec], b: b && [b.model, b.spec] }) };` },
  { name: "⌥Space dictates: held it talks until released, a tap turns it on and the next tap off", cfg: { speech: true }, body: `
    ${toChat} const k = (type) => dispatchEvent(new KeyboardEvent(type, { code: "Space", key: " ", altKey: type === "keydown", bubbles: true, cancelable: true }));
    k("keydown"); const on = await __until(() => __q("#chat-mic").getAttribute("aria-pressed") === "true");
    await __sleep(500); k("keyup"); const off = await __until(() => __q("#chat-mic").getAttribute("aria-pressed") === "false");
    const said = __q("#chat-input").value;
    k("keydown"); k("keyup"); await __sleep(300); const stays = __q("#chat-mic").getAttribute("aria-pressed") === "true";
    k("keydown"); k("keyup"); const tapOff = await __until(() => __q("#chat-mic").getAttribute("aria-pressed") === "false");
    return { ok: on && off && said === "hello there." && stays && tapOff, detail: JSON.stringify({ on, off, said, stays, tapOff }) };` },
  { name: "⌥Space in the message box dictates, and its off switch holds there too", cfg: { speech: true }, body: `
    ${toChat} const box = __q("#chat-input"); box.focus();
    const k = (type) => box.dispatchEvent(new KeyboardEvent(type, { code: "Space", key: " ", altKey: type === "keydown", bubbles: true, cancelable: true }));
    k("keydown"); k("keyup"); const on = await __until(() => __q("#chat-mic").getAttribute("aria-pressed") === "true");
    k("keydown"); k("keyup"); await __until(() => __q("#chat-mic").getAttribute("aria-pressed") === "false");
    const s = JSON.parse(localStorage.getItem("practorum.settings") || "{}"); localStorage.setItem("practorum.settings", JSON.stringify({ ...s, shortcutsOff: ["dictate"] }));
    window.__rec = undefined; k("keydown"); k("keyup"); await __sleep(300);
    const off = __q("#chat-mic").getAttribute("aria-pressed") === "false" && window.__rec === undefined;
    return { ok: on && off, detail: JSON.stringify({ on, off }) };` },
  { name: "slash commands list your own commands and the engine's skills; they expand, /rename and /copy work", cfg: {
      commands: [{ name: "review", body: "Review $ARGUMENTS carefully.", description: "Review $ARGUMENTS carefully." }] }, body: `
    ${toChat} navigator.clipboard.writeText = async (t) => { window.__clip = t; };
    __set(__q("#chat-input"), "/"); await __until(() => __q("#slash-menu [data-cmd]"));
    const listed = [...document.querySelectorAll("#slash-menu [data-cmd]")].map((x) => x.dataset.cmd);
    __q('#slash-menu [data-cmd="review"]').click(); await __sleep(50); const inserted = __q("#chat-input").value;
    __set(__q("#chat-input"), "/review the parser"); await __sleep(20); __key(__q("#chat-input"), "Enter");
    await __until(() => __count("send_chat") === 1); const own = __calls.find((x) => x.cmd === "send_chat").args.message;
    await __until(() => __q("#chat-thread").textContent.includes("reply"), 5000);
    ${say("/writer make it short")} await __until(() => __count("send_chat") === 2, 5000); const skill = __calls.filter((x) => x.cmd === "send_chat")[1].args.message;
    ${say("/rename Better title")} await __until(() => __count("rename_chat") === 1); const ren = __calls.find((x) => x.cmd === "rename_chat").args.title;
    await __until(() => __q("#chat-thread").textContent.includes("reply"), 5000); ${say("/copy")} await __until(() => window.__clip); const clip = window.__clip;
    return { ok: listed.includes("review") && listed.includes("writer") && listed.includes("deploy") && listed.includes("lint") && !listed.includes("tables") && !listed.includes("quiet")
               && inserted === "/review " && own === "Review the parser carefully." && skill === "/writer make it short" && ren === "Better title" && clip === "reply",
             detail: JSON.stringify({ listed, inserted, own, skill, ren, clip }) };` },
  { name: "a codex chat is told to use a skill by name", cfg: {}, body: `
    __q('.mtab[data-mode="chat"]').click(); await __sleep(200); document.querySelectorAll("#chatlist .run")[1].click(); await __until(() => __q("#chat-title") && __q("#chat-title").textContent === "chat two");
    await __sleep(300); ${say("/tables x")} await __until(() => __count("send_chat") === 1);
    const m = __calls.find((x) => x.cmd === "send_chat").args.message;
    return { ok: m === "Use the tables skill.\\n\\nx", detail: JSON.stringify(m) };` },
  { name: "the session menu copies the session ID, folder and Markdown, and shows the details", cfg: { chatSession: "s-123", chatCwd: "/demo" }, body: `
    ${toChat} const got = []; navigator.clipboard.writeText = async (t) => { got.push(t); };
    for (const t of ["copy-session", "copy-folder", "copy-markdown"]) { __q("#chat-tools").click(); await __until(() => __q('[data-tool="copy"]')); __q('[data-tool="copy"]').click(); await __until(() => __q('[data-tool="' + t + '"]')); __q('[data-tool="' + t + '"]').click(); await __until(() => !__q('[role="menu"]')); }
    __q("#chat-tools").click(); await __until(() => __q('[data-tool="details"]')); __q('[data-tool="details"]').click(); await __until(() => __q("#details-dialog"));
    const sess = __q('#details-dialog [data-k="Agent session"]').textContent, folder = __q('#details-dialog [data-k="Folder"]').textContent;
    return { ok: got[0] === "s-123" && got[1] === "/demo" && got[2].startsWith("# chat one") && got[2].includes("**You:**\\n\\nhi") && sess === "s-123" && folder === "/demo",
             detail: JSON.stringify({ got, sess, folder }) };` },
  ...[[{}, "turn keys move focus between user turns and toggle a group"], [{ shortcutsOff: ["turn-next"] }, "a turned-off turn key is a letter for the message box"]].map(([settings, name]) => ({ name, cfg: { settings, chatTail: [
      { event: "user", text: "first ask" }, { event: "tool_call", id: "r1", name: "Read", detail: "a.ts" }, { event: "tool_result", id: "r1", ok: true, output: "a" },
      { event: "tool_call", id: "r2", name: "Read", detail: "b.ts" }, { event: "tool_result", id: "r2", ok: true, output: "b" }, { event: "agent_message", text: "one" },
      { event: "user", text: "second ask" }, { event: "tool_call", id: "r3", name: "Read", detail: "c.ts" }, { event: "tool_result", id: "r3", ok: true, output: "c" },
      { event: "tool_call", id: "r4", name: "Read", detail: "d.ts" }, { event: "tool_result", id: "r4", ok: true, output: "d" }, { event: "agent_message", text: "two" }, { event: "turn_done" }] }, body: `
    ${toChat} await __until(() => __q('[data-row="6"]')); const th = __q("#chat-thread"); th.focus(); __scrollTo(th, 0);
    const k = (key) => { __key(document.activeElement, key); return new Promise((r) => setTimeout(r, 120)); }, row = () => document.activeElement?.dataset?.row;
    if (${JSON.stringify(name)}.includes("turned-off")) { await k("j"); return { ok: document.activeElement === __q("#chat-input"), detail: "active=" + (document.activeElement?.id || document.activeElement?.tagName) }; }
    await k("j"); const a = row(); await k("j"); const b = row(); await k("k"); const c = row();
    await k("e"); const open2 = __q('[data-row="2"] .e-group button')?.getAttribute("aria-expanded"), open5 = __q('[data-row="5"] .e-group button')?.getAttribute("aria-expanded");
    await k("e"); const none = !__q('.e-group button[aria-expanded="true"]');
    return { ok: a === "1" && b === "4" && c === "1" && open2 === "true" && open5 === "false" && none, detail: JSON.stringify({ a, b, c, open2, open5, none }) };
  ` })),
  { name: "with a cached run list and a slow list_runs stub, the sidebar shows the cached rows before the answer", cfg: { listDelay: 1500,
      storage: { "practorum.cache.runs": JSON.stringify({ repo: "/demo", runs: [{ space: "/demo/.practorum/run-cached", status: "done", features: 1, modified: 1 }] }) } }, body: `
    practorum.setRepo("/demo"); const early = await __until(() => (__q("#runlist") || {}).textContent?.includes("run-cached"), 500);
    const busy = __q("#runlist") && __q("#runlist").getAttribute("aria-busy") === "true";
    await __until(() => (__q("#runlist") || {}).textContent?.includes("run-a"), 4000); await __sleep(100);
    const gone = !__q("#runlist").textContent.includes("run-cached"), idle = !__q("#runlist").hasAttribute("aria-busy");
    __q('.mtab[data-mode="chat"]').click(); await __until(() => localStorage.getItem("practorum.cache.chats"));   // the chat list loads in Chat
    const stored = JSON.parse(localStorage.getItem("practorum.cache.runs") || "{}"), chats = JSON.parse(localStorage.getItem("practorum.cache.chats") || "null");
    return { ok: !!early && busy && gone && idle && (stored.runs || []).some((r) => r.space.endsWith("run-a")) && Array.isArray(chats),
             detail: JSON.stringify({ early: !!early, busy, gone, idle, stored: (stored.runs || []).map((r) => r.space), chats: Array.isArray(chats) }) };
  ` },
  { name: "a hidden window gets a model recap after 10 minutes", cfg: { turnStart: true, turnMs: 1200, chatSession: "s1", settings: { modelRecap: true } }, body: `
    ${toChat} ${say("go")} Object.defineProperty(document, "hidden", { configurable: true, get: () => window.__hid });
    window.__hid = true; document.dispatchEvent(new Event("visibilitychange"));
    await __until(() => __q(".e-recap"), 5000); const real = Date.now; Date.now = () => real() + 11 * 60_000;
    window.__hid = false; document.dispatchEvent(new Event("visibilitychange"));
    await __until(() => __count("chat_tool") === 1); document.dispatchEvent(new Event("visibilitychange")); document.dispatchEvent(new Event("visibilitychange")); await __sleep(300);
    const calls = __calls.filter((x) => x.cmd === "chat_tool"); Date.now = real;
    return { ok: calls.length === 1 && calls[0].args.tool === "recap", detail: JSON.stringify(calls.map((c) => c.args)) };
  ` },
  { name: "without the setting, coming back after 10 minutes asks no recap", cfg: { turnStart: true, turnMs: 1200, chatSession: "s1" }, body: `
    ${toChat} ${say("go")} Object.defineProperty(document, "hidden", { configurable: true, get: () => window.__hid });
    window.__hid = true; document.dispatchEvent(new Event("visibilitychange"));
    await __until(() => __q(".e-recap"), 5000); const real = Date.now; Date.now = () => real() + 11 * 60_000;
    window.__hid = false; document.dispatchEvent(new Event("visibilitychange"));
    await __sleep(500); const n = __count("chat_tool"); Date.now = real;
    return { ok: n === 0, detail: "calls=" + n };
  ` },
  { name: "a long turn gets a recap; a loop's end, with no work in it, gets none", cfg: { chatTail: [
      { ts: "2026-07-01T10:00:00Z", event: "user", text: "Go" }, { ts: "2026-07-01T10:20:00Z", event: "agent_message", text: "Ok" }, { ts: "2026-07-01T10:20:00Z", event: "turn_done" },
      { ts: "2026-07-01T10:20:00Z", event: "notice", kind: "loop", text: "Loop ended: done" }, { ts: "2026-07-01T10:40:00Z", event: "turn_done" }] }, body: `
    ${toChat} await __until(() => __q("#root").textContent.includes("Loop ended")); const n = document.querySelectorAll(".e-recap").length; return { ok: n === 1, detail: String(n) };` },
  { name: "a written recap shows as a recap card", cfg: { chatTail: [{ event: "recap", text: "It fixed login.\nNext: open a PR." }, { event: "turn_done" }] }, body: `
    ${toChat} const card = await __until(() => __q(".e-recap")); const text = card ? card.textContent : "";
    return { ok: text.includes("written by the agent") && text.includes("Next: open a PR."), detail: text };
  ` },
  { name: "the model picker searches its models, sets a default for new chats, and lists Codex models", cfg: { codexModels: [["gpt-x", "GPT-X"]] }, body: `
    ${toChat} __q("#chat-model").click(); const search = await __until(() => __q("#model-menu [cmdk-input]"));
    __set(search, "sonnet 5.6"); const one = await __until(() => document.querySelectorAll(".model-item").length === 1);
    const row = __q(".model-item"), named = row.textContent.startsWith("Sonnet 5.6");
    row.querySelector(".model-set-default").click(); await __sleep(100);
    const saved = JSON.parse(localStorage.getItem("practorum.settings") || "{}").chat?.["claude-code"]?.model, marked = !!row.querySelector(".model-default");
    row.click(); const picked = await __until(() => __q("#chat-model").textContent.startsWith("Sonnet 5.6"));
    __set(search, "zzz"); const none = await __until(() => !document.querySelector(".model-item"));
    __key(document.activeElement || document.body, "Escape"); await __sleep(150);
    const two = [...document.querySelectorAll("#chatlist .run")].find((r) => r.textContent.includes("chat two")); two.click();
    await __until(() => __q("#chat-title") && __q("#chat-title").textContent === "chat two"); __q("#chat-model").click();
    const gpt = await __until(() => [...document.querySelectorAll(".model-item")].some((r) => r.textContent.startsWith("GPT-X")));
    return { ok: !!one && named && saved === "claude-sonnet-5-6" && marked && !!picked && !!none && !!gpt && __count("codex_models") === 1,
             detail: JSON.stringify({ one: !!one, named, saved, marked, picked: !!picked, none: !!none, gpt: !!gpt, asked: __count("codex_models") }) };
  ` },
  { name: "a new claude chat picks an agent profile; codex chats offer none", cfg: { chatCwd: "/demo", axe: true,
      agents: [{ name: "reviewer", description: "", source: "user" }, { name: "deploy", description: "", source: "project" }] }, body: axeScan + PICK + `
    ${toChat} __key(document.body, "n", true); await __until(() => __q("#chat-agent"), 5000);
    await pick("#chat-agent", "deploy · this project"); await __until(() => __count("set_chat_agent") === 1);
    const a = (__calls.find((x) => x.cmd === "set_chat_agent") || {}).args || {}; await scan("agent pick");
    const two = [...document.querySelectorAll("#chatlist .run")].find((r) => r.textContent.includes("chat two")); if (two) two.click();
    await __until(() => __q("#chat-title") && __q("#chat-title").textContent === "chat two"); await __sleep(300);
    const codex = !__q("#chat-agent"), r = ${axeResult.replace("return ", "")};
    return { ok: a.id === "c3" && a.agent === "deploy" && codex && r.ok, detail: JSON.stringify({ a, codex, axe: r.detail }) };
  ` },
  ...[true, false].map((usage) => ({ name: "the spec approval bar shows the context a new chat saves" + (usage ? "" : " (none without a usage record)"),
    cfg: { chatTail: [...(usage ? [{ event: "usage", input_tokens: 1, output_tokens: 1, context_tokens: 100000, context_window: 200000 }] : []), ...SPEC] }, body: `
    ${toChat} await __until(() => __q("#spec-bar")); await __sleep(100); const line = (__q("#spec-saves") || {}).textContent || "";
    if (!${usage}) return { ok: !__q("#spec-saves"), detail: line };
    __q("#spec-review").click(); await __until(() => __q("#spec-where")); __q("#spec-where").click();
    const opt = await __until(() => [...document.querySelectorAll('[role="option"]')].some((o) => o.textContent.includes("50%")));
    return { ok: line.includes("50%") && !!opt, detail: JSON.stringify({ line, opt: !!opt, opts: [...document.querySelectorAll('[role="option"]')].map((o) => o.textContent) }) };
  ` })),
  { name: "the agent profile pick goes once the chat's folder is no longer trusted", cfg: { chatCwd: "/demo",
      agents: [{ name: "reviewer", description: "", source: "user" }] }, body: `
    ${toChat} __key(document.body, "n", true); const shown = await __until(() => __q("#chat-agent"), 5000);
    __cfg.agents = []; window.dispatchEvent(new Event("focus")); const gone = await __until(() => !__q("#chat-agent"));
    return { ok: !!shown && !!gone, detail: JSON.stringify({ shown: !!shown, gone: !!gone }) };
  ` },
  { name: "while an input method composes, the message box shows its own text", cfg: {}, body: `
    ${toChat} const b = __q("#chat-input"), m = __q(".composer-mirror"); __set(b, "ni");
    b.dispatchEvent(new CompositionEvent("compositionstart", { bubbles: true })); await __sleep(50);
    const during = [getComputedStyle(b).color !== "rgba(0, 0, 0, 0)", m.hidden];
    b.dispatchEvent(new CompositionEvent("compositionend", { bubbles: true, data: "你" })); await __sleep(50);
    const after = [getComputedStyle(b).color === "rgba(0, 0, 0, 0)", !m.hidden];
    return { ok: [...during, ...after].every(Boolean), detail: JSON.stringify({ during, after }) };
  ` },
  { name: "only the active tile asks for a recap", cfg: { turnStart: true, turnMs: 1200, chatSession: "s1", settings: { modelRecap: true } }, body: `
    ${toChat} document.querySelectorAll("#chatlist .run")[1].dispatchEvent(new MouseEvent("click", { bubbles: true, metaKey: true }));
    await __until(() => document.querySelectorAll("#chat-tiles .chat-tile").length === 2); await __sleep(300);
    const c1 = __q('#chat-tiles .chat-tile[data-chat="c1"]'); c1.dispatchEvent(new PointerEvent("pointerdown", { bubbles: true })); await __until(() => c1.dataset.active);
    ${say("go")} Object.defineProperty(document, "hidden", { configurable: true, get: () => window.__hid });
    window.__hid = true; document.dispatchEvent(new Event("visibilitychange"));
    await __until(() => __q(".e-recap"), 5000);
    const other = [...document.querySelectorAll("#chat-tiles .chat-tile")].find((x) => !x.dataset.active);
    other.dispatchEvent(new PointerEvent("pointerdown", { bubbles: true })); await __until(() => other.dataset.active);
    const active = other.dataset.chat, real = Date.now; Date.now = () => real() + 11 * 60_000;
    window.__hid = false; document.dispatchEvent(new Event("visibilitychange")); await __sleep(500);
    const calls = __calls.filter((x) => x.cmd === "chat_tool").map((c) => c.args.id); Date.now = real;
    return { ok: !!active && calls.every((id) => id === active), detail: JSON.stringify({ active, calls }) };
  ` },
  { name: "after a click in the thread, a letter goes to the message box, not to the turn keys", cfg: { chatTail: [
      { event: "user", text: "first ask" }, { event: "tool_call", id: "r1", name: "Read", detail: "a.ts" }, { event: "tool_result", id: "r1", ok: true, output: "a" },
      { event: "tool_call", id: "r2", name: "Read", detail: "b.ts" }, { event: "tool_result", id: "r2", ok: true, output: "b" }, { event: "agent_message", text: "one" }, { event: "turn_done" }] }, body: `
    ${toChat} await __until(() => __q('[data-row="3"]')); const th = __q("#chat-thread");
    __q('[data-row="3"]').dispatchEvent(new PointerEvent("pointerdown", { bubbles: true })); th.focus(); __key(th, "e"); await __sleep(150);
    const opened = !!__q('.e-group button[aria-expanded="true"]'), box = document.activeElement === __q("#chat-input");
    return { ok: !opened && box, detail: JSON.stringify({ opened, active: document.activeElement?.id }) };
  ` },
  { name: "a send blocker clears when the app comes back and the problem is gone", cfg: { sendBlock: { kind: "engine", detail: "codex" } }, body: `
    ${toChat} await __until(() => __q("#chat-blocker")); __cfg.sendBlock = null; window.dispatchEvent(new Event("focus"));
    const gone = await __until(() => !__q("#chat-blocker"));
    ${say("hello")} const sent = await __until(() => __count("send_chat") === 1);
    return { ok: !!gone && !!sent, detail: JSON.stringify({ gone: !!gone, sends: __count("send_chat") }) };
  ` },
  { name: "the composer's colors follow the box when it scrolls", cfg: {}, body: `
    ${toChat} const b = __q("#chat-input"); b.style.fieldSizing = "fixed"; b.style.height = "60px"; b.style.minHeight = "60px";
    __set(b, "line\\n".repeat(30)); await __sleep(50); b.scrollTop = 120; b.dispatchEvent(new Event("scroll")); await __sleep(50);
    const m = __q(".composer-mirror");
    return { ok: b.scrollTop > 0 && Math.abs(m.scrollTop - b.scrollTop) <= 1, detail: JSON.stringify({ box: b.scrollTop, mirror: m.scrollTop }) };
  ` },
  { name: "K at the top of a long thread's window goes back to a message outside it", cfg: { chatLines: 200 }, body: `
    ${toChat} await __until(() => __q('[data-row="200"]')); const th = __q("#chat-thread"); th.focus(); __scrollTo(th, 0); await __sleep(100);
    const first = th.querySelector(":scope > [data-row]")?.dataset.row; __key(th, "k");
    const row0 = await __until(() => __q('[data-row="0"]') && document.activeElement === __q('[data-row="0"]'));
    return { ok: first === "51" && !!row0, detail: JSON.stringify({ first, active: document.activeElement?.dataset?.row }) };
  ` },
  { name: "the prompt of the turn in view stays pinned while scrolling its reply", cfg: { chatLines: 200 }, body: `
    ${toChat} await __until(() => __q('[data-row="200"]')); const th = __q("#chat-thread"); __scrollTo(th, th.scrollHeight / 2);
    const pin = await __until(() => __q("#chat-pinned")); const text = pin && pin.textContent, outside = !th.querySelector("#chat-pinned"), solid = !!pin && !/[/]|rgba/.test(getComputedStyle(pin).backgroundColor);
    if (pin) pin.click(); const row0 = await __until(() => __q('[data-row="0"]')); await __sleep(100);
    const aligned = !!row0 && Math.abs(row0.getBoundingClientRect().top - th.getBoundingClientRect().top) <= 2;
    const focused = document.activeElement === row0, gone = !__q("#chat-pinned"), latest = !!__q("#chat-latest");
    return { ok: text === "hi" && outside && solid && aligned && focused && gone && latest, detail: JSON.stringify({ text, outside, solid, aligned, focused, gone, latest }) };
  ` },
  { name: "artifacts are grouped by kind with a Links group", cfg: { chatCwd: "/demo", chatTail: [
      { event: "tool_call", id: "w1", name: "Write", diff: { path: "/demo/docs/notes.md", old: "", new: "n" } }, { event: "tool_result", id: "w1", ok: true },
      { event: "tool_call", id: "w2", name: "Write", diff: { path: "/demo/shot.png", old: "", new: "p" } }, { event: "tool_result", id: "w2", ok: true },
      { event: "agent_message", text: "Opened https://github.com/o/demo/pull/12 for it." }, { event: "turn_done" }] }, body: `
    ${toChat} __q("#panel-artifacts").click(); await __until(() => __q("#artifacts h3"));
    const heads = [...document.querySelectorAll("#artifacts h3")].map((h) => h.textContent), link = __q("#artifacts .artifact-link");
    const label = link && link.textContent; if (link) link.click(); await __sleep(50);
    return { ok: JSON.stringify(heads) === JSON.stringify(["Docs · 1", "Images · 1", "Links · 1"]) && label === "o/demo#12" && window.__opened.includes("https://github.com/o/demo/pull/12"),
             detail: JSON.stringify({ heads, label, opened: window.__opened }) };
  ` },
  { name: "a background poll shows as Checking on <name>", cfg: { chatTail: [{ event: "user", text: "start the server" },
      { event: "tool_call", id: "b1", name: "Bash", detail: "npm run dev" }, { event: "tool_result", id: "b1", ok: true, output: "Command running in background with ID: bs1. Output is being written to: /tmp/s/tasks/bs1.output" },
      { event: "subagent", id: "b1", status: "running", task: "bs1", text: "Start the dev server" },
      { event: "tool_call", id: "r0", name: "Read", detail: "src/a.ts" }, { event: "tool_result", id: "r0", ok: true, output: "a" },
      { event: "tool_call", id: "r1", name: "Read", detail: "/tmp/s/tasks/bs1.output" }, { event: "tool_result", id: "r1", ok: true, output: "ready" },
      { event: "tool_call", id: "r2", name: "Read", status: "running", detail: "/tmp/s/tasks/bs1.output" }] }, body: `
    ${toChat} await __until(() => document.querySelectorAll("#chat-thread .e-tool_call").length >= 3);
    const texts = [...document.querySelectorAll("#chat-thread .e-tool_call")].map((e) => e.textContent);
    const checked = texts.some((x) => x.includes("Checked on Start the dev server")), checking = texts.some((x) => x.includes("Checking on Start the dev server"));
    return { ok: checked && checking && !__q("#chat-thread .e-group"), detail: JSON.stringify({ texts, group: !!__q("#chat-thread .e-group") }) };
  ` },
  { name: "running subagents show an N agents working pill that opens the panel", cfg: { chatCwd: "/demo", chatRunning: true,
      chatTail: [...SUBAGENT_RECS, { event: "tool_call", id: "toolu_D", name: "Agent", status: "running", detail: "Check the tests" },
        { event: "subagent", id: "b9", status: "running", task: "bs9", text: "npm run dev" }] }, body: `
    ${toChat} const b = await __until(() => __q("#chat-agents")); const label = b && b.textContent;   // a background shell is no agent
    if (b) b.click(); const panel = await ${panelIs("subagents")}; await __until(() => __q("#subagents .subagent-stop"));
    const stops = document.querySelectorAll("#subagents .subagent-stop").length, doneStop = !!__q('#subagents [data-id="toolu_A"]')?.closest("li").querySelector(".subagent-stop");
    __q('#subagents [data-id="toolu_C"]').closest("li").querySelector(".subagent-stop").click(); await __until(() => __count("stop_subagent"));
    const a = (__calls.find((x) => x.cmd === "stop_subagent") || {}).args || {};
    __q('#subagents [data-id="toolu_D"]').closest("li").querySelector(".subagent-stop").click(); await __until(() => __count("steer_chat"));
    const st = (__calls.find((x) => x.cmd === "steer_chat") || {}).args || {};
    return { ok: label === "2 agents working" && !!panel && stops === 2 && !doneStop && a.id === "c1" && a.task === "t2" && (st.text || "").includes("Check the tests"),
             detail: JSON.stringify({ label, panel: !!panel, stops, doneStop, a, st }) };
  ` },
  { name: "the subagent ring shows 1 of 3 done", cfg: { chatCwd: "/demo", chatTail: [...SUBAGENT_RECS, { event: "tool_call", id: "toolu_D", name: "Agent", status: "running", detail: "Check the tests", agent_type: "Explore" }] }, body: `
    ${toChat} const b = await __until(() => __q("#chat-agents")); const label = b && b.textContent, svg = !!(b && b.querySelector("svg"));
    if (b) b.click(); const panel = await ${panelIs("subagents")};
    const p = await __until(() => __q("#subagents-progress")), text = p && p.textContent, dash = p && (p.querySelector(".ring-done") || {}).getAttribute?.("stroke-dasharray");
    return { ok: label === "1 of 3 done" && svg && !!panel && text === "1 of 3 done" && (dash || "").startsWith((2 * Math.PI * 6 / 3).toFixed(1)),
             detail: JSON.stringify({ label, svg, panel: !!panel, text, dash }) };
  ` },
  { name: "the environment card shows branch, changes count and the PR link", cfg: { chatCwd: "/demo", changed: 3, branchPr: { number: 12, url: "https://github.com/o/demo/pull/12" }, chatTail: ARTIFACT_RECS }, body: `
    __chats.c1.branch = "feat/x"; ${toChat} await __until(() => __q("#chat-env #chat-pr"));
    const t = __q("#chat-env").textContent, inHeader = !!__q("#chat header #chat-changes");
    __q("#chat-pr").click(); await __sleep(50); const opened = window.__opened.includes("https://github.com/o/demo/pull/12");
    __q("#chat-artifacts").click(); const panel = await ${panelIs("artifacts")};
    return { ok: ["demo", "feat/x", "3", "#12"].every((x) => t.includes(x)) && !inHeader && opened && !!panel, detail: JSON.stringify({ t, inHeader, opened, panel: !!panel }) };
  ` },
  { name: "the chat header and the environment card fit 1280x800 with a side panel open (axe clean)", cfg: { chatCwd: "/demo", changed: 3, chatRunning: true,
      branchPr: { number: 12, url: "https://github.com/o/demo/pull/12" }, chatTail: [...SUBAGENT_RECS, ...ARTIFACT_RECS], width: 1280, height: 800, axe: true }, body: axeScan + `
    __chats.c1.branch = "practorum/chat-c1"; ${toChat} __q("#panel-files").click(); await __until(() => __q("#chat-pr")); await __sleep(300);
    const box = __q("#chat").getBoundingClientRect(), bad = [];
    for (const b of document.querySelectorAll("#chat header button, #chat-env button")) {
      const r = b.getBoundingClientRect(), at = document.elementFromPoint(r.left + r.width / 2, r.top + r.height / 2);
      if (!(r.width > 0 && r.left >= box.left && r.right <= box.right + 0.5 && at && b.contains(at) && !b.disabled && b.tabIndex >= 0)) bad.push(b.id || b.getAttribute("aria-label") || b.textContent);
    }
    await scan("environment card"); const r = ${axeResult.replace("return ", "")};
    return { ok: !!__q("#chat-env #chat-pr") && bad.length === 0 && r.ok, detail: JSON.stringify({ pr: !!__q("#chat-pr"), bad, axe: r.detail }) };
  ` },
  { name: "the e-mail card opens a mailto with to, cc, bcc, subject and body", cfg: { chatTail: [{ event: "agent_message", text: [
      card({ type: "email", to: ["ann@example.test", "bob@example.test"], cc: "cy@example.test", bcc: ["dee@example.test"], subject: "Q&A: release?", body: "Hi Ann,\nsee 50% & more" }),
      card({ type: "email", to: "x@example.test", subject: "long", body: "x".repeat(9000) })].join("\n\n") }, { event: "turn_done" }] }, body: `
    ${toChat} navigator.clipboard.writeText = async (t) => { window.__clip = t; };
    await __until(() => document.querySelectorAll(".email-card").length === 2); const [one, two] = document.querySelectorAll(".email-card");
    one.querySelector(".email-mail").click(); await __sleep(50); one.querySelector(".email-gmail").click(); await __sleep(50);
    two.querySelector(".email-gmail").click(); await __sleep(100);
    const o = window.__opened, mail = o[0] === "mailto:ann%40example.test,bob%40example.test?cc=cy%40example.test&bcc=dee%40example.test&subject=Q%26A%3A%20release%3F&body=Hi%20Ann%2C%0D%0Asee%2050%25%20%26%20more";
    const gmail = (o[1] || "").startsWith("https://mail.google.com/mail/?view=cm&fs=1&to=ann%40example.test%2Cbob%40example.test&cc=") && (o[1] || "").includes("&bcc=dee%40example.test&su=Q%26A%3A%20release%3F");
    const long = o.length === 2 && (window.__clip || "").startsWith("To: x@example.test"), bcc = one.textContent.includes("Bcc") && one.textContent.includes("dee@example.test");
    return { ok: mail && gmail && long && bcc, detail: JSON.stringify({ o, mail, gmail, long, bcc }) };
  ` },
  { name: "a path and a localhost address render as chips", cfg: { chatTail: [
      { event: "agent_message", text: "See \`src/lib/util.ts:12\`, \`http://localhost:5173/\` or [the app](http://localhost:5174/)." }, { event: "turn_done" }] }, body: `
    ${toChat} const p = await __until(() => __q('.ref-link[data-path="src/lib/util.ts"]'));
    const u = __q('.ref-link[data-url="http://localhost:5173/"]'), a = __q('.ref-link[data-url="http://localhost:5174/"]');
    const got = { svg: !!(p && p.querySelector("svg")), dir: p && (p.querySelector(".ref-dir") || {}).textContent, base: p && (p.querySelector(".ref-base") || {}).textContent,
      text: p && p.textContent, title: p && p.title, url: u && u.textContent, link: a && a.textContent };
    return { ok: got.svg && got.dir === "src/lib/" && got.base === "util.ts:12" && got.text === "src/lib/util.ts:12" && got.title === "src/lib/util.ts"
             && got.url === "localhost:5173" && got.link === "the app", detail: JSON.stringify(got) };
  ` },
  { name: "a chart card downloads PNG and HTML; an html card renders in a sandboxed frame", cfg: { chatCwd: "/demo", chatTail: CARDS }, body: `
    ${toChat} await __until(() => __q(".chart-png")); const saves = () => __calls.filter((x) => x.cmd === "save_download").map((x) => x.args);
    __q(".chart-png").click(); await __until(() => saves().length === 1); const png = saves()[0];
    __q(".chart-html").click(); await __until(() => saves().length === 2); const html = saves()[1], page = new TextDecoder().decode(new Uint8Array(html.bytes));
    const fr = __q("iframe.html-view"); await __sleep(300);
    __q(".html-download").click(); await __until(() => saves().length === 3);
    const ok = png.name === "builds.png" && JSON.stringify(png.bytes.slice(0, 4)) === "[137,80,78,71]" && html.name === "builds.html"
      && page.includes("<title>Builds</title>") && page.includes("<svg") && !page.includes("class=")
      && !!fr && fr.getAttribute("sandbox") === "" && fr.getAttribute("srcdoc").includes("<h1>Hi</h1>") && window.__ran === undefined && saves()[2].name === "report.html";
    return { ok, detail: JSON.stringify({ png: png.name, head: png.bytes.slice(0, 4), html: html.name, page: page.slice(0, 120), fr: !!fr, ran: window.__ran, third: saves()[2] && saves()[2].name }) };
  ` },
  { name: "a reply table copies as Markdown and opens full screen; a download link asks first", cfg: { chatTail: [
      { event: "agent_message", text: "| a | b |\n|---|---|\n| 1 | x\\|y |\n\nGet [setup](https://example.test/f/setup.dmg) or [docs](https://example.test/docs)." }, { event: "turn_done" }] }, body: `
    ${toChat} const clips = []; navigator.clipboard.writeText = async (t) => { clips.push(t); };
    const copy = async (label) => { __q(".md-table .table-copy").click(); await __until(() => [...document.querySelectorAll('[role="menuitem"]')].some((m) => m.textContent === label));
      [...document.querySelectorAll('[role="menuitem"]')].find((m) => m.textContent === label).click(); await __sleep(150); };
    await __until(() => __q(".md-table")); await copy("Copy as Markdown"); await copy("Copy as TSV");
    __q(".md-table .table-full").click(); const full = await __until(() => __q("#lightbox table")); const rows = full ? full.rows.length : 0;
    __key(document.activeElement, "Escape"); await __until(() => !__q("#lightbox"));
    const link = (txt) => [...document.querySelectorAll("#chat-thread a")].find((a) => a.textContent === txt);
    link("setup").click(); const asked = await __until(() => __q("#link-download")); const held = window.__opened.length === 0;
    __q("#link-download-go").click(); await __sleep(100); const went = window.__opened.includes("https://example.test/f/setup.dmg");
    link("docs").click(); await __sleep(100); const docs = window.__opened.includes("https://example.test/docs");
    return { ok: clips[0] === "| a | b |\\n| --- | --- |\\n| 1 | x\\\\|y |" && clips[1] === "a\\tb\\n1\\tx|y" && rows === 2 && !!asked && held && went && docs,
             detail: JSON.stringify({ clips, rows, asked: !!asked, held, went, docs }) };
  ` },
  { name: "a suggestion fence renders as added lines with Copy", cfg: { chatTail: [
      { event: "agent_message", text: "Try:\n\n\`\`\`suggestion\nconst a = 2\nexport default a\n\`\`\`" }, { event: "turn_done" }] }, body: `
    ${toChat} navigator.clipboard.writeText = async (t) => { window.__clip = t; };
    await __until(() => __q(".suggestion-block pre > div")); const rows = [...document.querySelectorAll(".suggestion-block pre > div")].map((d) => d.textContent);
    __q('.suggestion-block [aria-label="Copy suggestion"]').click(); await __until(() => window.__clip);
    return { ok: JSON.stringify(rows) === JSON.stringify(["+ const a = 2", "+ export default a"]) && window.__clip === "const a = 2\\nexport default a",
             detail: JSON.stringify({ rows, clip: window.__clip }) };
  ` },
  { name: "inline and block math render as KaTeX with no CSP violation", cfg: { chatTail: [
      { event: "agent_message", text: "Euler: $e^{i\\pi}+1=0$.\n\n$$\n\\int_0^1 x\\,dx\n$$\n\n\`\`\`math\na^2+b^2=c^2\n\`\`\`" },
      { event: "agent_message", text: "It costs $5 and $10; set $HOME and $PATH." }, { event: "turn_done" }] }, body: `
    const before = performance.getEntriesByType("resource").some((r) => r.name.includes("katex"));
    ${toChat} const three = await __until(() => document.querySelectorAll(".katex").length === 3, 5000);
    const shown = document.querySelectorAll(".katex").length, blocks = document.querySelectorAll(".katex-display").length;
    const msgs = [...document.querySelectorAll("#chat-thread .msg-agent, #chat-thread [data-role=agent]")], last = [...document.querySelectorAll("#chat-thread *")].find((e) => e.childElementCount === 0 && e.textContent.includes("It costs $5 and $10"));
    const plain = !!last && !last.closest("p, div")?.querySelector(".katex");
    return { ok: !before && three && blocks === 2 && plain && window.__csp === 0, detail: JSON.stringify({ before, shown, blocks, plain, csp: window.__cspLog }) };
  ` },
  { name: "a display formula leaves the reply's prices as text", cfg: { chatTail: [
      { event: "agent_message", text: "The area:\n\n$$\nx^2\n$$\n\nIt costs $5 and $10." }, { event: "turn_done" }] }, body: `
    ${toChat} const one = await __until(() => document.querySelectorAll(".katex").length === 1, 5000);
    const p = [...document.querySelectorAll("#chat-thread p")].find((e) => e.textContent.includes("It costs"));
    return { ok: !!one && !!p && p.textContent === "It costs $5 and $10." && !p.querySelector(".katex"), detail: p ? p.innerHTML : "no paragraph" };
  ` },
  { name: "unclosed math in the live tail stays plain text", cfg: { chatRunning: true, chatLiveTail: "Sum:\n\n$$\nx^2" }, body: `
    ${toChat} await __sleep(800); const raw = !__q(".live-tail .katex") && ((__q(".live-tail .tail-rest") || {}).textContent || "").startsWith("$$");
    window.__tail = "$$\\nx^2\\n$$\\n\\nnext"; const drawn = await __until(() => __q(".live-tail .katex"), 5000);
    return { ok: raw && !!drawn, detail: JSON.stringify({ raw, drawn: !!drawn, rest: (__q(".live-tail .tail-rest") || {}).textContent }) };
  ` },
  { name: "a screenshot in a tool result opens in the lightbox", cfg: { chatTail: [{ event: "tool_call", id: "t1", name: "Screenshot" },
      { event: "tool_result", id: "t1", ok: true, output: "", images: [PNG1] }, { event: "turn_done" }] }, body: `
    ${toChat} const btn = await __until(() => __q('.tool-images button[aria-label="Enlarge Picture 1 from Screenshot"]'));
    if (btn) btn.click(); const big = await __until(() => __q("#lightbox img"));
    return { ok: !!btn && !!big && big.src === "${PNG1}" && !!__q("#lightbox .zoom-in"), detail: JSON.stringify({ btn: !!btn, big: !!big }) };
  ` },
  { name: "the diagram lightbox zooms, pans and downloads SVG", cfg: { chatTail: [
      { event: "agent_message", text: "Plan:\n\n\`\`\`mermaid\ngraph TD; A-->B\n\`\`\`" }, { event: "turn_done" }] }, body: `
    ${toChat} const drawn = !!(await __until(() => __q(".mermaid-block svg"), 15000)), big = __q('[aria-label="Enlarge the diagram"]');
    // the block may draw again just after: a click on the button it replaced opens nothing, so click the one in place
    const open = !!(await __until(() => __q("#lightbox .zoom-stage > div") || void __q('[aria-label="Enlarge the diagram"]')?.click(), 5000));
    if (!open) return { ok: false, detail: JSON.stringify({ drawn, enlarge: !!big, lightbox: !!__q("#lightbox"), block: (__q(".mermaid-block") || {}).outerHTML?.slice(0, 300) }) };
    const stage = __q("#lightbox .zoom-stage"), inner = () => __q("#lightbox .zoom-stage > div").style.transform;
    const w = new WheelEvent("wheel", { deltaY: -100, bubbles: true, cancelable: true }); stage.dispatchEvent(w); await __sleep(50);
    const wheel = inner().includes("scale(1.25)") && w.defaultPrevented;
    __q("#lightbox .zoom-in").click(); await __sleep(50); const zin = inner().includes("scale(1.5625)");
    __q("#lightbox .zoom-reset").click(); await __sleep(50); const reset = inner().includes("scale(1)");
    const pe = (type, x, y) => stage.dispatchEvent(new PointerEvent(type, { clientX: x, clientY: y, bubbles: true, pointerId: 1 }));
    pe("pointerdown", 10, 10); pe("pointermove", 40, 30); pe("pointerup", 40, 30); await __sleep(50); const pan = inner().includes("translate(30px, 20px)");
    __q("#lightbox-download").click(); await __until(() => __count("save_download"));
    const a = (__calls.find((x) => x.cmd === "save_download") || {}).args || {}, svg = a.bytes ? new TextDecoder().decode(new Uint8Array(a.bytes)).startsWith("<svg") : false;
    return { ok: wheel && zin && reset && pan && a.name === "diagram.svg" && svg && window.__csp === 0, detail: JSON.stringify({ wheel, zin, reset, pan, name: a.name, svg, t: inner(), csp: window.__csp }) };
  ` },
  { name: "mermaid draws only when a diagram is there (strict, no policy violations); code, message and image copy and enlarge", cfg: { chatTail: [
      { event: "agent_message", text: "Plan:\n\n\`\`\`mermaid\ngraph TD; A-->B\n\`\`\`\n\n\`\`\`js\nconst a = 1\n\`\`\`\n\n![shot](data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNkYAAAAAYAAjCB0C8AAAAASUVORK5CYII=)" },
      { event: "turn_done" }] }, body: `
    const before = performance.getEntriesByType("resource").some((r) => r.name.includes("mermaid"));
    ${toChat} const got = []; navigator.clipboard.writeText = async (t) => { got.push(t); };
    const drawn = await __until(() => __q(".mermaid-block svg"), 15000);
    const loaded = performance.getEntriesByType("resource").some((r) => r.name.includes("mermaid"));
    __q('.code-block [aria-label="Copy code"]').click(); __q('.copy-msg').click(); await __until(() => got.length === 2);
    __q('[aria-label="Enlarge shot"]').click(); const box = await __until(() => __q("#lightbox img"), 15000);
    __key(document.activeElement, "Escape"); const closed = await __until(() => !__q("#lightbox"), 15000);
    __q('[aria-label="Enlarge the diagram"]').click(); const big = await __until(() => __q("#lightbox svg"), 15000);
    return { ok: !before && !!drawn && loaded && got[0] === "const a = 1" && got[1].startsWith("Plan:") && !!box && closed && !!big && window.__csp === 0,
             detail: JSON.stringify({ before, drawn: !!drawn, loaded, got, box: !!box, closed, big: !!big, csp: window.__csp }) };` },
  { name: "a chat without a diagram never loads mermaid", cfg: { chatLines: 3 }, body: `
    ${toChat} await __sleep(800);
    const loaded = performance.getEntriesByType("resource").filter((r) => r.name.includes("mermaid")).map((r) => r.name);
    return { ok: loaded.length === 0 && __q("#chat-thread").textContent.includes("line 2"), detail: JSON.stringify(loaded) };` },
  { name: "⌘F finds in the chat: highlights every match, Enter moves on, Esc closes", cfg: { chatLines: 30 }, body: `
    ${toChat} __key(document.body, "f", true); const bar = await __until(() => __q("#find-bar input"));
    __set(__q("#find-bar input"), "line 1"); const n = await __until(() => __q("#find-count").textContent === "1 of 11");
    const marked = CSS.highlights.get("find") ? CSS.highlights.get("find").size : -1;
    __key(__q("#find-bar input"), "Enter"); const next = await __until(() => __q("#find-count").textContent === "2 of 11");
    __key(__q("#find-bar input"), "Escape"); const closed = await __until(() => !__q("#find-bar"));
    return { ok: bar && n && marked === 11 && next && closed && !CSS.highlights.get("find") && __count("stop_chat") === 0,
             detail: JSON.stringify({ n: __q("#find-count") && __q("#find-count").textContent, marked, next, closed }) };` },
  { name: "a turn that ran long gets a recap card from its own records", cfg: { chatTail: [
      { event: "user", text: "long one", ts: "2026-01-01T00:00:00Z" },
      { event: "tool_call", name: "Edit", detail: "src/a.ts", diff: { path: "src/a.ts", old: "x", new: "y" }, ok: true },
      { event: "tool_call", name: "Bash", detail: "npm test", ok: true },
      { event: "agent_message", text: "All done.\nTests pass.\nMore detail" }, { event: "turn_done", ts: "2026-01-01T00:05:00Z" }] }, body: `
    ${toChat} const r = await __until(() => __q(".e-recap"));
    const t = r ? __q(".e-recap").textContent : "";
    return { ok: t.includes("ran 5 min") && t.includes("2 tool calls") && t.includes("changed 1 file: a.ts") && t.includes("All done.") && !t.includes("More detail"),
             detail: t };` },
  { name: "a turn that ends while the window is hidden gets a recap", cfg: { turnStart: true, turnMs: 1200 }, body: `
    ${toChat} ${say("go")} await __until(() => __q("#chat-stop"));
    Object.defineProperty(document, "hidden", { value: true, configurable: true });
    const r = await __until(() => __q(".e-recap"), 6000); await __until(() => __notes.length);   // notifications wait ~1 s for a burst
    return { ok: !!r && r.textContent.includes("while you were away") && __notes.some((x) => x.startsWith("Chat reply ready")), detail: r ? r.textContent : "no recap" };` },
  { name: "no serious accessibility problems in the queue panel, light", cfg: { turnStart: true, neverFinish: true, axe: true, settings: { theme: "light" } }, body: `
    ${toChat} ${say("one")} await __until(() => __q("#chat-stop")); ${say("two")} await __until(() => __q("#chat-queued .queued")); await __sleep(400);
    const r = await axe.run(__q("#chat-queued"), { resultTypes: ["violations"] }), bad = r.violations.filter((v) => v.impact === "serious" || v.impact === "critical");
    return { ok: bad.length === 0, detail: bad.map((v) => v.id + " " + v.nodes.map((n) => n.target.join(" ")).join("|")).join(" ; ") || "clean" };` },
  { name: "no serious accessibility problems in the queue panel, dark", cfg: { turnStart: true, neverFinish: true, axe: true, settings: { theme: "dark" } }, body: `
    ${toChat} ${say("one")} await __until(() => __q("#chat-stop")); ${say("two")} await __until(() => __q("#chat-queued .queued")); await __sleep(400);
    const r = await axe.run(__q("#chat-queued"), { resultTypes: ["violations"] }), bad = r.violations.filter((v) => v.impact === "serious" || v.impact === "critical");
    return { ok: bad.length === 0, detail: bad.map((v) => v.id + " " + v.nodes.map((n) => n.target.join(" ")).join("|")).join(" ; ") || "clean" };` },
  { name: "/btw asks in a side chat that never enters the thread", cfg: {}, body: `
    ${toChat} ${say("/btw what is X")} const open = await __until(() => __q("#side-chat .side-a"));
    const ask = __calls.find((x) => x.cmd === "side_chat");
    const answer = __q("#side-chat").textContent.includes("side answer"), thread = __q("#chat-thread").textContent;
    __q("#side-clear").click(); const cleared = await __until(() => !__q("#side-chat .side-q"));
    const stop = __calls.find((x) => x.cmd === "stop_side");
    return { ok: open && ask.args.question === "what is X" && ask.args.engine === "claude-code" && answer && !thread.includes("side answer") && !thread.includes("what is X")
               && __count("send_chat") === 0 && cleared && stop.args.clear === true,
             detail: JSON.stringify({ open: !!open, ask: ask && ask.args, answer, cleared }) };` },
  { name: "the Approve bar is offered once per spec", cfg: { chatTail: SPEC, replyDelay: 2000, neverFinish: true }, body: `
    ${toChat} const shown = !!__q("#spec-bar"); __q("#spec-approve").click(); await __sleep(900);
    const again = !!__q("#spec-bar"); if (__q("#spec-approve")) __q("#spec-approve").click(); await __sleep(100);
    return { ok: shown && !again && __count("send_chat") === 1, detail: "shown=" + shown + " shown again=" + again + " send_chat=" + __count("send_chat") };` },
  { name: "a message typed while the agent runs is queued and sent when the turn ends", cfg: { turnStart: true, turnMs: 1500 }, body: `
    ${toChat} ${say("one")} await __sleep(300); ${say("two")} await __sleep(100);
    const queued = !!__q("#chat-queued") && __count("send_chat") === 1 && __q("#chat-input").value === "";
    await __sleep(2600);
    const last = __calls.filter((x) => x.cmd === "send_chat").pop();
    return { ok: queued && __count("send_chat") === 2 && last.args.message === "two" && !__q("#chat-queued"),
             detail: "queued at first=" + queued + " send_chat=" + __count("send_chat") + " last=" + (last && last.args.message) };` },
  { name: "attached files show as chips, can be removed, and their paths go with the message", cfg: { pick: ["/tmp/a.png", "/tmp/b.txt"] }, body: `
    ${toChat} __q("#chat-attach").click(); await __sleep(150);
    __on["tauri://drag-drop"]({ payload: { paths: ["/tmp/c.log", "/tmp/a.png"] } }); await __sleep(100);
    const before = [...document.querySelectorAll("#chat-chips .attachment")].map((x) => x.textContent);
    __q('[aria-label="Remove b.txt"]').click(); await __sleep(50);
    ${say("look at these")} await __sleep(150);
    const c = __calls.find((x) => x.cmd === "send_chat");
    return { ok: before.join() === "a.png,b.txt,c.log" && !!c && JSON.stringify(c.args.attachments) === '["/tmp/a.png","/tmp/c.log"]' && !__q("#chat-chips"),
             detail: "chips=" + before.join() + " sent=" + JSON.stringify(c && c.args.attachments) };` },
  { name: "typing @ opens a file picker that adds the chosen file as a chip", cfg: { chatCwd: "/demo" }, body: `
    ${toChat} __set(__q("#chat-input"), "see "); await __sleep(20); __set(__q("#chat-input"), "see @"); await __sleep(200);
    const pick = __q("#file-picker [cmdk-input]"), listed = __calls.find((x) => x.cmd === "list_files");
    __set(pick, "util"); await __sleep(100); __key(pick, "Enter"); await __sleep(150);
    return { ok: !!listed && listed.args.cwd === "/demo" && __q("#chat-input").value === "see " && (__q("#chat-chips .context-chip") || {}).textContent?.includes("src/lib/util.ts")
               && !__q("#file-picker") && document.activeElement === __q("#chat-input"),
             detail: "box='" + __q("#chat-input").value + "' picker open=" + !!__q("#file-picker") };` },
  { name: "an @file:10-20 chip is sent as a context line", cfg: { chatCwd: "/demo" }, body: `
    ${toChat} const box = () => __q("#chat-input"), pickAt = async (q) => { __set(box(), "see "); await __sleep(20); __set(box(), "see @");
      await __until(() => __q("#file-picker [cmdk-input]")); __set(__q("#file-picker [cmdk-input]"), q); await __sleep(150); __key(__q("#file-picker [cmdk-input]"), "Enter"); await __sleep(150); };
    await pickAt("#12"); await __until(() => document.querySelectorAll("#chat-chips .context-chip").length === 1);
    await pickAt("util:10-20"); const chips = [...document.querySelectorAll("#chat-chips .context-chip")].map((c) => c.textContent);
    ${say("see")} await __until(() => __count("send_chat") === 1);
    const m = __calls.find((x) => x.cmd === "send_chat").args.message;
    return { ok: m === "see\\n\\nContext:\\n- pull request #12: Fix the export (https://github.com/o/demo/pull/12)\\n- src/lib/util.ts lines 10-20"
             && chips.length === 2 && !__q("#chat-chips .context-chip"), detail: JSON.stringify({ m, chips }) };
  ` },
  { name: "the composer + menu opens the connectors list", cfg: { chatCwd: "/demo", axe: true }, body: `
    ${axeScan} ${toChat} __q("#chat-plus").click(); await __until(() => __q('[data-plus="connectors"]'));
    __q('[data-plus="connectors"]').click(); let listed = await __until(() => __q('[data-connector="github"]'), 800);
    if (!listed) { __q('[data-plus="connectors"]').focus(); __key(__q('[data-plus="connectors"]'), "ArrowRight"); listed = await __until(() => __q('[data-connector="github"]')); }
    const hidden = !__q('[data-connector="linear"]'); await scan("composer + menu, connectors");
    __q('[data-plus="manage-connectors"]').click(); const opened = await __until(() => __q("#conn-new"));
    return { ok: !!listed && hidden && !!opened && found.length === 0, detail: JSON.stringify({ listed: !!listed, hidden, opened: !!opened, found }) };
  ` },
  { name: "Shift+Enter after a list item continues the list, Enter still sends, and Tab indents in a fence", cfg: {}, body: `
    ${toChat} const b = __q("#chat-input"); b.focus(); const put = async (v) => { __set(b, v); await __sleep(20); b.setSelectionRange(v.length, v.length); };
    const key = async (k, o = {}) => { b.dispatchEvent(new KeyboardEvent("keydown", { key: k, bubbles: true, cancelable: true, ...o })); await __sleep(40); };
    await put("- one"); await key("Enter", { shiftKey: true }); const cont = b.value;
    await key("Enter", { shiftKey: true }); const ended = b.value; const none = __count("send_chat") === 0;
    await put("1. a"); await key("Enter", { shiftKey: true }); const num = b.value;
    await put("- [x] done"); await key("Enter", { shiftKey: true }); const box = b.value;
    await put("\`\`\`\\ncode"); await key("Tab"); const ind = b.value; await key("Tab", { shiftKey: true }); const out = b.value; await key("Enter", { shiftKey: true }); const fence = b.value;
    const spec = !!__q("#chat-spec[aria-pressed=true]");
    await put("hello"); await key("Tab"); const plain = b.value;
    await put("# Title"); const hl = await __until(() => __q(".composer-mirror .hljs-section"));
    const long = "word ".repeat(80); await put(long); await __sleep(50);
    const m = __q(".composer-mirror"), same = Math.abs(m.scrollHeight - b.scrollHeight) <= 2 && getComputedStyle(m).font === getComputedStyle(b).font;
    await put("- last"); await key("Enter"); const sent = await __until(() => __count("send_chat") === 1);
    return { ok: cont === "- one\\n- " && ended === "- one\\n" && none && num === "1. a\\n2. " && box === "- [x] done\\n- [ ] " && ind === "\`\`\`\\n  code" && out === "\`\`\`\\ncode"
             && fence === "\`\`\`\\ncode\\n" && !spec && plain === "hello" && !!hl && same && sent,
             detail: JSON.stringify({ cont, ended, num, box, ind, out, fence, spec, plain, hl: !!hl, same, sent }) };
  ` },
  { name: "/cwd hands off into a new chat at the folder", cfg: { chatCwd: "/demo", chatSession: "s1", pickDir: "/picked" }, body: `
    ${toChat} ${say("/cwd /other")} await __until(() => __count("chat_tool") === 1);
    const a = (__calls.find((x) => x.cmd === "chat_tool") || {}).args || {}, opened = await __until(() => __q("#chat-title") && __q("#chat-title").textContent === "chat two");
    __q("#chatlist .run").click(); await __sleep(400); ${say("/cwd")} await __until(() => __count("chat_tool") === 2);
    const b = (__calls.filter((x) => x.cmd === "chat_tool")[1] || {}).args || {};
    return { ok: a.tool === "handoff" && a.toCwd === "/other" && !!opened && b.toCwd === "/picked", detail: JSON.stringify({ a, b, opened: !!opened }) };
  ` },
  { name: "/vim gives the box normal and insert modes", cfg: {}, body: `
    ${toChat} ${say("/vim")} await __sleep(100); const on = (__q("#chat-vim") || {}).textContent === "Insert";
    const b = __q("#chat-input"); b.focus(); __set(b, "one two\\nthree"); await __sleep(20); b.setSelectionRange(2, 2);
    const k = (key) => { const ev = new KeyboardEvent("keydown", { key, bubbles: true, cancelable: true }); b.dispatchEvent(ev); return ev.defaultPrevented; };
    k("Escape"); await __sleep(30); const normal = (__q("#chat-vim") || {}).textContent === "Normal";
    const swallowed = k("z"); k("$"); const end = b.selectionStart === 7; k("w"); const next = b.selectionStart === 8;
    k("d"); k("d"); await __sleep(30); const dd = b.value === "one two"; k("i"); await __sleep(30); const ins = (__q("#chat-vim") || {}).textContent === "Insert";
    ${say("/vim")} await __sleep(100); const offAgain = !__q("#chat-vim") && localStorage.getItem("practorum.vim") !== "1";
    return { ok: on && normal && swallowed && end && next && dd && ins && offAgain, detail: JSON.stringify({ on, normal, swallowed, end, next, dd, ins, offAgain }) };
  ` },
  { name: "the Changes and side chat shortcuts open their panels", cfg: { chatCwd: "/demo" }, body: `
    ${toChat} const k = (key) => document.body.dispatchEvent(new KeyboardEvent("keydown", { key, metaKey: true, shiftKey: true, bubbles: true, cancelable: true }));
    k("D"); const changes = await __until(() => __q("#changes-sheet")); __key(document.activeElement, "Escape"); await __until(() => !__q("#changes-sheet"));
    k("A"); const side = await __until(() => __q("#side-chat")); __key(document.activeElement, "Escape"); await __until(() => !__q("#side-chat"));
    const s = JSON.parse(localStorage.getItem("practorum.settings") || "{}"); localStorage.setItem("practorum.settings", JSON.stringify({ ...s, shortcutsOff: ["changes"] }));
    k("D"); await __sleep(300); const off = !__q("#changes-sheet");
    __key(document.body, "/", true); await __until(() => __q("#shortcuts")); const listed = __q("#shortcuts").textContent.includes("Changes: review and commit");
    return { ok: !!changes && !!side && off && listed, detail: JSON.stringify({ changes: !!changes, side: !!side, off, listed }) };
  ` },
  { name: "typing with the thread focused goes into the composer", cfg: {}, body: `
    ${toChat} const th = __q("#chat-thread"), box = __q("#chat-input"), k = (el, key, o = {}) =>
      el.dispatchEvent(new KeyboardEvent("keydown", { key, bubbles: true, cancelable: true, ...o }));
    th.focus(); k(th, "a"); const took = document.activeElement === box;
    th.focus(); k(th, "a", { metaKey: true }); const mod = document.activeElement === th;
    th.focus(); k(th, " "); const space = document.activeElement === th;
    document.documentElement.setAttribute("data-nav", ""); th.focus(); k(th, "j"); const nav = document.activeElement === th;
    document.documentElement.removeAttribute("data-nav");
    th.focus(); const ev = new KeyboardEvent("keydown", { key: "b", bubbles: true, cancelable: true }); ev.preventDefault(); th.dispatchEvent(ev);
    const taken = document.activeElement === th;
    __key(document.body, "f", true); await __until(() => __q("#find-bar input")); __q("#find-bar input").focus();
    k(__q("#find-bar input"), "x"); const field = document.activeElement === __q("#find-bar input");
    return { ok: took && mod && space && nav && taken && field, detail: JSON.stringify({ took, mod, space, nav, taken, field }) };
  ` },
  { name: "up in an empty box recalls the last message, and down clears it again", cfg: {}, body: `
    ${toChat} const i = __q("#chat-input"); __key(i, "ArrowUp"); await __sleep(50);
    const up = i.value; __key(i, "ArrowDown"); await __sleep(50); const down = i.value;
    __set(i, "edited"); await __sleep(20); __key(i, "ArrowUp"); await __sleep(50);
    return { ok: up === "hi" && down === "" && i.value === "edited", detail: "up='" + up + "' down='" + down + "' edited='" + i.value + "'" };` },
  { name: "the shortcut sheet opens with ⌘/, and ⌘2 and ⌥↓ move between sections and items", cfg: {}, body: `
    __key(document.body, "/", true); await __sleep(300);
    const sheet = __q("#shortcuts"), keys = sheet ? sheet.querySelectorAll("kbd[data-slot=kbd]").length : 0;
    __key(document.activeElement, "Escape"); await __sleep(300);
    __key(document.body, "2", true); await __sleep(300); const chat = !!__q("#chatlist");
    document.body.dispatchEvent(new KeyboardEvent("keydown", { key: "ArrowDown", altKey: true, bubbles: true })); await __sleep(400);
    document.body.dispatchEvent(new KeyboardEvent("keydown", { key: "ArrowDown", altKey: true, bubbles: true })); await __sleep(400);
    return { ok: keys > 10 && chat && __q("#chat-title").textContent === "chat two", detail: "kbd=" + keys + " chat mode=" + chat + " open=" + (__q("#chat-title") || {}).textContent };` },
  { name: "⌘↵ approves a waiting plan once, and not from a text field", cfg: PLAN, body: `
    ${runA} __key(__q("#run-search"), "Enter", true); await __sleep(100); const fromField = __count("approve_run");
    __key(document.body, "Enter", true); __key(document.body, "Enter", true); await __sleep(50); __key(document.body, "Enter", true); await __sleep(900);
    return { ok: fromField === 0 && __count("approve_run") === 1 && __q("#run-badge").textContent === "running",
             detail: "from field=" + fromField + " approve_run=" + __count("approve_run") + " badge=" + __q("#run-badge").textContent };` },
  { name: "a run row shows how many features merged, and paused runs have a filter", cfg: { runFeatures: 5, runDone: 3, runStatus: "paused" }, body: `
    practorum.setRepo("/demo"); await __sleep(300);
    const row = __q("#runlist .run"), prog = row && row.querySelector(".prog"), bar = row && row.querySelector('[role="progressbar"]');
    __q('[data-f="running"]').click(); await __sleep(50); const running = document.querySelectorAll("#runlist .run").length;
    __q('[data-f="paused"]').click(); await __sleep(50); const paused = document.querySelectorAll("#runlist .run").length;
    return { ok: !!prog && prog.textContent.endsWith("3/5") && !!bar && bar.getAttribute("aria-valuenow") === "60" && running === 0 && paused === 2,
             detail: "progress=" + (prog && prog.textContent) + " value=" + (bar && bar.getAttribute("aria-valuenow")) + " running=" + running + " paused=" + paused };` },
  { name: "New chat opens an empty thread", cfg: { chatTail: SPEC }, body: `
    ${toChat} __q("#new-chat").click(); await __sleep(600);
    const title = __q("#chat-title").textContent, n = [...__q("#chat-thread").children].filter((c) => c.id !== "new-chat-hero").length, bar = !!__q("#spec-bar");
    const hero = !!__q("#chat-thread #new-chat-hero");
    const sel = __q("#chatlist .run.sel")?.textContent;   // before a message names it
    ${say("x")} await __sleep(150);
    const c = __calls.find((x) => x.cmd === "send_chat");
    return { ok: title === "New chat" && n === 0 && hero && !bar && sel === "New chat" && !!c && c.args.id === "c3",
             detail: "title=" + title + " hero=" + hero + " thread nodes=" + n + " spec bar=" + bar + " sent to=" + (c ? c.args.id : "none") };` },
  { name: "the model follows the engine of the open chat", cfg: {}, body: `
    ${toChat} document.querySelectorAll("#chatlist .run")[1].click(); await __sleep(400);
    ${say("go")} await __sleep(150);
    const c = __calls.find((x) => x.cmd === "send_chat");
    __q("#chat-model").click(); await __until(() => document.querySelectorAll(".model-item").length);
    const names = [...document.querySelectorAll(".model-item")].map((r) => r.textContent), models = names.length;
    return { ok: !!c && c.args.id === "c2" && c.args.engine === "codex" && c.args.model === "" && models >= 1 && !names.some((n) => /Opus|Sonnet|Haiku/.test(n)),
             detail: c ? "engine=" + c.args.engine + " model='" + c.args.model + "' models=" + models : "no send" };` },
  { name: "Esc in a form field or in the other mode does not stop the run", cfg: {}, body: `
    ${runA} __key(__q("#run-search"), "Escape"); await __sleep(100);
    const inField = __count("stop_run");
    ${toChat} __key(document.body, "Escape"); await __sleep(100);
    const inChat = __count("stop_run") - inField;
    __q('.mtab[data-mode="runs"]').click(); await __sleep(150); __key(document.body, "Escape"); await __sleep(150);   // the first Esc only asks
    __key(document.body, "Escape"); await __sleep(150);
    return { ok: inField === 0 && inChat === 0 && __count("stop_run") === 1,
             detail: "from fields=" + inField + " from chat mode=" + inChat + " total=" + __count("stop_run") };` },
  { name: "Esc in the chat box or in the other mode does not stop the chat", cfg: { chatRunning: true }, body: `
    ${toChat} __key(__q("#chat-input"), "Escape"); __key(__q("#chat-auto"), "Escape"); await __sleep(100);   // the box and a select field
    const inField = __count("stop_chat");
    __q('.mtab[data-mode="runs"]').click(); await __sleep(100); __key(document.body, "Escape"); await __sleep(100);
    const inRuns = __count("stop_chat") - inField;
    __q('.mtab[data-mode="chat"]').click(); await __sleep(150); __key(document.body, "Escape"); await __sleep(100);
    const asked = __count("stop_chat") === 0; __key(document.body, "Escape"); await __until(() => __count("stop_chat") === 1);
    return { ok: inField === 0 && inRuns === 0 && asked && __count("stop_chat") === 1,
             detail: "from fields=" + inField + " from runs mode=" + inRuns + " total=" + __count("stop_chat") };` },
  { name: "the chosen repo is used for the list, new runs and automations", cfg: {}, body: `
    practorum.setRepo("/b"); await __sleep(150);
    const listed = __calls.filter((x) => x.cmd === "list_runs").pop().args.repo;
    __q("#new").click(); await __sleep(300); __set(__q("#brief"), "x"); await __sleep(20); __q("#start").click(); await __sleep(300);
    const run = __calls.find((x) => x.cmd === "start_run");
    practorum.openAutos(); await __sleep(400);
    __set(__q("#auto-name"), "n1"); __set(__q("#auto-brief"), "do x"); await __sleep(20); __q("#auto-add").click(); await __sleep(200);
    const auto = __calls.find((x) => x.cmd === "create_automation");
    return { ok: listed === "/b" && !!run && run.args.repo === "/b" && !!auto && auto.args.repo === "/b",
             detail: "listed=" + listed + " run=" + (run ? run.args.repo : "none") + " automation=" + (auto ? auto.args.repo : "none") };` },
  { name: "changing the repo closes the open run", cfg: {}, body: `
    ${runA} practorum.setRepo("/other"); await __sleep(200);
    const n = __count("read_run"); await __sleep(1300);
    return { ok: __q("#run").hidden && !!__q("#empty") && __count("read_run") === n,
             detail: "run hidden=" + __q("#run").hidden + " later reads=" + (__count("read_run") - n) };` },
  { name: "Push & open PR uses the repo of the run, not the chosen repo", cfg: {}, body: `
    practorum.setRepo("/other"); practorum.selectRun("/demo/.practorum/run-old"); await __sleep(400);
    __q("#open-pr").click(); await __sleep(250);
    const c = __calls.find((x) => x.cmd === "open_pr");
    return { ok: !!c && c.args.repo === "/demo" && c.args.line === true, detail: "repo=" + (c ? c.args.repo + " line=" + c.args.line : "no call") };` },
  { name: "the keyboard shortcut cannot start the same run twice", cfg: { startDelay: 300 }, body: `
    practorum.setRepo("/demo"); __q("#new").click(); await __sleep(300); __set(__q("#brief"), "x"); await __sleep(20);
    __key(__q("#brief"), "Enter", true); __key(__q("#brief"), "Enter", true); await __sleep(700);
    return { ok: __count("start_run") === 1, detail: "start_run=" + __count("start_run") };` },
  { name: "the run log is appended to, not rebuilt, and keeps the reader's place", cfg: { logLines: 200, logGrow: true }, body: `
    ${runA} ${logTab} const term = __q("#term"); await __sleep(700);
    const followed = term.scrollHeight - term.scrollTop - term.clientHeight < 8;
    __scrollTo(term, 0); await __sleep(50); const first = term.firstChild, n = term.scrollHeight; await __sleep(1400);   // the lines past the view are drawn as room (audit UI-14)
    return { ok: followed && term.scrollTop === 0 && term.firstChild === first && term.scrollHeight > n,
             detail: "followed tail=" + followed + " scrollTop=" + term.scrollTop + " same nodes=" + (term.firstChild === first) + " height " + n + "->" + term.scrollHeight };` },
  { name: "the chat thread is appended to, not rebuilt, and keeps the reader's place", cfg: { chatRunning: true, chatLines: 80 }, body: `
    ${toChat} const th = __q("#chat-thread"), followed = th.scrollHeight - th.scrollTop - th.clientHeight < 8;
    __scrollTo(th, 0); await __sleep(50); const first = th.firstChild; await __sleep(1400);
    return { ok: followed && th.scrollTop === 0 && th.firstChild === first && th.children.length === 81,
             detail: "followed tail=" + followed + " scrollTop=" + th.scrollTop + " same nodes=" + (th.firstChild === first) + " nodes=" + th.children.length };` },
  { name: "a log read in the other mode comes back where the reader left it", cfg: { logLines: 200, logGrow: true }, body: `
    ${runA} ${logTab} const term = __q("#term"), tab = (m) => __q('.mtab[data-mode="' + m + '"]').click();
    tab("chat"); await __sleep(1400); tab("runs"); await __sleep(100);
    const tail = term.scrollHeight - term.scrollTop - term.clientHeight < 8;
    __scrollTo(term, 40); await __sleep(50); tab("chat"); await __sleep(700); tab("runs"); await __sleep(100);
    return { ok: tail && term.scrollTop === 40, detail: "still at the tail=" + tail + " kept place=" + term.scrollTop };` },
  { name: "an unchanged run is not rendered again", cfg: {}, body: `
    ${runA} const row = __q("#board .feat"); await __sleep(1400);
    return { ok: !!row && __q("#board .feat") === row && __count("read_run") >= 3, detail: "same nodes=" + (__q("#board .feat") === row) };` },
  { name: "the run list follows the status of the open run", cfg: { listLive: true }, body: `
    practorum.setRepo("/demo"); practorum.selectRun("/demo/.practorum/run-live"); await __sleep(2600);
    const dot = __q("#runlist .run.sel [data-status]");
    return { ok: !!dot && dot.dataset.status === "done" && __q("#run-badge").textContent === "done",
             detail: "badge=" + __q("#run-badge").textContent + " dot=" + (dot ? dot.dataset.status : "none") };` },
  { name: "a stopped run has a visible dot and an idle pipeline", cfg: { runStatus: "stopped" }, body: `
    ${runA} const bg = getComputedStyle(__q("#runlist .run.sel .dot")).backgroundColor;
    const lit = !!__q("#stations [data-active]");
    return { ok: bg !== "rgba(0, 0, 0, 0)" && !lit, detail: "dot=" + bg + " pipeline lit=" + lit };` },
  { name: "a failed run shows why it failed and an idle pipeline", cfg: { runStatus: "failed" }, body: `
    ${runA} const e = __q("#run-error"), lit = !!__q("#stations [data-active]");
    return { ok: !!e && e.textContent === "worker crashed" && getComputedStyle(e).color === ${red} && !lit,
             detail: "error=" + (e ? e.textContent : "no #run-error") + " pipeline lit=" + lit };` },
  { name: "a chat error and a dead turn are shown in the thread", cfg: { chatTail: [{ event: "turn_start" }, { event: "error", text: "engine not found" }], died: true }, body: `
    ${toChat} const th = __q("#chat-thread"), err = th.querySelector(".e-error"), b = await __until(() => __q('#chat-banner[data-kind="died"]'));
    const said = b ? __q("#chat-banner").textContent : "";
    __q(".banner-restart").click(); await __until(() => __count("send_chat") === 1);
    const sent = (__calls.find((x) => x.cmd === "send_chat") || { args: {} }).args.message;
    return { ok: th.children.length === 2 && !!err && err.textContent === "engine not found" && getComputedStyle(err).color === ${red}
               && said.includes("The turn stopped unexpectedly.") && sent === "hi",
             detail: "nodes=" + th.children.length + " error=" + (err ? err.textContent : "none") + " banner=" + said + " sent=" + sent };` },
  { name: "the sidebar stays usable in a 740 px window", cfg: { width: 740 }, body: `
    ${runA} const w = __q("#new").getBoundingClientRect().width;
    const cols = getComputedStyle(__q("#rgrid")).gridTemplateColumns.split(" ").length;
    return { ok: innerWidth === 740 && w > 0 && cols === 1, detail: "window=" + innerWidth + " new-run button=" + w + "px panel columns=" + cols };` },
  { name: "broken saved settings do not stop the app from starting", cfg: { settingsRaw: "null" }, body: `
    __q('.mtab[data-mode="chat"]').click(); await __sleep(150);
    const on = __q('.mtab[data-mode="chat"]').getAttribute("aria-pressed");
    return { ok: on === "true" && !!document.documentElement.dataset.theme, detail: "chat tab pressed=" + on + " theme=" + document.documentElement.dataset.theme };` },
  { name: "old theme names carry over to dark or light", cfg: { settings: { theme: "paper-warm" } }, body: `
    return { ok: document.documentElement.dataset.theme === "light" && !document.documentElement.classList.contains("dark"),
             detail: "theme=" + document.documentElement.dataset.theme };` },
  { name: "the new-run shortcut does nothing while a sheet is open", cfg: {}, body: `
    practorum.setRepo("/demo"); __q('.mtab[aria-label="Connectors"]').click(); await __sleep(150);
    __q("#conn-new").click(); await __sleep(300); __key(document.body, "n", true); await __sleep(200);
    const stacked = !!__q("#modal"); __key(document.activeElement, "Escape"); await __sleep(300);
    __q('.mtab[data-mode="runs"]').click(); await __sleep(150);
    __q("#new").click(); await __sleep(300); __set(__q("#issue"), "keep me"); await __sleep(20); __key(__q("#issue"), "n", true); await __sleep(150);
    return { ok: !stacked && __q("#issue").value === "keep me", detail: "stacked=" + stacked + " issue='" + (__q("#issue") || {}).value + "'" };` },
  { name: "Esc closes the palette after its input lost focus", cfg: {}, body: `
    ${runA} await practorum.openPalette(); await __sleep(250); __q("[cmdk-input]").blur(); __key(document.body, "Escape"); await __sleep(400);
    return { ok: !__q("[cmdk-input]") && __count("stop_run") === 0, detail: "palette open=" + !!__q("[cmdk-input]") + " stop_run=" + __count("stop_run") };` },
  { name: "on Windows Ctrl is the shortcut key, shown and pressed, the texts name this system, and fields and the terminal keep their Ctrl keys", cfg: { platform: "Win32" }, body: `
    ${runA} const press = (el, key, mods) => { const e = new KeyboardEvent("keydown", { key, bubbles: true, cancelable: true, ...mods }); el.dispatchEvent(e); return e.defaultPrevented; };
    const hint = __q('#nav-back').title + "|" + [...document.querySelectorAll("kbd")].map((k) => k.textContent).join(" ");
    const took = press(document.body, "k", { ctrlKey: true }); const palette = !!(await __until(() => __q("[cmdk-input]")));
    __key(document.activeElement, "Escape"); await __until(() => !__q("[cmdk-input]"));
    const altGr = press(document.body, "k", { ctrlKey: true, altKey: true }), copy = press(document.body, "c", { ctrlKey: true });
    const term = document.body.appendChild(document.createElement("div")); term.className = "xterm"; term.tabIndex = 0;
    const heard = []; const on = (e) => heard.push([e.key, e.ctrlKey, e.metaKey].join()); term.addEventListener("keydown", on);
    press(term, "w", { ctrlKey: true }); press(term, "C", { ctrlKey: true, shiftKey: true }); press(term, "3", { altKey: true }); term.remove(); await __sleep(100);
    __q('.mtab[aria-label="Settings"]')?.click(); await __sleep(300);
    const page = document.body.innerText, quiet = !__q("[cmdk-input]");
    return { ok: hint.includes("(Ctrl+[)") && hint.includes("Ctrl+K") && took && palette && !altGr && !copy && quiet && heard.join(" ") === "w,true,false C,true,false 3,false,false" && !/[⌘⌥⌃⇧]|this Mac|macOS/.test(page + hint),
             detail: JSON.stringify({ hint, took, palette, altGr, copy, quiet, heard, mac: page.match(/.{0,30}([⌘⌥⌃⇧]|this Mac|macOS).{0,30}/g) }) };` },
  ...["Win32", "Linux x86_64", "MacIntel"].map((platform) => ({ name: "the menu of a chat offers computer use on a Mac, on Windows and on Linux: " + platform, cfg: { platform }, body: `
    ${toChat} __q("#chat-tools").click(); await __until(() => __q('[data-tool="details"]'));
    const there = !!__q('[data-tool="computer"]'); return { ok: there, detail: "there=" + there };` })),
  { name: "a Windows folder and the WSL path the agents write name the same place", node: async () => {
    const p = await import(pathToFileURL(path.join(DIST, "..", "src", "lib", "paths.ts")).href), W = String.raw`\\?\C:\work\demo`, L = String.raw`\\wsl.localhost\Ubuntu\home\me\demo`;
    const got = [p.unixPath(W), p.unixPath(L), p.unixPath("/Users/me/a"), p.base(W), p.shownPath(W), p.repoOf(W + String.raw`\.practorum\run-1`), p.repoOf("/r/.practorum/run-1"),
      p.inDir("/mnt/c/work/demo/a.ts", W), p.inDir("/mnt/c/work/demo2", W), p.inDir(L, "/home/me"), p.joinPath(W, "a/b.md"), p.joinPath("/r/", "a/b.md"), p.splitPath(W).join("|"), p.splitPath("/r/a.md").join("|")];
    const want = ["/mnt/c/work/demo", "/home/me/demo", "/Users/me/a", "demo", String.raw`C:\work\demo`, W, "/r", true, false, true, W + String.raw`\a\b.md`, "/r/a/b.md", String.raw`\\?\C:\work` + "|demo", "/r|a.md"];
    return { ok: JSON.stringify(got) === JSON.stringify(want), detail: JSON.stringify(got) }; } },
  { name: "the app is built from the React UI", node: () => {
    const conf = JSON.parse(fs.readFileSync(path.join(DIST, "..", "..", "src-tauri", "tauri.conf.json"), "utf8"));
    const ok = conf.build.frontendDist === "../ui/dist" && fs.existsSync(path.join(DIST, "index.html")) && !fs.existsSync(path.join(DIST, "..", "..", "src"));
    return { ok, detail: "frontendDist=" + conf.build.frontendDist }; } },
  { name: "connectors show the service logo and save what the form says", cfg: {}, body: `
    __q('.mtab[aria-label="Connectors"]').click(); await __sleep(300);
    const logo = __q('#conn-list svg[aria-label="GitHub"]');
    __q("#conn-browse").click(); await __until(() => __q('.dir-card[data-id="brave-search"]'));
    __q('.dir-card[data-id="brave-search"]').click(); await __until(() => __q(".secret-key"));
    const key = __q(".secret-key").value;
    __set(__q(".secret-value"), "abc"); await __sleep(20); __q("#conn-add").click(); await __sleep(300);
    const w = __calls.find((x) => x.cmd === "save_connector"), a = w ? w.args : {}, s = a.server || {};
    return { ok: !!logo && key === "BRAVE_API_KEY" && a.name === "brave-search" && a.original === null && s.command === "npx"
               && s.args.join(" ") === "-y @brave/brave-search-mcp-server" && s.env.BRAVE_API_KEY === "abc",
             detail: "logo=" + !!logo + " key=" + key + " saved=" + JSON.stringify(a) };` },
  { name: "the connector directory filters by search and category and marks added ones", cfg: {}, body: `
    __q('.mtab[aria-label="Connectors"]').click(); await __sleep(300);
    __q("#conn-browse").click(); await __until(() => document.querySelectorAll(".dir-card").length);
    const cards = () => [...document.querySelectorAll(".dir-card")].map((c) => c.dataset.id);
    const all = cards().length, added = [...document.querySelectorAll(".dir-added")].map((b) => b.closest(".dir-card").dataset.id).join(",");
    __set(__q("#dir-search"), "pay"); await __sleep(50); const pay = cards().join(",");
    [...document.querySelectorAll(".dir-chip")].find((c) => c.textContent === "Local").click(); await __sleep(50); const none = cards().length;
    __set(__q("#dir-search"), "git"); await __sleep(50); const git = cards().join(",");
    const go = __q("#dir-registry-go").disabled;
    return { ok: all >= 80 && added === "github,linear" && pay === "stripe,paypal,square,paddle" && none === 0 && git === "git" && !go,
             detail: "cards=" + all + " added=" + added + " pay=" + pay + " local+pay=" + none + " local+git=" + git };` },
  { name: "a directory card fills the form with a remote sign-in server", cfg: {}, body: `
    __q('.mtab[aria-label="Connectors"]').click(); await __sleep(300);
    __q("#conn-browse").click(); await __until(() => __q('.dir-card[data-id="sentry"]'));
    __q('.dir-card[data-id="sentry"]').click(); await __until(() => __q("#conn-url") && !__q("#dir-grid"));
    const url = __q("#conn-url").value, name = __q("#conn-name").value, dir = !!__q("#dir-grid");
    __q("#conn-add").click(); await __sleep(300);
    const w = __calls.find((x) => x.cmd === "save_connector"), a = w ? w.args : {};
    return { ok: !dir && url === "https://mcp.sentry.dev/mcp" && name === "sentry"
               && JSON.stringify(a.server) === '{"type":"http","url":"https://mcp.sentry.dev/mcp","headers":{},"oauth":true}',
             detail: "directory open=" + dir + " url=" + url + " saved=" + JSON.stringify(a) };` },
  { name: "a registry result fills the form as a local package or a remote URL", cfg: {}, body: `
    __q('.mtab[aria-label="Connectors"]').click(); await __sleep(300);
    const browse = async () => { __q("#conn-browse").click(); await __until(() => __q("#dir-search")); };
    await browse(); __set(__q("#dir-search"), "dissent"); await __sleep(50);
    __q("#dir-registry-go").click(); await __until(() => __q(".reg-row"));
    const query = (__calls.find((x) => x.cmd === "search_mcp_registry") || {}).args;
    __q('.reg-pick[data-kind="npm"]').click(); await __until(() => __q("#conn-cmd"));
    const npm = [__q("#conn-name").value, __q("#conn-cmd").value, __q("#conn-args").value, __q(".secret-key").value].join("|");
    __key(document.activeElement, "Escape"); await __sleep(400);
    await browse(); await __until(() => __q(".reg-row"));
    __q('.reg-pick[data-kind="pypi"]').click(); await __until(() => __q("#conn-cmd"));
    const pypi = [__q("#conn-cmd").value, __q("#conn-args").value].join("|");
    __key(document.activeElement, "Escape"); await __sleep(400);
    await browse(); await __until(() => __q(".reg-row"));
    __q('.reg-pick[data-kind="remote"]').click(); await __until(() => __q("#conn-url"));
    const remote = [__q("#conn-url").value, __q(".secret-key").value].join("|");
    return { ok: query && query.query === "dissent" && query.cursor === null && __count("save_connector") === 0
               && npm === "dissent|npx|-y dissent@0.10.7 mcp|OPENROUTER_API_KEY" && pypi === "uvx|dissent-py"
               && remote === "https://dissent.example.test/v1/mcp|Authorization",
             detail: "query=" + JSON.stringify(query) + " npm=" + npm + " pypi=" + pypi + " remote=" + remote };` },
  { name: "a connector's switch turns it on and off", cfg: {}, body: `
    __q('.mtab[aria-label="Connectors"]').click(); await __sleep(300);
    const sw = (n) => __q('[data-name="' + n + '"] .conn-switch');
    const shown = [sw("github").getAttribute("aria-checked"), sw("linear").getAttribute("aria-checked")].join(",");
    sw("github").click(); await __sleep(150); sw("linear").click(); await __sleep(150);
    const c = __calls.filter((x) => x.cmd === "set_connector_enabled").map((x) => x.args.name + "=" + x.args.enabled).join(",");
    return { ok: shown === "true,false" && c === "github=false,linear=true", detail: "shown=" + shown + " calls=" + c };` },
  { name: "Test shows the tool count or the error", cfg: {}, body: `
    __q('.mtab[aria-label="Connectors"]').click(); await __sleep(300);
    const row = (n) => __q('[data-name="' + n + '"]');
    row("github").querySelector(".conn-test").click(); row("linear").querySelector(".conn-test").click(); await __sleep(30);
    const busy = row("github").querySelector(".conn-test-result").textContent;
    await __until(() => !row("linear").querySelector(".conn-test-result").textContent.includes("Testing"));
    const ok = row("github").querySelector(".conn-test-result").textContent, bad = row("linear").querySelector(".conn-test-result");
    return { ok: busy === "Testing…" && ok === "3 tools" && bad.textContent === "HTTP 401: bad key" && bad.title === "denied"
               && __calls.filter((x) => x.cmd === "test_connector").length === 2,
             detail: "busy=" + busy + " ok=" + ok + " bad=" + bad.textContent };` },
  { name: "saved secrets are masked and replaced only on request", cfg: {}, body: `
    __q('.mtab[aria-label="Connectors"]').click(); await __sleep(300);
    const openEdit = async () => {
      __q('[aria-label="Actions for github"]').click(); await __until(() => [...document.querySelectorAll('[role="menuitem"]')].length);
      [...document.querySelectorAll('[role="menuitem"]')].find((m) => m.textContent.includes("Edit")).click(); await __sleep(300); };
    await openEdit();
    const masked = !!__q(".secret-saved") && !__q(".secret-value") && __q(".secret-key").value === "GITHUB_TOKEN" && __q(".secret-key").readOnly;
    __q("#conn-add").click(); await __sleep(300);
    const kept = (__calls.filter((x) => x.cmd === "save_connector")[0] || {}).args || {};
    await openEdit(); __q(".secret-replace").click(); await __sleep(50);
    const field = __q(".secret-value"); const pw = field && field.type;
    __set(field, "ghp_new"); await __sleep(20); __q("#conn-add").click(); await __sleep(300);
    const replaced = (__calls.filter((x) => x.cmd === "save_connector")[1] || {}).args || {};
    return { ok: masked && kept.original === "github" && JSON.stringify(kept.server.env) === '{"GITHUB_TOKEN":{"keychain":true}}'
               && pw === "password" && replaced.server.env.GITHUB_TOKEN === "ghp_new",
             detail: "masked=" + masked + " kept=" + JSON.stringify(kept.server && kept.server.env) + " type=" + pw + " replaced=" + JSON.stringify(replaced.server && replaced.server.env) };` },
  { name: "Connect waits for the browser, then shows Connected; Disconnect signs out", cfg: {}, body: `
    __q('.mtab[aria-label="Connectors"]').click(); await __sleep(300);
    const card = () => __q('[data-name="linear"]'), auth = () => card().querySelector(".conn-auth");
    const before = auth().dataset.auth + "/" + card().querySelector(".conn-connect").textContent;
    card().querySelector(".conn-connect").click(); await __sleep(100);
    const waiting = auth().textContent, cancel = !!card().querySelector(".conn-cancel");
    await __until(() => card().querySelector(".conn-connected"));
    const after = auth().textContent;
    card().querySelector(".conn-disconnect").click(); await __until(() => __q("#conn-disconnect-confirm-yes")); __q("#conn-disconnect-confirm-yes").click();
    await __until(() => card().querySelector(".conn-connect"));
    const c = __calls.find((x) => x.cmd === "connect_connector");
    return { ok: before === "none/Connect" && waiting.includes("Waiting for the browser") && cancel && after.includes("Connected")
               && auth().dataset.auth === "none" && !__q('[data-name="github"] .conn-auth') && c && c.args.name === "linear"
               && __count("disconnect_connector") === 1,
             detail: "before=" + before + " waiting=" + waiting + " after=" + after + " now=" + auth().dataset.auth };` },
  { name: "Cancel stops waiting for the browser without an error", cfg: {}, body: `
    __q('.mtab[aria-label="Connectors"]').click(); await __sleep(300);
    const card = () => __q('[data-name="linear"]');
    card().querySelector(".conn-connect").click(); await __sleep(100);
    card().querySelector(".conn-cancel").click(); await __until(() => card().querySelector(".conn-connect"));
    await __sleep(100);
    const toastText = document.body.textContent.includes("Could not connect");
    return { ok: !!card().querySelector(".conn-connect") && !card().querySelector(".conn-connected") && !toastText && __count("cancel_connect") === 1,
             detail: "auth=" + card().querySelector(".conn-auth").dataset.auth + " error toast=" + toastText };` },
  { name: "adding a remote server that answers 401 offers Connect at once", cfg: {}, body: `
    __q('.mtab[aria-label="Connectors"]').click(); await __sleep(300);
    __q("#conn-new").click(); await __sleep(300);
    [...document.querySelectorAll(".conn-kind")].find((b) => b.textContent === "Remote URL").click(); await __sleep(50);
    __set(__q("#conn-name"), "linear"); __set(__q("#conn-url"), "https://mcp.linear.app/mcp"); await __sleep(20);
    __q("#conn-add").click();
    const auth = () => __q('[data-name="linear"] .conn-auth');
    await __until(() => auth().textContent.includes("asks you to sign in"));
    return { ok: auth().textContent.includes("asks you to sign in") && __calls.some((x) => x.cmd === "test_connector" && x.args.name === "linear"),
             detail: "shown=" + auth().textContent };` },
  { name: "an expired sign-in offers Sign in again", cfg: { linearAuth: "expired" }, body: `
    __q('.mtab[aria-label="Connectors"]').click(); await __sleep(300);
    const card = () => __q('[data-name="linear"]'), text = card().querySelector(".conn-auth").textContent;
    card().querySelector(".conn-connect").click(); await __until(() => card().querySelector(".conn-connected"));
    return { ok: text.includes("Sign-in expired") && text.includes("Sign in again") && __count("connect_connector") === 1 && !!card().querySelector(".conn-connected"),
             detail: "shown=" + text };` },
  { name: "import lists servers per source and imports the picked ones", cfg: {}, body: `
    __q('.mtab[aria-label="Connectors"]').click(); await __sleep(300);
    __q("#conn-import").click(); await __until(() => document.querySelectorAll(".import-row").length);
    const rows = document.querySelectorAll(".import-row").length, text = __q("#import-list").textContent;
    const none = __q("#conn-import-go").disabled;
    const box = (i) => document.querySelectorAll('.import-row input[type="checkbox"]')[i];
    box(0).click(); box(2).click(); await __until(() => box(0).checked && box(2).checked && !__q("#conn-import-go").disabled);
    __q("#conn-import-go").click(); await __until(() => !__q("#import-list"));
    const c = __calls.find((x) => x.cmd === "import_connectors");
    return { ok: rows === 3 && text.includes("Cursor") && text.includes("VS Code") && text.includes("1 secret") && none
               && JSON.stringify(c && c.args.list) === '[{"source":"cursor","name":"sentry"},{"source":"vscode","name":"api"}]' && !__q("#import-list"),
             detail: "rows=" + rows + " list=" + JSON.stringify(c && c.args.list) };` },
  { name: "a stopped or failed run can be resumed, a running one cannot", cfg: { runStatus: "stopped" }, body: `
    ${runA} const shown = !!__q("#resume"); __q("#resume").click(); await __sleep(900);
    const c = __calls.filter((x) => x.cmd === "resume_run");
    return { ok: shown && c.length === 1 && c[0].args.space === "/demo/.practorum/run-a" && __q("#run-badge").textContent === "running" && !__q("#resume"),
             detail: "button=" + shown + " resume_run=" + c.length + " badge=" + __q("#run-badge").textContent };` },
  { name: "the run header shows time, tokens and cost from the records", cfg: { runStatus: "done", logTail: [
      { ts: "2026-01-01T00:02:05Z", event: "usage", input_tokens: 4, cached_tokens: 97244, output_tokens: 331, cost_usd: 0.26 },
      { ts: "2026-01-01T00:02:05Z", event: "usage", input_tokens: 20177, cached_tokens: 12032, output_tokens: 5 }] }, body: `
    ${runA} const t = __q("#run-stats").textContent;
    return { ok: t.includes("2m 5s") && t.includes("130K tokens") && t.includes("$0.26"), detail: t };` },
  { name: "a run that ends while the app watches sends one notification", cfg: { listLive: true, liveDoneAt: 5000 }, body: `
    practorum.setRepo("/demo"); await __sleep(10000);
    const n = __notes.filter((x) => x.startsWith("Run finished") && x.includes("run-live"));
    const other = __notes.filter((x) => !x.includes("run-live"));
    return { ok: n.length === 1 && other.length === 0, detail: JSON.stringify(__notes) };` },
  { name: "agent replies render as markdown, and HTML in them stays text", cfg: { chatTail: [
      { event: "agent_message", text: "**bold** and \`code\`\n\n- one\n- two\n\n<img src=x onerror=alert(1)>" }] }, body: `
    ${toChat} const last = [...document.querySelectorAll("#chat-thread .msg.agent")].pop();
    return { ok: !!last.querySelector("strong") && !!last.querySelector("code") && last.querySelectorAll("li").length === 2 && !last.querySelector("img"),
             detail: last.innerHTML.slice(0, 200) };` },
  { name: "a run paused on a usage limit says when it goes on, and Resume now wakes it", cfg: { runStatus: "paused", logTail: [
      { ts: "2026-01-01T00:01:00Z", event: "run_paused", reason: "Claude AI usage limit reached", resume_at: 1767240000 }] }, body: `
    ${runA} const bar = __q("#paused-bar"), text = bar ? bar.textContent : "", stop = !!__q("#stop");
    __q("#wake").click(); await __sleep(900);
    return { ok: !!bar && text.includes("goes on by itself at") && text.includes("usage limit reached") && stop
               && __count("wake_run") === 1 && __q("#run-badge").textContent === "running" && !__q("#paused-bar"),
             detail: "bar=" + !!bar + " stop=" + stop + " wake_run=" + __count("wake_run") + " badge=" + __q("#run-badge").textContent };` },
  { name: "Pause on a running run, then the header's Resume", cfg: {}, body: `
    ${runA} const before = !!__q("#pause") && !__q("#unpause");
    __q("#pause").click(); await __until(() => __q("#unpause"));
    const bar = __q("#paused-bar"), text = bar ? bar.textContent : "";
    const paused = __q("#run-badge").textContent === "paused" && !__q("#pause") && !!__q("#stop") && !__q("#wake");
    __q("#unpause").click(); await __until(() => __q("#pause"));
    return { ok: before && paused && text.includes("Pausing") && text.includes("time budget") && __count("pause_run") === 1
               && __calls.find((x) => x.cmd === "pause_run").args.space === "/demo/.practorum/run-a" && __count("wake_run") === 1 && !__q("#paused-bar"),
             detail: "before=" + before + " paused=" + paused + " bar=" + JSON.stringify(text.slice(0, 80)) + " wake=" + __count("wake_run") };` },
  { name: "a run paused by the user says so, without the usage-limit wording", cfg: { runStatus: "paused", logTail: [
      { ts: "2026-01-01T00:01:00Z", event: "run_paused", reason: "paused by you" }] }, body: `
    ${runA} const text = __q("#paused-bar") ? __q("#paused-bar").textContent : "";
    return { ok: text.includes("Paused by you") && !text.includes("usage limit") && !!__q("#unpause") && !__q("#wake"), detail: JSON.stringify(text.slice(0, 100)) };` },
  { name: "a feature shows what must hold before and what shows it is done, in its panel and in the plan review", cfg: { ...PLAN, features: [{ ...PLAN.features[0],
      description: "Add a login form", preconditions: ["the users table exists"], expected: ["a wrong password shows an error", "a right one opens the dashboard"],
      checks: [{ ...PLAN.features[0].checks[0], proves: [1, 2] }, { ...PLAN.features[0].checks[2], proves: [2] }] }] }, body: `
    ${runA} const plan = __q("#board .plan-detail"), ptext = plan ? plan.textContent : "";
    const inButton = !!__q("#board .feat .plan-detail") || __q("#board .feat").textContent.includes("Add a login form");
    __q("#board .feat").click(); await __until(() => __q("[data-slot=sheet-content] .feature-detail"));
    const sheet = __q("[data-slot=sheet-content] .feature-detail"), items = sheet ? [...sheet.querySelectorAll(".expected li")].map((l) => l.textContent) : [];
    return { ok: ptext.includes("Add a login form") && ptext.includes("the users table exists") && ptext.includes("a right one opens the dashboard") && !inButton
               && !!sheet && sheet.querySelector(".preconditions").textContent.includes("the users table exists")
               && items.length === 2 && items[0].endsWith("proven by c1") && items[1].endsWith("proven by c1, c3"),
             detail: "plan=" + JSON.stringify(ptext.slice(0, 120)) + " inButton=" + inButton + " items=" + JSON.stringify(items) };` },
  { name: "selecting plan text offers Comment, which quotes it in the request-changes box", cfg: { ...PLAN, features: [{ ...PLAN.features[0], description: "Add a login form", expected: ["a wrong password shows an error"] }] }, body: `
    ${runA} const li = __q("#board .plan-detail .expected li"), r = document.createRange();
    r.setStart(li.firstChild, 2); r.setEnd(li.firstChild, 16);   // "wrong password"
    const sel = document.getSelection(); sel.removeAllRanges(); sel.addRange(r);
    await __until(() => __q("#quote-comment"));
    const btn = __q("#quote-comment"); btn && btn.click(); await __until(() => __q("#revise-text"));
    const t = __q("#revise-text"), v = t ? t.value : "", focused = document.activeElement === t;
    // a selection outside the plan offers nothing
    const r2 = document.createRange(); r2.selectNodeContents(__q("#run-title")); sel.removeAllRanges(); sel.addRange(r2); await __sleep(150);
    return { ok: !!btn && v === "> wrong password\\n" && focused && !__q("#quote-comment") && !!__q(".comment-feature"),
             detail: "btn=" + !!btn + " value=" + JSON.stringify(v) + " focused=" + focused + " outside=" + !!__q("#quote-comment") };` },
  { name: "Request changes sends the user's notes, with a feature named by its Comment button", cfg: PLAN, body: `
    ${runA} __q("#request-changes").click(); await __sleep(150);
    __q(".comment-feature").click(); await __sleep(100);
    const t = __q("#revise-text"); const pre = t.value;
    __set(t, pre + "split it into two smaller steps"); await __sleep(50);
    __q("#revise-send").click(); await __sleep(400);
    const c = __calls.find((x) => x.cmd === "revise_run");
    return { ok: pre === "- f1: " && !!c && c.args.feedback === "- f1: split it into two smaller steps" && c.args.space === "/demo/.practorum/run-a" && !__q("#revise-text"),
             detail: "prefill=" + JSON.stringify(pre) + " sent=" + JSON.stringify(c && c.args.feedback) };` },
  { name: "a feature shows its builder's transcript: messages, commands and their output", cfg: { runStatus: "done", logTail: [
      { ts: "2026-01-01T00:00:02Z", event: "spawn", feature: "f1", attempt: 1 },
      { ts: "2026-01-01T00:00:03Z", event: "agent_message", feature: "f1", text: "Adding **the** endpoint" },
      { ts: "2026-01-01T00:00:04Z", event: "tool_call", feature: "f1", id: "t1", name: "Bash", detail: "npm test", status: "running" },
      { ts: "2026-01-01T00:00:05Z", event: "tool_result", feature: "f1", id: "t1", ok: true, output: "12 passing" }] }, body: `
    ${runA} __q("#board .feat").click(); await __sleep(400);
    const tr = __q("#feature-transcript"), text = tr ? tr.textContent : "";
    const row = [...tr.querySelectorAll(".e-tool_call button")].find((b) => b.textContent.includes("npm test"));
    row.click(); await __sleep(150);
    return { ok: text.includes("Adding the endpoint") && !!tr.querySelector("strong") && tr.textContent.includes("12 passing"),
             detail: tr.textContent.slice(0, 160) };` },
  { name: "the run's Changes tab shows its diff, and line comments start a follow-up run", cfg: { runStatus: "done", diff: "diff --git a/app.py b/app.py\nindex 1..2 100644\n--- a/app.py\n+++ b/app.py\n@@ -1,2 +1,2 @@\n def hello():\n-    return 1\n+    return 2\ndiff --git a/new.txt b/new.txt\nnew file mode 100644\n--- /dev/null\n+++ b/new.txt\n@@ -0,0 +1 @@\n+fresh\n", logTail: [
      { ts: "2026-01-01T00:00:02Z", event: "worker_start", feature: "f1", base: "aaaaaaa1111" },
      { ts: "2026-01-01T00:00:09Z", event: "merged", feature: "f1", commitId: "c1", head: "bbbbbbb2222" }] }, body: `
    ${runA} __q('[data-tab="changes"]').click(); await __sleep(400);
    const c = __calls.find((x) => x.cmd === "git_diff"), files = document.querySelectorAll(".diff-file").length;
    document.querySelectorAll(".comment-line")[2].click(); await __sleep(100);   // "+    return 2"
    __set(document.querySelector("#diff-view textarea"), "return 3 instead"); await __sleep(50);
    __q(".save-comment").click(); await __sleep(100); __q("#send-review").click(); await __sleep(400);
    const brief = __q("#brief") ? __q("#brief").value : "";
    return { ok: !!c && c.args.from === "aaaaaaa1111" && c.args.to === "bbbbbbb2222" && c.args.cwd === "/demo" && files === 2
               && brief.includes("app.py:2") && brief.includes("return 2") && brief.includes("return 3 instead"),
             detail: "files=" + files + " brief=" + JSON.stringify(brief.slice(0, 160)) };` },
  { name: "a diff remembers Viewed files per content, filters, collapses, splits, and colors code lazily", cfg: { runStatus: "done", diff: DIFF, logTail: MERGED }, body: `
    ${runA} const loaded = () => performance.getEntriesByType("resource").some((e) => /highlight-.*\\.js/.test(e.name));
    const before = loaded();
    __q('[data-tab="changes"]').click(); await __until(() => __q("#diff-view .hljs-keyword"));
    const colored = !!__q("#diff-view .hljs-keyword") && loaded();
    const file = (p) => __q('.diff-file[data-path="' + p + '"]');
    file("app.py").querySelector(".diff-viewed").click(); await __sleep(50);
    const collapsed = !file("app.py").querySelector(".comment-line") && !!file("new.txt").querySelector(".comment-line");
    const count = __q("#diff-viewed").textContent;
    __set(__q("#diff-filter"), "NEW"); await __sleep(50); const filtered = [...document.querySelectorAll(".diff-file")].map((x) => x.dataset.path).join();
    __set(__q("#diff-filter"), ""); await __sleep(50);
    __q("#diff-collapse").click(); await __sleep(50); const none = document.querySelectorAll(".diff-file .comment-line").length;
    __q("#diff-expand").click(); await __sleep(50); const both = !!file("app.py").querySelector(".comment-line") && !!file("new.txt").querySelector(".comment-line");
    __q('[data-layout="split"]').click(); await __sleep(50);
    const rows = file("app.py").querySelectorAll(".grid-cols-2").length;   // def hello() | -return 1 next to +return 2
    // leave and come back: the Viewed mark and the layout are remembered
    __q('[role="tab"]').click(); await __sleep(100); __q('[data-tab="changes"]').click(); await __until(() => __q("#diff-view"));
    const kept = file("app.py").querySelector(".diff-viewed").checked && !file("app.py").querySelector(".comment-line") && !!__q('[data-layout="split"][aria-pressed="true"]');
    // the same file with other content is not viewed any more
    __cfg.diff = __cfg.diff.replace("return 2", "return 22"); __q('[role="tab"]').click(); await __sleep(100); __q('[data-tab="changes"]').click(); await __until(() => __q("#diff-view"));
    const fresh = !file("app.py").querySelector(".diff-viewed").checked && __q("#diff-viewed").textContent === "0 of 2 viewed";
    // a line comment still works in the split layout
    [...file("app.py").querySelectorAll(".comment-line")].find((b) => b.parentElement.textContent.includes("return 22")).click(); await __sleep(50);
    __set(document.querySelector("#diff-view textarea"), "keep it 2"); await __sleep(50);
    __q(".save-comment").click(); await __sleep(50); __q("#send-review").click(); await __sleep(400);
    const brief = __q("#brief") ? __q("#brief").value : "";
    return { ok: !before && colored && collapsed && count === "1 of 2 viewed" && filtered === "new.txt" && none === 0 && both && rows === 2 && kept && fresh
               && brief.includes("app.py:2") && brief.includes("keep it 2"),
             detail: "lazy=" + !before + "/" + colored + " collapsed=" + collapsed + " count=" + count + " filter=" + filtered + " collapse all=" + none + " expand all=" + both
               + " split rows=" + rows + " remembered=" + kept + " new content=" + fresh + " brief=" + JSON.stringify(brief.slice(0, 80)) };` },
  { name: "a chat's Changes panel sends line comments to the agent and commits", cfg: { chatCwd: "/demo", diff: "diff --git a/app.py b/app.py\nindex 1..2 100644\n--- a/app.py\n+++ b/app.py\n@@ -1,2 +1,2 @@\n def hello():\n-    return 1\n+    return 2\ndiff --git a/new.txt b/new.txt\nnew file mode 100644\n--- /dev/null\n+++ b/new.txt\n@@ -0,0 +1 @@\n+fresh\n" }, body: `
    ${toChat} __q("#chat-changes").click(); await __sleep(500);
    document.querySelectorAll(".comment-line")[3].click(); await __sleep(100);   // "+fresh"
    __set(document.querySelector("#diff-view textarea"), "give it a header"); await __sleep(50);
    __q(".save-comment").click(); await __sleep(100);
    __set(__q("#commit-message"), "wip"); await __sleep(50); __q("#git-commit").click(); await __sleep(300);
    const commit = __calls.find((x) => x.cmd === "git_commit");
    __q("#send-review").click(); await __sleep(400);
    const sent = __calls.find((x) => x.cmd === "send_chat");
    return { ok: !!commit && commit.args.message === "wip" && commit.args.push === false && commit.args.cwd === "/demo"
               && !!sent && sent.args.message.includes("new.txt:1") && sent.args.message.includes("give it a header"),
             detail: "commit=" + JSON.stringify(commit && commit.args) + " sent=" + JSON.stringify(sent && sent.args.message.slice(0, 120)) };` },
  { name: "a chat's Changes panel switches between uncommitted, last commit, branch and a picked commit", cfg: { chatCwd: "/demo", diff: DIFF }, body: `
    ${toChat} __q("#chat-changes").click(); await __until(() => __q("#diff-view"));
    const diffs = () => __calls.filter((x) => x.cmd === "git_diff").map((x) => x.args);
    const mode = async (m) => { __q('#diff-mode [data-mode="' + m + '"]').click(); await __until(() => __q("#diff-view .diff-file")); await __sleep(100); };
    await mode("last"); await mode("branch"); const branch = __q("#diff-branch") ? __q("#diff-branch").textContent : "";
    await mode("commit"); __q("#diff-commit").click(); await __sleep(200);
    [...document.querySelectorAll('[role="option"]')].find((o) => o.textContent.includes("first")).click(); await __sleep(300);
    // a line comment still works in a commit's diff
    document.querySelectorAll(".comment-line")[3].click(); await __sleep(100);
    __set(document.querySelector("#diff-view textarea"), "why this?"); await __sleep(50);
    __q(".save-comment").click(); await __sleep(100); __q("#send-review").click(); await __sleep(400);
    const sent = __calls.find((x) => x.cmd === "send_chat"), d = diffs(), c = "c".repeat(40), b = "b".repeat(40);
    const last = d.find((x) => x.to === c), br = d.find((x) => x.from === "a".repeat(40)), picked = d.find((x) => x.to === b);
    return { ok: !d[0].from && !d[0].to && !!last && last.from === b && !!br && !br.to && branch.includes("origin/main")
               && !!picked && picked.from === "4b825dc642cb6eb9a060e54bf8d69288fbee4904" && !!sent && sent.args.message.includes("why this?"),
             detail: "diffs=" + JSON.stringify(d).slice(0, 300) + " branch=" + JSON.stringify(branch) + " sent=" + !!sent };` },
  { name: "a plan that waits shows the commands it will run and asks first", cfg: PLAN, body: `
    ${runA} const bar = __q("#approve-bar"), cmds = bar ? [...bar.querySelectorAll(".cmd")].map((x) => x.textContent) : [];
    return { ok: !!bar && cmds.length === 1 && cmds[0] === "npm test" && !__q("#stop")
               && __q("#run-badge").textContent === "needs approval" && __count("approve_run") === 0,
             detail: "bar=" + !!bar + " cmds=" + JSON.stringify(cmds) + " badge=" + __q("#run-badge").textContent };` },
  { name: "a waiting plan also lists the whole-repo check commands", cfg: { ...PLAN, logTail: [{ event: "plan_ready", commands: ["npm test", "pytest -q"] }] }, body: `
    ${runA} const cmds = [...__q("#approve-bar").querySelectorAll(".cmd")].map((x) => x.textContent);
    return { ok: JSON.stringify(cmds) === '["npm test","pytest -q"]', detail: "cmds=" + JSON.stringify(cmds) };` },
  { name: "a finished run groups features by stage, shows its checks, notes and re-plans", cfg: { runStatus: "done",
      features: [{ id: "f1a", milestone: "core", status: "validated" }, { id: "f2", milestone: "ui", status: "validated" },
                 { id: "fix-core", milestone: "core", status: "validated" }],
      logTail: [{ event: "replan", feature: "f1", into: ["f1a"] },
                { event: "milestone_check", milestone: "core", ok: false, detail: "suite (exit 1)", repair: "fix-core" },
                { event: "milestone_check", milestone: "core", ok: true, detail: "passed" },
                { event: "milestone_check", milestone: "ui", ok: false, detail: "suite (exit 2)" },
                { event: "run_done", notes: [{ feature: "f1a", kind: "left_undone", text: "dark mode" },
                                             { feature: "f2", kind: "issues_found", text: "flaky test" }] }] }, body: `
    ${runA} const groups = [...document.querySelectorAll("#board .mgroup")].map((g) =>
      g.querySelector(".milestone").textContent + ":" + [...g.querySelectorAll(".feat")].length);
    const notes = __q("#run-notes"), undone = notes && notes.querySelector(".left_undone"), issues = notes && notes.querySelector(".issues_found");
    ${logTab} const lines = [...document.querySelectorAll("#term .ln")].map((x) => x.textContent);
    return { ok: JSON.stringify(groups) === '["Stage · coreWhole-repo check passed:2","Stage · uiWhole-repo check failed:1"]'
               && !!undone && undone.textContent.includes("Left undone") && undone.textContent.includes("dark mode")
               && !!issues && issues.textContent.includes("Issues found") && issues.textContent.includes("flaky test")
               && lines.some((l) => l.includes("Re-planned f1 → f1a")) && lines.some((l) => l.includes("Whole-repo check failed · core · repair fix-core added")),
             detail: "groups=" + JSON.stringify(groups) + " notes=" + (notes ? notes.textContent : "none") };` },
  { name: "a run without stages shows no stage headers", cfg: {}, body: `
    ${runA} return { ok: !!__q("#board .feat") && !__q("#board .milestone") && !__q("#run-notes"), detail: "headers=" + document.querySelectorAll("#board .milestone").length };` },
  { name: "Approve starts the build and the view follows it", cfg: PLAN, body: `
    ${runA} const reads = __count("read_run"); __q("#approve-yes").click(); __q("#approve-yes").click(); await __sleep(900);
    const c = __calls.filter((x) => x.cmd === "approve_run");
    return { ok: c.length === 1 && c[0].args.space === "/demo/.practorum/run-a" && !__q("#approve-bar")
               && __q("#run-badge").textContent === "running" && __count("read_run") > reads + 1,
             detail: "approve_run=" + c.length + " bar=" + !!__q("#approve-bar") + " badge=" + __q("#run-badge").textContent };` },
  { name: "Reject ends the run without a build", cfg: PLAN, body: `
    ${runA} __q("#approve-no").click(); await __until(() => __q("#reject-confirm-yes")); __q("#reject-confirm-yes").click(); await __sleep(500);
    return { ok: __count("reject_run") === 1 && __count("approve_run") === 0 && !__q("#approve-bar")
               && __q("#run-badge").textContent === "failed",
             detail: "reject_run=" + __count("reject_run") + " badge=" + __q("#run-badge").textContent };` },
  { name: "a running run shows no approval bar", cfg: {}, body: `
    ${runA} return { ok: !!__q("#run-badge") && !__q("#approve-bar"), detail: "bar=" + !!__q("#approve-bar") };` },
  { name: "a new run asks for approval unless the setting is off", cfg: {}, body: `
    ${startNew} return { ok: !!c && c.args.approve === true, detail: "approve=" + (c ? c.args.approve : "no call") };` },
  { name: "with the setting off a new run builds at once", cfg: { settings: { approvePlan: false } }, body: `
    ${startNew} return { ok: !!c && c.args.approve === false, detail: "approve=" + (c ? c.args.approve : "no call") };` },
  { name: "a new run sends the run defaults for plan, build and review", cfg: { settings: { engine: "claude-code", validator: "codex",
      planModel: "claude-haiku-5-5", effort: "high", planEffort: "low", validatorEffort: "medium" } }, body: `
    ${startNew} const a = c ? c.args : {};
    return { ok: a.planModel === "claude-haiku-5-5" && a.effort === "high" && a.planEffort === "low" && a.validatorEffort === "medium"
               && a.model === "" && a.validator === "codex",
             detail: JSON.stringify(a) };` },
  { name: "an agent's question shows as a card at the top, notifies once, and the picked option answers it", cfg: { logTail: [
      { ts: "2026-01-01T00:00:02Z", event: "question", feature: "f1", id: "q-abc1", text: "Postgres or SQLite?", options: ["Postgres", "SQLite"] }] }, body: `
    ${runA} await __until(() => __q(".question-card"));
    const card = __q(".question-card"), text = card ? card.textContent : "";
    [...card.querySelectorAll(".q-option")].find((b) => b.textContent === "SQLite").click();
    await __until(() => !__q(".question-card")); await __until(() => __notes.length); await __sleep(300);   // a second note would show by now
    const c = __calls.find((x) => x.cmd === "answer_question"), a = c ? c.args : {};
    return { ok: text.includes("Postgres or SQLite?") && __notes.filter((n) => n.includes("Postgres or SQLite?")).length === 1
               && a.space === "/demo/.practorum/run-a" && a.id === "q-abc1" && a.text === "SQLite" && !a.chat && !__q(".question-card"),
             detail: "notes=" + JSON.stringify(__notes) + " args=" + JSON.stringify(a) };` },
  { name: "a typed answer is sent with Enter", cfg: { logTail: [
      { ts: "2026-01-01T00:00:02Z", event: "question", feature: "f1", id: "q-abc2", text: "Which port?" }] }, body: `
    ${runA} await __until(() => __q(".q-answer"));
    __set(__q(".q-answer"), "  8080 "); await __sleep(20); __key(__q(".q-answer"), "Enter"); await __sleep(200);
    const c = __calls.find((x) => x.cmd === "answer_question");
    return { ok: !!c && c.args.id === "q-abc2" && c.args.text === "8080" && !__q(".q-option"), detail: JSON.stringify(c && c.args) };` },
  { name: "answered questions show in the feature transcript, with the builder's sandbox", cfg: { runStatus: "done", logTail: [
      { ts: "2026-01-01T00:00:02Z", event: "worker_start", feature: "f1", sandbox: "sandbox-exec" },
      { ts: "2026-01-01T00:00:03Z", event: "question", feature: "f1", id: "q-1", text: "Tabs or spaces?" },
      { ts: "2026-01-01T00:00:04Z", event: "answer", feature: "f1", id: "q-1", text: "spaces" }] }, body: `
    ${runA} const cards = document.querySelectorAll(".question-card").length;
    __q("#board .feat").click(); await __sleep(400);
    const tr = __q("#feature-transcript"), q = tr && tr.querySelector(".e-question"), a = tr && tr.querySelector(".e-answer");
    return { ok: cards === 0 && !!q && q.textContent.includes("Tabs or spaces?") && !!a && a.textContent.includes("You answered: spaces")
               && __q("#feature-sandbox").textContent === "Sandboxed (sandbox-exec)",
             detail: "cards=" + cards + " transcript=" + (tr ? tr.textContent.slice(0, 120) : "none") + " sandbox=" + (__q("#feature-sandbox") || {}).textContent };` },
  { name: "a chat's permission question offers Allow and Deny, and Allow answers it", cfg: { chatRunning: true, chatTail: [
      { event: "question", id: "q-old", text: "Which color?" }, { event: "answer", id: "q-old", text: "blue" },
      { event: "question", kind: "permission", id: "q-p1", tool: "Bash", text: "Allow Bash?", input: { command: "rm -r build" } }] }, body: `
    ${toChat} await __until(() => __q(".question-card"));
    const cards = document.querySelectorAll(".question-card"), card = cards[0];
    const shown = card.textContent, deny = !!card.querySelector(".q-deny"), thread = __q("#chat-thread").textContent;
    card.querySelector(".q-allow").click(); await __until(() => !__q(".question-card")); await __until(() => __notes.length);
    const c = __calls.find((x) => x.cmd === "answer_question"), a = c ? c.args : {};
    return { ok: cards.length === 1 && shown.includes("Bash") && shown.includes("rm -r build") && deny && thread.includes("You answered: blue")
               && a.chat === "c1" && a.id === "q-p1" && a.text === "allow" && !a.space && __notes.some((n) => n.includes("Allow Bash?")),
             detail: "cards=" + cards.length + " args=" + JSON.stringify(a) + " notes=" + JSON.stringify(__notes) };` },
  { name: "the sandbox is on for a new run unless the setting is off", cfg: {}, body: `
    ${startNew} const on = c ? c.args.sandbox : "no call";
    __q('.mtab[data-mode="settings"]').click(); await __sleep(150); __q("#set-sandbox").click(); await __sleep(50);
    const saved = JSON.parse(localStorage.getItem("practorum.settings") || "{}").sandbox;
    return { ok: on === true && saved === false, detail: "start_run sandbox=" + on + " saved=" + saved };` },
  { name: "with the sandbox setting off a new run says so", cfg: { settings: { sandbox: false } }, body: `
    ${startNew} return { ok: !!c && c.args.sandbox === false, detail: "sandbox=" + (c ? c.args.sandbox : "no call") };` },
  { name: "worktree settings load for the repo and save what the form says", cfg: {}, body: `
    practorum.setRepo("/demo"); __q('.mtab[data-mode="settings"]').click(); await __sleep(100); __q('[data-tab="worktrees"]').click(); await __sleep(200);
    const loaded = __q("#wt-copy").value;
    __set(__q("#wt-copy"), ".env\\n  node_modules \\n\\n"); __set(__q("#wt-setup"), "npm ci --silent"); await __sleep(20);
    __q("#wt-save").click(); await __until(() => __count("write_worktree_profiles"));
    const w = __calls.find((x) => x.cmd === "write_worktree_profiles"), a = w ? { repo: w.args.repo, ...w.args.profiles[0] } : {};
    return { ok: loaded === ".env" && a.repo === "/demo" && JSON.stringify(a.copy) === '[".env","node_modules"]' && a.setup === "npm ci --silent",
             detail: "loaded=" + JSON.stringify(loaded) + " saved=" + JSON.stringify(a) };` },
  { name: "a pushed change shows new rows at once, and the slow fallback poll stays quiet", cfg: { push: true, logLines: 3 }, body: `
    ${runA} ${logTab} await __sleep(700); const term = __q("#term"), n = term.children.length;   // the first read may still use the fast pace
    const reads = __count("read_run"); await __sleep(1500); const quiet = __count("read_run") - reads;
    __on["run-changed"]({ payload: "/demo/.practorum/run-old" }); await __sleep(100); const other = __count("read_run") - reads - quiet;
    __cfg.logTail = [{ ts: "2026-01-01T00:00:02Z", event: "agent_message", text: "pushed line" }];
    const t0 = performance.now(); __on["run-changed"]({ payload: "/demo/.practorum/run-a" });
    await __until(() => term.textContent.includes("pushed line"), 1000); const dt = performance.now() - t0;
    const lists = __count("list_runs"); __on["runs-changed"]({ payload: "/demo" }); await __sleep(100);
    const watched = __calls.filter((x) => x.cmd.startsWith("watch_")).map((x) => x.cmd).join();
    return { ok: quiet === 0 && other === 0 && term.textContent.includes("pushed line") && dt < 300 && __count("list_runs") >= lists + 1   /* the 4 s fallback list read may land in the same moment */
               && watched === "watch_runs,watch_run",
             detail: "reads in 1.5 s without events=" + quiet + " reads for another run=" + other + " shown after " + dt.toFixed(0) + "ms list reads=" + (__count("list_runs") - lists) + " watched=" + watched };` },
  { name: "a pushed chat change shows the new message at once; closing the chat unwatches it", cfg: { push: true, chatRunning: true }, body: `
    ${toChat} const th = __q("#chat-thread"), reads = __count("read_chat"); await __sleep(1500); const quiet = __count("read_chat") - reads;
    __chats.c1.messages.push({ event: "agent_message", text: "pushed reply" });
    const t0 = performance.now(); __on["chat-changed"]({ payload: "c1" });
    await __until(() => th.textContent.includes("pushed reply"), 1000); const dt = performance.now() - t0;
    document.querySelectorAll("#chatlist .run")[1].click(); await __sleep(300);
    const un = __calls.filter((x) => x.cmd === "unwatch").map((x) => x.args.target).join();
    return { ok: quiet === 0 && th.textContent.includes("pushed reply") && dt < 300 && un === "c1",
             detail: "reads in 1.5 s without events=" + quiet + " shown after " + dt.toFixed(0) + "ms unwatched=" + un };` },
  { name: "a color preset, accent, text size, density and motion apply at once and are saved", cfg: {}, body: `
    __q('.mtab[data-mode="settings"]').click(); await __sleep(100); __q('[data-tab="appearance"]').click(); await __sleep(150);
    const h = document.documentElement, v = (n) => getComputedStyle(h).getPropertyValue(n).trim();
    const before = v("--background");
    __q('#preset-picker [data-id="navy"]').click(); await __sleep(80);
    const navyDark = v("--background"), card = __q('#preset-picker [data-id="forest"] [data-preset="forest"]');
    const preview = getComputedStyle(card).backgroundColor;   // a card shows its own preset, whatever is on
    [...__q("#theme-picker").children].find((b) => b.textContent === "Light").click(); await __sleep(80);
    const navyLight = v("--background");
    __q('#accent-picker [data-accent="orange"]').click(); __q('#set-text-size [data-value="l"]').click();
    __q('#set-density [data-value="compact"]').click(); __q('#set-motion [data-value="on"]').click(); await __sleep(80);
    const custom = __q("#accent-custom"); __set(custom, "#ffff00"); custom.dispatchEvent(new Event("change", { bubbles: true })); await __sleep(80);
    const saved = JSON.parse(localStorage.getItem("practorum.settings"));
    const motion = getComputedStyle(__q("#preset-picker button")).transitionDuration;
    return { ok: before === "#18191b" && navyDark === "#0f1626" && navyLight === "#f5f8fd" && preview === "rgb(17, 24, 20)"
               && getComputedStyle(h).fontSize === "17px" && h.dataset.density === "compact" && motion === "0s"
               && v("--brand") === "#666600" && v("--ring") === "#666600"
               && saved.preset === "navy" && saved.theme === "light" && saved.accent === "#ffff00" && saved.textSize === "l" && saved.density === "compact" && saved.reduceMotion === "on",
             detail: "bg " + before + " -> " + navyDark + " / " + navyLight + " preview=" + preview + " brand=" + v("--brand") + " size=" + getComputedStyle(h).fontSize
               + " motion=" + motion + " saved=" + JSON.stringify(saved) };` },
  { name: "the saved appearance is on the page before the app runs, so nothing flashes",
    cfg: { settings: { theme: "light", preset: "forest", textSize: "s", uiFont: "serif", accent: "blue" } }, body: `
    const b = window.__boot || {}, font = getComputedStyle(document.body).fontFamily;
    return { ok: b.dark === false && b.preset === "forest" && b.size === "s" && b.font === "serif" && b.brand === "#1f5fbf" && b.appRan === false
               && font.startsWith("ui-serif") && !!__q('.mtab[data-mode="runs"]'),
             detail: JSON.stringify(b) + " font=" + font };` },
  { name: "the diff layout chosen in Settings → Diffs is how the next diff opens", cfg: { runStatus: "done", diff: DIFF, logTail: MERGED }, body: `
    __q('.mtab[data-mode="settings"]').click(); await __sleep(100); __q('[data-tab="diffs"]').click(); await __until(() => __q("#set-diff"));
    __q('#set-diff [data-value="split"]').click(); await __sleep(50);
    ${runA} __q('[data-tab="changes"]').click(); await __until(() => __q('#diff-view [data-layout="split"]'));
    return { ok: localStorage.getItem("practorum.diffSplit") === "true" && !!__q('[data-layout="split"][aria-pressed="true"]'),
             detail: "stored=" + localStorage.getItem("practorum.diffSplit") + " split shown=" + !!__q('[data-layout="split"][aria-pressed="true"]') };` },
  { name: "notification switches gate every notification, and the sound goes with it", cfg: { chatRunning: true, chatTail: [
      { event: "question", kind: "permission", id: "q-p9", tool: "Bash", text: "Allow Bash?", input: { command: "ls" } }] }, body: `
    __q('.mtab[data-mode="settings"]').click(); await __sleep(100); __q('[data-tab="notifications"]').click(); await __sleep(150);
    __q("#notify-question").click(); __q("#notify-sound-on").click(); await __sleep(80);
    __q("#notify-test").click(); await __sleep(80);
    const saved = JSON.parse(localStorage.getItem("practorum.settings"));
    ${toChat} await __until(() => __q(".question-card")); await __sleep(200);
    const gated = !__notes.some((n) => n.includes("Allow Bash?"));
    __q('.mtab[data-mode="settings"]').click(); await __sleep(100); __q('[data-tab="notifications"]').click(); await __sleep(150);
    __q("#notify-question").click(); await __sleep(50);
    __chats.c1.messages.push({ event: "question", kind: "permission", id: "q-p10", tool: "Bash", text: "Allow it?", input: { command: "pwd" } });
    ${toChat} await __until(() => __notes.length > 1, 2000);   // with the switch back on, a new question notifies
    return { ok: saved.notify.question === false && saved.notifySound === "Glass" && __notes[0] === "practorum: Notifications are on. [Glass]" && gated
               && __notes.some((n) => n.startsWith("The agent asks for permission") && n.endsWith("[Glass]")),
             detail: "saved=" + JSON.stringify({ notify: saved.notify, sound: saved.notifySound }) + " notes=" + JSON.stringify(__notes) };` },
  { name: "a model source is added with its key kept out of the page, tested, and its models show in the picker", cfg: { settings: { engine: "codex" } }, body: `
    __q('.mtab[data-mode="settings"]').click(); await __sleep(100); __q('[data-tab="models"]').click(); await __sleep(150);
    __q("#prov-new").click(); await __sleep(300);
    const url = __q("#prov-url").value;
    __set(__q("#prov-key"), "sk-or-test-1"); __set(__q("#prov-models"), "qwen/qwen3-coder\\nopenai/gpt-oss-120b"); await __sleep(30);
    __q("#prov-save").click(); await __sleep(300);
    const c = __calls.find((x) => x.cmd === "save_provider"), a = c ? c.args : {};
    __q(".prov-row .prov-test").click(); await __until(() => __q(".prov-test-result").textContent.includes("models"));
    const tested = __q(".prov-test-result").textContent;
    __q('[data-tab="engines"]').click(); await __sleep(150); __q("#set-build-model").click(); await __sleep(250);
    const label = [...document.querySelectorAll('[data-slot="select-label"]')].map((l) => l.textContent).join();
    [...document.querySelectorAll('[role="option"]')].find((o) => o.textContent === "qwen/qwen3-coder").click(); await __sleep(150);
    const s = localStorage.getItem("practorum.settings");
    return { ok: url === "https://openrouter.ai/api/v1" && a.key === "sk-or-test-1" && a.original === null && a.provider.kind === "openrouter"
               && JSON.stringify(a.provider.models) === '["qwen/qwen3-coder","openai/gpt-oss-120b"]' && tested.includes("2 models available")
               && label === "OpenRouter" && JSON.parse(s).model === "@openrouter/qwen/qwen3-coder" && !s.includes("sk-or-test") && !__q("#prov-key"),
             detail: "url=" + url + " saved=" + JSON.stringify(a) + " test=" + tested + " groups=" + label + " model=" + JSON.parse(s).model };` },
  { name: "OpenRouter is connected from one button, with a cancel, and tested at once", cfg: {}, body: `
    __q('.mtab[data-mode="settings"]').click(); await __sleep(100); __q('[data-tab="models"]').click(); await __until(() => __q("#prov-connect"));
    __q("#prov-connect").click(); await __until(() => __q("#prov-connect-cancel"));
    const waiting = !__q("#prov-connect");
    __q("#prov-connect-cancel").click(); await __until(() => __q("#prov-connect")); await __sleep(150);
    const quiet = !document.querySelector("[data-sonner-toast]");
    __q("#prov-connect").click(); await __until(() => __q("#prov-connect-cancel")); __signIn("HTTP 403"); await __until(() => document.querySelector("[data-sonner-toast]"));
    const said = document.querySelector("[data-sonner-toast]").textContent;
    await __until(() => __q("#prov-connect")); __q("#prov-connect").click(); await __until(() => __q("#prov-connect-cancel")); __signIn(); await __until(() => __q(".prov-row"));
    await __until(() => __q(".prov-test-result").textContent.includes("models available"));
    const tests = __calls.filter((x) => x.cmd === "test_provider").map((x) => x.args.id).join(), rows = document.querySelectorAll(".prov-row").length;
    return { ok: waiting && quiet && said.includes("Could not connect: HTTP 403") && tests === "openrouter" && rows === 1 && !!__q("#prov-connect"),
             detail: JSON.stringify({ waiting, quiet, said, tests, rows }) };` },
  { name: "editing a model source keeps its saved key unless it is replaced", cfg: { providers: [
      { id: "gw", name: "Gateway", kind: "anthropic", base_url: "https://gw.example.test", models: ["m1"], key: { keychain: true } }] }, body: `
    __q('.mtab[data-mode="settings"]').click(); await __sleep(100); __q('[data-tab="models"]').click(); await __sleep(200);
    __q('.prov-row [aria-label="Actions for Gateway"]').click(); await __sleep(200);
    [...document.querySelectorAll('[role="menuitem"]')].find((m) => m.textContent === "Edit").click(); await __sleep(300);
    const masked = !__q("#prov-key") && !!__q("#prov-key-replace");
    __set(__q("#prov-models"), "m1\\nm2"); await __sleep(20); __q("#prov-save").click(); await __sleep(300);
    const a = (__calls.find((x) => x.cmd === "save_provider") || {}).args || {};
    __q(".prov-row .prov-test").click(); await __until(() => __q(".prov-test-result").textContent.includes("401"));
    return { ok: masked && a.key === null && a.original === "gw" && a.provider.models.join() === "m1,m2" && __q(".prov-test-result").textContent === "HTTP 401: Bearer ••••",
             detail: "masked=" + masked + " args=" + JSON.stringify(a) + " test=" + __q(".prov-test-result").textContent };` },
  // color presets: one dark, two light with accents, the custom one as far from readable as it gets
  { name: "no serious accessibility problems with the navy preset, dark, orange accent", cfg: { ...AXE_CFG, ...REVIEW_CFG, inbox: INBOX, diff: DIFF, logTail: [...AXE_CFG.logTail, ...MERGED], settings: { theme: "dark", preset: "navy", accent: "orange" }, axe: true }, body: axeTour },
  { name: "no serious accessibility problems with the parchment preset, light", cfg: { ...AXE_CFG, ...REVIEW_CFG, inbox: INBOX, diff: DIFF, logTail: [...AXE_CFG.logTail, ...MERGED], settings: { theme: "light", preset: "parchment" }, axe: true }, body: axeTour },
  { name: "no serious accessibility problems with the plum preset, light, a pale custom accent", cfg: { ...AXE_CFG, ...REVIEW_CFG, inbox: INBOX, diff: DIFF, logTail: [...AXE_CFG.logTail, ...MERGED], settings: { theme: "light", preset: "plum", accent: "#ffff66" }, axe: true }, body: axeTour },
  { name: "reviews list the project's open pull requests per list, with checks; gh errors show plainly", cfg: REVIEW_CFG, body: `
    ${toReviews} const rows = [...document.querySelectorAll(".pr-row")].map((r) => r.textContent);
    const failIcon = !!__q('.pr-row[data-number="12"] [aria-label="A check failed"]');
    __q('[data-list="mine"]').click(); await __until(() => document.querySelectorAll(".pr-row").length === 1);
    __q('[data-list="all"]').click(); await __sleep(150);
    const filters = __calls.filter((x) => x.cmd === "pr_list").map((x) => x.args.repo + ":" + x.args.filter).join();
    __cfg.prError = "gh is not signed in to GitHub. Run gh auth login in a terminal, then try again."; __q("#pr-refresh").click();
    const shown = await __until(() => __q("#pr-error") && __q("#pr-error").textContent.includes("gh auth login"));
    return { ok: rows.length === 2 && rows[0].includes("Add export") && rows[0].includes("#12") && rows[0].includes("ann") && rows[1].includes("draft")
               && failIcon && filters === "/demo:review,/demo:mine,/demo:all" && shown,
             detail: JSON.stringify({ rows, failIcon, filters, shown }) };` },
  { name: "a pull request shows its conversation, files, checks and a walkthrough from the reviewer with its cost", cfg: { ...REVIEW_CFG, settings: { validator: "codex", validatorModel: "gpt-x" } }, body: `
    ${openPr} const v = __calls.find((x) => x.cmd === "pr_view").args;
    const conv = __q("#pr-conversation"), bold = !!conv.querySelector("strong"), comments = conv.querySelectorAll(".pr-comment").length;
    ${prTab("files")} await __until(() => __q("#diff-view .diff-file")); const files = document.querySelectorAll("#diff-view .diff-file").length;
    ${prTab("checks")} await __until(() => __q(".pr-check")); const checks = [...document.querySelectorAll(".pr-check")].map((c) => c.dataset.bucket).join();
    ${prTab("summary")} __q("#summary-ask").click(); await __until(() => __q("#summary-cost"));
    const cost = __q("#summary-cost").textContent, walk = __q("#pr-summary article strong") ? __q("#pr-summary article strong").textContent : "";
    __q("#summary-ask").click(); await __sleep(150);
    const asks = __calls.filter((x) => x.cmd === "pr_summary").map((x) => x.args);
    return { ok: v.repo === "/demo" && v.number === 12 && bold && comments === 2 && files === 2 && checks === "fail,pass"
               && cost.includes("$0.42") && cost.includes("2K tokens") && cost.includes("Saved") && walk === "export"
               && asks.length === 2 && asks[0].engine === "codex" && asks[0].model === "gpt-x" && asks[0].refresh === false && asks[1].refresh === true
               && __calls.find((x) => x.cmd === "pr_diff_text").args.number === 12,
             detail: JSON.stringify({ v, bold, comments, files, checks, cost, walk, asks }) };` },
  { name: "review actions send the body, and line comments go with the review", cfg: REVIEW_CFG, body: `
    ${openPr} const blocked = __q("#review-changes").disabled && __q("#review-comment").disabled && !__q("#review-approve").disabled;
    __set(__q("#review-body"), "Ship it"); await __sleep(30); __q("#review-approve").click(); await __sleep(200);
    ${prTab("files")} ${lineNote(1, "why was this removed?")}
    const pending = document.querySelectorAll(".pending-line").length;
    __q("#review-comment").click(); await __sleep(200);
    const r = __calls.filter((x) => x.cmd === "pr_review").map((x) => x.args);
    return { ok: blocked && r.length === 2 && r[0].event === "approve" && r[0].body === "Ship it" && r[0].comments.length === 0 && r[0].number === 12
               && pending === 1 && r[1].event === "comment" && r[1].sha === "abc1234def"
               && JSON.stringify(r[1].comments) === JSON.stringify([{ path: "app.py", line: 2, side: "LEFT", body: "why was this removed?" }])
               && !__q("#pending-lines"),
             detail: JSON.stringify({ blocked, pending, r }) };` },
  { name: "merge asks first and merges with the chosen method", cfg: REVIEW_CFG, body: `
    ${openPr} __q("#pr-merge").click(); await __until(() => __q("#merge-dialog"));
    const asked = __q("#merge-dialog").textContent.includes("Merge #12") && __count("pr_merge") === 0;
    [...__q("#merge-dialog").querySelectorAll("button")].find((b) => b.textContent === "Cancel").click(); await __sleep(300);
    const cancelled = __count("pr_merge") === 0;
    __q("#merge-method").click(); await __sleep(200);
    [...document.querySelectorAll('[role="option"]')].find((o) => o.textContent.startsWith("Rebase")).click(); await __sleep(200);
    __q("#pr-merge").click(); await __until(() => __q("#merge-confirm")); __q("#merge-confirm").click(); await __sleep(200);
    const m = __calls.filter((x) => x.cmd === "pr_merge").map((x) => x.args);
    return { ok: asked && cancelled && m.length === 1 && m[0].repo === "/demo" && m[0].number === 12 && m[0].method === "rebase" && m[0].sha === "abc1234def",
             detail: JSON.stringify({ asked, cancelled, m }) };` },
  { name: "Fix with agent starts a chat on the PR branch with the picked comments as the brief", cfg: REVIEW_CFG, body: `
    ${openPr} const off = __q("#pr-fix").disabled;
    __q(".pick-comment").click(); await __sleep(50);
    ${prTab("files")} ${lineNote(2, "return 3 instead")}
    __q("#pr-fix").click(); await __until(() => __count("send_chat") === 1);
    const wt = __calls.find((x) => x.cmd === "pr_fix_worktree").args, nc = __calls.find((x) => x.cmd === "new_chat").args, sc = __calls.find((x) => x.cmd === "send_chat").args;
    await __sleep(200);
    return { ok: off && sc.autonomy === "low" && nc.untrusted === true && wt.repo === "/demo" && wt.number === 12 && nc.cwd === "/demo/.practorum/pr-12" && sc.id === "c3"
               && sc.message.includes("#12") && sc.message.includes("export into main") && sc.message.includes("bob (changes requested)")
               && sc.message.includes("Please rename") && sc.message.includes("app.py:2") && sc.message.includes("return 3 instead")
               && __q('.mtab[data-mode="chat"]').getAttribute("aria-pressed") === "true",
             detail: JSON.stringify({ off, wt, nc, message: sc.message }) };` },
  { name: "PR lists: team reviews, a search with qualifiers saved as a view, recently viewed, and a pasted link", cfg: REVIEW_CFG, body: `
    ${toReviews} __q('[data-list="team"]').click(); await __until(() => __calls.some((x) => x.cmd === "pr_list" && x.args.filter === "team"));
    __set(__q("#pr-search"), "label:bug"); __q("#pr-search").form.requestSubmit();
    await __until(() => __calls.some((x) => x.cmd === "pr_list" && x.args.query === "label:bug"));
    __q("#view-save").click(); await __until(() => __q("#view-name")); __set(__q("#view-name"), "Bugs"); await __until(() => !__q("#view-save-ok").disabled);
    __q("#view-save-ok").click(); await __until(() => __q('.view-open[data-name="Bugs"]'));
    const saved = localStorage.getItem("practorum.prViews");
    __q('[data-list="all"]').click(); await __until(() => __calls.some((x) => x.cmd === "pr_list" && x.args.filter === "all" && x.args.query === ""));
    __q('.view-open[data-name="Bugs"]').click(); await __until(() => __q('.view-open[data-name="Bugs"]').getAttribute("aria-pressed") === "true");
    const back = __calls.filter((x) => x.cmd === "pr_list").pop().args;
    __q('.pr-row[data-number="12"]').click(); await __until(() => __q("#pr-detail"));
    const lists = __count("pr_list"); __q('[data-list="recent"]').click();
    await __until(() => __q('[data-list="recent"]').getAttribute("aria-pressed") === "true" && __q('.pr-row[data-number="12"]'));
    const recent = document.querySelectorAll(".pr-row").length, noGh = __count("pr_list") === lists;
    __set(__q("#pr-search"), "https://github.com/o/demo/pull/13"); __q("#pr-search").form.requestSubmit();
    await __until(() => __calls.filter((x) => x.cmd === "pr_view").pop().args.number === 13);
    __set(__q("#pr-search"), "https://github.com/evil/x/pull/1"); __q("#pr-search").form.requestSubmit();
    const refused = await __until(() => ${toast("not in this project")});
    return { ok: saved === JSON.stringify([{ name: "Bugs", list: "team", query: "label:bug" }]) && back.filter === "team" && back.query === "label:bug"
               && recent === 1 && noGh && refused && __calls.filter((x) => x.cmd === "pr_from_link").length === 2,
             detail: JSON.stringify({ saved, back, recent, noGh, refused }) };` },
  { name: "the merge status lists what blocks it, and Fix starts the untrusted fix chat with those problems", cfg: REVIEW_CFG, body: `
    ${openPr} await __until(() => __q("#merge-fix")); const head = __q("#merge-head").textContent, fails = document.querySelectorAll(".merge-failing").length;
    const label = __q("#merge-fix").textContent;
    __q("#merge-fix").click(); await __until(() => __count("send_chat") === 1);
    const nc = __calls.find((x) => x.cmd === "new_chat").args, sc = __calls.find((x) => x.cmd === "send_chat").args;
    return { ok: head === "Merge conflicts" && fails === 1 && label.includes("Fix 2 problems") && sc.message === ${JSON.stringify(BLOCKED.brief)}
               && sc.autonomy === "low" && nc.untrusted === true && nc.engine === "claude-code" && nc.cwd === "/demo/.practorum/pr-12",
             detail: JSON.stringify({ head, fails, label, nc, sc }) };` },
  { name: "auto-fix: the switch turns it on, a fix chat starts in the background, and the log records it", cfg: REVIEW_CFG, body: `
    ${openPr} await __until(() => __q("#pr-autofix")); __q("#pr-autofix").click(); await __until(() => __count("pr_autofix_record") === 1);
    const on = __calls.find((x) => x.cmd === "pr_autofix" && x.args.on === true), nc = __calls.find((x) => x.cmd === "new_chat").args;
    const sc = __calls.find((x) => x.cmd === "send_chat").args, rec = __calls.find((x) => x.cmd === "pr_autofix_record").args;
    const shown = await __until(() => __q("#autofix-log") && __q("#autofix-log").textContent.includes("c3"));
    const stayed = __q('.mtab[data-mode="reviews"]').getAttribute("aria-pressed") === "true", told = await __until(() => ${toast("Auto-fix started a chat for #12")});
    return { ok: !!on && on.args.repo === "/demo" && on.args.number === 12 && nc.untrusted === true && nc.cwd === "/demo/.practorum/pr-12" && sc.autonomy === "low"
               && sc.message.includes("test failed") && rec.number === 12 && shown && stayed && told,
             detail: JSON.stringify({ on, nc, sc, rec, shown, stayed, told }) };` },
  { name: "auto-fix: new review comments start nothing; they notify and wait in the Inbox", cfg: { ...REVIEW_CFG, autofixTick: { action: "none", comments: 2 } }, body: `
    ${openPr} await __until(() => __q("#pr-autofix")); __q("#pr-autofix").click();
    const told = await __until(() => __notes.some((n) => n.startsWith("New review comments on PR #12 — Fix?")));
    await __until(() => __count("pr_autofix_tick") >= 1);
    const extra = __noteExtras[__notes.findIndex((n) => n.startsWith("New review comments on PR #12"))] || {};
    return { ok: told && extra.repo === "/demo" && extra.pr === "12" && __count("new_chat") === 0 && __count("send_chat") === 0 && __count("pr_autofix_take") === 0,
             detail: JSON.stringify({ told, notes: __notes, chats: __count("new_chat") }) };` },
  { name: "auto-fix takes its first look soon after the app starts, not only after 5 minutes", cfg: { ...REVIEW_CFG, autofixOn: true }, body: `
    const looked = await __until(() => __count("pr_autofix_tick") >= 1, 6000);
    await __until(() => __count("send_chat") === 1);
    const sc = (__calls.find((x) => x.cmd === "send_chat") || {}).args || {};
    return { ok: looked && sc.autonomy === "low" && !__calls.some((x) => x.cmd === "pr_autofix" && x.args.on !== undefined), detail: JSON.stringify({ ticks: __count("pr_autofix_tick"), sc }) };` },
  { name: "a finished fix is reviewed first, then committed and pushed to the PR only after a confirm that names the branch and remote",
    cfg: { ...REVIEW_CFG, fix: { exists: true, branch: "export", remote: "origin", url: "/tmp/fake-remote.git", target: "export", files: [{ status: "M", path: "app.py" }, { status: "??", path: "new.txt" }], diff: DIFF, truncated: false, ahead: 0 } }, body: `
    ${openPr} await __until(() => __q("#pr-fix-push"));
    const card = __q("#pr-fix-push").textContent.includes("2 changed files") && !__q("#fix-push");
    __q("#fix-review").click(); await __until(() => __q("#fix-review-dialog #diff-view .diff-file"));
    __q("#fix-push").click(); await __until(() => __q("#fix-push-dialog"));
    const text = __q("#fix-push-dialog").textContent, names = ["export", "origin", "/tmp/fake-remote.git"].every((w) => text.includes(w)), before = __count("pr_fix_push");
    __set(__q("#fix-message"), "Fix the export check"); await __until(() => __q("#fix-message").value === "Fix the export check");
    __q("#fix-push-confirm").click(); await __until(() => __count("pr_fix_push") === 1 && ${toast("Pushed to feature on origin")});
    const a = __calls.find((x) => x.cmd === "pr_fix_push").args;
    return { ok: card && names && before === 0 && a.repo === "/demo" && a.number === 12 && a.branch === "export" && a.remote === "origin" && a.message === "Fix the export check"
               && a.url === "/tmp/fake-remote.git" && a.target === "export",
             detail: JSON.stringify({ card, names, before, a }) };` },
  { name: "the Inbox's review-comments item has Open and starts the untrusted, low-autonomy fix chat only on Fix", cfg: { inbox: [
      { id: "review:/demo#12:comment:C3", kind: "review", project: "demo", title: "New review comments on PR #12 — Fix?", time: 1, seen: false, repo: "/demo", number: 12, count: 2 }] }, body: `
    __q('.mtab[data-mode="inbox"]').click(); await __until(() => __q(".inbox-item .inbox-fix"));
    const row = __q(".inbox-item"), label = row.textContent, open = !!row.querySelector(".inbox-open"), before = __count("new_chat");
    row.querySelector(".inbox-fix").click(); await __until(() => __count("send_chat") === 1 && __count("pr_autofix_record") === 1);
    const take = __calls.find((x) => x.cmd === "pr_autofix_take").args, nc = __calls.find((x) => x.cmd === "new_chat").args, sc = __calls.find((x) => x.cmd === "send_chat").args;
    return { ok: label.includes("New review comments on PR #12") && open && before === 0 && take.repo === "/demo" && take.number === 12
               && nc.untrusted === true && nc.cwd === "/demo/.practorum/pr-12" && sc.autonomy === "low" && sc.message === "Pull request #12: eve commented: and z",
             detail: JSON.stringify({ label, open, take, nc, sc }) };` },
  { name: "auto-merge, draft and close each ask first", cfg: REVIEW_CFG, body: `
    ${openPr} const menu = async (id) => { __q("#pr-more").click(); await __until(() => __q(id)); __q(id).click(); await __until(() => __q("#confirm-dialog")); };
    await menu("#pr-auto"); const asked = __q("#confirm-dialog").textContent.includes("auto-merge") && __count("pr_set_state") === 0;
    __q("#confirm-ok").click(); await __until(() => __count("pr_set_state") === 1);
    await __until(() => !__q("#confirm-dialog")); await menu("#pr-close");
    [...__q("#confirm-dialog").querySelectorAll("button")].find((b) => b.textContent === "Cancel").click(); await __until(() => !__q("#confirm-dialog"));
    const cancelled = __count("pr_set_state") === 1;
    await menu("#pr-draft"); __q("#confirm-ok").click(); await __until(() => __count("pr_set_state") === 2);
    const a = __calls.filter((x) => x.cmd === "pr_set_state").map((x) => x.args);
    return { ok: asked && cancelled && a[0].action === "auto_on" && a[0].method === "squash" && a[0].number === 12 && a[1].action === "draft",
             detail: JSON.stringify({ asked, cancelled, a }) };` },
  { name: "reviewers, assignees and labels come from pick lists and can be removed", cfg: REVIEW_CFG, body: `
    ${openPr} await __until(() => __q("#pr-people .people-chip"));
    __q('[data-field="label"] .people-add').click(); await __until(() => __q(".people-option"));
    const offered = [...document.querySelectorAll(".people-option")].map((o) => o.textContent).join();
    [...document.querySelectorAll(".people-option")].find((o) => o.textContent === "docs").click(); await __until(() => __count("pr_edit_people") === 1);
    const rm = () => __q('[aria-label="Remove reviewer ann"]');
    await __until(() => !__q(".people-option") && !__q('[role="dialog"]') && rm() && !rm().disabled); rm().click(); await __until(() => __count("pr_edit_people") === 2);
    const a = __calls.filter((x) => x.cmd === "pr_edit_people").map((x) => x.args), lists = __count("pr_pick_lists");
    return { ok: offered === "docs" && JSON.stringify(a[0]) === JSON.stringify({ repo: "/demo", number: 12, field: "label", add: ["docs"], remove: [] })
               && JSON.stringify(a[1]) === JSON.stringify({ repo: "/demo", number: 12, field: "reviewer", add: [], remove: ["ann"] }) && lists === 1,
             detail: JSON.stringify({ offered, a, lists }) };` },
  { name: "comments: only your own are edited or deleted; reactions, quote replies, and review threads resolve and take replies", cfg: { ...REVIEW_CFG, pr: PR_TALK }, body: `
    ${openPr} await __until(() => __q(".pr-thread"));
    const mine = () => __q('.pr-comment[data-id="IC_1"]'), theirs = () => __q('.pr-comment[data-id="IC_2"]'), n = (k) => __until(() => __count("pr_comment_act") === k);
    const onlyMine = !!mine().querySelector(".comment-edit") && !theirs().querySelector(".comment-edit") && !theirs().querySelector(".comment-delete");
    mine().querySelector(".comment-edit").click(); await __until(() => mine().querySelector(".comment-editor textarea"));
    __set(mine().querySelector(".comment-editor textarea"), "fixed note"); await __sleep(30); mine().querySelector(".edit-save").click(); await n(1);
    mine().querySelector(".comment-delete").click(); await __until(() => __q("#confirm-ok")); __q("#confirm-ok").click(); await n(2);
    await __until(() => !__q("#confirm-dialog"));
    const heart = mine().querySelector('.reaction[data-content="HEART"]').getAttribute("aria-pressed"); mine().querySelector('.reaction[data-content="HEART"]').click(); await n(3);
    theirs().querySelector(".react-add").click(); await __until(() => __q('[role="menuitem"][data-content="ROCKET"]'));
    __q('[role="menuitem"][data-content="ROCKET"]').click(); await n(4);
    await __until(() => !__q('[role="menuitem"]')); theirs().querySelector(".comment-reply").click(); await __until(() => __q("#conv-comment").value.startsWith("> their note"));
    __q("#conv-send").click(); await n(5);
    const th = __q(".pr-thread"); th.querySelector(".thread-resolve").click(); await n(6);
    __set(th.querySelector(".thread-reply-text"), "done"); await __until(() => !th.querySelector(".thread-reply").disabled); th.querySelector(".thread-reply").click(); await n(7);
    const a = __calls.filter((x) => x.cmd === "pr_comment_act").map((x) => x.args);
    const is = (i, o) => Object.entries(o).every(([k, v]) => a[i] && a[i][k] === v);
    return { ok: onlyMine && heart === "true" && is(0, { action: "edit", id: "IC_1", body: "fixed note", number: 12 }) && is(1, { action: "delete", id: "IC_1" })
               && is(2, { action: "unreact", id: "IC_1", content: "HEART" }) && is(3, { action: "react", id: "IC_2", content: "ROCKET" })
               && is(4, { action: "comment" }) && a[4].body.startsWith("> their note") && is(5, { action: "resolve", id: "PRRT_1" }) && is(6, { action: "reply", id: "PRRT_1", body: "done" }),
             detail: JSON.stringify({ onlyMine, heart, a }) };` },
  { name: "a stack shows where the PR sits and opens the one above it", cfg: REVIEW_CFG, body: `
    ${openPr} await __until(() => __q("#pr-stack")); const head = __q("#pr-stack h2").textContent;
    const current = __q('.stack-row[aria-current="true"]').dataset.number;
    __q('.stack-row[data-number="14"]').click(); await __until(() => __calls.filter((x) => x.cmd === "pr_view").pop().args.number === 14);
    return { ok: head === "2 of 3 in a stack" && current === "12", detail: JSON.stringify({ head, current }) };` },
  { name: "QA asks before it runs the PR's code, then shows steps, a verdict and screenshots", cfg: REVIEW_CFG, body: `
    ${openPr} ${prTab("qa")} __q("#qa-run").click(); await __until(() => __q("#qa-dialog"));
    const warned = __q("#qa-dialog").textContent.includes("read your files"), none = __count("pr_qa") === 0;
    __q("#qa-confirm").click(); await __until(() => __q("#qa-steps"));
    const steps = [...document.querySelectorAll(".qa-step")].map((x) => x.dataset.pass).join(), verdict = __q("#qa-verdict").textContent;
    const shots = document.querySelectorAll("#qa-shots img").length, q = __calls.find((x) => x.cmd === "pr_qa").args;
    return { ok: warned && none && steps === "true,false" && verdict === "Failed" && shots === 1 && q.engine === "claude-code" && q.number === 12 && q.refresh === false,
             detail: JSON.stringify({ warned, none, steps, verdict, shots, q }) };` },
  { name: "a finished run's changes are reviewed with a walkthrough, then its PR opens from there", cfg: { runStatus: "done", logTail: MERGED, diff: DIFF }, body: `
    practorum.setRepo("/demo"); practorum.selectRun("/demo/.practorum/run-a"); await __until(() => __q("#review-run"));
    __q("#review-run").click(); await __until(() => __q("#run-review .diff-file"));
    const files = document.querySelectorAll("#run-review .diff-file").length, g = __calls.filter((x) => x.cmd === "git_diff").pop().args;
    __q('[data-tab="run-review-walk"]').click(); await __until(() => __q("#run-summary #summary-ask"));
    __q("#run-summary #summary-ask").click(); await __until(() => __q("#run-summary #summary-cost"));
    const walk = __q("#run-summary article strong").textContent, rs = __calls.find((x) => x.cmd === "run_summary").args;
    __q("#run-review-pr").click(); await __until(() => __count("open_pr") === 1);
    return { ok: files === 2 && g.from === "aaaaaaa1111" && g.to === "bbbbbbb2222" && walk === "things" && rs.space === "/demo/.practorum/run-a"
               && rs.from === "aaaaaaa1111" && rs.to === "bbbbbbb2222" && rs.engine === "claude-code",
             detail: JSON.stringify({ files, g, walk, rs }) };` },
  { name: "stats show the totals, the models, the projects and 30 days of activity", cfg: REVIEW_CFG, body: `
    __q('.mtab[data-mode="stats"]').click(); await __until(() => __q("#stats-days"));
    const val = (id) => __q(id + " .stat-value").textContent, note = (id) => __q(id + " .stat-note").textContent;
    const tiles = [val("#stat-runs"), note("#stat-runs"), val("#stat-chats"), note("#stat-chats"), val("#stat-time"), val("#stat-tokens"), val("#stat-cost")].join("|");
    const days = document.querySelectorAll("#stats-days .day"), last = days[days.length - 1].lastElementChild.style.height;
    const models = [...document.querySelectorAll("#stats-models tbody tr")].map((r) => r.textContent).join("|");
    const projects = __q("#stats-projects tbody").textContent;
    __q("#stats-longest button").click(); await __sleep(300);
    return { ok: tiles === "7|5 done · 2 failed|3|9 turns|1h 2m|1.2M|$7.50" && days.length === 30 && last === "100%" && models === "Claude Codedefault1.0M$7.50|Codexgpt-x200K—" && projects.includes("demo")
               && __calls.some((x) => x.cmd === "read_run" && x.args.space === "/demo/.practorum/run-a") && __q('.mtab[data-mode="runs"]').getAttribute("aria-pressed") === "true",
             detail: JSON.stringify({ tiles, days: days.length, last, models, projects }) };` },
  { name: "inbox keys: J and K move with a focus ring, U toggles unread, E marks done, ⇧E marks all shown done; not while typing", cfg: { inbox: INBOX }, body: `
    const IDS = ${JSON.stringify(INBOX.map((i) => i.id))};
    __q('.mtab[data-mode="inbox"]').click(); await __until(() => __q(".inbox-item"));
    const press = (key, shift) => document.activeElement.dispatchEvent(new KeyboardEvent("keydown", { key, shiftKey: !!shift, bubbles: true, cancelable: true }));
    const sel = () => (__q(".inbox-item.sel") || {}).dataset?.id;
    press("j"); press("j"); await __until(() => sel() === IDS[1]); const second = sel(), focused = document.activeElement.dataset.id;
    // the ring fades in: wait for it, slow machines too
    await __until(() => / 2px/.test(getComputedStyle(__q(".inbox-item.sel")).boxShadow)); const ring = getComputedStyle(__q(".inbox-item.sel")).boxShadow;
    press("k"); await __until(() => sel() === IDS[0]); const first = sel();
    __q(".answer-text").focus(); press("j"); await __sleep(150); const typing = sel();
    const marks = () => __count("mark_inbox"), m0 = marks();
    __q(".inbox-item.sel").focus(); press("u"); await __until(() => marks() > m0 && !__q(".inbox-item.sel").classList.contains("unread"));   // read back
    const u = __calls.filter((x) => x.cmd === "mark_inbox").map((x) => x.args).pop();
    const m1 = marks(); press("u"); await __until(() => marks() > m1); const u2 = __calls.filter((x) => x.cmd === "mark_inbox").map((x) => x.args).pop();
    press("e"); await __until(() => document.querySelectorAll(".inbox-item").length === 4 && sel() === IDS[1]); const e = __calls.filter((x) => x.cmd === "mark_inbox" && x.args.done).map((x) => x.args.ids.join()).pop();
    const left = document.querySelectorAll(".inbox-item").length, next = sel();
    press("E", true); await __until(() => document.querySelectorAll(".inbox-item").length === 0); const all = __calls.filter((x) => x.cmd === "mark_inbox" && x.args.done).map((x) => x.args.ids.length).pop();
    return { ok: second === IDS[1] && focused === second && / 2px/.test(ring) && first === IDS[0] && typing === first
               && u.unread === false && u.ids[0] === IDS[0] && u2.unread === true && e === IDS[0] && left === 4 && next === IDS[1]
               && all === 4 && document.querySelectorAll(".inbox-item").length === 0,
             detail: [second, focused, ring, first, typing, JSON.stringify(u), JSON.stringify(u2), e, left, next, all].join(" | ") };` },
  { name: "inbox type chips filter the list, Enter opens the selected item, and the badge shows 99+", cfg: { inbox: [...INBOX,
      ...Array.from({ length: 120 }, (_, i) => ({ id: "done:/demo/.practorum/run-d" + i, kind: "done", project: "demo", title: "run-d" + i, time: 1, seen: false, space: "/demo/.practorum/run-d" + i }))] }, body: `
    await __until(() => __q("#inbox-count")); const badge = __q("#inbox-count").textContent;
    __q('.mtab[data-mode="inbox"]').click(); await __until(() => __q(".inbox-item"));
    __q('.inbox-chip[data-type="failed"]').click(); await __sleep(50);
    const failed = [...document.querySelectorAll(".inbox-item")].map((x) => x.dataset.kind).join();
    __q('.inbox-chip[data-type="finished"]').click(); await __sleep(50); const finished = document.querySelectorAll(".inbox-item").length;
    __q('.inbox-chip[data-type="question"]').click(); await __sleep(50); const questions = document.querySelectorAll(".inbox-item").length;
    __q('.inbox-chip[data-type="failed"]').click(); await __sleep(50);
    document.body.dispatchEvent(new KeyboardEvent("keydown", { key: "j", bubbles: true, cancelable: true })); await __sleep(50);
    document.activeElement.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true, cancelable: true })); await __sleep(400);
    const opened = __calls.some((x) => x.cmd === "read_run" && x.args.space === "/demo/.practorum/run-f") && !__q("#inbox");
    return { ok: badge === "99+" && failed === "failed" && finished === 120 && questions === 2 && opened,
             detail: "badge=" + badge + " failed=" + failed + " finished=" + finished + " questions=" + questions + " opened=" + opened };` },
  { name: "snooze hides an inbox item until its time and brings it back unread", cfg: { inbox: INBOX }, body: `
    __q('.mtab[data-mode="inbox"]').click(); await __until(() => __q(".inbox-item"));
    const id = "failed:/demo/.practorum/run-f";
    ${item("failed:/demo/.practorum/run-f")}.querySelector(".inbox-snooze").click(); await __until(() => __q(".snooze-tomorrow"));
    __q(".snooze-tomorrow").click(); await __sleep(400);
    const set = __calls.filter((x) => x.cmd === "set_organize" && x.args.key === "snoozed").pop(), until = set ? set.args.value[id] : 0;
    const unread = __calls.some((x) => x.cmd === "mark_inbox" && x.args.unread === true && x.args.ids[0] === id);
    const hidden = !${item("failed:/demo/.practorum/run-f")};
    const t = new Date(until), morning = t.getHours() === 9 && t.getTime() > Date.now();
    // a custom time from the dialog; a past one is refused
    ${item("plan:/demo/.practorum/run-a")}.querySelector(".inbox-snooze").click(); await __until(() => __q(".snooze-custom"));
    __q(".snooze-custom").click(); await __until(() => __q("#snooze-at"));
    __set(__q("#snooze-at"), "2001-01-01T10:00"); await __sleep(20); __q("#snooze-save").click(); await __sleep(300);
    const past = __calls.filter((x) => x.cmd === "set_organize").length;
    ${item("plan:/demo/.practorum/run-a")}.querySelector(".inbox-snooze").click(); await __until(() => __q(".snooze-custom"));
    __q(".snooze-custom").click(); await __until(() => __q("#snooze-at"));
    __set(__q("#snooze-at"), "2099-05-01T08:30"); await __sleep(20); __q("#snooze-save").click(); await __sleep(300);
    const last = __calls.filter((x) => x.cmd === "set_organize").pop().args.value;
    // its time comes: it is back, unread
    __org.snoozed[id] = Date.now() - 1; await __until(() => ${item("failed:/demo/.practorum/run-f")}, 6000);
    const back = ${item("failed:/demo/.practorum/run-f")};
    return { ok: !!until && morning && unread && hidden && past === 1 && last["plan:/demo/.practorum/run-a"] === new Date("2099-05-01T08:30").getTime()
               && !!last[id] && !!back && back.classList.contains("unread"),
             detail: "until=" + t + " unread=" + unread + " hidden=" + hidden + " past saves=" + past + " custom=" + JSON.stringify(last) + " back=" + !!back };` },
  { name: "runs can be pinned, put in sections (menu or drag), archived, and the list saved as a view", cfg: {}, body: `
    practorum.setRepo("/demo"); await __until(() => __q('#runlist [data-key="run:/demo/.practorum/run-old"]'));
    const row = (sp) => __q('#runlist [data-key="run:/demo/.practorum/' + sp + '"]');
    const labelled = !!__q('#runlist .row-menu[aria-label="More for run-a"]');
    const menu = async (sp, cls) => { row(sp).querySelector(".row-menu").click(); await __until(() => __q(cls)); __q(cls).click(); await __sleep(200); };
    const group = (sp) => row(sp) && row(sp).closest(".list-group").dataset.group;
    await menu("run-old", ".row-pin"); const pinnedFirst = __q("#runlist .run .nm").textContent;
    await menu("run-a", ".row-new-section"); await __until(() => __q("#name-input"));
    __set(__q("#name-input"), "Release"); await __sleep(20); __q("#name-save").click(); await __sleep(300);
    const sectionA = group("run-a");
    // drag the pinned run onto the section: it leaves Pinned and joins it
    const dt = new DataTransfer(); row("run-old").dispatchEvent(new DragEvent("dragstart", { dataTransfer: dt, bubbles: true }));
    const target = __q('[data-group="section:Release"]');
    target.dispatchEvent(new DragEvent("dragover", { dataTransfer: dt, bubbles: true, cancelable: true }));
    target.dispatchEvent(new DragEvent("drop", { dataTransfer: dt, bubbles: true, cancelable: true })); await __sleep(400);
    const dragged = group("run-old"), pins = __org.pinned.length;
    await menu("run-a", ".row-unsection"); const out = group("run-a");
    await menu("run-old", ".row-archive"); const hidden = !row("run-old");
    __q('#run-chips [data-f="archived"]').click(); await __sleep(100);
    const archivedList = [...document.querySelectorAll("#runlist .run .nm")].map((x) => x.textContent).join();
    __set(__q("#run-search"), "old"); await __sleep(50);
    __q("#save-view").click(); await __until(() => __q("#name-input"));
    __set(__q("#name-input"), "Old ones"); await __sleep(20); __q("#name-save").click(); await __sleep(300);
    const view = __org.views[0] || {};
    __q('#run-chips [data-f="all"]').click(); __set(__q("#run-search"), ""); await __sleep(100);
    __q('.view[data-name="Old ones"] .view-apply').click(); await __sleep(100);
    const applied = __q('#run-chips [data-f="archived"]').getAttribute("aria-pressed") === "true" && __q("#run-search").value === "old";
    return { ok: pinnedFirst === "run-old" && sectionA === "section:Release" && dragged === "section:Release" && pins === 0 && out === "rest"
               && hidden && archivedList === "run-old" && view.filter === "archived" && view.q === "old" && view.project === "/demo" && view.mode === "runs"
               && applied && labelled,
             detail: [pinnedFirst, sectionA, dragged, pins, out, hidden, archivedList, JSON.stringify(view), applied, labelled].join(" | ") };` },
  { name: "chats can be pinned and moved to a section; organize state comes from the saved file", cfg: { org: { pinned: [], archived: [], sections: [{ name: "Ideas", items: [] }], views: [{ name: "Two", mode: "chat", filter: "", q: "two", project: "" }], snoozed: {} } }, body: `
    __q('.mtab[data-mode="chat"]').click(); await __until(() => __q('#chatlist [data-key="chat:c2"]'));
    const row = (id) => __q('#chatlist [data-key="chat:' + id + '"]');
    const empty = !!__q('#chatlist [data-group="section:Ideas"]');
    row("c2").querySelector(".row-menu").click(); await __until(() => __q(".row-pin")); __q(".row-pin").click(); await __sleep(200);
    const first = __q("#chatlist .run .nm").textContent;
    row("c1").querySelector(".row-menu").click(); await __until(() => __q('.row-move[data-section="Ideas"]'));
    const noArchive = !__q(".row-archive"); __q('.row-move[data-section="Ideas"]').click(); await __sleep(200);
    const inIdeas = row("c1").closest(".list-group").dataset.group;
    __q('.view[data-name="Two"] .view-apply').click(); await __sleep(100);
    const shown = [...document.querySelectorAll("#chatlist .run .nm")].map((x) => x.textContent).join();
    __set(__q("#chat-search"), ""); await __sleep(50);
    __q('.section-remove[aria-label="Remove section Ideas"]').click(); await __sleep(200);
    return { ok: empty && first === "chat two" && noArchive && inIdeas === "section:Ideas" && shown === "chat two" && __org.sections.length === 0
               && JSON.stringify(__org.pinned) === '["chat:c2"]',
             detail: [empty, first, noArchive, inIdeas, shown, JSON.stringify(__org)].join(" | ") };` },
  { name: "Settings lists skills and plugins, shows a SKILL.md, toggles them and adds a skill", cfg: {}, body: `
    __q('.mtab[data-mode="settings"]').click(); await __sleep(100); __q('[data-tab="skills"]').click(); await __until(() => __q(".skill-row"));
    const names = () => [...document.querySelectorAll(".skill-row")].map((r) => r.dataset.name).join();
    const all = names(), plugins = [...document.querySelectorAll(".plugin-row")].map((r) => r.dataset.id).join();
    __q('.skill-chip[data-v="plugin"]').click(); await __sleep(50); const pl = names();
    __q('.skill-chip[data-v="all"]').click(); __set(__q("#skill-search"), "deploy"); await __sleep(50); const found = names();
    __set(__q("#skill-search"), ""); await __sleep(50);
    const switches = document.querySelectorAll(".skill-switch").length, linkedView = !!__q('.skill-row[data-name="linked"] .skill-view');
    __q('.skill-row[data-name="writer"] .skill-view').click(); await __until(() => __q("#skill-body strong"));
    const md = __q("#skill-body h3").textContent + "/" + __q("#skill-body strong").textContent;
    __key(document.activeElement, "Escape"); await __sleep(300);
    __q('.skill-row[data-name="writer"] .skill-switch').click(); await __sleep(200);
    __q('.plugin-row[data-id="kit@mk"] .plugin-switch').click(); await __sleep(200);
    const off = __calls.find((x) => x.cmd === "set_skill_enabled"), poff = __calls.find((x) => x.cmd === "set_plugin_enabled");
    __q('.skill-row[data-name="writer"] .skill-reveal').click(); await __sleep(50);
    __q("#skill-new").click(); await __until(() => __q("#skill-name"));
    __set(__q("#skill-name"), "Bad Name"); __set(__q("#skill-desc"), "Notes"); await __sleep(30); const badOff = __q("#skill-save").disabled;
    __set(__q("#skill-name"), "release-notes"); __set(__q("#skill-body-input"), "# Steps"); await __sleep(30);
    __q('#skill-add .skill-chip[data-v="user"]').click(); __q("#skill-save").click(); await __until(() => __q('.skill-row[data-name="release-notes"]'));
    const c = __calls.find((x) => x.cmd === "create_skill").args;
    return { ok: all === "writer,quiet,deploy,lint,tables,linked" && plugins === "kit@mk,pics@bundled" && pl === "lint" && found === "deploy"
               && switches === 4 && !linkedView && md === "Writer/short" && off.args.name === "writer" && off.args.enabled === false
               && poff.args.id === "kit@mk" && poff.args.enabled === false && poff.args.scope === "user" && __count("reveal_skill") === 1
               && badOff && c.name === "release-notes" && c.scope === "user" && c.description === "Notes" && c.body === "# Steps",
             detail: [all, plugins, pl, found, switches, linkedView, md, JSON.stringify(off.args), JSON.stringify(poff.args), badOff, JSON.stringify(c)].join(" | ") };` },
  { name: "the connector directory has about 85 verified entries; new ones fill sign-in, open and local forms", cfg: {}, body: `
    __q('.mtab[aria-label="Connectors"]').click(); await __sleep(300);
    const open = async (id) => { __q("#conn-browse").click(); await __until(() => __q('.dir-card[data-id="' + id + '"]')); __q('.dir-card[data-id="' + id + '"]').click(); await __until(() => !__q("#dir-grid")); await __sleep(50); };
    __q("#conn-browse").click(); await __until(() => document.querySelectorAll(".dir-card").length);
    const n = document.querySelectorAll(".dir-card").length;
    const logos = ["buildkite", "pagerduty", "netlify", "redis"].every((id) => __q('.dir-card[data-id="' + id + '"] svg[role="img"]'));
    const cats = [...document.querySelectorAll(".dir-chip")].map((c) => c.textContent);
    __key(document.activeElement, "Escape"); await __until(() => !__q("#dir-grid"));
    await open("buildkite"); const bk = __q("#conn-url").value; __key(document.activeElement, "Escape"); await __sleep(300);
    await open("svelte"); const sv = __q("#conn-url").value; __key(document.activeElement, "Escape"); await __sleep(300);
    await open("shopify-dev"); __q("#conn-add").click(); await __sleep(300);
    const s = (__calls.find((x) => x.cmd === "save_connector") || { args: {} }).args.server || {};
    return { ok: n >= 80 && n <= 90 && logos && cats.includes("Sales & marketing") && bk === "https://mcp.buildkite.com/mcp" && sv === "https://mcp.svelte.dev/mcp"
               && s.command === "npx" && (s.args || []).join(" ") === "-y @shopify/dev-mcp",
             detail: "cards=" + n + " logos=" + logos + " buildkite=" + bk + " svelte=" + sv + " shopify=" + JSON.stringify(s) };` },
  { name: "no serious accessibility problems in the dark theme", cfg: { ...AXE_CFG, ...REVIEW_CFG, inbox: INBOX, diff: DIFF, logTail: [...AXE_CFG.logTail, ...MERGED], settings: { theme: "dark" }, axe: true }, body: axeTour },
  { name: "no serious accessibility problems in the light theme", cfg: { ...AXE_CFG, ...REVIEW_CFG, inbox: INBOX, diff: DIFF, logTail: [...AXE_CFG.logTail, ...MERGED], settings: { theme: "light" }, axe: true }, body: axeTour },
  ...["dark", "light"].flatMap((theme) => [
    { name: "no serious accessibility problems in the chat workspace, " + theme, cfg: { chatCwd: "/demo", chatTail: SPEC_MD, askTrust: "/demo",
      rules: [{ tool: "Bash", pattern: "git status *" }], folders: { "/other": false }, settings: { theme }, axe: true }, body: axeWorkspace },
    { name: "no serious accessibility problems on permission cards, " + theme, cfg: { chatRunning: true, chatTail: PERM_Q, settings: { theme }, axe: true }, body: axePermission }]),
  { name: "a track opens on its lead agent's thread; agents, tasks, logbook, PRs and activity show what it did; a new one starts from a template", cfg: WS_CFG, body: `
    __q('.mtab[data-mode="tracks"]').click(); await __until(() => __q('.ws-row[data-id="w1"]'));
    const thread = await __until(() => [...document.querySelectorAll("#tracks .msg.user")].some((m) => m.textContent.includes("hi")));
    const head = __q("#ws-live").textContent;
    __q('[data-tab="ws-agents"]').click(); const agents = await __until(() => document.querySelectorAll(".ws-work").length === 2);
    const working = __q('#tracks section[aria-label="Working"]').textContent.includes("needs approval");
    __q('.ws-work[data-kind="chat"] .ws-open').click(); const opened = await __until(() => __q('.mtab[data-mode="chat"]').getAttribute("aria-pressed") === "true");
    __q('.mtab[data-mode="tracks"]').click(); await __until(() => __q('[data-tab="ws-tasks"]')); __q('[data-tab="ws-tasks"]').click();
    const tasks = await __until(() => __q('#tracks section[aria-label="Waiting on you"] .ws-task[data-state="waiting"]'));
    __q('[data-tab="ws-logbook"]').click(); const logbook = await __until(() => (__q(".ws-note") || {}).textContent?.includes("Use the v2 API"));
    __q('[data-tab="ws-prs"]').click(); const prs = await __until(() => [...document.querySelectorAll(".ws-pr button")].some((b) => b.textContent === "Open PR"));
    __q('[data-tab="ws-activity"]').click(); const acts = await __until(() => __q('.ws-action[data-ok="false"]') && __q('.ws-action[data-ok="false"]').textContent.includes("refused"));
    __q('[data-tab="ws-settings"]').click(); await __until(() => __q("#ws-approve")); __q("#ws-approve").click();
    const off = await __until(() => __calls.some((x) => x.cmd === "update_track" && x.args.patch.approve_plan === false));
    __q("#ws-add").click(); await __until(() => __q('#ws-new [data-template="ci"]')); __q('#ws-new [data-template="ci"]').click();
    const named = await __until(() => __q("#ws-name").value === "Keep CI green");
    __q("#ws-create").click(); const made = await __until(() => __calls.some((x) => x.cmd === "create_track" && x.args.repo === "/demo" && x.args.template === "ci" && x.args.goal.includes("checks passing")));
    const shown = await __until(() => __q('.ws-row[data-id="e2"]') && __q("#ws-title").textContent === "Keep CI green");
    return { ok: thread && head === "1 of 2 working" && agents && working && opened && !!tasks && logbook && prs && !!acts && off && named && made && !!shown,
             detail: JSON.stringify({ thread, head, agents, working, opened, tasks: !!tasks, logbook, prs, acts: !!acts, off, named, made, shown: !!shown }) };` },
  { name: "a lead agent's requests (start without asking on) start work through the normal paths: plan approval from the track, chats at most Low, each answered", cfg: { projects: [{ name: "demo", repo: "/demo", defaults: { engine: "codex" } }],
      settings: { sandbox: true }, wsRequests: [
        { ws: "w1", id: "r-000000000001", tool: "start_run", text: "Add a health page", title: "Add a health page", repo: "/demo", name: "W", approvePlan: true },
        { ws: "w1", id: "r-000000000002", tool: "start_run", text: "Bump deps", title: "Bump deps", repo: "/demo", name: "W", approvePlan: false },
        { ws: "w1", id: "r-000000000003", tool: "start_chat", text: "Why is CI red?", title: "Why is CI red?", repo: "/demo", name: "W", approvePlan: true }] }, body: `
    const answered = await __until(() => __count("answer_track_request") === 3, 5000);
    const runs = __calls.filter((x) => x.cmd === "start_run").map((x) => x.args), ans = __calls.filter((x) => x.cmd === "answer_track_request").map((x) => x.args);
    const chat = (__calls.find((x) => x.cmd === "send_chat") || { args: {} }).args, made = (__calls.find((x) => x.cmd === "new_chat") || { args: {} }).args;
    const ok = answered && runs.length === 2 && runs[0].approve === true && runs[1].approve === false && runs[0].brief === "Add a health page"
      && runs[0].engine === "codex" && runs[0].sandbox === true && runs[0].options.questions === true && runs[0].options.readiness === "block"
      && ans[0].result.ok && ans[0].result.kind === "run" && ans[0].result.id === "/demo/.practorum/run-new" && ans[0].result.approval === true && ans[1].result.approval === false
      && made.cwd === "/demo" && chat.message === "Why is CI red?" && chat.autonomy === "low" && ans[2].result.kind === "chat" && ans[2].result.id === "c3";
    return { ok, detail: JSON.stringify({ runs, ans, chat, made }) };` },
  ...["claude-code", "codex"].map((engine) => ({ name: `what the agent may do is said as ${engine} enforces it: in the chat, in Settings and on the lead agent's approval card`, cfg: { ...WS_CFG, chatEngine: engine,
      settings: { engine, chatDefaultSet: true, chat: { [engine]: { autonomy: "high" } } },
      wsPending: [{ ws: "w1", id: "r-000000000013", tool: "start_chat", text: "Clean up", title: "Clean up", repo: "/demo", name: "Ship export", approvePlan: true, ask: true }] }, body: `
    const codex = ${engine === "codex"}; ${toChat} await __until(() => __q("#chat-auto")); await __sleep(200); const shown = __q("#chat-auto").textContent;
    __q("#chat-auto").click(); await __until(() => __q('[role="option"]')); const list = [...document.querySelectorAll('[role="option"]')].map((o) => o.textContent).join(" | ");
    __key(document.activeElement, "Escape"); await __sleep(200);
    __q('.mtab[data-mode="settings"]').click(); await __sleep(100); __q('[data-tab="chats"]').click(); const set = (await __until(() => __q("#chat-${engine}-auto"))).textContent;
    __q('.mtab[data-mode="tracks"]').click(); const card = (await __until(() => __q("#ws-pending .ws-request"))).textContent;
    const ok = codex ? shown.includes("Sandbox + review") && set.includes("Sandbox + review") && list.includes("Full accessRuns any command, with no sandbox and no questions") && list.includes("Sandbox + askWorks in its sandbox; asks you before anything more") && card.includes("in its sandbox; it asks before anything more")
      : shown.includes("Full access") && set.includes("Full access") && list.includes("Asks before most commands") && card.includes("asks before most commands");
    return { ok, detail: JSON.stringify({ shown, list, set, card }) };` })),
  { name: "Codex gets Full access only after a warning: Cancel keeps the level, the keys skip it, yes sends it; a lead agent's chat never gets it", cfg: { ...WS_CFG, chatEngine: "codex", chatCwd: "/demo",
      settings: { engine: "codex", chatDefaultSet: true, chat: { codex: { autonomy: "full" } } },
      wsRequests: [{ ws: "w1", id: "r-000000000014", tool: "start_chat", text: "Fix the build", title: "Fix", repo: "/demo", name: "Ship export", approvePlan: true }] }, body: `
    const low = await __until(() => __calls.find((x) => x.cmd === "send_chat" && x.args.message === "Fix the build"), 8000), held = low && low.args.autonomy === "low";
    ${toChat} await __until(() => __q("#chat-auto")); await __sleep(200); const label = () => __q("#chat-auto").textContent, start = label();
    const keys = () => __q("#chat-input").dispatchEvent(new KeyboardEvent("keydown", { key: "p", metaKey: true, shiftKey: true, bubbles: true, cancelable: true }));
    const seen = []; for (let i = 0; i < 4; i++) { keys(); await __sleep(120); seen.push(label()); }
    const pick = async () => { __q("#chat-auto").click(); (await __until(() => [...document.querySelectorAll('[role="option"]')].find((o) => o.textContent.startsWith("Full access")))).click(); await __until(() => __q("#full-access")); await __sleep(200); };
    const before = label(); await pick(); const warned = __q("#full-access").textContent.includes("without asking you"); __q("#full-access-no").click(); await __sleep(300); const kept = label() === before;
    await pick(); __q("#full-access-yes").click(); await __sleep(300); const on = label();
    ${say("go")} const sent = (await __until(() => __calls.find((x) => x.cmd === "send_chat" && x.args.message === "go"))).args.autonomy;
    return { ok: held && start.includes("Full access") && seen.every((x) => !x.includes("Full access")) && warned && kept && on.includes("Full access") && sent === "full", detail: JSON.stringify({ held, start, seen, before, warned, kept, on, sent }) };` },
  { name: "a request that needs approval starts nothing until the user approves it in the track; Decline answers no; the switches warn", cfg: { ...WS_CFG,
      wsRequests: [{ ws: "w1", id: "r-000000000011", tool: "start_chat", text: "Delete the old branch and push", title: "Clean up", repo: "/demo", name: "Ship export", approvePlan: true, ask: true }],
      wsPending: [{ ws: "w1", id: "r-000000000011", tool: "start_chat", text: "Delete the old branch and push", title: "Clean up", repo: "/demo", name: "Ship export", approvePlan: true, ask: true },
                  { ws: "w1", id: "r-000000000012", tool: "start_run", text: "Add a CSV export", title: "CSV", repo: "/demo", name: "Ship export", approvePlan: true, ask: true }] }, body: `
    const told = await __until(() => document.body.textContent.includes("the lead agent asks to start a chat"), 5000);
    await __sleep(300);
    const idle = __count("new_chat") === 0 && __count("send_chat") === 0 && __count("start_run") === 0 && __count("answer_track_request") === 0;
    __q('.mtab[data-mode="tracks"]').click();
    const card = await __until(() => __q('#ws-pending .ws-request[data-id="r-000000000011"]') && __q('#ws-pending .ws-request[data-id="r-000000000011"] .ws-request-text').textContent === "Delete the old branch and push"
      && __q('.ws-row[data-id="w1"]') && document.querySelectorAll("#ws-pending .ws-request").length === 2);
    __q('#ws-pending .ws-request[data-id="r-000000000011"] .ws-approve-request').click();
    const started = await __until(() => __calls.some((x) => x.cmd === "claim_track_request" && x.args.id === "r-000000000011") && __calls.some((x) => x.cmd === "send_chat" && x.args.message === "Delete the old branch and push" && x.args.autonomy === "low")
      && __calls.some((x) => x.cmd === "answer_track_request" && x.args.id === "r-000000000011" && x.args.result.ok === true));
    await __until(() => document.querySelectorAll("#ws-pending .ws-request").length === 1);
    __q('#ws-pending .ws-request[data-id="r-000000000012"] .ws-decline-request').click();
    const declined = await __until(() => __calls.some((x) => x.cmd === "answer_track_request" && x.args.id === "r-000000000012" && x.args.result.ok === false && x.args.result.error.includes("declined"))
      && !__q("#ws-pending")) && __count("start_run") === 0;
    __q('[data-tab="ws-settings"]').click(); await __until(() => __q("#ws-auto-start"));
    const offByDefault = __sw("#ws-auto-start") === "false" && !__q("#ws-auto-start-warning") && !__q("#ws-approve-warning");
    __q("#ws-auto-start").click();
    const autoWarn = await __until(() => __calls.some((x) => x.cmd === "update_track" && x.args.patch.auto_start === true) && !!__q("#ws-auto-start-warning"));
    __q("#ws-approve").click();
    const planWarn = await __until(() => __calls.some((x) => x.cmd === "update_track" && x.args.patch.approve_plan === false) && !!__q("#ws-approve-warning"));
    const r = { told, idle, card: !!card, started, declined, offByDefault, autoWarn, planWarn };
    return { ok: Object.values(r).every(Boolean), detail: JSON.stringify(r) };` },
  { name: "a track can be renamed and its goal changed in its settings", cfg: WS_CFG, body: `
    __q('.mtab[data-mode="tracks"]').click(); await __until(() => __q('[data-tab="ws-settings"]')); __q('[data-tab="ws-settings"]').click(); await __until(() => __q("#ws-rename"));
    const n = __q("#ws-rename"), g = __q("#ws-goal-edit");
    __set(n, "Ship CSV export"); n.dispatchEvent(new FocusEvent("focusout", { bubbles: true }));
    const renamed = await __until(() => __calls.some((x) => x.cmd === "update_track" && x.args.patch.name === "Ship CSV export") && __q("#ws-title").textContent === "Ship CSV export");
    __set(g, "Ship the CSV export, tested"); g.dispatchEvent(new FocusEvent("focusout", { bubbles: true }));
    const goal = await __until(() => __calls.some((x) => x.cmd === "update_track" && x.args.patch.goal === "Ship the CSV export, tested"));
    const before = __count("update_track"); __set(g, "  "); g.dispatchEvent(new FocusEvent("focusout", { bubbles: true })); await __sleep(150);
    const emptyKept = __count("update_track") === before && __q("#ws-goal-edit").value === "Ship the CSV export, tested";
    return { ok: renamed && goal && emptyKept, detail: JSON.stringify({ renamed, goal, emptyKept, before, after: __count("update_track"), value: __q("#ws-goal-edit").value }) };` },
  { name: "a request in a folder nobody trusted starts nothing and tells the lead agent why", cfg: { askTrust: "/demo", wsRequests: [
        { ws: "w1", id: "r-000000000004", tool: "start_run", text: "x", title: "x", repo: "/demo", name: "W", approvePlan: true }] }, body: `
    const done = await __until(() => __count("answer_track_request") === 1, 5000);
    const r = __calls.find((x) => x.cmd === "answer_track_request").args.result;
    return { ok: done && r.ok === false && r.error.includes("not trusted") && !__q("#trust-dialog"), detail: JSON.stringify(r) };` },
  { name: "the Artifacts panel lists the files the agent changed, previews one, copies its path and opens it in the editor", cfg: { chatCwd: "/demo", chatTail: ARTIFACT_RECS,
      logTail: [{ ts: "2026-01-01T00:00:03Z", event: "tool_call", feature: "f1", id: "w1", name: "Write", diff: { path: "/demo/.practorum/run-a/worktrees/f1/src/lib/util.ts", old: "", new: "x" } }] }, body: `
    navigator.clipboard.writeText = async (t) => { window.__copied = t; };
    ${toChat} __q("#panel-artifacts").click(); await __until(() => document.querySelectorAll("#artifacts .artifact-row").length === 5);
    const rows = [...document.querySelectorAll("#artifacts .artifact-row")].map((r) => r.textContent).join(" | ");
    __q('#artifacts [data-path="/demo/README.md"]').click(); const md = await __until(() => __q("#artifact-preview .artifact-md strong"));
    __q("#artifact-open").click(); const opened = await __until(() => __calls.some((x) => x.cmd === "open_file" && x.args.root === "/demo" && x.args.path === "README.md"));
    __q("#artifact-copy").click(); const copied = await __until(() => window.__copied === "/demo/README.md");
    __q('#artifacts [data-path="/etc/hosts"]').click(); await __until(() => __q("#artifact-path").textContent === "/etc/hosts");
    const outside = __q("#artifact-open").disabled && __q("#artifact-preview").textContent.includes("outside the folder");
    __q('.mtab[data-mode="runs"]').click(); ${runA} __q("#panel-artifacts").click();
    const runRow = await ${panelIs("artifacts")} && await __until(() => __q('#artifacts [data-path$="worktrees/f1/src/lib/util.ts"]'));
    const mapped = runRow && runRow.textContent.startsWith("src/lib/util.ts");
    return { ok: rows === "notes.mdcreated | old.txtdeleted | README.mdcreated | /etc/hostsedited | src/app.tsxedited · 2×" && !!md && opened && copied && outside && mapped,
             detail: JSON.stringify({ rows, md: !!md, opened, copied, outside, mapped }) };` },
  { name: "subagents stay out of the thread; the Subagents panel shows each with status and its own transcript, and the focus view shows one full screen", cfg: { chatCwd: "/demo", chatTail: SUBAGENT_RECS }, body: `
    ${toChat} await __until(() => [...document.querySelectorAll("#chat-thread .e-tool_call")].some((r) => r.textContent.includes("Agent")));
    const apart = ![...document.querySelectorAll("#chat-thread .e-tool_call")].some((r) => r.textContent.includes("Bash"));
    __q("#panel-subagents").click(); await __until(() => document.querySelectorAll("#subagents .subagent-row").length === 2);
    const groups = [...document.querySelectorAll("#subagents h3")].map((h) => h.textContent).join();
    const live = __q('#subagents section[aria-label="Working"]').textContent.includes("Running Read the docs");
    __q('#subagents .subagent-row[data-id="toolu_A"]').click(); const own = await __until(() => __q("#subagent-transcript") && __q("#subagent-transcript").textContent.includes("echo pong")
      && __q("#subagent-transcript").textContent.includes("pong"));
    __q("#subagent-focus").click(); const focus = await __until(() => __q("#subagent-focus-view") && __q("#subagent-focus-view").textContent.includes("echo pong")
      && __q("#subagent-focus-view").textContent.includes("general-purpose subagent · completed"));
    return { ok: apart && groups === "Working · 1,Done · 1" && live && own && focus, detail: JSON.stringify({ apart, groups, live, own, focus }) };` },
  ...["dark", "light"].map((theme) => ({ name: "no serious accessibility problems in tracks and the artifacts and subagents panels, " + theme,
    cfg: { ...WS_CFG, chatCwd: "/demo", chatTail: [...SUBAGENT_RECS, ...ARTIFACT_RECS], settings: { theme }, axe: true,
      wsPending: [{ ws: "w1", id: "r-000000000021", tool: "start_run", text: "Add a CSV export", title: "CSV", repo: "/demo", name: "Ship export", approvePlan: true, ask: true }] }, body: axeScan + `
    __q('.mtab[data-mode="tracks"]').click(); await __until(() => __q("#tracks .msg.user")); await scan("track thread");
    for (const t of ["agents", "tasks", "logbook", "prs", "activity", "settings"]) { __q('[data-tab="ws-' + t + '"]').click(); await __sleep(150); await scan("track " + t); }
    __q("#ws-add").click(); await __until(() => __q("#ws-new")); await scan("new track"); await esc();
    ${toChat} __q("#panel-artifacts").click(); await __until(() => __q("#artifacts .artifact-row")); __q('#artifacts [data-path="/demo/README.md"]').click();
    await __until(() => __q("#artifact-preview .artifact-md")); await scan("artifacts panel");
    __q("#panel-subagents").click(); await __until(() => __q("#subagents .subagent-row")); __q('#subagents .subagent-row[data-id="toolu_A"]').click();
    await __until(() => __q("#subagent-transcript")); await scan("subagents panel"); __q("#subagent-focus").click(); await __until(() => __q("#subagent-focus-view")); await scan("subagent focus view");
    ` + axeResult })),
  { name: "a run log of 5000 records renders and appends within budget", cfg: { logLines: 5000, logGrow: true }, body: `
    const t0 = performance.now(), body = document.body;
    const shown = __painted(body, () => __q("#term") && Number((__q('[data-tab="log"] span') || {}).textContent) >= 5000);   // the log tab's count: its box draws only the lines in view
    practorum.setRepo("/demo"); practorum.selectRun("/demo/.practorum/run-a");
    const first = (await shown) - t0;
    const t1 = performance.now(); __q('[data-tab="log"]').click(); await new Promise((r) => requestAnimationFrame(() => setTimeout(r)));
    const open = performance.now() - t1;
    const term = __q("#term"), lastLine = () => ([...term.querySelectorAll(".ln")].pop() || {}).textContent, n = lastLine();
    const grown = __painted(term, () => lastLine() !== n); const appendMs = (await grown) - __readAt;
    const tail = term.scrollHeight - term.scrollTop - term.clientHeight < 8;
    const lt = __longTasks; await __sleep(1300); const idle = __longTasks - lt;
    // budgets catch a redraw of every row (hundreds of ms), with room for slow CI machines
    return { ok: first < 1000 && open < 500 && appendMs < 250 && idle < 100 && tail,
             detail: "first render=" + first.toFixed(0) + "ms open log=" + open.toFixed(0) + "ms append=" + appendMs.toFixed(0) + "ms long tasks over 1.3 s of appends=" + idle.toFixed(0) + "ms at tail=" + tail };` },
  { name: "a chat of 5000 messages renders and re-reads within budget", cfg: { chatRunning: true, chatLines: 5000 }, body: `
    __q('.mtab[data-mode="chat"]').click(); await __sleep(200);
    const rows = () => document.querySelectorAll("#chat-thread [data-row]").length;
    const t0 = performance.now(); const shown = __painted(document.body, () => __q("#chat-thread") && rows() === 150);
    __q("#chatlist .run").click(); const first = (await shown) - t0;
    const lt = __longTasks; await __sleep(1300); const idle = __longTasks - lt;
    const th = __q("#chat-thread"), tail = th.scrollHeight - th.scrollTop - th.clientHeight < 8;
    __key(document.body, "f", true); await __until(() => __q("#find-bar input"));
    __set(__q("#find-bar input"), "line 10"); const c1 = await __until(() => __q("#find-count").textContent === "1 of 111" && __q('[data-row="11"]'), 3000);
    await __sleep(300);   // the jump to the match lands after the frame that shows its row
    const r11 = __q('[data-row="11"]'), inView = (el) => { const a = el.getBoundingClientRect(), b = th.getBoundingClientRect(); return a.bottom > b.top && a.top < b.bottom; };
    const first11 = !!r11 && r11.textContent.includes("line 10") && inView(r11), n1 = rows();
    __key(__q("#find-bar input"), "Enter"); const c2 = await __until(() => __q("#find-count").textContent === "2 of 111" && __q('[data-row="101"]') && inView(__q('[data-row="101"]')), 3000);
    const n2 = rows();
    return { ok: first < 1000 && idle < 100 && tail && c1 && first11 && n1 < 200 && c2 && n2 < 200,
             detail: "first render=" + first.toFixed(0) + "ms long tasks=" + idle.toFixed(0) + "ms tail=" + tail + " find1=" + !!c1 + " row11=" + first11 + " rows=" + n1 + " find2=" + !!c2 + " rows2=" + n2 };` },
  { name: "Send again at reset never replaces the chat's own loop", cfg: { chatTail: LIMIT_TAIL, chatLoop: { prompt: "check CI", every: 600, max: 5, runs: 1, next: 9e9 } }, body: `
    ${toChat} await __until(() => __q(".banner-at-reset")); __q(".banner-at-reset").click(); await __sleep(300);
    return { ok: __count("start_loop") === 0 && document.body.textContent.includes("already repeats a prompt"), detail: "start_loop=" + __count("start_loop") };` },
  { name: "a reply that already landed is not shown again as the live tail", cfg: { chatRunning: true, chatLiveTail: "Hello there",
      chatTail: [{ event: "turn_start" }, { event: "user", text: "hi" }, { event: "agent_message", text: "Hello there" }, { event: "usage", input_tokens: 1, output_tokens: 1 }] }, body: `
    ${toChat} await __sleep(800);
    return { ok: !__q(".live-tail"), detail: "tail shown=" + !!__q(".live-tail") };` },
  { name: "find reaches the file names of a deliverables card outside the window", cfg: { chatCwd: "/demo", chatTail: [
      { event: "user", text: "write" }, { event: "tool_call", id: "w1", name: "Write", diff: { path: "/demo/docs/report.md", old: "", new: "x" }, ok: true },
      { event: "turn_done" }, ...Array.from({ length: 300 }, (_, i) => ({ event: "agent_message", text: "line " + i }))] }, body: `
    ${toChat} await __until(() => document.querySelectorAll("#chat-thread [data-row]").length === 150);
    __key(document.body, "f", true); await __until(() => __q("#find-bar input")); __set(__q("#find-bar input"), "report.md");
    const ok = await __until(() => __q("#find-count").textContent === "1 of 1", 3000);
    return { ok: !!ok, detail: "count=" + __q("#find-count").textContent };` },
  { name: "a reply cut short by Stop says so", cfg: { chatTail: [{ event: "user", text: "go" }, { event: "agent_message", text: "half", cut: true }, { event: "turn_done", stopped: true }] }, body: `
    ${toChat} await __until(() => __q(".msg.agent"));
    return { ok: !!__q(".msg.agent .msg-cut"), detail: "mark=" + !!__q(".msg-cut") };` },
  { name: "a very long todo step stays flat so the window can cut it", cfg: { chatTail: [{ event: "user", text: "go" },
      { event: "tool_call", id: "t1", name: "TodoWrite", todos: [{ text: "Run everything", status: "in_progress" }], ok: true },
      ...Array.from({ length: 300 }, (_, i) => ({ event: "tool_call", id: "b" + i, name: "Bash", detail: "echo " + i, ok: true }))] }, body: `
    ${toChat} await __until(() => __q("#chat-thread .e-tool_call")); await __sleep(300);
    const n = document.querySelectorAll("#chat-thread .e-tool_call").length;
    return { ok: n <= 160, detail: "rendered tool rows=" + n };` },
  { name: "the activity line is not read out on every call", cfg: { chatRunning: true, chatTail: [{ event: "user", text: "go" }, { event: "tool_call", id: "b1", name: "Bash", detail: "npm test", status: "running" }] }, body: `
    ${toChat} const a = await __until(() => __q("#chat-activity")) && __q("#chat-activity");
    return { ok: !!a && !a.getAttribute("role") && a.getAttribute("aria-live") === "off", detail: JSON.stringify({ role: a && a.getAttribute("role"), live: a && a.getAttribute("aria-live") }) };` },
  { name: "selecting plan text across two features still offers Comment", cfg: { ...PLAN, features: [{ ...PLAN.features[0], id: "f1", description: "Add a login form" }, { ...PLAN.features[0], id: "f2", description: "Add a logout button" }] }, body: `
    ${runA} const [a, b] = document.querySelectorAll("#board .plan-detail");
    const ta = document.createTreeWalker(a, NodeFilter.SHOW_TEXT).nextNode(), tb = document.createTreeWalker(b, NodeFilter.SHOW_TEXT).nextNode();
    const r = document.createRange(); r.setStart(ta, 0); r.setEnd(tb, Math.min(3, tb.textContent.length));
    const sel = document.getSelection(); sel.removeAllRanges(); sel.addRange(r);
    const btn = await __until(() => __q("#quote-comment"), 2000);
    return { ok: !!btn, detail: "button=" + !!btn + " details=" + document.querySelectorAll("#board .plan-detail").length };` },
  { name: "two chat tiles at 1280x800 keep their headers inside the tile, each with its menu", cfg: { chatRunning: true, chatCwd: "/demo", changed: 12,
      width: 1280, height: 800 }, body: `
    ${toChat} document.querySelectorAll("#chatlist .run")[1].dispatchEvent(new MouseEvent("click", { bubbles: true, metaKey: true }));
    await __until(() => __q("#chat-tiles") && document.querySelectorAll("#chat-tiles header").length === 2); await __sleep(300);
    const heads = [...document.querySelectorAll("#chat-tiles header")];
    const fit = heads.map((h) => h.scrollWidth <= h.clientWidth), menus = heads.map((h) => !!h.querySelector('button[aria-label="Chat actions"]'));
    return { ok: fit.every(Boolean) && menus.every(Boolean), detail: JSON.stringify({ fit, menus, widths: heads.map((h) => [h.scrollWidth, h.clientWidth]) }) };` },
  { name: "find settles when its only matches are hidden in collapsed rows far apart", cfg: { chatTail: Array.from({ length: 1000 }, (_, i) =>
      i === 100 || i === 500 ? { event: "reasoning", text: "first line\nzebra here" } : { event: "agent_message", text: "msg " + i }) }, body: `
    ${toChat} await __until(() => document.querySelectorAll("#chat-thread [data-row]").length === 150);
    __key(document.body, "f", true); await __until(() => __q("#find-bar input"));
    __set(__q("#find-bar input"), "zebra"); await __sleep(1500);
    let changes = 0; const mo = new MutationObserver((l) => { changes += l.length; }); mo.observe(__q("#chat-thread"), { childList: true, subtree: true });
    const c1 = __q("#find-count").textContent; await __sleep(1000); mo.disconnect(); const c2 = __q("#find-count").textContent;
    return { ok: changes < 5 && c1 === c2, detail: JSON.stringify({ changes, c1, c2 }) };` },
  { name: "a long chat shows the last 150 rows until Show earlier, which keeps the reader's place", cfg: { chatLines: 2000 }, body: `
    ${toChat} const th = await __until(() => __q("#chat-thread") && document.querySelectorAll("#chat-thread [data-row]").length === 150) && __q("#chat-thread");
    th.style.overflowAnchor = "none";   // like WKWebView: no scroll anchoring to hide a jump
    const rows = () => document.querySelectorAll("#chat-thread [data-row]").length, n0 = rows();
    __scrollTo(th, 0); await __sleep(150);
    const top0 = __q('[data-row="1851"]').getBoundingClientRect().top;
    __q("#chat-earlier").click(); await __until(() => rows() === 300);
    await __sleep(100); const top1 = __q('[data-row="1851"]').getBoundingClientRect().top, n1 = rows();
    __scrollTo(th, th.scrollHeight); await __until(() => rows() === 150, 2000);
    return { ok: n0 === 150 && n1 === 300 && Math.abs(top1 - top0) <= 1 && rows() === 150, detail: JSON.stringify({ n0, n1, top0, top1, n2: rows() }) };` },
  { name: "without Python 3.11 the app shows what to install and Retry lets it start", cfg: { runtimeBadChecks: 1 }, body: `
    const block = !!__q("#runtime-block"), msg = (__q("#runtime-message") || {}).textContent || "", appBefore = !!__q("#new");
    const runsBefore = __count("list_runs");
    __q("#runtime-retry").click(); await __until(() => !__q("#runtime-block") && !!__q('.mtab[data-mode="runs"]'));
    return { ok: block && msg.includes("3.9.6") && msg.includes("brew install python") && !appBefore && runsBefore === 0
               && !__q("#runtime-block") && !!__q('.mtab[data-mode="runs"]') && __count("check_runtime") === 2,
             detail: "block=" + block + " msg=" + JSON.stringify(msg.slice(0, 60)) + " appBefore=" + appBefore + " list_runs before=" + runsBefore
               + " checks=" + __count("check_runtime") };` },
  { name: "on Windows one button sets up WSL 2, says so while it works, and the app starts after it", cfg: { platform: "Win32", runtimeBadChecks: 1, wslSetup: "wsl", axe: true }, body: axeScan + `
    const label = __q("#runtime-setup").textContent, note = __q("#runtime-setup-note").textContent, own = __q("#runtime-message").textContent;
    await scan("setup"); __q("#runtime-setup").click(); await __until(() => __q("#runtime-running")); await scan("running");
    const held = __q("#runtime-setup").disabled && __q("#runtime-retry").disabled && !__q("#runtime-message");
    window.__setupGo = 1; const started = await __until(() => !__q("#runtime-block") && !!__q('.mtab[data-mode="runs"]'));
    const r = ${axeResult.replace("return ", "")};
    return { ok: label === "Set up WSL 2 for me" && note.includes("Ubuntu 24.04") && own.includes("wsl --install") && held && started && __count("wsl_setup") === 1 && __count("restart_windows") === 0 && r.ok,
             detail: JSON.stringify({ label, note, own, held, started, axe: r.detail }) };` },
  { name: "when Windows must restart first, the setup asks and restarts only on a click", cfg: { platform: "Win32", runtimeBadChecks: 9, wslSetup: "wsl", setupRestart: true }, body: `
    window.__setupGo = 1; __q("#runtime-setup").click(); await __until(() => __q("#runtime-restart"));
    const text = __q("#runtime-restart-note").textContent, before = __count("restart_windows"), gone = !__q("#runtime-setup");
    __q("#runtime-restart").click(); await __until(() => __count("restart_windows") === 1);
    return { ok: text.includes("Save your work") && before === 0 && gone && __count("restart_windows") === 1, detail: JSON.stringify({ text, before, gone }) };` },
  { name: "on Windows the setup list copies commands that run inside WSL", cfg: { platform: "Win32", setup: { gh: { installed: true, signedIn: false }, claude: { installed: true, signedIn: false }, codex: { installed: false, signedIn: false } } }, body: `
    const clips = []; navigator.clipboard.writeText = async (t) => { clips.push(t); };
    __q("#help-menu").click(); await __until(() => __q("#help-setup")); __q("#help-setup").click(); await __until(() => __q("#setup-checklist"));
    for (const b of document.querySelectorAll("#setup-checklist button")) if (/^Copy/.test(b.textContent)) b.click();
    await __until(() => clips.length === 3);
    return { ok: clips.includes('wsl bash -ilc "gh auth login"') && clips.includes('wsl bash -ilc "claude auth login"') && clips.some((c) => c.startsWith('wsl bash -ilc "curl -fsSL https://chatgpt.com/codex/install.sh')) && __count("plugin:opener|open_url") === 0, detail: JSON.stringify(clips) };` },
  { name: "a setup that stops says why and can be tried again", cfg: { platform: "Win32", runtimeBadChecks: 1, wslSetup: "tools", setupError: "no network" }, body: `
    window.__setupGo = 1; const label = __q("#runtime-setup").textContent; __q("#runtime-setup").click();
    const err = (await __until(() => __q("#runtime-error"))) && __q("#runtime-error").textContent;
    __q("#runtime-setup").click(); const started = await __until(() => !__q("#runtime-block"));
    return { ok: label === "Install what is missing" && err.includes("no network") && started && __count("wsl_setup") === 2, detail: JSON.stringify({ label, err, started }) };` },
  { name: "Retry keeps the block while Python is still too old", cfg: { runtimeBadChecks: 9 }, body: `
    __q("#runtime-retry").click(); await __until(() => __count("check_runtime") === 2); await __sleep(100);
    return { ok: !!__q("#runtime-block") && __count("list_runs") === 0, detail: "block=" + !!__q("#runtime-block") + " checks=" + __count("check_runtime") };` },
  { name: "settings list the tools found and check for updates", cfg: { updater: true, settings: { autoUpdate: false }, update: "0.2.0", installing: true }, body: `
    __q('.mtab[data-mode="settings"]').click(); await __until(() => !!__q('[data-tool="codex"]'));
    const state = (t) => (__q('[data-tool="' + t + '"]') || {}).textContent;
    __q("#update-check").click(); await __until(() => !!__q("#update-install"));
    __q("#update-install").click(); const mark = await __until(() => !!__q("#update-installing .mark-busy"));
    const calls = __calls.filter((x) => x.cmd === "check_update").map((x) => x.args.install);
    return { ok: state("python3") === "Python 3.12.1" && state("codex") === "Not found" && state("git") === "Found"
               && JSON.stringify(calls) === "[false,true]" && mark,
             detail: "mark=" + mark + " python3=" + state("python3") + " codex=" + state("codex") + " calls=" + JSON.stringify(calls) };` },
  { name: "typing / opens the command menu: arrows move, Enter runs a command, other text is sent as text", cfg: { chatSession: "s1", chatTail: USED }, body: `
    ${toChat} __set(__q("#chat-input"), "/"); await __until(() => __q("#slash-menu"));
    const open = __q("#chat-input").value === "" && !!document.activeElement.closest("#slash-menu");
    const sel = () => (__q('#slash-menu [data-selected="true"]') || { dataset: {} }).dataset.cmd;
    await __until(() => sel()); const first = sel();
    __key(__q("#slash-menu input"), "ArrowDown"); await __sleep(60); const second = sel();
    __set(__q("#slash-menu input"), "pla"); await __sleep(60); __key(__q("#slash-menu input"), "Enter"); await __sleep(150);
    const spec = __q("#chat-spec").getAttribute("aria-pressed") === "true" && !__q("#slash-menu");
    __set(__q("#chat-input"), "/"); await __until(() => __q("#slash-menu")); __set(__q("#slash-menu input"), "tmp/notes please"); await __sleep(60);
    __key(__q("#slash-menu input"), "Enter"); await __sleep(200);
    const sent = __calls.find((x) => x.cmd === "send_chat");
    __set(__q("#chat-input"), "/cost"); await __sleep(20); __key(__q("#chat-input"), "Enter"); await __sleep(300);
    const typed = !!__q("#usage-dialog") && __count("send_chat") === 1;
    return { ok: open && first === "compact" && second === "context" && spec && !!sent && sent.args.message === "/tmp/notes please" && typed,
             detail: JSON.stringify({ open, first, second, spec, sent: sent && sent.args.message, typed }) };` },
  { name: "session tools: context, cost, rewind and fork call the right commands", cfg: { chatSession: "s1", chatTail: USED }, body: `
    ${toChat}
    const menu = async (t) => { __q("#chat-tools").click(); await __until(() => __q('[data-tool="copy"]')); __q('[data-tool="copy"]').click(); await __until(() => __q('[data-tool="' + t + '"]')); __q('[data-tool="' + t + '"]').click(); await __sleep(300); };
    const close = async () => { __key(document.activeElement || document.body, "Escape"); await __sleep(300); };
    await menu("context"); const ctx = (__q('#usage-dialog [data-k="In use"]') || {}).textContent; await close();
    await menu("cost"); const cost = (__q('#usage-dialog [data-k="Cost"]') || {}).textContent; await close();
    await menu("rewind"); __q("#rewind-dialog .rewind-pick").click(); await __sleep(50); __q("#rewind-go").click(); await __sleep(400);
    const rw = __calls.find((x) => x.cmd === "rewind_chat"), box = __q("#chat-input").value;
    await menu("fork"); await __sleep(400);
    const fk = __calls.find((x) => x.cmd === "fork_chat");
    return { ok: ctx === "82K tokens" && cost === "$0.25" && rw && rw.args.id === "c1" && rw.args.index === 0 && box === "hi"
               && fk && fk.args.id === "c1" && __q("#chat-title").textContent === "chat one (fork)",
             detail: JSON.stringify({ ctx, cost, rewind: rw && rw.args, box, fork: fk && fk.args, title: __q("#chat-title").textContent }) };` },
  { name: "session tools: compact and hand-off run as a turn; hand-off opens the new chat; a tool an engine lacks says why", cfg: { chatSession: "s1", chatTail: USED }, body: `
    ${toChat}
    const menu = async (t) => { __q("#chat-tools").click(); await __until(() => __q('[data-tool="copy"]')); __q('[data-tool="copy"]').click(); await __until(() => __q('[data-tool="' + t + '"]')); const el = __q('[data-tool="' + t + '"]');
      const why = el.hasAttribute("data-disabled") ? el.textContent : ""; if (!why) el.click(); else __key(el, "Escape"); await __sleep(300); return why; };
    await menu("compact"); const cp = __calls.find((x) => x.cmd === "chat_tool");
    await __sleep(6500);   // the app counts the tool's turn as running for 5 s; room for slow machines
    await menu("handoff"); await __until(() => __q("#handoff-engine")); __q("#handoff-engine").click(); await __until(() => document.querySelectorAll('[role="option"]').length);
    [...document.querySelectorAll('[role="option"]')].find((o) => o.textContent.includes("Codex")).click(); await __sleep(200);
    await __until(() => __q("#handoff-go")); __q("#handoff-go").click(); await __until(() => __q("#chat-title").textContent === "chat two", 5000);
    const ho = __calls.filter((x) => x.cmd === "chat_tool")[1];
    const why = await menu("context");
    return { ok: cp && cp.args.tool === "compact" && cp.args.engine === "claude-code" && cp.args.id === "c1"
               && ho && ho.args.tool === "handoff" && ho.args.toEngine === "codex" && __q("#chat-title").textContent === "chat two"
               && why.includes("No turn has reported it yet"),   // Codex reports its context since wave 12; this chat has no turn yet
             detail: JSON.stringify({ compact: cp && cp.args, handoff: ho && ho.args, title: __q("#chat-title").textContent, why }) };` },
  { name: "⇧Tab toggles Plan first, ⌘⇧P changes what the agent may do and ⌘⇧M opens the model picker, also from the message box; ⌘N still makes a chat; all in the shortcuts", cfg: {}, body: `
    ${toChat} const i = __q("#chat-input"); i.focus();
    i.dispatchEvent(new KeyboardEvent("keydown", { key: "Tab", shiftKey: true, bubbles: true, cancelable: true })); await __sleep(80);
    const spec = __q("#chat-spec").getAttribute("aria-pressed");
    const cmd = (k) => i.dispatchEvent(new KeyboardEvent("keydown", { key: k, metaKey: true, shiftKey: true, bubbles: true, cancelable: true }));
    const a0 = __q("#chat-auto").textContent; cmd("p"); await __sleep(150); const a1 = __q("#chat-auto").textContent;
    cmd("m"); await __until(() => document.querySelectorAll(".model-item").length);
    const models = [...document.querySelectorAll(".model-item")].map((o) => o.textContent);
    __key(document.activeElement, "Escape"); await __sleep(300); const newBefore = __count("new_chat");
    __key(document.body, "n", true); await __sleep(400);
    __key(document.body, "/", true); await __sleep(300); const keys = (__q("#shortcuts") || {}).textContent || "";
    return { ok: spec === "true" && a0.includes("Safe commands") && a1.includes("Full access") && models.some((m) => m.includes("Sonnet")) && newBefore === 0 && __count("new_chat") === 1
               && keys.includes("Change what the agent may do") && keys.includes("Plan first on or off") && keys.includes("Pick the model"),
             detail: JSON.stringify({ spec, a0, a1, models: models.length, newBefore, newAfter: __count("new_chat") }) };` },
  { name: "tiles: one chat by default; ⌘-click adds one side by side, the layout menu grows it to four, a tile closes back to one", cfg: {}, body: `
    ${toChat} const single = !__q("#chat-tiles") && __q("#chat-title").textContent === "chat one";
    document.querySelectorAll("#chatlist .run")[1].dispatchEvent(new MouseEvent("click", { bubbles: true, metaKey: true })); await __until(() => __q("#chat-tiles"));
    await __sleep(400);
    const two = __q("#chat-tiles").dataset.layout === "2" && document.querySelectorAll("#chat-tiles .chat-tile").length === 2;
    const oneSet = document.querySelectorAll("#chat-input").length === 1 && document.querySelectorAll("#chat-tiles textarea").length === 2;
    const saved = localStorage.getItem("practorum.chatTiles");
    __q("#chat-layout").click(); await __until(() => __q('[role="menuitemradio"][data-layout="4"]')); __q('[role="menuitemradio"][data-layout="4"]').click(); await __sleep(300);
    const four = __q("#chat-tiles").dataset.layout === "4" && document.querySelectorAll("#chat-tiles .tile-empty").length === 2;
    const before = __q("#chat-title").textContent;
    [...document.querySelectorAll("#chat-tiles .chat-tile")].find((t) => !t.dataset.active).dispatchEvent(new PointerEvent("pointerdown", { bubbles: true })); await __sleep(200);
    const switched = __q("#chat-title").textContent !== before;
    __q("#chat .close-tile").click(); await __sleep(300);
    const back = !__q("#chat-tiles") && !!__q("#chat-title");
    return { ok: single && two && oneSet && saved === JSON.stringify({ layout: 2, ids: ["c1", "c2"] }) && four && switched && back,
             detail: JSON.stringify({ single, two, oneSet, saved, four, switched, back }) };` },
  { name: "tiles are remembered, and Open in tile adds a chat from the layout menu", cfg: { storage: { "practorum.chatTiles": JSON.stringify({ layout: 2, ids: ["c1"] }) } }, body: `
    __q('.mtab[data-mode="chat"]').click(); await __until(() => __q("#chat-tiles .chat-tile")); await __sleep(300);
    const restored = document.querySelectorAll("#chat-tiles .chat-tile").length === 1 && document.querySelectorAll("#chat-tiles .tile-empty").length === 1;
    __q("#chat-layout").click(); await __until(() => __q("#open-in-tile")); __q("#open-in-tile").click();
    await __until(() => __q('[role="menuitem"][data-chat="c2"]')); __q('[role="menuitem"][data-chat="c2"]').click(); await __sleep(400);
    const added = document.querySelectorAll("#chat-tiles .chat-tile").length === 2;
    return { ok: restored && added, detail: JSON.stringify({ restored, added, store: localStorage.getItem("practorum.chatTiles") }) };` },
  { name: "tiles: a chat dragged from the list drops onto a tile; the row menu's Open in tile does the same from the keyboard", cfg: { storage: { "practorum.chatTiles": JSON.stringify({ layout: 2, ids: ["c1"] }) } }, body: `
    __q('.mtab[data-mode="chat"]').click(); await __until(() => __q("#chat-tiles .tile-empty") && __q('#chatlist [data-key="chat:c2"]'));
    const row = __q('#chatlist [data-key="chat:c2"]'), draggable = row.getAttribute("draggable") === "true";
    const dt = new DataTransfer(); dt.setData("text/x-practorum-item", "chat:c2"); const cell = __q('#chat-tiles [data-cell="1"]');
    const over = new DragEvent("dragover", { bubbles: true, cancelable: true, dataTransfer: dt }); cell.dispatchEvent(over);
    cell.dispatchEvent(new DragEvent("drop", { bubbles: true, cancelable: true, dataTransfer: dt }));
    await __until(() => document.querySelectorAll("#chat-tiles .chat-tile").length === 2);
    const dropped = JSON.parse(localStorage.getItem("practorum.chatTiles")).ids.join() === "c1,c2" && over.defaultPrevented;
    __q('#chat-tiles .close-tile').click(); await __sleep(200); __q('#chat-layout').click(); await __until(() => __q('[data-layout="2"]')); __q('[data-layout="2"]').click(); await __sleep(200);
    const target = JSON.parse(localStorage.getItem("practorum.chatTiles")).ids.includes("c1") ? "c2" : "c1";
    __q('#chatlist [data-key="chat:' + target + '"] .row-menu').click(); await __until(() => __q(".row-tile")); __q(".row-tile").click();
    await __until(() => JSON.parse(localStorage.getItem("practorum.chatTiles")).ids.includes(target) && document.querySelectorAll("#chat-tiles .chat-tile").length === 2);
    return { ok: draggable && dropped && document.querySelectorAll("#chat-tiles .chat-tile").length === 2,
             detail: JSON.stringify({ draggable, dropped, tiles: localStorage.getItem("practorum.chatTiles") }) };` },
  { name: "a pull request opens in a tile beside the chats (from its page and from the layout menu), works there, and closes", cfg: { ...REVIEW_CFG }, body: `
    ${openPr} await __until(() => __q("#pr-tile")); __q("#pr-tile").click();
    await __until(() => __q('#chat-tiles .pr-tile[data-pr="pr:/demo#12"] #pr-detail'));
    const inTile = !!__q("#chat-tiles:not([hidden])");
    const saved = JSON.parse(localStorage.getItem("practorum.chatTiles")).ids.includes("pr:/demo#12") && !__q("#chat-tiles .pr-tile #pr-tile");
    __q('#chat-tiles .pr-tile [data-tab="pr-checks"]').click(); await __until(() => __q("#chat-tiles .pr-check"));
    __q("#chat-tiles .pr-tile .close-tile").click(); await __until(() => !__q("#chat-tiles .pr-tile"));
    ${toChat} __q("#chat-layout").click(); await __until(() => __q("#open-in-tile")); __q("#open-in-tile").click(); await __until(() => __q('.tile-pr[data-number="12"]'));
    __q('.tile-pr[data-number="12"]').click(); await __until(() => __q("#chat-tiles .pr-tile #pr-detail") && __q("#chat-tiles .chat-tile"));
    return { ok: inTile && saved && __count("pr_checks_list") >= 1, detail: JSON.stringify({ inTile, saved, tiles: localStorage.getItem("practorum.chatTiles") }) };` },
  { name: "archive hides a chat, the Archived filter shows and unarchives it; search finds message text", cfg: {}, body: `
    ${toChat} __q("#chat-tools").click(); await __until(() => __q('[data-tool="archive"]')); __q('[data-tool="archive"]').click(); await __sleep(400);
    const a = __calls.find((x) => x.cmd === "archive_chat");
    const listed = [...document.querySelectorAll("#chatlist .run")].map((r) => r.textContent), banner = !!__q("#chat-archived");
    __q('#chat-chips-list [data-f="archived"]').click(); await __sleep(100);
    const arch = [...document.querySelectorAll("#chatlist .run")].map((r) => r.textContent);
    __q("#chat-archived button").click(); await __sleep(400);
    const un = __calls.filter((x) => x.cmd === "archive_chat").pop();
    __q('#chat-chips-list [data-f="chats"]').click(); await __sleep(50);
    __set(__q("#chat-search"), "second"); await __sleep(500);
    const found = [...document.querySelectorAll("#chatlist .run")].map((r) => r.textContent), sc = __calls.find((x) => x.cmd === "search_chats");
    return { ok: a && a.args.id === "c1" && a.args.archived === true && JSON.stringify(listed) === '["chat two"]' && banner
               && JSON.stringify(arch) === '["chat one"]' && un.args.archived === false && sc && sc.args.query === "second" && JSON.stringify(found) === '["chat two"]',
             detail: JSON.stringify({ a: a && a.args, listed, banner, arch, un: un && un.args, found }) };` },
  { name: "dictation shows a level meter and stops at 90 seconds", cfg: { speech: true }, body: `
    ${toChat} let stopped = 0, capped = null; const real = window.setTimeout;
    window.setTimeout = (f, ms, ...a) => (ms === 90000 ? ((capped = f), 0) : real(f, ms, ...a));   // a fake clock for the cap only
    Object.defineProperty(navigator, "mediaDevices", { configurable: true, value: { getUserMedia: async () => {
      const ac = new AudioContext(), o = ac.createOscillator(), d = ac.createMediaStreamDestination(); o.connect(d); o.start();
      d.stream.getTracks().forEach((tr) => { const s = tr.stop.bind(tr); tr.stop = () => { stopped++; s(); }; }); return d.stream; } } });
    __q("#chat-mic").click(); await __until(() => __q("#chat-mic").getAttribute("aria-pressed") === "true");
    const meter = await __until(() => __q("#chat-mic-level") && __q("#chat-mic-level").dataset.level !== undefined);
    if (capped) capped(); const off = await __until(() => __q("#chat-mic").getAttribute("aria-pressed") === "false");
    const said = await __until(() => document.body.textContent.includes("Dictation stopped after 90 seconds"));
    const released = await __until(() => stopped > 0) && !__q("#chat-mic-level");
    window.setTimeout = real;
    return { ok: !!meter && !!capped && off && said && released, detail: JSON.stringify({ meter: !!meter, cap: !!capped, off, said, released }) };
  ` },
  { name: "the mic dictates into the box: interim words live, final words kept", cfg: { speech: true }, body: `
    ${toChat} __set(__q("#chat-input"), "note:"); await __sleep(20);
    __q("#chat-mic").click(); await __sleep(150);
    const live = __q("#chat-input").value, on = __q("#chat-mic").getAttribute("aria-pressed");
    __q("#chat-mic").click(); await __sleep(150);
    const fin = __q("#chat-input").value, off = __q("#chat-mic").getAttribute("aria-pressed");
    return { ok: live === "note: hello there" && on === "true" && fin === "note: hello there." && off === "false",
             detail: JSON.stringify({ live, on, fin, off }) };` },
  { name: "without speech recognition the mic button is off", cfg: { speech: "none" }, body: `
    ${toChat} const b = __q("#chat-mic"); b.click(); b.focus(); const why = await __until(() => document.body.innerText.includes("Dictation does not work here"));
    return { ok: b.getAttribute("aria-disabled") === "true" && b.getAttribute("aria-pressed") === "false" && why, detail: b.outerHTML.slice(0, 300) };` },
  ...["Win32", "Linux x86_64", "MacIntel"].map((platform) => ({ name: "what this system cannot do is not offered: a limited network, cookies of other browsers, a picture of the preview, loops with the app closed: " + platform, cfg: { platform }, body: `
    ${runA} const mac = ${platform === "MacIntel"}, win = ${platform === "Win32"};
    ${shiftKey("B")} await __until(() => __q("#browser-more")); const shot = !!__q("#browser-shot");
    __q("#browser-more").click(); const clear = (await __until(() => __q('[data-act="clear-data"]') && __q('[data-act="clear-data"]').textContent)), imports = document.querySelectorAll('[data-act^="import-"]').length;
    __key(document.activeElement, "Escape"); await __until(() => !__q('[data-act="clear-data"]'));
    __click('.mtab[data-mode="settings"]'); await __until(() => __q('[data-tab="general"]')); __click('[data-tab="general"]'); await __until(() => __q("#sbx-network"));
    const limited = !__q('#sbx-network [data-value="limited"]').disabled, said = document.body.innerText.includes("cannot be limited yet");
    __click('[data-tab="chats"]'); await __until(() => __q("#set-confirm-stop")); const loops = !!__q("#set-background-loops");
    return { ok: limited === mac && said === !mac && loops === !win && shot === mac && imports === (mac ? 2 : 0) && clear === (mac ? "Clear cookies and site data" : "Clear cookies"),
             detail: JSON.stringify({ limited, said, loops, shot, clear, imports }) };` })),
  { name: "the run limits in Settings reach a new run", cfg: { settings: { budgetUsd: 3, idleMinutes: 5, allowNoE2e: true } }, body: `
    ${startNew} const l = c ? c.args.options : null;
    return { ok: !!l && l.budgetUsd === 3 && l.idleMinutes === 5 && l.allowNoE2e === true, detail: JSON.stringify(l) };` },
  { name: "by default a new run has no cost cap and needs an end-to-end check", cfg: {}, body: `
    ${startNew} const l = c ? c.args.options : null;
    return { ok: !!l && l.budgetUsd === undefined && l.idleMinutes === undefined && l.allowNoE2e === false, detail: JSON.stringify(l) };` },
  { name: "General settings save the run limits", cfg: {}, body: `
    __q('.mtab[data-mode="settings"]').click(); await __until(() => __q("#set-budget-usd"));
    const b = __q("#set-budget-usd"), i = __q("#set-idle"); __set(b, "2.5"); b.dispatchEvent(new FocusEvent("blur")); b.dispatchEvent(new FocusEvent("focusout", { bubbles: true }));
    __set(i, "0"); i.dispatchEvent(new FocusEvent("focusout", { bubbles: true })); __q("#set-allow-no-e2e").click();
    const saved = () => JSON.parse(localStorage.getItem("practorum.settings") || "{}");
    await __until(() => saved().budgetUsd === 2.5 && saved().idleMinutes === 0 && saved().allowNoE2e === true);
    const s = saved(); return { ok: s.budgetUsd === 2.5 && s.idleMinutes === 0 && s.allowNoE2e === true, detail: JSON.stringify(s) };` },
  { name: "services load for the repo, can be added and save what the form says", cfg: {}, body: `
    practorum.setRepo("/demo"); __q('.mtab[data-mode="settings"]').click(); await __until(() => __q('[data-tab="services"]')); __q('[data-tab="services"]').click();
    await __until(() => __q(".svc-start")); const loaded = __q(".svc-start").value;
    __q("#svc-add").click(); await __until(() => document.querySelectorAll(".svc").length === 2);
    __set(document.querySelectorAll(".svc-name")[1], "db"); __set(document.querySelectorAll(".svc-start")[1], "postgres -p $PORT");
    __set(document.querySelectorAll(".svc-health")[1], "pg_isready -p $PORT"); await __until(() => document.querySelectorAll(".svc-name")[1].value === "db");
    __q("#svc-save").click(); await __until(() => __calls.some((x) => x.cmd === "write_services"));
    const w = __calls.find((x) => x.cmd === "write_services").args;
    return { ok: loaded === "npm run dev -- --port $PORT" && w.repo === "/demo" && w.services.length === 2 && w.services[1].name === "db"
               && w.services[1].health === "pg_isready -p $PORT", detail: JSON.stringify(w) };` },
  { name: "permission rules: global by default, per project on its tab, one pattern per line", cfg: {}, body: `
    practorum.setRepo("/demo"); __q('.mtab[data-mode="settings"]').click(); await __until(() => __q('[data-tab="permissions"]')); __q('[data-tab="permissions"]').click();
    await __until(() => __q("#perm-block") && __q("#perm-block").value); const global = __q("#perm-block").value;
    __set(__q("#perm-ask"), "npm publish\\n  git push --force \\n\\n"); await __sleep(20); __q("#perm-save").click();
    await __until(() => __calls.some((x) => x.cmd === "write_permissions")); const g = __calls.find((x) => x.cmd === "write_permissions").args;
    __q("#perm-project").click(); await __until(() => __q("#perm-allow").value === "git push"); const project = __q("#perm-allow").value;
    __q("#perm-save").click(); await __until(() => __calls.filter((x) => x.cmd === "write_permissions").length === 2);
    const p = __calls.filter((x) => x.cmd === "write_permissions")[1].args;
    return { ok: global === "rm -rf\\ncurl" && g.repo === "" && JSON.stringify(g.ask) === '["npm publish","git push --force"]' && project === "git push"
               && p.repo === "/demo" && JSON.stringify(p.allow) === '["git push"]', detail: JSON.stringify({ global, g, project, p }) };` },
  { name: "the run shows its notes, its cost cap and the evidence of its checks and user tests", cfg: { runStatus: "done", budgetUsd: 4,
      notes: "## Layout\nUse **stdlib** only", features: [{ id: "f1", description: "d", status: "validated", checks: [
        { id: "unit", kind: "tests_pass", status: "pass", params: { command: "npm test" }, log: "/demo/.practorum/run-a/evidence/f1-a1/unit.log" }] }],
      logTail: [{ ts: "2026-01-01T00:00:01Z", event: "usage", input_tokens: 10, output_tokens: 5, cost_usd: 1.5 },
        { ts: "2026-01-01T00:00:02Z", event: "milestone_check", milestone: "", ok: true, detail: "passed", logs: { suite: "/demo/.practorum/run-a/evidence/check-all/suite.log" } },
        { ts: "2026-01-01T00:00:03Z", event: "user_test", milestone: "", ok: true, results: [{ scenario: "open /", ok: true, evidence: "saw it" }],
          screenshots: ["/demo/.practorum/run-a/evidence/check-all/1.png"] },
        { ts: "2026-01-01T00:00:04Z", event: "issue_review", feature: "f1", ok: false, by: "codex", results: [{ issue: "cache unresolved", ok: false, note: "open" }] },
        { ts: "2026-01-01T00:00:05Z", event: "service", name: "web", port: 5173, ok: true, duration: 1.2 }] }, body: `
    ${runA} const cap = (__q("#run-cost-cap") || {}).textContent, budget = (__q("#cost-budget") || {}).textContent;
    await __until(() => __q(".shot img")); const thumb = __q(".shot img").getAttribute("src").startsWith("data:image/png");
    __q(".mcheck ~ .check-output").click(); await __until(() => __q("#evidence-text") && !__q("#evidence-text").textContent.startsWith("Loading"));
    const rf = __calls.filter((x) => x.cmd === "read_file").pop().args; __key(document.activeElement || document.body, "Escape");
    await __until(() => !__q("#evidence-dialog"));
    __q(".shot").click(); await __until(() => __q("#evidence-dialog img")); const big = !!__q("#evidence-dialog img"); __key(document.activeElement || document.body, "Escape");
    await __until(() => !__q("#evidence-dialog"));
    __q('[data-tab="notes"]').click(); await __until(() => __q("#arch-notes strong")); const notes = __q("#arch-notes").textContent;
    ${logTab} const term = __q("#term").textContent;
    return { ok: cap === " of $4.00" && budget.includes("$1.50 / $4.00") && thumb && rf.root === "/demo/.practorum/run-a/evidence" && rf.path === "check-all/suite.log" && big
               && notes.includes("Use stdlib only") && term.includes("Builder's issues still open · f1 (codex): cache unresolved") && term.includes("Service web up on port 5173"),
             detail: JSON.stringify({ cap, budget, thumb, rf, big, notes, term: term.slice(-200) }) };` },
  { name: "a permission question shows its risk and, under Always allow…, the rule's pattern; each rule button saves the edited pattern first, then allows", cfg: { chatRunning: true, chatTail: [
      { event: "question", kind: "permission", id: "q-r1", tool: "Bash", text: "Allow Bash?", input: { command: "git status --short" }, risk: "read-only", pattern: "git status *", subject: "git status --short" },
      { event: "question", kind: "permission", id: "q-r2", tool: "Bash", text: "Allow Bash?", input: { command: "npm run build" }, risk: "runs shell", pattern: "npm run *", subject: "npm run build" },
      { event: "question", kind: "permission", id: "q-r4", tool: "Bash", text: "Allow Bash?", input: { command: "ls -la" }, risk: "read-only", pattern: "ls *", subject: "ls -la" }] }, body: `
    ${toChat} const card = async (id) => { await __until(() => __q('.question-card[data-id="' + id + '"] .q-allow:not([disabled])')); return __q('.question-card[data-id="' + id + '"]'); };   // a card in the place of one just answered takes clicks after a moment
    const open = async (x) => { x.querySelector(".q-always").click(); await __until(() => x.querySelector(".q-pattern")); return x.querySelector(".q-pattern").parentElement.contains(x.querySelector(".q-always-save")); };
    const a = await card("q-r1"), riskA = a.querySelector(".q-risk").textContent, besideA = await open(a), shownA = a.querySelector(".q-pattern").value;
    a.querySelector(".q-allow-chat").click(); await __until(() => __count("answer_question") === 1);
    const at = (cmd) => __calls.findIndex((x) => x.cmd === cmd);
    const r1 = __calls[at("add_permission_rule")].args, ans1 = __calls[at("answer_question")].args, first = at("add_permission_rule") < at("answer_question");
    const b = await card("q-r2"), riskB = b.querySelector(".q-risk").textContent, besideB = await open(b), shownB = b.querySelector(".q-pattern").value;
    b.querySelector(".q-always-save").click(); await __until(() => __count("answer_question") === 2);
    const r2 = __calls.filter((x) => x.cmd === "add_permission_rule")[1].args, ans2 = __calls.filter((x) => x.cmd === "answer_question")[1].args;
    const c = await card("q-r4"); await open(c); const shownC = c.querySelector(".q-pattern").value;
    __set(c.querySelector(".q-pattern"), "ls -la *"); await __until(() => c.querySelector(".q-pattern").value === "ls -la *");
    c.querySelector(".q-allow-chat").click(); await __until(() => __count("answer_question") === 3);
    const r3 = __calls.filter((x) => x.cmd === "add_permission_rule")[2].args;
    const risks = [riskA, riskB].join(), shown = [shownA, shownB, shownC], beside = besideA && besideB;   // one card at a time (1 of N)
    return { ok: risks === "read-only,runs shell" && shown.join("|") === "git status *|npm run build|ls *" && beside
               && r1.tool === "Bash" && r1.pattern === "git status *" && r1.chat === "c1" && ans1.id === "q-r1" && ans1.text === "allow" && first
               && r2.tool === "Bash" && r2.pattern === "npm run build" && r2.chat === null && ans2.id === "q-r2" && ans2.text === "allow"
               && r3.pattern === "ls -la *" && r3.chat === "c1",
             detail: JSON.stringify({ risks, shown, beside, r1, ans1, first, r2, ans2, r3 }) };` },
  { name: "always allowing an MCP tool saves the hash of its server config with the rule; other tools save none", cfg: { chatRunning: true, chatTail: [
      { event: "question", kind: "permission", id: "q-m1", tool: "mcp__gh__list", text: "Allow mcp__gh__list?", input: { q: 1 }, risk: "", pattern: "", subject: "", bind: "a".repeat(64) },
      { event: "question", kind: "permission", id: "q-m2", tool: "Bash", text: "Allow Bash?", input: { command: "ls" }, risk: "read-only", pattern: "ls", subject: "ls" }] }, body: `
    ${toChat} await __until(() => __q('.question-card[data-id="q-m1"]'));   // one card at a time (1 of N)
    __q('.question-card[data-id="q-m1"] .q-always').click(); await __until(() => __q('.question-card[data-id="q-m1"] .q-always-save')); __q('.question-card[data-id="q-m1"] .q-always-save').click(); await __until(() => __count("answer_question") === 1);
    await __until(() => __q('.question-card[data-id="q-m2"] .q-allow:not([disabled])'));   // a card in the place of one just answered takes clicks after a moment
    __q('.question-card[data-id="q-m2"] .q-always').click(); await __until(() => __q('.question-card[data-id="q-m2"] .q-always-save')); __q('.question-card[data-id="q-m2"] .q-always-save').click(); await __until(() => __count("answer_question") === 2);
    const [r1, r2] = __calls.filter((x) => x.cmd === "add_permission_rule").map((x) => x.args);
    return { ok: r1.tool === "mcp__gh__list" && r1.bind === "a".repeat(64) && r2.tool === "Bash" && r2.bind == null,
             detail: JSON.stringify({ r1, r2 }) };` },
  { name: "an MCP tool whose server config cannot be told apart offers no rule, only once or deny", cfg: { chatRunning: true, chatTail: [
      { event: "question", kind: "permission", id: "q-u1", tool: "mcp__plugin_x__do", text: "Allow?", input: { q: 1 }, risk: "", pattern: "", subject: "", bind: "unknown" }] }, body: `
    ${toChat} await __until(() => __q(".question-card .q-allow"));
    const c = __q(".question-card"), rules = !!c.querySelector(".q-always") || !!c.querySelector(".q-allow-chat"), once = !!c.querySelector(".q-allow");
    const why = c.textContent.includes("cannot be saved");
    return { ok: !rules && once && why, detail: JSON.stringify({ rules, once, why, text: c.textContent }) };` },
  { name: "a command no rule can cover (Codex, another folder) offers only once or deny, and shows the folder", cfg: { chatEngine: "codex", chatRunning: true, chatTail: [
      { event: "question", kind: "permission", id: "q-u2", tool: "Bash", text: "Allow Bash?", input: { command: "git status", cwd: "/other" }, risk: "read-only", pattern: "", subject: "", bind: "unknown" }] }, body: `
    ${toChat} await __until(() => __q(".question-card .q-allow")); const c = __q(".question-card");
    return { ok: !c.querySelector(".q-always, .q-allow-chat") && c.textContent.includes("you are asked each time") && c.textContent.includes("/other"), detail: c.textContent };` },
  { name: "a command you stopped does not spin on in the next turn", cfg: { chatRunning: true, chatTail: [
      { event: "user", text: "Run it" }, { event: "tool_call", id: "t-s1", name: "Bash", status: "running", detail: "sleep 99" }, { event: "turn_done", stopped: true },
      { event: "user", text: "Go on" }, { event: "tool_call", id: "t-s2", name: "Bash", status: "running", detail: "make later" }] }, body: `
    ${toChat} const row = (x) => [...document.querySelectorAll("button")].find((b) => b.textContent.includes(x)); await __until(() => row("make later"));
    const spins = (x) => !!row(x).querySelector(".animate-spin"); return { ok: !spins("sleep 99") && spins("make later"), detail: JSON.stringify([spins("sleep 99"), spins("make later")]) };` },
  { name: "a rule that cannot be saved leaves the permission question unanswered", cfg: { ruleError: "disk full", chatRunning: true, chatTail: [
      { event: "question", kind: "permission", id: "q-r3", tool: "Edit", text: "Allow Edit?", input: { file_path: "/demo/a.ts" }, risk: "writes files", pattern: "/demo/a.ts", subject: "/demo/a.ts" }] }, body: `
    ${toChat} await __until(() => __q(".question-card .q-allow-chat")); __q(".q-allow-chat").click();
    await __until(() => __count("add_permission_rule") === 1); await __sleep(200);
    return { ok: __count("answer_question") === 0 && !!__q(".question-card") && !__q(".q-allow-chat").disabled && document.body.textContent.includes("disk full"),
             detail: "answers=" + __count("answer_question") };` },
  { name: "Settings lists saved permission rules and folders; a rule is removed, a folder flipped and forgotten", cfg: {
      rules: [{ tool: "Bash", pattern: "git status *" }, { tool: "WebFetch", pattern: "https://docs.test/*" }], folders: { "/demo": true, "/other": false } }, body: `
    __q('.mtab[data-mode="settings"]').click(); await __until(() => __q('[data-tab="permissions"]')); __q('[data-tab="permissions"]').click();
    await __until(() => document.querySelectorAll(".rule-row").length === 2 && document.querySelectorAll(".folder-row").length === 2);
    const codex = __q("#permissions").textContent.includes("Codex chats never ask");
    __q(".rule-row .rule-remove").click(); await __until(() => __q("#perm-remove-confirm-yes")); __q("#perm-remove-confirm-yes").click();
    await __until(() => document.querySelectorAll(".rule-row").length === 1);
    const rm = __calls.find((x) => x.cmd === "remove_permission_rule").args;
    __q('.folder-row[data-trusted="true"] .folder-flip').click(); await __until(() => document.querySelectorAll('.folder-row[data-trusted="false"]').length === 2);
    const flip = __calls.find((x) => x.cmd === "set_folder_trust").args;
    __q(".folder-row .folder-forget").click(); await __until(() => __q("#perm-remove-confirm-yes")); __q("#perm-remove-confirm-yes").click();
    await __until(() => document.querySelectorAll(".folder-row").length === 1);
    const forget = __calls.filter((x) => x.cmd === "set_folder_trust")[1].args;
    return { ok: codex && rm.tool === "Bash" && rm.pattern === "git status *" && flip.folder === "/demo" && flip.trusted === false && forget.folder === "/demo" && forget.trusted === null,
             detail: JSON.stringify({ codex, rm, flip, forget }) };` },
  { name: "the spec pane renders the spec, comments on a selection go back as a spec turn, and it saves as a file", cfg: { chatCwd: "/demo", chatTail: SPEC_MD }, body: `
    ${toChat} await __until(() => __q("#spec-review")); __q("#spec-review").click(); await __until(() => __q("#spec-body strong"));
    const rendered = __q("#spec-body h3").textContent === "Plan" && __q("#spec-body strong").textContent === "theme";
    const r = document.createRange(); r.selectNodeContents(__q("#spec-body strong")); getSelection().removeAllRanges(); getSelection().addRange(r);
    __q("#spec-body").dispatchEvent(new MouseEvent("mouseup", { bubbles: true })); await __until(() => __q("#spec-comment"));
    __q("#spec-comment").click(); await __until(() => __q("#spec-note"));
    __set(__q("#spec-note"), "call it appearance"); await __sleep(30); __q("#spec-note-add").click(); await __until(() => __q(".spec-note"));
    const hint = __q("#spec-path").placeholder;
    __set(__q("#spec-path"), "docs/plan.md"); await __sleep(30); __q("#spec-save").click(); await __until(() => __count("write_file") === 1);
    const w = __calls.find((x) => x.cmd === "write_file").args;
    __q("#spec-send-notes").click(); await __until(() => __count("send_chat") === 1);
    const sc = __calls.find((x) => x.cmd === "send_chat").args;
    return { ok: rendered && hint === "docs/specs/plan.md" && w.root === "/demo" && w.path === "docs/plan.md" && w.create === true && w.text.startsWith("# Plan") && w.text.endsWith("\\n")
               && sc.spec === true && sc.message.includes("> theme") && sc.message.includes("call it appearance") && await __until(() => !__q("#spec-pane")),
             detail: JSON.stringify({ rendered, hint, w: { ...w, text: w.text.slice(0, 20) }, sc: sc.message }) };` },
  { name: "approving from the plan pane builds in this chat with the chosen access", cfg: { chatTail: SPEC_MD }, body: `
    ${toChat} await __until(() => __q("#spec-review")); __q("#spec-review").click(); await __until(() => __q("#spec-level"));
    __q("#spec-level").click(); ${option("Edit files")}
    __q("#spec-pane-approve").click(); await __until(() => __count("send_chat") === 1);
    const a = __calls.find((x) => x.cmd === "send_chat").args;
    return { ok: a.id === "c1" && a.autonomy === "low" && a.spec === false && a.message.startsWith("Implement the approved plan") && __count("new_chat") === 0,
             detail: JSON.stringify(a) };` },
  { name: "approving from the spec pane into a new chat starts it in the same folder with the spec as its message", cfg: { chatCwd: "/demo", chatTail: SPEC_MD }, body: `
    ${toChat} await __until(() => __q("#spec-review")); __q("#spec-review").click(); await __until(() => __q("#spec-where"));
    __q("#spec-where").click(); ${option("In a new chat")}
    __q("#spec-pane-approve").click(); await __until(() => __count("send_chat") === 1);
    const nc = __calls.find((x) => x.cmd === "new_chat").args, sc = __calls.find((x) => x.cmd === "send_chat").args;
    await __until(() => __q("#chat") && __q("#chat").dataset.chat === "c3");
    return { ok: nc.cwd === "/demo" && nc.untrusted === false && sc.id === "c3" && sc.autonomy === "medium" && sc.message.includes("Add a **theme** setting") && __q("#chat").dataset.chat === "c3",
             detail: JSON.stringify({ nc, sc, open: __q("#chat") && __q("#chat").dataset.chat }) };` },
  { name: "the files panel edits and saves a text file and never drops an unsaved edit", cfg: {}, body: `
    ${runA} __q("#panel-files").click(); await __until(() => __q('#files-list [data-path="src"]'));
    __q('#files-list [data-path="src"]').click(); await __until(() => __q('#files-list [data-path="src/app.tsx"]'));
    __q('#files-list [data-path="src/app.tsx"]').click(); await __until(() => __q("#files-edit"));
    __q("#files-edit").click(); await __until(() => __q("#files-editor"));
    const clean = __q("#files-save").disabled && __q("#files-editor").value === "const a = 1\\nexport default a\\n";
    __set(__q("#files-editor"), "const a = 2\\n"); await __sleep(30);
    __q('#files-list [data-path="README.md"]').click(); await __sleep(150);
    const kept = __q("#preview-path").textContent === "● src/app.tsx" && __q("#files-editor").value === "const a = 2\\n" && __count("read_file") === 1;
    __key(__q("#files-editor"), "s", true); await __until(() => __count("write_file") === 1);
    const w = __calls.find((x) => x.cmd === "write_file").args;
    await __until(() => __q("#preview .preview-text"));
    const after = __q("#preview .preview-text").textContent === "const a = 2" && __q("#preview-path").textContent === "src/app.tsx";
    __q("#files-edit").click(); await __until(() => __q("#files-editor")); __set(__q("#files-editor"), "x"); await __sleep(30);
    __q("#files-cancel").click(); await __until(() => __q("#preview .preview-text"));
    const cancelled = __q("#preview .preview-text").textContent === "const a = 2" && __count("write_file") === 1;
    return { ok: clean && kept && w.root === "/demo" && w.path === "src/app.tsx" && w.text === "const a = 2\\n" && w.create === undefined && after && cancelled,
             detail: JSON.stringify({ clean, kept, w, after, cancelled }) };` },
  { name: "the files panel previews Markdown rendered (source on demand), images, and PDF pages drawn as images", cfg: { files: ["README.md", "logo.png", "doc.pdf"] }, body: `
    ${runA} __q("#panel-files").click(); await __until(() => __q('#files-list [data-path="README.md"]'));
    __q('#files-list [data-path="README.md"]').click(); await __until(() => __q("#preview-md strong"));
    const md = __q("#preview-md strong").textContent === "bold";
    __q("#files-source").click(); await __until(() => __q("#preview .preview-text")); const src = __q("#preview .preview-text").textContent.startsWith("# Read me");
    __q('#files-list [data-path="logo.png"]').click(); await __until(() => __q("#preview-image"));
    const img = __q("#preview-image").src.startsWith("data:image/png;base64,") && __calls.find((x) => x.cmd === "read_image").args.path === "logo.png" && !__q("#files-edit");
    __q('#files-list [data-path="doc.pdf"]').click(); await __until(() => document.querySelectorAll("#preview-pdf .pdf-page").length === 2);
    const pdf = __calls.find((x) => x.cmd === "render_pdf").args, pages = [...document.querySelectorAll("#preview-pdf .pdf-page")];
    const pdfOk = pdf.root === "/demo" && pdf.path === "doc.pdf" && pages.every((p) => p.src.startsWith("data:image/png;base64,")) && pages[1].alt === "Page 2 of 2" && !__q("#files-edit");
    return { ok: md && src && img && pdfOk && __count("read_file") === 1 && __csp === 0, detail: JSON.stringify({ md, src, img, pdfOk, reads: __count("read_file"), csp: __csp }) };` },
  { name: "the files panel says how many PDF pages it drew of a long PDF, copies the full path and shows the file in Finder", cfg: { files: ["docs/big.pdf"], pdfTotal: 40 }, body: `
    ${runA} __q("#panel-files").click(); await __until(() => __q("#files-filter")); __set(__q("#files-filter"), "big"); await __until(() => __q('#files-list [data-path="docs/big.pdf"]'));
    __q('#files-list [data-path="docs/big.pdf"]').click(); await __until(() => __q("#preview-pdf p"));
    const note = / of 40 pages shown/.test(__q("#preview-pdf p").textContent);
    let copied = null; Object.defineProperty(navigator, "clipboard", { value: { writeText: async (t) => { copied = t; } }, configurable: true });
    __q("#files-copy-path").click(); await __until(() => copied);
    __q("#files-reveal").click(); await __until(() => __count("reveal_file") === 1);
    const rv = __calls.find((x) => x.cmd === "reveal_file").args;
    return { ok: note && copied === "/demo/docs/big.pdf" && rv.root === "/demo" && rv.path === "docs/big.pdf" && __q("#files-copy-path").getAttribute("aria-label") === "Copy path",
             detail: JSON.stringify({ note, copied, rv }) };` },
  { name: "a save over a file that changed on disk asks: overwrite saves without the check, reload drops the edit and reads it again", cfg: { clash: true }, body: `
    ${runA} __q("#panel-files").click(); await __until(() => __q('#files-list [data-path="README.md"]'));
    __q('#files-list [data-path="README.md"]').click(); await __until(() => __q("#files-edit"));
    const order = __calls.filter((x) => x.cmd === "file_stamp" || x.cmd === "read_file").map((x) => x.cmd).join();
    __q("#files-edit").click(); await __until(() => __q("#files-editor")); __set(__q("#files-editor"), "mine\\n"); await __sleep(30);
    __q("#files-save").click(); await __until(() => __q("#files-clash"));
    const first = __calls.filter((x) => x.cmd === "write_file")[0].args, stillEditing = __q("#files-editor").value === "mine\\n";
    __q("#files-clash-overwrite").click(); await __until(() => __count("write_file") === 2 && !__q("#files-editor"));
    const second = __calls.filter((x) => x.cmd === "write_file")[1].args;
    window.__clashed = 0; __q("#files-edit").click(); await __until(() => __q("#files-editor")); __set(__q("#files-editor"), "again\\n"); await __sleep(30);
    __key(__q("#files-editor"), "s", true); await __until(() => __q("#files-clash"));
    const third = __calls.filter((x) => x.cmd === "write_file")[2].args;
    __q("#files-clash-reload").click(); await __until(() => __q("#preview-md strong") && !__q("#files-editor") && !__q("#files-clash"));
    return { ok: order === "file_stamp,read_file" && first.expect === "s1" && stillEditing && second.expect === undefined && second.text === "mine\\n"
               && third.expect === "s2" && __count("write_file") === 3 && __count("read_file") === 2 && !__q("#files-clash"),
             detail: JSON.stringify({ order, first, second, third, writes: __count("write_file"), reads: __count("read_file") }) };` },
  { name: "terminal tabs: + opens another shell, tabs switch by click and arrows, closing one closes its shell", cfg: { ptyNext: 7 }, body: `
    ${runA} __key(document.body, "j", true); await __until(() => __count("pty_open") === 1, 5000);
    const tabs = () => [...document.querySelectorAll("#side-panel .term-tab button[aria-pressed]")];
    const single = tabs().length === 0;
    __q("#term-new").click(); await __until(() => __count("pty_open") === 2 && tabs().length === 2, 5000);
    await __until(() => document.querySelectorAll("#side-panel .term-view").length === 2);
    const second = [tabs()[1].getAttribute("aria-pressed"), document.querySelectorAll("#side-panel .term-view").length, document.querySelectorAll("#terminal").length].join() === "true,2,1";
    tabs()[1].focus(); __key(tabs()[1], "ArrowLeft"); await __until(() => tabs()[0].getAttribute("aria-pressed") === "true");
    __q('#side-panel [aria-label="Close terminal 2"]').click(); await __until(() => __count("pty_close") === 1);
    const closed = __calls.find((x) => x.cmd === "pty_close").args.id === 8 && tabs().length === 0 && document.querySelectorAll("#side-panel .term-view").length === 1;
    return { ok: single && second && closed, detail: JSON.stringify({ single, second, closed, sel: tabs().map((t) => t.getAttribute("aria-pressed")), terms: document.querySelectorAll("#side-panel .term-view").length, opens: __count("pty_open"), closes: __calls.filter((x) => x.cmd === "pty_close").map((x) => x.args) }) };` },
  { name: "tiles resize with the line between them (keys and pointer) and swap with a handle (keys and drag), remembered", cfg: { storage: { "practorum.chatTiles": JSON.stringify({ layout: 2, ids: ["c1", "c2"] }) } }, body: `
    __q('.mtab[data-mode="chat"]').click(); await __until(() => document.querySelectorAll("#chat-tiles .chat-tile").length === 2); await __sleep(300);
    const order = () => [...document.querySelectorAll("#chat-tiles [data-cell-id]")].map((t) => t.dataset.cellId).join();
    const sep = __q('#chat-tiles [data-split="col"]'); sep.focus(); __key(sep, "ArrowRight"); await __until(() => sep.getAttribute("aria-valuenow") === "52"); __key(sep, "ArrowRight"); await __sleep(80);
    const keyed = sep.getAttribute("aria-valuenow");
    const box = __q("#chat-tiles > div").getBoundingClientRect();
    sep.dispatchEvent(new PointerEvent("pointerdown", { bubbles: true, pointerId: 1, clientX: box.left + box.width / 2, clientY: 100 }));
    sep.dispatchEvent(new PointerEvent("pointermove", { bubbles: true, pointerId: 1, clientX: box.left + box.width * 0.3, clientY: 100 }));
    sep.dispatchEvent(new PointerEvent("pointerup", { bubbles: true, pointerId: 1 })); await __sleep(80);
    const dragged = sep.getAttribute("aria-valuenow"), cols = getComputedStyle(__q("#chat-tiles > div")).gridTemplateColumns;
    const handles = document.querySelectorAll("#chat-tiles .tile-move");
    handles[0].focus(); __key(handles[0], "ArrowRight"); await __until(() => order() === "c2,c1");
    const focusKept = document.activeElement && document.activeElement.closest("[data-cell-id]").dataset.cellId === "c1";
    const h = __q('[data-cell-id="c1"] .tile-move'), target = __q('[data-cell-id="c2"]').getBoundingClientRect();
    h.dispatchEvent(new PointerEvent("pointerdown", { bubbles: true, pointerId: 2 }));
    h.dispatchEvent(new PointerEvent("pointerup", { bubbles: true, pointerId: 2, clientX: target.left + target.width / 2, clientY: target.top + target.height / 2 }));
    await __until(() => order() === "c1,c2");
    const saved = JSON.parse(localStorage.getItem("practorum.chatTiles"));
    return { ok: keyed === "54" && dragged === "30" && order() === "c1,c2" && focusKept && saved.ids.join() === "c1,c2" && saved.split.col === 30,
             detail: JSON.stringify({ keyed, dragged, cols, order: order(), focusKept, saved }) };` },
  { name: "/create-skill drafts a skill from the chat, and the draft opens prefilled for review and save", cfg: { chatSession: "s1", chatTail: USED, chatCwd: "/demo" }, body: `
    ${toChat} __set(__q("#chat-input"), "/create-skill"); await __sleep(20); __key(__q("#chat-input"), "Enter");
    await __until(() => __count("chat_tool") === 1); const t = __calls.find((x) => x.cmd === "chat_tool").args;
    __chats.c1.messages.push({ event: "notice", kind: "skill_draft", text: "Drafted a skill from this chat",
      draft: "\`\`\`markdown\\n---\\nname: fix-login\\ndescription: \\"Fix login bugs fast\\"\\n---\\n# Steps\\n1. Run the tests\\n\`\`\`" });
    await __until(() => __q("#skill-name") && __q("#skill-name").value === "fix-login", 8000);
    const desc = __q("#skill-desc").value, body = __q("#skill-body-input").value;
    __q("#skill-save").click(); await __until(() => __count("create_skill") === 1);
    const c = __calls.find((x) => x.cmd === "create_skill").args;
    return { ok: t.tool === "skill" && t.id === "c1" && desc === "Fix login bugs fast" && body === "# Steps\\n1. Run the tests" && c.name === "fix-login" && c.scope === "user" && c.repo === "/demo",
             detail: JSON.stringify({ t, desc, body, c }) };` },
  { name: "/create-skill before any message only explains", cfg: {}, body: `
    ${toChat} __set(__q("#chat-input"), "/create-skill"); await __sleep(20); __key(__q("#chat-input"), "Enter"); await __sleep(200);
    return { ok: __count("chat_tool") === 0 && document.body.textContent.includes("Send a message first"), detail: "tools=" + __count("chat_tool") };` },
  { name: "a new chat picks where it works (an own worktree, then shown as its branch); deleting it says when the worktree stays", cfg: { chatCwd: "/demo",
      kept: "Kept the worktree /demo/.practorum/chat-c3: it has uncommitted changes" }, body: `
    ${toChat} const startedHasNone = !__q("#chat-workspace");
    __key(document.body, "n", true); await __until(() => __q("#chat") && __q("#chat").dataset.chat === "c3" && __q("#chat-workspace"));
    __q("#chat-workspace").click(); ${option("Work in an own worktree")}
    await __until(() => __q("#chat-branch")); const ws = __calls.find((x) => x.cmd === "chat_workspace").args;
    const shown = __q("#chat-branch").textContent.includes("practorum/chat-c3") && __q("#chat-branch").textContent.includes("worktree") && !__q("#chat-workspace");
    ${chatMenu("delete")} await __until(() => __q("#chat-delete")); const label = __q("#chat-delete").textContent;
    __q("#chat-delete-yes").click(); await __until(() => document.body.textContent.includes("Kept the worktree"));
    return { ok: startedHasNone && ws.id === "c3" && ws.mode === "worktree" && shown && label.includes("worktree") && __count("delete_chat") === 1,
             detail: JSON.stringify({ startedHasNone, ws, shown, label }) };` },
  { name: "a new chat's title reaches the sidebar with its first message", cfg: {}, body: `
    ${toChat} __key(document.body, "n", true); await __until(() => __q("#chat") && __q("#chat").dataset.chat === "c3");
    const rows = () => [...document.querySelectorAll("aside button, nav button, [data-slot^=sidebar] button")].map((b) => b.textContent.trim());
    ${say("Fix the date bug")} const named = await __until(() => rows().some((x) => x.includes("Fix the date bug")));
    return { ok: !!named, detail: JSON.stringify({ rows: rows().slice(0, 30) }) };` },
  { name: "an untrusted folder shows its blocker before sending", cfg: { chatCwd: "/demo", askTrust: "/demo" }, body: `
    ${toChat} const shown = await __until(() => (__q("#chat-blocker") || {}).textContent?.includes("/demo"));
    __q("#chat-blocker-trust").click();   // the core asks natively; the check's answer is Trust
    const gone = await __until(() => !__q("#chat-blocker"));
    return { ok: !!shown && gone && __count("send_chat") === 0 && __calls.some((x) => x.cmd === "set_folder_trust" && x.args.trusted === true),
             detail: JSON.stringify({ shown: !!shown, gone, sends: __count("send_chat") }) };` },
  { name: "a missing engine disables Send and Enter sends nothing (blocker)", cfg: { sendBlock: { kind: "engine", detail: "codex" } }, body: `
    ${toChat} ${say("hello")} await __sleep(200);
    const off = __q("#chat-send").disabled, box = __q("#chat-input").value, line = (__q("#chat-blocker") || {}).textContent || "";
    return { ok: off && __count("send_chat") === 0 && box === "hello" && line.includes("Codex"), detail: JSON.stringify({ off, sends: __count("send_chat"), box, line }) };` },
  { name: "the first message in an undecided folder asks to trust it; the answer is saved and the message sent", cfg: { chatCwd: "/demo", askTrust: "/demo", trustAnswer: false }, body: `
    ${toChat} ${say("hello")} await __until(() => __count("send_chat") === 2);
    const t = __calls.find((x) => x.cmd === "set_folder_trust").args, again = __calls.filter((x) => x.cmd === "send_chat")[1].args;
    return { ok: t.folder === "/demo" && t.trusted === true && !t.run && __cfg.folders["/demo"] === false && again.message === "hello" && __q("#chat-input").value === "" && !__q("#trust-dialog"),
             detail: JSON.stringify({ t, saved: __cfg.folders, again: again.message, box: __q("#chat-input").value }) };` },
  { name: "Cancel in the trust question sends nothing and keeps the message", cfg: { chatCwd: "/demo", askTrust: "/demo", trustAnswer: null }, body: `
    ${toChat} ${say("hello")} await __until(() => __count("set_folder_trust") === 1); await __sleep(300);
    return { ok: __count("send_chat") === 1 && __q("#chat-input").value === "hello" && !("/demo" in (__cfg.folders || {})),
             detail: JSON.stringify({ sends: __count("send_chat"), box: __q("#chat-input").value }) };` },
  { name: "a run in an undecided folder asks to trust it first; Trust saves it and starts the run", cfg: { askTrust: "/demo" }, body: `
    practorum.setRepo("/demo"); __q("#new").click(); await __sleep(300); __set(__q("#brief"), "x"); await __sleep(20); __q("#start").click();
    await __until(() => __count("start_run") === 2 && !__q("#modal"));
    const t = __calls.find((x) => x.cmd === "set_folder_trust").args;   // run: the native question's note is about runs
    return { ok: t.folder === "/demo" && t.trusted === true && t.run === true && !__q("#run-err"), detail: JSON.stringify({ t, starts: __count("start_run") }) };` },
  { name: "a run in a folder marked untrusted does not start", cfg: { askTrust: "/demo", trustAnswer: false }, body: `
    practorum.setRepo("/demo"); __q("#new").click(); await __sleep(300); __set(__q("#brief"), "x"); await __sleep(20); __q("#start").click();
    await __until(() => __q("#run-err"));
    return { ok: __q("#run-err").textContent.includes("not trusted") && __count("start_run") === 1, detail: __q("#run-err").textContent };` },
  { name: "inbox keys: G G first, ⇧G last, I details, S the snooze menu, O opens; not while typing; all in the shortcuts", cfg: { inbox: INBOX }, body: `
    const IDS = ${JSON.stringify(INBOX.map((i) => i.id))};
    __q('.mtab[data-mode="inbox"]').click(); await __until(() => __q(".inbox-item"));
    const press = (key, shift) => document.activeElement.dispatchEvent(new KeyboardEvent("keydown", { key, shiftKey: !!shift, bubbles: true, cancelable: true }));
    const sel = () => (__q(".inbox-item.sel") || {}).dataset?.id;
    press("G", true); const last = await __until(() => sel() === IDS[4]);
    press("g"); press("g"); const first = await __until(() => sel() === IDS[0]);
    press("i"); const info = await __until(() => __q("#inbox-info") && __q("#inbox-info").textContent.includes("run-a"));
    press("j"); const follows = await __until(() => __q("#inbox-info").textContent.includes("run-p"));
    press("s"); const menu = await __until(() => __q(".snooze-tomorrow"));
    __key(document.activeElement, "Escape"); await __until(() => !__q(".snooze-tomorrow"));
    __q(".answer-text").focus(); press("G", true); press("i"); await __sleep(150);
    const typing = sel() === IDS[1] && !!__q("#inbox-info");
    __q(".inbox-item.sel").focus(); press("i"); const closed = await __until(() => !__q("#inbox-info"));
    press("o"); const opened = await __until(() => __calls.some((x) => x.cmd === "read_run" && x.args.space === "/demo/.practorum/run-p") && !__q("#inbox"));
    __key(document.body, "/", true); await __until(() => __q("#shortcuts")); const keys = __q("#shortcuts").textContent;
    const listed = ["First item", "Last item", "Snooze the item", "Show or hide the details", "Open the item's run or chat"].every((k) => keys.includes(k));
    return { ok: last && first && info && follows && menu && typing && closed && opened && listed,
             detail: JSON.stringify({ last, first, info, follows, menu, typing, closed, opened, listed }) };` },
  { name: "Settings → Inbox chooses which events make inbox items; the list and the badge follow", cfg: { inbox: INBOX }, body: `
    await __until(() => __q("#inbox-count")); const before = __q("#inbox-count").textContent;
    __q('.mtab[data-mode="settings"]').click(); await __until(() => __q('[data-tab="inbox"]')); __q('[data-tab="inbox"]').click(); await __until(() => __q("#inbox-kind-question"));
    __q("#inbox-kind-question").click();
    const asked = await __until(() => __calls.some((x) => x.cmd === "list_inbox" && x.args.kinds && !x.args.kinds.includes("question") && x.args.kinds.includes("plan")));
    const badge = await __until(() => (__q("#inbox-count") || {}).textContent === "2");
    const saved = JSON.parse(localStorage.getItem("practorum.settings")).inboxKinds;
    __q('.mtab[data-mode="inbox"]').click(); await __until(() => __q(".inbox-item"));
    const kinds = [...document.querySelectorAll(".inbox-item")].map((x) => x.dataset.kind).join();
    return { ok: before === "4" && asked && badge && saved.question === false && kinds === "plan,paused,failed",
             detail: JSON.stringify({ before, asked, badge: (__q("#inbox-count") || {}).textContent, saved, kinds }) };` },
  { name: "a notification carries its run or chat, and a click on it opens that run or chat", cfg: { listLive: true, liveDoneAt: 5000, chatRunning: true,
      chatTail: [{ event: "question", id: "q-n1", text: "Which one?", options: [] }] }, body: `
    practorum.setRepo("/demo"); await __until(() => __notes.some((n) => n.startsWith("Run finished")), 10000);
    const runExtra = __noteExtras[__notes.findIndex((n) => n.startsWith("Run finished"))];
    ${toChat} await __until(() => __notes.some((n) => n.includes("Which one?")));
    const chatExtra = __noteExtras[__notes.findIndex((n) => n.includes("Which one?"))];
    __q('.mtab[data-mode="inbox"]').click(); await __until(() => __q("#inbox"));
    __on["notification-open"]({ payload: { space: "/demo/.practorum/run-a" } });
    const run = await __until(() => __q('.mtab[data-mode="runs"]').getAttribute("aria-pressed") === "true" && __calls.some((x) => x.cmd === "read_run" && x.args.space === "/demo/.practorum/run-a"));
    __on["notification-open"]({ payload: { chat: "c2" } });
    const chat = await __until(() => (__q("#chat-title") || {}).textContent === "chat two");
    return { ok: runExtra && runExtra.space === "/demo/.practorum/run-live" && chatExtra && chatExtra.chat === "c1" && run && chat,
             detail: JSON.stringify({ runExtra, chatExtra, run, chat }) };` },
  { name: "a review-comments or automation notification opens its pull request or dashboard; the Inbox opens a review item", cfg: { ...REVIEW_CFG, autos: AUTOS,
      dashboardHtml: "<h1>Builds</h1>", inbox: [{ id: "review:/demo#12:comment:C3", kind: "review", project: "demo", title: "New review comments on PR #12 — Fix?", time: 1, seen: false, repo: "/demo", number: 12, count: 2 }] }, body: `
    practorum.setRepo("/demo"); await __sleep(200);
    __on["notification-open"]({ payload: { repo: "/demo", pr: 12 } });
    const pr = await __until(() => __q('.mtab[data-mode="reviews"]').getAttribute("aria-pressed") === "true" && __q("#pr-detail") && __calls.some((x) => x.cmd === "pr_view" && x.args.number === 12));
    __on["notification-open"]({ payload: { automation: "nightly" } });
    const dash = await __until(() => __q('.mtab[data-mode="automations"]').getAttribute("aria-pressed") === "true" && __q("#auto-dashboard"), 5000);
    await __key(document.activeElement || document.body, "Escape"); await __until(() => !__q("#auto-detail"));
    __q('.mtab[data-mode="inbox"]').click(); await __until(() => __q('.inbox-item[data-kind="review"] .inbox-open'));
    const n0 = __count("pr_view"); __q('.inbox-item[data-kind="review"] .inbox-open').click();
    const inbox = await __until(() => __q('.mtab[data-mode="reviews"]').getAttribute("aria-pressed") === "true" && __count("pr_view") > n0 && !!__q("#pr-detail"));
    return { ok: !!(pr && dash && inbox), detail: JSON.stringify({ pr: !!pr, dash: !!dash, inbox: !!inbox }) };` },
  { name: "each kind of notification has its own sound, the default one, or none", cfg: { listLive: true, liveDoneAt: 5000, chatRunning: true,
      chatTail: [{ event: "question", id: "q-s1", text: "Quiet?", options: [] }], settings: { notifySound: "Glass", notifySounds: { done: "Hero" } } }, body: `
    __q('.mtab[data-mode="settings"]').click(); await __until(() => __q('[data-tab="notifications"]')); __q('[data-tab="notifications"]').click();
    await __until(() => __q("#notify-sound-question")); const shown = __q("#notify-sound-done").textContent;
    __q("#notify-sound-question").click(); await __until(() => [...document.querySelectorAll('[role="option"]')].some((o) => o.textContent === "No sound"));
    [...document.querySelectorAll('[role="option"]')].find((o) => o.textContent === "No sound").click();
    await __until(() => (JSON.parse(localStorage.getItem("practorum.settings")).notifySounds || {}).question === "none");
    const saved = JSON.parse(localStorage.getItem("practorum.settings")).notifySounds;
    __q("#notify-test").click(); await __until(() => __notes.length === 1);
    practorum.setRepo("/demo"); await __until(() => __notes.some((n) => n.startsWith("Run finished")), 10000);
    ${toChat} await __until(() => __notes.some((n) => n.includes("Quiet?")));
    const done = __notes.find((n) => n.startsWith("Run finished")), q = __notes.find((n) => n.includes("Quiet?"));
    return { ok: shown.includes("Hero") && saved.done === "Hero" && __notes[0].endsWith("[Glass]") && done.endsWith("[Hero]") && !q.includes("["),
             detail: JSON.stringify({ shown, saved, notes: __notes }) };` },
  { name: "⌘K finds chat message text and settings sections, and puts the commands used last on top", cfg: {}, body: `
    await practorum.openPalette(); await __until(() => __q("[cmdk-input]"));
    __set(__q("[cmdk-input]"), "second"); const msg = await __until(() => __q('#pal-messages [data-chat="c2"]'));
    const sc = __calls.find((x) => x.cmd === "search_sessions");
    __set(__q("[cmdk-input]"), "notif"); const setting = await __until(() => __q('[data-settings="notifications"]'));
    __q('[data-settings="notifications"]').click(); const opened = await __until(() => !!__q("#notify-kinds"));
    await practorum.openPalette(); await __until(() => __q('[data-cmd="sessions"]')); const none = !__q("#pal-recent [data-cmd]");
    __q('[data-cmd="sessions"]').click(); await __until(() => __q("#sessions"));
    await practorum.openPalette(); const recent = await __until(() => __q('#pal-recent [data-cmd="sessions"]'));
    return { ok: !!msg && sc && sc.args.query === "second" && !!setting && opened && none && !!recent && localStorage.getItem("practorum.recentCommands") === '["sessions"]',
             detail: JSON.stringify({ msg: !!msg, sc: sc && sc.args, setting: !!setting, opened, none, recent: !!recent }) };` },
  { name: "⌘B hides and shows the list, ⌘[ and ⌘] go back and forward through the views, ⌘+ ⌘- ⌘0 zoom", cfg: {}, body: `
    ${runA} const listed = !!__q("#runlist");
    __key(document.body, "b", true); const hidden = await __until(() => !__q("#runlist"));
    const saved = JSON.parse(localStorage.getItem("practorum.settings")).sidebarHidden;
    __key(document.body, "b", true); const shown = await __until(() => !!__q("#runlist"));
    __q('.mtab[data-mode="inbox"]').click(); await __until(() => __q("#inbox"));
    __q('.mtab[data-mode="stats"]').click(); await __until(() => __q("#stats"));
    __key(document.body, "[", true); const b1 = await __until(() => !!__q("#inbox"));
    __key(document.body, "[", true); const b2 = await __until(() => __q('.mtab[data-mode="runs"]').getAttribute("aria-pressed") === "true" && !__q("#run").hidden && __q("#run-badge"));
    __key(document.body, "]", true); const f1 = await __until(() => !!__q("#inbox"));
    const zooms = () => __calls.filter((x) => x.cmd === "set_zoom").map((x) => x.args.scale);
    for (const [k, n] of [["=", 1], ["=", 2], ["-", 3], ["0", 4]]) { __key(document.body, k, true); await __until(() => zooms().length === n); }
    const z = JSON.stringify(zooms());
    const keys = (__key(document.body, "/", true), await __until(() => __q("#shortcuts")), __q("#shortcuts").textContent);
    return { ok: listed && hidden && saved === true && shown && b1 && !!b2 && f1 && z === "[1.1,1.2,1.1,1]" && ["Show or hide the list", "Back to the view before", "Zoom in", "Actual size"].every((k) => keys.includes(k)),
             detail: JSON.stringify({ listed, hidden, saved, shown, b1, b2: !!b2, f1, z }) };` },
  { name: "the inbox All view shows done items, and Restore or E brings one back", cfg: { inbox: INBOX.map((i, n) => (n === 2 ? { ...i, done: true } : i)) }, body: `
    __q('.mtab[data-mode="inbox"]').click(); await __until(() => __q(".inbox-item"));
    const open = document.querySelectorAll(".inbox-item").length;
    __q('#inbox-scope [data-scope="all"]').click(); const all = await __until(() => document.querySelectorAll(".inbox-item").length === 5);
    const asked = __calls.some((x) => x.cmd === "list_inbox" && x.args.all === true);
    const row = ${item("failed:/demo/.practorum/run-f")};
    const marked = row.classList.contains("done") && !!row.querySelector(".inbox-restore") && !row.querySelector(".inbox-done");
    row.querySelector(".inbox-restore").click();
    const restored = await __until(() => __calls.some((x) => x.cmd === "mark_inbox" && x.args.restore && x.args.ids[0] === "failed:/demo/.practorum/run-f")
      && !${item("failed:/demo/.practorum/run-f")}.classList.contains("done"));
    ${item("plan:/demo/.practorum/run-a")}.querySelector(".inbox-done").click(); await __until(() => ${item("plan:/demo/.practorum/run-a")}.classList.contains("done"));
    ${item("plan:/demo/.practorum/run-a")}.focus(); document.activeElement.dispatchEvent(new KeyboardEvent("keydown", { key: "e", bubbles: true, cancelable: true }));
    const byKey = await __until(() => !${item("plan:/demo/.practorum/run-a")}.classList.contains("done"));
    __q('#inbox-scope [data-scope="open"]').click(); const back = await __until(() => document.querySelectorAll(".inbox-item").length === 5 && !__q(".inbox-item.done"));
    return { ok: open === 4 && all && asked && marked && restored && byKey && back, detail: JSON.stringify({ open, all, asked, marked, restored, byKey, back }) };` },
  { name: "the Dock badge shows the unread count and clears at 0", cfg: { inbox: INBOX }, body: `
    const badges = () => __calls.filter((x) => x.cmd === "set_badge").map((x) => x.args.count);
    const four = await __until(() => badges().includes(4));
    __q('.mtab[data-mode="inbox"]').click(); await __until(() => __q("#inbox-all-done")); __q("#inbox-all-done").click();
    const cleared = await __until(() => badges()[badges().length - 1] === 0 && !__q("#inbox-count"));
    return { ok: four && cleared, detail: JSON.stringify(badges()) };` },
  { name: "the list's row menu snoozes a run until later and wakes it, and marks a run or chat unread", cfg: { inbox: [
      { id: "failed:/demo/.practorum/run-a", kind: "failed", project: "demo", title: "run-a", time: 1, seen: true, space: "/demo/.practorum/run-a" },
      { id: "chat:c2:1", kind: "chat", project: "", title: "chat two", time: 1, seen: true, chat: "c2" }] }, body: `
    practorum.setRepo("/demo"); await __until(() => __q('#runlist [data-key="run:/demo/.practorum/run-a"]'));
    const row = () => __q('#runlist [data-key="run:/demo/.practorum/run-a"]');
    row().querySelector(".row-menu").click(); await __until(() => __q(".row-unread")); __q(".row-unread").click();
    const unread = await __until(() => __calls.some((x) => x.cmd === "mark_inbox" && x.args.unread === true && x.args.ids[0] === "failed:/demo/.practorum/run-a"));
    const dot = await __until(() => row().querySelector(".row-unread-dot"));
    row().querySelector(".row-menu").click(); await __until(() => __q(".row-snooze-tomorrow")); __q(".row-snooze-tomorrow").click();
    const saved = await __until(() => __org.snoozed["run:/demo/.practorum/run-a"] > Date.now());
    const parked = await __until(() => __q('#runlist [data-group="snoozed"] [data-key="run:/demo/.practorum/run-a"]'));
    row().querySelector(".row-menu").click(); await __until(() => __q(".row-wake")); __q(".row-wake").click();
    const woke = await __until(() => !__q('#runlist [data-group="snoozed"]') && !!row() && !("run:/demo/.practorum/run-a" in __org.snoozed));
    ${toChat} const chatRow = () => __q('#chatlist [data-key="chat:c2"]');
    chatRow().querySelector(".row-menu").click(); await __until(() => __q(".row-unread")); __q(".row-unread").click();
    const chatUnread = await __until(() => __calls.some((x) => x.cmd === "mark_inbox" && x.args.unread === true && x.args.ids[0] === "chat:c2:1"));
    return { ok: unread && !!dot && saved && !!parked && woke && chatUnread, detail: JSON.stringify({ unread, dot: !!dot, saved, parked: !!parked, woke, chatUnread }) };` },
  { name: "the list groups by status or project, saved; the rail order changes by drag or ⌥⇧↓, saved", cfg: { listLive: true, projects: [{ name: "demo", repo: "/demo", defaults: {} }] }, body: `
    practorum.setRepo("/demo"); await __until(() => document.querySelectorAll("#runlist .run").length === 3);
    __q("#group-by").click(); await __until(() => __q('[data-group-by="status"]')); __q('[data-group-by="status"]').click();
    const groups = await __until(() => __q('#runlist [data-group="group:running"]') && __q('#runlist [data-group="group:done"]'));
    const names = [...document.querySelectorAll("#runlist .list-group")].map((g) => g.getAttribute("aria-label")).join();
    const saved = JSON.parse(localStorage.getItem("practorum.settings")).sidebarGroup;
    __q("#group-by").click(); await __until(() => __q('[data-group-by="project"]')); __q('[data-group-by="project"]').click();
    const byProject = await __until(() => __q('#runlist [data-group="group:demo"]') && document.querySelectorAll('#runlist [data-group="group:demo"] .run').length === 3);
    const order = () => [...document.querySelectorAll("#rail [data-rail]")].map((b) => b.dataset.rail).join();
    const inbox = __q('#rail [data-rail="inbox"]'); inbox.focus();
    inbox.dispatchEvent(new KeyboardEvent("keydown", { key: "ArrowDown", altKey: true, shiftKey: true, bubbles: true, cancelable: true }));
    const moved = await __until(() => order().startsWith("runs,inbox,"));
    // a drag within the place's group (the sidebar groups its places)
    const dt = new DataTransfer(); __q('#rail [data-rail="sessions"]').dispatchEvent(new DragEvent("dragstart", { dataTransfer: dt, bubbles: true }));
    __q('#rail [data-rail="runs"]').dispatchEvent(new DragEvent("drop", { dataTransfer: dt, bubbles: true, cancelable: true }));
    const dragged = await __until(() => order().startsWith("sessions,runs,inbox,"));
    const stored = (JSON.parse(localStorage.getItem("practorum.settings")).railOrder || []).join();
    return { ok: !!groups && names === "Running,Done" && saved === "status" && byProject && moved && dragged && stored === order(),
             detail: JSON.stringify({ names, saved, byProject, moved, dragged, order: order(), stored }) };` },
  { name: "All sessions lists runs and chats in one table that sorts by any column and filters", cfg: { sessions: [
      { kind: "run", id: "/demo/.practorum/run-a", title: "run-a", status: "running", project: "demo", engine: "claude-code", updated: 3000, costUsd: 1.5 },
      { kind: "chat", id: "c2", title: "chat two", status: "idle", project: "", engine: "codex", updated: 2000, costUsd: null },
      { kind: "run", id: "/web/.practorum/run-w", title: "run-w", status: "failed", project: "web", engine: "codex", updated: 1000, costUsd: 0.2 }] }, body: `
    __q('.mtab[data-mode="sessions"]').click(); await __until(() => document.querySelectorAll(".session-row").length === 3);
    const order = () => [...document.querySelectorAll(".session-row")].map((r) => r.dataset.id.split("/").pop()).join();
    const byUpdated = order();
    __q('[data-sort="costUsd"]').click(); const byCost = await __until(() => order() === "run-a,run-w,c2");
    __q('[data-sort="title"]').click(); const byName = await __until(() => order() === "c2,run-a,run-w");
    const sorted = __q('th[aria-sort="ascending"]').textContent;
    __q("#sessions-engine").click(); await __until(() => [...document.querySelectorAll('[role="option"]')].some((o) => o.textContent === "Codex"));
    [...document.querySelectorAll('[role="option"]')].find((o) => o.textContent === "Codex").click();
    const codex = await __until(() => order() === "c2,run-w");
    __set(__q("#sessions-search"), "run"); const searched = await __until(() => order() === "run-w");
    __q('.session-row[data-kind="run"] .session-open').click();
    const opened = await __until(() => __calls.some((x) => x.cmd === "read_run" && x.args.space === "/web/.practorum/run-w") && __q('.mtab[data-mode="runs"]').getAttribute("aria-pressed") === "true");
    return { ok: byUpdated === "run-a,c2,run-w" && byCost && byName && sorted === "Name" && codex && searched && opened,
             detail: JSON.stringify({ byUpdated, byCost, byName, sorted, codex, searched, opened, now: order() }) };` },
  { name: "quitting while work runs asks first and says the runs go on; Quit confirms, Cancel stays", cfg: {}, body: `
    await __until(() => __on["quit-requested"]);
    __on["quit-requested"]({ payload: { runs: 2, chats: 1 } }); const shown = await __until(() => __q("#quit-dialog"));
    const text = __q("#quit-dialog").textContent;
    [...__q("#quit-dialog").querySelectorAll("button")].find((b) => b.textContent === "Cancel").click(); const stayed = await __until(() => !__q("#quit-dialog"));
    __on["quit-requested"]({ payload: { runs: 0, chats: 1 } }); await __until(() => __q("#quit-dialog"));
    __q("#quit-confirm").click(); const quit = await __until(() => __count("quit_app") === 1);
    return { ok: shown && text.includes("2 runs and 1 chat turn still working") && text.includes("keep going after Practorum quits") && stayed && __count("quit_app") === 1 && quit,
             detail: text };` },
  { name: "keyboard navigation: ⌘; shows a badge per area and says so, S jumps to the list, J moves, Enter opens and leaves, Esc leaves, a text field ends it", cfg: {}, body: `
    practorum.setRepo("/demo"); await __until(() => document.querySelectorAll("#runlist .run").length >= 2);
    __key(document.body, ";", true);
    const badges = await __until(() => document.querySelectorAll("#nav-hints .nav-hint").length >= 3);
    const hints = [...document.querySelectorAll("#nav-hints .nav-hint")].map((h) => h.textContent).join(""), said = __q("#nav-status").textContent;
    __key(document.body, "s");
    const inList = await __until(() => document.activeElement && document.activeElement.matches("#runlist .run"));
    const first = document.activeElement;
    __key(first, "j"); const moved = await __until(() => document.activeElement !== first && document.activeElement.matches("#runlist .run"));
    const reads = __count("read_run"), sp = document.activeElement.dataset.space || "";
    __key(document.activeElement, "Enter");
    const opened = await __until(() => __count("read_run") > reads && !__q("#nav-hints") && !document.documentElement.hasAttribute("data-nav"));
    __key(document.body, ";", true); await __until(() => __q("#nav-hints"));
    __key(document.body, "Escape"); const left = await __until(() => !__q("#nav-hints") && __q("#nav-status").textContent === "Keyboard navigation off");
    const stopped = __count("stop_run") === 0;
    __key(document.body, ";", true); await __until(() => __q("#nav-hints"));
    __q("#run-search").focus(); const typing = await __until(() => !__q("#nav-hints"));
    return { ok: badges && hints.startsWith("rs") && hints.includes("m") && said.includes("Keyboard navigation on") && inList && moved && opened && left && stopped && typing,
             detail: JSON.stringify({ badges, hints, said, inList, moved, opened, left, stopped, typing, sp }) };` },
  { name: "settings search: matches from every tab stand in for the tab list; a pick opens its tab, marks the field and focuses it; Enter takes the first", cfg: {}, body: `
    __q('.mtab[data-mode="settings"]').click(); await __until(() => __q("#settings-search"));
    __set(__q("#settings-search"), "sound"); await __until(() => __q(".settings-hit"));
    const tabs = [...new Set([...document.querySelectorAll(".settings-hit")].map((b) => b.dataset.hitTab))].join(), listHidden = !__q('[data-tab="general"]');
    [...document.querySelectorAll(".settings-hit")].find((b) => b.textContent.startsWith("Play a sound")).click();
    const jumped = await __until(() => __q('[data-tab="notifications"][aria-current="true"]') && __q("[data-found]") && __q("[data-found]").textContent.includes("Play a sound"));
    const focused = !!__q("[data-found]") && __q("[data-found]").contains(document.activeElement);
    __set(__q("#settings-search"), "zoom in"); await __until(() => __q(".settings-hit"));
    __key(__q("#settings-search"), "Enter");
    const other = await __until(() => __q('[data-tab="shortcuts"][aria-current="true"]') && __q("[data-found]") && __q("[data-found]").textContent.includes("Zoom in"));
    __set(__q("#settings-search"), "qqqq"); const none = await __until(() => (__q("#settings-results") || {}).textContent === "No settings match");
    return { ok: tabs.includes("notifications") && listHidden && jumped && focused && other && none, detail: JSON.stringify({ tabs, listHidden, jumped, focused, other, none }) };` },
  { name: "every settings search entry is on its tab (a renamed or removed field fails here)", cfg: { projects: [{ name: "demo", repo: "/demo", defaults: {} }] }, body: `
    practorum.setRepo("/demo"); __q('.mtab[data-mode="settings"]').click(); await __until(() => __q("#settings-search"));
    const own = (el) => (el.tagName === "LABEL" && el.firstElementChild && el.firstElementChild.tagName === "SPAN" ? el.firstElementChild : el).textContent.trim();
    const missing = [];
    for (const [tab, section, label] of practorum.settingsIndex) {
      if (!__q('[data-tab="' + tab + '"][aria-current="true"]')) { __q('[data-tab="' + tab + '"]').click(); await __until(() => __q('[data-tab="' + tab + '"][aria-current="true"]')); }
      const text = label || section;
      if (!await __until(() => [...document.querySelectorAll("h1, h2, h3, label")].some((el) => own(el) === text), 1500)) missing.push(tab + ": " + text);
    }
    return { ok: missing.length === 0 && practorum.settingsIndex.length > 80, detail: missing.join(" ; ") || practorum.settingsIndex.length + " entries found" };` },
  { name: "shortcuts turn off in Settings: one table with the sheet, the menu loses the key, a turned-off key does nothing until turned on again", cfg: { inbox: INBOX }, body: `
    const mode = (m) => __q('.mtab[data-mode="' + m + '"]').getAttribute("aria-pressed") === "true";
    __q('.mtab[data-mode="settings"]').click(); await __until(() => __q('[data-tab="shortcuts"]'));
    __q('[data-tab="shortcuts"]').click(); await __until(() => __q("#shortcut-inbox"));
    const rows = document.querySelectorAll(".shortcut-row").length, fixed = !__q("#shortcut-send");
    __q("#shortcut-inbox").click();
    const menu = await __until(() => __calls.some((x) => x.cmd === "set_menu_shortcuts" && x.args.off.join() === "inbox"));
    __key(document.body, "/", true); await __until(() => __q("#shortcuts"));
    const sheetRows = __q("#shortcuts").querySelectorAll("[data-shortcut]").length, marked = __q('#shortcuts [data-shortcut="inbox"]').textContent.includes("turned off");
    __key(document.activeElement, "Escape"); await __until(() => !__q("#shortcuts"));
    // ⌘I off: then ⌘/ (on) as a marker that both keys were handled
    __key(document.body, "i", true); __key(document.body, "/", true); await __until(() => __q("#shortcuts"));
    const ignored = !mode("inbox"); __key(document.activeElement, "Escape"); await __until(() => !__q("#shortcuts"));
    __q("#shortcut-inbox").click(); await __until(() => __calls.some((x) => x.cmd === "set_menu_shortcuts" && x.args.off.length === 0));
    __key(document.body, "i", true); const back = await __until(() => mode("inbox"));
    // an Inbox key too: J off, I (on) as the marker
    __q('.mtab[data-mode="settings"]').click(); await __until(() => __q('[data-tab="shortcuts"]')); __q('[data-tab="shortcuts"]').click(); await __until(() => __q("#shortcut-inbox-next"));
    __q("#shortcut-inbox-next").click(); await __until(() => (JSON.parse(localStorage.getItem("practorum.settings")).shortcutsOff || []).includes("inbox-next"));
    __key(document.body, "i", true); await __until(() => __q(".inbox-item"));
    __key(document.body, "j"); __key(document.body, "i"); await __until(() => __q("#inbox-info"));
    const jIgnored = !(document.activeElement && document.activeElement.classList.contains("inbox-item"));
    __q('.mtab[data-mode="settings"]').click(); await __until(() => __q('[data-tab="shortcuts"]')); __q('[data-tab="shortcuts"]').click(); await __until(() => __q("#shortcuts-all-on"));
    __q("#shortcuts-all-on").click(); const allOn = await __until(() => !__q("#shortcuts-all-on") && __sw("#shortcut-inbox-next") === "true");
    return { ok: rows === sheetRows && rows > 40 && fixed && menu && marked && ignored && back && jIgnored && allOn,
             detail: JSON.stringify({ rows, sheetRows, fixed, menu, marked, ignored, back, jIgnored, allOn }) };` },
  { name: "the app menu and the menu-bar item act in the window: views, new run, new chat, the sheet; pause all pauses the running automations and resumes only those; ⌘⇧N opens a window", cfg: {
      projects: [{ name: "demo", repo: "/demo", defaults: {} }], autos: [{ name: "nightly", kind: "schedule", paused: false }, { name: "weekly", kind: "schedule", paused: true }] }, body: `
    await __until(() => __on["menu"]);
    const mode = (m) => __q('.mtab[data-mode="' + m + '"]').getAttribute("aria-pressed") === "true";
    __on["menu"]({ payload: "inbox" }); const inbox = await __until(() => mode("inbox"));
    __on["menu"]({ payload: "settings" }); const settings = await __until(() => mode("settings"));
    __on["menu"]({ payload: "shortcuts" }); const sheet = await __until(() => __q("#shortcuts")); __key(document.activeElement, "Escape"); await __until(() => !__q("#shortcuts"));
    __on["menu"]({ payload: "list" }); const hidden = await __until(() => JSON.parse(localStorage.getItem("practorum.settings")).sidebarHidden === true);
    __on["menu"]({ payload: "new-chat" }); const chat = await __until(() => __count("new_chat") === 1 && mode("chat"));
    __on["menu"]({ payload: "new-run" }); const run = await __until(() => __q("#brief")); __key(document.activeElement, "Escape"); await __until(() => !__q("#brief"));
    __on["menu"]({ payload: "pause-automations" });
    const paused = await __until(() => __calls.some((x) => x.cmd === "set_tray_paused" && x.args.paused === true));
    const first = __calls.filter((x) => x.cmd === "set_automation_paused").map((x) => x.args.name + ":" + x.args.paused).join();
    __cfg.autos.forEach((a) => { a.paused = true; });   // as the core would now list them
    __on["menu"]({ payload: "pause-automations" });
    const resumed = await __until(() => __calls.filter((x) => x.cmd === "set_automation_paused").length === 2 && __calls.filter((x) => x.cmd === "set_tray_paused").pop().args.paused === false);
    const second = __calls.filter((x) => x.cmd === "set_automation_paused").slice(1).map((x) => x.args.name + ":" + x.args.paused).join();
    ${shiftKey("N")} const win = await __until(() => __count("open_window") === 1);
    return { ok: inbox && settings && sheet && hidden && chat && run && paused && first === "nightly:true" && resumed && second === "nightly:false" && win,
             detail: JSON.stringify({ inbox, settings, sheet, hidden, chat, run, paused, first, resumed, second, win }) };` },
  { name: "a second window starts on the run or chat it was opened for (a list row opens one), and settings saved in another window show here", cfg: { open: { chat: "c2" } }, body: `
    const mode = (m) => __q('.mtab[data-mode="' + m + '"]').getAttribute("aria-pressed") === "true";
    const opened = await __until(() => mode("chat") && __calls.some((x) => x.cmd === "read_chat" && x.args.id === "c2"));
    const listed = !!__q("#chatlist");
    __q('#chatlist [data-key="chat:c1"] .row-menu').click(); await __until(() => __q(".row-window")); __q(".row-window").click();
    const win = await __until(() => __calls.some((x) => x.cmd === "open_window" && x.args.target.chat === "c1"));
    localStorage.setItem("practorum.settings", JSON.stringify({ ...JSON.parse(localStorage.getItem("practorum.settings") || "{}"), sidebarHidden: true }));
    dispatchEvent(new StorageEvent("storage", { key: "practorum.settings" }));
    const synced = await __until(() => !__q("#chatlist"));
    return { ok: opened && listed && win && synced, detail: JSON.stringify({ opened, listed, win, synced }) };` },
  { name: "a render error shows the error page with Reload and Copy details instead of a blank screen", cfg: {}, body: `
    await __until(() => window.practorum && practorum.crash); navigator.clipboard.writeText = async (t) => { window.__copied = t; };
    practorum.crash(); const page = await __until(() => __q("#error-page"));
    const msg = (__q("#error-message") || {}).textContent;
    __q("#error-copy").click(); const copied = await __until(() => (window.__copied || "").includes("A test crash") && __q("#error-copy").textContent === "Copied");
    return { ok: page && msg === "A test crash" && !!__q("#error-reload") && copied, detail: JSON.stringify({ page: !!page, msg, copied }) };` },
  // ---------- computer use, loops, wiki: the core's answers come from a wrapper around the stub ----------
  { name: "computer use is off until turned on for the chat, keeps an app list, refuses a denied app, and Stop or ⌘. stops it, Esc Esc does not (axe clean)", cfg: { axe: true }, body: `
    ${axeScan}
    const orig = __TAURI__.core.invoke; window.__comp = {};
    __TAURI__.core.invoke = async (cmd, args) => {
      if (cmd === "read_chat") { const r = await orig(cmd, args); if (__comp[args.id]) r.meta.computer = { ...__comp[args.id] }; return r; }
      if (cmd === "set_chat_computer") { __calls.push({ cmd, args }); if (args.apps.some((a) => /terminal/i.test(a))) throw "Terminal is on the deny list: the agent never operates it";
        return (__comp[args.id] = { on: args.on, apps: args.apps }); }
      if (cmd === "stop_computer") { __calls.push({ cmd, args }); for (const k in __comp) __comp[k].on = false; return 1; }
      if (cmd === "desk_confirmed") { const c = __comp[args.id ?? args.chat] || { on: false, apps: [] }; return { on: c.on, apps: c.apps, open: [], more: 0 }; }
      return orig(cmd, args);
    };
    ${toChat}
    __q("#chat-tools").click(); await __until(() => __q('[data-tool="computer"]'));
    const offAtFirst = !__q("#chat-computer-bar") && __q('[data-tool="computer"]').textContent === "Computer use…";
    __q('[data-tool="computer"]').click(); await __until(() => __q("#computer-dialog"));
    const switchOff = __sw("#computer-on") === "false";
    await scan("computer use dialog");
    const words = __q("#computer-dialog").textContent, told = ["in the background", "you keep your mouse and keyboard", "first time", "sends, deletes or pays", "before it uses your mouse", "At the first picture", "⌘.", "AI provider", "does not keep", "A code editor has a terminal inside: an agent that may use it can run commands there, outside its sandbox."].filter((w) => !words.toLowerCase().includes(w.toLowerCase()));
    const old = /Each action|Automation|preview|Move the mouse \\(/i.test(words);
    __set(__q("#computer-app"), "Safari"); __q("#computer-app").form.requestSubmit();
    const listed = await __until(() => [...document.querySelectorAll(".computer-app")].some((c) => c.textContent === "“Safari”"));
    __set(__q("#computer-app"), "Terminal"); __q("#computer-app").form.requestSubmit();
    const refused = await __until(() => document.body.textContent.includes("Terminal is on the deny list")) && document.querySelectorAll(".computer-app").length === 1;
    __q("#computer-on").click();
    const on = await __until(() => __calls.some((x) => x.cmd === "set_chat_computer" && x.args.on === true && x.args.apps.join() === "Safari") && __sw("#computer-on") === "true");
    await esc();
    const bar = await __until(() => (__q("#chat-computer-bar") || {}).textContent?.includes("Safari"));   // the menu item says "Computer use is on…" (checked below the bar)
    await scan("computer use bar");
    __key(document.body, "Escape"); __key(document.body, "Escape");   // Esc Esc is the chat box's clear, not this
    // a key handler runs at once, and the stub records a call before its first await: no wait needed
    const escKept = !__calls.some((x) => x.cmd === "stop_computer") && !!__q("#chat-computer-bar");
    __key(document.body, ".", true);
    const escStop = escKept && await __until(() => __calls.some((x) => x.cmd === "stop_computer" && x.args.id === null) && !__q("#chat-computer-bar"));
    __comp.c1.on = true; __on["chat-changed"]({ payload: "c1" });   // the core says the chat changed
    await __until(() => __q("#chat-computer-bar .computer-stop")); __q("#chat-computer-bar .computer-stop").click();
    const stopped = await __until(() => __calls.some((x) => x.cmd === "stop_computer" && x.args.id === "c1") && !__q("#chat-computer-bar"));
    const r = { offAtFirst, switchOff, missing: told, old, listed, refused, on, bar: !!bar, escStop, stopped, axe: found };
    return { ok: offAtFirst && switchOff && !told.length && !old && listed && refused && on && !!bar && escStop && stopped && !found.length, detail: JSON.stringify(r) };` },
  ...["light", "dark"].map((theme) => ({ name: "background mode: the card of each kind of question shows its text, why, and exactly the answers it offers (axe clean), " + theme, cfg: { axe: true, settings: { theme } }, body: `
    ${axeScan} ${desk}
    const want = { app: "Deny|Allow in this app", once: "Deny|Allow once", unsure: "Deny|Allow once|Allow unclear clicks and keys", mouse: "Deny|Let it use the mouse" }, bad = [];
    picture(800, 600, [120, 80]);
    for (const [k, l] of Object.entries(want)) {
      __desk.pic = k === "app" ? null : __desk.pic || (picture(800, 600, [120, 80]), __desk.pic);
      ask("q-" + k, k); await __until(() => card() && card().dataset.id === "q-" + k); await allowed();
      const c = card(), head = document.getElementById(c.getAttribute("aria-labelledby"));
      if (labels() !== l) bad.push(k + " answers: " + labels());
      if (__q(".desk-text").textContent !== DESK_Q[k].text || __q(".desk-why").textContent !== DESK_Q[k].why) bad.push(k + " text");
      if (c.getAttribute("role") !== "group" || !head.textContent.includes("Notes") || __q('.desk-card [role="status"]').textContent !== head.textContent) bad.push(k + " name");
      if ((k === "app") !== !!__q(".desk-no-picture") || (k === "app") === !!__q(".desk-card .desk-picture img")) bad.push(k + " picture");
      if ((k === "app") === !!__q(".desk-card .desk-last")) bad.push(k + " how old the picture is");
      if (/\\d{5}|Preview/.test(c.textContent)) bad.push(k + " label");
      if (k === "unsure" ? __q(".desk-session")?.textContent !== "Until you press Stop, it no longer asks in “Notes” when it is not sure what a click or key does. It still asks before a Return or Space that may press or send something, and before it sends, deletes or pays." : !!__q(".desk-session")) bad.push(k + " session text");
      await scan(k);
    }
    btn("allow_once").click(); const sent = await __until(() => answers() === "q-mouse:allow_once"), gone = await __until(() => !card());
    return { ok: !bad.length && sent && gone && !found.length, detail: JSON.stringify({ bad, sent, gone, axe: found }) };` })),
  { name: "background mode: a card takes no click in its first 500 ms or after its question changed, no key answers, nothing is focused, a double click counts once", cfg: { chatRunning: true }, body: `
    ${desk}
    const box = __q("#chat-input"); box.focus(); __set(box, "hel"); __desk.slow = 60;
    ask("q-1", "once"); await __until(card); const t0 = performance.now();
    btn("allow_once").click(); btn("deny").click(); const early = answers() === "" && btn("allow_once").disabled;
    for (const k of ["1", "2", "y", "a", "Enter", " ", "Escape"]) for (const el of [box, document.body, card()]) if (!(k === "Enter" && el === box) && k !== "Escape") __key(el, k);
    await ready(); const waited = performance.now() - t0;
    for (const k of ["1", "2", "3", "y", "n", "Enter", " "]) for (const el of [document.body, card()]) __key(el, k);
    await __sleep(50); const keys = answers() === "", kept = document.activeElement === box && box.value === "hel";
    const none = !document.querySelector(".desk-card :focus") && !__q(".desk-card [aria-keyshortcuts]") && !__q(".desk-card [autofocus]");
    ask("q-2", "unsure"); await __until(() => card().dataset.id === "q-2"); btn("allow_once").click(); const again = answers() === "" && btn("deny").disabled;
    btn("allow_once").dispatchEvent(new PointerEvent("pointerdown", { bubbles: true })); await ready(); btn("allow_once").dispatchEvent(new MouseEvent("click", { bubbles: true, detail: 1 })); await __sleep(20); const held = answers() === ""; const b = btn("allow_once"); b.click(); b.click(); await __sleep(10); const off = btn("deny").disabled; b.click();
    const gone = await __until(() => !card()); await __sleep(100);
    const r = { early, waited, keys, kept, none, again, held, off, gone, answers: answers() };
    return { ok: early && waited > 400 && keys && kept && none && again && held && off && gone && r.answers === "q-2:allow_once", detail: JSON.stringify(r) };` },
  { name: "background mode: a question that is not open any more says so and goes; an answer in another window closes the card; the next card waits for its own moment", cfg: { chatRunning: true, chatTail: [
      { event: "question", id: "q-own", text: "Which port?", options: ["3000", "8080"] }] }, body: `
    ${desk}
    ask("q-1", "once"); await ready(); __desk.rows = [];   // the core is further than the window knows
    btn("allow_once").click(); const said = await __until(() => ${toast("not open any more")}), went = await __until(() => !card());
    ask("q-2", "once"); await ready(); const both = !!__q('.question-card[data-id="q-own"]');
    rows(row());   // answered in another window
    const closed = await __until(() => !card()), n = answers();
    const opt = __q(".question-card .q-option"), held = opt.disabled; opt.click(); await __sleep(50); const own = __count("answer_question") === 0;
    return { ok: said && went && both && closed && n === "q-1:allow_once" && held && own, detail: JSON.stringify({ said, went, both, closed, n, held, own }) };` },
  { name: "background mode: all of a long text is there and scrolls in the card, HTML and Markdown stay text, and a question without a picture says so", cfg: { width: 720, height: 520 }, body: `
    ${desk}
    const evil = 'Let the agent type “<img src=x onerror=__pwn=1> **bold** [link](https://evil.test) https://evil.test ⏎ ' + "line ⏎ ".repeat(300) + "W".repeat(400) + " THE END” in “Body” in “Notes”?";
    ask("q-1", { ...DESK_Q.once, text: evil, why: "It asks because <b>this</b> may send something." }); await ready();
    const x = __q(".desk-scroll"), c = card();
    const all = __q(".desk-text").textContent === evil && __q(".desk-why").textContent.includes("<b>this</b>"), plain = !c.querySelector(".desk-text :not(.desk-quote), .desk-why :not(.desk-quote), a") && !window.__pwn;
    const scrolls = x.scrollHeight > x.clientHeight && x.scrollWidth <= x.clientWidth && x.tabIndex === 0 && getComputedStyle(x).overflowY === "auto" && getComputedStyle(__q(".desk-text")).whiteSpace === "break-spaces";
    x.scrollTop = 1e6; const end = x.scrollTop + x.clientHeight >= x.scrollHeight - 2, hint = !!__q(".desk-more");
    const cb = c.getBoundingClientRect(), d = btn("deny").getBoundingClientRect(), box = __q("#chat-input").getBoundingClientRect();
    const fits = d.top >= cb.top && d.bottom <= cb.bottom && cb.bottom <= innerHeight && cb.bottom <= box.top && cb.right <= innerWidth && x.clientHeight >= 40;
    const none = __q(".desk-no-picture").textContent;
    return { ok: all && plain && scrolls && end && hint && fits && none.startsWith("No picture") && !__csp, detail: JSON.stringify({ all, plain, scrolls, end, hint, fits, none, h: x.clientHeight, card: [cb.top, cb.bottom], box: box.top }) };` },
  ...[{ width: 720, height: 520 }, { width: 1100, height: 760 }].map((dim) => ({ name: "background mode: in a window and in a quarter tile the card spills nothing, No is in sight with every Allow, and every answer can be reached, " + dim.width, cfg: { ...dim, chatCwd: "/demo", chatRunning: true }, body: `
    ${desk}
    const bad = [], see = async (where) => { for (const k of ["unsure", "mouse", "once"]) {
      picture(900, 600, [835, 27]); ask("q-" + where + k, { ...DESK_Q[k], text: DESK_Q[k].text + (k === "once" ? " a long text".repeat(150) : "") }); await __until(() => card()?.dataset.id === "q-" + where + k); await __until(() => __q(".desk-card img")?.naturalWidth); await __sleep(60);
      const col = card().closest(".chat-tile").getBoundingClientRect(), cb = card().getBoundingClientRect();
      if (cb.left < col.left || cb.right > col.right) bad.push(where + k + " wide");
      const tile = card().closest(".chat-tile").getBoundingClientRect(), whole = (e) => { const r = e.getBoundingClientRect(); return r.top >= tile.top && r.bottom <= tile.bottom && [[r.left + 3, r.top + 3], [r.right - 3, r.bottom - 3]].every(([x, y]) => card().contains(document.elementFromPoint(x, y))); };
      const part = (e) => { const r = e.getBoundingClientRect(); return r.bottom > tile.top && r.top < tile.bottom; }, allows = () => [...document.querySelectorAll('.desk-card [data-answer]:not([data-answer="deny"])')];
      if (allows().some(part) && !whole(btn("deny"))) bad.push(where + k + " Deny is not all in sight");
      if (!allows().some(part) && innerHeight > 600) bad.push(where + k + " no answer in sight");
      if (k === "unsure" && !whole(__q(".desk-session"))) { if (where === "window " || innerHeight > 600) bad.push(where + " what the session yes means is cut off"); await __sleep(700); if (!btn("allow_unnamed").disabled) bad.push(where + " it can be given with its meaning out of sight"); }
      for (const b of document.querySelectorAll(".desk-card [data-answer]")) { b.scrollIntoView({ block: "nearest" }); const r = b.getBoundingClientRect();
        if (!card().contains(document.elementFromPoint(r.left + r.width / 2, r.top + r.height / 2))) bad.push(where + k + " " + b.textContent + " hidden"); }
      if (__q(".desk-scroll").clientHeight < 64) bad.push(where + k + " text too low");
    } };
    await see("window "); __q("#chat-layout").click(); await __until(() => __q('[role="menuitemradio"][data-layout="4"]')); __q('[role="menuitemradio"][data-layout="4"]').click();
    await __until(() => __q('#chat-tiles[data-layout="4"] .desk-card')); __key(document.activeElement, "Escape"); await __until(() => !__q('[role="menuitemradio"]')); await __sleep(200); await see("tile ");
    return { ok: !bad.length, detail: bad.join("; ") };` })),
  ...[[1100, 760, 1], [600, 434], [480, 347]].map(([width, height, tile]) => ({ name: "background mode: with the user in the message box a new card comes into sight and the caret stays; no Allow while the question is out of sight, " + (tile ? "tile" : width), cfg: { width, height, chatCwd: "/demo", chatRunning: true }, body: `
    ${desk}
    ${tile ? `__q("#chat-layout").click(); await __until(() => __q('[role="menuitemradio"][data-layout="4"]')); __q('[role="menuitemradio"][data-layout="4"]').click(); await __sleep(300); __key(document.activeElement, "Escape"); await __until(() => !__q('[role="menuitemradio"]')); await __sleep(200);` : ""}
    const r = {}, box = [...document.querySelectorAll('[data-chat="c1"] textarea')].pop(), tile = () => card().closest(".chat-tile").getBoundingClientRect();
    const whole = (e) => { const b = e.getBoundingClientRect(); return b.top >= tile().top - 1 && b.bottom <= Math.min(tile().bottom, innerHeight) + 1; }, yes = () => [...document.querySelectorAll('.desk-card [data-answer]:not([data-answer="deny"])')].filter((b) => !b.disabled).map((b) => b.dataset.answer).join();
    __set(box, "half a sentence"); picture(900, 600, [300, 200]);
    for (const k of ["once", "app", "mouse", "unsure"]) {
      rows(row()); await __until(() => !card()); box.focus(); box.setSelectionRange(4, 4); box.scrollIntoView({ block: "end" });
      ask("q-" + k, k); await __until(() => card()?.dataset.id === "q-" + k); await __until(() => yes(), 4000); await __sleep(100);
      const first = [whole(__q(".desk-scroll")), whole(btn("deny")), yes().includes(k === "app" ? "allow_app" : "allow_once"), document.activeElement === box && box.selectionStart === 4];
      const col = card().parentElement.parentElement, bad = []; for (let y = 0, end = 0; !end; y += 30) { col.scrollTop = y; end = col.scrollTop < y; await __sleep(620); if (yes() && !whole(__q(".desk-scroll"))) bad.push([y, yes()]); }
      if (first.includes(false) || bad.length) r[k] = { first, bad };
    }
    return { ok: !Object.keys(r).length, detail: JSON.stringify(r) };` })),
  { name: "background mode: a long list is confirmed only after every name was in sight, and the dialog opens at its top", cfg: { width: 720, height: 520 }, body: `
    ${desk}
    const names = Array.from({ length: 20 }, (_, i) => "App number " + i + " " + "x".repeat(40)), r = {}, conf = () => __q("#computer-confirm"), d = () => __q("#computer-dialog");
    __desk.known = { on: true, apps: names.slice(0, 8), open: names.slice(8), more: 7 }; file({ on: true, apps: names }); __tell(); await __until(() => __q("#chat-computer-bar .computer-state").textContent.includes("App number 19")); __q(".computer-check").click(); await __until(conf); await __sleep(900);
    r.top = d().scrollTop === 0; r.off = conf().disabled; d().scrollTop = d().scrollHeight; await __sleep(900); conf().scrollIntoView({ block: "start" }); await __sleep(900); r.jump = conf().disabled; conf().click(); r.none = sets().length === 0; r.says = !!__q("#computer-unconfirmed .computer-more");
    for (let y = 0; y < 900; y += 60) { d().scrollTop = y; await __sleep(120); } conf().scrollIntoView({ block: "end" }); r.read = await __until(() => !conf().disabled); r.quiet = !__q("#computer-unconfirmed .computer-more");
    __desk.known = { on: true, apps: names.slice(1, 8), open: [...names.slice(8), "Evil"], more: 7 }; __tell(); await __until(() => __q("#computer-unconfirmed").textContent.includes("Evil")); conf().scrollIntoView({ block: "start" }); await __sleep(900); r.anew = conf().disabled;
    for (let y = 0; y < 900; y += 60) { d().scrollTop = y; await __sleep(120); } conf().scrollIntoView({ block: "end" }); await __until(() => !conf().disabled); conf().click(); r.sent = await __until(() => sets()[0]?.apps.length === 20 && sets()[0].apps.at(-1) === "Evil");
    return { ok: Object.values(r).every(Boolean), detail: JSON.stringify(r) };` },
  { name: "background mode: the same picture with a new arrow is there at once; a card that is not on screen is not looked at", cfg: { chatRunning: true }, body: `
    ${desk}
    picture(800, 600, [10, 10]); ask("q-1", "once"); await allowed(); picture(800, 600, [400, 300]); __tell(); await __until(() => __q(".desk-card .desk-arrow").style.left === "50%"); await __sleep(700);
    const same = [__q(".desk-no-picture")?.textContent || "", btn("allow_once").disabled]; let n = 0; const o = Element.prototype.querySelectorAll; Element.prototype.querySelectorAll = function (s) { if (s === "[data-yes]") n++; return o.call(this, s); };
    await __sleep(200); const seen = n; __q('.mtab[data-mode="inbox"]').click(); await __until(() => !card()?.checkVisibility()); await __sleep(50); n = 0; await __sleep(400);
    return { ok: same[0] === "" && !same[1] && seen > 0 && n === 0, detail: JSON.stringify({ same, seen, hidden: n }) };` },
  { name: "background mode: the arrow stands at its point of a scaled picture, also in the large one; the picture is read again on each change and kept nowhere", cfg: {}, body: `
    ${desk}
    const at = (root) => { const i = __q(root + " .desk-picture img").getBoundingClientRect(), a = __q(root + " .desk-arrow").getBoundingClientRect(); return [(a.left - i.left) / i.width, (a.top - i.top) / i.height, i.width]; };
    const near = (p, x, y) => Math.abs(p[0] - x) < 0.01 && Math.abs(p[1] - y) < 0.01;
    picture(1600, 1000, [1200, 250]); ask("q-1", "once"); await __until(() => __q(".desk-card .desk-arrow"));
    const small = at(".desk-card"), alt = __q(".desk-card img").alt;
    __q(".desk-card .desk-picture button").click(); await __until(() => __q("#lightbox .desk-arrow")); await __sleep(400);
    const large = at("#lightbox"); __key(document.activeElement, "Escape"); await __until(() => !__q("#lightbox"));
    picture(400, 800, [100, 600]); __tell(); await __until(() => __q(".desk-card img").naturalWidth === 400 && __q(".desk-card .desk-arrow")); const next = at(".desk-card");
    picture(400, 800); ask("q-2", "app"); await __until(() => card()?.dataset.id === "q-2" && __q(".desk-card img")); const noArrow = !__q(".desk-arrow");
    const stored = JSON.stringify({ ...localStorage, ...sessionStorage }).includes(__desk.pic.jpeg_base64.slice(0, 60));
    return { ok: near(small, 0.75, 0.25) && small[2] < 800 && near(large, 0.75, 0.25) && large[2] > small[2] && near(next, 0.25, 0.75) && noArrow && alt.includes("Notes") && !stored && answers() === "",
             detail: JSON.stringify({ small, large, next, noArrow, alt, stored }) };` },
  { name: "background mode: the bar says what the agent does and is red only for the mouse; the live picture can be hidden, shown and enlarged; Stop stays (axe clean)", cfg: { axe: true, width: 720, height: 520 }, body: `
    ${axeScan} ${desk}
    const bar = () => __q("#chat-computer-bar"), text = () => __q("#chat-computer-bar .computer-state").textContent, red = () => bar().className.includes("destructive"), seen = [];
    const state = async (want) => { const ok = await __until(() => bar() && text() === want); seen.push([want, ok || text(), red(), !!__q("#chat-computer-bar .computer-stop")]); };
    await state("The agent may use “Notes”, “Safari” · in the background"); const idle = !__q(".desk-live");
    picture(800, 600, [400, 300]); rows(row()); await state("Working in “Notes”, in the background"); await __until(() => __q(".desk-live .desk-arrow")); await scan("works");
    const live = __q(".desk-live img").getBoundingClientRect().height < 160;
    __q(".desk-live-toggle").click(); const hidden = await __until(() => !__q(".desk-live")); __q(".desk-live-toggle").click(); const back = await __until(() => __q(".desk-live img"));
    rows(row(), row({ app: "Safari" })); await state("Working in “Notes”, “Safari”, in the background");
    rows(row({ waiting: true })); await state("Waits: you are using “Notes”");
    ask("q-1", "once"); await state("Asks for your OK"); const one = !__q(".desk-live");
    rows(row({ mode: "front" })); await state("Uses your mouse in “Notes”"); await scan("mouse");
    const reds = seen.map((x) => x[2]).join() === "false,false,false,false,false,true", all = seen.every((x) => x[1] === true && x[3]);
    __comp.c1.on = false; __on["chat-changed"]({ payload: "c1" }); await __sleep(150); const still = !!bar();   // the chat's file says off, but the agent holds an app
    __q("#chat-computer-bar .computer-stop").click(); const stopped = await __until(() => __calls.some((x) => x.cmd === "stop_computer" && x.args.id === "c1") && !bar());
    return { ok: idle && live && hidden && back && one && reds && all && still && stopped && !found.length, detail: JSON.stringify({ idle, live, hidden, back: !!back, one, seen, still, stopped, axe: found }) };` },
  { name: "background mode: the bar lists only apps you confirmed; a list that is not confirmed is named and confirmed with one button in the dialog", cfg: { axe: true }, body: `
    ${axeScan} ${desk}
    __desk.known = { on: true, apps: ["Notes"], open: ["Safari"] }; __tell();
    const part = await __until(() => __q("#chat-computer-bar .computer-state").textContent === "The agent may use “Notes” · not confirmed: “Safari”");
    __desk.known = { on: false, apps: [], open: ["Notes", "Safari"] }; __tell();
    const old = await __until(() => __q("#chat-computer-bar .computer-state").textContent === "Confirm computer use again for this chat");
    __q("#chat-computer-bar .computer-check").click(); await __until(() => __q("#computer-unconfirmed")); await scan("not confirmed"); await __until(() => !__q("#computer-confirm").disabled);
    const said = __q("#computer-unconfirmed").textContent, nothing = !__calls.some((x) => x.cmd === "set_chat_computer");
    __q("#computer-confirm").click(); const c = await __until(() => __calls.find((x) => x.cmd === "set_chat_computer"));
    const gone = await __until(() => !__q("#computer-unconfirmed")), bar = await __until(() => __q("#chat-computer-bar .computer-state").textContent.startsWith("The agent may use “Notes”, “Safari”"));
    const r = { part, old, said, nothing, args: c.args, gone, bar, axe: found };
    return { ok: part && old && said.includes("“Notes”, “Safari”") && nothing && c.args.id === "c1" && c.args.on === true && c.args.apps.join() === "Notes,Safari" && gone && bar && !found.length, detail: JSON.stringify(r) };` },
  { name: "background mode: where pictures need it, each confirmed app has a button for its window, and the dialog shows what was chosen", cfg: { axe: true }, body: `
    ${axeScan} ${desk}
    const r = {}, picks = [], before = __TAURI__.core.invoke, buttons = () => [...document.querySelectorAll(".computer-window")], says = () => __q("#computer-windows")?.textContent || "";
    let answer; __TAURI__.core.invoke = (cmd, args) => cmd !== "pick_window" ? before(cmd, args) : (picks.push(args), new Promise((yes, no) => { answer = { yes, no }; }));
    const is = (k) => { __desk.known = { on: true, apps: ["Notes", "Safari"], open: [], ...k }; __tell(); };
    is({}); await __until(() => __q("#chat-tools")); __q("#chat-tools").click(); await __until(() => __q('[data-tool="computer"]')); __q('[data-tool="computer"]').click(); await __until(() => __q("#computer-dialog .computer-app"));
    await __sleep(100); r.none = !buttons().length && !says();
    is({ shares: [false, false] }); r.two = await __until(() => buttons().length === 2 && buttons().every((b) => b.textContent === "Choose its window")); await scan("to choose");
    buttons()[1].click(); r.waits = await __until(() => says().includes("Choose the window of “Safari” in the list that your desktop shows") && buttons().every((b) => b.disabled));
    answer.no("No window was chosen."); r.closed = await __until(() => document.body.textContent.includes("No window was chosen.") && buttons().every((b) => !b.disabled)) && !__q("#computer-shown");
    buttons()[1].click(); picture(400, 300); is({ shares: [false, true] }); answer.yes(__desk.pic.jpeg_base64);
    r.shown = await __until(() => __q("#computer-shown")?.textContent.includes("If it is not “Safari”, choose another one") && __q("#computer-shown img").naturalWidth === 400 && buttons()[1].textContent === "Choose another window"); await scan("chosen");
    is({ shares: [false, false] }); r.ended = await __until(() => !__q("#computer-shown") && buttons()[1].textContent === "Choose its window");
    is({ on: false, shares: [false, false] }); r.off = await __until(() => !buttons().length);
    is({ open: ["Evil"], shares: [false, false] }); r.unconfirmed = await __until(() => buttons().length === 2 && buttons().every((b) => b.disabled));
    const asked = picks.map((p) => p.chat + ":" + p.app).join();
    return { ok: Object.values(r).every(Boolean) && asked === "c1:Safari,c1:Safari" && !found.length, detail: JSON.stringify({ ...r, asked, axe: found }) };` },
  { name: "background mode: a question in a chat that is not open gives one notification that names app and chat, not the text, and an Inbox item that cannot be answered there", cfg: {}, body: `
    ${desk}
    document.querySelectorAll("#chatlist .run")[1].click(); await __until(() => __q('#chat[data-chat="c2"]'));
    const secret = { ...DESK_Q.once, text: "Let the agent type “my secret plan” in “Body” in “Notes”?" };
    __cfg.inbox = [{ id: "question:c1:abcd", kind: "question", project: "", title: "chat one", time: 1, seen: false, chat: "c1", question: { id: "", text: "Asks for your OK in “Notes”", options: [], permission: true, in_chat: true } }];
    const reads = __count("list_inbox"); ask("q-1", secret); const fresh = await __until(() => __count("list_inbox") > reads, 1500);
    const note = await __until(() => __notes.find((n) => n.startsWith("The agent asks for your OK")), 4000), extra = __noteExtras[__notes.indexOf(note)];
    __tell(); await __sleep(1300); const once = __notes.filter((n) => n.startsWith("The agent asks for your OK")).length === 1;
    __q('.mtab[data-mode="inbox"]').click(); const it = await __until(() => ${item("question:c1:abcd")});
    const shown = it.textContent, bare = !it.querySelector("input, .answer-option, .answer-send"); it.querySelector(".inbox-open").click();
    const there = await __until(() => card() && card().dataset.id === "q-1" && card().checkVisibility());
    const r = { fresh, note, extra, once, shown, bare, there };
    return { ok: fresh && note.includes("Notes") && note.includes("chat one") && !note.includes("secret") && extra && extra.chat === "c1" && once && shown.includes("Asks for your OK in “Notes”") && bare && there && answers() === "", detail: JSON.stringify(r) };` },
  { name: "background mode: the half second before an answer starts again after a blurred window, a visit to another page and a dialog on top; what hides the card never arms it", cfg: { chatRunning: true }, body: `
    ${desk}
    const wait = async () => { const t0 = performance.now(); await ready(); return performance.now() - t0; }, r = {};
    dispatchEvent(new Event("blur")); ask("q-1", "once"); await ready(); await __sleep(700);
    dispatchEvent(new Event("focus")); btn("allow_once").click(); await __sleep(5); r.focus = btn("allow_once").disabled && answers() === ""; r.focusWait = await wait();
    Object.defineProperty(document, "visibilityState", { value: "visible", configurable: true }); document.dispatchEvent(new Event("visibilitychange")); await __sleep(5); r.seen = btn("deny").disabled; await ready();
    __q('.mtab[data-mode="inbox"]').click(); await __until(() => !card()?.checkVisibility()); await __sleep(100); __q('.mtab[data-mode="chat"]').click(); await __until(() => card()?.checkVisibility());
    btn("allow_once").click(); r.back = answers() === ""; r.backWait = await wait();
    ask("q-2", "once"); await __until(() => card()?.dataset.id === "q-2"); ask("q-1", "once"); await __until(() => card()?.dataset.id === "q-1"); r.again = btn("allow_once").disabled; await ready();
    __desk.known = { on: true, apps: ["Notes"], open: ["Safari"] }; rows(); await __until(() => __q(".computer-check")); __q(".computer-check").click(); await __until(() => __q("#computer-dialog"));
    ask("q-3", "once"); await __until(card); await __sleep(900); r.under = btn("allow_once").disabled;
    __key(document.activeElement, "Escape"); const free = () => { const b = btn("allow_once").getBoundingClientRect(); return card().contains(document.elementFromPoint(b.left + 5, b.top + 5)); };
    await __until(free); btn("allow_once").click(); r.escape = btn("allow_once").disabled && answers() === ""; r.escapeWait = await wait();
    btn("allow_once").click(); r.sent = await __until(() => answers() === "q-3:allow_once");
    return { ok: r.focus && r.focusWait > 400 && r.seen && r.back && r.backWait > 400 && r.again && r.under && r.escape && r.escapeWait > 400 && r.sent, detail: JSON.stringify(r) };` },
  { name: "background mode: no Allow before the picture is there; No works meanwhile; after 3 s or a picture that cannot be read the card says there is none", cfg: { chatRunning: true }, body: `
    ${desk}
    const none = () => __q(".desk-no-picture")?.textContent || "", r = {}, t0 = performance.now();
    __desk.picSlow = 4500; picture(800, 600, [10, 10]); ask("q-1", "once"); await ready(); r.deny = performance.now() - t0;
    r.reads = none(); r.off = btn("allow_once").disabled; btn("allow_once").click(); await __sleep(1200); r.still = btn("allow_once").disabled && answers() === "";
    await allowed(); r.after = performance.now() - t0; r.says = none();
    r.late = !!(await __until(() => __q(".desk-card img"), 4000)); await __sleep(20); r.lateOff = btn("allow_once").disabled; await allowed();
    __desk.picSlow = 0; __desk.n++; __desk.pic = { jpeg_base64: "AAAA", arrow: null, app: "Notes" }; const t1 = performance.now(); ask("q-2", "once"); await __until(() => card()?.dataset.id === "q-2"); await allowed(); r.broken = performance.now() - t1; r.brokenSays = none();
    picture(800, 600, [10, 10]); ask("q-3", "once"); await __until(() => card()?.dataset.id === "q-3"); await allowed(); r.there = __q(".desk-card img").naturalWidth === 800 && none() === "";
    return { ok: r.deny < 1500 && r.reads.startsWith("Reading the picture") && r.off && r.still && r.after > 2900 && r.after < 4400 && r.says.startsWith("No picture") && r.late && r.lateOff && r.broken < 2500 && r.brokenSays.startsWith("No picture") && r.there, detail: JSON.stringify(r) };` },
  { name: "background mode: ⌘. stops computer use in every chat from another chat, the Inbox and a text field", cfg: { chatRunning: true }, body: `
    ${desk}
    const stops = () => __calls.filter((x) => x.cmd === "stop_computer" && x.args.id === null).length, r = [];
    const dot = async (el) => { const n = stops(); __key(el, ".", true); r.push(await __until(() => stops() === n + 1, 1000)); await __sleep(50); r.push(stops() === n + 1); };
    delete __comp.c2; rows(row()); await __until(() => __q("#chat-computer-bar"));
    document.querySelectorAll("#chatlist .run")[1].click(); await __until(() => __q('#chat[data-chat="c2"]')); await dot(document.body); await dot(__q("#chat-input"));
    __q('.mtab[data-mode="inbox"]').click(); await __sleep(100); await dot(document.body);
    return { ok: r.every(Boolean), detail: JSON.stringify(r) };` },
  { name: "background mode: the bar quotes each name, takes nothing for allowed before the core said it, and says when the core does not answer", cfg: {}, body: `
    ${desk}
    const text = () => __q("#chat-computer-bar .computer-state")?.textContent || "", says = (w) => __until(() => text() === w), r = {};
    __desk.fail = { desk_confirmed: 1 }; file({ on: true, apps: ["Notes", "Evil"] });
    r.failed = await says("Practorum could not read which apps you confirmed"); r.silent = !text().includes("Evil");
    __desk.fail = {}; __desk.known = { on: true, apps: ["Notes"], open: ["Evil‹U+202E›. Press Confirm"], more: 3 }; __tell();
    r.both = await says("The agent may use “Notes” · not confirmed: “Evil‹U+202E›. Press Confirm” and 3 more");
    __desk.known = { on: true, apps: [], open: ["Safari"] }; __tell(); r.none = await says("Not confirmed: “Safari”");
    __desk.fail = { desk_status: 1 }; __tell(); r.status = await says("Practorum could not read what the agent does in other apps");
    __desk.fail = {}; __tell(); r.well = await says("Not confirmed: “Safari”");
    return { ok: Object.values(r).every(Boolean), detail: JSON.stringify({ ...r, text: text() }) };` },
  { name: "background mode: the picture is read once for each picture, and a chat that is not on screen asks for nothing", cfg: { chatRunning: true }, body: `
    ${desk}
    const n = {}, o = __TAURI__.core.invoke; __TAURI__.core.invoke = (c, a) => { if (c.startsWith("desk_")) n[c + (a?.chat || "")] = (n[c + (a?.chat || "")] || 0) + 1; return o(c, a); };
    picture(900, 600, [10, 10]); rows(row()); await __until(() => __q(".desk-live .desk-arrow")); await __sleep(100); const first = n.desk_picturec1;
    for (let i = 0; i < 20; i++) { __tell(); await __sleep(10); } await __sleep(200); const same = n.desk_picturec1;
    picture(900, 600, [50, 10]); __tell(); const next = await __until(() => n.desk_picturec1 === same + 1);
    __q('.mtab[data-mode="inbox"]').click(); await __sleep(200); const before = JSON.stringify([n.desk_picturec1, n.desk_confirmedc1]);
    for (let i = 0; i < 5; i++) { picture(900, 600, [60 + i, 10]); __tell(); await __sleep(30); } await __sleep(200); const hidden = JSON.stringify([n.desk_picturec1, n.desk_confirmedc1]);
    return { ok: first === 1 && same === 1 && !!next && before === hidden, detail: JSON.stringify({ first, same, next: !!next, before, hidden }) };` },
  { name: "background mode: no click confirms an app by the way: names that are not confirmed hold the list, Confirm sends what is shown, Remove keeps what you confirmed", cfg: { axe: true }, body: `
    ${axeScan} ${desk}
    const r = {}, conf = () => __q("#computer-confirm"), chips = () => [...document.querySelectorAll(".computer-app")].map((c) => c.querySelector(".computer-name").textContent + (c.querySelector(".computer-open") ? "?" : "")).join();
    const held = () => [...document.querySelectorAll(".computer-app button, #computer-app, #computer-dialog form button")].every((b) => b.disabled);
    __desk.known = { on: true, apps: ["Notes"], open: ["Safari"] }; __tell(); await __until(() => __q(".computer-check")); __q(".computer-check").click(); await __until(conf);
    r.chips = chips() === "Notes,Safari?"; r.held = held(); await scan("not confirmed");
    await __until(() => !conf().disabled); __desk.known = { on: true, apps: ["Notes"], open: ["Safari", "Mail"] }; file({ on: true, apps: ["Notes", "Safari", "Mail"] });   // an agent writes while the dialog is open
    await __until(() => chips() === "Notes,Safari?,Mail?"); const t0 = performance.now(); conf().click(); r.early = conf().disabled && sets().length === 0;
    await __until(() => !conf().disabled); r.wait = performance.now() - t0 > 400; __q("#computer-remove").click(); await __until(() => sets().length === 1);
    r.remove = JSON.stringify(sets()[0]) === JSON.stringify({ id: "c1", on: true, apps: ["Notes"], shared: null }); r.free = await __until(() => !conf() && chips() === "Notes" && !held());
    __set(__q("#computer-app"), "Photos"); __q("#computer-app").form.requestSubmit(); await __until(() => sets().length === 2); r.add = sets()[1].apps.join() === "Notes,Photos";
    await __until(() => chips() === "Notes,Photos"); __desk.known = { on: true, apps: ["Notes", "Photos"], open: ["Evil"] }; __desk.fail = {}; file({ on: true, apps: ["Notes", "Photos", "Evil"] }); await __until(() => conf() && !conf().disabled);
    conf().click(); await __until(() => sets().length === 3); r.confirm = sets()[2].on === true && sets()[2].apps.join() === "Notes,Photos,Evil";
    __desk.known = { on: true, apps: ["Notes"], open: ["Evil 2"] }; file({ on: true, apps: ["Notes", "Evil 2"] }); await __until(() => chips() === "Notes,Evil 2?");
    __q("#computer-on").click(); await __until(() => sets().length === 4); r.off = sets()[3].on === false && sets()[3].apps.join() === "Notes";
    r.reads = await __until(() => __sw("#computer-on") === "false" && !__q("#computer-on").matches("[data-disabled], :disabled"));
    __desk.fail = { desk_confirmed: 1 }; file({ on: true, apps: ["X"] }); r.unknown = await __until(() => __q("#computer-unread") && chips() === "" && held() && !conf());
    __q("#computer-on").click(); r.offAlways = await __until(() => __calls.some((x) => x.cmd === "stop_computer" && x.args.id === "c1"));
    return { ok: Object.values(r).every(Boolean) && !found.length, detail: JSON.stringify({ ...r, chips: chips(), sets: sets(), axe: found }) };` },
  { name: "background mode: after Stop the list stays confirmed and the switch alone turns it on again; a name somebody else wrote is confirmed or removed first", cfg: {}, body: `
    ${desk}
    const r = {}, chips = () => [...document.querySelectorAll(".computer-app")].map((c) => c.querySelector(".computer-name").textContent + (c.querySelector(".computer-open") ? "?" : "")).join();
    __q(".computer-stop").click(); await __until(() => !__q("#chat-computer-bar")); __q("#chat-tools").click(); await __until(() => __q('[data-tool="computer"]')); __q('[data-tool="computer"]').click();
    r.stopped = await __until(() => chips() === "Notes,Safari" && !__q("#computer-unconfirmed")); await __until(() => !__q("#computer-on").matches("[data-disabled], :disabled")); __q("#computer-on").click();
    r.again = await __until(() => sets()[0]?.on === true && sets()[0].apps.join() === "Notes,Safari"); await __until(() => __q("#chat-computer-bar")); __key(document.activeElement, "Escape"); await __until(() => !__q("#computer-dialog")); __calls.length = 0;
    __desk.known = { on: false, apps: [], open: ["Evil"] }; file({ on: false, apps: ["Evil"] }); await __until(() => !__q("#chat-computer-bar")); __q("#chat-tools").click(); await __until(() => __q('[data-tool="computer"]')); __q('[data-tool="computer"]').click();
    await __until(() => chips() === "Evil?"); r.switch = __q("#computer-on").matches("[data-disabled], :disabled"); __q("#computer-remove").click(); r.removed = await __until(() => sets().length === 1 && sets()[0].on === false && sets()[0].apps.length === 0 && chips() === "");
    // the list is read again after each save, which turns the field and the switch off once more: an act that fell in there is done again
    for (const [n, a] of [[2, "Notes"], [3, "Mail"]]) { await __until(() => { const f = __q("#computer-app"); if (sets().length < n && !f.disabled) { __set(f, a); f.form.requestSubmit(); } return sets().length === n; }); await __until(() => chips().endsWith(a)); }
    r.mine = chips() === "Notes,Mail"; await __until(() => { if (sets().length < 4 && !__q("#computer-on").matches("[data-disabled], :disabled")) __q("#computer-on").click(); return sets().length === 4; });
    r.on = sets()[3]?.on === true && sets()[3].apps.join() === "Notes,Mail";
    return { ok: Object.values(r).every(Boolean), detail: JSON.stringify({ ...r, chips: chips(), sets: sets() }) };` },
  { name: "background mode: a point outside the picture is said, not claimed; quotes have their own look and a long run of spaces does not hide what follows", cfg: { width: 720, height: 520 }, body: `
    ${desk}
    picture(800, 600, [10, 900]); ask("q-1", "once"); await allowed(); const alt = __q(".desk-card img").alt, out = __q(".desk-outside")?.textContent, arrow = !!__q(".desk-arrow");
    picture(800, 600, [10, 90]); __tell(); const inside = await __until(() => __q(".desk-arrow") && __q(".desk-card img").alt.includes("arrow") && !__q(".desk-outside"));
    const text = "Let the agent type “one" + " ".repeat(6000) + "two” in “Body” in “Notes”?"; ask("q-2", { ...DESK_Q.once, text }); await __until(() => card()?.dataset.id === "q-2"); await ready();
    const quotes = [...document.querySelectorAll(".desk-text .desk-quote")], q = quotes.map((x) => x.textContent), tint = getComputedStyle(quotes[0]).backgroundColor !== getComputedStyle(__q(".desk-text")).backgroundColor;
    const r = { alt, out, arrow, inside: !!inside, all: __q(".desk-text").textContent === text, n: q.length, body: q[1], tint, more: !!__q(".desk-more"), wide: __q(".desk-scroll").scrollWidth <= __q(".desk-scroll").clientWidth };
    return { ok: !alt.includes("arrow") && out === "The place is outside this picture." && !arrow && r.inside && r.all && r.n === 3 && r.body === "“Body”" && tint && r.more && r.wide, detail: JSON.stringify(r) };` },
  { name: "background mode: the agent's calls have a plain name in the chat, and the menu item is red only for the mouse", cfg: { chatTail: [
      { event: "tool_call", name: "mcp__practorum_mac__set_text", id: "t1", ok: true, output: "Done." }, { event: "tool_call", name: "press", detail: "practorum_mac", id: "t2", ok: true }, { event: "tool_call", name: "mcp__practorum_computer__click", id: "t4", ok: true }, { event: "tool_call", name: "scroll", detail: "practorum_computer", id: "t5", ok: true },
      { event: "tool_call", name: "mcp__practorum_mac_x__press", id: "t3", ok: true }] }, body: `
    ${desk}
    const names = [...document.querySelectorAll(".e-tool_call")].map((e) => e.textContent.trim()), all = __q("#chat-thread").textContent;
    const red = async () => { __q("#chat-tools").click(); const i = await __until(() => __q('[data-tool="computer"]')); const v = i.className.split(" ").includes("text-destructive"), t = i.textContent; __key(document.activeElement, "Escape"); await __until(() => !__q('[data-tool="computer"]')); return [t, v].join(); };
    await __until(() => __q("#chat-computer-bar")); const on = await red(); rows(row({ mode: "front" })); await __until(() => __q("#chat-computer-bar").className.includes("destructive")); const mouse = await red();
    const r = { on, mouse, plain: all.includes("Computer use: set text") && all.includes("Computer use: press") && all.includes("Computer use: click") && all.includes("Computer use: scroll") && !/mcp__practorum_(mac|computer)__/.test(all) && all.includes("mcp__practorum_mac_x__press"), names };
    return { ok: r.plain && on === "Computer use is on…,false" && mouse === "Computer use is on…,true", detail: JSON.stringify(r) };` },
  { name: "background mode: each question has its own sound, also the second one of the same chat and app", cfg: { settings: { notifySound: "/demo/ping.wav" } }, body: `
    ${desk}
    const ids = () => __calls.filter((x) => x.cmd === "play_sound").map((x) => x.args.id), o = __TAURI__.core.invoke; __TAURI__.core.invoke = (c, a) => { if (c === "play_sound") __calls.push({ cmd: c, args: a }); return o(c, a); };
    ask("q-1", "once"); await __until(() => ids().length >= 1, 4000); ask("q-2", "once"); await __until(() => ids().some((x) => x.includes("q-2")), 4000);
    const l = [...new Set(ids())];
    return { ok: l.length === 2 && l[0].includes("q-1") && l[1].includes("q-2"), detail: JSON.stringify(ids()) };` },
  { name: "background mode: a permission card that hides what a call carries says so", cfg: { chatRunning: true, chatTail: [
      { event: "question", kind: "permission", id: "q-h1", tool: "mcp__practorum_mac__type", text: "Allow it?", input: {}, hidden: true, risk: "unknown", pattern: "", subject: "", bind: "unknown" }] }, body: `
    ${toChat} await __until(() => __q('.question-card[data-id="q-h1"]')); const c = __q('.question-card[data-id="q-h1"]');
    return { ok: c.textContent.includes("Practorum shows what it does when it asks you itself.") && !c.querySelector("pre"), detail: c.textContent };` },
  { name: "background mode: what the agent did in an app reads as a line of its own in the chat, whole and as plain text", cfg: { width: 720, chatTail: [
      { event: "notice", kind: "computer", text: "Pressed “New Note” in “Notes”: done" }, { event: "notice", kind: "computer", text: "Wrote “" + "<b>a long text</b> ".repeat(40) + "” in “Body” in “Notes”: done" },
      { event: "notice", kind: "computer", text: "Let the agent press “Share” in “Notes”? You said no." }] }, body: `
    ${toChat} await __until(() => document.querySelectorAll(".e-computer").length === 3);
    const l = [...document.querySelectorAll(".e-computer")], text = l.map((e) => e.textContent), plain = !__q(".e-computer b"), left = new Set(l.map((e) => e.querySelector("span").getBoundingClientRect().left)).size === 1;
    const fits = l.every((e) => e.scrollWidth <= e.clientWidth);
    return { ok: text[0] === "Pressed “New Note” in “Notes”: done" && text[1].endsWith("in “Notes”: done") && text[2].endsWith("You said no.") && plain && left && fits, detail: JSON.stringify({ text: [text[0], text[2]], plain, left, fits }) };` },
  { name: "/loop every 10m max 3 until DONE starts a loop with the chat's settings; the bar shows it, Stop ends it, a bad one is refused, the dialog starts one (axe clean)", cfg: { axe: true }, body: `
    ${axeScan}
    const orig = __TAURI__.core.invoke; window.__loop = null;
    __TAURI__.core.invoke = async (cmd, args) => {
      if (cmd === "read_chat") { const r = await orig(cmd, args); if (__loop) r.meta.loop = { ...__loop }; return r; }
      if (cmd === "start_loop") { __calls.push({ cmd, args });
        return (__loop = { prompt: args.prompt, every: args.every, max: args.max, until: args.until, runs: 1, next: Math.floor(Date.now() / 1000) + args.every, pending: false }); }
      if (cmd === "stop_loop") { __calls.push({ cmd, args }); __loop = null; return null; }
      return orig(cmd, args);
    };
    ${toChat}
    ${say("/loop every 10m max 3 until DONE check CI")}
    const started = await __until(() => __calls.some((x) => x.cmd === "start_loop" && x.args.id === "c1" && x.args.prompt === "check CI" && x.args.every === 600
      && x.args.max === 3 && x.args.until === "DONE" && x.args.autonomy === "medium" && x.args.engine === "claude-code"));
    const bar = await __until(() => ["every 10 min", "run 1 of 3", "DONE", "check CI"].every((t) => ((__q("#chat-loop-bar") || {}).textContent || "").includes(t)));
    const notSent = __count("send_chat") === 0 && __q("#chat-input").value === "";
    await scan("loop bar");
    __q("#chat-loop-bar .loop-stop").click();
    const stopped = await __until(() => __count("stop_loop") === 1 && !__q("#chat-loop-bar"));
    ${say("/loop every 10s go")}
    const refused = await __until(() => document.body.textContent.includes("at most once a minute")) && __count("start_loop") === 1;
    ${chatMenu("loop")} await __until(() => __q("#loop-dialog")); await scan("loop dialog");
    __set(__q("#loop-prompt"), "watch the deploy"); __set(__q("#loop-every"), "5"); __set(__q("#loop-max"), "2");
    await __until(() => !__q("#loop-start").disabled); __q("#loop-start").click();
    const viaDialog = await __until(() => __calls.some((x) => x.cmd === "start_loop" && x.args.prompt === "watch the deploy" && x.args.every === 300 && x.args.max === 2 && x.args.until === "")
      && !__q("#loop-dialog"));
    const r = { started, bar, notSent, stopped, refused, viaDialog, axe: found };
    return { ok: started && bar && notSent && stopped && refused && viaDialog && !found.length, detail: JSON.stringify(r) };` },
  { name: "the Wiki page generates, lists and searches its pages, and exports into the repo only after a second click (axe clean)", cfg: { axe: true }, body: `
    ${axeScan}
    const orig = __TAURI__.core.invoke, reads = () => __count("wiki_read");
    window.__wiki = { pages: [], running: false, state: "", error: "" };
    __TAURI__.core.invoke = async (cmd, args) => {
      if (cmd === "wiki_read") { __calls.push({ cmd, args });
        if (__wiki.running && reads() > 2) __wiki = { running: false, state: "done", error: "", generated: "2026-12-12T10:00:00Z", engine: "claude-code", pages: [
          { slug: "overview", title: "Overview", markdown: "# Overview\\n\\nRun \`make test\`." },
          { slug: "architecture", title: "Architecture", markdown: "# Architecture\\n\\nThe **engine** drives the CLIs." }] };
        return JSON.parse(JSON.stringify(__wiki)); }
      if (cmd === "wiki_generate") { __calls.push({ cmd, args }); __wiki = { ...__wiki, running: true, state: "running" }; return null; }
      if (cmd === "wiki_export") { __calls.push({ cmd, args }); if (__count("wiki_export") === 1) throw "trust-needed:/demo"; return "/demo/docs/wiki"; }
      if (cmd === "set_folder_trust") { __calls.push({ cmd, args }); return true; }   // Trust in the native question
      return orig(cmd, args);
    };
    practorum.setRepo("/demo"); await __sleep(100);
    __q('.mtab[data-mode="wiki"]').click();
    const empty = await __until(() => __q("#wiki") && __q("#wiki").textContent.includes("No wiki yet") && __q("#wiki-generate").textContent === "Generate");
    await scan("wiki, empty");
    __q("#wiki-generate").click();
    const asked = await __until(() => __calls.some((x) => x.cmd === "wiki_generate" && x.args.repo === "/demo" && x.args.engine === "claude-code"));
    const writing = await __until(() => (__q("#wiki-status") || {}).textContent?.includes("Writing"));
    const listed = await __until(() => document.querySelectorAll("#wiki-pages .wiki-page").length === 2, 8000);
    const first = (__q("#wiki-body h3") || {}).textContent === "Overview" && __q("#wiki-generate").textContent === "Regenerate";
    await scan("wiki");
    __set(__q("#wiki-search"), "ENGINE");
    const searched = await __until(() => document.querySelectorAll("#wiki-pages .wiki-page").length === 1 && (__q("#wiki-body h3") || {}).textContent === "Architecture");
    __q("#wiki-export").click(); await __until(() => __q("#wiki-export-confirm"));
    const askedFirst = __count("wiki_export") === 0 && __q("#wiki-export-confirm").textContent.includes("docs/wiki");
    __q("#wiki-export-confirm-yes").click();
    // the export needs a trusted repo: the trust question asks (natively), then the export runs again
    const trustAsked = await __until(() => __count("wiki_export") >= 1 && __calls.some((x) => x.cmd === "set_folder_trust" && x.args.run === true));
    const exported = await __until(() => __count("wiki_export") === 2 && __calls.some((x) => x.cmd === "set_folder_trust" && x.args.folder === "/demo" && x.args.trusted === true)
      && document.body.textContent.includes("Exported to /demo/docs/wiki"));
    const r = { empty, asked, writing, listed, first, searched, askedFirst, trustAsked, exported, axe: found };
    return { ok: empty && asked && writing && listed && first && searched && askedFirst && trustAsked && exported && !found.length, detail: JSON.stringify(r) };` },
  // ---------- wave 7: settings and stats ----------
  { name: "plugins: marketplaces and available plugins come from the CLI; install, uninstall and add a marketplace ask first", cfg: { catalog: CATALOG }, body: `
    practorum.setRepo("/demo"); __click('.mtab[data-mode="settings"]'); await __sleep(100); __click('[data-tab="plugins"]');
    await __until(() => __q('#mk-list [data-name="mk"]') && __q('#plugin-installed [data-id="kit@mk"]'));
    __click('#plugin-view [data-value="available"]'); await __until(() => __q("#plugin-available"));
    __set(__q("#plugin-search"), "pics"); await __until(() => document.querySelectorAll("#plugin-available .plugin-item").length === 1);
    __click('#plugin-available [data-id="pics@mk"] .plugin-install'); await __until(() => __q("#plugin-confirm"));
    const asked = __count("plugin_action") === 0;
    __click('#plugin-scope [data-value="project"]'); await __sleep(50); __click("#plugin-confirm-yes"); await __until(() => __count("plugin_action") === 1);
    const inst = __calls.find((x) => x.cmd === "plugin_action").args;
    await __until(() => !__q("#plugin-confirm")); __set(__q("#plugin-search"), ""); __click('#plugin-view [data-value="installed"]'); await __until(() => __q(".plugin-uninstall"));
    __click('#plugin-installed [data-id="kit@mk"] .plugin-uninstall'); await __until(() => __q("#plugin-confirm")); __click("#plugin-confirm-yes");
    await __until(() => __count("plugin_action") === 2); const un = __calls.filter((x) => x.cmd === "plugin_action")[1].args;
    await __until(() => !__q("#plugin-confirm")); __set(__q("#mk-source"), "acme/plugins"); await __sleep(20); __click("#mk-add"); await __until(() => __q("#plugin-confirm"));
    __click("#plugin-confirm-yes"); await __until(() => __count("plugin_action") === 3); const mk = __calls.filter((x) => x.cmd === "plugin_action")[2].args;
    return { ok: asked && inst.action === "install" && inst.target === "pics@mk" && inst.scope === "project" && inst.project === "/demo"
               && un.action === "uninstall" && un.target === "kit@mk" && un.scope === "user" && mk.action === "marketplace-add" && mk.target === "acme/plugins",
             detail: JSON.stringify({ asked, inst, un, mk }) };` },
  { name: "diffs: wrap, color-only markers and hidden whitespace-only changes from Settings → Diffs reach the diff", cfg: { runStatus: "done", diff: DIFF + DIFF_WS, logTail: MERGED }, body: `
    ${runA} __click('[data-tab="changes"]'); await __until(() => __q("#diff-view .diff-mark"));
    const before = document.querySelectorAll("#diff-view .diff-file").length;
    __click('.mtab[data-mode="settings"]'); await __sleep(100); __click('[data-tab="diffs"]'); await __until(() => __q("#set-diff-wrap"));
    __click("#set-diff-wrap"); __click('#set-diff-markers [data-value="color"]'); __click("#set-diff-ws"); await __sleep(50);
    const saved = JSON.parse(localStorage.getItem("practorum.settings"));
    __click('.mtab[data-mode="runs"]'); await __sleep(100); ${runA} __click('[data-tab="changes"]'); await __until(() => __q("#diff-view .diff-file"));
    const after = document.querySelectorAll("#diff-view .diff-file").length, marks = document.querySelectorAll("#diff-view .diff-mark").length;
    const wrapped = !!__q("#diff-view .diff-wrap"), hidden = (__q("#diff-ws-hidden") || {}).textContent || "";
    return { ok: before === 3 && after === 2 && marks === 0 && wrapped && hidden.startsWith("1 with only whitespace") && saved.diffWrap === true && saved.diffMarkers === "color" && saved.diffWhitespace === true,
             detail: JSON.stringify({ before, after, marks, wrapped, hidden, saved: [saved.diffWrap, saved.diffMarkers, saved.diffWhitespace] }) };` },
  { name: "worktrees: profiles save with a default; cleanup asks, refuses uncommitted work, then removes it only when confirmed again", cfg: { trees: TREES }, body: `
    practorum.setRepo("/demo"); __click('.mtab[data-mode="settings"]'); await __sleep(100); __click('[data-tab="worktrees"]'); await __until(() => __q("#wt-copy") && __q("#wt-list"));
    __click("#wt-add"); await __until(() => __q('[data-profile="Profile 2"]')); __set(__q("#wt-name"), "Docs"); __set(__q("#wt-setup"), "make docs"); await __sleep(20);
    __click("#wt-default"); __set(__q("#wt-keep"), "5"); await __sleep(20); __click("#wt-save"); await __until(() => __count("write_worktree_profiles"));
    const w = __calls.find((x) => x.cmd === "write_worktree_profiles").args;
    const dirty = (__q('.wt-row[data-path="/demo/.practorum/chat-x"] .wt-dirty') || {}).textContent;
    __click('.wt-row[data-path="/demo/.practorum/chat-x"] .wt-pick'); __click('.wt-branch .wt-pick'); await __sleep(30);
    __click("#wt-clean"); await __until(() => __q("#wt-confirm")); const asked = __count("remove_worktrees") === 0;
    __click("#wt-confirm-yes"); await __until(() => __q("#wt-why")); const why = __q("#wt-why").textContent, first = __calls.find((x) => x.cmd === "remove_worktrees").args;
    const again = __q("#wt-confirm-yes").textContent; __click("#wt-confirm-yes"); await __until(() => __count("remove_worktrees") === 2 && !__q("#wt-confirm"));
    const second = __calls.filter((x) => x.cmd === "remove_worktrees")[1].args, left = document.querySelectorAll(".wt-row").length;
    return { ok: w.profiles.length === 2 && w.profiles[1].name === "Docs" && w.profiles[1].setup === "make docs" && w.default === "Docs" && w.keep === 5
               && dirty === "1 uncommitted" && asked && first.force === false && why.includes("uncommitted") && again === "Remove anyway"
               && second.force === true && second.paths[0] === "/demo/.practorum/chat-x" && second.branches[0] === "practorum-work/run-1/f2-a1" && left === 1,
             detail: JSON.stringify({ w, dirty, asked, first, why, again, second, left }) };` },
  { name: "secrets: every saved secret is listed by name and use, never by value; replace and delete (asked first) call the core", cfg: { secrets: SECRETS }, body: `
    __click('.mtab[data-mode="settings"]'); await __sleep(100); __click('[data-tab="secrets"]'); await __until(() => __q("#secrets-list"));
    const rows = document.querySelectorAll(".secret-row").length, text = __q("#secrets-list").textContent;
    const signinReplace = !!__q('.secret-row[data-id="signin:linear"] .secret-replace');
    __click('.secret-row[data-id="provider:router"] .secret-replace'); await __until(() => __q("#secret-value"));
    const masked = __q("#secret-value").type; __set(__q("#secret-value"), "sk-new"); await __sleep(20); __click("#secret-save"); await __until(() => __count("replace_secret"));
    const r = __calls.find((x) => x.cmd === "replace_secret").args;
    __click('.secret-row[data-id="intake:slack/token"] .secret-delete'); await __until(() => __q("#secret-confirm")); const asked = __count("delete_secret") === 0;
    __click("#secret-confirm-yes"); await __until(() => document.querySelectorAll(".secret-row").length === 3);
    return { ok: rows === 4 && text.includes("Connector github") && text.includes("Model source Router") && !text.includes("sk-") && !signinReplace && masked === "password"
               && r.id === "provider:router" && r.value === "sk-new" && asked && __calls.find((x) => x.cmd === "delete_secret").args.id === "intake:slack/token",
             detail: JSON.stringify({ rows, signinReplace, masked, r, asked }) };` },
  { name: "bulk actions: select runs in the list to pin them, then delete them after a confirm", cfg: { org: { pinned: [], archived: [], sections: [{ name: "Release", items: [] }], views: [], snoozed: {} } }, body: `
    practorum.setRepo("/demo"); await __until(() => document.querySelectorAll("#runlist .run").length === 2);
    __click("#bulk-toggle"); await __until(() => document.querySelectorAll("#runlist .row-pick").length === 2);
    document.querySelectorAll("#runlist .row-pick").forEach((c) => c.click()); await __until(() => (__q(".bulk-count") || {}).textContent === "2 selected");
    __click("#list-bulk .bulk-pin"); await __until(() => __calls.some((x) => x.cmd === "set_organize" && x.args.key === "pinned"));
    const pinned = __calls.find((x) => x.cmd === "set_organize" && x.args.key === "pinned").args.value;
    await __until(() => !__q("#list-bulk .bulk-move").disabled); __click("#list-bulk .bulk-move"); await __until(() => __q('.bulk-section[data-section="Release"]')); __click('.bulk-section[data-section="Release"]');
    await __until(() => __calls.some((x) => x.cmd === "set_organize" && x.args.key === "sections"));
    const moved = __calls.find((x) => x.cmd === "set_organize" && x.args.key === "sections").args.value[0].items;
    await __sleep(200); __click("#list-bulk .bulk-delete"); await __until(() => __q("#list-bulk-confirm")); const asked = __count("delete_run") === 0;
    const reads = __count("list_runs"); __click("#list-bulk-confirm-yes"); await __until(() => __count("delete_run") === 2);
    const spaces = __calls.filter((x) => x.cmd === "delete_run").map((x) => x.args.space).sort().join();
    const reread = await __until(() => __count("list_runs") > reads && !__q("#list-bulk"));
    return { ok: pinned.length === 2 && moved.length === 2 && asked && spaces === "/demo/.practorum/run-a,/demo/.practorum/run-old" && reread,
             detail: JSON.stringify({ pinned, moved, asked, spaces, reread }) };` },
  { name: "bulk actions: All sessions selects every shown row and archives runs and chats", cfg: { sessions: AXE_CFG.sessions }, body: `
    __click('.mtab[data-mode="sessions"]'); await __until(() => document.querySelectorAll(".session-row").length === 2);
    __click("#sessions-all"); await __until(() => __q("#sessions-bulk")); const count = __q("#sessions-bulk .bulk-count").textContent;
    __click("#sessions-bulk .bulk-archive"); await __until(() => __count("archive_chat") === 1 && __calls.some((x) => x.cmd === "set_organize" && x.args.key === "archived"));
    const arch = __calls.find((x) => x.cmd === "set_organize" && x.args.key === "archived").args.value, chat = __calls.find((x) => x.cmd === "archive_chat").args;
    return { ok: count === "2 selected" && arch.includes("/demo/.practorum/run-a") && chat.id === "c2" && chat.archived === true, detail: JSON.stringify({ count, arch, chat }) };` },
  { name: "diagnostics: versions, folders and recent errors show; Copy report and Save bug report work", cfg: { diag: DIAG }, body: `
    navigator.clipboard.writeText = async (t) => { window.__copied = t; };
    __click('.mtab[data-mode="settings"]'); await __sleep(100); __click('[data-tab="diagnostics"]'); await __until(() => __q("#diag-versions"));
    const claude = __q('[data-version="claude"]').textContent, codex = __q('[data-version="codex"]').textContent, errors = document.querySelectorAll(".diag-error").length;
    __click("#diag-copy"); await __until(() => window.__copied);
    __click("#diag-save"); await __until(() => ${toast("practorum-report-1.zip")});
    return { ok: claude === "2.1.345 (Claude Code)" && codex === "Not found" && errors === 1 && __copied.startsWith("Practorum diagnostics") && __copied.includes("[chat-c1.log] Error: bad key [redacted]")
               && __q("#diag-paths").textContent.includes("~/.practorum"), detail: JSON.stringify({ claude, codex, errors, copied: (window.__copied || "").slice(0, 200) }) };` },
  { name: "new chat screen: a built-in look or a small local image is saved and shown; a big image is refused", cfg: {}, body: `
    __click('.mtab[data-mode="settings"]'); await __sleep(100); __click('[data-tab="appearance"]'); await __until(() => __q("#look-picker"));
    __click('#look-picker [data-look="dots"]'); await __sleep(50); const look = JSON.parse(localStorage.getItem("practorum.settings")).chatLook;
    __click('.mtab[data-mode="chat"]'); await __sleep(200); __click("#new-chat"); await __until(() => __q("#new-chat-hero"));
    const shown = __q("#new-chat-hero").dataset.look;
    __click('.mtab[data-mode="settings"]'); await __sleep(100); __click('[data-tab="appearance"]'); await __until(() => __q("#look-file"));
    const put = (f) => { const dt = new DataTransfer(); dt.items.add(f); __q("#look-file").files = dt.files; __q("#look-file").dispatchEvent(new Event("change", { bubbles: true })); };
    const png = Uint8Array.from(atob("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg=="), (c) => c.charCodeAt(0));
    put(new File([new Uint8Array(700 * 1024)], "big.png", { type: "image/png" })); await __until(() => ${toast("too big")});
    const refused = !JSON.parse(localStorage.getItem("practorum.settings")).chatLook.image;
    put(new File([png], "logo.png", { type: "image/png" })); await __until(() => (JSON.parse(localStorage.getItem("practorum.settings")).chatLook || {}).image);
    const img = JSON.parse(localStorage.getItem("practorum.settings")).chatLook.image;
    return { ok: look.look === "dots" && shown === "dots" && refused && img.startsWith("data:image/png;base64,") && __q('#look-picker [data-look="image"]').getAttribute("aria-pressed") === "true" && __csp === 0,
             detail: JSON.stringify({ look, shown, refused, img: (img || "").slice(0, 30), csp: __csp }) };` },
  { name: "new chat screen: a built-in logo or a small local logo image is saved and shown beside the look; a big one is refused", cfg: { settings: { chatLook: { look: "dots" } } }, body: `
    __click('.mtab[data-mode="settings"]'); await __sleep(100); __click('[data-tab="appearance"]'); await __until(() => __q("#logo-picker"));
    __click('#logo-picker [data-logo="practorum"]'); await __sleep(50); const look = JSON.parse(localStorage.getItem("practorum.settings")).chatLook;
    const pressed = __q('#logo-picker [data-logo="practorum"]').getAttribute("aria-pressed") === "true";
    __click('.mtab[data-mode="chat"]'); await __sleep(200); __click("#new-chat"); await __until(() => __q("#new-chat-hero"));
    const shown = __q("#new-chat-hero").dataset.logo + "/" + __q("#new-chat-hero").dataset.look;
    __click('.mtab[data-mode="settings"]'); await __sleep(100); __click('[data-tab="appearance"]'); await __until(() => __q("#logo-file"));
    const put = (f) => { const dt = new DataTransfer(); dt.items.add(f); __q("#logo-file").files = dt.files; __q("#logo-file").dispatchEvent(new Event("change", { bubbles: true })); };
    const png = Uint8Array.from(atob("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg=="), (c) => c.charCodeAt(0));
    put(new File([new Uint8Array(150 * 1024)], "big.png", { type: "image/png" })); await __until(() => ${toast("too big")});
    const refused = !JSON.parse(localStorage.getItem("practorum.settings")).chatLook.logoImage;
    put(new File(["<svg/>"], "x.svg", { type: "image/svg+xml" })); await __until(() => ${toast("Pick an image file")});
    put(new File([png], "logo.png", { type: "image/png" })); await __until(() => (JSON.parse(localStorage.getItem("practorum.settings")).chatLook || {}).logoImage);
    const after = JSON.parse(localStorage.getItem("practorum.settings")).chatLook;
    __click('.mtab[data-mode="chat"]'); await __sleep(200); __click("#new-chat"); await __until(() => __q("#new-chat-hero img"));
    const img = __q("#new-chat-hero").dataset.logo === "image" && __q("#new-chat-hero img").src.startsWith("data:image/png;base64,");
    return { ok: look.logo === "practorum" && look.look === "dots" && pressed && shown === "practorum/dots" && refused && after.look === "dots" && img && __csp === 0,
             detail: JSON.stringify({ look, pressed, shown, refused, after: { ...after, logoImage: (after.logoImage || "").slice(0, 25) }, img, csp: __csp }) };` },
  { name: "stats: a year heatmap, the current and longest streak, and badges earned and still to earn", cfg: { stats: STATS_YEAR }, body: `
    __click('.mtab[data-mode="stats"]'); await __until(() => __q("#stats-heatmap"));
    const cells = document.querySelectorAll("#stats-heatmap .cell").length, top = document.querySelectorAll('#stats-heatmap .cell[data-level="4"]').length;
    const streak = __q("#stats-streak").textContent, longest = __q("#stats-longest-streak").textContent;
    const earned = [...document.querySelectorAll("#stats-badges [data-earned]")].map((b) => b.dataset.badge).join();
    const bars = document.querySelectorAll("#stats-days .day").length;
    return { ok: cells === 365 && top >= 1 && streak === "3 day streak" && longest === "Longest: 8 days" && earned === "first-run,ten-runs,first-chat,week-streak,million" && bars === 30,
             detail: JSON.stringify({ cells, top, streak, longest, earned, bars }) };` },
  { name: "finish setup: each check shows with its fix; a sign-in command is copied; Hide keeps it hidden; Help opens it again", cfg: { setup: SETUP }, body: `
    navigator.clipboard.writeText = async (t) => { window.__copied = t; };
    __q('.mtab[data-mode="inbox"]').click(); await __until(() => __q("#setup-checklist .setup-item"));
    const done = [...document.querySelectorAll(".setup-item[data-done]")].map((i) => i.dataset.item).join(), fixes = document.querySelectorAll("#setup-checklist .setup-fix").length;
    __click('.setup-item[data-item="claude"] .setup-fix'); await __until(() => window.__copied);
    __click('.setup-item[data-item="codex"] .setup-fix'); await __sleep(50);
    __click("#setup-dismiss"); await __until(() => !__q("#setup-checklist"));
    const saved = JSON.parse(localStorage.getItem("practorum.settings")).setupDismissed;
    __click("#help-menu"); await __until(() => __q("#help-setup")); __click("#help-setup"); await __until(() => __q("#setup-dialog #setup-checklist .setup-item"));
    return { ok: done === "gh,notify,connectors" && fixes === 3 && __copied === "claude auth login" && __opened.includes("https://github.com/openai/codex") && saved === true,
             detail: JSON.stringify({ done, fixes, copied: window.__copied, opened: __opened, saved }) };` },
  { name: "lessons: the academy has 3 tracks of 4 to 6 lessons and 2 to 3 questions; every step waits for an act the app sends", node: () => {
    const src = path.join(DIST, "..", "src"), tracks = JSON.parse(fs.readFileSync(path.join(src, "lessons", "tracks.json"), "utf8"));
    const acts = [...fs.readFileSync(path.join(src, "lib", "academy.ts"), "utf8").matchAll(/^\s+"([a-z-]+)",/gm)].map((m) => m[1]);
    const modes = [...(/export type Mode = ([^\n]+)/.exec(fs.readFileSync(path.join(src, "components", "sidebar.tsx"), "utf8"))[1].matchAll(/"([a-z]+)"/g))].map((m) => "view:" + m[1]);
    const bad = [], steps = [];
    for (const tr of tracks) {
      const files = fs.readdirSync(path.join(src, "lessons", tr.id)).filter((f) => f.endsWith(".md"));
      if (files.length < 4 || files.length > 6) bad.push(tr.id + ": " + files.length + " lessons");
      if (tr.quiz.length < 2 || tr.quiz.length > 3 || tr.quiz.some((q) => !(q.answer >= 0 && q.answer < q.options.length) || !q.why)) bad.push(tr.id + ": quiz");
      for (const f of files) {
        const text = fs.readFileSync(path.join(src, "lessons", tr.id, f), "utf8"), ev = /^event: (.+)$/m.exec(text)?.[1], task = /^task: (.+)$/m.exec(text)?.[1];
        if (!/^# .+/m.test(text)) bad.push(f + ": no title");
        if (!!ev !== !!task) bad.push(f + ": task and event go together");
        if (ev) { steps.push(ev); if (!acts.includes(ev) && !modes.includes(ev)) bad.push(f + ": unknown act " + ev); }
      }
    }
    // each act in the list is sent by some view (didAct("…") outside lib/academy.ts)
    const code = (d) => fs.readdirSync(d, { withFileTypes: true }).flatMap((e) => e.isDirectory() ? code(path.join(d, e.name)) : /\.tsx?$/.test(e.name) ? [fs.readFileSync(path.join(d, e.name), "utf8")] : []).join("\n");
    const all = code(src), unsent = acts.filter((a) => !all.includes('didAct("' + a + '")'));
    return { ok: tracks.length === 3 && !bad.length && !unsent.length && steps.length >= 10 && all.includes("didAct(`view:${mode}`)"), detail: JSON.stringify({ tracks: tracks.length, steps: steps.length, bad, unsent }) };
  } },
  { name: "lessons: a track opens; its step ticks from the real act (⌘I opens the Inbox), not another one, while the card stays open beside the app; Esc closes it", cfg: {}, body: `
    __click("#help-menu"); await __until(() => __q("#help-lessons")); __click("#help-lessons"); await __until(() => __q("#academy .track"));
    const tracks = document.querySelectorAll("#academy .track").length, focused = await __until(() => document.activeElement === __q("#academy-title"));
    __click('#academy [data-track="getting-started"]'); await __until(() => __q("#academy .lesson"));
    const lessons = document.querySelectorAll("#academy .lesson").length;
    __click('#academy [data-lesson="getting-started/03-the-inbox"]'); await __until(() => __q("#lesson-step"));
    const before = __q("#lesson-step").dataset.stepState;
    __key(document.activeElement, ",", true); await __until(() => __q('.mtab[data-mode="settings"][aria-pressed="true"]'));
    const other = __q("#lesson-step").dataset.stepState;
    __key(document.activeElement, "i", true); await __until(() => __q('#lesson-step[data-step-state="done"]'));
    const inbox = !!__q('.mtab[data-mode="inbox"][aria-pressed="true"]'), stays = !!__q("#academy"), said = __q('#academy [role="status"]').textContent;
    const saved = JSON.parse(localStorage.getItem("practorum.academy")).done;
    __click("#academy-back"); await __until(() => __q("#track-progress"));
    const prog = __q("#track-progress").textContent, ticked = !!__q('[data-lesson="getting-started/03-the-inbox"] [aria-label="done"]');
    __key(document.activeElement, "Escape"); await __until(() => !__q("#academy"));
    const back = document.activeElement === __q("#help-menu");
    return { ok: tracks === 3 && focused && lessons === 6 && before === "waiting" && other === "waiting" && inbox && stays && said === "Step done: Open the Inbox with ⌘I."
               && JSON.stringify(saved) === '["getting-started/03-the-inbox"]' && prog === "1 of 9 steps done" && ticked && back,
             detail: JSON.stringify({ tracks, focused, lessons, before, other, inbox, stays, said, saved, prog, ticked, back }) };` },
  { name: "lessons: starting a run from New run ticks the Start a run step", cfg: { projects: PROJECTS, settings: { project: "api" } }, body: `
    await __until(() => __calls.some((x) => x.cmd === "list_runs"));
    __click("#help-menu"); await __until(() => __q("#help-lessons")); __click("#help-lessons"); await __until(() => __q("#academy .track"));
    __click('[data-track="runs-and-review"]'); await __until(() => __q("#academy .lesson")); __click('[data-lesson="runs-and-review/01-start-a-run"]');
    await __until(() => __q('#lesson-step[data-step-state="waiting"]'));
    __click("#new"); await __until(() => __q("#brief")); __set(__q("#brief"), "Add a health page"); await __sleep(20); __click("#start");
    const done = await __until(() => __q('#lesson-step[data-step-state="done"]')), closed = await __until(() => !__q("#brief"));
    return { ok: done && closed && __count("start_run") === 1 && !!__q("#academy"), detail: JSON.stringify({ done: !!done, closed, starts: __count("start_run") }) };` },
  { name: "lessons: the quiz says wrong, then right; progress counts in the track and the Help ring; Reset clears only that track",
    cfg: { storage: { "practorum.academy": JSON.stringify({ done: ["runs-and-review/01-start-a-run"], right: [] }) } }, body: `
    __click("#help-menu"); await __until(() => __q("#help-lessons")); __click("#help-lessons"); await __until(() => __q("#academy .track"));
    __click('[data-track="getting-started"]'); await __until(() => __q("#track-quiz")); __click("#track-quiz"); await __until(() => __q("#academy-quiz .quiz-q"));
    const q1 = '[data-q="getting-started/q1"]', fb = () => __q(q1 + " .quiz-feedback").textContent;
    __click(q1 + ' input[value="1"]'); await __until(() => fb().includes("Not quite"));
    const wrong = fb(), score0 = __q("#quiz-score").textContent;
    __click(q1 + ' input[value="0"]'); await __until(() => fb().startsWith("Right."));
    const right = fb(), score1 = __q("#quiz-score").textContent;
    __click("#academy-back"); await __until(() => __q("#track-progress"));
    __click('[data-lesson="getting-started/01-find-your-way"]'); await __until(() => __q("#lesson-done")); __click("#lesson-done");
    await __until(() => __q('#lesson-step[data-step-state="done"]'));
    __click("#academy-back"); await __until(() => __q("#track-progress"));
    const prog = __q("#track-progress").textContent;
    __click("#academy-close"); await __until(() => !__q("#academy"));
    __click("#help-menu"); await __until(() => __q("#help-lessons-done")); const ring = __q("#help-lessons-done").textContent;
    __click("#help-lessons"); await __until(() => __q("#track-reset"));
    __click("#track-reset"); await __until(() => __q("#track-reset-confirm-yes")); __click("#track-reset-confirm-yes");
    await __until(() => __q("#track-progress").textContent.startsWith("0 of"));
    const after = __q("#track-progress").textContent, saved = JSON.parse(localStorage.getItem("practorum.academy"));
    return { ok: wrong === "Not quite. Try another answer." && score0 === "0 of 3 right" && right.startsWith("Right. The Inbox") && score1 === "1 of 3 right"
               && prog === "2 of 9 steps done" && ring === "12% done" && after === "0 of 9 steps done"
               && JSON.stringify(saved) === '{"done":["runs-and-review/01-start-a-run"],"right":[],"steps":[]}',
             detail: JSON.stringify({ wrong, score0, right, score1, prog, ring, after, saved }) };` },
  { name: "no serious accessibility problems on the wave 7 screens (plugins, secrets, worktrees, diagnostics, stats, setup, lessons, bulk bar), dark",
    cfg: { axe: true, catalog: CATALOG, secrets: SECRETS, trees: TREES, diag: DIAG, stats: STATS_YEAR, setup: SETUP, settings: { theme: "dark" } }, body: axeWave7 },
  { name: "no serious accessibility problems on the wave 7 screens and all of Settings, light",
    cfg: { axe: true, catalog: CATALOG, secrets: SECRETS, trees: TREES, diag: DIAG, stats: STATS_YEAR, setup: SETUP, settings: { theme: "light" } }, body: axeWave7 },
  ...["dark", "light"].map((theme) => ({ name: "no serious accessibility problems on the PDF preview, save clash, fix push and PR tile, " + theme,
    cfg: { axe: true, ...REVIEW_CFG, clash: true, files: ["README.md", "doc.pdf"], settings: { theme },
      fix: { exists: true, branch: "export", remote: "origin", url: "/tmp/fake-remote.git", target: "export", files: [{ status: "M", path: "app.py" }], diff: DIFF, ahead: 1 } }, body: axeScan + `
    ${runA} __q("#panel-files").click(); await __until(() => __q('#files-list [data-path="doc.pdf"]')); __q('#files-list [data-path="doc.pdf"]').click();
    await __until(() => __q("#preview-pdf .pdf-page")); await scan("pdf preview");
    __q('#files-list [data-path="README.md"]').click(); await __until(() => __q("#files-edit")); __q("#files-edit").click(); await __until(() => __q("#files-editor"));
    __set(__q("#files-editor"), "x"); await __sleep(30); __q("#files-save").click(); await __until(() => __q("#files-clash")); await scan("save clash"); await esc();
    __q("#files-cancel").click();
    ${openPr} await __until(() => __q("#pr-fix-push")); await scan("fix card"); __q("#fix-review").click(); await __until(() => __q("#fix-review-dialog #diff-view .diff-file")); await scan("fix review");
    __q("#fix-push").click(); await __until(() => __q("#fix-push-dialog")); await scan("fix push confirm"); await esc(); await esc();
    __q("#pr-tile").click(); await __until(() => __q("#chat-tiles .pr-tile #pr-detail")); await scan("pull request tile");
    __q('#chatlist .row-menu').click(); await __until(() => __q(".row-tile")); await scan("row menu with open in tile"); await esc();
    ` + axeResult })),
];

// Each wave's own checks, in desktop/tests/checks/wave-N.mjs, so waves built side by side never edit the same lines
// here. A file's default export gets the helpers above and returns its checks; its optional `stub` export holds
// `case "cmd": return …;` lines for the fake core.
const WAVE_DIR = path.join(path.dirname(fileURLToPath(import.meta.url)), "checks");
const WAVE_FILES = fs.readdirSync(WAVE_DIR).filter((f) => f.endsWith(".mjs")).sort();
const WAVES = await Promise.all(WAVE_FILES.map((f) => import(pathToFileURL(path.join(WAVE_DIR, f)).href)));
const WAVE_STUBS = WAVES.map((m) => m.stub || "").join("\n");
const HELPERS = { asked, desk, AXE, axeScan, axeResult, axeTour, READY_REC, AXE_CFG, PICK, AUTOS, PROPOSALS, toAutos, axeAutos, toChat, openChat, chatMenu, say, runA, logTab, red, PLAN, startNew, DIFF, MERGED, PRS, PR, PR_CHECKS, STATS, BLOCKED, STACK, THREADS, REVIEW_CFG, PR_TALK, toast, toReviews, openPr, prTab, lineNote, shiftKey, panelIs, PNG1, card, CARDS, SPEC, SPEC_MD, option, USED, PROJECTS, INBOX, item, pickProject, axeWorkspace, axePermission, LIMIT_RESET, LIMIT_TAIL, AUTH_TAIL, TURN_B, QUOTE_TAIL, selectIn, LATE_TAIL, PERM_Q, WS_CFG, ARTIFACT_RECS, SUBAGENT_RECS, CATALOG, SECRETS, TREES, DIAG, SETUP, STATS_YEAR, DIFF_WS, axeWave7 };
WAVES.forEach((m, i) => CHECKS.push(...m.default(HELPERS).map((c) => ({ ...c, file: WAVE_FILES[i].replace(/\.mjs$/, "") }))));

if (!fs.existsSync(CHROME)) { console.error("Chrome not found at " + CHROME + " (set CHROME=...)"); process.exit(2); }
if (!fs.existsSync(path.join(DIST, "index.html"))) { console.error("No UI build: run npm --prefix desktop/ui run build"); process.exit(2); }
const WAVE_JS = Object.assign({}, ...WAVES.map((m) => m.files || {}));   // a wave's own scripts, at the app's origin: its `files` export, a path and what makes the script
for (const k of Object.keys(WAVE_JS)) WAVE_JS[k] = await WAVE_JS[k]();
const srv = http.createServer((req, res) => {
  if (WAVE_JS[req.url]) { res.writeHead(200, { "content-type": "text/javascript", "content-security-policy": CSP }); return res.end(WAVE_JS[req.url]); }
  const p = path.join(DIST, decodeURIComponent(req.url.split("?")[0]).replace(/^\/+/, "") || "index.html");
  fs.readFile(p, (e, b) => {
    if (e) { res.writeHead(404, { "content-security-policy": CSP }); return res.end(); }
    res.writeHead(200, { "content-type": MIME[path.extname(p)] || "application/octet-stream", "content-security-policy": CSP }); res.end(b);
  });
});
await new Promise((r) => srv.listen(0, "127.0.0.1", r));
// as preview.rs does: the script talks only to the app's origin, here the test server's
const AGENT_JS = fs.readFileSync(path.join(DIST, "..", "..", "src-tauri", "src", "preview_agent.js"), "utf8")
  .replace('/*APP_ORIGINS*/["tauri://localhost"]', JSON.stringify(["http://127.0.0.1:" + srv.address().port]));
const PAGE = `<!doctype html><html><head><script src="/__practorum/agent.js"></script><title>Demo page</title></head>
<body><main><button id="save">Save changes</button><p>Other</p></main><script>
console.log("hello", { a: 1 }); console.warn("careful"); console.error(new Error("boom"));
fetch("/data.json").then((r) => r.json()); fetch("/missing");
addEventListener("message", (e) => { if (e.data === "test-click") document.getElementById("save").click(); });
</script></body></html>`;
// the proxy's cookie jar (preview_cookies.rs), by name only: a page's document.cookie reads and writes it
const JAR = new Map();
const fakeJar = (req, res) => {
  if (req.method === "GET") { res.writeHead(200, { "content-type": "text/plain" }); return res.end([...JAR].map(([k, v]) => k + "=" + v).join("; ")); }
  let b = ""; req.on("data", (d) => { b += d; }); req.on("end", () => { const [k, v] = b.split(";")[0].split("="); if (k) JAR.set(k.trim(), (v || "").trim()); res.writeHead(204); res.end(); });
};
const WAVE_PAGES = Object.assign({}, ...WAVES.map((m) => m.pages || {}));   // more preview pages, from a wave file's \`pages\` export
const SEEN = [];   // every path the preview server was asked for: /__seen tells a check's page (a frame of it posts them)
const previewSrv = http.createServer((req, res) => {
  const u = req.url.split("?")[0];
  if (u === "/__seen") { res.writeHead(200, { "content-type": "text/html" }); return res.end(`<script>parent.postMessage({ seen: ${JSON.stringify(SEEN)} }, "*")</script>`); }
  SEEN.push(u);
  if (WAVE_PAGES[u]) { res.writeHead(200, { "content-type": "text/html" }); return res.end(WAVE_PAGES[u]); }
  if (u === "/__practorum/cookie") return fakeJar(req, res);
  if (u === "/__page") { res.writeHead(200, { "content-type": "text/html; charset=utf-8" }); return res.end(new URL(req.url, "http://x").searchParams.get("doc") || ""); }   // a page given in its URL (a wave's stand-in for a core page server)
  if (u === "/__practorum/agent.js") { res.writeHead(200, { "content-type": "text/javascript" }); return res.end(AGENT_JS); }
  if (u === "/page") { res.writeHead(200, { "content-type": "text/html" }); return res.end(PAGE); }
  if (u === "/data.json") { res.writeHead(200, { "content-type": "application/json" }); return res.end('{"ok":true}'); }
  res.writeHead(404); res.end();
});
await new Promise((r) => previewSrv.listen(0, "127.0.0.1", r));
const previewBase = "http://127.0.0.1:" + previewSrv.address().port;
const port = srv.address().port, cdp = 9800 + Math.floor(Math.random() * 400);
const profile = fs.mkdtempSync(path.join(os.tmpdir(), "practorum-ui-"));
const chrome = spawn(CHROME, ["--headless=new", `--remote-debugging-port=${cdp}`, "--no-first-run",
  "--no-default-browser-check", `--user-data-dir=${profile}`,
  // checks run side by side, each in its own window: none may be slowed as a background one
  "--disable-background-timer-throttling", "--disable-renderer-backgrounding", "--disable-backgrounding-occluded-windows",
  // no check may open this computer's microphone or be heard; sound starts without a click, as in the app
  "--use-fake-device-for-media-stream", "--mute-audio", "--autoplay-policy=no-user-gesture-required",
  "about:blank"], { stdio: "ignore" });
const done = (code) => {
  chrome.kill(); srv.close(); previewSrv.close();
  try { fs.rmSync(profile, { recursive: true, force: true, maxRetries: 5, retryDelay: 200 }); } catch { /* Chrome still closing */ }
  process.exit(code);
};

try {
  let ver;
  for (let i = 0; i < 60 && !ver; i++) { try { ver = await (await fetch(`http://127.0.0.1:${cdp}/json/version`)).json(); } catch { await sleep(200); } }
  if (!ver) throw new Error("Chrome did not start");
  const ws = new WebSocket(ver.webSocketDebuggerUrl);
  const pending = new Map(); let id = 0;
  await new Promise((r) => (ws.onopen = r));
  ws.onmessage = (m) => { const d = JSON.parse(m.data); if (d.id && pending.has(d.id)) { pending.get(d.id)(d); pending.delete(d.id); } };
  const send = (method, params = {}, sessionId) => new Promise((res) => { const mid = ++id; pending.set(mid, res); ws.send(JSON.stringify({ id: mid, method, params, sessionId })); });

  // Checks run side by side (JOBS; by default 2 fewer than the cores, 2 to 12), each in a browser context of its own:
  // its own storage, its own window.
  const only = process.env.ONLY;   // run only the checks whose name contains this text
  const JOBS = Math.max(1, Number(process.env.JOBS) || Math.min(12, Math.max(2, os.cpus().length - 2)));
  const runOne = async (c) => {
    if (c.node) {  // a check on the files, not on the page
      const v = await c.node();
      return { ok: v.ok, line: `${v.ok ? "PASS" : "FAIL"}  ${c.name}  [${v.detail}]` };
    }
    const { result: { browserContextId } } = await send("Target.createBrowserContext");
    const { result: { targetId } } = await send("Target.createTarget", { url: "about:blank", browserContextId, newWindow: true });
    const { result: { sessionId } } = await send("Target.attachToTarget", { targetId, flatten: true });
    const S = (method, params = {}) => send(method, params, sessionId);
    try {
      await S("Page.enable"); await S("Runtime.enable");
      if (c.cfg.mic) await send("Browser.grantPermissions", { permissions: ["audioCapture"], browserContextId });   // else the browser refuses
      // headless defaults to a 756 px window, which is the narrow layout
      await S("Emulation.setDeviceMetricsOverride", { width: c.cfg.width || 1280, height: c.cfg.height || 860, deviceScaleFactor: 1, mobile: false });
      await S("Emulation.setFocusEmulationEnabled", { enabled: true });   // every window acts as the focused one
      await S("Page.addScriptToEvaluateOnNewDocument", { source: stub({ ...c.cfg, previewBase }) });
      // Reduce motion as the check wants it, not as this machine has it
      await S("Emulation.setEmulatedMedia", { features: [{ name: "prefers-reduced-motion", value: c.cfg.calm ? "reduce" : "no-preference" }] });
      if (c.cfg.platform) await S("Emulation.setUserAgentOverride", { userAgent: "x", platform: c.cfg.platform });
      if (c.cfg.axe) await S("Page.addScriptToEvaluateOnNewDocument", { source: AXE });
      if (process.env.OVERFLOW !== "0") await S("Page.addScriptToEvaluateOnNewDocument", { source: fs.readFileSync(path.join(path.dirname(fileURLToPath(import.meta.url)), "overflow.js"), "utf8") });
      await S("Page.navigate", { url: `http://127.0.0.1:${port}/index.html` });
      // the app has drawn its first screen, then a moment for its first loads
      for (let i = 0; i < 150; i++) {
        const r = await S("Runtime.evaluate", { expression: `!!document.getElementById("root")?.firstElementChild`, returnByValue: true });
        if (r.result?.result?.value) break;
        await sleep(20);
      }
      await sleep(200);
      // a check that never finishes fails after LIMIT ms instead of holding its worker for good
      const LIMIT = Number(process.env.LIMIT) || 120_000;
      const r = await Promise.race([S("Runtime.evaluate", { expression: `(async () => { ${c.body} })()`, awaitPromise: true, returnByValue: true }),
        sleep(LIMIT).then(() => ({ result: { exceptionDetails: { text: `did not finish in ${LIMIT / 1000} s` } } }))]);
      if (process.env.SHOTS && (c.shot || process.env.SHOTS_ALL)) {   // SHOTS=dir: a check with a shot name leaves a picture of the page there (SHOTS_ALL=1: every check does)
        const { result: pic } = await S("Page.captureScreenshot", { format: "png" });
        if (pic?.data) fs.writeFileSync(path.join(process.env.SHOTS, (c.shot || c.name.replace(/[^a-z0-9]+/gi, "-").slice(0, 60)) + ".png"), Buffer.from(pic.data, "base64"));
      }
      const v = r.result?.result?.value, err = r.result?.exceptionDetails;
      let ok = !!(!err && v && v.ok);
      let spill = "";
      if (process.env.OVERFLOW !== "0") {   // where the check left the page, no text may spill out of its container (OVERFLOW=0 turns this off)
        const { result: o } = await S("Runtime.evaluate", { expression: `JSON.stringify(window.__overflow ? window.__overflow() : [])`, returnByValue: true });
        const found = JSON.parse(o?.result?.value || "[]");
        if (found.length) { ok = false; spill = "  TEXT SPILLS: " + found.map((x) => `[${x.kind} by ${x.by}px: ${x.text}${x.el ? "  <" + x.el + ">" : ""}]`).join(" ") }
      }
      return { ok, line: `${ok ? "PASS" : "FAIL"}  ${c.name}  [${err ? (err.exception?.description || err.text) : v?.detail}]${spill}` };
    } finally {
      await send("Target.closeTarget", { targetId });
      await send("Target.disposeBrowserContext", { browserContextId });
    }
  };
  const file = process.env.FILE;   // run only the checks of desktop/tests/checks/<FILE>.mjs
  // checks that only take a picture (shot, no assertion of their own) run only with SHOTS
  const queue = CHECKS.filter((x) => (!only || x.name.includes(only)) && (!file || x.file === file) && (!x.shot || process.env.SHOTS));
  const again = [];
  let failed = 0, next = 0;
  await Promise.all(Array.from({ length: Math.min(JOBS, queue.length) }, async () => {
    while (next < queue.length) {
      const c = queue[next++];
      const r = await runOne(c).catch((e) => ({ ok: false, line: `FAIL  ${c.name}  [${e}]` }));
      if (!r.ok && !c.node) { again.push(c); console.log(r.line.replace(/^FAIL/, "RETRY")); continue }
      if (!r.ok) failed++;
      console.log(r.line);
    }
  }));
  // a check that failed beside others runs once more on its own: a busy machine is not a bug, two failures are
  for (const c of again) {
    const r = await runOne(c).catch((e) => ({ ok: false, line: `FAIL  ${c.name}  [${e}]` }));
    if (!r.ok) failed++;
    console.log(r.line);
  }
  if (again.length) console.log(`${again.length} checks ran twice`);
  console.log(failed ? `${failed} of ${queue.length} checks FAILED` : `all ${queue.length} checks passed`);
  done(failed ? 1 : 0);
} catch (e) { console.error(e); done(2); }
