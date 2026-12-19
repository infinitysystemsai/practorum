# Test fixture for oauth.rs: a fake MCP server with its own OAuth authorization server, on 127.0.0.1.
# Prints its port, then serves: protected-resource metadata (/mcp names it in its 401; /plain/mcp
# only at the path-aware well-known URI; /open/mcp has none), authorization-server metadata at
# /.well-known/oauth-authorization-server/auth, registration, authorize (redirects with code, state
# and iss), token (authorization_code checks the PKCE verifier; refresh_token rotates) and MCP.
import base64, hashlib, json, urllib.parse
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

state = {"n": 1}


class H(BaseHTTPRequestHandler):
    def log_message(self, *a):
        pass

    def send(self, code, body=b"", headers=()):
        self.send_response(code)
        for k, v in headers:
            self.send_header(k, v)
        if not isinstance(body, bytes):
            body = json.dumps(body).encode()
            self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def base(self):
        return "http://127.0.0.1:%d" % self.server.server_address[1]

    def do_GET(self):
        u, b = urllib.parse.urlsplit(self.path), self.base()
        q = dict(urllib.parse.parse_qsl(u.query))
        if u.path == "/.well-known/oauth-protected-resource/mcp":
            return self.send(200, {"resource": b + "/mcp", "authorization_servers": [b + "/auth"], "scopes_supported": ["read"]})
        if u.path == "/.well-known/oauth-protected-resource/plain/mcp":
            return self.send(200, {"resource": b + "/plain/mcp", "authorization_servers": [b + "/auth"]})
        if u.path == "/.well-known/oauth-authorization-server/auth":
            return self.send(200, {"issuer": b + "/auth", "authorization_endpoint": b + "/auth/authorize",
                                   "token_endpoint": b + "/auth/token", "registration_endpoint": b + "/auth/register",
                                   "code_challenge_methods_supported": ["S256"],
                                   "authorization_response_iss_parameter_supported": True})
        if u.path == "/auth/authorize":
            ok = (q.get("client_id") == "cid-1" and q.get("redirect_uri") == state.get("redirect")
                  and q.get("response_type") == "code" and q.get("code_challenge_method") == "S256"
                  and q.get("resource", "").startswith(b) and q.get("state") and q.get("code_challenge"))
            if not ok:
                return self.send(400, b"bad authorize request")
            state["challenge"] = q["code_challenge"]
            loc = q["redirect_uri"] + "?" + urllib.parse.urlencode({"code": "code-1", "state": q["state"], "iss": b + "/auth"})
            return self.send(302, b"", [("Location", loc)])
        self.send(404)

    def do_POST(self):
        raw = self.rfile.read(int(self.headers.get("Content-Length", 0)))
        path = urllib.parse.urlsplit(self.path).path
        if path == "/auth/register":
            m = json.loads(raw)
            if (m.get("token_endpoint_auth_method") != "none" or len(m.get("redirect_uris", [])) != 1
                    or "refresh_token" not in m.get("grant_types", [])):
                return self.send(400, {"error": "invalid_client_metadata"})
            state["redirect"] = m["redirect_uris"][0]
            return self.send(201, {"client_id": "cid-1", "redirect_uris": m["redirect_uris"]})
        if path == "/auth/token":
            f = dict(urllib.parse.parse_qsl(raw.decode()))
            if f.get("client_id") != "cid-1" or not f.get("resource"):
                return self.send(400, {"error": "invalid_request"})
            if f.get("grant_type") == "authorization_code":
                v = base64.urlsafe_b64encode(hashlib.sha256(f.get("code_verifier", "").encode()).digest()).rstrip(b"=").decode()
                if f.get("code") != "code-1" or v != state.get("challenge") or f.get("redirect_uri") != state.get("redirect"):
                    return self.send(400, {"error": "invalid_grant"})
            elif f.get("grant_type") != "refresh_token" or f.get("refresh_token") != state.get("refresh"):
                return self.send(400, {"error": "invalid_grant"})
            n = state["n"]
            state.update(n=n + 1, access="acc-%d" % n, refresh="ref-%d" % n)
            return self.send(200, {"access_token": state["access"], "token_type": "Bearer", "expires_in": 3600,
                                   "refresh_token": state["refresh"]})
        if path in ("/mcp", "/plain/mcp"):
            if not state.get("access") or self.headers.get("Authorization") != "Bearer " + state["access"]:
                meta = ' resource_metadata="%s/.well-known/oauth-protected-resource/mcp",' % self.base() if path == "/mcp" else ""
                return self.send(401, b"", [("WWW-Authenticate", 'Bearer%s scope="read"' % meta)])
            m = json.loads(raw)
            if "id" not in m:
                return self.send(202)
            result = {"tools": [{"name": "whoami_" + state["access"]}]} if m.get("method") == "tools/list" else {}
            return self.send(200, {"jsonrpc": "2.0", "id": m["id"], "result": result})
        if path == "/open/mcp":
            return self.send(200, {"jsonrpc": "2.0", "id": 1, "result": {}})
        self.send(404)


s = ThreadingHTTPServer(("127.0.0.1", 0), H)
print(s.server_address[1], flush=True)
s.serve_forever()
