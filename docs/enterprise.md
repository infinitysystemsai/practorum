# Enterprise

Also: [Managed settings](managed-settings.md) for the company's computers, and the [Audit export](audit.md).

## Company sign-in (SSO)

People sign in with their work email, on the company's own sign-in page, in the app and on the phone page. It uses OpenID Connect, which
Okta, Microsoft Entra ID, Google Workspace, Auth0, Keycloak and OneLogin speak. SAML is not supported.

**To sign in:** Settings → Account → **Sign in with your company**, then your work email. Your browser opens your company's page. On a phone, open
`app.practorum.com` and use the same field there.

### What a company account is

- It belongs to one team and ends with it. It has no plan of its own, cannot buy one and cannot join another team.
- Its first sign-in takes a free seat. Without one it is refused, and the text says so.
- It is the person whom the company's provider names by a fixed id, never by the email. The email is shown in the list of members, and it
  must be a verified address of the company's domain. A GitHub account with the same email stays a separate account: Practorum never links the two.
- A sign-in counts for 30 days, also when it is used every day. Then your company is asked again.
- **Removed** by the owner or an admin: signed out everywhere at once, and out until somebody chooses **Let in again** under the member list.
  Somebody who **leaves** can come back with their next sign-in.
- Somebody whom you only switch off at your provider cannot sign in again, but what is open goes on for up to 30 days. Remove them in Practorum too.

### Set it up

Only the team's owner sees this, in Settings → Account → **Company sign-in**. The owner always signs in with GitHub: this is the way in when the
company's page does not work.

1. **Prove the domain.** Enter the part of your work emails after the @. Add the TXT record that the page shows (`_practorum.<domain>`) to your
   DNS, then choose **Check the record**. Until then the domain does nothing, also for others who enter it. One domain belongs to one team, and
   a domain below it (`eu.example.com`) is another domain. Keep the record.
2. **Connect the provider.** Make a client there (see below) with the redirect address of the page. Copy the issuer, the client ID and the client
   secret back. The issuer must be exactly as your provider writes it, with or without the `/` at its end. Our server keeps the secret
   encrypted and never shows it again.
3. **Try it.** You go the whole way in your browser, and the page then says what failed. A try makes no account and takes no seat.
4. **Only company sign-in** (optional, after a try that worked). Members who came with GitHub, except the owner, lose the team's plan and rules at
   once and give their seats back, until they sign in with the company. Their list entry says so. Turning it off brings them back.

**What a change does.** Another domain, issuer or client ID signs out everybody who came through the company, frees their seats, and admins among
them must be made admins again. Their accounts are kept under the old issuer: they come back if you return to it, and no other issuer can get
them. A new client secret alone signs nobody out. **Remove** does the same and gives the domain free.

**When the plan ends** or no longer has company sign-in: nobody new can sign in this way. Who is signed in keeps their account and what is on their
computer, and gets nothing of the team. **Only company sign-in** stays in force until the owner turns it off, so nobody comes back in by
themselves. Nothing is deleted.

### Okta

1. Admin console → **Applications → Create App Integration** → **OIDC - OpenID Connect**, **Web Application**.
2. Grant type: **Authorization Code**. Sign-in redirect URI: the one from Practorum.
3. Under **Assignments** choose who may sign in.
4. Issuer: your Okta address, such as `https://example.okta.com`. With a custom authorization server it is the **Issuer URI** under
   **Security → API**. Client ID and secret are on the app's **General** page.

### Microsoft Entra ID

1. **App registrations → New registration**. Accounts in **this organizational directory only**. Redirect URI: **Web**, the one from Practorum.
2. **Certificates & secrets → New client secret**. Copy its **Value**, not its ID, and note when it ends: you must enter a new one then.
3. **Token configuration → Add optional claim → ID → email**. Each person needs an email address in the directory.
4. **Enterprise applications** → the app → **Properties → Assignment required: Yes**, then add people under **Users and groups**. Else everybody
   in the directory can take a seat.
5. Issuer: `https://login.microsoftonline.com/<Directory (tenant) ID>/v2.0`. `common` and `organizations` do not work: they are no single company.

### Google Workspace

1. Google Cloud console, in a project of your organization → **OAuth consent screen**: user type **Internal**.
2. **Credentials → Create credentials → OAuth client ID → Web application**. Authorized redirect URI: the one from Practorum.
3. Issuer: `https://accounts.google.com`, without a `/` at the end.

Practorum takes only accounts of your Workspace domain: a private Google account that was made with a work address is refused.

### What our server sees and does

It keeps, for each person, the provider's address, their id there, their email and when they came. It asks your provider for its public
description and keys at each sign-in and keeps no token of it. It contacts only https addresses with public names and follows no redirect, so
a provider inside your network cannot be reached. ID tokens must be signed with RS256 or ES256.

Whoever types a domain can learn whether it has company sign-in, since the next step depends on it.

### Not tried yet

These steps come from the providers' documentation. The server read the live descriptions of Google and Microsoft, and the rest was
tested with a provider made for the tests: **no real sign-in with Okta, Entra ID or Google Workspace was made yet**.
