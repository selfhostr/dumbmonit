# Browser scenarios (Playwright)

A **browser** monitor drives a real Chromium through a short scenario: open a page, log in, click,
wait for text, check the final URL. It catches what a plain HTTP check cannot: a login form that no
longer works, a single page application that renders an empty screen, a JavaScript error behind a
200 response.

The browser does not run inside DumbMonit. It runs in a separate container, the **browser
sidecar**, that only the DumbMonit server can reach. Without the sidecar, browser monitors cannot
run and report a configuration error (no alert).

## Set up the sidecar

The sidecar is the `dumbmonit-browser` service of the Compose file, behind the `browser` profile.

1. Generate a token of at least 32 characters. The sidecar refuses to start with a shorter one.

    ```sh
    echo "BROWSER_TOKEN=$(openssl rand -hex 32)" >> .env
    ```

2. In the `environment` section of the `dumbmonit` service, add:

    ```yaml
    DUMBMONIT_BROWSER_URL: "http://dumbmonit-browser:3000"
    DUMBMONIT_BROWSER_TOKEN: "${BROWSER_TOKEN}"
    DUMBMONIT_BROWSER_CONCURRENCY: "2"
    ```

3. Start both services.

    ```sh
    docker compose --profile browser up -d
    ```

| Variable | Where | Meaning |
|---|---|---|
| `DUMBMONIT_BROWSER_URL` | server | Base URL of the sidecar. Empty (default) means no sidecar. |
| `DUMBMONIT_BROWSER_TOKEN` | server | Bearer token. `DUMBMONIT_BROWSER_TOKEN_FILE` reads it from a file instead. |
| `DUMBMONIT_BROWSER_CONCURRENCY` | server | Scenarios the server runs at once (default `2`). |
| `BROWSER_TOKEN` | sidecar | The same token. |
| `BROWSER_CONCURRENCY` | sidecar | Scenarios the sidecar accepts at once (default `2`). Keep it equal to the server value. |
| `BROWSER_SANDBOX` | sidecar | Chromium sandbox: `auto` (default) uses it when the container allows it, `1` requires it, `0` disables it. See [Chromium sandbox](#chromium-sandbox). |

The sidecar publishes no port. Never expose it: it fetches any URL it is given, within the filter
described below, and the token is its only authentication.

## Write a scenario

A scenario is a list of at most 30 steps, run in order in a fresh browser context (no cookies, no
cache, no storage carried between runs). The first failing step stops the run; the later steps are
reported as skipped. Every step can carry a `name` shown in the results.

| Action | Fields | What it does |
|---|---|---|
| `goto` | `url` | Opens an `http` or `https` URL and waits for the load event. An HTTP status of 400 or more fails the step. |
| `click` | `selector` | Clicks the first element matching the selector. |
| `fill` | `selector`, `value` | Types a value in an input. |
| `press` | `key`, `selector` (optional) | Presses a key (`Enter`, `Tab`, `Control+A`), on an element or on the page. |
| `select` | `selector`, `value` | Chooses an option of a `select` element, by value or label. |
| `wait_for` | `selector` or `text` (exactly one), `state` (`visible` default, or `hidden`) | Waits for an element or a text to appear or disappear. |
| `assert_text` | `text`, `selector` (default: the whole page), `negate` | Checks that the text is present, or absent with `negate`. Retried until the step timeout. |
| `assert_url` | exactly one of `equals`, `contains`, `regex` | Checks the current URL. A regular expression is limited to 512 characters and runs in linear time, so backreferences and lookarounds are not supported. |
| `sleep` | `ms` (0 to 10000) | Pauses. Prefer `wait_for`. |

Selectors are [Playwright locators](https://playwright.dev/docs/locators): CSS (`#user`,
`button[type=submit]`), `text=Sign in`, `role=button[name="Log in"]`. There is no step to run
JavaScript, upload a file or download one: downloads are refused.

### Limits

| Limit | Value |
|---|---|
| Steps per scenario | 30 |
| Length of any text in a step | 2048 characters |
| Total time of a run | 120 s at most (default 60 s) |
| Time of one step | 30 s at most (default 15 s) |
| Screenshot | one JPEG of the viewport, 512 KiB at most |

Values above the maximum are lowered, not rejected.

## Secrets

Never write a password in a step. Attach a credential of type **web login** (username, password and
an optional TOTP seed) or **API token** to the monitor, then use placeholders in the step values:

| Placeholder | Value |
|---|---|
| `{{secret.username}}` | The login name. |
| `{{secret.password}}` | The password. |
| `{{secret.token}}` | The API token. |
| `{{secret.totp}}` | The current 6-digit code, computed by the server from the seed. The seed never leaves the server. |

```json
[
  {"action": "goto", "url": "https://app.example.com/login"},
  {"action": "fill", "selector": "#user", "value": "{{secret.username}}"},
  {"action": "fill", "selector": "#pass", "value": "{{secret.password}}"},
  {"action": "click", "selector": "button[type=submit]"},
  {"action": "wait_for", "text": "Dashboard"}
]
```

Steps using a placeholder are sent to the sidecar flagged as secret. Their values are replaced by
`***` in every error message of the results, raw or encoded (URL component, form encoding with `+`
for spaces, HTML escaping), and the matching fields are masked in screenshots. URLs in the results
(step URLs, final URL, blocked requests) are stored without their query string, fragment and
credentials: only the scheme, host and path are kept. Changing the steps of a monitor asks you to
enter the credential again.

## Network filter (SSRF)

A scenario must not become a way to reach your internal network. Three layers apply:

- The server resolves the host of every `goto` and refuses loopback, link-local, cloud metadata and
  other forbidden addresses before anything is sent.
- The sidecar filters **every connection** of the browser. Each run gets its own forward proxy
  inside the sidecar, and Chromium sends all its traffic through it, loopback included: pages,
  redirects, scripts, images, frames, `fetch` and XHR, WebSockets, workers. For each connection the
  proxy resolves the host itself, checks every resolved address against the denied networks, and
  connects to the address it checked. A DNS answer that changes between the check and the
  connection (DNS rebinding) therefore cannot reach a denied address, and a redirect to a denied
  address is refused like any other connection. A host that does not resolve is refused. Blocked
  connections are listed under `blocked_requests` in the run result (reason `deny_cidr`, `scheme`,
  `navigation_scheme` or `unresolved`). Navigations to `file:`, `chrome:` or `data:` URLs are
  refused. WebRTC and QUIC are disabled.
- The sidecar network itself should be isolated, see below.

To monitor an application on a private network, enable **Allow private targets**
(`allow_private_targets`) on the monitor. It lifts the address check for that monitor only (hosts
must still resolve). Do it only for scenarios you wrote yourself.

If the main page of a scenario is blocked, including after a redirect, the monitor reports a
configuration error that names the setting, not an outage. A main page whose host does not resolve
is an outage (`net::ERR_NAME_NOT_RESOLVED`).

### Isolate the sidecar network

The filter runs inside the sidecar. As defence in depth, also restrict what the sidecar container
can reach at the network level, so that a bug in the browser or in the filter cannot reach your
LAN, the Docker host or a cloud metadata endpoint. Give the sidecar its own network with a fixed
subnet, keep the `dumbmonit` service on both networks, and drop egress from that subnet to private
ranges on the Docker host.

```yaml
services:
  dumbmonit:
    networks: [default, browser]
  dumbmonit-browser:
    networks: [browser]

networks:
  browser:
    ipam:
      config:
        - subnet: 172.31.250.0/24
```

```sh
# On the Docker host (iptables, DOCKER-USER chain). Replies to the dumbmonit
# server stay allowed; new connections to private and link-local ranges do not.
iptables -I DOCKER-USER -s 172.31.250.0/24 -m conntrack --ctstate ESTABLISHED,RELATED -j RETURN
for net in 10.0.0.0/8 172.16.0.0/12 192.168.0.0/16 169.254.0.0/16 100.64.0.0/10; do
  iptables -A DOCKER-USER -s 172.31.250.0/24 -d "$net" -m conntrack --ctstate NEW -j DROP
done
```

Adapt the ranges if a scenario must reach a private application (and then enable **Allow private
targets** only on that monitor). With `nftables` or a firewall appliance, apply the same rule:
the sidecar subnet may open new connections to the internet only. DNS still works through Docker's
embedded resolver.

### Chromium sandbox

Chromium has its own sandbox, which confines a compromised renderer process. Inside a container it
needs unprivileged user namespaces, which Docker's default seccomp profile and some hosts refuse
(for example Ubuntu 24.04 and later with `kernel.apparmor_restrict_unprivileged_userns=1`). With
`BROWSER_SANDBOX=auto` (the default) the sidecar tries the sandbox at startup and, if Chromium
cannot start with it, runs without it and logs `chromium sandbox unavailable`. `GET /v1/health`
reports `"sandbox": true` or `false`.

Without the sandbox, a page that exploits a Chromium vulnerability runs code with the rights of the
sidecar process. The container hardening of the Compose file (read-only root, no capabilities,
`no-new-privileges`, non-root user, memory and process limits) and the network isolation above are
then the only barriers: keep the image up to date, and monitor only sites you trust. To get the
sandbox, run the sidecar with a seccomp profile that allows user namespaces (Playwright documents
one for Docker) and allow unprivileged user namespaces on the host, then set `BROWSER_SANDBOX=1` so
that the sidecar refuses to start without it.

## Results and screenshots

Each run records the duration of every step, the failed step, the final URL and the requests that
were blocked. The monitor page shows the last run. After a failure, a screenshot of the viewport
taken at the failing step is kept (the latest failure only; a later success does not erase it).
Password fields and the fields filled from secrets are painted black. A screenshot is a JPEG, never
larger than 512 KiB; if it does not fit, none is kept.

Metrics: `dumbmonit_browser_duration_seconds`, `dumbmonit_browser_step_duration_seconds`,
`dumbmonit_browser_step_success`, `dumbmonit_browser_failed_step` (0 when the run passed) and
`dumbmonit_browser_blocked_requests`, plus `probe_success` and `probe_duration_seconds` like other
probes. A failed assertion, wait or click sets `probe_success` to 0 while the monitor stays
reachable, as for HTTP scenarios.

## Resources

- Image: about 2 GB on disk (Playwright with Chromium).
- Memory: about 300 MB per scenario running at the same time, plus the browser. The Compose service
  is limited to 1 GB (`mem_limit`) and `shm_size` 256 MB, enough for the default concurrency of 2.
  Raise both before raising the concurrency.
- Runs started from the interface (**Run now**, **Test**) are admitted only while at least one slot
  stays free for scheduled runs (running runs < concurrency - 1), whatever kind of run holds the
  others, so scheduled runs always find a slot when the concurrency is 2 or more. With a
  concurrency of 1 no slot can be reserved: a manual run waits until the slot is idle (the
  sidecar answers 429).
- A scheduled run that finds no free slot within a tenth of its budget (5 s at most), or that the
  sidecar refuses with 429, is skipped for that round: it reports "browser run skipped", a
  configuration message, never an outage. A monitor already down stays down. The collector model
  has no "no result this round" outcome (an empty result would clear the last error), so the
  skip is reported as that configuration message and keeps the previous down state.
- Run browser scenarios every few minutes, not every few seconds.

## Troubleshooting

| Symptom | Cause |
|---|---|
| "browser sidecar unavailable" | `DUMBMONIT_BROWSER_URL` is empty, the sidecar is not running, or the token differs (401). This is a configuration error, it raises no alert. Check `docker compose --profile browser ps` and the sidecar logs. |
| The sidecar exits at startup | `BROWSER_TOKEN` is missing or shorter than 32 characters. |
| "blocked" / mentions `allow_private_targets` | The page resolves to a private or forbidden address. Enable **Allow private targets** if this is intended. |
| "browser run skipped" | Every browser slot was busy. Lower the number of browser monitors running at once, lengthen their interval, or raise both concurrency settings (and the memory limit). |
| Run reports a timeout while the site is fast | The total budget was too short for the number of steps. |
| Chromium crashes under load | Memory limit too low for the concurrency: raise `mem_limit` or lower the concurrency. |
| `chromium sandbox unavailable` in the logs | The container does not allow the Chromium sandbox; the sidecar runs without it. See [Chromium sandbox](#chromium-sandbox). |
| The sidecar exits with `No usable sandbox` | `BROWSER_SANDBOX=1` is set but the seccomp profile or the host refuses user namespaces. Fix them or set `auto`. |
| A selector never matches | Selectors match the first element only. Test it in a browser console with `document.querySelector`, and wait for the page with `wait_for` first. |

Check the sidecar itself: `docker compose exec dumbmonit-browser node -e "fetch('http://127.0.0.1:3000/v1/health').then(r=>r.text()).then(console.log)"`.
