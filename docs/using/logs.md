# Logs: agents, syslog and SNMP traps

DumbMonit can keep the log lines of your machines and equipment next to their
metrics, search them, and alert on patterns. Everything lands in the embedded
VictoriaLogs and is searched on the admin-only **Logs** page with
[LogsQL](https://docs.victoriametrics.com/victorialogs/logsql/).

!!! note "Turn the log store on first"
    **Settings → System → Log store**. While it is off, received lines are
    dropped (and counted), and the Logs page says so.

## What can feed it

| Source | Stream (`service`) | How |
|---|---|---|
| DumbMonit itself | `dumbmonit` | Always, once the store is on. |
| Agents | `agent` | Per machine, from its device page. |
| Syslog | `syslog` | The built-in server (UDP and TCP). |
| SNMP traps | `trap` | The built-in receiver (v1, v2c, v3). |

Every line has `level` (`error`, `warn`, `info`, `debug`), `host`, `origin`
(journald unit, file, event log channel or sender address) and, when the
sender is one of your devices, `target` (its id) and `target_name`.

## Agent log collection

Open an agent device and use **Log collection**. It is off until you switch it
on; the agent applies the setting at its next report, with no restart.

- **systemd journal** (Linux): new entries from now on, filtered by priority.
- **Followed files**: absolute paths with `*` and `?` in each component, for
  example `/var/log/nginx/*.log`. Rotation and truncation are followed; lines
  already in a file when collection starts are not replayed. Levels are guessed
  from the words `error`, `warn`, `debug`.
- **Windows event log channels**: `System`, `Application`… read through
  PowerShell every 15 seconds.
- **Minimum level**: lines below it are never sent.

Lines travel over the agent's usual channel (same server, same port, same
token or certificate) in batches. If the server cannot be reached the agent
keeps up to 8 MiB on disk (next to its binding secret) and sends them when it
comes back; beyond that, the oldest are dropped. Set `DUMBMONIT_AGENT_LOGS=off`
in the agent's environment to forbid collection on a machine whatever the
server asks.

!!! warning
    The paths come from the server, and the agent usually runs as root. Only
    administrators can set them, but treat the setting like the agent's command
    channel.

## Syslog server

Off by default. Set `DUMBMONIT_SYSLOG_ENABLED=true`, publish the port in your
Compose file (`5514/udp` and `5514/tcp`, unprivileged because the container
does not run as root), and point your equipment at it. RFC 3164 and RFC 5424
are understood, with newline-delimited or octet-counted TCP framing. The
sender is attached to the device whose address is the source IP (or, failing
that, whose name is the hostname in the message). Port 514 can be redirected to
5514 on the host or the router. Variables: see
[Configuration](../reference/configuration.md#central-logs-syslog-server-and-snmp-traps).

## SNMP traps

Off by default (`DUMBMONIT_TRAPS_ENABLED=true`, port `1162/udp`). SNMP v1 traps,
and v2c and SNMPv3 traps and informs, are received; informs are acknowledged. Set `DUMBMONIT_TRAPS_COMMUNITIES` to accept only your
communities.

### SNMPv3

SNMPv3 traps and informs are received for the users declared in **Settings →
System → SNMPv3 trap users** (administrators): a user name, an authentication
protocol — SHA-1, SHA-224, SHA-256, SHA-384 or SHA-512 (RFC 3414, RFC 7860) —
and its password, and, for **authPriv**, a privacy protocol and its password.
Passwords are at least eight characters, encrypted with the instance key, never
shown again, and part of the configuration backup (with the privacy protocol).
A change applies to the receiver at once.

| Privacy protocol | What it is | Device setting (examples) |
|---|---|---|
| AES-128 | AES-128-CFB, RFC 3826 | `priv aes 128`, net-snmp `-x AES` |
| AES-192, AES-256 (Blumenthal key) | AES-CFB; a key shorter than needed is extended as `Kul ‖ H(Kul)` (draft-blumenthal-aes-usm-04) | net-snmp `-x AES-192` / `-x AES-256` |
| AES-192, AES-256 (Reeder key, Cisco) | AES-CFB; the key is extended by chaining the password-to-key step (draft-reeder-snmpv3-usm-3desede-00) | Cisco `priv aes 192` / `priv aes 256`, net-snmp `-x AES-192-C` / `-x AES-256-C` |
| DES (legacy) | DES-CBC, RFC 3414 | `priv des`, net-snmp `-x DES` |

The two AES-192/AES-256 variants only differ when the authentication protocol
gives a shorter key than the cipher needs (SHA-1 for both, SHA-224 for AES-256);
with SHA-256 and above they are the same. If a device's encrypted traps are
refused while its authenticated ones pass, try the other variant. DES has a
56-bit key: use it only for equipment that offers nothing else.

**Traps.** Set the same user on the device, with the device as the authoritative
engine (the default for traps: no engine ID to type on the DumbMonit side).

**Informs.** For an inform, the receiver is the authoritative engine: the
device first asks for its engine ID (discovery), keys the user on it and
follows its clock, then waits for the receiver's acknowledgement, signed and
encrypted like the inform. Most devices do this on their own. Those that want
the engine ID typed in (Cisco: `snmp-server engineID remote <server> <id>` and
`snmp-server user … remote <server> v3 …`) find it under the users, in the same
panel (`GET /api/traps/engine`). It is derived from the instance key, so it does
not change across restarts or upgrades; set `DUMBMONIT_TRAPS_ENGINE_ID` to
choose it yourself (for example to keep it on a new instance). The receiver's
clock follows the wall clock, so a restart does not make devices resynchronise.

A trap or inform is refused — and counted as refused in **Receivers** — when its
user is unknown, when it is not authenticated (noAuthNoPriv), when its signature
does not match, when it is encrypted for a user without privacy password or
with another privacy protocol, or when it is more than 150 seconds older than
the last one from the same engine (a replay). An inform keyed on the device's
own engine ID, instead of the receiver's, is refused too. An inform whose clock
drifted gets the receiver's clock back (a signed report) and is sent again by
the device. Engine discovery is answered only when at least one SNMPv3 user is
declared. The user name stands where a v1 or v2c trap has its community. Each
trap becomes a line named after the trap (`linkDown`, `coldStart`…, or the OID)
followed by its variable bindings, which are named after the built-in SNMP
profiles when they know the OID.

## Searching

The **Logs** page adds a **Source** (server, agents, syslog, SNMP traps, all)
and a **Device** filter to the period, minimum level and LogsQL query. A device
page has a **Logs** button that opens the page already filtered. The
**Receivers** block shows what listens and what arrived.

## Alerting on a pattern

Open **Alert on this search** below the search form: it creates a *log pattern*
rule from the current source, level and query. The rule counts matching lines
over a sliding window (1 minute to 24 hours) and fires when the count reaches
your threshold, **per device** (one alert per `target`) or overall. It is a
normal alert rule: severity, hold time, channels, silences, dependency
suppression, history and backups all apply, and it can be edited on the
**Alerts** page.

Examples (the query part):

- `service:=syslog "Failed password"` — failed logins reported through syslog;
- `service:=trap level:in("error", "warn")` — link-down and authentication
  traps, which is how you turn a trap into an alert;
- `service:=agent origin:"file:/var/log/nginx/error.log"` — nginx errors.

Rules only accept filters (no `|` pipes). A rule watching a log source that
stays silent never fires: a count of zero is "no problem", so use `>=` with a
threshold of at least 1.

### Regular expressions and deduplication

In the rule editor (**Alerts → Rules**), a log pattern rule has two more
settings:

- **Message matches (regular expression)**: an RE2 expression the line's text
  must match, added to the filter (`_msg:~"…"` in LogsQL, which you can also
  write yourself). `(?i)` at the start ignores case. Example:
  `Failed password for (invalid user )?\S+ from` on `service:=syslog`.
- **One alert per**: the deduplication key. Within the window, the lines that
  share this value are one event — one alert, which keeps firing while they
  keep coming and resolves once the window passes without them; a different
  value is a different alert. Keys: the monitor (the default), the sender
  (`host`), the source (`origin`: a file, `syslog:…`, `trap:…`), the SNMP trap
  (`trap_oid`, so a `linkDown` and an `authenticationFailure` from the same
  switch are two alerts) or the message text itself. The value is a label of
  the alert, so notifications say which one. The 50 most frequent values of a
  window are kept.

The window is the deduplication window: a rule with a 15-minute window and a
threshold of 1 alerts once for a burst of identical traps, stays quiet while
they repeat, and resolves 15 minutes after the last one.
