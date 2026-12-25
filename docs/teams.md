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

An invite sends no message: tell the person to sign in to the app with that GitHub account. They then see it in Settings → Account, also without
a plan, with the team's name and who invites them, and choose **Join** or **Decline**. Until they join, the invite holds a seat and does nothing
else: no plan, no rules, no team. The list shows it as **Not accepted yet**. It follows the GitHub account, not the name: somebody who takes over
the name later sees no invite. A person who was removed loses the Team plan at the server at once. Their app
notices at its next refresh: at launch, every 6 hours, and when Settings → Account opens.

With the Enterprise plan people can also sign in with their work email, and the list then names them by it: [Company sign-in](enterprise.md#company-sign-in-sso).

**Joining** means that the team's rules count for the runs on your computer, and that the people in the team see your GitHub user name. Only one
team counts at a time: while you are in a team, or your own team has seats, you cannot join another. Leave that one first, or end the plan of
your own. The team needs a free seat for you: without one, ask its owner to add one. When a team that you joined has no seat for you any more,
joining another ends your place in it. To get out later, choose **Leave**.

## Rules for runs

What a company sets on its computers counts too, whichever is stricter, and needs no plan: [Managed settings](managed-settings.md).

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
one. Until you accept it, a run in a repo that it is for stops before it plans or builds anything, and says so. A command that starts a script
of the repo runs that script as the change left it, so a build that edits its own tests can still pass: that is for the reviewer and for Ask
before a merge.

**Offline.** The server signs the rules for each member, the app checks the signature and keeps them, and they are good for 14 days. After
that there may be newer ones, so no run starts until the app has been online. It is the same when the file is damaged or missing: it never
means "no rules". If your sign-in ends by itself, the rules stay, and Settings → Account offers to stop using them. Signing out or leaving
the team removes them.

**What our server can read:** the rules, with the commands, so put no secret in them. It never gets the name or address of a repo: a rule for
one repo names it as a SHA-256 of its remote address and a random value of the team. Somebody who has that value (the team, and our server)
can test whether a guess is right.

**What this is not.** Practorum is open source and runs on the member's computer. Somebody who changes the code or the files, or signs out, can
run without the rules; the [merge record](safety.md#merge-record) then says `none`. They keep a team from doing something by mistake; they do not lock a member out. To enforce a check, also protect the
branch at your git host.

## Shared skills and templates

An owner or admin names one git repo in **Settings → Account**. The app reads these from it, and nothing else:

- `skills/<name>/SKILL.md`, with other text files in that folder: a skill, as in [Skills](skills-reviews-wiki.md#skills). The name in `SKILL.md` is the
  folder's name.
- `templates/<name>.json`: an automation template, with the fields of `practorum/automation_templates.json`. It shows in **Automations → From
  template**.

**The address** may be `https://…` or ssh (`git@host:team/repo.git`, `ssh://…`). Our server keeps it and can read it, and it gets nothing of
what is in the repo. Nothing is contacted until you accept the address on your computer; another address asks again. Then git reads the repo
with your own sign-in: when you accept it, when you choose **Look for changes**, at launch and every 6 hours. Practorum never writes to it.

**Nothing reaches an agent without your yes.** A new or changed skill or template shows its full difference, with characters that you would not
see written out as `<U+200B>`. The yes is for exactly that content: when the repo changes, agents keep the version that you accepted until you
accept the new one. What the team removes from the repo goes at the next look.

**Your own skill wins.** When you have one of the same name, agents use yours, and the list says so.

**What is left out:** a skill with a link, a submodule or a file that is not text, more than 60 files, a file over 128 KB or 512 KB together;
the list says why. A repo with more than 60 skills and templates, or more than 50 MB for its newest version, is not read at all. The repo is never
checked out, so its hooks do not run.

The planner of a run offers an accepted skill to the builders, as it does with your own. Before each build the run looks again: a copy
that is no longer what you accepted is left out, and the run says so. A chat is told their names and what each one is for, and reads
one when it fits your task or when you name it ("use the lint skill"); `/lint` works only for your own skills. The files are in
`~/.practorum/team-library/accepted`. They go when you leave the team, sign out, or the team loses the plan.
