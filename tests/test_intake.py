"""Work intake: turn a pasted issue (text or URL) into a run brief; Linear, Jira and Slack links are fetched.

The services are a fake HTTP server here; the keys come from a dict, never the real Keychain.
"""
import base64
import json
import os
import subprocess
import threading
import unittest
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from unittest import mock
from urllib.parse import parse_qs, urlsplit

from practorum import intake
from tests.test_approval import _cli


class IntakeTest(unittest.TestCase):
    def test_text_becomes_brief(self):
        b = intake.brief_from_issue("Add dark mode\n\nUsers want a toggle in settings.")
        self.assertIn("Add dark mode", b)
        self.assertIn("toggle in settings", b)
        self.assertTrue(b.strip())

    def test_bare_url_references_url(self):
        # Review Focus: a bare URL seeds a brief that references the URL, no error
        url = "https://github.com/me/x/issues/42"
        with mock.patch.object(intake.subprocess, "run", side_effect=OSError("no gh")):   # gh cannot read it: no network here
            b = intake.brief_from_issue(url)
        self.assertIn(url, b)
        self.assertNotEqual(b.strip(), url)  # a brief, not just the raw URL

    def test_empty_is_empty(self):
        self.assertEqual(intake.brief_from_issue("   "), "")



class KindTest(unittest.TestCase):
    def test_github_gitlab_and_sentry_links_are_recognised(self):
        cases = {"https://github.com/acme/web/issues/42": "github",
                 "https://github.com/acme/web/issues/42#issuecomment-1": "github",
                 "https://gitlab.com/acme/group/web/-/issues/7": "gitlab",
                 "https://acme.sentry.io/issues/123456/?project=1": "sentry",
                 "https://sentry.io/organizations/acme/issues/99/": "sentry",
                 "https://linear.app/acme/issue/ENG-12/fix-login": "linear",
                 "https://acme.atlassian.net/browse/ENG-3": "jira",
                 "https://acme.slack.com/archives/C0123/p1700000000123456": "slack",
                 "https://github.com/acme/web/pull/42": None, "https://example.com/issues/1": None, "not a link": None,
                 "https://github.com.evil.test/acme/web/issues/1": None}
        for url, kind in cases.items():
            self.assertEqual(intake.kind_of(url), kind, url)

    def test_a_github_issue_is_read_with_gh(self):
        seen = []

        def gh(argv, **kw):
            seen.append(argv)
            return subprocess.CompletedProcess(argv, 0, json.dumps({"title": "Login fails", "body": "Steps: ...",
                                                                    "url": "https://github.com/acme/web/issues/42"}), "")
        with mock.patch.object(intake.subprocess, "run", gh):
            brief = intake.brief_from_issue("https://github.com/acme/web/issues/42")
        self.assertEqual(seen[0][:4], ["gh", "issue", "view", "42"])
        self.assertIn("--repo", seen[0])
        self.assertIn("acme/web", seen[0])
        self.assertIn("Login fails", brief)
        self.assertIn("Steps: ...", brief)


class FakeServices:
    """Linear's GraphQL endpoint, a Jira site and Slack's Web API on one local port; records each request."""
    def __init__(self):
        self.seen, self.replies = [], {}
        outer = self

        class H(BaseHTTPRequestHandler):
            def log_message(self, *a):
                pass

            def _answer(self):
                body = self.rfile.read(int(self.headers.get("Content-Length") or 0)).decode()
                outer.seen.append({"method": self.command, "path": self.path, "auth": self.headers.get("Authorization"),
                                   "body": json.loads(body) if body else None})
                status, reply = outer.replies.get(urlsplit(self.path).path, (404, {}))
                data = json.dumps(reply).encode()
                self.send_response(status)
                self.send_header("Content-Type", "application/json")
                self.send_header("Content-Length", str(len(data)))
                self.end_headers()
                self.wfile.write(data)
            do_GET = do_POST = _answer

        self.srv = ThreadingHTTPServer(("127.0.0.1", 0), H)
        threading.Thread(target=self.srv.serve_forever, daemon=True).start()
        self.base = f"http://127.0.0.1:{self.srv.server_address[1]}"

    def close(self):
        self.srv.shutdown()
        self.srv.server_close()


class FetchTest(unittest.TestCase):
    def setUp(self):
        self.svc = FakeServices()
        self.addCleanup(self.svc.close)
        self.keys = {"linear/api_key": "lin_KEY123", "jira/site": self.svc.base, "jira/email": "me@x.test",
                     "jira/api_token": "jira_TOKEN", "slack/token": "xoxb-SLACK"}
        for p in (mock.patch.object(intake, "secret", lambda a: self.keys.get(a)),
                  mock.patch.dict(os.environ, {"PRACTORUM_LINEAR_API": self.svc.base + "/graphql",
                                               "PRACTORUM_SLACK_API": self.svc.base + "/api"})):
            p.start()
            self.addCleanup(p.stop)

    def test_linear_issue(self):
        self.svc.replies["/graphql"] = (200, {"data": {"issue": {"identifier": "ENG-12", "title": "Dark mode",
                                                                 "description": "Add a toggle.", "url": "https://linear.app/x/issue/ENG-12"}}})
        b = intake.brief_from_issue("https://linear.app/acme/issue/ENG-12/dark-mode")
        self.assertIn("ENG-12: Dark mode", b)
        self.assertIn("Add a toggle.", b)
        req = self.svc.seen[0]
        self.assertEqual(req["auth"], "lin_KEY123")
        self.assertEqual(req["body"]["variables"], {"id": "ENG-12"})

    def test_jira_issue_goes_only_to_the_saved_site(self):
        self.svc.replies["/rest/api/2/issue/ABC-7"] = (200, {"key": "ABC-7", "fields": {"summary": "Fix login",
                                                                                       "description": "It fails."}})
        b = intake.brief_from_issue(self.svc.base + "/browse/ABC-7")
        self.assertIn("ABC-7: Fix login", b)
        self.assertIn("It fails.", b)
        self.assertEqual(self.svc.seen[0]["auth"], "Basic " + base64.b64encode(b"me@x.test:jira_TOKEN").decode())
        with self.assertRaises(intake.IntakeError) as e:
            intake.brief_from_issue("https://other.atlassian.net/browse/ABC-7")
        self.assertIn("saved Jira site", str(e.exception))
        self.assertEqual(len(self.svc.seen), 1, "the token never goes to another site")

    def test_slack_thread_and_a_single_message(self):
        self.svc.replies["/api/conversations.replies"] = (200, {"ok": True, "messages": [
            {"user": "U1", "text": "Export is broken\nsteps..."}, {"user": "U2", "text": "same here"}]})
        b = intake.brief_from_issue("https://acme.slack.com/archives/C024BE91L/p1712345678123456")
        self.assertIn("Implement this issue: Export is broken", b)
        self.assertRegex(b, r"(?s)Other people wrote it.*It ends at the line `(--- end of issue [0-9a-f]{16} ---)`.*\n\1\n$")
        self.assertIn("U2: same here", b)
        q = parse_qs(urlsplit(self.svc.seen[0]["path"]).query)
        self.assertEqual((q["channel"], q["ts"]), (["C024BE91L"], ["1712345678.123456"]))
        self.assertEqual(self.svc.seen[0]["auth"], "Bearer xoxb-SLACK")
        self.svc.replies["/api/conversations.replies"] = (200, {"ok": False, "error": "thread_not_found"})
        self.svc.replies["/api/conversations.history"] = (200, {"ok": True, "messages": [{"user": "U3", "text": "one off"}]})
        self.assertIn("U3: one off", intake.brief_from_issue("https://acme.slack.com/archives/C1/p1712345678123456"))

    def test_a_missing_key_says_which_and_where(self):
        del self.keys["linear/api_key"]
        code, out, err = _cli("intake", "--text", "https://linear.app/acme/issue/ENG-1")
        self.assertEqual(code, 2)
        self.assertIn("Linear API key is missing", err)
        self.assertIn("Issue links", err)
        self.assertIn("linear/api_key", err)
        self.assertEqual(self.svc.seen, [])

    def test_a_refused_key_never_shows_in_the_error(self):
        self.svc.replies["/api/conversations.replies"] = (200, {"ok": False, "error": "invalid_auth"})
        with self.assertRaises(intake.IntakeError) as e:
            intake.brief_from_issue("https://acme.slack.com/archives/C1/p1712345678123456")
        self.assertIn("invalid_auth", str(e.exception))
        self.svc.replies["/graphql"] = (401, {"errors": [{"message": "bad"}]})
        with self.assertRaises(intake.IntakeError) as e2:
            intake.brief_from_issue("https://linear.app/acme/issue/ENG-1")
        for err in (str(e.exception), str(e2.exception)):
            self.assertNotIn("xoxb-SLACK", err)
            self.assertNotIn("lin_KEY123", err)
        self.assertIn("HTTP 401", str(e2.exception))


if __name__ == "__main__":
    unittest.main()


class LinuxKeyringTest(unittest.TestCase):
    """Linux reads and saves the app's secrets with secret-tool, the secret on stdin only."""

    def test_secret_tool_reads_saves_and_clears_by_service_and_account(self):
        from practorum import connectors
        ok = subprocess.CompletedProcess([], 0, stdout="tok en", stderr="")
        with mock.patch.object(connectors.sys, "platform", "linux"), mock.patch.object(connectors.subprocess, "run", return_value=ok) as run:
            self.assertEqual(intake.secret("jira/token"), "tok en")
            self.assertEqual(run.call_args[0][0], ["secret-tool", "lookup", "service", intake.SERVICE, "account", "jira/token"])
            connectors.keychain_put("srv/oauth", "s3cret")
            self.assertNotIn("s3cret", run.call_args[0][0])
            self.assertEqual(run.call_args[1]["input"], "s3cret")
            connectors.keychain_put("srv/oauth", None)
            self.assertEqual(run.call_args[0][0][:2], ["secret-tool", "clear"])
            run.return_value = subprocess.CompletedProcess([], 1, stdout="", stderr="")
            self.assertIsNone(connectors.keychain_get("srv/none"))
