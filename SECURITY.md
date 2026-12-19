# Security

Practorum runs coding agents on your machine, so we take security reports seriously.

## Report a problem

Please do not open a public issue. Report it privately through GitHub: the repository's **Security** tab →
**Report a vulnerability**. Include the steps to reproduce it, the version (Settings → General) and what an
attacker could do with it.

We reply within 5 working days, keep you updated while we fix it, and credit you in the release notes unless
you prefer not to be named.

## Supported versions

Only the latest release gets security fixes. The app updates itself from Settings → General.

## What is in scope

The sandbox and approval step, the handling of secrets (Keychain, connectors, run secrets), the agent
permission levels, computer use, the built-in browser panel, automations and webhooks, and the updater.
How Practorum is meant to keep agents in bounds is described in [docs/safety.md](docs/safety.md).
