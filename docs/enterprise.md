# Enterprise

Also: [Managed settings](managed-settings.md) for the company's computers, the [Audit export](audit.md), and
[your own server](self-hosting.md) for a company that keeps everything in its network.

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
- Somebody whom you only switch off at your provider cannot sign in again, but what is open goes on for up to 30 days. Remove them in Practorum too, or
  let the provider do both ([below](#people-added-and-removed-by-your-provider-scim)).

### Set it up

Only the team's owner sees this, in Settings → Account → **Company sign-in**. The owner always signs in with GitHub: this is the way in when the
company's page does not work. (On [your own server](self-hosting.md#first-sign-in) it is a code instead, and step 1 needs no DNS record.)

1. **Prove the domain.** Enter the part of your work emails after the @. Add the TXT record that the page shows (`_practorum.<domain>`) to your
   DNS, then choose **Check the record**. Until then the domain does nothing, also for others who enter it. One domain belongs to one team, and
   a domain below it (`eu.example.com`) is another domain. The record is checked once and not again: **remove the company sign-in before you
   give a domain up**, or it goes on counting for your team.
2. **Connect the provider.** Make a client there (see below) with the redirect address of the page. Copy the issuer, the client ID and the client
   secret back. The issuer must be exactly as your provider writes it, with or without the `/` at its end. Our server keeps the secret
   encrypted and never shows it again.
3. **Try it.** You go the whole way in your browser, and the page then says what failed. A try makes no account and takes no seat.
4. **Only company sign-in** (optional, after a try that worked). Members who came with GitHub, except the owner, lose the team's plan and rules at
   once and give their seats back, until they sign in with the company. Their list entry says so. Turning it off brings them back.

**What a change does.** Another domain, issuer or client ID signs out everybody who came through the company, frees their seats, and admins among
them must be made admins again. Their accounts are kept under the old issuer: they come back if you return to it, and no other issuer can get
them. A new client secret alone signs nobody out. **Remove** does the same as another domain and gives the domain free.

**People whom you removed can come back after such a change.** After another issuer, or another client ID at a provider that gives each client
other ids (Microsoft Entra ID), Practorum sees everybody as new, also somebody whom the team had removed. Take them off the app at your provider
first, or turn SCIM on again: then only people whom your provider sends can sign in.

**When the plan ends** or no longer has company sign-in: nobody new can sign in this way. Who is signed in keeps their account and what is on their
computer, and gets nothing of the team. **Only company sign-in** stays in force until the owner turns it off, so nobody comes back in by
themselves. Nothing is deleted.

### Okta

1. Admin console → **Applications → Create App Integration** → **OIDC - OpenID Connect**, **Web Application**, then **Use Okta-generated client ID**.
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
a provider inside your network cannot be reached; [your own server](self-hosting.md#hosts-inside-your-network) can. ID tokens must be signed with RS256 or ES256.

Whoever types a domain can learn whether it has company sign-in, since the next step depends on it.

### Not tried yet

Tried with a real Okta (2026-12-25): the DNS record, **Try it** and the sign-in on the phone page. The steps for Entra ID and Google Workspace come
from their documentation, and the server read their live descriptions: **no real sign-in with these two was made yet**.

## People added and removed by your provider (SCIM)

With SCIM 2.0 your sign-in provider adds people before their first sign-in, and ends their access when you remove them there: the seat, every
session, and the open connections of the app and the phone, at once. It needs the company sign-in above, with a proven domain.

**Turn it on** in Settings → Account → **Company sign-in**, step 4 (only the team's owner). Copy the address and the token into your provider: the
token shows once, and our server keeps only its hash. **New token** ends the old one at once. The card says when your provider last called, and
what was last refused and why. Whoever has the token can read this list of people, remove them, take seats and make admins among them. The
token is no sign-in, and cannot touch you or members from GitHub. But an employee who has it, and whom your sign-in page lets in, can add
themselves and become an admin: keep it like a password.

### What changes

- **Only people whom your provider sent, and that are active, can sign in with the company.** Everybody else is refused, also when your provider's page lets them in.
- **A person takes a seat when they are added**, not at the first sign-in. Without a free seat the provider gets a refusal that says so, and its log
  shows it. Somebody who is switched on again gets a seat if one is free.
- **Company members from before** keep their seat and stay signed in, for 30 days at most. When your provider sends them, it takes over their seat.
  In the rare case that Practorum does not know somebody's id at the provider, they are signed out when you turn SCIM on.
  Look through the list after the first sync: who is not marked **From your provider** cannot sign in again, and you can remove them by hand.
- **People from your provider are removed there.** Practorum does not remove them by hand, since the next sync would add them again.
- **You, the owner, are never touched**, and sign in with GitHub as before. So are **members from GitHub**: SCIM does not end them. Turn on **Only
  company sign-in** if nobody may stay that way. Somebody who is in the team both ways has two seats.
- **Admins:** people in a group with the name `Practorum Admins` are admins. Once your provider sends that group, it alone decides which of its
  people are; until then the owner does. Nobody becomes the owner. Other groups are accepted and change nothing. One call may be 256 KB,
  about 2,600 people: a larger one is refused, so do not push a group of everybody.
- **When the plan ends**, nobody can be added or switched on, and your provider can still remove people.
- **Turn off:** who is in the team stays, seats that nobody signed in to are free, and people who were removed stay out until you let them in.
  Another domain, issuer or client ID turns SCIM off too.

A computer without a connection to our server learns of the end when it is online again; the plan that it has counts for 7 days at most. Code
that somebody has on their computer stays there.

### Who is who

Practorum matches people by the id that your provider gives them, which nobody can edit and which is never used again. Names and emails are shown
and never compared, so a new name changes nothing, and a new employee with an old address gets nothing of the person before.

- The SCIM attribute **externalId** must be that id. At most providers it is what the ID token calls `sub`; Okta sends it by itself.
- At Microsoft Entra ID it is the **object ID**, since `sub` is a different one for each app there. You must change one mapping (below).

If the two do not fit, the sign-in is refused, and the card shows which id came. An active entry cannot be given to another id: switch it
off or delete it first.

### Okta

Okta cannot add SCIM to an OpenID Connect app that you made yourself, so you need a second app beside the one for the sign-in.

1. **Applications → Browse App Catalog** → **SCIM 2.0 Test App (OAuth Bearer Token)**, or your own SWA app with SCIM provisioning. Hide it from the users.
2. **Provisioning → Integration → Configure API integration**: the address and the token from Practorum. User names are unique by `userName`.
3. **Provisioning → To App**: turn on **Create Users**, **Update User Attributes** and **Deactivate Users**.
4. **Assignments**: the same people as in the sign-in app. For admins, push a group named `Practorum Admins` under **Push Groups**, and assign its people too.

Okta never deletes: it switches people off. If you give a former employee's user name to somebody new, Okta can find the old entry. If the new person is
then refused, turn SCIM off and on in Practorum and assign the people again.

### Microsoft Entra ID

1. **Enterprise apps → New application → Create your own application → Integrate any other application you don't find in the gallery.** An app made
   under **App registrations** may offer no provisioning; then this is a second app beside it, with the same people under **Users and groups**.
2. **Provisioning → New configuration**: the address as **Tenant URL** and the token as **Secret token**, then **Test connection**.
3. **Attribute mapping → users**: change the source of `externalId` from `mailNickname` to **`objectId`**. Without this every person is refused, and
   the log says so. You can delete the mappings that Practorum does not keep; it keeps `userName`, `active`, `displayName`, the first and last name, and the work email.
4. For admins, assign a group named `Practorum Admins`. Entra ID does not look into groups inside a group.
5. **Start provisioning.** It runs about every 40 minutes; **Provision on demand** does one person now. To end somebody's access at once, use it
   after you removed them.

### Google Workspace

Google offers SCIM to an app of your own only as a beta for a few customers, and only for SAML apps. It must send the same id as Google's sign-in
(`sub`) as `externalId`; we found no documentation that it can. So count on this: with Google, use the company sign-in without SCIM, and
remove people in Practorum by hand too.

### Other providers

SCIM 2.0 with a bearer token, `PUT` or `PATCH`, and `externalId` mapped to the `sub` of the ID token.

### What our server keeps

For each person: `externalId`, `userName`, display, first and last name, the work email and whether they are active; for each group its name and who is in it.
Other attributes, also a password that Okta sends, are not kept. The list goes when SCIM is turned off.

### Not tried yet

Tried with a real Okta (2026-12-25): a person added, switched off, refused at the next sign-in, and added again; not groups and admins. The requests
of Entra ID come from its public documentation, and the tests send them as written there: **no real Entra ID or Google Workspace has called it
yet**. The names of their menus above come from the same pages and can be different.
