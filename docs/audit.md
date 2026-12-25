# Audit export

With the Enterprise plan, a company gets a line about who did what in Practorum. The lines come from two places, in one format:

| | From the server | From the computers |
|---|---|---|
| About | sign-ins, members, roles, rules, sign-in settings, cloud triggers, the plan | runs, plans, merges, access levels, what a rule stopped |
| Turned on by | the plan | `AuditAddress` in the [managed settings](managed-settings.md) |
| Kept | 400 days, then deleted | until the address took them |
| Where you get them | a download, and an address of yours | an address of yours only: they never pass Practorum's server |

No line has a prompt, code, a file name, the text of a command, or a secret in it.

## A line

One line is one JSON object, sent by itself in a `POST` with `Content-Type: application/json`.

| Field | |
|---|---|
| `v` | The version of this format: `1`. New fields and new `what` may come without a new version. |
| `id` | `aud_` and 32 hex digits. A line that is sent again has the same one, so drop doubles by it. |
| `timestamp` | When it happened, in UTC: `2026-12-24T21:05:00Z`, with or without parts of a second. |
| `from` | `server` or `computer` |
| `org` | The id of the team; empty from a computer. |
| `who` | Who did it: a GitHub name or a work email. From a computer: the account signed in to the app there, or the computer's user when nobody is. `Stripe` for a change of the plan, `SCIM` for what your company's sign-in provider did, `Practorum` for what the server did by itself. |
| `who_id` | The id of the account, which stays when the name changes. Empty without one. |
| `computer` | `user@computer name`; empty from the server. |
| `what` | What happened: see below. |
| `on` | What it happened to: a member, a domain, a repo as `host/owner/name`, the name of a rule. |
| `result` | `ok`, `refused`, `failed` or `waiting` |
| `details` | More fields, by `what`. |

```json
{"v":1,"id":"aud_5e0c…","timestamp":"2026-12-24T21:05:00Z","from":"computer","org":"","who":"ana","who_id":"acc_1","computer":"ana@mbp-12","what":"plan.approved","on":"github.com/acme/app","result":"ok","details":{"run":"run-1798146300","from":"phone"}}
```

## Lines of the server

| `what` | When | `on` | `details` |
|---|---|---|---|
| `sign_in` | Somebody signed in. `refused`: a [company sign-in](enterprise.md) was refused | | `with` (`github`, `company`, on [your own server](self-hosting.md) also `owner_code`), `client`; refused: `why`, sometimes `note` |
| `phones.signed_out` | A member signed out all of their phones | | |
| `member.invited`, `member.declined` | An invite, and a no to it | the GitHub name | |
| `member.joined`, `member.left` | Somebody came in, or went by themselves | the member | |
| `member.removed` | The owner or an admin took a member, or an invite (`invite`), away | the member | `invite` |
| `member.let_in` | A removed member may come back | the member | |
| `member.role_changed` | By the owner, or by the group `Practorum Admins` of your provider (`who` is `SCIM`) | the member | `role` |
| `rules.changed` | The [rules for runs](teams.md#rules-for-runs) | | `fields` that changed, `version`, `budget_usd`, `merge_approval`, `other_vendor`, and how many `checks` |
| `library.changed` | The address of the shared library | the address | |
| `company_sign_in.changed`, `.removed`, `.domain_proven` | The settings of the company sign-in | the domain | `fields` that changed, `issuer`, `company_only` |
| `scim.turned_on`, `scim.token_replaced`, `scim.turned_off` | [SCIM](enterprise.md#people-added-and-removed-by-your-provider-scim), by the owner. A change of the domain, issuer or client ID turns it off too: that is only the line `company_sign_in.changed` or `.removed` | | `seats_ended`: people who must sign in again, as their id at the provider was not known |
| `scim.person_added`, `scim.person_removed` | Your provider added a person, or deleted one | the user name there | `external_id`; added: `active` |
| `scim.person_switched_off`, `scim.person_switched_on` | Your provider ended a person's access, or gave it back | the user name there | `external_id` |
| `trigger.made`, `trigger.secret_changed`, `trigger.removed` | A cloud trigger of a member | its id | `source` |
| `plan.changed` | | | what changed: the state, the plan, the seats, or the features `added` and `removed` |
| `audit.address_changed`, `audit.address_removed` | Where these lines go | the host name | changed: `fields` (`address`, `header`) |
| `audit.downloaded` | Somebody downloaded lines: one for each 1,000 of them | | `from`, `to`, `format`, `lines` |
| `audit.lines_skipped` | Too many lines waited for the address | | `count` |
| `audit.refusals_left_out` | Refused sign-ins that were not written | | `why`, `count` |

A sync of your provider that changes nothing writes no line, and neither does a new name or email. A sign-in of somebody whom your provider did not send is a
refused `sign_in` with `why`: `scim_missing`.

Anybody can cause refused sign-ins, so at most 100 an hour are written for each reason (`why`): a flood of one kind hides no other. The last one says so (`more`),
and within about an hour `audit.refusals_left_out` counts the ones that were not written.

### Download

**Settings → Account → Audit export**, for the owner and the admins: choose the days, then **JSONL** or **CSV**. The file lands in Downloads. In a CSV a
cell that a spreadsheet would run as a formula has a `'` in front.

### Send them on

In the same place, the team's owner writes an address and, if it needs one, a header as `Name: value`; admins see where the lines go. The address must be https on port 443 with a public host name;
[your own server](self-hosting.md#hosts-inside-your-network) also sends to the hosts that you allow there. A redirect is not followed. The header is kept encrypted, opens only for the address it was given for, and is never shown again.

- **Save and send a line** sends the line about this change at once, so you see if it works. Lines from before that stay for the download.
- The lines go one at a time, the oldest first. When the address does not answer with a 2xx, the same line is tried again after a minute, then at growing
  intervals of up to an hour. The settings say when the address last took a line, what went wrong and how many wait.
- At most 10,000 lines wait. Past that the oldest are not sent any more: `audit.lines_skipped` says how many, and the download still has them.
- When the owner changes the address or the header, or stops sending, the old address gets the line about it at once, with its old header and before anything that
  waits. When it does not take that line, it is tried again for 7 days, for up to 5 old addresses. Until then its header is kept. The line is in the download too.

## Lines of the computers

Set `AuditAddress`, and `AuditHeader` if you need one, in the [managed settings](managed-settings.md). They need no account and no network to be written. They count for the app, for `prac` in
a terminal, for automations while the app is closed, and inside WSL.

| `what` | When | `on` | `details` |
|---|---|---|---|
| `run.started` | A run starts, or goes on (`again`) | the repo | `run`, `again`, `builder` and `reviewer` (`agent`, `vendor`), `sandbox`, `merge_approval`, `automation`, `team_rules` (their version) |
| `run.ended` | `ok`; `failed`; `waiting` for a yes of the user | the repo | `run`, `usd`; failed: `why` (`failed`, `rule`, `budget`, `git`, `interrupted`, `error`) |
| `plan.approved`, `plan.rejected` | The user answered a plan | the repo | `run`, `from` (`app`, `phone`, `terminal`); rejected: `changes_asked` |
| `merge` | A change landed in the user's branch | the repo | see below |
| `merge.rejected` | The user sent a finished change back | the repo | `run`, `commit`, `from` |
| `agent.level` | The first turn of a chat, and each change of its level | the agent | `level` (`off`, `low`, `medium`, `high`, `full`), `vendor` |
| `rule.stopped` | A rule of the team, or a managed setting, stopped something | the rule or the key | of a run: `run`, `repo`, `team`, `team_rules`; of an agent: `agent`; of an access level that was too high: `highest` (the one you allow), in a chat also `asked`. Never which command failed |
| `audit.lines_lost` | Too many lines waited here, or the computer went off while it wrote one | | `count` |

`rule.stopped` names a managed setting (`AllowedAgents`, `HighestAccessLevel`, `DisableModelSources`, `DisableConnectors`) or a rule of the team: `checks` (a check of the team
failed, or the user has not accepted it), `other_vendor`, `budget_usd`, or `team_rules` when the rules were missing, damaged or too old. What the app's own screens do not
even offer makes no line.

The `details` of a `merge`:

| Field | |
|---|---|
| `run`, `part` | The run, and which part of its plan, counted from 1 |
| `commit`, `head` | The commit of the change, and where the branch stood after the merge |
| `checks`, `checks_count` | Each check: `kind`, `team` (a check of the team's rules), `result`. At most 50; the count is of all |
| `builder`, `reviewer` | `agent` and `vendor`; the reviewer's `result`. `null` without a reviewer |
| `approved`, `approved_from` | Whether the user said yes to this very merge, and where. `false`: nobody was asked |
| `commands_approved` | Whether the user approved the plan's check commands |
| `team`, `team_rules` | The team whose rules applied, and their version |
| `record` | The signed [merge record](safety.md#merge-record): `sha256` of its text, `signature`, and the fingerprint of the `key`. `null` when none was written |

A run's name is left out when somebody gave its folder a name of their own, and a repo without a remote address is empty: both could say more than you should get.

### Waiting and sending

Each line is written to `~/.practorum/audit` first, and the run goes on at once: nothing waits for the network. A process of its own sends the lines, the
oldest first, and deletes each one that the address took with a 2xx. When the address does not answer it tries again after 2 seconds, 10 seconds, 1, 5 and 10
minutes; after that the next line, the next `prac` command, or the app (every 10 minutes while it is open) tries again. A line that is sent
again has the same `id`.

**10,000 lines may wait.** When the queue is full, new lines are **not kept**: they are counted, and `audit.lines_lost` says how many once the address takes
lines again. The lines from before stay, because they say how it began. A run is never stopped for it.
A line that the address refuses is sent again and keeps back the ones after it, because a wrong token or index refuses all of them: the error stands in Diagnostics.

**Settings → Diagnostics** shows how many lines wait, when the last one was sent and the last error, where these settings are on. With a wrong `AuditAddress` or `AuditHeader` the lines are
written and wait until an administrator corrected it.

The header is given to the sending process on its standard input. It is in no argument, environment, log or record. In the [sandbox](safety.md#sandbox)
an agent or a build can read neither the lines, nor write or delete one, nor read the managed settings that hold the header.

## What this proves, and what it does not

- **A user can stop or change the lines of their own computer.** Practorum runs as the user, its engine is open source, and the lines wait in a folder of
  the user. Somebody who wants to can delete one, write a false one with the header (which the computer must hold), or work with a changed copy. The
  lines tell you what happens in normal use. They are not proof against the person at the computer. Missing lines are a sign: a run that
  started and never ended, or a computer that is quiet.
- **An agent outside the sandbox can do what the user can.** That is a chat with full access, and an agent that brings its own sandbox. Limit it with `HighestAccessLevel`.
- **A run that is killed** (power, `kill -9`) has no `run.ended`.
- **The signature of a merge record** proves that the holder of that computer's key signed this very text, and that nobody changed it after. Compare the `sha256` with the
  `merges.jsonl` of the run, and check that file with `prac verify`. It does not prove that the text is true, that the checks were good, or who sat at the computer: the key lies in
  the user's own files. Keep the first fingerprint you see of each computer; a new one means a new key.
- **The lines of the server** are certain in another way: nobody in your team can change or delete them, the owner included. Whoever holds the owner's
  account can turn off sending; the last line to the old address says so.
- **The clock** of a computer's line is the one of that computer.

## Examples

Use a token that may only write: everybody who uses a managed computer can read the one in its settings.

### Splunk (HTTP Event Collector, raw)

Make a token under Settings → Data inputs → HTTP Event Collector, with source type `_json` and **indexer acknowledgment off** (Practorum does not ask for the receipts).

```
Address: https://http-inputs-<your-host>.splunkcloud.com/services/collector/raw
Header:  Authorization: Splunk <token>
```

For an address that ends in `/services/collector/raw`, Practorum also sends the channel that Splunk asks for there (`X-Splunk-Request-Channel`). Splunk Enterprise and free trials
of Splunk Cloud listen on port 8088: that works in `AuditAddress`, but our server sends only to port 443.
[Splunk's documentation](https://help.splunk.com/en/splunk-enterprise/get-started/get-data-in/9.4/get-data-with-http-event-collector/format-events-for-http-event-collector)

### Datadog

```
Address: https://http-intake.logs.datadoghq.com/api/v2/logs
Header:  DD-API-KEY: <API key>
```

Use the host of your own site, such as `http-intake.logs.datadoghq.eu`. Datadog answers 202 when it took a line to work on it, which is not yet a promise that it kept it. It takes the
`timestamp` of a line up to 18 hours back; an older line that waited longer gets the time of its arrival, so trust the `timestamp` in the line.
[Datadog's documentation](https://docs.datadoghq.com/api/latest/logs/#send-logs)

### Anything else

Any https address that takes a `POST` with a JSON body and answers 2xx **after** it kept the line. Answer again with 2xx when you see an `id` for the second time.

```
Address: https://audit.example.com/practorum
Header:  Authorization: Bearer <token>
```

Microsoft Sentinel takes no such line directly: put a log collector of your own, such as Logstash, Fluent Bit or Vector, between them.

## Not tried yet

Tested against receivers of the tests' own. Not tried: a real Splunk, Datadog or Sentinel account, the lines on a real computer with Jamf, Intune or Group Policy settings, and WSL. The
examples come from the public documentation of each. Behind a proxy that opens https with a certificate of the company, Python may not know that certificate; `SSL_CERT_FILE` names one for it.
