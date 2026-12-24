# Your own server

A company can run Practorum's server itself: accounts, company sign-in, the relay with the phone page, sync, cloud triggers, the team's rules and the
audit export. It is one Docker image that runs the same code as `api.practorum.com`, and everything it keeps is in one folder. It
needs a licence from Practorum; there is no billing in it and it does not contact us.

- [What you need](#what-you-need)
- [Install](#install)
- [First sign-in](#first-sign-in)
- [Your people's computers](#your-peoples-computers)
- [All settings](#all-settings)
- [Backup and restore](#backup-and-restore)
- [Updates](#updates)
- [Licence](#licence)
- [When something is wrong](#when-something-is-wrong)
- [What leaves your network](#what-leaves-your-network)
- [Limits](#limits)

## What you need

- A Linux machine (amd64 or arm64) with Docker. The server uses about 200 MB of memory when idle; give it 1 GB and one processor.
- **A folder on a disk of that machine.** No network share (NFS, SMB): the databases need its file locks.
- A name for it, such as `practorum.example.com`, and a proxy with a TLS certificate for that name. The server speaks http and must not be
  open to the network without the proxy.
- The image and a licence file, both from us.
- An OpenID Connect provider for the [company sign-in](enterprise.md#company-sign-in-sso).

The server must be reachable from the computers and phones of your people. Your provider's SCIM, and cloud triggers from GitHub, Linear or Slack,
also call it, so with those services in the cloud it must be reachable from the internet. If only your network reaches it, everything else works.

## Install

```sh
sudo mkdir -p /srv/practorum/config && cd /srv/practorum
sudo install -d -m 700 -o 65532 -g 65532 data      # the user of the image
sudo cp /path/to/licence config/licence            # readable for that user: chmod 644
```

`/srv/practorum/compose.yaml`, with your name in place of `practorum.example.com`:

```yaml
services:
  server:
    image: <the image address you got from us>:1.0.0
    restart: unless-stopped
    read_only: true
    cap_drop: [ALL]
    security_opt: [no-new-privileges:true]
    stop_grace_period: 20s
    volumes:
      - ./data:/data
      - ./config:/config:ro
    environment:
      PRACTORUM_URL: https://practorum.example.com
      PRACTORUM_TRUSTED_PROXIES: 172.30.77.0/24   # the network below: the proxy is in it
    networks: [practorum]
    logging: { driver: json-file, options: { max-size: 10m, max-file: "5" } }

  caddy:
    image: caddy:2.11-alpine
    restart: unless-stopped
    ports: ["443:443", "80:80"]
    volumes:
      - ./Caddyfile:/etc/caddy/Caddyfile:ro
      - ./caddy:/data
    networks: [practorum]

networks:
  practorum:
    ipam: { config: [{ subnet: 172.30.77.0/24 }] }
```

`/srv/practorum/Caddyfile`:

```
practorum.example.com {
  reverse_proxy server:8080
}
```

Caddy gets a public certificate by itself when the name is reachable from the internet. With a certificate of your own, mount it and add
`tls /certs/cert.pem /certs/key.pem`.

```sh
sudo docker compose up -d
sudo docker compose logs server
```

The log ends with `Practorum server … is ready`, the **ServerKey**, and a setup code.

### nginx, or another proxy

Take the `caddy` service out and add `ports: ["127.0.0.1:8080:8080"]` to `server`. Keep the `127.0.0.1`: whoever reaches the port without the proxy
could give any address as their own. The trusted network stays the same, since the proxy's requests come from its gateway.

```nginx
map $http_upgrade $connection_upgrade { default upgrade; '' close; }

server {
  listen 443 ssl;
  server_name practorum.example.com;
  ssl_certificate     /etc/ssl/practorum.pem;
  ssl_certificate_key /etc/ssl/practorum.key;
  client_max_body_size 2m;

  location / {
    proxy_pass http://127.0.0.1:8080;
    proxy_http_version 1.1;
    proxy_set_header Host $http_host;
    proxy_set_header X-Forwarded-For $proxy_add_x_forwarded_for;
    proxy_set_header Upgrade $http_upgrade;             # the relay is a WebSocket
    proxy_set_header Connection $connection_upgrade;
    proxy_read_timeout 1h;
  }
}
```

Any proxy must do three things: pass the `Host` header on, add the client's address at the right end of `X-Forwarded-For`, and let WebSockets through. The server
uses `X-Forwarded-For` only from the addresses in `PRACTORUM_TRUSTED_PROXIES`, for its limits on sign-ins and calls. If a load balancer stands before
your proxy, name both, and let the proxy add to the header instead of replacing it.

## First sign-in

The server has one team, and whoever uses the setup code owns it. A stranger who finds the server first can do nothing without the code.

1. On your own computer, set only `ServerAddress` and `ServerKey` of the [managed settings](managed-settings.md). Without
   `RequireCompanySignIn`: the owner is not a company account.
2. Open Practorum → Settings → Account → **Other ways to sign in**. Your browser opens a page of your server. Enter the setup code from the log. It
   counts once and for a day; after that, a restart logs a new one, for as long as there is no owner.
3. Set up the [company sign-in](enterprise.md#set-it-up). Your domain needs no DNS record here. If your provider is inside
   your network, name its host in `PRACTORUM_ALLOWED_HOSTS` first.
4. Turn on **Only company sign-in** if you use GitHub sign-in too.

The owner takes one seat, and is called `owner@practorum.example.com`.

**When the company sign-in is broken,** or the owner's computer is gone: make a code on the server and enter it on the same page.

```sh
sudo docker compose exec server practorum owner-code
```

It counts once, for 15 minutes, and signs the owner out everywhere else. Whoever can run this command can own the team, so guard the machine accordingly.

## Your people's computers

Roll out these [managed settings](managed-settings.md) with Jamf, Intune, Group Policy or Ansible:

| Key | Value |
|---|---|
| `ServerAddress` | `https://practorum.example.com` |
| `ServerKey` | what `sudo docker compose exec server practorum public-key` says |
| `CompanyDomain` | the part of your work emails after the @ |
| `RequireCompanySignIn` | `true`, on every computer but the owner's |
| `DisableUpdates` | `true` if the app must not look for updates at GitHub |

A certificate from your company's own CA must be trusted by the computers and phones themselves. On phones, people open `https://practorum.example.com`.

## All settings

They come from the environment, or from a file `/config/practorum.env` with a line `NAME=value` for each; the environment goes first. The server does not
start with a name or a value that it does not know, and says which. A change counts after `docker compose up -d`, one in a file after `docker compose restart server`.

| Name | |
|---|---|
| `PRACTORUM_URL` | The address that people use, with https and no path. Needed. |
| `PRACTORUM_PHONE_URL` | Another name for the phone page, if you want one. It must lead to the same server. |
| `PRACTORUM_TRUSTED_PROXIES` | Addresses or networks of your proxies, such as `172.30.77.0/24`. Without it all people share one limit, and the log says so. |
| `PRACTORUM_ALLOWED_HOSTS` | Hosts inside your network that the server may ask: your sign-in provider, or the receiver of the audit export. `idp.corp.example, siem.corp.example:8443`. See [below](#hosts-inside-your-network). |
| `PRACTORUM_CA_FILE` | The certificate (PEM) of your own CA, if those hosts use one. Such as `/config/ca.pem`. |
| `PRACTORUM_PUSH` | `on`: notifications on phones. They go through the push services of Google, Apple or Mozilla, encrypted. Off by itself. |
| `PRACTORUM_GITHUB_CLIENT_ID`, `PRACTORUM_GITHUB_CLIENT_SECRET` | An OAuth app of your own at GitHub, with the callback `https://practorum.example.com/v1/auth/github/callback`. Then the owner can invite people by their GitHub name. Without it there is no GitHub sign-in. |
| `PRACTORUM_LICENCE_FILE` | Where the licence is, if not `/config/licence`. |

A file with the GitHub secret should belong to user 65532 with mode 600.

### Hosts inside your network

The owner and admins can type addresses that the server then calls. So that nobody can use it to look around in your network, it connects only to public
addresses, over https, on port 443, and it checks the address that a name leads to at each connection. `PRACTORUM_ALLOWED_HOSTS` opens single hosts, each with
its port. Name no host there that would do harm when it gets a request.

## Backup and restore

Everything is in `data`: the databases, and `keys.json` with the server's secrets. **Keep the backup like a password.** Whoever has it can sign as your server.

```sh
cd /srv/practorum
sudo docker compose stop server
sudo cp -a data /backup/practorum-$(date +%F)
sudo docker compose start server
```

The stop takes a second, and the apps connect again by themselves. Do not copy the folder while the server runs, since the copy could be torn. A snapshot of the
whole disk or volume (LVM, ZFS, your cloud) is fine without a stop: it is like a power cut, which the databases survive.

To restore, stop the server, put the copy in place of `data` with `cp -a` (the owner of the files must stay 65532), and start it. On another machine take
`config` and `compose.yaml` along, and lead the name there. What happened after the backup is gone; computers that sync say so in Settings → Account, and how to go on.
Without `keys.json` the server refuses to start with the data.

## Updates

1. Make a backup.
2. Change the version in `compose.yaml`, then `sudo docker compose up -d`.

New versions can change the databases at their first start. Each step is done whole or not at all, so a power cut there does no harm: start it again. After
such a change an older image refuses the data and says so. To go back, restore the backup.

## Licence

The licence says for which company, how many seats, which features, and from when until when. Put the file at `config/licence` and restart the server. The owner and the admins see it in
Settings → Account; so does `docker compose exec server practorum status`.

- After its last day everything works for 14 more days, and the log and the owner's settings say so.
- Then the paid parts close: relay, sync, triggers, company sign-in and the team's features. **No data is deleted**, and with a new licence everything is there again.
- With fewer seats than people, those who came last get nothing until there is room.
- If the clock of the machine is set back, the paid parts close until it is right.

## When something is wrong

```sh
sudo docker compose ps              # healthy?
sudo docker compose logs server     # the last lines say what is wrong, and what to do
sudo docker compose exec server practorum status
```

| What you see | What to do |
|---|---|
| `Cannot use /data`, `cannot write to /data` | The folder must belong to user 65532, be on a disk of this machine, and have free space. |
| `Another Practorum server uses /data` | A second container runs on the same folder. Stop one. |
| `This is the server of …` (status 421) | The proxy does not pass the `Host` header on, or `PRACTORUM_URL` has another name. |
| `sends X-Forwarded-For and is not in PRACTORUM_TRUSTED_PROXIES` | Add the address of your proxy that the line names. |
| `Did not connect to …` | The server may not or cannot reach that host. The line says why, and which setting helps. |
| `The data is newer than this image` | Start the newer version again, or restore the backup from before the update. |
| The app says that it does not know the server's plan | `ServerKey` on the computer is not what `practorum public-key` says. |

If the server stops answering itself, it ends after about two minutes, and Docker starts it again. The log has no requests in it, since the addresses of cloud triggers are secrets.

## What leaves your network

**From the server**, only what you turn on: https calls to your sign-in provider, to the receiver of the audit export, to the push services (`PRACTORUM_PUSH`), and to
GitHub (with your OAuth app). It never contacts Practorum: no usage counts, no licence check, no updates. It goes out directly and knows no outgoing proxy.

**From the computers**, as without a server of your own: the agents talk to their model providers, the app looks for updates at GitHub unless `DisableUpdates` is set, and
connectors, repositories and what the agents open go where they go. Runs and code stay on the computers.

What the server keeps: people and their emails, sessions (only hashes), the team's rules, the audit lines, and events of cloud triggers until a computer takes them. Sync data
is encrypted on the computers, and the server cannot read it. What the relay passes to phones (titles of runs, plans, questions) can be read by the server while it passes.

## Limits

- One machine and one container. There is no second one that takes over: when the machine is down, people cannot sign in or use the relay, sync and triggers. Runs on
  the computers go on, and the plan counts there for 7 days without the server.
- One team for each server. Two companies need two.
- No email notifications.
- The server is built on workerd and Miniflare, the open source runtime of Cloudflare Workers. Their makers call the way it keeps data on a disk experimental: they may change the format. So each image has
  fixed versions of both.
- Tested on one machine with Docker: the first start, sign-in with a provider made for the test, relay, phone page, sync, triggers and audit lines, behind Caddy and nginx,
  with `kill -9` during writes and migrations, and a restored backup. **Not tried:** a real power cut, Kubernetes, Podman, a real Okta or Entra ID, and many hundreds of people at once.
