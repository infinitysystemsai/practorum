# Teams

What the Team plan adds, all in **Settings → Account**. None of it shows without the plan, and everything else works the same.

## Members and roles

| | Owner | Admin | Member |
|---|---|---|---|
| See the members and the seats | yes | yes | yes |
| Invite by GitHub user name | yes | yes | no |
| Remove a person | anybody else | members only | no |
| Change roles, pay, change the number of seats | yes | no | no |
| Leave the team | no | yes | yes |

An invite sends no message. It counts once that person signs in to the app with that GitHub account, and it follows the account, not the
name: somebody who takes over the name later gets nothing. A person who was removed loses the Team plan at the server at once. Their app
notices at its next refresh: at launch, every 6 hours, and when Settings → Account opens.

Nobody has to accept an invite. If you are in a team that you do not want, choose **Leave**.

## Rules for runs

An owner or admin sets them, and they count for every run of every member: from the app, the terminal, a track or an automation, new or
resumed.

| Rule | What it does |
|---|---|
| Ask before a merge | Never, when risky, or always. See [Ask before merge](safety.md#ask-before-merge) |
| Reviewer from another vendor | A run does not start when the same company makes the model of the builder and of the reviewer, when there is no reviewer, or when the model's name does not say who makes it |
| Most a run may cost | A cap in USD for each run. As with your own cap, a model without a known price is not counted |
| Checks that must pass | Commands, for every repo or for one. A change that fails one is not merged. They run at the top of the repo, without a shell, in the same [sandbox](safety.md#sandbox) as the plan's own checks |

**The stricter one counts.** Your own setting and the team's are compared for each run, and nothing in the app makes the team's looser.
Settings and the New run dialog say what the team asks for, and the run's log says which version of the rules applied. A run reads them
when it starts or resumes, so a change counts from the next start.

**A check of the team is code on your computer**, so each command waits for your yes in **Settings → Account**. A changed command is a new
one. Until you accept it, a run in a repo that it is for stops before it plans or builds anything, and says so.

**Offline.** The server signs the rules for each member, the app checks the signature and keeps them, and they are good for 14 days. After
that there may be newer ones, so no run starts until the app has been online. It is the same when the file is damaged or missing: it never
means "no rules". If your sign-in ends by itself, the rules stay, and Settings → Account offers to stop using them. Signing out or leaving
the team removes them.

**What our server can read:** the rules, with the commands, so put no secret in them. It never gets the name or address of a repo: a rule for
one repo names it as a SHA-256 of its remote address and a random value of the team. Somebody who has that value (the team, and our server)
can test whether a guess is right.

**What this is not.** Practorum is open source and runs on the member's computer. Somebody who changes the code or the files, or signs out, can
run without the rules. They keep a team from doing something by mistake; they do not lock a member out. To enforce a check, also protect the
branch at your git host.
