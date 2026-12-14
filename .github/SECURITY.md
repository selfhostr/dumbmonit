# Security policy

DumbMonit runs inside your network, holds the credentials of every device it
watches, and receives measurements from agents installed on your machines. We
take reports about it seriously and appreciate the time it takes to write one.

## Supported versions

DumbMonit has no stable release line yet. Security fixes land on `main` and ship
in the next tagged release and in the `edge` image.

| Version | Supported |
|---|---|
| `main` / `edge` image | Yes |
| Latest tagged release (`latest` image) | Yes |
| Older tags | No — upgrade |

## Reporting a vulnerability

**Please do not open a public issue for a security problem.**

Report it privately through GitHub's private vulnerability reporting: open the
repository's **Security** tab, then **Report a vulnerability**
(**https://github.com/selfhostr/dumbmonit/security/advisories/new**).

Include what you can of: the affected component (see the scope below), steps to
reproduce or a proof of concept, the impact as you understand it, and the
version or commit you tested. A draft advisory lets us discuss and fix the
problem together before it is public; you will be credited in the advisory
unless you prefer not to be.

## What to expect

- An acknowledgement within **7 days**.
- A first assessment (confirmed / not a vulnerability / need more information)
  within **14 days**.
- A fix on `main` as soon as it is ready, a tagged release, and a published
  advisory (with a CVE or GHSA identifier). Fixed vulnerabilities are listed in
  the release notes, and the reporter is credited unless they prefer not to be.
  Disclosure is coordinated: the advisory stays private until a fix is
  released. For confirmed issues we aim for a fix within 90 days and usually
  much sooner: this is a small codebase.

This is a volunteer-maintained project; there is no bug bounty.

## How a report is handled

1. **Receipt.** The report arrives as a private draft security advisory. A
   maintainer acknowledges it within 7 days.
2. **Triage.** We reproduce the problem, decide whether it is a vulnerability,
   rate its severity (CVSS) and tell the reporter, within 14 days.
3. **Fix.** The fix is prepared privately, in the advisory's temporary private
   fork when needed, and gets a regression test like any other fix. We may ask
   the reporter to confirm that it solves the problem.
4. **Release.** The fix is merged, a tagged release is published (a patch
   release for the supported line) and the advisory is published with its
   CVE or GHSA identifier, the affected and fixed versions, and the
   credit below. The `CHANGELOG.md` and the release notes link to it.
5. **After.** If the root cause points to a class of problem, we look for the
   same pattern elsewhere in the code and add a check (test, lint or fuzz
   target) so that it does not come back.

If a report is not a vulnerability, we say why and, when it is still a
worthwhile bug or hardening idea, suggest filing it as a public issue.

## Credit

Every reporter of a vulnerability we resolve is credited in the published
advisory and in the release notes, with the name or handle they give us,
unless they ask to stay anonymous. No vulnerability report has been resolved
yet, so there is no credit to list; this section will name the reporters as
they come.

## Verifying releases

Release binaries and images are signed and carry a build provenance, so you
can check that they were built by this repository's release workflow. The
steps are in [Verifying a release](https://dumbmonit.selfhostr.io/docs/install/verify/).

## Scope

In scope, roughly in order of how much we care:

- **Authentication and sessions** — local passwords, the first-run setup code,
  the login rate limits, two-factor codes and passkeys, the session cookie and
  its idle timeout, the password confirmation of sensitive actions,
  `DUMBMONIT_RESET_PASSWORD`, the OpenID Connect, SAML and LDAP flows (state,
  nonce, PKCE, signatures, which local account an identity is linked to), the
  post-login redirect, and any way to reach `/api/*` without a session —
  including on a fresh instance, where only `/api/auth/status`,
  `/api/auth/setup`, `/api/auth/login` and `/api/health` must answer.
- **Public endpoints** — the routes that answer without a session, each
  authorised by its own secret or limited to public data: status pages and
  their subscriptions, calendars (iCal), heartbeats (`/api/push`), alert and
  chat action links, account recovery and invitation links, the sign-in
  routes (password, two-factor, passkeys, OIDC, SAML), SCIM, Telegraf
  ingestion, agent ingestion and the agent channel (`/api/agent/ws`), the
  install scripts and agent downloads, and `/api/health`.
- **Secrets at rest** — the AES-256-GCM encryption of SNMP communities, API
  tokens and passwords, the derivation of the key from `/data/secret.key` or
  `DUMBMONIT_SECRET`, and any path by which a secret is returned by the API
  (`credential` / `secrets` must never round-trip).
- **Agent ingest** — the `dmon_…` tokens, `/api/ingest`, `install.sh` /
  `install.ps1`, the binaries served under `/download/…`, and anything a
  malicious agent or a spoofed server could do to the other side.
- **Encrypted agent channel** — the agent port (TLS 1.3, X25519MLKEM768, client
  certificates), the internal certificate authority and its rotation,
  enrolment and renewal, certificate pinning on the agent, revocation, and any
  way to downgrade an agent to the plain channel. See
  [Agent channel security](../docs/install/agent-security.md).
- **Outbound requests** — SSRF through device addresses, notification webhooks
  or the VictoriaMetrics proxy; TLS verification of integrations.
- **Injection** — SQL, MetricsQL, notification templates, the SNMP and HTTP
  parsers.
- **The Docker image and Compose files** — defaults that expose more than they
  should.

Out of scope: vulnerabilities in the devices you monitor, in VictoriaMetrics
itself (report those upstream), findings that require an attacker who already
controls the host or the `/data` volume, and reports from automated scanners
without a demonstrated impact.

## Threat model

Whoever controls the host, the container or the `/data` volume (database,
`secret.key`) controls the instance; that is out of scope. Everything else is
treated as hostile: the networks between the server, its users and its agents;
the monitored devices, the services they expose and the content they return;
and the agents themselves, which run on machines DumbMonit does not control.

- **Agents.** A compromised agent may lie about its own measurements and
  inventory, but must not reach another machine's data, commands or
  certificate, nor the credentials of devices it does not relay.
- **Server and administrators.** A compromised server, or an administrator,
  can stop agents, restart containers and run the checks and remediation
  actions that each machine's own administrator has allowed in `agent.yaml`.
  It must not be able to make an agent run an arbitrary command, or install a
  binary that is not signed by the release key (unless *Accept unsigned
  builds* is explicitly on).
- **Accounts and roles.** Roles are enforced on the server for every request.
  Sensitive actions (backup export and restore, `write` API tokens, new or
  promoted administrators, single sign-on settings, unsigned agent builds) ask
  for the password again when the session's last sign-in is more than 10
  minutes old, so a stolen or forgotten session is not enough. Sessions end
  after 30 days, or 12 hours without activity.
- **API tokens.** A token never manages accounts, tokens, sign-in methods,
  backups or machines, and cannot send a stored secret to a new destination.
- **Stored secrets.** A secret is sent only to the address, relay and
  connection settings it was entered for, and is never returned by the API.
- **Sign-in.** Password and two-factor attempts are limited per address and
  per account, including an attack spread over many addresses, without letting
  a stranger lock the owner out. An identity from single sign-on is linked to
  an existing account with a password only on an address the provider vouches
  for.
- **Public endpoints** (listed in *Scope*) are each authorised by their own
  secret.
- **Transport.** The web interface is served over HTTPS only. Until the first
  administrator exists, the API refuses everything except the setup routes,
  and setup requires the one-time code printed in the server log.

## Hardening notes for operators

- The web port serves HTTPS only (a self-signed certificate unless you give
  one with `DUMBMONIT_TLS_CERT` / `DUMBMONIT_TLS_KEY`); a plain HTTP request
  gets a redirect and nothing else. If DumbMonit is reachable from outside the
  network it monitors, still prefer a reverse proxy with a trusted
  certificate. Agents on other networks only need the encrypted agent port
  (TCP 8443, TLS 1.3 with client certificates): publish that one, keep the web
  port private, and turn on *Require the encrypted channel* in Settings →
  Agents once every agent reports encrypted.
- Create the first admin right after the first start (or after
  `DUMBMONIT_RESET_PASSWORD=1`): until then the API refuses everything but the
  setup routes, and setup asks for the one-time code printed in the server log
  (`docker compose logs dumbmonit`; it changes at every start until setup is
  done, `DUMBMONIT_SETUP_CODE` fixes it for automated deployments).
- With single sign-on, an identity is linked to an existing local account only
  through an e-mail matching that account's username, and never to a
  password-holding admin. With OIDC the provider must mark the address
  verified (`email_verified`). With SAML, which has no such flag, only accounts
  created without a password are linked, unless *Trust the email attribute* is
  on. If you want an SSO admin, put its group in *Admin groups* rather than
  reusing the local admin's name.
- Turn on two-factor authentication (Settings → Account & security) on every
  password account, admins first. The TOTP secret is encrypted with the
  instance secret; recovery codes are hashed and single-use; an admin can
  reset a user's second factor from *Users*, which also signs that user out.
- Login and two-factor attempts are counted per client address (an IPv6 /64
  as one), per account from that address, and per account across all
  addresses. The last counter slows an account down (up to 15 minutes between
  attempts) after failures spread over many addresses, but never from an
  address where the account already signed in; an admin clears it with
  **Clear slowdown** in Users, and it is logged as `login.throttled`. Behind a
  reverse proxy, set `DUMBMONIT_TRUSTED_PROXIES` to the proxy's address so
  the counters and the security log see the real client; `X-Forwarded-For` is
  ignored from anywhere else. The same goes for `X-Forwarded-Host` and
  `X-Forwarded-Proto`, which set status page links and mark the session
  cookie `Secure`.
- Sessions last 30 days (`DUMBMONIT_SESSION_DAYS`) and close after 12 hours
  without activity (`DUMBMONIT_SESSION_IDLE_HOURS`). Sensitive actions ask for
  the password again when the last sign-in is more than 10 minutes old; a
  wrong password there is logged as `reauth.failed`. The session cookie is
  `Secure`, `HttpOnly` and `SameSite=Strict`, and the server sends
  `Strict-Transport-Security`.
- Put credentials in the credential or secret fields, never in device options
  or addresses: options are stored unencrypted. Options whose name looks like
  a secret, HTTP check headers and URL passwords are masked for viewers and
  assistants, but admins and backups see them.
- Integrations and notification channels follow HTTP redirects only to the
  same host, so a device or service cannot bounce a request (and its API key)
  to another address. `/api/health` returns failure details only to a signed-in
  session.
- Every state-changing request authenticated by the session cookie must carry
  `X-Requested-With: DumbMonit` (the web UI does), or same-origin fetch
  metadata; a cross-site request is refused with `403`. Scripts that reuse a
  browser cookie need that header — or better, an API token on `/api/mcp`.
- Back up `/data/secret.key` with the database, and keep it out of your
  screenshots.
- Prefer SNMP v3 on shared networks: a v2c community travels in clear text.
- Give agent tokens one per machine so a leaked token can be revoked alone.
- The provided Compose file starts the container as root with only `CHOWN`,
  `DAC_READ_SEARCH`, `SETUID` and `SETGID`, to give `/data` to user 65532 (or
  `PUID`/`PGID`), then drops root for good. On a named volume whose files
  already belong to 65532, remove `user` and `cap_add` to run unprivileged
  from the start. Either way keep the read-only root file system,
  `cap_drop: [ALL]` and `no-new-privileges`. ICMP ping goes through the
  `ping_group_range` sysctl, not `NET_RAW`. Behind a reverse proxy on the same
  host, publish the web port on the loopback only (`127.0.0.1:8080:8080`).
- The install scripts verify the downloaded agent binary against the SHA-256
  the server publishes at `/download/<file>.sha256`; the checksums are also
  shown next to the install command so you can compare them by hand when the
  server is reached over plain HTTP.
- The embedded VictoriaMetrics has no authentication. It listens on the
  container's loopback by default; leave `DUMBMONIT_VM_LISTEN` alone unless
  you publish the port on purpose.
