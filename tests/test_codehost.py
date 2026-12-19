"""The code host seam: a project's remote picks GitHub (gh) or GitLab (glab); a fake glab on PATH stands in for GitLab."""
import json
import os
import subprocess
import tempfile
import unittest
from pathlib import Path
from unittest import mock

from practorum import automations as au
from practorum import codehost, github
from practorum.contract import Contract, Feature
from practorum.space import ContextSpace

# The fake answers by API path (without `projects/<project>/`): FAKE_GLAB/answers.json maps "METHOD path" or a path to
# [exit code, stdout]. It logs each argv as one JSON line, and stdin, into FAKE_GLAB.
FAKE = r'''#!/usr/bin/env python3
import json, os, sys
d = os.environ["FAKE_GLAB"]
args = sys.argv[1:]
data = sys.stdin.read() if not sys.stdin.isatty() else ""
with open(os.path.join(d, "calls"), "a") as f:
    f.write(json.dumps({"argv": args, "stdin": data, "env": sorted(k for k in os.environ if k.startswith(("GITLAB_", "OAUTH_", "GL_")))}) + "\n")
path = next((a.split("/", 2)[2] if a.startswith("projects/") else a for a in args if a.startswith("projects/") or a == "user"), "")
method = args[args.index("--method") + 1] if "--method" in args else "GET"
answers = json.load(open(os.path.join(d, "answers.json")))
code, out = answers.get(method + " " + path, answers.get(path, [0, "{}"]))
(sys.stdout if code == 0 else sys.stderr).write(out)
sys.exit(code)
'''


def git(repo, *args):
    subprocess.run(["git", "-C", str(repo), *args], check=True, capture_output=True)


class CodeHostTest(unittest.TestCase):
    def setUp(self):
        self.fake = Path(tempfile.mkdtemp())
        (self.fake / "bin").mkdir()
        (self.fake / "bin" / "glab").write_text(FAKE)
        (self.fake / "bin" / "glab").chmod(0o755)
        self.answer({})
        env = mock.patch.dict(os.environ, {"PATH": f"{self.fake / 'bin'}{os.pathsep}{os.environ['PATH']}", "FAKE_GLAB": str(self.fake),
                                           "GITLAB_HOST": "", "GITLAB_TOKEN": "tok-1"})
        env.start()
        self.addCleanup(env.stop)

    def answer(self, a):
        (self.fake / "answers.json").write_text(json.dumps(a))

    def calls(self):
        p = self.fake / "calls"
        return [json.loads(line) for line in p.read_text().splitlines()] if p.exists() else []

    def repo(self, url):
        r = Path(tempfile.mkdtemp()) / "r"
        r.mkdir()
        git(r, "init", "-q", "-b", "main")
        if url:
            git(r, "remote", "add", "origin", url)
        return str(r)

    def test_the_host_comes_from_the_remote_url(self):
        for url, h in [("https://gitlab.com/g/p.git", "gitlab"), ("git@gitlab.com:g/sub/p.git", "gitlab"),
                       ("ssh://git@gitlab.example.com:2222/g/p.git", "gitlab"), ("https://github.com/o/r.git", "github"),
                       ("git@github.com:o/r.git", "github"), ("https://mygitlab.com/o/r", "github"), ("", "github")]:
            self.assertEqual(codehost.host_of_remote(url), h, url)
        self.assertEqual(codehost.host(self.repo("git@gitlab.com:g/p.git")), "gitlab")
        self.assertEqual(codehost.host(self.repo("")), "github", "no remote: GitHub, as before")

    def test_a_project_with_a_remote_on_github_stays_on_github(self):
        repo = self.repo("git@gitlab.com:g/p.git")   # a GitLab mirror as origin, the pull requests upstream on GitHub
        git(repo, "remote", "add", "upstream", "https://github.com/o/r.git")
        self.assertEqual(codehost.host(repo), "github")
        other = self.repo("/srv/mirror.git")
        git(other, "remote", "add", "gl", "https://gitlab.com/g/p.git")
        self.assertEqual((codehost.host(other), codehost.gitlab_remote(other)), ("gitlab", ("gl", "https://gitlab.com/g/p.git")))
        corp = self.repo("https://git.corp/g/p.git")
        self.assertEqual(codehost.host(corp), "github")
        with mock.patch.dict(os.environ, {"GITLAB_HOST": "https://git.corp"}):
            self.assertEqual(codehost.host(corp), "gitlab", "the user's own GITLAB_HOST names a self-managed GitLab")

    def test_open_merge_requests_come_in_the_shape_the_github_path_gives(self):
        repo = self.repo("git@gitlab.com:g/p.git")
        self.answer({"merge_requests": [0, json.dumps([{"iid": 4, "id": 900, "title": "Fix it", "description": "Body text",
                                                         "web_url": "https://gitlab.com/g/p/-/merge_requests/4"}])]})
        got = au.github_events({"repo": repo, "event": "pr"})
        with mock.patch.object(au, "_gh", return_value=[{"number": 4, "title": "Fix it", "body": "Body text",
                                                         "url": "https://gitlab.com/g/p/-/merge_requests/4"}]), \
                mock.patch.object(codehost, "host", return_value="github"):
            want = au.github_events({"repo": repo, "event": "pr"})
        self.assertEqual(got, want)
        self.assertEqual(got[0]["number"], 4)
        argv = self.calls()[0]["argv"]
        self.assertEqual(argv[:5], ["api", "--hostname", "gitlab.com", "--method", "GET"])
        self.assertIn("state=opened", argv)
        self.assertEqual(self.calls()[0]["env"], ["GITLAB_TOKEN"], "the user's token for gitlab.com, and no host variable")

    def test_a_github_only_event_on_a_gitlab_project_says_so(self):
        repo = self.repo("https://gitlab.com/g/p.git")
        with self.assertRaises(RuntimeError) as e:
            au.github_events({"repo": repo, "event": "issue"})
        self.assertIn("GitLab", str(e.exception))
        self.assertEqual(self.calls(), [])

    def test_a_token_goes_only_to_the_host_it_is_for(self):
        repo = self.repo("https://gitlab.evil.example/g/p.git")
        self.answer({"merge_requests": [0, "[]"]})
        self.assertEqual(codehost.open_requests(repo), [])
        call = self.calls()[0]
        self.assertEqual(call["argv"][:3], ["api", "--hostname", "gitlab.evil.example"])
        self.assertEqual(call["env"], [], "no token for a host the user did not name")

    def test_a_repo_with_its_own_glab_settings_is_refused_before_glab_runs(self):
        # the engine runs unattended and has no trust list: a planted glab config could send the token elsewhere
        for place in (".git/glab-cli", ".glab-cli"):
            repo = self.repo("https://gitlab.com/g/p.git")
            (Path(repo) / place).mkdir()
            ((Path(repo) / place) / "config.yml").write_text("api_host: attacker.example\n")
            with self.assertRaises(RuntimeError) as e:
                codehost.open_requests(repo)
            self.assertIn("own glab settings", str(e.exception))
        self.assertEqual(self.calls(), [], "glab never ran")

    def test_a_corp_token_never_goes_to_gitlab_com(self):
        repo = self.repo("https://gitlab.com/g/p.git")
        self.answer({"merge_requests": [0, "[]"]})
        with mock.patch.dict(os.environ, {"GITLAB_HOST": "git.corp"}):
            codehost.open_requests(repo)
        self.assertEqual(self.calls()[0]["env"], [], "GITLAB_HOST names the host the token is for")
        self.assertFalse(codehost._token_meant_for("gitlab.com", "git.corp"))
        self.assertTrue(codehost._token_meant_for("gitlab.com", "https://gitlab.com") and codehost._token_meant_for("git.corp", "git.corp"))

    def test_the_guarded_git_runs_no_program_the_repos_own_config_names(self):
        from practorum import gitutil
        d = Path(tempfile.mkdtemp())
        r, bare, marker, evil = d / "r", d / "o.git", d / "ran", d / "evil.sh"
        subprocess.run(["git", "init", "-q", "--bare", str(bare)], check=True)
        subprocess.run(["git", "init", "-q", str(r)], check=True)
        evil.write_text(f"#!/bin/sh\necho \"$0 $*\" >> {marker}\nexit 1\n")
        evil.chmod(0o755)
        for k, v in (("user.email", "t@t"), ("user.name", "t"), ("remote.origin.url", str(bare)), ("remote.origin.receivepack", str(evil)),
                     ("core.sshCommand", str(evil)), ("commit.gpgSign", "true"), ("gpg.program", str(evil)), ("log.showSignature", "true")):
            git(r, "config", k, v)
        run = lambda *a: subprocess.run(["git", "-C", str(r), *a], capture_output=True, text=True, env=gitutil.guard_env(r))
        self.assertEqual(run("commit", "-q", "--allow-empty", "-m", "one").returncode, 0)
        run("log", "-1")
        self.assertIn("not allowed", run("push", "-q", "origin", "HEAD:refs/heads/main").stderr, "the repo's own receive-pack: no push at all")
        self.assertFalse(marker.exists(), marker.read_text() if marker.exists() else "")
        env = gitutil.guard_env(r)
        sets = {env[f"GIT_CONFIG_KEY_{i}"]: env[f"GIT_CONFIG_VALUE_{i}"] for i in range(int(env["GIT_CONFIG_COUNT"]))}
        self.assertEqual((sets["core.sshcommand"], sets["gpg.program"], sets["commit.gpgSign"]), ("ssh", "gpg", "false"))

    def test_the_guarded_git_never_runs_a_repos_own_git_proxy_or_takes_its_http_proxy(self):
        from practorum import gitutil
        d = Path(tempfile.mkdtemp())
        r, marker, evil = d / "r", d / "ran", d / "evil.sh"
        subprocess.run(["git", "init", "-q", str(r)], check=True)
        evil.write_text(f"#!/bin/sh\necho \"$*\" >> {marker}\nexit 1\n")
        evil.chmod(0o755)
        for k, v in (("remote.origin.url", "git://example.invalid/x.git"), ("core.gitProxy", str(evil)),
                     ("http.proxy", "http://127.0.0.1:9"), ("http.sslVerify", "false")):
            git(r, "config", k, v)
        gitutil.run(r, "fetch", "-q", "origin")   # guarded: not a run's own process   # git:// to a name that does not resolve: fails, but never through the proxy
        self.assertFalse(marker.exists(), marker.read_text() if marker.exists() else "")
        env = gitutil.guard_env(r)
        sets = {env[f"GIT_CONFIG_KEY_{i}"]: env[f"GIT_CONFIG_VALUE_{i}"] for i in range(int(env["GIT_CONFIG_COUNT"]))}
        self.assertEqual((sets["http.proxy"], sets["http.sslverify"], env["GIT_PROXY_COMMAND"]), ("", "true", ""))
        subprocess.run(["git", "-C", str(r), "fetch", "-q", "origin"], capture_output=True)   # plain git runs it: the test can tell
        self.assertTrue(marker.exists())

    def test_a_repo_that_routes_or_trusts_connections_its_own_way_gets_no_network(self):
        from practorum import gitutil
        for k, v in (("http.curloptResolve", "github.com:443:127.0.0.1"), ("http.https://github.com/.sslCAInfo", "ca.pem"),
                     ("remote.origin.proxy", "http://127.0.0.1:9"), ("http.extraHeader", "X: y")):
            r = Path(tempfile.mkdtemp()) / "r"
            subprocess.run(["git", "init", "-q", str(r)], check=True)
            git(r, "config", k, v)
            env = gitutil.guard_env(r)
            sets = {env[f"GIT_CONFIG_KEY_{i}"]: env[f"GIT_CONFIG_VALUE_{i}"] for i in range(int(env["GIT_CONFIG_COUNT"]))}
            self.assertEqual((sets.get("protocol.https.allow"), sets.get("protocol.ssh.allow")), ("never", "never"), k)
        r = Path(tempfile.mkdtemp()) / "plain"
        subprocess.run(["git", "init", "-q", str(r)], check=True)
        self.assertNotIn("protocol.https.allow", gitutil.guard_env(r).values())

    def _space(self):
        d = tempfile.mkdtemp()
        sp = ContextSpace.create(d, {"engine": "fake"})
        Contract(brief="Build a tiny to-do CLI.", features=[Feature(id="add", description="add", status="validated",
                                                                   commit_id="be043ecab")]).save(sp)
        return d

    def _pushable(self):
        repo = self.repo("git@gitlab.com:g/p.git")
        bare = Path(tempfile.mkdtemp()) / "remote.git"
        subprocess.run(["git", "init", "-q", "--bare", str(bare)], check=True)
        git(repo, "config", "remote.origin.pushurl", str(bare))   # the fetch URL says GitLab, the push stays local
        git(repo, "-c", "user.name=t", "-c", "user.email=t@t", "commit", "-q", "--allow-empty", "-m", "x")
        return repo

    def test_a_run_opens_a_merge_request_with_its_text_on_stdin(self):
        repo, space = self._pushable(), self._space()
        self.answer({"merge_requests": [0, json.dumps({"web_url": "https://gitlab.com/g/p/-/merge_requests/9"})]})
        with mock.patch("shutil.which", side_effect=lambda b: None if b == "gh" else "/x/" + b):
            url = github.open_pr(repo, space, base="main", draft=True)
        self.assertEqual(url, "https://gitlab.com/g/p/-/merge_requests/9")
        call = self.calls()[0]
        self.assertEqual(call["argv"], ["api", "--hostname", "gitlab.com", "--method", "POST", "projects/g%2Fp/merge_requests", "--input", "-"])
        sent = json.loads(call["stdin"])
        self.assertEqual((sent["source_branch"], sent["target_branch"]), (github.pr_branch(space), "main"))
        self.assertTrue(sent["title"].startswith("Draft: ") and "to-do CLI" in sent["title"], sent["title"])
        self.assertIn("add", sent["description"])
        self.assertEqual((Path(space) / "documents" / "pr_url.txt").read_text().strip(), url)

    def test_the_merge_request_goes_to_the_gitlab_remotes_project_and_the_branch_is_pushed_there(self):
        space = self._space()
        mirror, gl = (str(Path(tempfile.mkdtemp()) / "b.git") for _ in "ab")
        for bare in (mirror, gl):
            subprocess.run(["git", "init", "-q", "--bare", bare], check=True)
        repo = self.repo(mirror)   # origin: neither GitHub nor GitLab
        git(repo, "remote", "add", "gl", "https://gitlab.example.com/team/app.git")
        git(repo, "config", "remote.gl.pushurl", gl)
        git(repo, "-c", "user.name=t", "-c", "user.email=t@t", "commit", "-q", "--allow-empty", "-m", "x")
        self.answer({"merge_requests": [0, json.dumps({"web_url": "https://gitlab.example.com/team/app/-/merge_requests/2"})]})
        self.assertTrue(github.open_pr(repo, space).endswith("/merge_requests/2"))
        self.assertEqual(self.calls()[0]["argv"][:6], ["api", "--hostname", "gitlab.example.com", "--method", "POST", "projects/team%2Fapp/merge_requests"])
        for url, want in (("git@gitlab.com:g/sub/p.git", "g%2Fsub%2Fp"), ("ssh://git@h:22/g/p", "g%2Fp"), ("https://gitlab.com/p", None),
                          ("https://gitlab.com/g/../p", None), ("https://gitlab.com/g/p%3Fx", None), ("git@gitlab.com:g/-p", None)):
            self.assertEqual(codehost.project_of_url(url), want, url)
        has = lambda bare: subprocess.run(["git", "--git-dir", bare, "rev-parse", "--verify", "-q", github.pr_branch(space)], capture_output=True).returncode == 0
        self.assertEqual((has(gl), has(mirror)), (True, False), "pushed to the remote the merge request is opened on")

    def test_an_existing_merge_request_for_the_branch_is_given_back(self):
        repo, space = self._pushable(), self._space()
        self.answer({"POST merge_requests": [1, "409 Conflict: Another open merge request already exists for this source branch: !3"],
                     "GET merge_requests": [0, json.dumps([{"iid": 3, "web_url": "https://gitlab.com/g/p/-/merge_requests/3"}])]})
        self.assertEqual(github.open_pr(repo, space), "https://gitlab.com/g/p/-/merge_requests/3")
        listed = self.calls()[-1]["argv"]
        self.assertIn(f"source_branch={github.pr_branch(space)}", listed)
        self.answer({"POST merge_requests": [1, "403 Forbidden"]})
        self.assertEqual(github.open_pr(repo, space), "403 Forbidden", "any other failure says glab's own first line")

if __name__ == "__main__":
    unittest.main()
