"""Every flag the engine passes to the `claude` and `codex` CLIs still exists in the CLIs installed here, so a vendor
release that drops or renames one fails this test instead of every run (CI runs it daily against the latest CLIs:
.github/workflows/cli-compat.yml). A CLI that is not installed is skipped.

The flags come from the engine's own argv builders. The few that CliAgentEngine and the model sources add inline are
listed below, and a scan of the source fails when a flag literal is in neither, so the list cannot fall behind the code.
"""
import ast
import os
import re
import shutil
import subprocess
import tempfile
import unittest
from pathlib import Path

from practorum.engine import cli_agent as ca, codex_app

PKG = Path(ca.__file__).resolve().parents[1]
SOURCES = [PKG / "engine" / "cli_agent.py", PKG / "providers.py"]   # where argv for claude and codex is built
MCP_SCRIPTS = [PKG / n for n in ("ask_mcp.py", "track_mcp.py", "desk_mcp.py", "browser_mcp.py")]

# added inline by CliAgentEngine (connectors, permission rules, chat limits) or by a model source (providers.cli_config)
CLAUDE_INLINE = {"--mcp-config", "--allowedTools", "--disallowedTools", "--tools", "--permission-prompt-tool",
                 "--max-budget-usd", "--settings", "--disable-slash-commands"}   # the last: an app task (CliAgentEngine.app_task)
CODEX_INLINE = {"--disable", "--oss", "--local-provider"}
# fd's, which cli_agent._searches reads in a shell command; codex_app.py's own; `codex --version`, which every one has
OTHER_PROGRAMS = {"--exec", "--ask", "--ephemeral", "--version"}
BOGUS = "--practorum-no-such-flag"
IMG = "/tmp/shot.png"


def _flags(argv) -> set[str]:
    return {a.split("=", 1)[0] for a in argv if re.match(r"^--?[A-Za-z]", a)}


def claude_flags() -> set[str]:
    built = [ca._claude_argv("m", True), ca._claude_argv("m", False), ca._claude_stream_argv("m"),
             ca.CLAUDE_CODE.effort_argv("high"), list(ca.CLAUDE_CODE.steer_argv)]
    built += [ca.chat_argv("claude-code", "m", level, False, resume_id="r", effort="high", attachments=[IMG], fork=True,
                           resume_at="u", untrusted=True, agent="a", fallback="claude-x")
              for level in ("off", "low", "medium", "high")]
    return set().union(*map(_flags, built)) | CLAUDE_INLINE


def codex_flags() -> dict[tuple[str, ...], set[str]]:
    """{codex subcommand: flags given to it}. In a chat that continues a session, the flags after `resume <id>` or
    `fork <id>` go to that subcommand of `exec`."""
    out = {("exec",): set(CODEX_INLINE), ("sandbox",): {"-c", "-P"},   # cli_agent._codex_closes
           ("exec", "resume"): set(), ("exec", "fork"): set(), ("app-server",): set(codex_app._SERVER_FLAGS.values())}   # codex_app.py hands these to `codex app-server`
    built = [ca._codex_argv("m", write, stream) for write in (True, False) for stream in (True, False)]
    built += [ca.chat_argv("codex", "m", level, False, resume_id=rid, effort="high", attachments=[IMG], fork=fork)
              for level in ("off", "low", "medium", "high", "full") for rid in ("", "r") for fork in (False, True)]
    for argv in built:
        assert argv[:2] == ["codex", "exec"], argv
        cut = next((i for i, a in enumerate(argv) if a in ("resume", "fork")), len(argv))
        out[("exec",)] |= _flags(argv[2:cut])
        if cut < len(argv):
            out[("exec", argv[cut])] |= _flags(argv[cut + 2:])
    out[("exec",)] |= _flags(ca.CODEX.effort_argv("high"))
    return out


def _literals(path: Path) -> set[str]:
    """The long flags a source file spells out: string constants and the start of f-strings."""
    found = set()
    for node in ast.walk(ast.parse(path.read_text())):
        if isinstance(node, ast.JoinedStr) and node.values and isinstance(node.values[0], ast.Constant):
            node = node.values[0]
        if isinstance(node, ast.Constant) and isinstance(node.value, str):
            m = re.match(r"^(--[A-Za-z][\w-]*)", node.value)
            if m:
                found.add(m.group(1))
    return found


def _argparse_flags(path: Path) -> set[str]:
    return {n.args[0].value for n in ast.walk(ast.parse(path.read_text()))
            if isinstance(n, ast.Call) and getattr(n.func, "attr", "") == "add_argument"
            and n.args and isinstance(n.args[0], ast.Constant)}


def _listed(flag: str, text: str) -> bool:
    return re.search(rf"(?<![\w-]){re.escape(flag)}(?![\w-])", text) is not None


def _run(argv: list[str], env: dict | None = None) -> str:
    r = subprocess.run(argv, capture_output=True, text=True, timeout=60, stdin=subprocess.DEVNULL, env=env)
    return r.stdout + r.stderr


class FlagListMatchesCode(unittest.TestCase):
    def test_every_flag_literal_is_known(self):
        codex = set().union(*codex_flags().values())
        not_agent = {f for f in ca._VALUED if f.startswith("--")} | OTHER_PROGRAMS
        not_agent |= set().union(*map(_argparse_flags, MCP_SCRIPTS))   # arguments of the engine's own MCP servers
        literals = set().union(*map(_literals, SOURCES))
        unknown = literals - claude_flags() - codex - not_agent
        self.assertFalse(unknown, "flags in the engine's source this test does not cover: add them to CLAUDE_INLINE, "
                                  "CODEX_INLINE or OTHER_PROGRAMS")
        stale = (CLAUDE_INLINE | CODEX_INLINE | OTHER_PROGRAMS) - literals
        self.assertFalse(stale, "listed flags the engine no longer uses: remove them")


@unittest.skipUnless(shutil.which("claude"), "the claude CLI is not installed")
class ClaudeKnowsOurFlags(unittest.TestCase):
    def test_flags(self):
        claude = shutil.which("claude")
        text = _run([claude, "--help"]) + _run([claude, "-p", "--help"])
        self.assertIn("--output-format", text, "claude --help printed no option list")
        missing = [f for f in sorted(claude_flags()) if not _listed(f, text) and not self._accepts(claude, f)]
        self.assertFalse(missing, f"claude {_run([claude, '--version']).strip()} no longer takes these flags")

    @staticmethod
    def _accepts(claude: str, flag: str) -> bool:
        """For a flag --help hides: the CLI rejects the first unknown option before it does anything, so one it knows
        lets it reach the made-up flag after it. Signed out, in an empty home, so no session could start anyway."""
        with tempfile.TemporaryDirectory() as home:
            env = {k: v for k, v in os.environ.items()
                   if k not in ("ANTHROPIC_API_KEY", "ANTHROPIC_AUTH_TOKEN", "CLAUDE_CODE_OAUTH_TOKEN")}
            env.update(HOME=home, CLAUDE_CONFIG_DIR=home)
            return f"unknown option '{BOGUS}'" in _run([claude, "-p", flag, "x", BOGUS], env)


@unittest.skipUnless(shutil.which("codex"), "the codex CLI is not installed")
class CodexKnowsOurFlags(unittest.TestCase):
    def test_flags(self):
        codex = shutil.which("codex")
        for sub, flags in codex_flags().items():
            with self.subTest(sub=" ".join(sub)):
                text = _run([codex, *sub, "--help"])
                self.assertIn("--help", text, f"codex {' '.join(sub)} --help printed no option list")
                missing = sorted(f for f in flags if not _listed(f, text))
                self.assertFalse(missing, f"{_run([codex, '--version']).strip()}: codex {' '.join(sub)} no longer "
                                          "takes these flags")


if __name__ == "__main__":
    unittest.main()
