# Changelog

All notable changes to this project are documented here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/).

## 0.25.1 — 2026-12-16

### Security

- Dependency updates for new RustSec advisories: `lettre` 0.11.26 (SMTP command and header
  injection), `serde_json` 1.0.157, `ecdsa` 0.17.1 and `p521` 0.14.1.

### Changed

- The arm64 server image is cross-compiled with zig instead of being built under emulation.

## 0.25.0 — 2026-12-15

### Added

- **Automatic memory sizing for the embedded VictoriaMetrics.** At startup the caches are sized
  from the number of enabled monitors and agents: fewer than 50 get 64 MB (long-term store 32 MB,
  with `GOGC=50` and a `GOMEMLIMIT` so Go returns memory sooner), fewer than 500 get 128 MB / 48 MB,
  larger fleets keep 256 MB / 64 MB. A small homelab container drops from about 460 MB to well
  under 300 MB. `DUMBMONIT_VM_MEMORY` and `DUMBMONIT_VM_LONG_MEMORY` now default to `auto` and still
  take an explicit size (for example `256MB`).
- **A mobile app for iPhone and Android.** Pair it from Settings, Mobile app, by scanning a QR code
  (a one-time code valid for two minutes, with the server certificate pinned). It shows the
  overview, alerts (acknowledge, mute), monitors with charts and the management screens, keeps
  several servers, caches what it last saw for offline use, and offers a Face ID or fingerprint
  lock, home-screen widgets and notification actions.
- **Device keys.** The app signs in with its own revocable key (`dmd_...`), listed in the account's
  sessions under the device name. A device key cannot manage accounts or API tokens or confirm
  step-up actions. Migration 0561 adds the mobile sessions.
- **A public port, 8444.** `DUMBMONIT_PUBLIC_LISTEN` (default `0.0.0.0:8444`, `off` closes it)
  opens a second HTTPS listener with the same certificate. It serves only the public status pages
  and the mobile app (device key), and answers the same `404` to everything else: no sign-in page,
  no administration interface, no session cookie. `DUMBMONIT_PUBLIC_LISTEN_URL` is the address the
  mobile pairing QR code carries, and Settings, Mobile app shows which address it uses. The
  optional single port (`DUMBMONIT_SINGLE_PORT`) is removed.
- **Push relay with APNs.** The push relay now delivers to iOS through Apple Push Notification
  service as well as to Android through FCM; messages stay end-to-end encrypted.

### Changed

- **Website health and page-change monitors merged into the HTTP monitor**, which gains
  *Alert when the content changes* (watched area, ignored lines); migration 0670 converts
  existing `website` and `webchange` monitors and drops SEO checks, site crawls and diffs.
- **The interface ships in six languages**: English, French, German, Spanish, Italian and
  Portuguese.
- **Cloud integrations are marked beta** in the add-monitor list and on the monitor page.
- **MCP write tools are off by default.** An administrator turns them on in Settings, Modules.

### Removed

- **Business services and SLOs are removed.** Group alerts with parent/child dependencies and
  correlation rules, and read availability in the SLA reports; their data, monitors of type
  `business` and the *Error budget burning* rule are deleted at upgrade.
- **Community packs and the Zabbix/snmp_exporter/LibreNMS template imports are removed; Meraki,
  Palo Alto, SonicWall, UniFi Protect, node-exporter, Shelly plug and Speedtest Tracker are built
  in again.** Their monitor types are `meraki`, `paloalto`, `sonicwall`, `unifiprotect`,
  `node_exporter`, `shelly_plug` and `speedtest_tracker`; existing monitors keep their settings and
  history (migration 0640), and their alert rules ship with the other built-in rules. The import of
  Zabbix value maps goes too. The Uptime Kuma, Gatus and Telegraf imports stay.
- **On-call schedules, the CVE scan, the security score and threat map, network flows (NetFlow,
  sFlow, IPFIX), network configuration backups and the Terraform provider.** Alert reminders,
  escalation to a second channel, PagerDuty and Opsgenie stay; migration 0660 drops their tables.
- **SCIM provisioning, SAML sign-in, the multi-client (MSP) mode and the standby server**
  (`DUMBMONIT_HA_*`, `dumbmonit ha`). OIDC, LDAP, passkeys and TOTP stay; migration 0650 drops
  their data.

### Security

- Every outgoing HTTP client goes through the same network guard; only an administrator can let a
  monitor reach private addresses (`allow_private_targets`).
- A mobile device key writes no administration setting.
- An agent approval is bound to the public key that asked for it, and an enrolment token is used
  atomically.
- The Windows deployment script only accepts allowed OUs, and `/data/secret.key` is created with
  mode 0600.

## 0.24.0 — 2026-12-03

### Added

- **A livelier Paris wall.** The dark wall is a night scene at every hour, with the real moon phase, a tower that twinkles for five minutes every hour, windows that come and go (and mostly sleep from 01:00 to 06:00), a barge, a far plane, shooting stars, a cat on a roof, a flickering lamp, pigeons that fly off and back when the wall turns green, fireworks after 24 h without a problem, and Christmas and April Fool touches.
- **Guided conditions with groups.** The guided rule editor adds groups of conditions with their
  own AND or OR, like parentheses ("disk full AND (service down OR no data)"); a rule written with
  a nested condition through the API now reopens in guided mode instead of expert mode.
- **Hold correlated symptoms.** A correlation rule can make a symptom that fires before its cause
  wait up to ten minutes (`hold_secs`, 0 by default) before notifying: it stays silent for good if
  the cause arrives meanwhile, and is announced normally otherwise. Alerts no correlation rule
  names as symptoms are never delayed. Part of backups.
- **Linux hardware in the inventory sheet.** The Linux agent adds the manufacturer, model,
  motherboard, BIOS and disks (model, size, SSD or HDD, serial number and firmware when readable
  without root) read from `/sys`, with the daily software inventory. Devices behind a relay agent
  now get their Redfish or SNMP sheet read by the relay (`probe.inventory` relay command).
- **Audit log labels** for network maps, dashboards, calculated metrics, business services and
  correlation rules; creating, editing and deleting business services and correlation rules is now
  recorded in the audit log.

- **A dashboard as the home page.** Each account can open one of its dashboards, or a shared
  one, at `/` in place of the Overview, and an administrator can set a shared dashboard as the
  home page of every account (each account can still pick its own, or keep the Overview). The
  Overview stays one click away at `/overview`; the wall is not affected. Dashboards also take
  the panels of the Overview as widgets (status line, key figures, *Act now*, *Coming up*, fleet
  by site, services, recent events), filled with each viewer's own access, and **Start from the
  Overview** creates a dashboard laid out like it, alongside homelab, network and servers
  templates. `GET|PUT /api/dashboards/home`, `PUT /api/dashboards/home/instance`; part of backups.
- **Inventory sheet per device**, in the spirit of the Checkmk HW/SW inventory. An **Inventory**
  tab on each monitor and a fleet-wide **Inventory** page (filters, search, CSV export) list the
  model, manufacturer, serial number, BIOS and firmware, operating system, processors, memory,
  disks and installed packages, aggregated from what DumbMonit already reads (agent inventory,
  Proxmox and agent series) plus a new daily read of Redfish and SNMP (ENTITY-MIB) devices. Changes
  (firmware updated, disk replaced, package added or removed) are kept for a year in SQL; serial
  numbers are never metric labels. New collectors can fill the sheet through the optional
  `Collector::inventory` method. API: `GET /api/inventory`, `/api/inventory/changes`,
  `/api/inventory/export.csv`, `/api/targets/{id}/inventory[/changes]`, `POST /api/inventory/refresh`.
- **Business services.** Group monitors (or other services) behind something your users rely
  on, such as mail or billing, and choose how their states add up: all of them, at least N of M,
  or the worst. The state is computed every 30 seconds, kept with its cause and shown as a tree
  under Status, Services. A service is also a monitor, so SLOs, SLA reports and status pages take
  it as is, and an optional *Service down* alert covers it. REST API under
  `/api/business-services`; part of backups.
- **Event correlation.** A correlation rule (Alerts, Rules, *Correlation*) turns several alerts
  into one incident: when an alert matching the cause and alerts matching the symptoms start
  less than N minutes apart on the same device, site or tag value, the cause notifies and the
  symptoms are suppressed (`suppressed_by` the device of the cause, `correlated_to` its
  fingerprint) until it clears. The *Now* list says which alert a symptom belongs to.
  `GET/POST /api/alerts/correlations`, `PUT/DELETE /api/alerts/correlations/{id}`; part of
  the configuration backup.
- **Calculated metrics and guided alert conditions.** Define a metric from existing ones (ratio,
  sum, change, sliding average) in `/api/calculated-metrics`, then cite it as
  `dumbmonit_calc_<name>` in a rule, a chart query or a backtest: it is translated to MetricsQL,
  no new engine. A guided rule editor builds "no data for X", "changed", "N occurrences in X
  minutes", "above X for Y" and AND / OR combinations (`condition` on `POST /api/alerts/rules`,
  preview in `POST /api/alerts/conditions/preview`) and generates the ordinary rule, expert mode
  untouched. Packs gain `derive` steps (ratio, sum, difference computed at each poll) and
  `nodata` rules. Calculated metrics are part of backups.
- **Drawn network maps.** Monitors, Map, Drawn: as many named maps as you want, with devices
  dragged where they stand (position kept as a fraction of the plan, saved by itself, arrow keys
  as an alternative), an optional background image (PNG, JPEG or WebP checked from its content,
  2 MiB at most, SVG refused), links from the topology (cabling, or every link) coloured and
  thickened by the load of their port from the interface counters already collected, and
  devices marked by state. Export and import as portable JSON, part of the configuration backup
  (`network_maps`), shown full screen on the wall with `/wall?map=<id>`. The automatic map stays
  the default. API: `/api/network-maps` (migration 0520).
- **Relay groups for multi-site setups.** Several relays of one site share the monitors given to
  the group (Settings, Monitoring, Relay groups; *Reached through* in the monitor form): each
  monitor goes to the least loaded connected relay, a relay silent for the failover delay (2
  minutes by default) hands its monitors to the others, and gets its share back gradually once
  it has stayed up as long. A relay only receives the monitors of its own group and their
  credentials; it must connect directly (no relay behind a relay). Configuration backups and
  integration packs go through a group too. The topology map draws a grouped monitor from the
  relay its group chose and names the group; configuration files give a monitor to a group by
  name (`relay_group`). Groups are part of backups.
- **Integration packs through a relay.** A pack's monitor can be reached through a relay agent
  or a relay group: the server sends the pack's YAML with each probe and in the outage schedule,
  and the relay runs it with the same engine and limits (relay agent of this version needed).
- **Child monitors of hypervisors and clusters.** Turn it on for a Proxmox VE, vSphere,
  Kubernetes, XCP-ng, Hyper-V or Nutanix monitor (or an agent with libvirt guests) and DumbMonit
  creates a ping monitor for each node, VM and container, under the right parent, so dependency
  suppression keeps a node's guests quiet when it goes down. A monitor that already watches the
  same machine (MAC tag, IP address, agent host name, machine name) is linked instead, never
  doubled; every child has a unique origin key, so concurrent syncs, restarts, two monitors of the
  same cluster and migrations between nodes never create a second monitor. Rules by kind, name
  pattern and Proxmox tag, a preview of what will be created or linked before turning it on, and
  children that disappear are paused, then removed after a configurable delay (never at once). The
  Proxmox collector now also publishes `proxmox_guest_tags_info` and `proxmox_guest_mac_info`.
- **Child monitors: vSphere hosts, guest addresses and NAS guests.** vSphere VMs now go under the
  ESXi host that runs them (`vsphere_vm_host_info`, from `runtime.host`) and follow a vMotion with
  the same monitor; after a migration or a vMotion, the most recent host wins while both are still
  in the metrics window. Guests can now be created, not only linked, on more hypervisors: XCP-ng
  (`xcpng_vm_ip_info`, guest tools), Hyper-V (`hyperv_vm_ip_info`, integration services), Nutanix
  (`nutanix_vm_ip_info`), the agent's libvirt (`agent_libvirt_domain_ip_info`, `virsh domifaddr`)
  and vSphere (every card of `guest.net`), at most four addresses per VM. Synology (Virtual
  Machine Manager and Container Manager: `synology_vm_running`, `synology_vm_mac_info`,
  `synology_container_running`), TrueNAS (VMs and apps) and Unraid (VMs, new `unraid_vm_running`,
  and Docker containers) list their guests on the topology map and can turn on child monitors; a
  container, which shares the NAS address, is only linked, never created.
- **Database switch from the web interface, both ways.** Settings, Database shows the engine
  in use and suggests PostgreSQL only for a measured reason (file over 2 GiB, more than 500
  monitors, repeated SQLite lock waits, high availability). Test a PostgreSQL URL, schedule the
  switch with your password, then restart from the same page: at that start the server copies
  the database with the checks of `dumbmonit db copy` and uses the target; on failure it keeps
  the previous database and shows the error. Switching back to SQLite keeps the old file aside.
  The choice lives in `/data/database.json` (URL encrypted, never returned by the API, not part
  of backups); `DUMBMONIT_DATABASE_URL` still wins when set. The restart relies on the
  container's restart policy (`restart: unless-stopped` in the Compose files).
- `dumbmonit db copy --to sqlite:PATH` copies a PostgreSQL database back into a new SQLite file,
  with the same guarantees as the other direction (consistent read-only snapshot, new target,
  one transaction, row counts and key checksums compared).
- **Dashboards, small and on purpose.** Each account builds its own pages on a 12-column grid
  with five kinds of widget: a chart of one to four MetricsQL queries, a single value with
  warning and critical thresholds, the state of a folder's monitors, a top N list and the map
  of locations. Drag and resize to lay them out, share one with every account through its link
  (each viewer only sees the data their own access allows), export and import it as JSON. Reached
  from the foot of the rail and the command palette; included in backups (`dashboards`
  section). The dashboards of earlier versions, removed since, stay unread.
- **Graphics cards on agent hosts.** The Linux agent reads Nvidia cards through `nvidia-smi`, AMD
  cards through `amdgpu` (`/sys/class/drm`) and Intel cards through `i915`/`xe` (frequency, and
  usage where the driver exposes it): `gpu_utilization_percent`, `gpu_memory_used_bytes`,
  `gpu_memory_total_bytes`, `gpu_memory_used_percent`, `gpu_temperature_celsius`,
  `gpu_power_watts`, `gpu_frequency_mhz`, labelled `gpu` and `name`. Nothing is sent where the
  tool or driver is missing. The host page shows a **Graphics cards** panel, and two built-in
  rules watch them: **GPU temperature high** (above 90 °C for 10 minutes) and **GPU memory full**
  (above 95 % for 15 minutes).
- **Change a problem's severity, or close it by hand.** In an alert's details, operators and
  admins pick the severity of the current occurrence (it moves to the matching group and the
  next notifications carry it, until the condition clears) and **Close problem**: the alert is
  resolved at once without a message, and the engine keeps it closed while its condition holds,
  so it only comes back as a new alert after a return to normal. History records *closed by …*;
  both gestures are audited (`alert.closed`, `alert.severity_changed`). API:
  `PUT /api/alerts/{fingerprint}/severity`, `POST /api/alerts/{fingerprint}/close`.
- **Global variables and value maps.** Settings → Monitoring → Variables: values cited as
  `{$NAME}` in any monitor or pack setting (address, options, credentials), expanded by the
  server at each probe, so changing one changes every monitor that cites it. A secret variable
  is encrypted, never returned by the API, and only expanded in credentials and secret-named
  options. Value maps (`1` → *Online*, `2` → *On battery*, with a tone) attached to metric
  families turn their codes into words on device pages; **Import from Zabbix** creates them from
  the `valuemaps` of a Zabbix export. Both are in the configuration backup. See
  [Variables and value maps](docs/using/variables.md).
- **SNMPv3 traps and informs.** The trap receiver accepts SNMPv3 (USM) traps and informs,
  authNoPriv and authPriv, with SHA-1 or SHA-2 (SHA-224 to SHA-512) authentication and AES-128,
  AES-192 or AES-256 encryption — with the Blumenthal key extension or the Reeder one used by
  Cisco, chosen per user like net-snmp's `AES-256` / `AES-256-C` — or legacy DES, for the users
  declared in Settings → System → SNMPv3 trap users. Informs are answered with the receiver's own
  engine ID (discovery, clock reports and a signed, encrypted response, RFC 3414), derived from
  the instance key and shown in the same panel (`GET /api/traps/engine`,
  `DUMBMONIT_TRAPS_ENGINE_ID` to choose it). Passwords are encrypted, never returned, part of the
  backup with the privacy protocol (migration 0560); unknown users, bad signatures,
  unauthenticated messages and replays (outside the 150-second window of their engine) are
  refused.
- **Log rules: regular expression and deduplication.** A log pattern rule takes a regular
  expression on the message (`_msg:~"…"`) and a deduplication key — monitor, sender, source,
  SNMP trap OID or message text: within the window, lines sharing the value are one alert
  (labelled with it), another value another alert. Works on syslog, traps and agent logs.
- **Game server monitor.** New *Game server* type: the Steam/Source query (A2S_INFO, challenge
  included, over UDP) and the Minecraft Java Server List Ping (TCP), written natively: players
  online, slots, bots, latency and the server's name, game and version
  (`probe_gameserver_*`), down when the server does not answer its query.
- **SSH tunnel per check.** TCP, TLS, SSH, HTTP and Minecraft checks can go through an SSH
  bastion (`ssh_tunnel` = `user@bastion[:port]`): the password or the Ed25519/ECDSA key is the
  reference of a secret global variable (encrypted, refused in clear), the bastion's host key is
  pinned (`ssh_tunnel_fingerprint`, never trusted on first use), and HTTP checks keep their URL,
  name and certificate through a local proxy limited to the URL's host. The certificate of an
  HTTPS check (expiry, issuer, validity) is read through the tunnel too, as without one.
- **Java applications (JMX) documentation.** A new page explains how to watch a JVM and its MBeans
  (Tomcat, Kafka, Cassandra…) with the Prometheus JMX exporter, as a Java agent or standalone,
  read by a Prometheus exporter monitor, with alert rules for heap, garbage collection, deadlocks
  and scrape errors.

### Changed

- **Tidier wall.** No instance label or "Updated" line, a wider left panel with taller monitor tiles (a green "…" tile for the rest), and advisories alone no longer turn the verdict or the weather: the wall reads "All good" while still listing them.
- **Wall touch-ups.** The quay is thick enough for the bottom figures to sit on its stone, the barge sails along its foot with a compositor-only animation, the moon is a plain crescent again, the Arc de Triomphe no longer twinkles, and the grey haze on the edges of the scene is gone.
- **The dark wall sky loops.** In the dark theme the sky no longer follows the real hour: it drifts dusk, night, dawn, golden hour every 25 minutes (the same on every screen, fixed night with reduced motion).

- **Calmer wall.** The wall never shows snoozed, muted, acknowledged or suppressed alerts, nor maintenance; the croissant pigeon is gone, the quay is a third as thick with the city resting on it, and the availability graph only draws when it has two days of data.
- A business service monitor opens the business service form from its *Settings* menu, can no
  longer be duplicated as a generic monitor, and stays out of configuration file exports (a file
  declaring one is refused).
### Fixed

- **Global variables**: updating a secret variable without the `secret` field no longer turns it
  into an ordinary one and sends its value back in clear; omitting `secret` keeps the flag, and
  making a secret ordinary needs a new value.
- **Monitor unreachable** no longer fires for a configuration error (no relay available in a relay
  group, wrong credentials, bad option): the error is shown on the monitor, never notified. Real
  outages (timeout, unreachable, failed service check) still fire.
- **Dashboards**: on a phone, a chart widget no longer grows without end; each widget has a fixed
  height in the one-column layout and its content scrolls inside.
- **Alerts**: a correlated symptom is filed under *Symptoms of another problem*, not *Suppressed by
  parent*.
- **Checked on save**, not at the first probe: the regular expressions of a log pattern rule, the
  SSH tunnel options (bastion host, port 1-65535, SHA256 fingerprint, secret variables that exist
  and are secret) and blank automatic child patterns. `POST /api/targets/test` now tests every kind
  with an active probe, not only SNMP.
- **API**: network map positions outside 0 to 1 are a 400 instead of being moved to the edge; an
  alert rule with both a `query` and a guided `condition` that disagree is a 400. Value maps have
  their own line in the backup sections. Creating, editing, enabling, disabling and deleting alert
  rules, and saving automatic child monitor settings, are now audited.
- **Docs**: value map tones (`ok`, `warning`, `critical`, `neutral`), the fleet Inventory tab, the
  network map background size.
- **Wall: a tidier Paris rooftop.** The flower box, the chimney stack and the floating Montmartre
  hill are gone, the lamp post now stands on the parapet (its sleeping pigeon a little higher),
  the fly-by now loops past the edge of the problems panel, behind the Eiffel Tower (smaller, farther
  away) and under the lamp's light, Mimi pecks at a real croissant sized to her head, the Invalides
  dome gets a few more lines, and a small Arc de Triomphe glints faintly by the problems panel.

### Security

- **Sign-in attempts are also limited per account, across addresses.** Password and two-factor
  failures spread over many addresses (an IPv6 /64, a botnet) now slow the account down: after
  ten failures, 1 minute between attempts, doubling up to 15 minutes. An address where the
  account already signed in is never slowed down, so a stranger cannot keep the owner out; the
  slowdown ends at the next successful sign-in, is shown in Users (**Clear slowdown**,
  `POST /api/users/{id}/unlock`) and logged (`login.throttled`, `user.unlocked`). The per-address
  limits stay, and an IPv6 /64 now counts as one address.
- **Sensitive actions ask for the password again.** Exporting or restoring a backup, creating a
  `write` API token, creating or promoting an admin (or resetting another admin's password),
  changing OIDC, SAML or LDAP settings and accepting unsigned agent builds need a sign-in or a
  password confirmation less than 10 minutes old. The interface asks for it in a dialog
  (accounts without a password: an authenticator code, or sign in again); the API answers
  `403` with `code: reauth_required` and takes the password in `X-DumbMonit-Confirm`. Wrong
  passwords are rate-limited and logged (`reauth.failed`).
- **Sessions close after 12 hours without activity**, on top of their 30-day lifetime
  (`DUMBMONIT_SESSION_IDLE_HOURS`, `0` turns it off; wall displays are exempt).
- **SAML no longer links an identity to an account that has a password by its e-mail alone.**
  SAML has no "verified e-mail" flag: only accounts created without a password, waiting for
  their first single sign-on, are linked, unless the new **Trust the email attribute** setting
  is on (off by default). OIDC keeps requiring `email_verified`.
- `SECURITY.md`: corrected (HTTPS-only web port, first-run setup code, Compose privileges) and
  a threat model added.
- **Re-enrolment window and relay mode need an administrator signed in.** An API token, even
  `write`, can no longer open a machine's re-enrolment window or switch relay mode; both take a
  confirmation in the interface and are written to the audit log (`agent.rebind_opened`,
  `agent.relay_changed`). A relay re-enrols only with the token that enrolled it or a new
  single-use token, never with a fleet token, since it receives the credentials of the devices
  it carries.
- **Active Directory kit: default deadline and cap.** A kit's fleet token now enrols for 14
  days and at most 100 servers unless set otherwise (0 days still means never expires). With
  the *AD domain* approval mode, a machine declaring the name of an already enrolled machine
  waits for approval instead of being accepted. The wizard warns that without a security group
  every computer of the domain can read the token in SYSVOL; the docs explain how to rotate it.
- **Outbound guard.** Notification channels refuse link-local addresses and cloud metadata
  services (`169.254.169.254`, `fd00:ec2::254`, …). Integrations (REST, Proxmox, Prometheus and
  the other API collectors) never connect to a cloud metadata service or to DumbMonit's own
  services (web port, agent port, VictoriaMetrics, VictoriaLogs, browser container), checked on
  the address actually reached; the rest of the LAN stays reachable.
- **Assistant (MCP) follows teams and clients.** The tools apply the team and client scope of
  the token's owner, like the REST API: a restricted account sees only its own monitors,
  alerts and metrics, and the tools that cover the whole instance are refused to it.
- Bulk edit no longer changes undeclared connection settings (`scheme`, `insecure_tls`,
  `allow_private_targets`…) as tags.
- *Accept unsigned builds* for agent updates turns itself off 24 hours after being turned on.
- `install.sh` checks the values it writes to `agent.yaml` and quotes them, so a crafted
  install command cannot add configuration keys.
- The community pack registry must be served over HTTPS (plain HTTP only for a private IP).

## 0.23.0 — 2026-11-29

### Added

- **PostgreSQL as an optional database (`DUMBMONIT_DATABASE_URL`).** Point the server at a
  PostgreSQL 15 or later database (`postgres://…`, `sslmode` honoured, password also from
  `DUMBMONIT_DATABASE_PASSWORD_FILE`) instead of the SQLite file; unset, nothing changes. The
  server checks the version, the encoding and the schema at start-up and says what to fix.
  Move an existing installation with `dumbmonit db copy`. With PostgreSQL, back up with
  `pg_dump`: the scheduled local backups are turned off, and high availability keeps the lease
  but no longer copies the database. The active server also holds a PostgreSQL advisory lock;
  if its host goes down, PostgreSQL frees it within about 30 seconds. Helm: `database.url` or `database.existingSecret`; Compose:
  `docker-compose.postgres.yml`. See the PostgreSQL installation guide.
- Traditional Chinese (zh-Hant) interface translation.
- Arabic (ar) interface translation with right-to-left layout.
- LibreNMS import: convert LibreNMS OS and discovery definitions into SNMP profiles, with a report
  of what is taken over, approximated or ignored.
- Add monitor: the Import category now offers **Zabbix or snmp_exporter template** and
  **Community packs**, so packs no longer have to be looked for in Settings. After an
  install, the new device types appear in the catalogue at once.
- Community registry: while no address is set, **Use the official registry** (in Add monitor
  and in Settings) fills in `https://dumbmonit.selfhostr.io/hub/registry/index.json`. The pack
  list can be searched.
- **Browser scenarios.** A new **Browser scenario** monitor drives a real Chromium through a short
  journey (open a page, fill a form, click, wait for a text, check the final URL) and catches what
  an HTTP check cannot, such as a broken login form or a JavaScript application that renders an
  empty page. The browser runs in an optional sidecar container (`dumbmonit-browser`, Compose
  profile `browser`, set `DUMBMONIT_BROWSER_URL` and `DUMBMONIT_BROWSER_TOKEN`). Steps are built
  in a dedicated editor and can be tried before saving. A new **Web login** credential (username,
  password and an optional TOTP seed) fills `{{secret.username}}`, `{{secret.password}}` and
  `{{secret.totp}}`; the TOTP code is computed by the server and secret values are masked in
  results and screenshots. Every page and request of the browser goes through the same network
  guard as other checks. The monitor page shows the last run step by step, with a screenshot of
  the latest failure. The sidecar filters every connection of the browser (redirects included),
  not only the first request, and a request whose host does not resolve is reported as
  `unresolved`. The sidecar sandbox is chosen automatically (auto mode). See the browser
  scenarios guide.
- **Telegraf**: Telegraf can write to DumbMonit. `outputs.http`, `outputs.influxdb` and
  `outputs.influxdb_v2` send the InfluxDB line protocol to `/api/telegraf` under a dedicated
  ingestion token (Settings, Monitoring, Telegraf: created there, shown once, revoked there).
  Each line goes to the device chosen in the host mappings (any device type) or, failing that,
  to the **Telegraf host** device whose address or name equals its `host` tag (every other
  device type, agents included, needs an explicit mapping); numeric fields become `telegraf_<measurement>_<field>` series. Limits: 1 MiB per
  request (gzip accepted, 8 MiB decompressed), 10,000 lines, 600 requests per minute per token.
  New **Telegraf host** device type, which reports when its host goes quiet.
- Add monitor, Import: **Telegraf** reads a `telegraf.conf` and turns `ping`, `http_response`,
  `net_response`, `dns_query`, `x509_cert` and `snmp` inputs into native monitors, and `cpu`,
  `mem`, `disk` and the other local inputs into one Telegraf host device. Other inputs are listed
  as received through ingestion. Credentials are never imported.

### Fixed

- Zabbix XML template import now refuses documents nested deeper than 64 levels instead of
  exhausting memory.
- Dutch interface translation completed and reviewed.
- Polish interface translation completed and reviewed.
- Japanese interface translation completed and reviewed.
- Korean interface translation completed and reviewed.
- Turkish interface translation completed and reviewed.
- Korean: wall mode is now called 벽면 모드 throughout the interface.
- Browser scenarios: the sidecar answer is read in pieces and dropped as soon as it passes 4 MiB,
  instead of being read in full first.

### Security

- Turning on **Allow private targets** on a monitor with a stored secret (a browser scenario's
  password or TOTP seed, for example) now asks for the secret again, like other destination
  changes.
- Zabbix XML import refuses entity declarations (`<!ENTITY`, DOCTYPE internal subset), which could
  hide nested elements from the depth check.

### Internal

- Runtime SQL no longer relies on SQLite-only syntax for timestamps, conditional inserts and
  inserted ids: times are computed in the server, `INSERT OR IGNORE/REPLACE` became
  `ON CONFLICT`, `last_insert_rowid()` became `RETURNING id`. First step towards PostgreSQL
  support; stored values are unchanged.
- PostgreSQL schema baseline (`src/db/migrations_pg`): every new migration is written for both
  engines with the same number and name, and tests check that the two schemas match.
- `dumbmonit db copy --to postgres://...` copies a stopped server's SQLite database into a new,
  empty PostgreSQL database and checks the result, to move an existing install to PostgreSQL (see
  docs/install/postgresql.md).
- End-to-end tests turn on status pages and the wall through the setup wizard's Modules step.

## 0.22.1 — 2026-11-28

### Fixed

- Monitors checked less often than every minute (domains, Microsoft 365, any check with a longer
  interval) were reported as "Monitor unreachable" a few minutes after a successful check. The
  alert now waits for three missed checks of the monitor's own interval: a domain checked hourly
  is only reported unreachable after three hours without an answer.
- Demo: the office checks run through the demo relay no longer turn unreachable after a few
  minutes, and the demo is calmer still — Microsoft 365 healthy, Kopia snapshots without errors,
  every container on docker01 running. Only the unreachable switch and the docker01 disk warning
  remain.

## 0.22.0 — 2026-11-28

### Added

- **Network flows (beta).** DumbMonit can receive NetFlow v5/v9, IPFIX and sFlow from your routers
  and switches (off by default, Settings → Flows). A Traffic section on each device lists its top
  talkers, conversations and ports. Only packets from monitored devices are read, and only the
  busiest conversations of each minute are kept.
- **Community pack registry.** Point DumbMonit at a registry index and install or update
  integration packs from it; each pack is checked against its checksum and an open-source licence
  list before it is installed. The registry address travels with the backup.
- Docs: running DumbMonit resiliently (cold standby, external VictoriaMetrics, restore drill) and
  the registry format.

### Changed

- The demo mode is calmer: one device down and one warning, with realistic history.

## 0.21.1 — 2026-11-28

### Fixed

- Restoring a backup made before 0.21 turned every optional module off, hiding the status pages,
  SLOs and reports it had just restored. Modules whose data the backup brings are now turned back on.
- CodeQL findings raised by 0.21.0: no allocation is sized from request input any more.

### Changed

- A new README with fresh screenshots.

## 0.21.0 — 2026-11-28

### Added

- **Custom checks on the agent.** Run your own scripts or any Nagios plugin on a host that runs the
  agent: Nagios exit codes and perfdata, JSON or Prometheus text output. Off until the agent
  configuration allows it, and only from the directories it lists. See *Custom scripts*.
- **Template import.** Import a Zabbix template (YAML or XML) or a snmp_exporter `snmp.yml` /
  `generator.yml` file you have: SNMP items, discovery, HTTP items and simple triggers become an
  integration pack, with a report of what was converted, partly converted or ignored.
- **New integrations:** Hyper-V (WinRM, per-VM state, replication and checkpoints), IPMI (sensors,
  power supplies, chassis power and event log over RMCP+), Google Cloud (Compute Engine, Cloud SQL,
  Cloud Monitoring), Papra. MySQL and MariaDB now report connections, slow queries, replication,
  buffer pool and schema sizes; PostgreSQL reports long-running queries. New integrations are beta.
- **Optional modules.** Wall mode, SLA reports, status pages, SLOs and the threat map can be turned
  on or off in Settings → System → Modules and in the setup wizard. New installs start with them
  off; an upgrade keeps on every module already in use.
- **A new setup wizard**, full page, one step per screen, with a Modules step.
- **Compact density** now applies to the whole interface on a desktop.
- Hide the GitHub and documentation links at the bottom of the sidebar (Appearance).
- Docs: a comparison with other monitoring tools, Prometheus exporter recipes, Terraform and Ansible
  examples, MySQL and PostgreSQL least-privilege setup.

### Changed

- **Add a monitor:** the network scan sits at the top and reopens its last results; one category
  menu next to the search replaces the filter chips; badges stay on the title line.
- The wall's bottom band shows availability over 30 days and alerts opened over 14 days, each with
  a small chart, instead of repeating the problem count.
- Vaultwarden is no longer beta. The "Other" category is gone.
- The threat map only appears when a source feeds it.
- The demo data uses a fictional company.

### Removed

- The music integration of the wall (Spotify, the wall player and its settings). Migration 0308
  drops its tables.

### Security

- Untrusted input is size- and depth-limited before it is parsed; allocations driven by input are
  capped; secrets never reach the logs; certificate checks can only be skipped per monitor.
- Dependency updates for published advisories (sqlx, SQLite, russh, url, lettre) and newer
  VictoriaMetrics and VictoriaLogs images.

## 0.20.2 — 2026-11-24

### Added

- **A new overview.** One screen that never scrolls on a computer: three figures (monitors up with a
  bar per monitor, 30-day availability against the objective, open problems with the last 14
  days), **Act now** (every problem with acknowledge and mute), **Coming up** (maintenance windows,
  expiries, late backups, disk forecasts, critical vulnerabilities, the update), **Services** with
  their last checks, **Fleet by site** by category, and **Recent events**. The figures count the
  same problems as Act now. New `GET /api/overview/widgets`.
- **Status page discovery.** `GET /api/public/status` lists the published public pages; each page
  has a "Show in the list of public pages" switch.
- **WordPress plugin 2.0.0.** Follows the visitor's language (WordPress, Polylang or WPML) and
  asks DumbMonit for the translated page; settings page with placement, when to show, services,
  colours, texts per state, link, dismissible banner and cache; finds the status pages from the
  DumbMonit address; shortcode and widget; translated into 14 languages.
- **Active Backup: backup too old.** A new rule alerts when a device's last successful backup is
  older than a number of days you set (3 by default).

### Changed

- **Thresholds in human units.** Rules about a duration or an age (certificates, backups, lag,
  stale data, unreachable for…) are set in seconds, minutes, hours or days; on/off rules show
  what makes them fire instead of a meaningless "> 0"; "Must last for" is a free duration.
  Notifications write "2 d" instead of "172800 s".
- The overview no longer has a manual refresh button.

### Fixed

- **Windows agents could not update themselves** ("syncing the copy: access denied"). Fixed from
  this version on; Windows agents up to 0.20.1 need one manual reinstall, and the agent updates
  page says so ("Reinstall needed") instead of retrying.
- **Agents 0.15 to 0.20.0 refused signed updates** ("does not match any release key"): with
  "Accept unsigned builds" on, they now get the update over the encrypted channel; otherwise the
  page explains why they cannot update.
- The "Send a test email" button lost its label and was misaligned.

## 0.20.1 — 2026-11-23

### Added

- **Custom roles.** Settings › Team & access › Custom roles: a named role built from a fixed list of
  permissions (view, handle alerts, manage monitors, notifications, status pages, maintenance
  windows, read reports). Users, secrets, backups and authentication settings stay admin-only. The
  server refuses every route a permission does not list; a role in use cannot be deleted.
  `/api/roles`, in the backup.
- **Wall display role.** A `wall` account sees the room display and nothing else, with a sign-out
  on the wall itself.
- **Agents through Cloudflare Tunnel, reverse proxies and corporate proxies.** When the agent port
  cannot be reached, agents go through the web address: they open a WebSocket to `/api/agent/ws`
  and carry their usual TLS session inside it (TLS 1.3, client certificate, pinned authority, end
  to end). The proxy only sees opaque binary messages, and its own certificate proves nothing about
  the agent. `transport:` in `agent.yaml` (`DUMBMONIT_AGENT_TRANSPORT`, `--transport` /
  `-Transport` in the installers): `auto` (default) tries the agent port first, switches to the
  WebSocket after repeated connection failures if it answers, and remembers it; `direct` and
  `websocket` force one. A relay can use it too: its multiplexed connection goes through the same
  WebSocket. The route is no way around the channel: nothing passes without a complete handshake
  inside, a session without a client certificate only reaches enrolment and is closed after a
  minute, install files are not served there, requests carrying an `Origin` header or the session
  cookie are refused, and connections per address (`DUMBMONIT_AGENT_WS_MAX_PER_IP`), incoming rate
  (`DUMBMONIT_AGENT_WS_RATE_KIB`), message size and idle time are bounded; `DUMBMONIT_AGENT_WEBSOCKET=off`
  closes it. Opened through a tunnel or proxy that presents another certificate, the add screen
  shows a command with `--transport=websocket` and checks the channel through the WebSocket
  (`transport=websocket` in `GET /api/agent/install` and token creation). New page: Agents behind a
  proxy, with Cloudflare Tunnel, nginx, Traefik and Caddy settings. When the agent port does not
  answer, the check of the add screen offers **Use the web address (WebSocket)** (and back), which
  issues the command again with that transport. The machine page shows **Channel: WebSocket via the
  web address** when its last encrypted batch came that way (seen by the server). With backup
  servers (`server_urls`), the WebSocket follows the server in use and the primary is tried through
  its own WebSocket.
- **Off-site backups.** Each scheduled backup is also copied to S3-compatible storage, SFTP or WebDAV,
  keeping the last copies you choose, with a test button.
- **Rule backtest and alert noise.** Replay a rule over past data before saving it; the Noise tab
  ranks the noisiest rules and monitors with MTTA and MTTR.
- **Change markers.** Mark deploys and changes from the UI, the API or CI; markers show on charts
  and next to alerts.
- **Maintenance calendar** (month and week views) and **status page languages** (translated
  titles and texts, with a default language for visitors).
- **Chat buttons and message templates.** Acknowledge or silence from Slack and Telegram (Teams
  gets link buttons); templates for notification messages per channel, with a preview.
- **Accounts.** Password reset by email, invitations by email with role and teams, and personal
  notification preferences (email or push, folders and tags, quiet hours).
- **Monitors.** Bulk edit, per-monitor notification channels, monitor templates, and a windowed
  list for large fleets.
- **Five more interface languages:** Japanese, Korean, Dutch, Polish and Turkish.

### Fixed

- **Installing through a relay could wait or fail silently.** The relay now reports the gateway it
  really opened (bound address) or why it could not (port already used, permission, address), and
  whether it is on the encrypted channel it needs for tunnels. The add screen shows the *Through
  &lt;relay&gt;* command only once the gateway listens and has passed the relay's own test (labelled
  as such); otherwise it names the cause — gateway switched off, relay agent older than 0.14.2,
  relay offline, port that cannot be opened, loopback only, no encrypted channel — with the fix
  (setting, `gateway_listen` line, commands to find what holds the port, firewall commands for
  firewalld, ufw and Windows). The relay's *Relay* panel shows the same causes. A `gateway_listen`
  in the relay's `agent.yaml` now sets the port written into the site's install command.
- Saving a monitor as a non-admin keeps its masked secrets instead of storing `***`.

### Changed

- Design and accessibility pass on the new screens (labels, live regions, focus, 390 px layouts).
- Large source files split into modules; a few hot paths made cheaper (backtest, annotations,
  message templates).

## 0.20.0 — 2026-11-22

### Added

- **SLOs and error budgets.** Status › SLOs: a target availability (99.9 %…) over 7, 28, 30 or 90
  rolling days for a monitor, several or whole folders. Each row shows the availability attained,
  the error budget left (bar and words) and the current burn rate; a row opens on the budget
  burn-down over the window and the burn rate over 5 min, 30 min, 1 h and 6 h. The new built-in rule
  *Error budget burning* raises an advisory on a slow burn (6× over 6 h and 30 min) and a warning on
  a fast burn (14.4× over 1 h and 5 min), through the usual notification pipeline. `/api/slos`, in
  the backup.
- **Post-mortems on status pages.** An incident takes a post-mortem: summary, impact, root cause, a
  timeline started from its updates and action items with a done box. A draft at any time; once the
  incident is resolved it can be published, and visitors read it under the resolved incident.
  Plain text, in the backup with its incident.

- **HTTP scenario monitor.** A new service check plays 1 to 10 requests in a row: log in, keep the
  session cookie or a token, open a protected page and check what it shows. Each step has its
  method, URL, headers, body, accepted status codes, text and JSON checks, and extractions (JSON
  path, header or regular expression) that later steps use as `{{name}}`. Credentials stay
  encrypted and are written only where a step says `{{secret.password}}`. The monitor page lists
  the last run step by step; see the [HTTP scenario](docs/devices/http-scenario.md) guide.

- **Monitors.** Duplicate a monitor (secrets are not copied); a ⋯ menu on each row (Check now,
  Enable/Disable, Copy address); tags on rows and on the monitor page, and the search finds them;
  sorts by availability and by date added; the list remembers its view, filters and sort; previous
  and next monitor on its page; a free note; a custom check interval (10 s to 7 days); bulk silence
  for the selection; the maintenance windows that cover a monitor on its page; a warning before
  leaving the form with unsaved changes.
- **Maintenance windows.** End now, extend (+30 min, +1 h, +4 h), edit, duplicate; search and filters
  in the list; preset lengths for a one-off window (`PUT /api/alerts/silences/{id}`).
- **Notification channels.** Switch a channel on or off from the list, duplicate it, search the list;
  the test result says when a real alert would have been filtered (severity floor, quiet hours,
  matcher); a confirmation before disabling or deleting the last enabled channel.
- **Alert rules and history.** Last fired time on each rule, sorts by name, severity and last fired,
  clone a rule, reset a built-in rule to its shipped values; history links to the rule and filters
  by rule or text; unsaved-changes warning in the rule and channel editors.
- **Status pages.** A link to each incident (also in the RSS feed), older incidents on demand, the
  time zone next to dates, a Refresh button, a service filter past 8 services, RSS per service
  (`?component=`), badge styles (`?style=flat|flat-square|for-the-badge`), message templates and a
  preview for incidents and updates, "Do not notify subscribers" on an update, the duration of a
  resolved incident.
- **Reports.** "This year" period, SLA objectives per group or per monitor, open the PDF in a tab,
  retry a failed send, download the PDF of a sent report again, history filters, duplicate a
  scheduled report.
- **Wall.** 12 h or 24 h clock with or without seconds, F for fullscreen and T for the theme, the
  cursor hides when idle, an optional sound for a new critical problem, `?theme=`, `?scene=` and
  `?music=0`, a line for the incident or maintenance in progress, optional rotation of the monitor
  pages when they overflow.
- **Overview and map.** Alert trend over 7, 14 or 30 days, "updated … ago"; on the map, search a
  node, filter by site or problems, CSV export of the list view, `?node=` links with Copy link.
- **Everywhere.** Open critical alerts in the tab title and a red dot on the tab icon; the instance
  name in tab titles; `/` focuses the page search, `g ,` opens Settings, `j`/`k` move between rows
  and `a` acknowledges; palette entries for the audit log and API tokens; a "Connection lost" banner;
  display preferences (12/24 h, first day of the week, density, reduced motion); print styles for
  alerts and status pages; a message when JavaScript is off; Try again, Previous page and Search on
  the error page.
- **Sign-in and accounts.** Caps Lock warning, last user name remembered, a "Forgot password?" link,
  a password strength meter on setup and password change.
- **Audit log.** Its own section in Settings › Team, filters (person, action, IP, period), Load more,
  CSV and JSON export, readable labels for every action; sign-out, OIDC and LDAP changes, instance
  settings, channels and backup downloads are now recorded; `DUMBMONIT_AUDIT_KEEP` sets how many
  entries are kept.
- **Backups and operations.** The backup schedule is editable in Settings (environment variables
  still win), local backups can be listed and downloaded, `/metrics` gains backup, monitor-state,
  session and expiring-token metrics, `GET /api/ready` answers 503 when the database or
  VictoriaMetrics is down, `/api/health` carries the data disk space for signed-in callers,
  `dumbmonit --check-config` validates the configuration, Settings › About lists the effective
  configuration, the agent installer takes `--version=` and `--dry-run` (`-Version`, `-DryRun` on
  Windows), and the API reference has curl examples.
- **SLOs for team accounts.** Team-restricted accounts see and manage the SLOs made of their own
  monitors; burn-rate alerts are attached to a monitor and link to their SLO.

### Changed

- **Refreshes back off on errors.** Every panel that refreshes on its own now goes through one
  poller, which slows down while the server does not answer and pauses in a hidden tab.
- **Translations reviewed.** The texts added since 0.19.0 were reread in the eight other languages
  (terminology, typography, register).

- **Monitors list in the style of Alerts.** A smaller toolbar (search, Filter, Compact/Tiles, a
  folder button and Select), "Add a monitor" in the page header, one column header above the list,
  folder headers like the Alerts groups (a quiet problem count only while folded), rows with the
  name over `address · Kind`. Every state is the same circle, with a glyph inside when it is not up
  (× down, ! misconfigured, a dot pending). The alert bell sits next to the name; the Response
  column is gone; the Site column only shows with two sites or more.
- **Sub-monitors inside their machine.** Services found by the agent (Docker, databases…) and
  monitors on the same host as a machine fold under it, behind a chevron with their count; a
  machine opens by itself when something under it needs attention. Under its machine a monitor
  shows only its own part of the name.
- **Wall: only what matters.** The headline and the pigeons' sign count only the red problems;
  advisories are listed but not counted ("Nothing critical" when they are the only ones). Info
  alerts, alerts building up and acknowledged alerts are never shown, and a monitor whose only alert
  is one of those is no longer counted as down. The music player sits in the bottom band, level with
  the figures, and no longer hides the pigeons.
- **Wall weather in Settings.** The chosen city shows as a card (name, region, temperature, Remove);
  the search says why it fails; the wall asks again after a minute when the weather service has not
  answered yet.
- **Monitor page.** Title, cards, paddings and sub-headings follow the rest of the console.

### Fixed

- **Last 24 h was empty in the monitors table.** The history was only loaded for the tiles view.

## 0.19.0 — 2026-11-19

### Added

- **Accent colour.** Administrators pick the accent of the whole interface in Settings ›
  System: eight preset hues or any custom colour, shown straight away. It colours the solid
  buttons, focus rings, the active side bar item and tab underline, active filter chips, links,
  switches, checkboxes, selected alert rows, the setup progress bar and the first chart series; the hue is adjusted for the light and the dark console so
  the text on it keeps a 4.5:1 contrast and the fill stands out from the surface. Status colours
  (red, amber, green) never change. Stored on the instance (`accent` in `/api/instance/settings`)
  and included in the backup.
- **Email server in Settings.** Settings › Notifications › Email server takes one SMTP server for the
  instance (host, port, STARTTLS / TLS / none, username, password, sender address and name), with
  "Send a test email" that shows the server's own error when it fails. The password is stored
  encrypted, never shown again and backed up with the other secrets. The `DUMBMONIT_SMTP_*`
  variables can set it instead; the setting is then read-only.
- **Email subscriptions in one switch.** A status page offers email subscriptions with "Let visitors
  subscribe by email", sent through the email server: no notification channel to create first. A
  page that used an email channel keeps it (it still wins while enabled), and SMS, webhook and Slack
  subscriptions are unchanged. Scheduled reports also fall back on the email server when no email
  channel is enabled.

- **An SLA tab in Status.** The availability report is the **SLA** tab of Status, next to Reports
  (administrators; `/sla` and `/reports/sla` forward there, query included). Status › Reports keeps
  only the scheduled reports (the SLA ones too) and their history. Set the period, the monitors, the
  template (Summary or Detailed) and the options in a form that uses the whole page, then take the
  report out directly: **Download PDF**, **Print** (a printable sheet opens in a new tab and starts
  the print dialog), CSV or Schedule. There is no on-screen preview of the report. The options stay in the address, so a setup can be
  linked; Schedule opens a new scheduled SLA report prefilled with them. Also in the command palette.
- **Monitor picker for SLA reports.** Search, groups with a checkbox each (half-checked when only some
  of their monitors are in), All and None, and one line saying how many monitors are covered. A whole
  group is kept as the group, so monitors added to it later are covered too.
- **Report logo.** The logo at the top of an SLA report is now a choice: automatic (the client's, else
  the status page's, as before), the client's, the status page's, a logo uploaded for reports
  (`GET`/`PUT`/`DELETE /api/reports/logo`, PNG or JPEG up to 256 KiB, stored in the database and in
  the backup as `report_logo`), or none. The layout field is `logo` (`auto`, `client`, `page`,
  `custom`, `none`), and so is the `logo` parameter of `GET /api/reports/sla` (`true` and `false`
  still work). The report data (`format=json`) gives `logo_url`. PNG logos with a palette now go in
  the PDF too.
- **The app's own calendar.** Every date and time field (silences, mutes, maintenance and incident
  dates, on-call rotations and overrides, quiet hours, log search, SLA period) uses a calendar and a
  time box in the app's theme instead of the device's picker: full keyboard (arrows, Page Up/Down,
  Home/End, Escape), month and day names in the interface language, the week starting where the
  language says, 40px targets. The SLA period has shortcuts: last 7 or 30 days, this month, last
  month, last quarter. Values sent to the API are unchanged.
- **Swiss cross.** A "Made in Switzerland" cross beside the name on the sign-in page, with a tagline
  under it: "Monitoring with Swiss precision" (translated in the nine languages). It is not shown
  inside the app.
- **Incidents of the week, on the overview.** A compact block in the right-hand column, beside
  "Needs attention", shows how many incidents the last seven days had (an incident starts when an
  alert fires and ends when it resolves), how long they stayed open, the figures of the week before,
  one bar per day (heights relative to a floor of four, so one incident is not a huge bar) and the
  monitor behind the most of them; long durations read "32 d 7 h". It fills the height of
  "Needs attention" (six rows, then "See all"). It replaces the "Alerts, last 7 days" chart.
- **Coming up, on the overview.** Under the incidents, what is about to become a problem, most
  urgent first (up to six rows, then "See all"): certificates, domains, secrets, licences and keys
  that expire, disks the forecast says will be full ("~11 days"), backups that are late or about to
  be (Proxmox, Proxmox Backup Server, Veeam, Kopia, Duplicati, Synology, TrueNAS, Hetzner, Immich,
  Plakar, restic and Borg repositories), critical vulnerabilities (one row per monitor, when the CVE
  feature is on) and a DumbMonit update when one is published. Each row names what and where, one
  line of context and the date as words ("in 6 days", "3 days ago"). Nothing due: the same card, with "Nothing due in the next 30 days" and a line on what is watched
  (certificates, domains, disks, backups, vulnerabilities).
  `GET /api/deadlines?upcoming=true` adds the `disk` and `backup` kinds (and a `value` field: used
  percent, or days since the last success); without the parameter the answer is unchanged.

- **A two-letter code for each location.** A location has a "Badge code" (two letters or digits,
  upper case, no accents): the first two letters of its name by default ("CR" for Crissier), editable
  in the location form, and kept in backups. Existing locations get theirs from their name when the
  server updates. The Monitors list shows it as a small pill (the full name on hover).

### Changed

- **A plainer sign-in page.** A wrong password shows only "Wrong username or password."; the
  "lost password" note is gone, and the footer reads "Open source, MIT" (the name is already at the
  top). Monitors: the Map tab comes last.
- **No icon in page titles.** The access screen of a protected status page no longer puts a padlock
  or a sign-in icon before its title, like every other page title.


- **Monitors list, a real table.** The list has a header line and fixed columns that line up on
  every row: a status mark whose shape tells the state (filled circle online, square offline,
  triangle misconfigured, diamond pending, hollow ring disabled; the name of the state and the last
  error on hover), the name over the kind of monitor and its address, Site, Last 24 h (24 hourly
  segments: green all good, orange some checks failed, red down, grey no data), Response, the
  security grade, Checked (compact age, the full date on hover) and the alerts. The columns fold with
  the width of the list, header and rows together; on a phone only the status, the name, Checked
  and the alerts remain.
- **Tiles, plainer.** Tiles are bordered cards like the rest of the app: no shadow, light that
  follows the pointer, lift or staggered entrance.
- **Selection and folders.** "Select" and "Create folder" are labelled buttons. The selection bar
  keeps enable, disable, move to folder and delete in view and puts location, "Reached through" and
  the CVE check in one "More" menu.
- **Tag filter in one control.** The row of tag chips is now one button that shows the chosen tags on
  one line ("prod, db +1") and opens a searchable checklist, with a × to clear.

- **SLA report forms line up with the rest of the settings.** Same field heights, labels, grid and
  spacing as the other forms; the template, kind and frequency choices are 40px segmented controls;
  the layout options no longer sit in a box inside a box. The printable page is now the SLA tab of Status.

- **A tidier map.** Monitors › Map is laid out as a clean tree: a device with many dependants
  gets them in a compact grid of up to eight per row, joined by square lines (one bus, short drops)
  instead of a fan of long diagonals. Each site frame is as big as its content and the sites sit side
  by side, so a small site no longer leaves a hole beside a big one; a site without links is a small
  grid. A device placed by a link to another site sits under the device it is cabled to in its own
  site rather than alone at the bottom. Links between sites are a single curve between the facing
  edges of the two frames, without the junction circles.
- **The map legend behind a button.** The legend under the map is replaced by a "Legend" button in
  the map's toolbar. Its panel explains the circles, the state badges, the site frames and only the
  kinds of link the map actually draws (plus the load scale with the weathermap on).
- **On-call schedules are optional.** The On-call tab of Alerts, the "DumbMonit on-call" channel type
  and the on-call step of the setup wizard are hidden until you turn on **On-call schedules** in
  Settings › System (for teams that take turns handling alerts at night and on weekends). Turned off,
  alerts no longer open escalations through on-call channels and go out as they would without
  on-call; schedules, policies and channels are kept, just inactive. An instance that already has a
  schedule, an escalation policy or an on-call channel is upgraded with the setting turned on. The
  setting is part of the backup (`instance` section) and of `GET`/`PUT /api/instance/settings`
  (`oncall_enabled`).
- **A plainer overview.** The "health river" and the grid of monitor tiles give way to "Coming up";
  what is wrong is listed once, under "Needs attention". The p95 figure and the "Week ahead" line are
  gone from the overview (the p95 still has its chart; expiry dates stay on Status › Reports and on
  each monitor).
- **Calmer monitor header.** The monitor page header is a flat surface with one main action (Probe
  now) and a Settings gear. The gear opens a menu, every entry with an icon: snooze with its durations,
  enable or disable, logs, then Settings, then Delete (apart, in the danger tone). This replaces the row of icon
  buttons, the "..." menu and the strip under the name. The security badge no longer shows in grey
  when a monitor has no security grade. Rules ignored on a monitor are no longer listed under its
  alerts.

- **Swiss cross.** A small "Made in Switzerland" cross after the version number at the foot of the
  page and beside the name on the sign-in page, and a tagline under it: "Monitoring with Swiss
  precision" (translated in the nine languages).
- **SLA reports you can shape.** When you download an availability report, or in a monthly SLA
  schedule, "Customize the report" chooses the template (Detailed, or a one-to-two-page Summary:
  overall availability against the objective, availability by group or monitor, major incidents,
  total downtime), the paper (A4 or US Letter), the sections (key figures, availability chart,
  monitors, incidents, maintenance windows, response times, notes), a title, free notes, whether the
  logo is shown, and which monitors or groups are covered. Scheduled reports keep these options, and
  so do backups. The report also lists the maintenance windows of the period.
- **Printable report page.** "Open printable page" shows the same report in the browser; printing it
  gives only the report, black on white, with table headers repeated on each page.

- **SLA PDF made for paper.** Wider print margins, no background fills (outlines and rules only),
  table headers repeated on every page, the name and period at the top of each following page, a
  bar chart of availability with the objective marked, and statuses that read in black and white
  (bad ones in bold). A status page used to brand the report now brings its logo too.


- **White-label status pages.** A "Hide DumbMonit branding" switch per status page: the public
  page then names nothing of DumbMonit, not even in the browser tab (title and icon), the phone
  shortcut name or the page served before the app loads. The tab icon becomes the page's logo, or
  no icon. Saved in backups and GitOps files (`hide_branding`).

- **A two-pane status page editor.** Settings on the left, a live preview on the right drawn
  exactly like the public page, from what is not saved yet (title, colours, logo, groups,
  monitors, white label). Groups and monitors are reordered by dragging their grip, or with their
  Move up / Move down buttons from the keyboard; monitors are added to a group from its own
  search box. Save and Cancel stay at the bottom, and leaving with unsaved changes asks first.
  On phones and tablets, Settings and Preview become two tabs. Replaces the previous form.
- **A plainer overview health panel.** The "health river" gives way to a grid of small tiles, one
  per monitor (state as a shape and a colour, problems first, shrinking from 10 to 500 monitors),
  and, below, only what is wrong: each failing monitor with its last 24 hours, how long it has
  been down and its last error. When all is well, one calm line.

- **Calmer monitor header.** The monitor page header is a flat surface with one main action (Probe now) and Settings; silencing, logs, the on/off switch and Delete sit in a quiet strip below, replacing the row of icon buttons and the "..." menu. Rules ignored on a monitor are no longer listed under its alerts.
- **Clearer, more detailed Alerts panel.** Each alert row now unfolds with what used to need a trip
  to the monitor: how long it has lasted, the monitor and its address, the rule, the current value
  against its limit, the last check and last data received, the probe error, notifications sent and
  the latest state changes. The list refreshes every 10 seconds while the tab is open without
  losing the open row, groups or selection, with a discreet "Updated … ago" and a refresh button.
  The acknowledged group no longer shows a count.

### Fixed

- **Email over STARTTLS hardened.** `lettre` 0.11.24 fixes a STARTTLS reply injection that let a
  man-in-the-middle make a rejected message look sent (RUSTSEC-2026-0560 to 0564).
- **Settings tabs open again.** The tabs of Settings pointed to `/settings/{id}` literally, so
  only the first one could be reached; the wall's device chips had the same broken link.

- **Wall: no more "building up" or acknowledged alerts.** Alerts that have not triggered yet and
  alerts someone has acknowledged are no longer listed on the wall, and no longer count in its
  headline, weather or pigeons.
- **No more blocked font or 401 on first launch.** Fonts are never inlined as `data:` URIs (the
  Content Security Policy only allows files from the server), and the update check is only asked
  once signed in.

## 0.18.0 — 2026-11-17

### Added

- **Outside weather on the wall.** An administrator can pick a city (searched by name) and a unit
  (°C or °F) in Settings → Wall display → Wall weather; the wall then shows a small icon and the
  outside temperature to the right of the date. The DumbMonit server asks Open-Meteo (free, no key)
  and caches the answer for ten minutes; browsers never contact it. Off until a city is chosen, and
  silent when the service does not answer. The setting is part of backups.

- **CVE check per monitor, in bulk.** On Monitors › List, select several monitors and use
  "CVE check" to turn the known-vulnerability check on or off for all of them at once (turning it
  off asks for a second click; a toast reports the result with an Undo). The same switch is on each
  monitor's form. A monitor with the check off is no longer inventoried and its results leave the
  CVE list, summary and alerts; they come back when it is turned on again. It is on by default,
  included in backups, and exposed as `cve_scan` on the monitor API and through
  `POST /api/security/cves/targets`.
- **Agent updates by waves.** Beyond "canary agents first", an administrator can order the fleet in
  successive waves (a number of agents, a share of the fleet, a site, a folder or a tag), set the
  delay between waves, and let the rollout stop by itself when too many agents of a wave fail or
  roll back. A rollout can be paused and resumed, and an agent whose updates are off keeps its
  version. Nothing changes until waves are configured. The settings are part of the backup
  (`PUT /api/agent/updates/rollout`, `POST .../pause`, `POST .../resume`).

- **Integration packs read more APIs.** `format: xml` (converted to JSON, with `lists` for elements
  that are always lists), `date:` for metrics that are dates (written in Unix seconds, compared with
  `time()` by rules), `optional: true` for sources a role or a licence may refuse, `each` to read a
  list nested in each discovered row, `"*"` in a `map` for every other text value, and a `session`
  opened before the sources and always closed after them.

### Changed

- **Documentation is now English only.** The translated pages are gone; the interface stays translated in nine languages.
- **Public status pages: leaner, in the console's own look.** The page uses the console's tokens,
  surfaces and type, tighter header, banner and service rows, in the light or dark of the visitor's
  system (the page's Theme setting still forces one). The history bar's colour legend is gone: hover,
  focus or tap a segment for a tooltip with the date, the state in words, the downtime and the
  incidents of that day. The pigeon animation, the summary line, the per-period uptime figures under
  each service, the "Simple mode" setting and every mention of the product (footer, version tag)
  are removed from the page; each service keeps its uptime on its row. The API still accepts
  `simple`.
- **A clearer "Add a monitor" screen.** The "Most common" block is gone: every integration now sits
  under a category (servers, network, virtualization, storage, databases, web, checks, mail, metrics
  and logs, security, cloud, apps, media and home, community packs). The search box has filter chips
  that combine with the text: by category, no login needed, beta and community packs. A beta
  integration shows a **Beta** badge instead of "(beta)" in its name, a line at the top explains it,
  and community packs get their own badge and a short explanation with a link to the docs. The
  catalogue (`GET /api/collectors`) gains a `beta` field.
- **A leaner wall.** The health river, the mean time to resolve, the response time and the on-call
  rota are gone from the wall (the home page keeps the river). The strip along the foot keeps three
  figures: monitors up, availability and open alerts. The wall is always Night: the Day theme and
  its button are removed, and a saved or linked `light`/`day` choice reads as Night.
- **Immich: stale-device check limited to phones and tablets, for every user.** Browsers and
  computers no longer count in the device metrics, the "Client device stale" rule or the monitor's
  table; only iOS and Android app sessions do. With an administrator API key (plus the
  `adminUser.read` and `adminSession.read` permissions), the phones of all users are read, each
  labelled with its owner; without them the key owner's own devices are read as before. Existing
  monitors keep working unchanged.
- **Overview, "Needs attention".** Ages read "3d ago", "2h ago" (number glued to the unit, spaced
  with a non-breaking space where the language does so) and are larger and darker. An alert row has
  a labelled "Acknowledge" button: it stops the reminders until the alert resolves and takes the row
  out of the list; the alert stays on the Alerts page, where it can be un-acknowledged.
- **"Acknowledge" on a monitor row of "Needs attention".** The small cross menu now ends with
  "Acknowledge": seen, I am on it. The row leaves the list and nothing is sent for that monitor
  until it answers again; the server then lifts the acknowledgement by itself, so the next outage
  notifies as usual. While it lasts it shows on the monitor's page ("Snoozed until it is back to
  normal", with Lift) and in the maintenance windows. New schedule kind `recovery` on
  `POST /api/alerts/silences`; it is not counted as planned maintenance on public status pages,
  agent updates or automatic remediation.
- **The health river fills its card:** strips take the available height, and more of them show when
  there is room, at any width.
- The monitor-count lines ("reporting, unreachable, suppressed by parent" and the severity
  breakdown) are gone from the wall header, next to the problem total; the "suppressed by parent"
  counter no longer appears anywhere.
- The "Scan my network" descriptions no longer say it only finds SNMP devices: the scan finds live
  devices, checks their open ports and recognises products.

- **Unraid goes deeper.** New readings: licence state and type, trial and OS-update expiry dates,
  uptime, CPU, memory and swap use. New built-in rules: a crashed VM, unread Unraid alerts, an array
  almost full (95 %), memory above 95 %, a licence problem, a trial ending within 3 days and OS
  updates ending within 30 days.
- **pfSense goes deeper.** New readings: firewall state table (entries, limit, percent used) and
  CARP status with its maintenance mode. New built-in rules: state table above 80 %, mbuf clusters
  above 90 %, temperature above 85 °C, CPU above 90 %, swap above 50 %, interface errors and CARP
  left in maintenance mode. The two new readings need two optional privileges on the API user
  (`/api/v2/firewall/states/size` and `/api/v2/status/carp`); without them everything else keeps
  working.
- **Veeam goes deeper.** New readings: whether each repository is online (API revision `1.2-rev0`
  and later) and the state of the configuration backup (enabled, encrypted, age of the last
  success). New built-in rules: repository offline, invalid licence, configuration backup disabled
  and configuration backup older than 7 days.
- **vSphere goes deeper.** New readings per VM: number of snapshots, age of the oldest one and
  whether disks need consolidation. New built-in rules: a snapshot older than 3 days and a VM
  waiting for consolidation.
- **Docs: every built-in rule of ten integrations is now listed, in nine languages.** The pages for
  Proxmox VE, Proxmox Backup Server, TrueNAS, Synology, Unraid, UniFi Network, pfSense, OPNsense,
  Veeam and vSphere each carry the full table of their rules (threshold, delay, severity, reminder)
  and a "Known limits" section; the rules reference gains 68 rows that were missing, and a few
  broken or incomplete tables in the translations are repaired.
- **Agent signing key setup is one step shorter.** `scripts/agent-signing-key.sh` now appends the
  new public key to the list of accepted keys (rotation keeps the old ones) and prints the exact
  `gh secret set AGENT_SIGNING_KEY -R selfhostr/dumbmonit` command; a release built without the
  secret now says so in the job summary as well as in an annotation.
- **Your first alert, in the setup wizard.** The wizard now opens on one screen with the whole
  road to a first alert: type one address (an URL becomes a website check, a host a ping,
  `host:port` a TCP port), pick where alerts go in one click (ntfy with a private topic already
  filled in, Discord, Telegram, email, webhook, or any other channel), then **Send a test alert**.
  It replaces the separate "Get notified" step. New docs page:
  [First alert in five minutes](https://dumbmonit.selfhostr.io/docs/install/quickstart/).
- **First-run stopwatch.** The instance records, once, when it started without an account, when
  the administrator was created, the first monitor, the first channel, the first message delivered
  (a test counts) and the first real alert delivered. Shown in Settings → System → About → First
  run and in `GET /api/onboarding` (`first_run`). Kept on the instance only, never sent anywhere,
  not part of backups; instances set up by an older version stay empty.


- **A new monitor is probed at once.** Creating, editing or resuming a monitor wakes the scheduler,
  and a monitor added while the server runs gets its first probe right away instead of after up
  to 15 s of reload plus up to a whole interval. Large imports keep the usual spreading after the
  first twenty.
- **Shorter waits before the first message, same protection against false alarms.** On new
  instances, *Service down* fires after two minutes of failed checks instead of three (still at
  least three failures in a row at the default interval) and *Monitor unreachable* confirms its
  three-minute threshold on the next 30 s cycle instead of waiting one more minute. Rules already
  in place keep their delays. The default grouping window drops from 60 s to 30 s (one evaluation
  cycle) for instances that never changed it. A website that goes down is now reported in under
  4 minutes, a silent device in under 4.5 minutes (5.5 minutes before).
- **Notification channels:** a new channel left unnamed takes the name of its kind.

- **One typeface family everywhere: Inter and JetBrains Mono.** The console, the status pages, the
  topology exports and the documentation now use Inter (headings in semibold) and JetBrains Mono
  for code and figures, replacing Geist and Bricolage Grotesque. Both are open source (SIL OFL 1.1)
  and served from DumbMonit itself; the documentation no longer loads anything from Google Fonts.

### Removed

- **Screenshots of website changes.** The website-change monitor no longer takes screenshots, and
  the optional headless Chromium (`DUMBMONIT_BROWSER_URL`, the `browser` service of the Compose
  examples) is no longer used: you can remove both from your `docker-compose.yml`. Text and HTML
  comparison, the before/after line diff and alerts are unchanged. Screenshots already stored are
  deleted at startup, and their database column is dropped.

### Fixed

- **Vaultwarden 1.37.** Disabled accounts and accounts without two-step login are counted again
  (the admin user list now uses `userEnabled` and `twoFactorEnabled`; both spellings are read).
  The item count, which Vaultwarden no longer lists, is left out instead of showing a false 0. The
  version shown is Vaultwarden's own (`/api/version`), not the Bitwarden compatibility version. A
  saved admin session is dropped as soon as the admin token changes or Vaultwarden refuses it,
  instead of staying in use for up to 15 minutes.
- **Frigate.** Free storage was published in megabytes under a name ending in `_bytes`; it is now in
  bytes. An expired session token (they last 24 hours) now gets a message that says so and points
  to port 5000, which needs none.
- **Prowlarr.** The monitor no longer calls `/api/v1/diskspace`, which Prowlarr does not have: no
  more warning in the log and a permanent `scrape_errors` of 1 on a healthy Prowlarr. The disk
  figures and the "Prowlarr disk almost full" rule, which could never have data, are gone
  (Sonarr, Radarr and Lidarr keep theirs). An already installed instance keeps the unused rule
  until you delete it.
- **MinIO.** The uptime comes back on recent releases (they publish it on the cluster page instead
  of the node page), and the `commit` label of `version_info` is left out when empty.
- **Omada.** The controller's error message in a refused-client error no longer ends with a doubled
  full stop.
- **Misleading authentication messages.** A refused request (HTTP 403) no longer claims the
  "credentials were accepted": it says the token or key is wrong or expired, or lacks permission.
  qBittorrent now asks for the WebUI user name and password instead of "the token".
- **Kubernetes installation.** A Helm chart (`deploy/helm/dumbmonit`, published as
  `oci://ghcr.io/selfhostr/charts/dumbmonit` with each release) and equivalent plain manifests
  (`deploy/kubernetes`). One replica (SQLite has a single writer), a volume for `/data`, a web
  Service with an optional Ingress, and a separate Service for the mTLS agent channel that never
  goes through a TLS-terminating proxy. Non-root, read-only root filesystem, HTTPS health probes,
  optional NetworkPolicy and PodDisruptionBudget, external VictoriaMetrics. CI lints, renders and
  validates it with kubeconform. See the new Kubernetes page in the installation guide.
- **A relay keeps probing through a WAN outage, and loses nothing.** The relay keeps a copy of its
  schedule (monitors, intervals, credentials), refreshed every few minutes from
  `GET /api/agent/relay/plan` and stored encrypted next to its binding secret (AES-256-GCM, random
  key of its own, readable by the agent account only). When the server has not answered for about
  35 s, the relay schedules its site's monitors itself; each result goes to a disk buffer, written
  as it comes. Once the server is back, it takes the scheduling back and the relay sends the
  results in batches (`POST /api/agent/relay/backlog`, at most 200, with a pause between them),
  with their original timestamps: the site's graphs fill in. Each result has a sequence number, so
  a batch sent twice is not written twice. A result probed online but not reported (link dropped
  in between) is kept the same way. Switching relay mode off erases schedule, key and backlog; a
  relay whose token or certificate is refused erases its schedule at once.
- **Agents buffer on disk during an outage.** As soon as a send fails, what was waiting in memory
  goes to a disk buffer (`spool/` next to the binding secret), and every following cycle is written
  there as it is collected — checksummed records, flushed to disk, torn records dropped at the
  next start: a power cut during the outage loses nothing already collected. Bounded by
  `buffer_max_mb` (`DUMBMONIT_AGENT_BUFFER_MAX_MB`, default 256 MB, compressed; shared three
  quarters / one quarter with the relay's results); the oldest go first and
  `agent_dropped_samples` / `agent_relay_dropped_results` count the loss; `0` keeps memory only.
  Nothing is written while the server answers. New metrics `agent_buffer_disk_bytes`,
  `agent_relay_buffered_results`, `agent_relay_dropped_results`.
- **One alert for a site whose relay is unreachable.** The relay's own message reads *relay
  unreachable: no measurement for …*, shown on the room monitor as *Relay unreachable for …*; its
  devices stay `suppressed` behind it as before.
- **Standby server (active/passive), off by default.** With `DUMBMONIT_HA_DIR` (a directory both
  servers write, NFS or SMB), `DUMBMONIT_HA_NODE` and `DUMBMONIT_HA_ROLE` (`primary`/`standby`), a
  second server waits on another machine. A lease file says which one is active: the active server
  renews it every 10 s and stops at once (exit 75, restarted as the standby) if another holds it.
  Every `DUMBMONIT_HA_SNAPSHOT_SECS` (30) it publishes a consistent copy of its database; the
  standby copies it, checks its SHA-256, its integrity and that its own instance secret decrypts
  it, and meanwhile opens neither its database nor a port and probes nothing. It becomes active on
  `dumbmonit ha promote` (refused while the active one renews its lease, unless `--force`), on its
  own after `DUMBMONIT_HA_TAKEOVER_MINUTES` without a heartbeat (the active server fences itself
  after half of it), or at once for the primary when the lease was released by a clean stop. The
  agent authority, the HTTPS certificate and every credential are in the database: agents reach
  the new active server without re-enrolment. `dumbmonit ha status` shows both sides. Requires a
  VictoriaMetrics shared by both (`DUMBMONIT_VM_URL`) and the same instance secret. See
  [High availability](docs/install/high-availability.md), with a two-node Compose example and why
  Litestream and LiteFS were not chosen.
- **Agents: backup servers.** `server_urls` in `agent.yaml` (or `DUMBMONIT_AGENT_URLS`) lists the
  servers after `server_url`/`tls_url`, which keep their meaning. After three failed attempts in a
  row the agent moves to the next address with the same certificate, tries the primary every two
  minutes and goes back as soon as it answers as an active server. The machine page shows which
  server it reports to and since when (migration 0242).
- **Plan for PostgreSQL as an option** (not implemented): what it would take and cost, in
  [docs/development/postgresql-plan.md](docs/development/postgresql-plan.md).
- **One port for a remote site.** The agent port (8443) now also serves `install.sh`, `install.ps1`
  and the agent binaries, without a client certificate (like enrolment). The install command shown
  for a relay uses that port only: script, binary and encrypted channel come from
  `https://<server>:8443`, pinned by the key of its certificate and the SHA-256 of each binary, so
  the web port can stay private. Deployment tools get the same command with
  `GET /api/agent/install?agent_port_only=true` (or `agent_port_only` when creating a token).
- **Reliable relay gateway.** A relay opens its gateway (8443) as soon as it connects, and at once
  when it is chosen for an install or its gateway is changed: the server ends its long poll and the
  relay reports right away, instead of at its next batch. The relay then tests its own gateway at
  the address the site dials, through its tunnel to the server, and reports the result: the add
  screen shows the command for the site's machines once that test passes, or explains what failed
  (retried every minute). The relay install command opens the gateway port on the local firewall,
  to the local subnet only (firewalld or ufw, Windows firewall with `LocalSubnet`), says so, and
  `--uninstall` (or a remote uninstall) removes the rule; `--no-firewall` opts out.
  `docker-compose.agent.yml` now publishes 8443 for relays (`DUMBMONIT_AGENT_GATEWAY_PUBLISH` to
  bind it to one address). Relays installed earlier keep a gateway they never opened closed.
- **Dedicated address for agents: `DUMBMONIT_AGENT_PUBLIC_URL`.** For example
  `https://agents.example.com:443` behind an SNI passthrough sharing port 443 with websites. It
  wins over the browser's host and `DUMBMONIT_AGENT_PUBLIC_PORT` (still supported) in the install
  commands, and the channel announcement carries it, so agents installed without `--tls-url` use it
  too. Checked at startup (`https://host[:port]` only). The configuration reference has HAProxy and
  Traefik examples (TLS passed through, never terminated).
- **Agent behind an outbound proxy.** `proxy:` in `agent.yaml` (or `DUMBMONIT_AGENT_PROXY`):
  `http://[user:password@]host:port`, `none`, or `system` on Windows (the machine's WinHTTP proxy,
  then the Internet Explorer one of the service account); `no_proxy:` lists the hosts reached
  directly, `proxy_user` / `proxy_password` keep credentials out of the URL. Without the key,
  `HTTPS_PROXY` / `NO_PROXY` apply as before. The agent's TLS session crosses the proxy by
  `CONNECT`, end to end (client certificate and pinning unchanged); only `http://` proxies are
  accepted. The installers take `--proxy` / `--no-proxy` (`-Proxy`, `-NoProxy`) for their own
  downloads and write them to `agent.yaml`; `docker-compose.agent.yml` passes
  `DUMBMONIT_AGENT_PROXY`.
- **Optional single port: `DUMBMONIT_SINGLE_PORT=443`.** One more port serves the web interface,
  the API and the agent channel. Each connection is sorted on its TLS ClientHello: agents announce
  the ALPN protocol `dumbmonit-agent/1` and get the agent channel (client certificate, pinned
  authority, same routes and checks as 8443); everything else (browsers, `curl`, PowerShell over
  TLS 1.2 included) gets the interface and its certificate; plain HTTP gets the usual redirect.
  Install commands copied from the interface opened on that port use it for everything. 8080 and
  8443 stay open and remain the default: agents older than this release do not announce the
  protocol and keep using 8443, and new agents talking to an older server fall back to HTTP/1.1.
  The configuration reference and the network ports page have the Compose lines.
- **Multiplexed relays and HTTP/2 agents.** A relay now carries all the tunnels of its site in one
  outbound connection to the server (`Upgrade: dumbmonit-mux/1`, one yamux stream per agent
  connection) instead of one TCP + TLS connection each; every stream still holds the site agent's
  own TLS session, end to end. On the encrypted channel, agents negotiate HTTP/2, so batches, the
  command long poll and the relay long poll share a single connection (about a third of the
  sockets per agent). Limits are now settings: `DUMBMONIT_RELAY_MAX_TUNNELS` on the server (1024 by
  default, was a fixed 256, up to 4096) and `gateway_max_connections` on the relay (256 by default,
  was 64, up to 2048). Mixed versions keep working: an older server answers `426` and the relay
  falls back to one tunnel per connection (retried hourly); an older relay keeps opening tunnels,
  which the server still serves; the server offers HTTP/2 only to clients that announce the agent
  protocol, so installers and older agents still get HTTP/1.1.


- **authentik 2025.10 and later: workers and tasks are measured again.** authentik moved them to
  `/api/v3/tasks/workers/` and `/api/v3/tasks/schedules/`; DumbMonit reads those first and falls
  back to the old `/api/v3/admin/` routes on older versions, so the "no worker" and "task failed"
  rules work again. A route missing on both sides, or a web page instead of JSON, now counts as a
  scrape error instead of passing in silence.
- **Kopia: a normally started server is read.** DumbMonit now fetches the CSRF token the Kopia
  server requires (session cookie and `X-Kopia-Csrf-Token`), instead of reporting refused
  credentials. A wrong password and a missing CSRF token now give two different messages.
- **Keycloak 26.8.2 and later: the service account is accepted by the admin API.** The setup notice
  adds the `kc-admin-api` client scope Keycloak now requires, and the error names it when it is
  missing. `keycloak_admin_readable` is 0 when the admin API refuses the token, a realm whose
  clients the account cannot see (no `view-clients`) gets no session count and an error instead of
  a false zero, and the notice lists the per-realm roles and the optional `manage-realm` that the
  version, uptime and memory need.
- **Cisco Meraki, Palo Alto PAN-OS, SonicWall and UniFi Protect become community packs.** Written
  without a device to try them on, they leave the binary for `packs/meraki`, `packs/paloalto`,
  `packs/sonicwall` and `packs/unifiprotect`, which anyone can fix without waiting for a release.
  Existing monitors move to the pack's type (`pack.meraki`…) with their credential, settings and
  history; until the pack is installed (Settings → Integration packs) they say which one to install.
  The built-in rules of these types are removed: each pack installs its own. Meraki's
  *Organization* now takes the organization ID and its network filter is gone; PAN-OS needs an API
  key (no more user name and password) and no longer watches the last commit; UniFi Protect reads
  the official integration API with an API key, which reports cameras connected or not, but neither
  recording nor recorder disks. Aruba Central and QNAP stay built in (token from another host,
  session cookie in the URL).

## 0.17.1 — 2026-11-04

### Changed

- **DumbMonit moves to the `selfhostr` organization.** The repository is now
  `github.com/selfhostr/dumbmonit`, the images are `ghcr.io/selfhostr/dumbmonit` and
  `ghcr.io/selfhostr/dumbmonit-agent`, and the website and documentation live at
  `dumbmonit.selfhostr.io`. The old `ghcr.io/laupernoe` images receive no more updates:
  change the image name in your `docker-compose.yml` (an upgrade note in Settings shows the line).

- **Docs:** refreshed screenshots, no more public demo links.

### Fixed

- **Synology package behind a changed port or a reverse proxy.** The certificate pin shown for the
  package is now the one the address you opened actually serves (a trusted certificate needs no pin).
- **The Synology agent updates itself.** The package runs a writable copy of the agent, so a new server
  version brings the agent up to date without reinstalling the package. Modules that make no sense on
  DSM are no longer offered.
- **Add monitor:** no more relay checkbox or "several machines" option in the package flow, and the
  Active Directory deployment is its own choice in the picker.

## 0.17.0 — 2026-11-04

### Added

- **Remove an agent from the UI.** Deleting the monitor of a machine whose agent is
  online and accepts commands offers to remove the agent automatically: it stops
  and removes its service, binary and configuration (as `--uninstall` does), then
  the monitor is deleted. Administrator session only, recorded in the audit log
  (`POST /api/targets/{id}/agent/uninstall`). An agent in a container, or not
  installed by the install scripts, refuses; the manual commands stay available.
- **Synology package, deeper.** The DSM 7 package is attached to every release
  (x86_64 and aarch64) and the agent reads RAID and volume health, disks (model,
  temperature, wear, unreadable sectors), installed packages, SMB/NFS/SSH and the
  UPS, with alert rules for a degraded array, a read-only volume, a hot disk, growing
  bad sectors, SSD wear and a stopped package. The add-monitor page offers the package
  or the credentials, with the pin ready to copy.
- **Pre-releases from dev.** A tag `vX.Y.Z` on a commit that is not on main publishes
  a pre-release (images, agent binaries, `.spk`), never `latest`.
- **Deeper integrations and more alert rules** for Proxmox VE, Proxmox Backup Server,
  TrueNAS, UniFi, OPNsense, Tailscale, Pi-hole, AdGuard Home, Home Assistant, Jellyfin,
  Plex, Immich, Nextcloud, PostgreSQL and Synology (API): about 100 new default rules
  and many new metrics (certificates, backups, replication, DHCP, quotas, jobs, safety
  sensors, tasks and more). Field names come from the vendors' public APIs.
- **Motion and feedback.** Shared motion tokens, softer menus, toasts and panels, and a
  green confirmation on the action buttons when the action succeeded.

### Changed

- **Cleaner monitor pages.** Icon-only header actions with a gear for the settings, a
  lighter title line, and the agent settings (relay, logs, sentinel, services to watch,
  re-enrolment) moved to the monitor's settings. The "Allow re-enrolment" button acts
  in one click.
- **Simpler settings.** Six tabs (the former General tab is now in System), a password
  form behind a button, empty blocks collapsed, and no on-call contacts or hours in My
  account.
- **No default site.** A device without a site stays "No site"; only devices with a site
  appear on the map, and there is no map until a site exists. The NAS fleet view is
  gone: filter the monitors list instead.
- **The documentation lives on the website.** The app no longer carries help texts: each
  screen has a link to its page on dumbmonit.app/docs, rewritten step by step.
- **Home banner.** The pigeon is the one of the logo, sitting in the sky.

### Fixed

- The agent troubleshooting commands, the Docker Compose block and a one-click
  re-enrolment on the agent install page.
- The Synology installer's fields are readable, and its pin comes from the add-monitor page.

## 0.16.0 — 2026-11-03

### Added

- **NAS fleet.** With two or more Synology NAS monitored, the monitors page shows
  "N NAS, M healthy" and a one-line-per-NAS view (model, DSM version, a verdict
  with an icon and a word, and the reason). Also a minimal Synology DSM 7 package
  (`packaging/synology/`) that installs the agent from Package Center.
- **Databases on agents.** Agents detect PostgreSQL, MySQL/MariaDB, SQL Server
  (including Express and named instances), HFSQL and MongoDB, and check the age of
  the latest backup file (read only, no credentials). Alert rules for an overdue
  backup and a stopped service.
- **Active Directory kit, simpler.** One command (`Unblock-File` and
  `-ExecutionPolicy Bypass`), an interactive menu in the script, a scope chooser in
  the wizard (all Windows servers including future ones, one OU, or a group), a
  token that never expires as an option, and an immediate refresh of every server
  with a live "X of N installed" check.
- **Sentinel.** A designated agent watches the main server (or another HTTPS
  instance) and sends its own alert through a webhook or ntfy when it stops
  answering, with the configuration kept on the agent so it survives restarts.
- **Network ports.** Settings > System lists the ports to open, what each is for,
  who must reach it, and whether it may face the Internet, with ready-to-copy
  `ports:` and `ufw` blocks.
- **Periodic discovery.** Scheduled network scans (6 h, 24 h, 7 days) feed a
  "To review" list; add or ignore several devices at once.
- **Copy as Markdown** on every documentation page, and a roadmap with votes
  (GitHub reactions) on the website.

### Changed

- Enrolment tokens are now opaque identifiers (`tok_…`), without a name to type or edit; existing tokens are renamed automatically, and the list shows which machine used each one.
- The app icon is back on its grey tile (favicon, logo, PNG icons, docs and website).
- Agent ports in the docs: readings and commands travel on 8443, 8080 serves the installer and the download.

### Fixed

- A push reminder for an alert already on screen replaces it silently instead of ringing again.
- The Active Directory script no longer fails with a security group (reader list) and reports the installer's real error.
- Install commands and the agent check that the encrypted port is reachable first, with a clear message.

### Security

- **Enrolment approval for new agents.** Settings > Agents > Enrolment approval:
  accept new machines automatically, require approval, or accept automatically
  when the host is in the AD domain of the token. New installations require
  approval for fleet tokens and accept single-use tokens; existing instances keep
  accepting automatically. Waiting machines get no certificate, no measurement
  and no device until accepted (one by one or in bulk); rejected ones stay hidden
  24 hours; at most 200 wait at once (HTTP 429 beyond). The agent logs "waiting
  for approval" and retries.
- **Enrolment alerts and rate limit.** One grouped notification per minute for
  new enrolments (count and first five names), and at most 60 enrolments per
  token per hour by default (HTTP 429 and an "enrolment burst" alert beyond).
- **Idle fleet tokens go to sleep.** A fleet token that enrolled no machine for
  30 days (setting) stops enrolling, a notification is sent, and "Reactivate" in
  the token list puts it back. Enrolled machines keep reporting. See
  docs/install/agent-security.md.
- **The web port is HTTPS only.** Plain HTTP requests are redirected. Agent install
  commands are `https` with the certificate pinned. Reverse proxies must connect
  over HTTPS.

## 0.15.0 — 2026-11-02

### Removed

- **Custom dashboards.** The Dashboards page, its API (`/api/dashboards`,
  templates and previews), the dashboard section of backups and the demo's two
  sample dashboards are gone; the metrics explorer stays, without its "Add to a
  dashboard" action. Existing dashboards stay in the database but are no longer
  read, shown or exported. Backups made before still restore everything else.

### Added

- **Wall music is back** (Spotify Connect, a shared link, Settings › Wall display
  › Wall music, `/api/music/*`, kept settings read again), with a small "Now
  playing" dock on the wall and play / pause (`POST /api/music/spotify/playback`);
  the security policy opens only Spotify's player, script and covers and the
  three embedded players, never on status pages.
- **Configuration changes after an update.** Some versions need a change in the
  `docker-compose.yml` that an update never makes for you (the first one: publish
  port `8443`, the encrypted agent channel, introduced in 0.14.0). The server now
  keeps a catalogue of these changes per version, with the explanation, the
  block to copy and, when it can, an automatic check (does the agent port answer
  from the server?). The first time an administrator opens DumbMonit after an
  update that leaves changes pending, a window lists them. **Done** closes a
  change (checking again first), **I'll do it later** leaves a reminder in the
  corner of every page until it is dismissed, and a closed change never comes
  back for its version. A change a check finds missing is listed even for an
  instance updated long ago. The full list is in **Settings → About**; closed
  changes are part of the backup. New routes `GET /api/upgrade-notes`,
  `POST /api/upgrade-notes/close` and `POST /api/upgrade-notes/announce`
  (administrator session).

- **Machine health on Windows.** The agent now fills the machine health card on
  Windows too: top processes by CPU and memory, processor queue length, memory
  pages per second and disk queue length (`agent_windows_*`, shown among the
  current values), and the clock offset and synchronisation read from
  `w32tm /query /status /verbose` (same `agent_clock_*` series as on Linux).
- **Switch panel for Omada and Aruba Central.** Switches managed by an Omada
  controller or by Aruba Central show their ports (state, speed, PoE) in the
  switch panel, like SNMP switches.
- **ENTITY-SENSOR-MIB sensors in SNMP profiles.** A new `entity-sensors` profile
  reads temperatures, voltages, currents, fan speeds and power from ENTITY-SENSOR-MIB, with
  the scale and precision each sensor reports.
- **Restart markers on device charts.** Host reboots (uptime going back) and
  container restarts are marked on the charts of the device page.
- **Expiries in deadlines.** OVH services report their expiry date and are listed
  in deadlines; the Veeam support contract has an expiry rule and a deadline.
- **Region map.** Azure and Infomaniak resources carry a region label and are
  placed on the region map.
- **Hyper Backup in the backup matrix.** Synology Hyper Backup tasks appear in the
  backup history and matrix.

### Security

- **HTTPS on the web port itself.** Port 8080 now speaks HTTP and HTTPS at once
  (told apart by the first byte), so nothing new needs publishing. TLS 1.3 and
  TLS 1.2 with ECDHE + AEAD suites only, hybrid post-quantum key exchange
  (X25519MLKEM768) first. Bring your own certificate with
  `DUMBMONIT_TLS_CERT` / `DUMBMONIT_TLS_KEY` (re-read when the files change or on
  `SIGHUP`), or use the self-signed one created at first start (its key stored
  encrypted, its fingerprint in the log and in Settings › System › HTTPS and
  encryption). `DUMBMONIT_TLS=off` restores plain HTTP only.
- **Redirect to HTTPS on new installations.** A browser opening the interface
  over plain HTTP, straight to the server, is sent to HTTPS on the same address
  and port. Upgraded instances keep plain HTTP until an administrator turns the
  redirect on (or `DUMBMONIT_HTTPS_REDIRECT`); a banner says when a session
  travels in clear. The API, install scripts, agent downloads, metrics, status
  pages, the loopback and anything behind a reverse proxy (`X-Forwarded-*`) are
  never redirected.
- **Stricter headers and cookies.** HSTS on HTTPS responses;
  `Cross-Origin-Opener-Policy`, `Cross-Origin-Resource-Policy`,
  `Permissions-Policy`, `X-Permitted-Cross-Domain-Policies`,
  `Origin-Agent-Cluster`, and `Cache-Control: no-store` on API answers. The
  session cookie is `SameSite=Strict`, and over HTTPS `__Host-dumbmonit_session`
  with `Secure`.
- **What still travels in clear, listed.** Settings › System › HTTPS and
  encryption lists every connection in clear or without certificate checks:
  external VictoriaMetrics, OIDC, LDAP, SAML, monitors (`insecure_tls`, SNMP
  v1/v2c or v3 without privacy, credentials to `http://`), notification
  channels (plain SMTP, `http://` URLs), log destinations, agents still allowed
  on the plain channel, unsigned agent updates.
- The SAML sign-in URL must now be `https://` (loopback excepted).
- Password hashes use explicit OWASP Argon2id parameters (19 MiB, 2 passes).
- A restored backup no longer brings back a status page website link that the
  API would refuse.

### Agents

- **The add-an-agent screen checks the encrypted channel first.** The server
  dials its own agent port at the address the install command carries; when it
  is not published, filtered or leads elsewhere, the screen shows the exact
  `ports:` line (`"<public port>:<listen port>"`) and the firewall commands
  instead of a command that would fail. Through a relay, it waits until the
  relay's gateway listens and reminds which port to open on the relay. The
  install scripts print the same diagnosis instead of a bare "server
  unreachable".
- Over self-signed HTTPS, the Linux/macOS install command pins the server's
  public key (`curl --pinnedpubkey`), and the script downloads over HTTPS
  checked by it (`--pinned-key=`).
- **Updates blocked by unsigned builds are said up front.** Settings › Agents ›
  Agent updates shows *Updates blocked: unsigned builds* and how to unblock;
  agents show *Blocked: unsigned build* instead of a refusal after the fact.
  `scripts/agent-signing-key.sh` creates the Ed25519 signing key (see
  docs/development/agent-signing.md).

### Changed

- **Left menu.** It stays in place while the page scrolls; hovering the logo
  turns it into the expand button (the collapse button sits next to the name
  once open), Ctrl+B (⌘B on a Mac) toggles it. Settings moved to the bottom
  with Wall mode, Docs and GitHub; wall mode is no longer in the top bar. The
  logo and the app icons have a night-sky background instead of plain black.
- **Needs attention.** "Silence 1 h" became a small cross that mutes the monitor
  for 1 h, 8 h, 24 h or until a date you pick, with **Unmute** on the row.
- **First-run guide.** The step list no longer runs over the form, and the
  pigeon says a word at each step (and on the add-a-monitor page).

- **Section tabs.** One tab strip (in the address as `?tab=`, keyboard, sticky on
  phones) now groups the secondary pages. Monitors: List, Map, Logs and Security;
  Alerts: Now, History, Rules, Automation (log, runbooks, actions, policies) and
  On-call, with the maintenance windows folded under Now; Status: Pages and
  Reports. The old `/map`, `/logs`, `/security`, `/actions` and `/reports` pages
  forward to their tab, and `/alerts#scheduled`, `#oncall`, `#history`, `#rules`
  still land on the right one.
- **Calmer screens.** A monitor's page shows five alert lines and a link to the
  full history (Alerts › History is paged, fifty lines at a time, and opens
  filtered to that monitor). A disabled monitor shows one notice instead of
  empty panels. The twenty-odd switches of a monitor type sit in one compact
  panel, and long option lists get three sub-headings.
- **Words.** "Monitor" everywhere for the watched thing, "Snooze" for a quick
  pause, "Maintenance" for a planned window, "Hide resolved" instead of "Clear all
  resolved".
- **Faster first load.** The interface loads the messages of the language in use
  instead of the nine (about 4 MB of JavaScript less), identical reads started at
  the same moment share one request, and the overview's figures are no longer
  fetched three times on arrival.
- **The wall is a picture again.** `/wall` opens on Paris by default (the
  rooftop, the Eiffel Tower, the pigeons: Gaston holding a sign with the number
  of problems, Mimi and her croissant, Jules on the lamp post) instead of a
  black board. The sky follows the real hour; the weather follows the network
  (clear, clouds, rain, then a thunderstorm in a real outage). The verdict,
  the clock and the date are huge, the problems come as tiles, then every
  monitor as a small tile; the five fleet figures and the health river move to
  a quiet strip along the foot of the screen. Night (default) and Day themes;
  New York, Tokyo and Dubai stay night scenes. The default city and theme are
  set in Settings › Wall display (remembered per browser), overridden by `?city=`
  and `?theme=` and by the Backdrop and Theme buttons on the wall; `none` is
  still a choice. The scenes are loaded on demand, still on a phone or in a
  hidden tab, and a still picture under reduced motion.
- **Status pages show their scene by default.** A page whose scene list is empty
  now draws Paris unless Simple mode is on.
- **A complete public demo.** The demo (`DUMBMONIT_DEMO=1`) now fills every
  page but log search. Two clients in MSP mode: the homelab, now with UniFi, Kopia,
  DNS checks and an iSCSI LUN on the Synology NAS, and a small architecture
  office in Geneva with a Windows domain controller (machine health card),
  Veeam Backup & Replication 13, an Omada network, Microsoft 365 and Entra ID,
  polled through a relay agent placed in the office. The Linux agent reports
  the full machine health card (top processes, pressure, inodes, clock). The
  seed also fills teams and folders, accounts, on-call rotas and escalation
  policies, silences, runbooks, scheduled reports, more
  notification channels (never used), sites on the world map with the relay
  link, known vulnerabilities (never downloaded in the demo), four status
  pages, one per night scene, with an ongoing incident and a planned
  maintenance. The backfilled history of backup jobs runs once a day, so the
  backup matrix reads one run per day. The wall shows the night city closest to
  the viewer by default in the demo. Log search stays off: the demo has no log
  store.

- **A fuller demo.** The demo estate now carries 30 days of history (last week
  at five-minute resolution) and shows what the recent releases added: charts
  on every monitor, latency and p95 columns filled, 30-day availability below
  100 % for monitors that are down, a storage forecast ("full in about N
  days", shown in the console's Forecast panel), a core switch with ports and
  weathermap traffic, a threat map fed by made-up CrowdSec and Cloudflare
  counts, domain and licence deadlines, a backup matrix with a few failed
  nights, a new device found by the network scan, and two status pages with
  Paris and Tokyo night scenes. Everything is computed in memory from a fixed
  seed.
- **Terraform provider.** Built with Go 1.27.3 and up-to-date dependencies
  (gRPC, `golang.org/x/net`, `x/text`, `x/sys`), which closes the open advisories
  on them; a new workflow builds, vets and scans it with `govulncheck`.
- **arm64 images for stable releases.** Each stable release also gets
  linux/arm64 server and agent images, built on a native ARM runner; pre-releases
  and `:edge` stay amd64 only.

### Fixed

- A monitor page no longer fails with "Could not load the metrics — rated is not
  defined" for the kinds that chart counters as rates.

- **Agent self-update.** The trial run of a freshly downloaded agent
  (`--version`) is tried again when Linux briefly reports the file as busy
  (ETXTBSY), instead of failing the update.

## 0.14.2 — 2026-10-28

### Added

#### Device pages

- **Device pages show only the charts that matter.** Every integration now
  declares its metrics (unit, counter or gauge) and its views in the catalogue
  (`GET /api/collectors`, new `metrics` and `views` fields): a row of current
  values, then at most four charts, with busiest-entity rankings where one curve
  per guest, mailbox or port would be unreadable. Everything else stays one click
  away under **All measurements**. SNMP profiles can declare `label`, `unit`,
  `entity`, `view` and `view_title` per metric.
- **Catalogue rankings and heatmaps** use the shared chart kit: a `topn` view is a
  ranked list, a `heatmap` view spreads its busiest entities over the period.
- **Richer charts** on a device page: alert-rule threshold lines, markers for the
  device's alerts and resolutions, one cursor shared by all its charts, a
  "Compare to last week" switch (dashed overlay) and a mirrored in/out view for
  interface traffic.
- **Switch panel** on the page of an SNMP switch, a UniFi console and a MikroTik
  router: the faceplate of every port (link, speed, PoE, errors, shape and word
  for each state), the selected port's traffic in/out, errors of the day, LLDP/CDP
  neighbour and native VLAN, and a heatmap of every port's traffic over 24 hours.
  The `ethernet-switch` SNMP profile reads every physical port, the native VLAN
  (Q-BRIDGE-MIB) and PoE (POWER-ETHERNET-MIB); UniFi publishes the ports of its
  switches and gateways (`port_table`, `lldp_table`).
- **Machine health card** at the top of an agent host's page: CPU, memory and disk
  gauges with one-hour curves, a per-core heatmap, the ten heaviest processes by
  CPU and memory, kernel pressure (PSI), OOM kills, inode usage and clock drift,
  each with a short explanation. The Linux agent now reports these causes of a
  slow machine (process names only, never command lines).

#### Capacity and alerting

- **Fill-up forecasts for every integration.** A new built-in rule, *Storage
  filling up*, watches every capacity metric DumbMonit collects (agent
  filesystems and ZFS pools, SNMP storage, Proxmox storages and pools, backup
  datastores, TrueNAS, Synology, QNAP, Unraid, Ceph, vSphere and Nutanix
  storage, appliance disks, Microsoft 365 licences, UPS battery runtime…) and
  alerts when one will be full within 30 days at its current growth rate: info
  first, warning under 14 days, critical under 7, speaking again at each step.
  The growth is a robust fit over the last week that ignores gaps and restarts
  after a cleanup, an expansion or a quota reset. `GET /api/targets/{id}/forecasts`
  returns the per-entity forecast (used, size, growth per day, days to full,
  confidence).
- Capacity bars say when they will be full: each agent disk ("Full in about 23
  days at this pace") and each NAS volume, from the same forecasts. Filesystem
  inodes reported by the Linux agent are a forecast family too
  (`filesystem_inodes`).
- **Drift alerts.** Two built-in rules compare probe response times and the
  share of 5xx answers (reverse proxies, Cloudflare) with the usual value for
  the same hour over the previous four weeks, and alert at three times the
  usual, with a minimum value, a minimum gap and a minimum duration so that
  small or short-lived wobbles stay quiet. New rule types `forecast` and `drift`
  are available to custom rules.
- **iSCSI-aware storage.** A Synology volume that hosts a thick-provisioned
  iSCSI LUN no longer alerts as "almost full": the volume fill alert and the
  fill-up forecast now use the effective usage (without thick reservations),
  identical to the raw usage when there is no LUN. New built-in rules warn
  about thin LUN over-allocation (more space promised than the volume has
  free) and thin LUNs almost full. The Synology panel shows the volume as
  reserved space plus data and lists each LUN with its type, size, real usage
  and the monitor that uses it — matched by name and size, or linked by hand
  (`PUT /api/targets/{id}/luns/{lun}/consumer`, saved in backups). TrueNAS
  zvols are listed the same way. `GET /api/targets/{id}/luns` returns it all.
- **Deadlines timeline** on the Reports page: domains, certificates, Entra
  application secrets, Infomaniak products, Tailscale keys and licenses (FortiGate,
  Meraki, Palo Alto, Veeam, GitLab) on one 90-day axis, with the soonest as a
  list on phones. Each monitor page shows its own expiry dates. Served by the new
  `GET /api/deadlines` (soonest first, `target` and `max_days` filters).
- **Domain changes**: the domain monitor now reads the name servers and
  fingerprints them and the registrar. New default rules alert on a change of
  name servers, a change of registrar, and DNSSEC lost.

#### Maps

- **Weathermap on the topology map.** Links between switches show their load: the
  width and tint follow the port utilization (rate over port speed), the label
  spells `412 Mb/s · 41 %` (always from 50 %, on hover or focus otherwise), a port
  that loses frames is dashed, dots move along the link in the direction of the
  busiest flow (still with reduced motion), and a link behind a down device is
  greyed out. Clicking a link opens its rates each way, errors and the last hour.
  A **Traffic** toggle sits next to **Group by subnet**; the list view shows the
  load of each link; on a phone the map falls back to a list of the busiest links.
  `GET /api/topology` links carry an optional `traffic` object, and
  `GET /api/targets/{id}/port-traffic` returns the one-hour curve of a link's ports.
- **Threat map.** The Security page opens with a world map of the attacks your
  defences stopped, shaded by country: CrowdSec alerts of the last 24 hours, the
  inbound connections blocked by an OPNsense firewall's live map, and Cloudflare
  threats by country. Countries only: no address leaves the server or is stored.
  The CrowdSec panel shows its own share. New route `GET /api/security/threats`.
- **CrowdSec machine login.** Besides the bouncer key, a CrowdSec monitor accepts
  a machine login (`cscli machines add`): DumbMonit then reads the local alerts and
  keeps their country of origin (`dumbmonit_crowdsec_alerts_by_country`).
- **Cloudflare threats by country** (`dumbmonit_cloudflare_country_threats`), read
  with the traffic analytics already collected.
- **One world map for every page.** Sites, cloud regions, threats and a
  firewall's live traffic share the same map: country shading, sized discs and
  links, a legend and the same data as a text list under it. The World view of
  the Map page links each relay agent's site to the main site, in the relay's
  state. AWS, Hetzner and OVHcloud panels map their regions and datacenters from a
  built-in table (AWS, Azure, Hetzner, OVHcloud, Infomaniak), with no request out.

#### Agents and relays

- **Agents behind a relay.** At a site behind a firewall, where only the relay
  agent goes out, servers can now run the full agent: they connect to the
  relay's **gateway** (TCP 8443 by default, on the site's network), which
  carries their connection to the server. The agent's TLS 1.3 session, client
  certificate, pinned authority, token and binding secret stay end to end
  between agent and server: the relay only copies ciphertext, through a tunnel
  it opens under its own client certificate, and cannot read, alter or
  impersonate anything. Enrolment, the install script and the binary (checked
  against the SHA-256 in the command) go through the relay too. Bounded
  connections and rate per tunnel, no open proxy, and a relay only carries
  machines of its own client (MSP).
- The server records the relay each agent connects through: shown on the
  agent's page, drawn as its parent on the topology map, and used for alert
  suppression (agents behind a relay that is down are `suppressed`, not down).
- Install commands through a relay: choose **Directly** or **Through
  &lt;relay&gt; (site)** when adding a server with the agent, in the Active
  Directory kit (**Route**), from a site in *Add by site*, or from the relay's
  page (**Install an agent through it**). `POST /api/agent/tokens`,
  `GET /api/agent/install` and `POST /api/agent/ad-kit` take `relay_id` and
  `relay_host`; the relay's *Relay* panel sets its gateway (port, address) and
  shows the agents connected through it.
- The add-an-agent flow does everything in place: token, Linux/macOS, Windows
  and Docker commands, an option for several machines, the wait for the first
  connection (`GET /api/agent/tokens/{id}/machines`), then naming, folder and
  site. The Active Directory kit is offered there too.
- Imports (Uptime Kuma, UptimeRobot, Gatus) can send the imported monitors
  through a relay (`via_agent`), and monitors added from a relay's network scan
  are probed through that relay. `GET /api/relays/kinds` lists the kinds a
  relay can probe; forms only offer *Reached through* for those.

#### Docker

- **Docker consumption**: the agent now reads each running container's
  statistics (one-shot `stats`, a bounded number in parallel, with a time
  budget) and reports CPU (% of a core), memory (cache excluded) against its
  limit, network and block I/O, and process count; `system/df` gives the disk
  taken by images, containers, volumes and build cache, and what a prune would
  free (read every ten minutes). The Docker panel shows CPU and memory meters
  on every row, a top-5 by CPU and by memory, and a "restart loop" badge for a
  container that restarted three times or more in fifteen minutes. Linux only,
  as the rest of the Docker module. `GET /api/targets/{id}/containers` gains
  `cpu_percent`, `memory_bytes`, `memory_limit_bytes` and `restarts_15m`.
- **Docker bulk actions**: tick containers (or use "select all" and the quick
  filters "no auto-update" / "no auto-restart") to enable or disable
  auto-update and auto-restart for all of them, or update them now. A failure
  is reported per container. New `PUT /api/targets/{id}/containers/policy`.
- Container auto-update/auto-restart policies are now part of the configuration
  backup.

#### Network and backups

- **Network watch**: scheduled network scans now flag a **MAC address change** (a new
  device on the address of a known device: spoofing or replaced hardware; alert rule
  `netscan_mac_change`, disabled by default), let you **ignore** a device, and draw
  each subnet as a **grid** (one tile per address: new, known, ignored, absent, free)
  with filters and an *Add as a monitor* action. Scheduled scans and the devices you
  marked known or ignored are part of the backup.
- **Backup matrix** (jobs x 30 days) on Veeam, Duplicati, Kopia, Synology Active
  Backup and Plakar, and on Proxmox Backup Server, which now shares the same
  component: one row per job, one cell per day (succeeded, warning, failed, not
  run), the age of the last success, and duration and size on hover. The days are
  rebuilt from the stored measurements.
- Veeam: last duration of each job, age of its last successful run and time to its
  next run; the new alert **Veeam backup too old** fires after two days without a
  success on a job scheduled at least daily.
- Veeam repository usage and the size of what Kopia and Duplicati keep are pinned
  among the charts of their device page.

### Changed

- **One interface.** The Homelab interface is gone: everyone gets the console
  (icon rail, header, context panel), with the pigeon logo. The overview opens on
  a thin night-sky banner whose one line says how things stand ("pve-02 is down.
  3 guests held back, alert sent." / "All 146 monitors up."), with a pigeon flying
  across it (tap it). Wall mode moved to a screen icon in the header and always
  shows the console's board. The setup wizard no longer asks for a mode and
  always offers its three optional steps; Settings no longer has a mode picker,
  a theme picker or an "Advanced" fold. Public status pages keep their light and
  dark themes.
- **Night scenes.** The status page banners are redrawn as four cities at night:
  Paris (the Eiffel Tower in its golden lights, the beam turning), Tokyo (Tokyo
  Tower, the Skytree, Mount Fuji), New York (the Empire State, whose crown takes
  the page's colour, and the Chrysler Building) and **Dubai** (the Burj Khalifa),
  which replaces the Matterhorn: stored pages move over (migration 0205), and
  backups or API calls naming `matterhorn` land on `dubai`. A starry sky, the
  moon lighting the buildings, lit windows and the weather following the page.
  The text over them always uses the dark colours, so it stays legible in the
  light theme. The wall can show the same cities behind its verdict and clock
  (**Backdrop**, off by default, or `?city=`).
- **Settings → Agents** keeps only instance settings: the encrypted channel
  (with the agents still on the plain channel), automatic agent updates, and
  the issued tokens with revocation. Adding agents, the agent list and the
  Active Directory kit moved to the add flow; no add flow sends you to Settings
  any more.
- The agent binary no longer embeds the integrations' view catalogue, which only
  the server's API serves (`catalog` feature of the collectors crate).
- Cloudflare: threats by country are read by a query of their own, so a refusal
  of that field never drops the traffic analytics.

### Removed

- The product mode (`product_mode`) in `GET /api/instance` and
  `/api/instance/settings`. Older clients and backups that still carry it are
  accepted; the field is ignored and no longer written.
- The Homelab overview (weather scene, briefing, last 7 days) and the Homelab
  wall (city scenes, music dock, widget zones).
- Wall music (Spotify Connect, shared link), wall news and wall widgets, with
  their Settings sections and API routes (`/api/music/*`, `/api/wall/news*`,
  `/api/wall/widgets*`). Their stored settings are left in place and ignored;
  the security policy no longer allows Spotify's player or any frame. Place
  search for locations (`/api/locations/geocode`) stays.

### Fixed

- Restoring a backup now also restores alert rules whose detection settings are
  the only thing that changed.

## 0.14.1 — 2026-10-28

### Added

- **Deploy with Active Directory** takes the name (FQDN) or address of the
  DumbMonit server the agents contact and, optionally, a DNS server that resolves
  it. Both are validated, written into the kit (servers that cannot resolve the
  name get it from that DNS server) and shown in the summary.
- The setup wizard offers **Deploy with Active Directory** directly in the first
  monitors step.
- Every agent install page (install command, relay, Active Directory) now states
  that agents talk to the server over the encrypted channel with an agent
  certificate (mTLS, TLS 1.3), and which port to open (the agent port, TCP 8443 by
  default, agent to server, also from another site).
- **Add a monitor by site.** *Add a monitor* (and the setup wizard's monitors
  step) now asks where it is first: a location of the world map, or no site.
  The page then proposes what to add there, namely devices a network scan found
  through the site's relay agent that nobody monitors yet (one click creates them)
  and the monitor types that fit the site, all pre-filled with the site's relay
  agent, location and folder. The full list of types stays below. In MSP mode
  only the current client's sites are offered.
- **Dashboard templates.** **New from a template** on the Dashboards page offers ten
  ready-made dashboards that fill themselves with your own devices: homelab overview,
  Linux and Windows servers, network, Proxmox and virtualization, storage and backups,
  websites and TLS, Active Directory, Kubernetes, Docker hosts, and SLA. Narrow one to a
  device type, folder, site or client, check the live preview, and create it. A template
  with no device to feed it is dimmed, with the reason. Templates are served by the server
  (`GET /api/dashboards/templates` and `…/{id}/preview`), limited to the devices the
  account can see.
- **Enterprise wall mode.** With the instance in Enterprise mode, `/wall` shows a very dark board in Geist: the verdict and the clock, the five fleet figures, the health river, open alerts and who is on call.

### Changed

- **Security page, compact.** CVEs now show as a dense gallery of short cards
  instead of long per-device lists, with a one-line counter strip and foldable
  group headers. A switch picks the pivot: **by CVE** (each CVE once, with the
  machines it touches, severity, exploited or not, fix available or not) or
  **by machine** (each machine once, with its CVEs). Click a CVE to filter the
  machines, or a machine to filter its CVEs. Quick filters: severity, state,
  exploited, fix available, ignored, folder, client (MSP mode) and a search
  box (CVE ID, package, machine). Pivot, filters and focus live in the URL.
- **Active Directory findings** use two columns on wide screens and fold long
  descriptions behind "Show more".
- **Fewer, better themes.** Status pages keep four banner scenes (Paris, Tokyo, New York, the Matterhorn) and the Homelab wall four backdrops (Paris, New York, Tokyo, Zermatt). The others were retired and fold onto the nearest one: existing pages (migration 0200), backups, API calls and saved or linked `?city=` choices all land on a kept scene. The wall's **OLED** theme is gone (a saved `oled` reads as Night).
- **Enterprise rail.** The account button (your initials) moved to the foot of the rail, just above Settings, and the documentation and GitHub buttons are back at the bottom.
- **Status pages leave Settings.** They are a destination of their own, **Status pages** (`/status`, editor at `/status/<id>`) on the Enterprise rail and under **More** in Homelab. `/settings/status` and its anchors forward there.
- **A Reports page.** The SLA export of a period (with the client in MSP mode), the scheduled reports and a sending history are together on **Reports** (`/reports`, Enterprise rail and **More**); they left Settings, and `/settings/reports` forwards. The Settings tab is now just **Notifications**.
- The status page scene picker shows its four scenes at once, without search
  or paging; the retired OLED wall palettes are gone.

### Fixed

- A monitor's page no longer prints a whole certificate (the Active Directory
  `ca_cert` option) over its header: option chips show one line, cut with an
  ellipsis and the value on hover, a PEM as "PEM". `credential_public` also drops
  any long, multi-line or PEM value.
- Restricted (MSP client) accounts: the dashboard template preview no longer
  names a site where they have no device, and is now open to them (it only
  reads the devices they see).
- The agent channel note and the Active Directory deployment plan show the
  server's real public agent port (`DUMBMONIT_AGENT_PUBLIC_PORT`, or the listen
  port) instead of 8443.

## 0.14.0 — 2026-10-28

### Added

- **Two product modes, and a setup wizard.** An administrator picks how the
  interface looks, at first launch or in **Settings → General**, and can switch
  at any time without losing anything:
  - **Homelab** (the default, and what existing instances keep) is the familiar
    interface made simpler: four destinations in the bar and everything else
    under **More** and the command palette, the rarely used sections of each
    Settings tab folded behind **Advanced**, and device forms that show fewer
    fields up front. Light and dark themes as before.
  - **Enterprise** is a new, very dark console (Geist type): an icon rail, a
    header with breadcrumb, **LIVE**, time range and the command palette, and a
    context panel on the right that shows what needs attention, the monitor you
    picked, the nearest forecast and who gets told. Its overview has a band of
    five figures (monitors up, 30-day availability, p95, open alerts, MTTR), a
    **health river** of every monitor over the range, and a dense monitor table
    with state, type and text filters, optional columns and keyboard
    navigation (`j` / `k`, `Enter`, `o`, `i` for the panel, `g m`, `g x`, `g l`).
  - The **setup wizard** opens after the first administrator signs in, and again
    from Settings → General: mode, instance name, language and time zone, a
    first notification channel with a test, first monitors (network scan, import
    or by hand), an agent; in Enterprise mode, optional steps for single sign-on
    and teams, on-call and retention. Every step can be skipped.
  - API: `GET /api/instance` (public: mode and whether setup is done),
    `GET`/`PUT /api/instance/settings`. The settings travel with the backup.

- **Multi-client (MSP) mode, with per-client reports.** Settings → Team & access
  → Clients puts clients above teams and folders. Every monitor, status page and
  agent token belongs to a client; channels, alert rules, maintenance windows and
  report schedules belong to a client or are shared by the instance. Off by
  default: everything existing goes to a Default client and a single-customer
  instance sees no change. On, admins become MSP administrators who pick a client
  in the header and get an overview of every client (alerts, quota), and other
  accounts only see the clients they belong to, enforced by the server like teams
  (closed route list, lists, details, metrics, alerts, rules, status pages,
  reports, logos, Web Push; everything else refused). A client's channel only
  hears about its monitors, its rules and maintenance windows only touch them, an
  agent token only enrols into its client, and moving a monitor takes its
  dependents and cuts any link left between clients. Simple device quotas,
  identity-provider group → client mapping, a logo shown on the client's status
  pages and in its SLA report, and the monthly SLA report (PDF, CSV) emailed to
  the client's contacts. Backups carry clients and what belongs to them.
  Shared dashboards, on-call schedules and escalation policies, runbooks and
  remediation actions also belong to a client or to the instance; a client's
  action never runs on another client's monitor. With a client picked, the MSP
  administrator's lists, run log and log search follow that client. SCIM groups
  named on a client bring their members into it. The client switcher sits in
  the header of both product modes.

- **Cloud integrations.** Eight new monitor types read the cloud services a small
  team depends on, with read-only credentials and built-in alert rules grouped per
  product: **Microsoft 365** (service health and incidents, licences, risky users),
  **Microsoft Entra ID** (application secrets and certificates about to expire,
  administrators without MFA, AD Connect sync older than 3 hours), **Microsoft Azure**
  (Resource Health and active Azure Monitor alerts), **AWS CloudWatch** (EC2 status
  checks and CPU, RDS, alarms in ALARM state; SigV4 signing built in),
  **Cloudflare** (zones, tunnels, certificates, 5xx rate, load balancers),
  **Hetzner Cloud** (servers and their metrics, volumes, backups), **OVHcloud**
  (VPS and dedicated servers, maintenance) and **Infomaniak** (products and expiry).
  Each has a page in the documentation (English and French) with the minimal rights
  and the ports to open.
- **Custom dashboards and a metrics explorer.** Build dashboards from widgets on a 12-column grid: chart (MetricsQL), single value with warning and critical levels, state of a monitor folder, active alerts, and Markdown notes. Drag, resize and reorder with mouse, touch or keyboard; phones get a single column. Each dashboard saves its time range and refresh interval. Dashboards are personal (any account) or shared (administrators), and travel with backups. The new metrics explorer (`/explore`) lists the `dumbmonit_*` metrics and their labels, completes names in a MetricsQL box, draws the result and adds it to a dashboard. New API: `/api/dashboards` and `/api/metrics/catalog`.

- **Application integrations (beta).** Eleven new monitor types, written from the vendors' API documentation and tested on realistic responses, not yet against live instances:
  - **Sonarr, Radarr, Lidarr and Prowlarr** (API key): health errors and warnings (the System → Status page), failing download clients and indexers, download queue errors, disk space, updates, and, for Prowlarr, indexers disabled after failures.
  - **qBittorrent** (WebUI session or allowed address): torrents in error or stalled, lost connectivity (firewalled, disconnected), speeds, free space, torrents by state.
  - **UniFi Protect** (local user): cameras offline or connected but not recording, NVR disks in failure, storage in use, recording switched off.
  - **Frigate** (internal API, optional bearer token): cameras that stopped delivering frames, detector speed and hangs, frame rates, recording storage, updates.
  - **Keycloak** (health checks, then an optional service-account client): readiness and database health, realms, active sessions and users per realm.
  - **authentik** (API token): readiness, workers, failed system tasks, disconnected outposts, updates, users.
  - **Vaultwarden** (public checks, optional admin token): liveness, version, open sign-ups, account counts. The admin session is kept between probes because its login is rate-limited.
  - **mailcow** (read-only API key): stopped containers, Postfix queue size and age, mail volume, mailboxes close to their quota.

  Thirty-nine built-in alert rules cover them (health errors, offline cameras, stuck queues, full disks, updates); each type has a setup guide and a documentation page in English and French. A host that does not answer is Monitor unreachable; a refused key or password is shown as a configuration error and not notified.
- **Five more integrations: SQL Server, Oracle, Elasticsearch / OpenSearch, InfluxDB and Kafka.**
  - **SQL Server**: databases that are not online, blocked requests, sessions
    against the limit, free space of the data volumes, SQL Server Agent jobs whose
    last run failed, and AlwaysOn replica health. A SQL login with read-only
    server rights; TDS over TLS in pure Rust (`tiberius`, no OpenSSL).
  - **Oracle**: instance state, tablespaces, sessions and processes, Data Guard
    lag, fast recovery area and failed scheduler jobs. Read through Oracle REST
    Data Services (ORDS), because Oracle's native protocol has no open pure-Rust
    client and OCI cannot ship in the static image.
  - **Elasticsearch / OpenSearch**: cluster status, unassigned shards, disk and
    JVM heap per node, with a user that only holds the `monitor` privilege.
  - **InfluxDB 2 and 3**: health, readiness, uptime, memory, descriptors and 5xx
    counters.
  - **Kafka**: brokers, controller, offline and under-replicated partitions,
    and the lag of the consumer groups, over a small hand-written client of the
    Kafka protocol (SASL/PLAIN over TLS; no librdkafka in the image).
  - Twenty-four default alert rules cover them, from a red cluster or an offline
    database to a failed job, a full volume or a consumer group falling behind.

- **Windows without an agent (WinRM).** A new `winrm` device type monitors a
  Windows server or PC through WS-Management and read-only WQL queries: nothing
  to install, nothing executed on the machine. HTTPS (5986) by default, NTLMv2 or
  Basic over HTTPS; unencrypted HTTP (5985) only when ticked explicitly. It
  reports the same `dumbmonit_*` metrics as the Windows agent (CPU, memory, swap,
  disks, uptime, `service_up`), the services you choose plus every stopped
  automatic service (with a built-in rule), and recent event log error counts per
  log and Event ID. Unreachable means down, a refused login is a configuration
  error. Works through a relay agent. Kerberos and pending updates are not
  supported; the docs cover the server preparation, the least-privilege account,
  ports and Group Policy.
- **Automatic layer-2 topology.** The Ethernet switch SNMP profile now reads LLDP
  and CDP neighbours, the bridge forwarding table, ARP and LAG membership; the map
  draws `l2` links between switches (with the port on each side, on hover and in
  the link panel) and from hosts to their access port, never on trunks or LAG
  members. Manual corrections keep priority. See Using the map.

- **Network configuration backup** (new `netconfig` device type, the way
  Oxidized or RANCID do it): the configuration of a switch, router or firewall
  is read over SSH or the device's API at a set interval, through a relay agent
  if needed, and a new version is kept only when it really changed, volatile
  lines (timestamps, counters, re-encrypted values) aside. Declarative profiles
  in `profiles/netconfig/` for Cisco IOS/IOS-XE and NX-OS, Aruba/HPE, MikroTik
  RouterOS (`/export`), Juniper Junos, FortiGate, pfSense and OPNsense
  (`config.xml` over SSH, or the OPNsense API), Ubiquiti EdgeOS/USG and UniFi
  devices, Stormshield SNS and Palo Alto PAN-OS (XML API), with prompt,
  paging and `enable` handling. No command can be typed in the interface.
  Versions are compressed and encrypted with the instance key, with a
  configurable retention; the device page shows the line diff between any two
  versions with `+`/`−` markers and secrets masked (passwords, SNMP
  communities, pre-shared keys). Only an administrator signed in can reveal
  secrets or download a version, both recorded in the audit log. The SSH host
  key is trusted on first use and pinned: a different key cuts the connection
  before any credential is sent, raises the **SSH host key changed** alert and
  waits for an administrator to accept it. New built-in rule **Network
  configuration changed**, new `ssh_login` credential (with an optional enable
  password). The instance backup carries the pinned host keys, and the
  configuration versions only when **Include network configuration versions**
  is ticked (off by default).
- **More service checks, scheduled jobs, Windows events and network inventory.**
  - Seven new service checks, each with its own form: **UDP** (send a datagram,
    optionally expect a reply), **SSH** (banner and version; an expected host key
    fingerprint fails the check when the key changes), **IMAP** and **POP3** (TLS,
    STARTTLS or none, greeting, optional login sent only over a trusted TLS
    session), **gRPC** (standard `grpc.health.v1` health check, TLS or h2c),
    **RADIUS** (Access-Request with a shared secret and a test account; Accept
    expected, a wrong secret is reported as such) and **SNMP value** (one OID,
    v2c or v3, with a range or an expected text). New failure reasons:
    `host_key`, `threshold`, `not_found`, `bad_secret`, `unhealthy`.
  - **HTTP response time breakdown**: DNS, connection, TLS, server processing and
    transfer are recorded as `dumbmonit_probe_http_phase_seconds{phase}` and shown
    stacked on the monitor page, with the split of the latest check.
  - **Cron job tracking** for heartbeat monitors: `/start`, `/success`, `/fail`
    and `/<exit code>` endpoints, the command output in the request body (last
    10 KB kept), the run duration, an expected schedule as a cron expression with
    a time zone and a grace period, and three built-in rules: missed, failed
    (with the exit code and the output) and running too long. The monitor page
    lists the runs; the docs give a shell wrapper with curl.
  - **Windows event log alerts**: rules per agent (log, source, event IDs,
    level, text or regex) are sent to Windows agents, which read the event log,
    rate-limit what matches and report it; three built-in rules raise an alert
    with the event's message. No rule is active by default; common examples
    (4625, 41 Kernel-Power, 7034…) are offered.
  - **New device and new port alerts**: scheduled network scans per subnet, run
    by the server or a relay agent, keep an inventory of devices (MAC, IP) and
    open ports. The first scan learns silently; later ones flag what is new until
    it is marked as known. The two built-in rules are off by default, at info
    severity.
- **Teams, per-folder rights, SAML 2.0 and SCIM 2.0.** Settings → Team & access
  groups accounts into teams and gives each team a level per folder of devices
  (subfolders included): read, operate (acknowledge, dismiss, maintenance) or
  manage (edit, add, delete devices). The global role stays the ceiling (viewer →
  read, operator → manage) and admins see everything. An account in a team only
  sees its folders, enforced by the server on every route: device lists and
  details, metric queries (filtered per device in VictoriaMetrics), alerts,
  history, silences, rules, map, locations, status pages, CVEs and Web Push;
  everything else, raw Prometheus/federate and the MCP endpoint included, is
  refused to team-restricted accounts and their API tokens. Teams can follow
  OIDC, LDAP and SAML groups. DumbMonit is now a SAML 2.0 service provider
  (metadata, SP- and optional IdP-initiated sign-in, a signed assertion or response required)
  and accepts SCIM 2.0 provisioning of users and groups from Entra ID and Okta.
  Teams travel in the backup. Guides for Entra ID, Okta, Keycloak and Authentik.
- **On-call, built in and free.** Alerts → On-call holds rotation schedules
  (daily, weekly or custom shifts, handoff time and time zone, DST-safe),
  stacked layers such as working hours over nights and weekends, one-off
  replacements ("X covers for Y from … to …", open to operators), a week and
  month calendar and who is on call now. Escalation policies chain steps (the
  person on call in a schedule, a named person or a channel), wait N minutes
  without an acknowledgement before the next step and repeat the chain K
  times; an acknowledgement by anyone, from the UI or a notification link,
  stops it, and a per-alert log shows who was called, when, how and who
  acknowledged. Policies plug into the existing routing through a new
  "DumbMonit on-call" channel type, so tag filters, minimum severity and
  per-rule channels apply unchanged. In Settings → My account each person adds
  their own contacts (their own ntfy, Pushover, Telegram… or their address on
  a team email, SMS, Signal or Telegram channel) and quiet hours (outside
  on-call duty only critical alerts get through), gets optional shift start and
  end notices, and an iCal link to subscribe to their shifts. Schedules,
  policies, contacts and preferences are part of backups. See
  [On-call](https://dumbmonit.readthedocs.io/en/latest/alerting/oncall/).
- **Configuration in YAML files (GitOps), a command-line tool and a Terraform
  provider.** One declarative file (`version: 1`) describes monitors and their
  folders, alert rules and per-monitor overrides, notification channels,
  maintenance windows and status pages, with the keys and references of the
  backup format. `POST /api/config/plan` shows what would be created, updated or
  deleted (field names only, never values), `POST /api/config/apply` does it in
  one transaction (`prune` deletes what a file manages and no longer declares;
  hand-made objects are never touched), `GET /api/config/export` writes the
  instance with every secret replaced by a `${VARIABLE}` or `${file:/path}`
  reference. Declared objects are marked *Managed by file* and refuse manual
  edits, like monitors managed by Docker labels; Settings → System →
  Configuration files exports, plans, applies and releases them.
  `DUMBMONIT_CONFIG_DIR` applies a watched folder at startup and on every
  change. New `dumbmonit-cli` binary (`login`, `export`, `plan`, `apply
  [--prune]`, `targets list`, `silence create`, `--json`), and a Terraform
  provider in `integrations/terraform-provider-dumbmonit` (monitors, channels,
  rules, maintenance windows, status pages, plus lookups).
- **Central logs: agents, syslog and SNMP traps, with alerts on patterns.** The
  Logs page now searches, besides DumbMonit's own logs, lines collected by agents
  (systemd journal, followed files with wildcards and rotation, Windows event log
  channels; switched on per machine from its device page, minimum level, bounded
  disk buffer, sent over the agent's usual channel), a built-in syslog server
  (UDP and TCP, RFC 3164 and 5424, port 5514, off by default) and an SNMP trap
  receiver (v1 and v2c, informs acknowledged, port 1162, off by default; OIDs
  named from the SNMP profiles). Senders are attached to devices by IP. Filter by
  source, device and level, open a device's logs from its page, and turn a search
  into a new *log pattern* alert rule (LogsQL filter, sliding window, line-count
  threshold, per device or overall) that goes through the normal alert engine and
  backups. Settings: `DUMBMONIT_SYSLOG_*`, `DUMBMONIT_TRAPS_*`,
  `DUMBMONIT_AGENT_LOGS=off` to forbid collection on a machine. SNMPv3 traps are
  not supported.
- **Any Prometheus exporter, and OpenTelemetry (OTLP/HTTP) reception.** A new
  "Prometheus exporter" monitor reads the `/metrics` page of node_exporter,
  windows_exporter, cAdvisor, blackbox_exporter or any other exporter, with
  presets for the common ones, basic or bearer authentication, optional relay
  agent, keep/ignore filters on metric names and a series limit; every series is
  stored, graphed in the explorer and usable in threshold rules. A new
  "OpenTelemetry source" monitor receives `POST /api/otlp/v1/metrics` (protobuf or
  JSON, gzip) from an OpenTelemetry Collector or an SDK, with a `write` API token
  and the `X-DumbMonit-Target` header: gauges, sums and histograms become series,
  unsupported points are reported back as rejected. `POST /api/otlp/v1/logs` relays
  logs to VictoriaLogs when it is enabled. OTLP over gRPC is not supported; the
  `otlphttp` exporter does the same job.

- **Status page subscribers by SMS, signed webhook or Slack.** Besides email,
  visitors of a public status page can follow it by text message (code
  confirmation, through a Vonage, Telnyx or ASPSMS channel you pick), by
  HMAC-signed webhook (confirmation request, secret shown once, outbound
  guard) or by Slack incoming webhook (test message with a confirmation link),
  all with double opt-in, one-click unsubscribe and the choice of the services
  to follow. Announcements can name the services they concern. Messages go
  through a retrying queue; sign-ups are rate limited per client, per page and
  globally (SMS more strictly) and need access to private pages. The editor
  lists subscribers by channel with masked numbers and URLs, exports CSV and
  removes subscribers; the channels a page opens are included in backups.
- **Automatic tickets: Jira, GLPI, Zammad, GitHub Issues and GitLab Issues.** Five new
  notification channels that keep one ticket per alert. An alert opening creates the
  ticket (title, description with a link to DumbMonit, priority from the severity); the
  external id is remembered per alert, so a reminder never opens a second ticket.
  Escalations, unacknowledged alerts, new findings and acknowledgements are added as
  comments; the resolution comments and closes the ticket (Jira transition name, GLPI
  status, Zammad state, GitHub/GitLab close). An optional delay reopens the closed
  ticket if the alert returns. Failures show in the channel's last error and transient
  ones are retried with backoff. The ticket link is shown on the alert
  (`tickets` in `GET /api/alerts`), and **Send test** creates then closes a test ticket.
- **Runbooks and remediation.** Markdown runbooks (HTML always shown as text) linked to an alert rule, a folder or a device type, shown under the alert, on the device page and as a link in notifications. Remediation actions from a closed catalogue — restart a systemd/Windows service or a Docker container through the agent, run a script declared on the machine itself (`actions.d` manifests), call a webhook — run by hand from an alert (operator and up) or automatically by a policy (after N minutes firing, attempt limits per window, never during maintenance or while a parent is down, stopped after two failures, armed in two steps). The agent refuses everything unless `actions: true`, runs nothing through a shell, checks a nonce and an expiry on every request, and bounds time and output. Every run is in an audit log (Actions page, alert, device). Runbooks, actions and policies are in backups; policies come back disarmed.

- **Network and storage integrations (beta).** New collectors written from the vendors' API documentation and not yet tested on real hardware: Cisco Meraki, TP-Link Omada, Aruba Central, Palo Alto PAN-OS, SonicWall SonicOS, QNAP, Ceph, MinIO, Kopia and Duplicati, each with built-in alert rules, a setup guide and a documentation page. WatchGuard Firebox, Stormshield SNS and HPE/Aruba switches are recognised through SNMP profiles and network discovery. Synology Active Backup was already covered by the Synology integration.

- **Probes from several locations, confirmed before alerting.** An uptime monitor
  (HTTP, TCP, ping, DNS, TLS, SMTP, SQL, MQTT, WebSocket, NTP) can now be probed
  by the server and one or more relay agents at once. It is down only when at
  least N of the locations fail (majority by default, configurable); a minority
  failing shows "degraded" without raising `service_down`. On the first failure
  every location re-checks at once, and only that confirmation is published.
  A silent, busy or older relay agent is left out of the quorum and flagged.
  Uptime, alerts and status pages use the decision; each location keeps its own
  series (`dumbmonit_probe_location_success{location}`,
  `dumbmonit_probe_location_duration_seconds`). The monitor page shows state and
  latency per location (on the world map when geolocated);
  `GET /api/targets/{id}/probe-locations` returns them. Backups carry the
  setting (relay agents by reference).
- **Correct the topology map, and DumbMonit learns from it.** Administrators
  click **Correct the map** on `/map`: drag a device onto the one it really
  depends on (or use **Attach** in its panel, by keyboard or on a phone), mark
  a link wrong so it is never deduced again, draw a link of a chosen type, move
  a node to another site or group it. An attachment can also become the
  device's declared parent for alert suppression (**Also use for alerts**,
  ticked by default). Undo and redo, a list of corrections with who made them,
  and each link says whether it was deduced, corrected by hand or set by a
  learned rule. From the corrections, simple deterministic rules are suggested
  (never applied on their own), such as "Devices in 10.0.5.0/24 depend on
  switch-core" or "Never draw *Through the firewall* links in this subnet";
  once applied they also place devices added later. Corrections and rules are
  included in backups. New routes under `/api/topology/corrections`,
  `/api/topology/rules` and `/api/topology/suggestions`.

- **Integrations, first batch.** Nine new notification channels, monitors created
  from Docker labels, three importers, Homepage support and passkeys:
  - *Notification channels*: WhatsApp (Meta Cloud API, and the free CallMeBot
    gateway), Threema Gateway (basic mode), Webex, Grafana OnCall, SIGNL4, and SMS
    through Vonage, Telnyx and ASPSMS. Tokens and secrets are encrypted and never
    sent back; each channel has its test button, and the chat channels carry the
    acknowledge and snooze links (the on-call and SMS ones leave that to the
    service or keep the message short).
  - *Docker labels*: an agent reads the `dumbmonit.*` labels of its containers
    (`enable`, `name`, `folder`, `tags`, `interval`, `http.url`, `tcp.port`,
    `ping.host`, `adopt`…) and the server creates, updates and archives the
    matching monitors, which are marked *Managed by Docker labels*, read-only until
    released, with an optional adoption of an existing monitor.
  - *Imports*: UptimeRobot (API key or CSV), Gatus (`config.yaml`) and
    Healthchecks.io (API v3, checks become heartbeats with their old ping URLs
    recalled for redirection), with the same preview-then-import flow as Uptime
    Kuma.
  - *Homepage and Homarr*: `GET /api/summary` returns flat counters readable with a
    read-only API token; the docs give the `services.yaml` block for Homepage's
    `customapi` widget and the Homarr options.
  - *Passkeys (WebAuthn)*: sign in with a passkey in place of password and
    second factor, and manage them (list, rename, remove) in Settings → Account &
    security. ES256, HTTPS required (except localhost), domain name as relying party
    ID. Checked in DumbMonit itself rather than with `webauthn-rs`, which needs
    OpenSSL.
- **The agent updates itself.** Each batch now tells the server the SHA-256
  of the running agent binary; when it differs from the binary of the
  server's own build for that platform (Linux x86_64/aarch64, FreeBSD,
  Windows), the reply offers it — the build decides, not only the version, so
  an `:edge` server aligns its agents too, and an agent newer than the server
  is never downgraded unless you ask. The agent downloads it through its own
  channel (encrypted and pinned when it has it), checks its SHA-256 and an
  Ed25519 signature against a release key compiled into the agent (unsigned
  builds are refused unless "Accept unsigned builds (development)" is on, and
  then only over the encrypted channel), runs it once with `--version`, keeps
  the old binary and swaps atomically: `exec` in place on Linux/FreeBSD, a
  helper that stops, swaps and restarts the service on Windows. If the new
  agent has no batch accepted within 2 minutes, or keeps stopping at startup,
  the old one comes back and the failure shows in the UI; that build is not
  retried until you click Update now. Settings → Agents → "Automatic agent
  updates": on by default (new and existing installations), per-agent
  override, window (any time, maintenance windows only, manual), canary agents
  first with the others N minutes later, Update now / Update all now, and each
  agent's version and status. Agents in Docker never replace themselves
  (update the image), `self_update: false` in agent.yaml opts a machine out,
  and agents installed before this version need one manual update. Linux and
  FreeBSD installs now keep the binary in `/usr/local/lib/dumbmonit-agent/`
  (symlinked from `/usr/local/bin`), the only folder the systemd unit lets the
  agent write. The release workflow signs the agent binaries when the
  `AGENT_SIGNING_KEY` secret is set (`<binary>.sig`, also served at
  `/download/<binary>.sig`); the binaries stay reproducible. The Active
  Directory kit no longer reinstalls (or downgrades) an agent that is as
  recent as the kit or newer, so it need not be re-run after a server
  upgrade.
- **Status pages and reports, batch 1.**
  - *Private status pages.* Each page now chooses who can see it: anyone with
    the link (default), anyone with a password of its own (Argon2id hash, signed
    12-hour access cookie, attempts rate-limited per address and page), or any
    signed-in DumbMonit account (local, LDAP or SSO). A page that is not public
    is never indexed or in the sitemap, and its JSON, badges, RSS and iCal
    feeds, logo and email subscription follow the same access. Backups carry it.
  - *Monthly SLA reports.* A report schedule can now be an **SLA report**: the
    previous calendar month as a PDF (availability per group and monitor, mean
    and 95th-percentile response time, incidents, optional objective met or
    missed) and two CSV files, attached to the email. The same report downloads
    on demand for any period of up to a year (Settings → Reports,
    `GET /api/reports/sla`). The PDF is written by DumbMonit itself (standard
    Helvetica fonts, no new dependency).
  - *Maintenance calendars.* An iCalendar feed of announced maintenance, public
    per status page (`/api/public/status/<address>/maintenance.ics`, following
    the page's access) and a private one for the whole instance protected by a
    rotatable token.
  - *Third-party providers.* A new **Third-party service status** monitor reads
    the public status page of a provider (Atlassian Statuspage JSON: Cloudflare,
    GitHub, Atlassian and others; RSS/Atom feeds such as AWS Health), with an
    optional component filter and a fail level, and fails when the provider is
    degraded. On a status page it appears as an **External** component. Microsoft
    365 needs the Graph API and is not covered.

### Fixed

- **Vonage SMS channels** could not be saved: the API key is now entered with the
  secrets (it was a plain setting the API refused to store in clear text).
- **Alerts: unreachable monitors.** Their rows now carry the same two icon
  buttons as other alerts (acknowledge and snooze) instead of a text "Open"
  button; opening the monitor is an icon with a label too.

## 0.13.6 — 2026-10-25

### Added

- **Data retention, long-term history and an embedded log store.** Settings →
  System → Data & retention sets the raw metrics retention (the embedded
  VictoriaMetrics restarts for a few seconds, writes are buffered; an external
  one is managed where it runs) and shows the space taken by `/data/vm`,
  `/data/vm-long`, `/data/vlogs`, the databases, logs and backups, the free
  space and the daily growth. A second, small embedded VictoriaMetrics
  (`/data/vm-long`, 64 MB of cache, 730 days by default) keeps 5-minute
  averages, minimums and maximums of availability, latency, CPU, memory, disk
  and traffic, plus success sums and counts so availability stays exact; the
  server fills it every minute and copies the existing raw history at first
  start. Graphs, status pages and reports whose range goes past the raw
  retention read from it automatically. An optional embedded VictoriaLogs
  v1.53.0 (`/data/vlogs`, off by default) receives the server's own logs,
  searchable with LogsQL on a new Logs page. New variables
  `DUMBMONIT_VM_LONG_URL`, `_LISTEN`, `_MEMORY`, `_RETENTION` and
  `DUMBMONIT_VLOGS_BINARY`, `_LISTEN`, `_MEMORY`; new docs pages Sizing and
  External VictoriaMetrics / cluster; a manual load-test workflow (1 000 or
  5 000 monitors).
- **Roadmap page on the website.** A new Roadmap page, in all nine languages, lists what is
  planned in delivery order and what has already shipped. It is generated from
  `site-src/data/roadmap.json`. It also shows what is in progress and two collapsible
  "Ideas" sections (features and integrations), with a link to GitHub Discussions.

- **Encrypted agent channel, ready for the Internet.** Agents and relay agents
  now report on a dedicated port (TCP 8443, `DUMBMONIT_AGENT_LISTEN`) with TLS
  1.3 only, post-quantum hybrid key exchange X25519MLKEM768 and a client
  certificate per machine: the agent generates its key on the machine, enrols
  once with its token and renews its 30-day certificate by itself; deleting a
  monitor revokes it at once. The server creates its own certificate authority
  at first start, and the install command carries its fingerprint, so an agent
  accepts no other server, even one with a valid public certificate, and never
  falls back to plain HTTP. Existing agents switch by themselves once updated
  (the plain channel announces the new one); Settings → Agents shows the
  channel of each agent, a "Require the encrypted channel" switch (on for new
  installations) and the authority rotation. `GET /api/agent/install` returns
  the install parameters for deployment tools. Publish port 8443 next to 8080
  (see the Compose file); nothing to open on the agents.
- **Security: CVE & vulnerabilities.** A new section lists the known CVEs of
  the software already monitored and says, per device, whether each one is
  vulnerable, patched or to check. The inventory comes from what collectors
  already report (Proxmox VE and its packages, PBS, OPNsense, Unraid, ESXi and
  vCenter, FortiOS, RouterOS, UniFi, Synology DSM, MDaemon, SecurityGateway and
  about twenty more products) and from a new daily inventory sent by the agent
  (Debian, Ubuntu, Alpine and RPM packages; Windows build and common
  programs). Sources: NVD by CPE, the Debian Security Tracker (backported fixes
  count as patched), OSV.dev and the CISA KEV catalog, read once a day in the
  background and cached for offline use; an optional NVD API key speeds it up.
  When the data cannot decide (vendor rebuilds, unbounded ranges) the verdict
  is "to check", never "vulnerable". Two new built-in rules alert on an
  exploited (KEV) or critical (CVSS 9+) vulnerability that is not patched; a
  CVE can be ignored per device to accept the risk. The device page shows its
  own CVEs. Off by default: nothing is sent anywhere until an administrator
  turns it on.
- **Deploy the agent to a whole Active Directory domain with one group policy.**
  Settings > Agents > "Deploy with Active Directory" creates a fleet enrollment
  token limited to the domain (reusable, 30 days by default, optional server
  cap) and downloads `Deploy-DumbMonit.ps1`. Run once on a domain controller
  (`-WhatIf` first), it checks its prerequisites, creates or updates the
  "DumbMonit Agent" group policy and links it to the servers' OU (optionally
  Domain Controllers, a security group filter, and the agent binary in SYSVOL
  for servers without outbound access). Each server then installs the agent as
  SYSTEM with the server's own install command, verifies its SHA-256, does
  nothing when it is already up to date, logs to the Application event log, and
  enrolls under its fully qualified name with its own identity, filed in the
  folder "Active Directory <domain>" with the `ad` tag and its OU. Only machines
  of the domain can enroll with the token; "Stop enrollments" closes it without
  cutting the servers already enrolled; `-UninstallAgents` and `-Remove` undo
  everything. The wizard shows the servers arriving live.
- **Map: services and agents hang under the VM they run on.** The map now reads
  the IP addresses the hypervisor reports for each guest (Proxmox guest agent,
  container interfaces, or the static `ipconfigN` / `netN ip=` configuration
  when the guest says nothing; VMware Tools' primary address on vSphere) and
  links every monitor aimed at one of them (HTTP, TCP, database…) to that guest
  with a "Runs on" link, instead of leaving it floating. When a guest's name
  matches no monitor, the only agent, ping or SNMP monitor at its address
  stands for the guest rather than a second box; an agent's reported host name
  also matches its guest. An address several guests report links nothing, and a
  declared parent always wins. The guest's addresses appear in its details
  panel and tooltip. Docker bridges and veth interfaces are no longer counted
  among a guest's addresses.
- **Map: Proxmox clusters, backups, firewalls and subnets.** A Proxmox cluster
  is drawn as cluster, one node per Proxmox node (online or offline), then its
  VMs and containers, stopped ones included; a single-node Proxmox keeps its
  guests directly under it. A monitor that matches a guest is drawn at that
  place, not twice. A Proxmox with a `pbs` storage is linked "Backed up to" the
  monitored PBS it targets (read from the storage configuration, nothing is
  drawn without the right to read it), and a PBS and a Proxmox VE monitor that
  point at the same machine are tied by a "Same host" link instead of sitting
  apart under the same name. Firewalls (OPNsense, pfSense, FortiGate, Sophos,
  MikroTik) lead their site, and the devices of the networks they serve hang
  under them with a "Through the firewall" link (a declared parent always wins).
  A new "Group by subnet" switch frames each site by subnet, with the VLAN and
  its name when the firewall reports them ("Unknown network" otherwise), and the
  list view shows the subnet. Links between sites now leave and enter through the
  edge of the site frames in smooth curves instead of crossing the nodes.
- **MDaemon and SecurityGateway are monitored through the Windows agent.** The
  forms now open with an "Agent required on the mail server" box that explains
  why (queues, sessions, Windows services and disk space can only be read on the
  server itself), opens the Windows agent install flow and lets you pick the
  agent installed on the server (pre-selected when its host name matches the
  address), instead of finding it implicitly. The agent detects MDaemon and
  SecurityGateway by itself and reads their Windows services (state and start
  mode), version, queue folders (messages and age of the oldest one) and the free
  space of their data volume. The monitor page is split into "Read by the agent"
  (Windows services, queues, sessions, disk), "Network services" and "API", and
  shows a banner (not an alert) when no agent is linked, it is silent, or it does
  not see the product. The MDaemon XML API account is now optional (version
  only); the SecurityGateway API key stays recommended for its counters. New
  default rules: Mail server Windows service stopped, Mail queue stuck and
  MDaemon queue frozen.
- **SEO settings for public status pages.** A published page has a "Search
  engines (SEO)" block: an "index this page" switch (off by default: `noindex,
  nofollow`), SEO title, meta description, keywords, canonical URL, share image,
  language and site name, each generated from the page name when left empty, with
  a live search-result preview and a "Copy the prompt for an AI" / "Paste the
  result" round trip. The server writes the tags (title, description, robots,
  canonical, Open Graph, Twitter card, hreflang, JSON-LD) into the HTML of
  `/s/<slug>` and sends `X-Robots-Tag`; indexable pages are listed in
  `/sitemap.xml` and allowed in `/robots.txt`, everything else stays closed.
- **Monitor groups on status pages.** Tick whole groups (folders) in the page
  editor: a ticked group is live, so monitors added to or removed from it appear
  or disappear on the page by themselves, shown under the group's name without
  duplicates.
- **Private and public names in the status page editor.** Every monitor shows
  its private name (read-only, never published) next to an editable public name,
  with a warning when an empty public name would publish the internal one; this
  also applies to monitors that come in through a ticked group. A test checks
  that the public JSON, HTML, feed, badges and sitemap never carry a private
  name, address or id.
- **Status page history: 24 hours to 90 days, adaptive, with a day detail.** The
  period is now a page setting (24 hours, 7, 30, 60, 90 days) and the bars adapt
  to the data that exists: 2 hours of data show 5-minute bars, 12 hours hourly
  bars, 3 days 6-hour bars, instead of weeks of grey. The caption names the
  period really shown and the availability is computed over it. Clicking a bar
  opens that day hour by hour (outages with start and end, announcements) from
  `GET /api/public/status/<slug>/day/<date>`, public names only.
- **Past incidents on status pages.** Enter an incident that already happened:
  start time (never in the future), optional resolution time, and updates each
  with its own date, sorted and validated. An incident entered as resolved
  notifies nobody; it shows in the history and the day bars at its real date.

### Fixed

- **Linux agents keep their encrypted-channel certificate across restarts.** The
  systemd unit made `/etc/dumbmonit` read-only (`ProtectSystem=strict`), so the
  agent could not save its certificate (`agent-tls.json`) and binding secret
  there; the unit now allows writing to its configuration directory only.
  Reinstall the agent with the install command to get the new unit.

- **Interface clean-up: lists refresh, fewer buttons, folded settings.** Any
  successful create, update or delete now refreshes the shared device and alert
  lists, so a deleted monitor no longer stays on screen until F5. On Monitors,
  the map and "Create folder" are icon buttons next to "Select" and the "..."
  menu is gone. An alert row keeps two icon buttons: acknowledge (check) and
  snooze (duration picker). In Settings, SSO, LDAP, the Monitoring, Wall display
  and System panels fold their long blocks into closed-by-default sections; no
  option or default changed.

- **Agent drop-outs, relay key, discovery memory and log noise.** After an
  outage the agent retried up to every 5 minutes, well past the 90 s after which
  the server declares it silent, so a short network cut showed as a long
  drop-out (15 attempts over 53 min seen on a relay): retries now go from 2 to
  30 s, and any answer from the server on the measurements or relay channel ends
  the wait at once; the relay confirms its return with an immediate poll instead
  of a 25 s long poll. Transport errors name the root cause first (connection
  refused, timeout, DNS, TLS) and never show the URL's query. The machine key of
  the commands and relay channels moves from `?key=` to an
  `X-DumbMonit-Agent-Key` header, so it no longer lands in agent or proxy logs;
  the server still accepts `?key=` from older agents, and a new agent falls back
  to it against an older server. Measurements still pending at shutdown are kept
  on disk and sent at the next start. A relayed discovery scan no longer runs a
  /24 x 69 ports sweep all at once (it ran the agent out of its 128 MB and
  ignored SIGTERM): sockets are capped (64 on an agent), work is produced as it
  goes, results are streamed and stopping the agent or the scan cancels it at
  once; the systemd unit's `MemoryMax` is raised to 256M. The server now logs
  one line per agent transition (gone silent with its silence and limit, back
  online with the outage length, report refused with the reason, relay
  connected or reconnected), and after a restart of the server itself an agent
  that was fresh when it stopped gets a full delay before being declared
  silent. Proxmox and PBS permission errors are logged once per target and
  endpoint, then on change, recovery or every 24 hours, instead of every cycle;
  VictoriaMetrics "context canceled" lines go to debug and status page query
  failures carry their real cause. The log export says since when logs exist.

- **Status pages: backup, folder renames, incident dates, SEO prompt.** The
  instance backup now carries each page's SEO settings, ticked groups and the
  public names of group members (older backup files still restore, with defaults
  for what they lack). Renaming a folder on the Devices page is now one request
  that also updates the status pages that ticked it, instead of silently
  unticking it. The incident editor can change the start and the resolution
  date of an existing incident or maintenance, with the same checks as the API.
  The "Copy the prompt for an AI" text is written in the page language (or the
  interface language) instead of always English; the JSON keys stay the same.
- **Map: remote sites and image export.** A monitor placed at a remote location
  ("Place at") is now drawn inside that site's frame, like those reached through
  its relay agent; a site frame is wide enough for its title and its source on a
  second line, and a machine is no longer drawn twice when a guest name matches
  several monitors. The PNG export works again (the image was blocked by the
  page's security policy) and a local failure no longer blames the server.
  Settings -> System no longer fails with an internal error.

## 0.13.5 — 2026-10-21

### Added

- **"Network ports to open" in every setup guide.** Each guide opens with the
  ports to allow, with the direction spelled out (from the DumbMonit server or
  its relay agent to the device; for the agent, the other way round) and the
  ports only an option needs marked optional. The device pages of the
  documentation start with the same table.
- **A quiet note when an optional feature is skipped for a missing permission.**
  On Proxmox VE, Proxmox Backup Server and Proxmox Datacenter Manager, a 403 on
  an optional call (guest agent, pending updates, certificate expiry, update
  summary...) no longer vanishes silently: the monitor page says which feature
  was skipped and which permission the token lacks. It never raises an alert.

### Fixed

- **Editing a monitor no longer loses or seems to lose its credentials.** The
  edit form now shows the saved non-secret parts (Proxmox token ID, user name,
  SNMP v3 user and protocols), returned by the API as `credential_public` with
  `has_secret`; a saved secret shows as dots ("Saved. Leave empty to keep it").
  A secret field left blank is now left out of the request and the server keeps
  the saved one, as long as the user name or token ID it belongs to and the
  address are unchanged; otherwise the form asks to type it again. This fixes
  a real loss: editing an SNMP v3 monitor and retyping only the authentication
  passphrase erased the privacy passphrase. Secret fields also no longer invite
  the browser to autofill the DumbMonit sign-in into them. SNMP v3 gains an
  explicit "None" privacy choice to turn encryption off. Secrets are still never
  returned by any response.
### Added

- **Server logs: kept on disk, downloadable, and shipped to a log service.**
  DumbMonit now writes its own logs (and its audit log entries, marked
  `"kind":"audit"`) to `/data/logs`, one JSON-lines file per day, compressed
  once the day is over, kept 14 days by default and capped at 1 GB in total
  (both adjustable in *Settings → System → Logs*). An administrator can
  download the last 1, 7, 14, 30 or any number of days as a `.tar.gz`, with
  the size shown before the download starts. Logs can also be sent to
  Graylog (GELF over UDP, TCP or HTTP), VictoriaLogs (JSON lines), Grafana
  Loki (push API), Elasticsearch / OpenSearch (bulk API) or any syslog
  receiver (RFC 5424 over UDP, TCP or TLS), each destination with its own
  minimum level and a *Send test* button. Shipping runs in the background
  with a bounded queue: if a destination is down, records are dropped and
  counted rather than slowing the server. Anything that looks like a secret
  (credentials in a URL, tokens in a query string, `Authorization` headers)
  is masked before it is written or sent, and the first-run setup code only
  ever goes to the console.
- **Wall widgets: a screen model to arrange them, News folded in, a Text
  widget.** Settings → Wall widgets now shows a 16:9 model of the wall (top bar,
  right column under the clock, bottom bar, a tray for hidden widgets) where
  widgets are dragged and dropped with a mouse or a finger, or selected and moved
  with the arrow keys and *Move to* buttons; what is dropped is what `/wall`
  shows, and *Reset to default* restores the default layout (on a phone the model
  is an ordered list). The News feeds are now the settings of the *News* widget
  in the same list, saved with the others; nothing to redo, the configured feeds
  are kept. The new *Text* widget shows a short free message (plain text, 200
  characters) wherever it is placed.
- **Import Uptime Kuma 1.x and 2.x from `kuma.db`.** Uptime Kuma 2 dropped its
  JSON backup, so the import now also reads the SQLite database
  (`docker cp uptime-kuma:/app/data/kuma.db .`): upload it, preview the monitors
  sorted by type and folder, tick the ones to import (those already monitored are
  flagged) and import them in one click, with the same mapping as the JSON
  backup. The file is read once in read-only mode from a temporary copy (at most
  512 MB) that is deleted afterwards. Uptime Kuma 2 on MariaDB is not supported.
  New endpoint `POST /api/targets/import/kuma-db`, and `rows=` on both Kuma
  import endpoints. See
  [Coming from Uptime Kuma](docs/devices/services.md#coming-from-uptime-kuma).

### Changed

- **Add a monitor:** the import buttons (Uptime Kuma, websites CSV) moved from the
  top of the page to a new **Import** category at the bottom, beside
  **Everything else**.
- **Relay mode is switched from the UI.** An agent's page has a *Relay for a
  remote site* switch and a site field: the server sends the setting to the
  agent in its next acknowledgement and the agent turns relay mode on or off on
  the fly, without a restart or a file to edit. `relay: true` in agent.yaml
  still wins; an agent too old to follow the switch is flagged. A token from
  *Watch a remote site* (or with *This agent is a relay for a remote site*
  ticked) carries relay mode and the site, so the enrolled agent is a relay
  from its first report. Once a relay, its page links to *Scan this site's
  network* and *Add a monitor through this relay*.
- **Reached through, in bulk.** The monitors list's selection bar sets *Reached
  through* (direct or a relay) on many monitors at once, skips agent monitors
  with a note, and offers to place them at the location whose site is the
  relay's.
### Changed

- **Simpler setup guides when adding a monitor.** Each guide is now a few short
  steps done in the product's own web interface (a command is kept only where
  the product has no interface for it), followed by a framed "Required
  permissions" list with the exact rights, roles or scopes to grant, and a
  "Full guide" link to the matching documentation page. The device pages of the
  documentation carry the same steps and permissions. Integration packs can list
  `setup.permissions` too.
### Added

- **Dismiss an alert in one click.** Every alert now leads with a **Dismiss**
  button — in the alert list, an alert's details and a monitor's panel — with
  no duration to pick and no confirmation, only a toast with **Undo**. A
  dismissed alert leaves the active list, the overview, the wall and every
  counter, and nothing more is sent for it (no reminder, no escalation, no
  resolution message) for as long as the condition lasts. The dismissal belongs
  to that occurrence: once the condition clears, a later return is a new alert,
  notified as usual. Its resolution stays in the history as "dismissed by …",
  and a **Dismissed** view lists the ones still active, to restore a mistake.
  Acknowledge and Snooze stay available in the alert's **…** menu.
  Notifications carry a **Dismiss** link first (`{{dismiss_url}}` for custom
  webhooks), the API gains `POST`/`DELETE /api/alerts/{fingerprint}/dismiss`
  and `GET /api/alerts?dismissed=true`, and assistants a `dismiss_alert` tool.

### Changed

- The folded group of acknowledged alerts in the Now list is called
  *Acknowledged* (it read *Dismissed*).
- **Active Directory: DNS servers option.** When the DumbMonit host's DNS does
  not know the domain, fill *DNS servers* with the IPs of the servers that do:
  every name lookup of the monitor (the controller you entered, the other
  controllers, the reachability check) goes through them over UDP then TCP,
  while LDAPS still checks the certificate against the name. Empty keeps the
  system resolver; works through a relay agent too.

### Fixed

- **A remote-site relay installs in one command.** An agent installed from
  *Settings → Agents → Watch a remote site* was not a relay until `relay: true`
  was added to agent.yaml by hand. Its token now makes it a relay (see above),
  and the agent.yaml step is only a folded note for agents already installed.
  The install scripts also accept `--relay` and `--site=NAME` (`-Relay -Site
  NAME` on Windows) for a relay set on the machine itself.

## 0.13.0 — 2026-10-19

### Added

- **Network discovery (all products, not just SNMP).** A scan first looks for
  live hosts with an ICMP ping (the unprivileged ping socket the ping monitor
  already uses, plus the kernel neighbour table when readable; skipped silently
  if ICMP is not allowed), so a host that answers the ping but exposes no known
  port is still listed. It then sweeps about thirty common ports plus SNMP
  (empty community means `public`) on every address of a network, then fingerprints
  what answers with a single anonymous request per port — HTTP (Server header,
  title, body, TLS certificate, never verified), TCP banner, or SNMP
  `sysObjectID`/`sysDescr` — and never tries to authenticate. One host can carry
  several services. Fingerprints are declared in a catalog keyed by monitor
  kind, so each result opens the Add-monitor form pre-filled with the right type,
  address and port; a service already monitored is marked as such. Over sixty
  products are recognised (Proxmox VE/PBS/PMG/PDM, Synology DSM, TrueNAS,
  OPNsense, pfSense, UniFi, Home Assistant, Portainer, Docker, Immich, Jellyfin,
  Plex, Nextcloud, GitLab, Forgejo/Gitea, Paperless, Pi-hole, AdGuard, Traefik,
  Caddy, NPM, CrowdSec, RabbitMQ, Graylog, Loki, VictoriaMetrics/Logs, Grafana,
  Prometheus, FortiGate, Sophos, MikroTik, Redfish BMC, vSphere/ESXi, XCP-ng,
  Nutanix, Veeam, Cockpit, MinIO, RustFS, DumbMonit itself, printers, databases,
  SSH, generic HTTP/SNMP, …). The engine
  lives in the shared collectors crate, so a relay agent can run the same scan
  on a remote site and stream results back; an agent too old to understand the
  command fails the job with a clear message. New admin API under
  `/api/discovery/jobs` (in-memory, last twenty, SNMP community never logged nor
  returned); the SNMP-only `POST /api/discovery` stays for compatibility.
- **Host network mode.** A new optional `docker-compose.host.yml` runs the
  container on the host's network so discovery reads neighbours' MAC addresses
  and vendors and scans the server's own LAN without a relay. Linux only; the
  embedded VictoriaMetrics stays bound to the loopback. See the new
  **Network discovery** documentation page.
### Changed

- **Status page settings** use the full width and are grouped into clearer
  sections.

## 0.12.0 — 2026-10-19

### Added

- **World map of locations.** Map → **World** shows one pin per location with
  the state of its monitors (colour, glyph and figure, never colour alone) and
  the same locations listed worst first; a click lists the location's monitors.
  Locations are set in Settings → Monitoring → Locations: a name, an address,
  and a spot found by a place search (Open-Meteo geocoding, asked by the
  server), typed as coordinates or clicked on the map. A monitor is placed by
  hand (its form, or **Place at** in the Select mode of the Monitors list), or
  through its topology site when a location stands for that site, or at the
  location marked *main site* when it has no remote site. The background is
  built in by default (Natural Earth outlines, public domain): the map contacts
  no server. OpenStreetMap tiles or your own tile server are an option, with
  their attribution; only their host is added to the interface's `img-src`.
  Map rendering by Leaflet (BSD-2-Clause). New routes under `/api/locations`;
  monitors gain `location_id`.
- **Grouped pins on the world map.** Locations too close to tell apart at the
  current zoom become one pin with their count and the state of the worst of
  them; a click zooms in until they come apart, or lists them. Recomputed at
  each zoom, by distance on screen, with no extra library.
- **OPNsense live map.** With the new `live_map` option, the firewall's page
  shows where the connections its rules block or pass come from: a disc per
  country, short arcs travelling to the firewall's location as connections
  arrive (left out under *reduce motion*), and the busiest countries, rules
  and ports over the last fifteen minutes. The server reads the firewall log
  (`/api/diagnostics/firewall/log`, privilege *Diagnostics: Logs: Firewall:
  Live View*, read-only) every five seconds only while someone looks, keeps
  the window in memory and reduces every line to country, port, rule and
  action at once: no address is stored or sent to the browser. Countries come
  from DB-IP's IP to Country Lite (CC BY 4.0, no account), downloaded by the
  server and refreshed monthly, looked up locally; private ranges count as
  *Local network*. IP geolocation can be turned off in Settings → Monitoring →
  Locations. New routes `GET /api/targets/{id}/opnsense/live` and
  `GET|PUT /api/geoip`.
- **Website banner in the status page settings.** At the bottom of a status
  page's settings, a "Status banner for your website" section announces the
  banner for third-party sites, links to its documentation, offers the HTML and
  PHP snippets already filled in with your server address and the page slug
  (with a Copy button), and downloads the WordPress plugin as a ready-to-upload
  `.zip` (`GET /api/integrations/wordpress.zip`, also `banner.php`).

### Changed

- **Status page settings, reorganised.** The page now reads top to bottom in
  full-width sections, each with a one-line explanation: **Page** (title,
  address, published, description, theme, history), **Services** (a search
  box to add them, and the list as visitors will see it, with the public name,
  group and order editable in place), **Appearance** (logo, accent, link,
  footer, the scene and what the page shows, nothing folded away) and
  **Subscribers and domain**. The Save bar sticks to the bottom of the screen
  while something is unsaved, says so, and the browser asks before leaving.
  **Show it elsewhere** gathers the badge, the embed and the website banner
  behind tabs: each says when to use it, keeps its options on the left and
  shows a single block of code on the right, with a live preview of the badge
  and the embed. The embed's colours and history bars are now options instead
  of query strings to add by hand.

### Security

- **Every release file is signed.** The release workflow now signs every file
  it attaches, `provenance.json` included, not only the agent binaries. A new
  manual workflow, `sign-releases.yml`, adds a Sigstore keyless signature to
  the files of past releases that have none (0.1.0-alpha.N and earlier
  `provenance.json`), under its own identity; [Verifying a
  release](docs/install/verify.md) explains how to check both, and how to
  check the build provenance against the `.intoto.jsonl` attached to the
  release.
- **Every lockfile is scanned against OSV.** The weekly security workflow also
  runs osv-scanner over `Cargo.lock`, `fuzz/Cargo.lock`,
  `web/package-lock.json` and `docs/requirements.txt`, the files the OpenSSF
  Scorecard checks, so that a lockfile `cargo deny` does not read (like the
  fuzzing one fixed in 0.11.0) cannot keep a known vulnerability unnoticed.

## 0.11.0 — 2026-10-19

### Added

- **Alert bell on monitors.** In the Compact and Tiles views of Monitors, and
  in a monitor's page header, a small bell with a count shows how many alerts
  are active on it (nothing at 0). Firing alerts use the warning tone,
  acknowledged ones a quiet outline, and alerts masked by an offline parent a
  crossed-out bell; a click opens the alerts section of the monitor. Counted
  from the alert list already loaded, in one pass.
- **Choose the blocklists of a mail server or IP range monitor.** The form
  lists every blocklist as a checklist (name, addresses or domains, major or
  not, short description) with the major ones ticked on a new monitor, and a
  **Custom lists** field adds your own DNSBL zones (validated: a real domain
  name, not an IP address, no duplicate; address or domain type; major or
  not). Only the ticked and custom lists are queried, and the monitor page
  shows exactly those. Monitors created earlier keep querying every list.
  The option form gained two generic input types, `checklist` and `rows`,
  described by `GET /api/collectors`. The monitor page also links to
  MXToolbox's public blocklist lookup for the monitored address or domain.
- **LDAP / Active Directory sign-in.** People sign in on the usual sign-in
  screen with their directory username and password: DumbMonit binds a
  service account, finds the user with a filter (the username is escaped per
  RFC 4515), then binds as that entry with the typed password. Accounts are
  created at the first sign-in; admin, operator and viewer groups (from
  `memberOf` or a group search) give the role, and an account whose user left
  every listed group is disabled at its next sign-in. `ldaps://` or StartTLS,
  certificate verified by default with an optional CA certificate; plain
  `ldap://` only with `DUMBMONIT_LDAP_ALLOW_PLAIN`. Usernames with a local
  password never go to the directory, so the local admin still signs in when
  it is down. Settings → Team & access, with Active Directory and OpenLDAP
  presets and a **Test connection** button (service bind and test user
  lookup); `DUMBMONIT_LDAP_*` variables apply while nothing is saved. The
  service account password is stored encrypted and never returned.

### Changed

- **Wall mode: widgets all at once, where you put them, in a quieter voice.**
  The headline ticker, the scrolling market bar, the picture carousel and the
  rotating widget panels are gone: every widget turned on (weather,
  headlines, critical vulnerabilities, coins, stocks, exchange rates, Claude
  and OpenAI usage) shows at once, small and still, in one of four zones
  chosen in **Settings → Wall widgets → Layout**: a thin **top bar**, a thin
  **bottom bar** (like a status bar), the **right column** under the clock,
  or **hidden**, in the order you choose (a menu and up/down buttons, keyboard
  included). The layout is saved on the server (`layout` in
  `/api/wall/widgets/settings` and `/api/wall/widgets`), with a sensible
  default: weather, headlines and vulnerabilities on the right, prices and AI
  usage in the bottom bar. When a zone runs out of room, its widgets show less
  instead of rotating: short forms first, then fewer entries with a discreet
  "+N". Widgets use smaller type and the second ink, so the monitors stay what
  the wall is for; headlines and vulnerabilities are text only, two lines at
  most each. A widget that waits for its API key (stocks, AI usage) no longer
  shows on the wall: Settings says so instead. The "Seconds per panel" setting
  is gone (a saved value is ignored).
- **Wall mode: every problem readable, nothing overlapping.** The board now
  uses the whole height of the screen, and the problem list gets the height
  the devices below leave it, measured on every resize. What is down comes
  first, then warnings, then what a parent masks, then what is snoozed or
  acknowledged; identical lines fold into one (`lab-immich · Client device
  stale ×5`), and long probe errors are said short (`No data for 15 d`,
  `Agent silent for 3.2 d`) on two lines at most. When the room runs out the
  list steps down (tiles, then rows, then the quiet ones summed up on one
  line such as "2 suppressed by parent · 5 snoozed", then one line of cause)
  and only then says "N more problems" instead of hiding them. The scene's
  props (the pigeons and their sign, the station clock, the split-flap board,
  the chalkboards) are hidden whenever they would sit under the board's words
  or past the edge of the screen. The problem tiles are smaller and calmer
  (no breathing ring), leaving the room to the list.
- **Wall news presets: Tech and AI sources.** Two new groups in Settings →
  Wall news, in English and without any key: Tech (Hacker News, Ars Technica,
  The Verge, TechCrunch, Wired, The Register, Engadget, Lobsters) and AI
  (OpenAI, Google AI, Hugging Face, MIT Technology Review, Simon Willison, BAIR,
  NVIDIA, AWS Machine Learning), plus national tech sites for France (Korben,
  Next, Numerama), Germany (heise online, Golem), Spain (Xataka), Italy (Punto
  Informatico), Brazil (Tecnoblog) and Russia (Habr).
- **Blocklist monitors: no API key needed, and a Spamhaus refusal no longer
  hides everything.** The form now says that no key is required (the default
  choice is "No key (recommended)"): lists are queried through the server's
  DNS resolver, and only Spamhaus can refuse a public one. The Spamhaus DQS
  key is optional. When Spamhaus refuses the resolver, the monitor page says
  "Spamhaus refuses this resolver" and the other lists keep their results;
  the configuration error is now raised only when no other list answered.
- **License.** DumbMonit is now MIT-licensed (was Apache-2.0).
- **A parent that is down hides its children, whatever the cause.** Dependency
  suppression used to start only when the parent was unreachable (no
  measurement, or a probe timeout). A parent whose availability check fails —
  a switch watched by ping with 100 % loss, a failing HTTP check — now hides
  its descendants too: one *Service down* alert, the children shown as
  *Suppressed by parent*. A plain warning on the parent (disk, CPU) still hides
  nothing. The history reason now reads `suppressed: device N down`.
- **HTTP compression.** API responses and the web interface are now served
  with brotli or gzip when the browser accepts it (`Vary: Accept-Encoding`),
  which cuts the first page load and the JSON payloads by a large factor.
  Responses under 1 KB, images, event streams and file downloads (agent
  binaries, backups) are left as they are.

### Removed

- **Wall mode: the live news video and the news pictures.** The muted live
  channel tile (YouTube, Dailymotion or Twitch) and its settings are removed,
  along with the channel presets and the Dailymotion and Twitch players in the
  wall's content security policy. The news pictures are removed too, with the
  **Pictures** setting and the picture relay `GET /api/wall/news/image/{id}`:
  headlines are text only. A wall saved with either simply no longer shows
  them; old clients sending those fields get them ignored.

### Security

- Updated `rustls` to 0.23.46 in the fuzzing workspace lockfile
  (RUSTSEC-2026-0346, -0347, -0348, -0349). The shipped binaries and images
  already used 0.23.46.

## 0.10.0 — 2026-10-18

### Added

- **Mail server reputation** (`mail_blacklist`). Enter a mail domain or a
  server's public address: DumbMonit checks the addresses of its MX and of
  the domain against Spamhaus ZEN, Barracuda, SpamCop, Mailspike,
  UCEPROTECT Level 1, PSBL and SpamRATS, and the domain against Spamhaus DBL,
  SURBL and URIBL. Every listing shows the list's code, its reason and a
  direct link to its lookup and removal page. Gmail, Outlook.com and Yahoo
  publish no list that can be queried: the monitor checks what they weigh
  instead (reverse DNS that resolves back, SPF, DMARC) and links to their
  sender tools.
- **IP range blocklist** (`ip_blacklist`). Every address of a public IPv4
  range up to a /24, against the same address lists, with the number of
  listed addresses and a removal link for each listing. Larger ranges and
  IPv6 ranges are refused with a clear message.
- Both are asked every 6 hours by default, at 10 queries per second, in the
  background. A Spamhaus refusal (public resolver, `127.255.255.254`) is a
  configuration error, never a listing, and a list that does not answer is
  unknown, never clean; an optional Spamhaus DQS key (stored encrypted)
  lifts the refusal. Four built-in rules: listed on a major blocklist
  (critical), listed on another blocklist, reverse DNS mismatch, SPF or
  DMARC missing.

- **Widgets on the wall.** The weather now under the clock (an icon and the
  temperature of one place, from Open-Meteo), crypto prices with their 24-hour change
  (CoinGecko), stock quotes with the change of the day (Finnhub, free key),
  exchange rates against a base currency (Frankfurter) and the latest critical
  vulnerabilities (NVD and the CISA catalogue of exploited ones). Each one is
  turned on and set up in **Settings → Wall display → Wall widgets**; all but
  the weather take turns in one card under the clock, fading from one to the next. Rises and
  falls carry an arrow and a sign, every card names its source. The server
  reads and caches every source (a minute for coins, an hour for rates and
  CVEs), so no display talks to them; a source that fails keeps its last
  figures for a while, then the card says *Unavailable*. API keys are stored
  encrypted and never shown again.
- **Claude and OpenAI usage on the wall.** Two more widget cards show the
  cost in US dollars and the input and output tokens of your organization's
  API accounts over today, the last 7 days or the current month, optionally
  with the biggest users by tokens and the names you give to the account and
  API key identifiers the APIs return. Read from Anthropic's Usage and Cost
  Admin API (`sk-ant-admin…` key, organizations only) and OpenAI's
  organization Usage and Costs API (admin key), every 15 minutes, with the keys
  stored encrypted and never shown again. Neither provider splits costs by
  person, so the per-person list ranks tokens only; Claude Pro/Max and ChatGPT
  Plus subscriptions and their weekly limits have no official API and are not
  covered.
- **News pictures in rotation.** **Picture carousel** in **Wall news** shows
  the latest articles of the feeds with their picture (taken from the feed,
  or from the article's `og:image` when the feed has none), one at a time in
  the middle of the wall. Pictures are relayed by the server, only real
  PNG/JPEG/GIF/WebP/AVIF images up to 6 MB.

### Changed

- **Recoveries stay quiet during a silence or maintenance window.** An alert
  that resolves while a silence covers it no longer sends a recovery message
  (and none is sent late once the silence ends); the resolution still shows
  in the alert history, with its reason. A new switch in **Settings →
  Notifications & reports → Notification policy** (`resolutions_during_silence`:
  `suppress`, the default, or `send`) brings the previous behaviour back.

### Fixed

- **No sideways scrolling on phones.** Settings sections become a picker,
  tabs, filters and segmented controls wrap, and wide tables (Proxmox guests,
  nodes and Ceph, PBS jobs and datastores, Home Assistant, backups, two-factor
  codes) turn into stacked cards below 640 px.

## 0.9.1 — 2026-10-16

### Changed

- **The map is a dependency mesh.** One node per monitor, with its icon and a
  status badge; declared parents are arrows that shape the hierarchy, agent
  services, hypervisor guests, relays and LLDP neighbours are lighter lines. A
  monitor that is down stands out with everything it hides (suppressed).
  Hovering a node lights up what it depends on and what depends on it; a click
  opens its panel.
- **Remote sites, found on their own.** Monitors behind a relay agent, on an
  agent that declares a site, or with a `site` tag are drawn as islands joined
  to the main site by a WAN link. No configuration needed.
- **Folders only on request.** The map ignores folders unless **Group by
  folder** is on (remembered in the browser); the folder and site filter is
  gone. Export to SVG/PNG and printing are unchanged.
- **Reproducible builds.** Two builds of the same commit now give bit-for-bit
  identical binaries (server, Linux, Windows and FreeBSD agents), web UI files
  and Docker images: the web UI version identifier is the commit instead of
  the build time, embedded files carry no modification date, the Windows agent
  gets a fixed link date, and the images are built with the commit date as
  `SOURCE_DATE_EPOCH` (`rewrite-timestamp`). A new workflow builds every
  change twice on two runners and fails on any difference. How to check a
  release yourself:
  [Reproducible builds](https://dumbmonit.readthedocs.io/en/latest/development/reproducible-builds/).
- **Phones: minimal and still.** Under 640 px the Overview fits one screen,
  lists scroll under a fixed toolbar, Tiles show two per row, decorative
  animations (cascades, blurred titles, breathing lights, the animated sky) are
  off, the bottom bar has four entries and field hints appear only while
  typing. Nothing changes on a computer.

### Fixed

- **Status page and report availability** no longer forgets the days before a
  monitor's labels changed (renamed, tags edited, or the upgrade to
  0.1.0-alpha.7 that stopped copying type options such as `port` into `tag_*`
  labels): every `dumbmonit_up` series of a device and every
  `dumbmonit_probe_success` series of an HTTP/uptime monitor is now merged, so
  those days show their real uptime instead of "no data" or a partial figure.
  The response-time graph of the status page merges them the same way.
- **Status page uptime bars** now come with a colour key (99.5% or more, 95 to
  99.5%, under 95%, no data), so a day with some downtime is no longer read as
  a day the service was down; the thresholds live in one place shared by the bars
  and the key.
- **Alert notifications.** An alert whose condition came back right after it
  resolved fired again without telling anyone; it is now announced as a new
  alert. A resolution is announced even when the alert has meanwhile been
  suppressed by a parent or silenced, as long as its firing was announced. The
  handoff to the escalation channel is no longer lost when the first
  announcement left late (after a maintenance window) or when the severity
  escalation fell due in the same cycle.
- **Last hardcoded strings.** API error messages and hints, the error page and
  the quick-silence name follow the interface language, and absolute dates use
  the locale's format.
- **Stale alerts.** Disabling a rule now clears its alerts at once (active ones
  leave a silent "rule disabled" entry in the history) instead of leaving them
  firing in the UI, or dropping them without a trace. An evaluation cycle
  running while a monitor or rule was removed no longer brings its alerts back
  (which then "resolved" with a notification). Deleting a rule also deletes its
  per-monitor overrides, so a new rule with the same name no longer inherits
  them.
- **Failed notifications.** A delivery refused for good (revoked webhook,
  deleted bot, broken channel settings) is no longer resent every cycle: the
  error is shown on the channel and the message dropped. Temporary failures
  (timeout, 429, 5xx) are retried with a growing delay, from 1 minute up to
  30 minutes.
- **Agent backlog.** An error page from a reverse proxy (400 or 404 without
  DumbMonit's error format, for instance during maintenance) no longer makes
  the agent throw away its whole buffer: it keeps the measurements and
  retries. A batch too large for a proxy (413) is split into smaller ones
  instead of being lost. When the server keeps none of a batch's
  measurements, the agent now warns that the machine's clock is probably off.
- **Shutdown.** Stopping the container no longer loses the last measurements
  still waiting to be written: they are flushed to VictoriaMetrics before it
  stops. Stopping while the embedded VictoriaMetrics waits to restart after a
  crash now returns at once instead of waiting for the full grace period.

- **SNMP survives a lost packet.** Each request now gets a few seconds with up
  to two resends instead of one request lasting the whole probe, so a single
  dropped UDP datagram no longer marks a device down. An SNMPv1 device that
  does not know one of the requested values no longer loses the other values
  of the batch.
- **Uptime checks with a long timeout.** A check whose own timeout is longer
  than `DUMBMONIT_PROBE_TIMEOUT_SECS` (up to 60 s) is no longer cut short and
  reported as unreachable; it records its failure like any other check.
- **Synology and certificate errors.** A Synology NAS whose system,
  utilization and storage calls all fail is reported down (timeout) or
  misconfigured (refused login) instead of up. On Proxmox VE, PBS, PDM, PMG,
  Redfish and Synology, only a rejected certificate counts as a configuration
  error: a host name containing `tls` or a handshake cut by a rebooting device
  now raises the down alert.
- **Relay agents with a wrong clock.** Values relayed with a timestamp more than
  30 days old or more than an hour ahead are dropped, as they already were for
  agents.
- **Metrics API when VictoriaMetrics is down.** `/api/metrics/query` and
  `/api/metrics/query_range` answer 502 instead of 400 when the metrics
  database is unreachable or failing; 400 is kept for queries it rejects.

- **Editing a user is all or nothing.** A password refused by
  `PUT /api/users/{id}` no longer leaves the role or display name changed.
- **Editing one secret of a channel keeps the others.** Secrets are merged by
  key (Pushover's user key survives a new token). `"secrets": {}` still clears
  them all, and a new kind or destination still asks for every secret again.
- **HTTP probe headers stay with their target.** Custom headers (API keys,
  tokens) are no longer sent to another origin on a redirect, like the
  credential.
- **Agents keep their binding on foreign 403s.** Only the server's own binding
  refusal makes an agent forget its secret, not a 403 from a reverse proxy or a
  firewall.

## 0.9.0 — 2026-10-16

### Upgrading from 0.1.0-alpha.8

- **Version numbers.** Releases are now plain `0.MINOR.PATCH`: this one is
  **0.9.0**, the next 0.10.0, and a fix-only release bumps the last number.
  Nothing to do; `:latest` still follows releases and `:edge` is built from the
  `dev` branch.
- **Existing Docker Compose file: nothing to do.** The image still runs as user
  65532 and your current `docker-compose.yml` keeps working as it is.
- **Bind mounts.** The new `docker-compose.yml` starts the container as root
  (`user: "0:0"` with four capabilities in `cap_add`) so that a host directory
  such as `./dumbmonit` or `/mnt/user/appdata/dumbmonit` works without
  preparation: the server hands `/data` to 65532 at startup, then drops root
  for good. Take the new file if you want that. On SELinux hosts (Fedora, RHEL)
  add `:Z` to the volume. A named volume needs none of this.
- **Reinstall the Linux agent (systemd) if its alpha.8 installation failed.** A
  bug in the installer could kill the shell while it wrote the service (the
  command ended on "Killed", the unit was empty or masked, the agent never
  started). On that machine, run
  `sudo rm /etc/systemd/system/dumbmonit-agent.service && sudo systemctl daemon-reload`,
  then run the installation command again from the agent page. Agents that were
  already running are not affected.
- **Monitors are now Monitors.** The interface and the documentation say
  *monitor*, and the built-in rule **Device unreachable** is now **Monitor
  unreachable** (same identifier: overrides and silences are kept). The API,
  URLs and metric names do not change.
- **Agent services become monitors.** On its first report after the update, each
  agent moves its rule overrides, machine-only rules, silences and open alerts
  to the new per-service monitors (Docker, Plakar, restic/Borg, ZFS, libvirt,
  WireGuard, IPsec, speed test). Older history stays under the machine, so a
  chart may show a break at the update. Review the machine's list of modules
  found, and untick the ones you do not want as monitors.
- **Security score is opt-in.** The Security page is gone and `/security` opens
  the setting. An installation that already monitored a rated monitor keeps the
  score on; a new one starts with it off. Turn it on in **Settings → Monitoring →
  Security score**. A few products (pfSense, UniFi, NTP, nginx/Apache, GitLab,
  Forgejo) are no longer rated.
- **Agent with Docker Compose.** `docker-compose.agent.yml` is shorter and now
  keeps the agent's binding in a volume. If you copied the old file, take the
  new one (the options moved to the agent page) so that recreating the
  container no longer unbinds it.
- **Notification links.** Acknowledge and snooze links in alert messages are
  active as soon as a public URL is configured; turn **Acknowledge and snooze
  from notifications** off in the notification policy if you do not want them.
- **Heartbeat to set again after a restore.** The outgoing heartbeat URL is not
  part of the encrypted configuration bundle: enter it again after restoring
  onto a new instance (Settings → System → DumbMonit itself).
- **New versions of the bundle.** VictoriaMetrics 1.154.0 and rustls 0.23.46
  (see Security); the bundled VictoriaMetrics is replaced when you pull the
  new image.

### Added

- **Acknowledge or snooze an alert from the notification.** Alert messages
  carry **Acknowledge** (until it resolves) and **Snooze 1 h**: buttons on
  ntfy, Telegram and Web Push (operators and admins only), links on Discord,
  Slack, email and the other channels, `{{ack_url}}` / `{{snooze_url}}` for
  custom webhooks; none on PagerDuty and Opsgenie. A link opens a confirmation
  page that works without signing in; nothing happens until its button is
  pressed, so link previews and mail scanners act on nothing. Each link is
  signed with a key derived from the instance secret, covers one gesture on
  the alerts of its message (that firing only: a later re-fire is not
  covered), works once and for 24 hours, and is recorded in the audit log as
  "via notification link". On by default when a public URL is set;
  **Acknowledge and snooze from notifications** in the notification policy
  turns it off and revokes the links already sent. New public endpoints
  `POST /api/public/alert-action/inspect` and `POST /api/public/alert-action`,
  `action_links` in the notification policy, `actions` in `GET /api/notify/kinds`.
  See [Acknowledge or snooze from the notification](docs/notifications.md#acknowledge-or-snooze-from-the-notification).
- **Who watches the watcher.** An optional **outgoing heartbeat**
  (Settings → System → DumbMonit itself): DumbMonit calls a URL of yours
  (Healthchecks.io, an Uptime Kuma push monitor, Better Stack…) every 60
  seconds by default, only while the scheduler runs, SQLite answers and
  VictoriaMetrics is reachable, so that an outside service alerts you when the
  host, the container or the engine goes quiet. A **Test** button, an optional
  failure signal (`/fail`, or `status=down` for Uptime Kuma), the URL stored
  encrypted and never shown again, the same outbound guard as the notification
  channels. Six new built-in rules on DumbMonit's own health, through the usual
  channels: data volume almost full, embedded VictoriaMetrics restarting in a
  loop, scheduler stalled, polls running late, metric writes failing, database
  growing fast, from new `dumbmonit_instance_*` series written every minute.
  New endpoints `GET /api/self-monitoring`, `PUT /api/self-monitoring/heartbeat`
  and `POST /api/self-monitoring/heartbeat/test`. See
  [Watching DumbMonit itself](docs/install/self-monitoring.md).
- **Docker health status.** The server image now carries a `HEALTHCHECK`
  (`dumbmonit healthcheck`, a local call to `/api/health`), so Docker, Portainer
  and Unraid show the container as healthy.
- **Each service an agent finds is its own monitor.** Docker, Plakar,
  restic/Borg, ZFS, libvirt, WireGuard, IPsec and the speed test no longer pile
  up on the machine's page: each one becomes an `agent_service` monitor under
  the machine, with its own status, alerts, rules and silences, hidden behind
  the machine when it goes down. The machine keeps CPU, memory, disks, network,
  SMART, sensors and OS health; every series is written once, under the monitor
  it belongs to. The machine's page lists the modules found and not found:
  untick one to drop its monitor (the agent stops collecting it), tick one to
  watch it before it shows up. Nothing to choose at install time. See
  [Services found by the agent](docs/devices/agent.md#services-found-by-the-agent).
- **Topology map.** A new **Map** page (`/map`, from the **⋯** menu of the Monitors page
  and the command palette) draws the whole infrastructure from the
  links DumbMonit already knows, nothing to type in: declared parents, relay
  agents, hypervisor guests (Proxmox, XCP-ng, Nutanix, vSphere, libvirt) and
  LLDP neighbours of SNMP switches, matched to a monitor only when the name is
  unambiguous. What is down and what sits behind it (impacted, alerts
  suppressed) stand out, in words as well as colour. Zoom and pan, a folder or
  relay-site filter, a list view on phones, and **Export** to SVG, PNG or a
  clean A4/A3 landscape print. New endpoint `GET /api/topology`. See
  [Topology map](docs/using/topology.md).
- **Import from Uptime Kuma.** On **Add a monitor**, drop the backup file of
  Uptime Kuma 1.x (Settings, Backup, Export; version 2 has no export) and get a
  preview of what will be created and what is skipped, and why: HTTP, keyword and
  JSON-query monitors become `http`, ping, TCP port and DNS keep their type, push
  monitors become heartbeats (with a new URL), groups become folders and tags
  become monitor tags. Notifications, credentials, headers and request bodies are
  never imported. New endpoint `POST /api/targets/import/kuma`. See
  [Coming from Uptime Kuma](docs/devices/services.md#coming-from-uptime-kuma).
- **XCP-ng / XenServer.** A new `xcpng` monitor reads a whole pool through XAPI
  (JSON-RPC, read-only role): hosts disabled or offline, VMs and their power
  state, storage repositories filling up, and high availability (protected VMs
  found halted, an overcommitted pool). A pool member's `HOST_IS_SLAVE` answer
  is followed to the coordinator. Four built-in rules. See
  [XCP-ng / XenServer](docs/devices/xcpng.md).
- **Nutanix AHV.** A new `nutanix` monitor reads Prism Central's v4 API
  (pc.2024.3 or later, Prism Viewer role): clusters, hosts degraded or in
  maintenance, AHV VMs, storage container fill level and unresolved alerts by
  severity. Three built-in rules. See [Nutanix AHV](docs/devices/nutanix.md).
- **OpenVPN server** monitor type: version, whether the server reports itself
  connected, and every client in session with its addresses and traffic, read
  through the management interface (read-only: `version`, `state`, `status 3`).
- **KVM virtual machines on the Linux agent.** A new `libvirt` module reads
  `virsh -c qemu:///system` (domains, their state, vCPUs and memory; storage
  pools and their fill level), silent where `virsh` is absent. Two built-in
  rules: a crashed domain, a pool almost full. See
  [the agent page](docs/devices/agent.md#kvm-virtual-machines-through-libvirt).
- **IPsec tunnels** in the agent (module `ipsec`): every strongSwan tunnel
  configured, up or down, read with `swanctl --list-conns` / `--list-sas`, with
  traffic and time to the next rekey, an IPsec panel on the monitor page, and
  the **IPsec tunnel down** rule.
- **Internet speed test** in the agent: download and upload rate, latency and
  jitter against an endpoint you name (LibreSpeed, Cloudflare, your own), at
  most once per period (6 h by default, 5 min minimum). Off by default since
  it uses bandwidth; the **Internet download rate low**, **upload rate low**
  and **latency high** rules stay silent until a threshold is set.
- **New security checks.** Linux hosts: SSH root login, SSH password
  authentication, host firewall. Windows hosts: firewall profiles, pending
  restart, Remote Desktop without Network Level Authentication, SMBv1.
  Websites (HTTP(S) monitors and Website health): HTTPS and security headers
  (HSTS, `nosniff`, clickjacking protection, CSP) besides the certificate.
  Synology: pending DSM update, built-in `admin` account, Auto Block, DSM
  firewall (administrator account only, read hourly). New series:
  `agent_ssh_root_login`, `agent_ssh_password_auth` and `agent_firewall_active`
  (Linux); `agent_firewall_profile_enabled`, `agent_reboot_required`,
  `agent_rdp_enabled`, `agent_rdp_nla` and `agent_smb1_enabled` (Windows);
  `probe_http_security_header` (HTTP(S) monitors); `website_https` and
  `website_security_header` (Website health); `synology_update_available`,
  `synology_admin_account_enabled`, `synology_autoblock_enabled` and
  `synology_firewall_enabled`.
- **Security report per monitor.** The grade badge opens a report: what fails
  and how to fix it, what passes, concrete steps to improve the score on that
  product, and a link to its documentation, under a visible "indicative, not a
  full audit" notice. New `GET`/`PUT /api/security/settings`; both security
  reads now carry `enabled`, and the monitor report a `guide`. See
  [Security score](docs/using/security-score.md).
- **Monitored alerts on the edit form.** Editing a monitor lists every alert
  rule that reads a metric it has written in the last 24 hours (for an agent
  with Docker: container stopped, unhealthy, restarting, update available, and
  so on), folded by default behind a summary. Turn a rule off to stop its
  alerts for that monitor only; the data is still collected, and the switches
  are saved with the form. Same per-monitor override as **Don't alert me
  again**. New endpoint `GET /api/targets/{id}/rules`.
- **Monitor form: Test connection, and a smarter network scan.** SNMP monitors get a
  "Test connection" button that probes the entered address and credential once
  (`POST /api/targets/test`, nothing is saved) and shows `sysName` / `sysDescr` or
  the probe's error. A disabled Save or Test button now says why. The network scan
  pre-fills a suggested network (`GET /api/discovery/subnets`), still editable: the
  `DUMBMONIT_SCAN_SUBNETS` setting, else the /24 networks of the monitors already
  monitored, else the server's own networks (outside a container only), else an
  empty field with a hint.
- **Command palette: recents, more actions, keyboard shortcuts.** Ctrl/⌘ K now
  lists the last eight opened pages and monitors first (kept per browser),
  offers more actions (silence alerts, open a settings section, keyboard
  shortcuts, sign out) limited to what your role may do, and shows each
  shortcut. New global shortcuts outside text fields: `g o` overview, `g d`
  monitors, `g a` alerts, `g s` status pages, `g n` add a monitor, `g t` theme,
  `?` for the help dialog.
- **Unsaved-changes warning in Settings.** The SSO, Wall news and Reports forms
  now show "Unsaved changes" next to Save and ask before you leave the page or
  close the tab.
- **Recoverable empty states and errors.** An empty page or a failed request
  now offers the next step (add a first monitor, sign in again, retry when
  offline or on a server error), and the Overview sky band is shorter on
  phones so content stays above the fold.

### Changed

- **Alerts → Now is a calm list.** One line per problem — what, which monitor,
  the cause in one line, since when — with **Ack** and **Open** on the line,
  grouped by severity or by monitor; groups fold, and suppressed, snoozed and
  acknowledged problems start folded. One rule on many series stays one line
  ("… and 7 more"); a click unfolds the details and Snooze / Never for this
  monitor. The Alerts tabs are now Now, Maintenance, History and Rules.
- **Selecting is a mode.** On the Alerts page and the Monitors list,
  checkboxes only appear after **Select**, with a floating action bar that
  moves nothing on the page; Escape or Done leaves it. Operators can
  acknowledge, unacknowledge or ignore several alerts in one go; admins can
  enable, disable, move to a folder or delete several monitors; a partial
  failure is listed and the failed ones stay selected.
- **What DumbMonit watches is called a monitor.** The interface and the
  documentation say monitor everywhere (navigation: Overview / Monitors /
  Alerts / Settings), and the built-in rule **Device unreachable** is now
  **Monitor unreachable**. Nothing changes under the hood: API routes, rule
  identifiers, `target` labels, URLs and metric names are the same.
- **A simpler Monitors page.** One toolbar: search, **Filter** (state, type,
  sort and tags fold behind it, with a count of those in use), Compact / Tiles,
  **Select** and **Add a monitor**. The map, **Create folder** and the CSV and
  Uptime Kuma imports moved to a **⋯** menu next to it. Folder headers are
  plain lines that show a state only when something inside is not reporting;
  security grades are quiet in the list, and monitors without a grade show none.
  The type filter only lists the types you use. Tags in use can be picked to
  keep the monitors that carry all of them; search, filters, sort and layout
  are kept in the URL (`?tag=env=prod`), and disabled monitors sit in a
  collapsed "Disabled (N)" section. The Rows layout is gone: Compact and
  Tiles remain, and a remembered Rows choice or a `?view=rows` link opens
  Compact.
- **Notifications and status pages are in Settings.** Notification channels
  and the policy are in **Settings → Notifications & reports**, the public
  status pages and their announcements in **Settings → Status pages**; the top
  bar is Overview, Monitors, Alerts, Settings. `/status`, `/status/<id>` and
  `/alerts#notifications…` forward to the new place; public `/s/<slug>` pages
  are unchanged.
- **Started as root, the server does not stay root.** With `user: "0:0"`
  (now in `docker-compose.yml`), before anything else (database,
  VictoriaMetrics, network) it gives `/data` to `65532:65532` — only the
  entries that belong to someone else, without following symbolic links — then
  drops its groups, group and user for good and checks that root cannot be
  regained. `PUID`/`PGID` (or `DUMBMONIT_PUID`/`DUMBMONIT_PGID`) choose another
  owner, for example your own user or Unraid's `99:100`. The image itself still
  runs as 65532, and the healthcheck drops root too when started as root.
- **The security score is opt-in and lives next to each monitor.** Turn it on in
  **Settings → Monitoring → Security score**; rated monitors then get a
  grade badge in the monitor list and on their page. Off, the score is not
  computed and `dumbmonit_security_score` is no longer written. New
  installations start with it off; an installation that already monitored a
  rated monitor keeps it on.
- **Security score coverage narrowed** to the products where it means
  something: hosts, websites, Synology, Proxmox VE, Proxmox Backup Server,
  OPNsense and Active Directory. pfSense, UniFi, NTP, nginx/Apache, GitLab,
  Forgejo and the vendor-update checks of other integrations are no longer
  rated: one or two checks gave a grade that meant little.
- **Shorter `docker-compose.agent.yml`.** Only what most hosts need; the
  options moved to the agent page. It now keeps the agent's binding in a
  volume, so recreating the container no longer unbinds it.
- **Adding a monitor starts from a short list.** Search first, then the common
  choices (website, ping, machine with the agent, SNMP monitor, hypervisor, NAS,
  network scan); every other type is grouped by category and folded. The agent
  appears once.
- **Alert rules page: grouped, filtered, counted.** The 150+ rules are grouped by
  monitor kind and folded by default (kinds you own first, with how many are off
  or firing); quick filters (Active, Disabled, Changed by me, Fired lately)
  join the search and the kind select, with a "N of M rules" counter. All the
  editing, toggling and deleting is unchanged.
- **Monitor page: flat charts fold into one line.** In "Everything else", the
  metric families that never moved over the period (the 0/1 checks of a
  website, for instance) are no longer drawn; they collapse into a "Steady
  checks (N)" line that lists their value. Only the series that change keep a chart.
- **Status page editor: compact scene choice.** The chosen scenes are shown as
  thumbnails with a "Change" button that opens a searchable, paged grid, and
  the list of services to add has a search box.
- **Wall: each problem once, readable.** A monitor written out as a problem is
  no longer repeated among the monitor tiles, long names and causes wrap instead
  of being cut, and "And N more" became a clear counter linking to Alerts.
- **Translations now go through pull requests.** The UI translations stay in
  `web/messages/<locale>.json`; see "Translating DumbMonit" in
  [CONTRIBUTING.md](CONTRIBUTING.md#translating-dumbmonit).
- **Clearer failures on notifications and status pages.** A failed channel
  delivery shows the service's message, HTTP status and a hint, with the raw
  text under "Details"; Remove and Delete moved into a row "More actions" menu,
  and each status page row shows its published or draft state and custom domain.

### Removed

- **The Security page.** `/security` now opens the security score setting; the
  report moved to each monitor.

### Fixed

- **Bind mounts.** `-v ./dumbmonit:/data`, `/mnt/user/appdata/dumbmonit` on
  Unraid or a directory Docker has just created as `root:root` left the
  container restarting on "not writable", with a hint that only fitted named
  volumes. With the new `docker-compose.yml` (or `--user 0:0`) the ownership is
  fixed at startup. Otherwise the message now suggests `--user 0:0` first, then
  the right command for a bind mount (`sudo chown -R` on the host path) or a
  named volume.
- **SELinux hosts.** A bind mount without a container label (Fedora, RHEL) is
  refused even to root; the server now says so and asks for `:Z` on the volume,
  documented with rootless Podman in the install guide.
- **Agent install on systemd hosts.** The Linux installer ran out of memory
  while writing the systemd unit (shell killed, empty unit, agent never
  started): a comment in the unit held `yes` between backticks, which the
  shell ran. Re-run the install command after upgrading the server.
- **Overflow menus on phones.** The "⋮" menu on a monitor's page (and every
  other overflow menu) now opens above the rest of the page, kept on screen
  and flipped upwards near the bottom, instead of hiding behind the next card
  where its actions could not be tapped.
- **Disabled monitor page.** No more false "Reporting" plate, "Probe now" or
  silence controls on a disabled monitor; an "Enable" button takes their place.
- **Public status page no longer claims "All systems operational" without
  data.** Services that are disabled or never measured are left out of the
  banner and the tally, which reads "No data yet".
- **Status page uptime.** The uptime next to each bar and in the summary line
  now covers the same days as the bar. On a page showing 8 to 29 days it was
  the 7-day uptime, under a heading naming the longer window.
- **Info alerts are no longer counted as problems.** The nav badge and the wall
  ("25 problems") count only warnings, criticals and unreachable monitors.
- **Unreachable agent message.** The duration is now readable ("no measurement
  for 10 d 21 h (limit 90 s)") instead of raw seconds.
- **Accessibility.** The Alerts tabs support Left/Right/Home/End with a roving
  tabindex, and the muted text colour (`ink-3`) now meets WCAG AA contrast in
  light and dark.

### Security

- **Bundled VictoriaMetrics 1.153.0 → 1.154.0.** Built with Go 1.27.2 and
  `golang.org/x/net` 0.60.0, which fix CVE-2026-97031, CVE-2026-78667 and
  CVE-2026-78669 (all high) in the binary shipped in the image. No change to the
  flags or query parameters the server uses.
- **rustls 0.23.46** (RUSTSEC-2026-0346 to RUSTSEC-2026-0349: TLS secrets in
  `Debug` output, ECH rejection data leak, Brotli decompression allocation,
  key-exchange downgrade).

## 0.1.0-alpha.8 — 2026-10-14

### Added

- **News on the wall.** Off by default, set in **Settings → Wall news**: a
  headline ticker along the bottom (smooth marquee; one fading headline at a time
  under reduced motion) and a muted live channel in a tile (YouTube, Dailymotion
  or Twitch, small to large, right column or centre). Pick a country and tick
  its sources (France, Switzerland, Belgium, Germany, UK, US, Canada, Spain,
  Italy, Portugal, Brazil, Russia, China, international; each feed checked), or
  add any RSS/Atom feed with a **Test** that shows its first headline. The server
  reads the feeds (RSS 2.0, RDF, Atom) behind the internal-address guard with
  time and size limits and a five-minute cache. New routes `GET /api/wall/news`,
  `GET|PUT /api/wall/news/settings`, `GET /api/wall/news/presets`,
  `POST /api/wall/news/test`. See [Wall mode](docs/using/wall.md).
- **Product icons on the wall's problems**, as in the device lists.
- **Website changes show which words changed.** A replaced line underlines the
  new words and strikes through the old ones, so one edit in a long paragraph is
  found at a glance. `GET …/webchange/changes` takes `kind` and `before` (the id
  of the last change received) to filter and page through the list.

- **Missing server prerequisites are shown where they matter.** Adding or editing
  a website-change device (headless browser for screenshots) or a ping device
  (ICMP sysctl) shows a notice when the server cannot do it, with the Compose
  lines to copy and a link to the matching section of
  [Install with Docker](docs/install/docker.md#website-screenshots);
  `GET /api/collectors` gains an optional `requirements` field.
- **Website health & SEO: more control over what alerts.** Each metadata check
  (final address, title, description, canonical URL, robots directives, Open
  Graph, language, h1 count, hreflang, Google verification tag) can be switched
  off on its own, and a change is reported after a configurable number of
  consecutive checks (2 by default, 1 to 10). The `hreflang` languages and the
  `google-site-verification` tag are now tracked, with new alerts "Website
  Google verification changed" and "Website SEO markup changed". See
  [Website health & SEO](docs/devices/website.md).
- **Nearly empty pages.** Besides the blank-page threshold, the visible text of
  a site is compared with a slowly moving reference: a sharp drop (80% by
  default, confirmed like any change) raises "Website page nearly empty".
- **Website categories.** Sites get a category (E-commerce, Blog, Web app,
  Showcase) guessed from clear signs, or set with the new **Category** option.
  The CSV import takes a `category` column, files unclassified sites under
  `Websites/<category>` and keeps `Websites/<platform>` when the page does not
  say. The category is the `category` label of `dumbmonit_website_info`.
- **Agent: choose its modules.** A `modules` list in `agent.yaml`
  (`--modules=docker,plakar` for `install.sh`, `-Modules` for `install.ps1`,
  `DUMBMONIT_AGENT_MODULES`) runs only the listed optional modules: the others
  send nothing and raise no alert. The enrolment screen and Settings → Agents
  have a **Choose the modules** switch that writes it into the install
  commands. Without a list, every module still detects itself.
  `install.sh --plakar-klosets=@name` picks the Plakar klosets to read.
- **Rule "Plakar kloset unreadable"** (warning, 30 min): a kloset the agent
  cannot open no longer raises the critical "Plakar backup failed", which now
  only means a snapshot with errors.

### Fixed

- **Wall: the problems on the left no longer overlap the devices or run past
  the screen.** With many problems or on a 720p display, the big tiles used to
  spill over the device tiles below; they now shrink to one line each, then fold
  into "And N more". A long device name no longer pushes the cause out of a row.
- **Watching a site that redirects to another host reads the whole site.** A
  start page redirecting from `example.com` to `www.example.com` used to leave
  every link outside the watch, which then only covered the start page. Only
  a host of the same site is adopted (`www.`, the bare domain, a subdomain,
  `http` to `https`): a start page that redirects to a sign-in page or a
  third-party domain only has its start page read.
  Tracking parameters (`utm_…`, `fbclid`, `gclid`…) no longer make one page
  several; **Ignore query strings** drops the whole `?…` part. When **Max
  pages** stops a crawl, the device page now says how many pages were found.
  New **User agent** option for sites that turn robots away.
- **Every website check that finds changes is notified, and says which
  pages.** The "Website changed" alert stayed open while consecutive checks
  kept finding changes, so only the first of them was ever notified, and the
  message only gave a count. While the alert fires, every further check that
  finds changes is now notified again, naming the pages ("/pricing, /contact
  and 2 more"); it stays one alert per device, so an acknowledgement or a
  snooze taken on it covers the following checks, and it resolves once, at the
  first check that finds nothing new. See
  [Alerts](docs/devices/webchange.md#alerts).
- **Dragging a monitor into a folder works again.** Pressing a row on its name
  or address grabbed the link instead: the browser started its own drag of it,
  cancelled the gesture, and the monitor never moved. Rows can be dragged from
  anywhere again, onto another row or onto a folder header.
- **Instant metric reads failed with "latency_offset=0ms is out of allowed
  range".** VictoriaMetrics refuses a zero offset, so every panel reading the
  latest value (device pages, Docker, Plakar…) showed an error. The offset is
  now 1 ms.
- **Plakar was never found by an agent installed as a systemd service.** The
  unit hid `/home` (`ProtectHome=yes`), so `~/.config/plakar/stores.yml` was
  invisible, and Plakar refused to start without `HOME`. The unit now uses
  `ProtectHome=read-only` and a `CacheDirectory`; the agent runs `plakar` with
  the owner's `HOME` and plugins (`-datadir`) and its own `-cachedir`, and
  warns when `/home` looks empty. Re-run the install command to get the new
  unit.
- **Docker alerts for containers nobody expects to run.** A one-shot
  `docker run` that finished, a container never started, or one stopped by
  hand without a restart policy no longer raises "Container stopped"
  (new series `dumbmonit_container_stop_expected`). A stopped container no
  longer reports its stale health verdict, so "Container unhealthy" stops
  firing next to "Container stopped".
- **Plakar log noise.** An unreadable kloset is logged once, again when the
  reason changes, and when it recovers — not every ten minutes.
- With `system_health` switched off, the agent still reports the OS identity
  (`dumbmonit_agent_os_info`) the device page shows.

### Changed

- **Website changes ignore the site's menus, header and footer.** They are the
  same on every page, so one new menu entry used to mark every page of a
  watched site as changed. The navigation, the site header and footer and the
  sidebars are now left out of the comparison (their links are still
  followed); **Compare menus, header and footer** brings them back. New
  options: **Watched area** compares only some elements (`main`, `#content`),
  **Excluded areas** leaves more out (`.cookie-banner`). The same edit found on
  several pages by one check is shown once, "+N pages"; changing **Max pages**
  now takes a new reference instead of reporting every added page as new; and
  500 changes are kept per device instead of 100. Existing watches take a new
  reference at their next check after the update. See
  [What part of the page](docs/devices/webchange.md#what-part-of-the-page).
- **Minimal `docker-compose.yml`.** About 15 lines, no `.env` and no `${VAR}`: port, secret, retention, external VictoriaMetrics, password reset and the screenshots browser are now `environment:` examples in the [installation guide](docs/install/docker.md#advanced-options). To build from a checkout, add the `docker-compose.dev.yml` overlay.

## 0.1.0-alpha.7 — 2026-10-13

### Security

- **Custom webhook headers are now a secret.** *Extra headers* moved from the
  channel settings, which every viewer and `read` token could read, to the
  encrypted secrets: they are never returned, are kept when you edit the
  channel without retyping them, and their values are masked in error
  messages. Existing channels are migrated at startup (and after a restore).
  See [Custom channel settings](docs/notifications.md#custom-channel-settings).
- **Status page subscriber emails are admin only.** Viewers, operators and
  `read` tokens can no longer list them.
- **API and agent token lists are admin only**, like creating and revoking.
- **Redirects never leave the configured host.** Built-in integrations
  (Proxmox, Synology, GitLab, Kubernetes…) and notification channels follow a
  redirect only to the same host (or from `http` to `https`): a hostile device
  can no longer bounce a probe to the loopback or a metadata service, and
  custom credential headers (`X-Api-Key`, `PRIVATE-TOKEN`…) are never sent to
  another host.
- **Notification channels cannot target DumbMonit itself.** A webhook, a
  self-hosted service URL or an SMTP relay that resolves to the embedded
  VictoriaMetrics or to the server's own loopback listener is refused with a
  configuration error, checked after DNS resolution, at connection time and on
  every redirect. Other loopback and LAN addresses stay allowed.
- **Web Push limits.** An account holds at most 10 push devices, and a test
  notification can be sent once every 30 seconds.
- **Secret-looking device options are masked for non-admins.** Options whose
  name contains `key`, `token`, `password`…, HTTP check headers and the
  password of a `user:pass@host` address read `***` for viewers, operators,
  `read` tokens and the assistant tools.
- **Status page links ignore forged forwarded headers.** The RSS feed and the
  link stored for subscription emails use `X-Forwarded-Host` and
  `X-Forwarded-Proto` only from `DUMBMONIT_TRUSTED_PROXIES`.
- **The session cookie is `Secure` over HTTPS** even without
  `DUMBMONIT_COOKIE_SECURE`, when the browser's `Origin` or a trusted proxy
  shows the page is on `https://`.
- **`/api/health` no longer shows failure details to anonymous callers**, which
  could include the address and credentials of an external VictoriaMetrics.
- **The first-run setup code is rate limited per address only**, so someone
  else on the network can no longer keep the owner locked out of `/setup`.
- The WordPress status banner escapes the fetch error it shows in the settings
  screen.

### Added

- **Website health & SEO, in bulk.** A new `website` device type reads a
  site once per check, following its redirects (http → https and example.com
  → www.example.com are normal; a loop or too many hops is an error), and
  reports a site that is down or answers an error, a page gone blank, missing
  expected text, `noindex` (meta tag or `X-Robots-Tag`), a `robots.txt` that
  blocks everything, a slow answer, and changes of the title, description,
  canonical URL or final address — only once two checks in a row have seen
  them, so A/B tests stay quiet. Each site's platform (WordPress, Shopify,
  Wix, Next.js…) is detected and exposed as `dumbmonit_website_info{platform}`.
  Nine built-in alert rules. See [Website health & SEO](docs/devices/website.md).

- **Import websites from a CSV.** *Import websites (CSV)*, on the add-device
  page and on the device list, creates one website device per row from pasted
  or uploaded text (`url` required; `name`, `folder`, `tags`, `interval` and
  `expect_text` optional; up to 1000 rows). A preview shows each row's folder
  and errors before anything is created, sites already monitored are skipped,
  and rows without a folder land in `Websites/<platform>` (WordPress, Shopify,
  Wix…) after one page fetch each. A template is one click away. Also
  available as `POST /api/targets/import`.

- **A custom domain for a status page.** The page editor's **Public domain**
  field (for example `status.example.com`) makes DumbMonit show that page at
  the root of the name when your reverse proxy (Traefik, Nginx Proxy Manager,
  Caddy, Nginx, Cloudflare Tunnel) sends it there with the original `Host`
  header. Nothing else of DumbMonit answers on that name — no sign-in, no API,
  no other page — and subscriber emails, the RSS feed and the share snippets
  link to it. Kept in backups. See
  [Custom domain](docs/using/status-pages.md#custom-domain).

- **An operator role, between viewer and admin.** Operators read everything
  and handle alerts — acknowledge, snooze, ignore a rule for one device,
  schedule or delete maintenance windows, clear resolved history — but change
  no configuration: devices, rules, channels, notification policy, status
  pages, settings, backups, tokens and accounts stay admin only, and an
  operator can never change a role. Pick it under Settings → Users, or map it
  from your identity provider with the new *Operator groups* SSO setting
  (`DUMBMONIT_OIDC_OPERATOR_GROUPS`). The API marks the operations open to
  operators with `x-roles: [admin, operator]`. See
  [Users](docs/using/settings.md#users).
- **Push notifications on phones and computers, without an app.** A new
  **Web Push** channel sends alerts as native notifications through the
  browser's push service, even with DumbMonit closed. Each account enables
  its own devices in **Settings → Push notifications** (*Enable on this
  device*, *Send a test*, list of subscribed devices); on iPhone and iPad,
  add DumbMonit to the Home Screen first. HTTPS is required. The server's
  VAPID key pair is generated at first start and stored encrypted, messages
  are end-to-end encrypted (RFC 8291), subscription addresses must be HTTPS
  on public IPs, and subscriptions the push service reports as gone (404/410)
  are removed. The interface gains a service worker that only shows
  notifications and caches nothing. See
  [Push notifications (PWA)](docs/using/push-notifications.md).
- **Periodic email reports.** **Settings > Reports** sends the team a weekly
  (or daily, or monthly) email: availability per group and device, the
  period's incidents, the least stable devices and the comparison with the
  previous period. Plain HTML tables with a text version, no remote image,
  sent once per slot, with a **Send a preview** button. Kept in backups. See
  [Email reports](docs/using/reports.md).
- **Guided updates.** The server looks at the latest GitHub release at most
  once a day (one anonymous request, nothing about your instance is sent) and
  shows **Update available: vX** in the corner and in **Settings → About**,
  with a **How to update** panel (back up the database and `/data/secret.key`,
  then `docker compose pull && docker compose up -d`), a link to the release
  notes, **Check now** and **See what's new**. Pre-releases compare correctly
  (`alpha.10` is newer than `alpha.9`). Nothing is installed automatically.
  Turn it off in **Settings → About** or with `DUMBMONIT_UPDATE_CHECK=off` for
  air-gapped instances. New `GET /api/update`. See
  [Update](docs/install/update.md).
- **A status banner for your own website.** A published status page now serves
  `banner.js`, a dependency-free script that shows "2 services are down" on any
  site, and its public JSON can be read from other origins. Copy-paste
  integrations for plain HTML, WordPress and PHP live in `integrations/`. See
  [Website banner](docs/integrations/website-banner.md).
- **A city scene behind the status page banner.** The page editor's **Scene**
  setting takes up to six of Venice, Paris, Tokyo, New York, London and Rome
  (none by default), with a rotation of every visit, minute, ten minutes or
  hour when there are several. Both settings are kept in backups. See
  [Status pages](docs/using/status-pages.md#scene).
- **A "What's new" window after an update.** The first screen after an
  upgrade lists the headline changes of the new version once, with a link to
  the full release notes; **Settings → About** reopens it.

### Changed

- **The tip bubbles are gone.** Pip's tips and the "Did you know" card on the
  overview are removed.
- **The documentation is available in 9 languages** (English, German, Spanish,
  French, Italian, Portuguese, Brazilian Portuguese, Russian, Simplified
  Chinese).

### Fixed

- **Every channel type can be saved.** The database still only accepted the
  first seven channel types (Discord, ntfy, Gotify, Telegram, Slack, webhook,
  email): saving a Matrix, Teams, Pushover or other channel failed with an
  internal error. The table is rebuilt without that list at upgrade; existing
  channels and queued notifications are kept.

- **Nginx, Apache and NTP devices are available on the server.** The three
  kinds existed in the shared collectors but were missing from the server's
  list, so they could not be added. See [Nginx](docs/devices/nginx.md) and
  [Apache](docs/devices/apache.md).

- **Per-host series no longer collapse into one.** Nginx Proxy Manager now
  labels its hosts `proxy_host`, vSphere `esxi` and Ceph `ceph_host`, instead
  of a `host` label that the device's own `host` label overwrote. Existing
  series and silences keyed on the old `host` label start new series: update
  your rules and silences to the new label. A label that still collides is
  kept as `exported_<name>`. See [Nginx Proxy Manager](docs/devices/npm.md).

- **Options and secret-looking tags are no longer copied as `tag_*` labels.**
  A device's settings (port, `insecure_tls`, CA certificate…) stay settings,
  and free tags named like a secret (`password`, `token`, `key`…) or longer
  than 256 characters are not written to the metrics store.

- **Saving a device without `group_name` keeps its folder.** `PUT
  /api/targets/{id}` used to clear the folder when the field was left out;
  now only `""` or `null` clears it. The OpenAPI description is updated.

- **Self-signed certificates for self-hosted notification channels.** Matrix,
  Mattermost, Rocket.Chat, Zulip, ntfy, Gotify, Bark, Apprise, Home Assistant,
  Signal and custom webhook channels have an **Accept an unverifiable
  certificate** setting, off by default. See
  [Self-signed certificates](docs/notifications.md#self-signed-certificates).

- **Connection errors say what went wrong.** A failed notification or probe
  now names the cause, such as an untrusted certificate (`UnknownIssuer`),
  instead of a generic transport error.

- **Rocket.Chat messages no longer repeat the title.**

- **Forgejo and Gitea.** Disabled cron tasks are no longer reported as
  overdue, runners are read on Forgejo 16 (bare list), and `idle` and
  `active` runners count as online. See [Forgejo](docs/devices/forgejo.md).

- **GitLab no longer counts a 404 as a scrape error.** `/-/readiness`
  answers 404 outside the monitoring allowlist, and the licence endpoint on
  Community Edition. See [GitLab](docs/devices/gitlab.md#readiness-check).

- **VictoriaLogs on a fresh instance** no longer shows errors before the
  first logs arrive. See [VictoriaMetrics and VictoriaLogs](docs/devices/victoriametrics.md).

- **CrowdSec bouncer ages** are read correctly. See
  [CrowdSec](docs/devices/crowdsec.md).

- **Active Directory built-in groups** (binary SIDs) are no longer read as
  garbled text. See [Active Directory](docs/devices/activedirectory.md).

- **UniFi controller not set up yet** is reported as a configuration error
  with a clear message. See [UniFi](docs/devices/unifi.md).

- **Kubernetes crash loops are detected on k3s**, where the kubelet shows
  `terminated` instead of `CrashLoopBackOff`. See
  [Kubernetes](docs/devices/kubernetes.md).

- **Nextcloud no longer fails the first probe** with a 401 right after the
  token is set: it retries once. See [Nextcloud](docs/devices/nextcloud.md).

- **Alerts hidden because their own device is unreachable say so.** They are
  no longer shown as suppressed by the device itself as parent.

- **WordPress banner and PHP include.** The WordPress plugin accepts a
  DumbMonit server on a LAN address, shows admin notices when the address is
  invalid or the page cannot be fetched, and has translatable texts. The PHP
  include gets a `lang` option and logs failures. See
  [Website banner](docs/integrations/website-banner.md).

## 0.1.0-alpha.6 — 2026-10-06

### Security

- **Hosts that never bound to their agent are refused.** The transition
  window for hosts enrolled before agent binding is closed: their batches,
  container commands and relayed probes are now refused with a message that
  says what to do, and an agent too old to be bound is no longer enrolled. The
  device page shows **Not bound — re-enrol this host** with the *Allow
  re-enrolment* button; the next batch inside that window binds the host. See
  [Hosts that predate binding](docs/devices/agent.md#hosts-that-predate-binding).
- **The first admin account needs a setup code.** While no administrator
  exists, the server prints a one-time code in its logs at startup
  (`docker compose logs dumbmonit`), kept in memory and changed at every
  restart; `/setup` asks for it, and wrong codes are rate-limited. Someone else
  on the network can no longer claim a fresh instance first.
  `DUMBMONIT_SETUP_CODE` presets it for automated deployments.
- **Agent installs always verify the binary.** The install commands now carry
  the expected SHA-256 of each binary the server ships (`--sha256=…`,
  `-Sha256 …`), and `install.sh` / `install.ps1` refuse a download that does
  not match, that has no checksum, or that cannot be hashed — no more
  warning-only. `--insecure-skip-checksum` (`-InsecureSkipChecksum`) is the
  explicit, loud escape hatch for air-gapped setups. After a server upgrade,
  copy a fresh install command.
- **Single sign-on no longer creates accounts unless asked.** *Create accounts
  on first sign-in* is off by default, for new installs and wherever it was
  never set (`DUMBMONIT_OIDC_AUTO_CREATE` unset, or settings saved before the
  option existed); Settings → Single sign-on says so. A value saved explicitly
  is kept.
- **Hardening from the autumn audit.** The login lockout is keyed on account
  and address; agent tokens are checked before request bodies are read and
  heartbeat tokens are hidden from viewers; the OIDC login is bound to the
  browser that started it and spoofed forwarded headers are distrusted; the
  Windows agent's configuration directory is locked down; the private-address
  guard also covers website-change screenshots; a secret must be re-entered
  when its destination changes; the Prometheus read proxy and the
  VictoriaMetrics import stream are tightened; backup key derivation is capped
  and runs off the async runtime.

### Added

- **Integration packs.** A device type can now be added without a release: one
  YAML file declares HTTP or Prometheus sources on the device, the metrics to
  extract (JSONPath, regular expressions, Prometheus families, rows discovered
  in a list), its options and its alert rules, or SNMP profiles in the usual
  format. Installed through `POST /api/packs`, the type is available at once
  as `pack.<id>`, its metrics under `dumbmonit_<id>_`, its rules as
  `pack:<id>:<name>` (never rewritten by an update). Every request stays on
  the device's own address: other hosts, absolute URLs and redirects elsewhere
  are refused, loopback needs the device's explicit option, responses are
  capped at 4 MiB, credentials only go into headers. `dumbmonit pack lint` and
  `dumbmonit pack test` check a pack and replay its fixtures offline. Three
  reference packs: `node-exporter`, `shelly-plug`, `speedtest-tracker`. Packs
  are part of backups.

- **Status pages worth showing to users.** Each service's history bar now
  tells a day's minutes of downtime on hover and on keyboard focus (one tab
  stop, arrow keys between days), days without any measurement stay grey, and
  uptime is given over 30 days and, on a 90-day page, 90 days. **Badges** for
  a README: uptime (`?days=1|7|30|90`, never beyond the page's history) and
  response time next to the status badge, for the page and for each service
  (`/components/<key>/…`), flat colours readable on light and dark READMEs,
  cached a minute. **Look**: an uploaded logo (PNG, JPEG or WebP, 256 KiB,
  checked by content, never SVG), an accent from a closed set that stays
  readable by day and night, a footer text and a link to the organisation's
  site — no custom CSS or HTML. **Embed**: `/s/<slug>/embed`, a compact view
  for an iframe (`?theme=`, `?history=0`); it and the page are now the only
  framable addresses. **Email subscribers** through an SMTP channel you
  already have: double opt-in, an email per announcement, update and status
  change, a one-click unsubscribe link and `List-Unsubscribe-Post` in every
  message, a rate-limited public endpoint, and the list in the editor. The
  editor's new **Share** panel builds the badge and iframe snippets. A test
  walks every public route and checks none reveals a device name, address or
  type.

- **Server hardware over Redfish** (`redfish`): the management controller of a
  server (Supermicro, Dell iDRAC, HPE iLO, Lenovo XClarity, ASRock Rack,
  OpenBMC) read through the DMTF standard API with a read-only account. Fans,
  temperatures with the critical threshold each sensor declares, voltages, power
  supplies and their redundancy, consumption, drives with predicted failure and
  remaining SSD life, memory and processor summaries, system and controller
  health, and the event logs counted by severity (never read). Both generations
  of the schema — `Thermal`/`Power` and `ThermalSubsystem`/`PowerSubsystem`/
  `Sensors` — give the same `dumbmonit_redfish_…` series. `Status.State =
  Absent` or `Disabled` produces no health series, so an empty power supply bay
  or DIMM slot is never an alert. Six built-in rules: fan failed, temperature
  above critical, power supply redundancy lost, power supply failed, drive
  failure predicted, system health critical. Basic authentication by default;
  `auth = session` reuses one Redfish session and closes the one it replaces.

- **Redfish device page**: a server read over Redfish gets its own panel. It
  says first whether the server is healthy, in one word, with every component
  that drives it; then each fan and temperature against the thresholds the
  controller declares for that sensor (caution and critical temperatures, a
  fan's minimum, now collected as `temperature_upper_caution_celsius` and
  `fan_lower_critical_rpm`); whether power redundancy holds and the state of
  each supply; the drives with predicted failure and life left; memory,
  processor and controller summaries; and the event-log counts by severity.
  Redfish, TrueNAS, OPNsense, Mail Gateway and Datacenter Manager now sit with
  the other devices in the "Add a device" picker instead of under "Other".

- **Zyxel switch** SNMP profile, checked against a real XS1930-10: CPU (one and
  five minutes), memory and firmware from Zyxel's private branch, plus a new
  **Ethernet switch** profile (included by it, selectable by hand for any other
  switch) with per-port frame errors by cause from EtherLike-MIB (FCS,
  alignment, symbol, late and excessive collisions, MAC errors), the negotiated
  duplex, broadcast and multicast in 64-bit counters, and LLDP neighbours. The
  host resources profile gains the Net-SNMP load averages, which are all a
  Supermicro BMC's own agent offers about its CPU. Two built-in rules for every
  SNMP device: **Port accumulating errors** and **Port flapping**.

- **OPNsense** device (`opnsense`): the open source firewall that sits in front
  of most homelabs, read through its API with a key that can only look at
  status pages. Every gateway with its round-trip time and packet loss — the
  multi-WAN failover that happened three weeks ago and that nobody noticed is
  exactly the failure this is for — the pf state table against its configured
  limit, interface counters and the public address of the moment, WireGuard,
  OpenVPN and IPsec tunnels up or down, DHCP leases counted per server, the
  Unbound resolver, services, CARP (including the persistent maintenance mode
  everyone forgets to switch off), FreeBSD network buffers, temperatures and
  pending updates. `dumbmonit_opnsense_…` metrics, twelve built-in rules,
  `GET /api/targets/{id}/opnsense/…` and a documentation page. OPNsense writes
  `"none"` for a gateway that is fine and `"~"` for one it does not monitor:
  the first is read as *online*, the second produces one series fewer rather
  than a zero pretending to be a measurement. The firmware check is never
  triggered — only its last result is read, so a DumbMonit probe never sends
  the firewall to the update mirror.
- **TrueNAS** device (`truenas`): the ZFS pool whose mirror or RAIDZ vdev lost a
  disk and still serves its data — the failure nobody sees until the second
  disk goes — with the disk named on the device page; scrubs and resilvers in
  progress and the result of the last scrub, pool and dataset usage against
  their quotas, snapshot counts, replication and periodic snapshot tasks with
  their last run and error, disk temperatures read from TrueNAS's cache (a
  sleeping disk is never woken), SMART self-test results, the alerts TrueNAS
  raises itself, and services. `dumbmonit_truenas_…` metrics, thirteen built-in
  rules, `GET /api/targets/{id}/truenas/…` and a documentation page, which says
  plainly that TrueNAS's REST API accepts only a full-administrator key.

- **Five more kinds of service monitor**, each one beginning a real session in
  the service's own protocol rather than checking that a port opens.
  **SMTP** (`smtp`) runs the greeting, `EHLO`, `STARTTLS` and, if the target
  carries a credential, `AUTH` — and never sends a message; a refused password
  is reported as `reason="auth"`, not as an outage. **PostgreSQL**
  (`postgres`) and **MySQL/MariaDB** (`mysql`) connect, authenticate and run
  one query (`SELECT 1` by default, which reads no table), timing the
  connection and the query separately: the "the database is up but no longer
  answering" signal. Replace the query with one that returns a number and it
  becomes a chart. **MQTT** (`mqtt`) connects, subscribes to a topic and can
  wait for a retained message — when the broker dies, the whole house goes
  quiet without anything reporting an error. **WebSocket** (`websocket`) runs
  the upgrade handshake and verifies the server's `Sec-WebSocket-Accept`, a
  failure a plain HTTP check cannot see, and can send a frame and expect one
  back. All of them go through the same address guard, the same per-probe
  timeout and the same certificate reading as the existing probes: expiry,
  issuer and TLS version are recorded for a mail relay or a broker exactly as
  for a website, and no credential is ever sent over a chain that could not be
  verified.
- **The DNS monitor asserts what a zone answers.** Beyond the expected values
  it already checked, `expect_mode = exact` refuses any record the expectation
  does not cover — a hijacked zone usually keeps the legitimate address and
  adds one beside it — and `forbid` names values that must never come back: a
  former host's address, an expired validation `TXT`, a decommissioned mail
  server.

- **The agent runs on macOS and FreeBSD.** One installer, four init systems:
  systemd and OpenRC on Linux, **launchd** on macOS (a daemon in
  `/Library/LaunchDaemons`, bootstrapped into the system domain) and **rc.d**
  on FreeBSD (`/usr/local/etc/rc.d/dumbmonit_agent`, supervised by `daemon(8)`
  and enabled with `service dumbmonit_agent enable`). The script detects the
  system, picks the right paths and the right binary, and refuses what it
  cannot install with a sentence rather than a 404. A machine is recognised
  across renames everywhere: `/etc/machine-id` on Linux, the `IOPlatformUUID`
  on macOS, `kern.hostuuid` or `/etc/hostid` on FreeBSD — and an identifier
  made only of zeroes, which FreeBSD writes when the firmware gave it nothing,
  is rejected rather than shared by a whole fleet. Watched services are named
  as each system names them: systemd units, launchd labels, rc.d services.
  The FreeBSD binary (x86_64) is built with the image and served from
  `/download/…` like the others; the macOS binaries are built on a macOS runner
  and attached to each release, Apple's SDK not being redistributable — asking
  the server for one answers with the address to fetch it from.
- **Temperatures and fans.** The agent reads the probes the machine exposes:
  `/sys/class/hwmon` on Linux, the SMC on macOS, `dev.cpu.N.temperature` on
  FreeBSD. Each sensor also publishes the critical threshold **its own
  hardware declares**, which is what makes the new **Temperature above
  critical** rule work without anyone choosing a number — 85 °C is an emergency
  on a disk and an ordinary afternoon on a laptop CPU. Fans (Linux only, rpm)
  come with them. A reading outside 1–150 °C, or a fan at 0 rpm, is dropped:
  an empty fan header and a dead fan read the same, and a wrong number costs
  more than a missing one.
- **Disk health, through SMART.** When `smartctl` is installed, the agent
  reports each disk's own verdict (`agent_disk_smart_ok`), its temperature,
  power-on hours, wear, reallocated and pending sectors, and NVMe media
  errors — with a **Disk SMART failing** rule, the single most useful warning a
  homelab can get, since it usually arrives weeks before the failure. Sleeping
  disks are never woken to be measured (`-n standby`), serial numbers never
  leave the machine, and without `smartctl` nothing at all is published.
- **ZFS pools.** State, capacity, fragmentation, per-device error counters,
  permanently corrupted files, and the last scrub — its age, and whether it
  found anything. Two rules come with it: **ZFS pool degraded** and **ZFS scrub
  found errors**, the second being the one that breaks the silence of a pool
  that is still `ONLINE` while reading back damaged data. Covers FreeBSD,
  TrueNAS and the many Linux machines on OpenZFS at once, and stays completely
  silent where there is no `zpool`.

- **Many more integrations.** Nextcloud, Immich, Paperless-ngx, Jellyfin and
  Plex; Pi-hole, AdGuard Home, UPS through NUT and MikroTik RouterOS; UniFi
  Network, Home Assistant and VMware vSphere; Redis/Valkey, MongoDB, RabbitMQ
  and CrowdSec; Traefik, Caddy, Nginx Proxy Manager, domain expiry over RDAP
  and DNS answer changes; Kubernetes, WireGuard and restic/Borg; pfSense,
  Unraid, Veeam, Tailscale, FortiGate, Sophos Firewall and Hyper-V; Nginx,
  Apache and NTP; GitLab and Forgejo/Gitea; Synology Drive and Photos.
- **Website changes**: crawl a page, diff its text, keep snapshots and
  before/after screenshots.
- **Client devices.** Last-seen clients for Immich, Tailscale, UniFi and Home
  Assistant, protected devices for PBS and Veeam.
- **Active Directory over LDAP**: domain controllers, privileged groups and
  security findings.
- **A security score per device**, from the vendor's own best practices.
- **Device folders and manual order**, moved by dragging the whole row and
  carried through backup and restore.
- **Alerts you can get rid of**: acknowledge, snooze, ignore or clear, and a
  one-click dismiss with an undo on every alert card.
- **A new wall**: a calm ambient backdrop, an OLED theme, a living Paris
  rooftop with the pigeons, and a music player whose Spotify Connect speaker
  appears on your phone with visible diagnostics and a test sound.
- **An open, documented API** and an MCP server on protocol 2026-07-28, native
  agent binaries for every OS attached to GitHub releases, and a read-only
  public demo mode.
- **Pip the pigeon** gives tips across the interface, including setup tips on
  device pages, and the status page has a pigeon of its own.
- **Ready for community translation.** The web UI is wired for community translation,
  starting with Settings, with a language picker that appears once a second
  language ships.
- **A themed message on browsers too old to run the UI**, such as a TV,
  instead of a blank page.

### Changed

- The version and build commit sit discreetly at the bottom right and in
  Settings → About; the command-palette hint and the Admin badge are gone from
  the top bar.
- Server images are published for amd64 only for now.
- Optimisation pass: a non-blocking write buffer, lazily loaded device panels
  and steadier charts.
- Dependencies: jsonwebtoken 11, base64 0.23, Vite 8; Dependabot runs monthly,
  grouped, with majors ignored by default.

## 0.1.0-alpha.5 — 2026-09-25

### Added

- **Synology DSM 7.4, checked against a real NAS.** A read-only capture of a
  production DiskStation is now a test fixture, and it exposed a silent break:
  on DSM 7.2 and later a disk's remaining life arrives as an object rather than
  a number, which made the whole storage inventory unreadable — no volumes, no
  disks, no temperatures, no SMART, on every up-to-date NAS. Two more renamed
  fields were just as quiet: the overheating flag (`temperature_warning`) and
  DSM's bad-sector verdict (`sb_days_left_critical`), without which two of the
  built-in disk rules could never fire. All of them are now read in both their
  old and new forms. New series from the same call, which was already paying
  for them: `pool_status`, `pool_failed_disks`, `pool_total/used_bytes` and the
  same four for SSD caches, with a **Synology storage pool degraded** rule — a
  RAID 5 that loses a disk shows there first, because DSM keeps the volume on
  top of it at "normal" while it rebuilds.

- **Proxmox VE 9, checked against a real cluster.** The collector was replayed
  against a capture of a three-node production cluster, and that capture is now
  a test fixture: every response is parsed by the real code, so a field Proxmox
  renames shows up as a failing test rather than an empty panel. New series,
  all from calls already made: `node_cpu_iowait_percent` (time a node spends
  waiting on its disks), `node_ksm_shared_bytes` (memory reclaimed by page
  deduplication), `node_pve_packages_upgradable` and `node_reboot_required` (a
  newer kernel installed but not yet booted — both readable without the
  `Sys.Modify` privilege that `apt/update` demands), `ha_fencing_armed`
  (Proxmox VE 9 says whether the watchdog will actually fence),
  `guest_memory_host_bytes` and `guest_running_qemu_info` (the QEMU a VM was
  started with, which a live migration does not refresh).
- **Everything collected from a NAS and a hypervisor now reaches their page.**
  A Synology device gains a **Storage pools** section — RAID type, state in
  DSM's own word, failed disks, and how much of the pool is already handed to
  volumes — plus an **SSD cache** section that only appears when there is a
  cache. Redundancy lives in the pool, not in the volume: a RAID 5 that loses a
  disk keeps its volume at "normal" while it rebuilds, and until now that loss
  was invisible on the page. A Proxmox VE node card now states **Reboot
  required** in words, with the running and the installed kernel, along with
  the number of upgradable Proxmox packages, the time the node spends waiting
  on its disks and the memory KSM has reclaimed; the HA watchdog's state
  (*armed* or *standby*) is stated beside the panel title. A guest's memory
  cell shows how much more the VM occupies on the host than inside itself, when
  the difference is worth reading — that surplus is the emulation overhead the
  hypervisor pays.
- **Maintenance windows that survive the clock change.** A window can now
  recur **monthly** — on days of the month ("the 1st and the 15th") or on a
  weekday of the month ("the first Sunday", "the last Friday") — with a start
  time and a duration, so a monthly window may run longer than a day. A month
  without the occurrence is skipped rather than approximated: no 31st in
  February, no fifth Sunday in April 2026. Recurring windows now carry a
  **time zone** (an IANA name such as `Europe/Paris`) instead of only a fixed
  offset: "every Sunday from 02:00 to 04:00" stays at 02:00 local all year, and
  still lasts exactly two hours on the night the clock moves — it no longer
  drifts by an hour twice a year. Windows saved before this keep their fixed
  offset and behave exactly as they did. The list shows the next occurrence,
  computed by the server, and a device covered by a window now reads
  **Maintenance** on public status pages instead of red.
- **Routing by tag.** A notification channel can say which alerts it wants —
  by device tag (`site=cellar`), by device kind (`proxmox`), by rule, or a
  combination — under *Delivery options → Only some alerts*. Conditions on the
  same field read as *or*, different fields as *and*, and an *Except* row
  always wins. A preview under the editor lists which of your devices the
  filter selects right now, using the very filter the alerting engine runs, and
  one sentence says the whole rule back to you ("this channel receives
  advisories and above from devices tagged site=cellar, except devices tagged
  role=lab"). A channel with no filter keeps receiving everything, so nothing
  changes for existing instances. New route
  `POST /api/notify/match-preview`.
- **Escalation to a second channel.** *Alerts → Notifications → Notification
  policy* gained one row: if nobody acknowledges within a delay, the alert is
  also sent — once — to another channel. The delay counts from the moment the
  first message actually went out, not from the alert firing, so quiet hours or
  a failed delivery postpone the hop instead of firing it into the void;
  acknowledging the alert, or its clearing, stops it. The escalation message
  goes to that channel only, and crosses its severity floor, routing filter and
  quiet hours — it was named to wake someone up. One hop, no on-call rotation:
  point it at PagerDuty or Opsgenie if you need that. New policy fields
  `escalate_after_secs` and `escalate_channel`.

- **Backup and restore**, so that upgrading is no longer a bet. *Settings →
  Backup* exports the whole configuration — every device with its credentials,
  alert rules and per-device overrides, notification channels with their
  secrets, the notification policy, status pages and incidents, maintenance
  windows, accounts, agent and API tokens (as hashes, so the agents and scripts
  already out there keep working) and heartbeat tokens (as themselves, so the
  URLs your cron jobs call stay the same) — into one file. Its secrets are
  re-encrypted with a passphrase you choose, by Argon2id and AES-256-GCM, never
  with the instance key: the point is to restore onto a fresh instance that has
  its own. The header stays readable so you can tell what a file is before
  typing anything; a bundle written by a newer DumbMonit is refused with a
  sentence saying so, and a modified one or a wrong passphrase is refused the
  same way. Restoring is a **dry run by default** that reports, section by
  section, what it would create, update and leave alone — and it is not a
  simulation but the restore itself, run in a transaction that is rolled back,
  so the report cannot be wrong. Restoring never deletes anything, never
  duplicates a device (it matches on kind and address), and never overwrites an
  account that already exists. Account password hashes and 2FA secrets are left
  out unless you ask for them. New routes `GET`/`POST /api/backup` and
  `POST /api/backup/restore`, admin sessions only — a bundle holds every
  credential of the instance, and an API token does not get one.
- **Scheduled local backups of the database.** Once a day by default, keeping
  seven, into `/data/backups/`: an online, consistent copy written with SQLite's
  `VACUUM INTO` while the server keeps running — not a file copy — plus a copy
  of `secret.key` beside it, because that file is what decrypts device
  credentials and a database restored without it gives an instance that cannot
  talk to anything. Tunable with `DUMBMONIT_BACKUP_ENABLED`, `_DIR`,
  `_INTERVAL_HOURS` and `_KEEP`; nothing else in the directory is ever touched
  by the rotation. Three new series —
  `dumbmonit_instance_backup_last_success_seconds`, `…_last_status` and
  `…_size_bytes` — and a built-in rule, **DumbMonit backup did not run**, that
  fires when the last success is more than two days old. The Settings section
  shows the last run, the files kept and their size, and a **Back up now**
  button. New page: [Backup and restore](docs/install/backup.md).
- **The first five minutes are now a path, not an empty screen.** A new
  instance opens on a three-step guide under the bulletin — add your first
  device, connect a way to be told, check a message arrives — each step one
  click, each dismissible on its own, with **Skip the guide** for all three.
  The steps are ticked by the server's own facts, not by the interface: the
  last one turns green only once a message has really left a channel, so a
  channel created and never tested does not count as done. The state lives on
  the instance (`GET`/`PUT /api/onboarding`), so skipping it in one browser
  skips it in every browser and for every user. It disappears for good once the
  three steps are settled, and never appears at all on an instance that already
  had devices and a channel — upgrading does not hand an established homelab a
  tutorial. "Scan my network" is offered as the fast path and is now a
  shareable link (`/targets/new?scan=1`).
- **The interface installs on a phone home screen**: a web manifest, icons
  derived from the existing pigeon mark, an Apple touch icon and the day/night
  theme colours already in use. Deliberately **no service worker and no offline
  cache** — a monitoring screen that serves yesterday's state, or yesterday's
  build after an upgrade, is worse than no icon.

- **An existing Prometheus or Grafana can now read DumbMonit**, so nobody has
  to run a second monitoring stack. Three routes outside `/api`, all behind an
  API token with the `read` scope and none of them needing the anti-CSRF header
  a scraper cannot send: `GET /metrics` exposes the instance's own health in the
  Prometheus text exposition format (scheduler cycle and backlog, probes and
  failures per device kind, samples written and write failures, alerting cycle,
  alerts per phase, notifications sent and failed per channel kind, agents and
  stale agents, database size, VictoriaMetrics reachability, version and
  uptime — a few dozen series, never one per device); `GET /federate` federates
  the measurements themselves by `match[]` selector, the way Prometheus reads
  another Prometheus; and `/prometheus/api/v1/…` relays the read half of the
  Prometheus API so Grafana can use `http://…/prometheus` as a plain data
  source, with the routes that delete series answering `404`.
  `DUMBMONIT_METRICS_PUBLIC=true` serves the three without a token, for
  instances whose port is already firewalled. Documented in the new
  [Scraping DumbMonit](docs/reference/metrics.md) section, with a copy-pastable
  `scrape_config`.
- **Proxmox Backup Server** now watches the server itself and its tape tier.
  Two new panels on the device page: **Server** (the systemd units with the
  ones PBS cannot do without called out, the Proxmox package versions —
  installed, available, running — with a "Restart pending" plate when the
  daemon is behind its package, the certificate and its expiry, and the
  traffic-control rules with what they are carrying) and **Tape**, shown only
  when there is a tape tier (backup jobs with their pool, drive and next tape,
  media pools with their retention and expired count, drives, changers and the
  tapes themselves). New `dumbmonit_pbs_…` families for services, package
  versions, certificate expiry and traffic limits; per datastore, the
  maintenance and removable-mount state, what is reading or writing it right
  now, how many machines of each type it holds and the growth measured per day
  from the history PBS itself keeps; and for garbage collection, the run
  duration, the chunk counters and the unreadable chunks it left in place.
  Seven built-in rules (service down, certificate expiring, restart pending
  after upgrade, tape backup failed, job never ran, corrupt chunks found,
  datastore not mounted) and five options (`services`, `datastore_details`,
  `traffic_control`, `certificates` off by default since PBS guards that call
  behind a write privilege, `tape` off by default). Garbage collection is now
  read with a single `/admin/gc` call for every datastore at once instead of
  one call per datastore, with the old call kept as a fallback.
- **PBS setup instructions corrected**: a token's effective privileges are the
  intersection of its own ACL and its **user's**, so every role has to be
  granted twice — to `dumbmonit@pbs` and to `dumbmonit@pbs!monitor`. Granted
  to the token alone, as the documentation previously said, nothing is refused
  and nothing is reported either: the calls succeed and return empty lists.
  The device page now explains how to check with
  `proxmox-backup-manager user permissions`, and records that `Remote.Audit`
  and `Tape.Audit` come from the separate `RemoteAudit` and `TapeAudit` roles,
  not from `Audit`.
- **Proxmox Mail Gateway** device (`pmg`): the postfix queues with the age of
  the oldest waiting message — the difference between slow mail and stuck
  mail —, today's mail counted and filtered (spam, viruses, bounces,
  greylisting, blocklist and SPF rejects, average processing time) with a
  recent traffic curve, the size of the spam and virus quarantines, the age of
  the ClamAV and SpamAssassin databases, services, certificates, pending
  updates and cluster sync state. `dumbmonit_pmg_…` metrics, nine built-in
  rules, `GET /api/targets/{id}/pmg/…`, and a documentation page. Quarantines
  are counted, never read: no subject, sender or message body leaves the
  gateway.
- **Proxmox Datacenter Manager** device (`pdm`): one device for the whole
  estate a console federates. Which Proxmox VE clusters and backup servers it
  reaches and the message it got back when it cannot, each instance's version
  with the ones left behind their peers, estate-wide guest, node, CPU, memory
  and storage totals, tasks that failed anywhere, and the console's own host
  (CPU, memory, root filesystem, certificates, pending updates, subscription).
  `dumbmonit_pdm_…` metrics, six built-in rules, `GET /api/targets/{id}/pdm/…`,
  and a page in the documentation explaining when to prefer it over a device
  per cluster.
- **Proxmox VE** now reads the cluster inventory in one call
  (`/cluster/resources`): the guests of a node that stopped answering stay
  listed instead of vanishing from the panel at the moment you want to look at
  them, resource pools and guest locks appear, and each probe makes two calls
  fewer per node. The guests table gains a pool filter, a lock badge, and the
  operating system and IP addresses of each guest — read from inside once an
  hour, not at every probe.
- Proxmox VE device page: a **Nodes** section above the guests, one card per
  node with its CPU, memory and root filesystem, the version installed on it,
  the Proxmox daemons that are not running, the interfaces set to start at boot
  that are down, and the fill of each LVM thin pool (data *and* metadata) and
  volume group. `GET /api/targets/{id}/proxmox/nodes`.
- Proxmox VE device page: a **Ceph** section, shown only when the cluster has
  Ceph — health, capacity, a table of OSDs with usage and latency, a table of
  pools, the CephFS filesystems, the OSD flags left set after a maintenance and
  the health checks currently muted. Also the HA manager's own view (which node
  holds the master, the state of each local resource manager and whether it is
  still reporting) and, per scheduled backup job, which disks of the guests it
  covers it actually writes. `GET /api/targets/{id}/proxmox/ceph`.
- Eleven built-in Proxmox VE rules: thin pool and thin pool metadata almost
  full, core service down, node interface down, Ceph OSD down, Ceph OSD and
  Ceph pool nearly full, `noout` flag left on, HA manager not reporting, backup
  job excluding a disk, and guest locked for six hours.
- Proxmox VE, optional and off by default: ingest the full RRD stream
  (`/cluster/metrics/export`), everything Proxmox's own metric servers receive,
  including per-node pressure stall information and every point since the last
  probe rather than just the current value.
- **Agents are bound to their machine.** An enrolment token said that a machine
  was allowed to talk; it never said *which* one, and the identity key that did
  (`/etc/machine-id`, or the host name) is no secret. One compromised host in a
  fleet could therefore push fake healthy measurements under a neighbour's
  device, rewrite its host name and OS, and — worse — fetch and consume the
  Docker restart/update commands queued for it. Now the server hands each
  machine a binding secret at its first batch, keeps only a fingerprint, and
  requires it on every request afterwards (`X-DumbMonit-Agent-Secret`); the
  agent stores it next to its configuration with mode `0600`. Nothing breaks on
  upgrade: agents installed before this keep reporting and keep running
  commands, shown as **not bound** on their device page until the install
  command is re-run on them — the support window for unbound agents ends with
  1.0. After a reinstall, *Agent → Allow re-enrolment* on the device page opens
  a one-hour window for the machine to bind itself again.
- **Enrolment tokens have a scope.** A token is now **single use** by default —
  it enrols one machine and no more, which is what an install command copied
  into a ticket or a shell history should be worth. *Settings → Agents* can
  make one reusable for a fleet, with an optional count of machines and an
  optional deadline; a deadline stops *enrolments* only, so machines already
  enrolled keep reporting. Tokens created before this stay unlimited.
  `POST /api/agent/tokens` gained `reusable`, `max_uses` and `expires_in_days`;
  the listing gained `max_uses`, `uses` and `expires_at`.
- **A real Content-Security-Policy.** Responses carried only
  `frame-ancestors 'none'`; they now carry a policy that starts from
  `default-src 'none'` and names only what the interface uses — all of it
  served by DumbMonit itself, with no third-party origin anywhere. The page's
  inline scripts are allowed by a nonce regenerated for every response, so
  `'unsafe-inline'` never applies to scripts.

### Fixed

- **Proxmox: a cluster without Ceph, or a VM whose guest agent is stopped, is no
  longer reported as a failure.** Proxmox answers HTTP 500 for "this feature is
  not installed", the same code it uses for a broken node; the collector now
  tells the two apart from the message and stays silent on absence.
- **Proxmox: VM memory no longer reads above 100%.** Proxmox VE 9 reports, in
  the cluster inventory, the memory a VM takes on the host — overhead included,
  so above its allocation. The "memory almost full" alert would have fired on
  almost every VM of a PVE 9 cluster. The percentage now comes from the guest's
  own view; the host figure is published separately as `guest_memory_host_bytes`.
- **Proxmox: SAS and SATA disks now report their temperature.** Their SMART
  report words it differently from an NVMe, and the line was being skipped.
- **Proxmox: a Proxmox Backup Server datastore no longer shows as an empty
  storage.** PVE reports no capacity for it; three zero-byte gauges read as a
  backup target with nothing in it.
- The server accepted a command report of any size from an agent. It is now cut
  to the last 4 KB like the agent's own cap, with
  `[truncated by the server, beginning dropped]` at the front so the report says
  it was shortened.
- "You cannot restart or update DumbMonit's own container" was true only of its
  name: naming the container by its id got past the check, and the server's
  reserved list held `dumbmonit` twice where the second entry should have been
  `ezymonit`. The agent now re-checks the name Docker reports after inspecting
  the container, whichever way it was designated, and refuses to act on its own
  container whatever that one is called.

## 0.1.0-alpha.4 — 2026-09-22

### Added

- Acknowledge an alert ("I know, stop reminding me"): **Ack** on every
  alert card — Overview, Alerts, device page — for 1 h, 4 h, 24 h or until
  resolved, with an optional note. Reminders and escalations pause, the
  resolution is still notified, and the ack clears when the alert resolves.
  Acked alerts move to a quieter "Acknowledged" group and leave the
  "Needs you" count. `POST`/`DELETE /api/alerts/{fingerprint}/ack`, the
  `acknowledge_alert` assistant tool, and an audit-log entry.
- Heartbeat (push) monitors: a cron job, backup script or automation calls
  `GET|POST /api/push/<token>` each time it runs; a missed call (expected
  interval + grace, set per device) or a `?status=down` report raises the new
  "Heartbeat missed" rule. Token shown and regenerable on the device page.
- API tokens (`dmt_…`) now authenticate the whole REST API as
  `Authorization: Bearer`, not only the MCP endpoint: `read` acts as a
  viewer, `write` as an administrator, without cookie or CSRF header. Tokens
  never manage accounts, sign-in settings or other tokens. The settings
  section becomes "API & assistants"; the API reference documents every
  route.
- Device page: a relayed device says *via <agent>* next to *Behind <parent>*.

### Changed

- **Documentation caught up with the product.** The built-in rules table is
  regenerated from the code and now lists all 101 rules grouped by device kind
  (Docker containers, Plakar backups and the Synology Active Backup task rules
  were missing; the hysteresis of *High CPU* and *Disk almost full* was not
  stated). The Settings page description matches the panels that ship. The FAQ
  and the HTTP API reference no longer describe "one instance password": they
  describe accounts, roles, the TOTP login exchange as it really works, and
  `DUMBMONIT_RESET_PASSWORD` as what it does — remove every account and
  session, leaving devices, rules and channels alone. The API reference gains
  the MCP endpoint, which was undocumented, and several corrected payloads.
  The README feature list gains alert acknowledgement, the second factor, the audit
  log and the scoped REST API tokens, and its "known gaps" list no longer names
  three things that have since shipped.

### Removed

- The `/dev/sky` preview board, a development-only page for the weather window,
  no longer ships in the production build.

### Fixed

- Two-factor sign-in: a code is accepted once (RFC 6238) — the code that just
  signed you in, or enabled the second factor, no longer works again within
  its clock window with a fresh password step; and the sign-in rate limit is
  no longer reset by the password step of a two-step sign-in, so wrong codes
  keep counting across attempts.
- Dependency suppression: a parent or relay agent whose probe already says
  *unreachable* suppresses its descendants at once, instead of only once its
  own "Device unreachable" alert fires — a stopped relay agent used to make
  each of its devices notify a cycle or two before the relay itself.
- `POST /api/targets` answered `via_agent: null` for a device created with a
  relay (the relay was stored; `GET` showed it).

## 0.1.0-alpha.3 — 2026-09-21

### Fixed

- Telegram rejected every notification whose device name contained an
  underscore (legacy Markdown mode); messages are now sent as escaped HTML.
- Upgrading a volume created by alpha.1: the server now stops with the
  exact `chown` command to run instead of a bare "Permission denied".
- Alert summaries no longer list the device's own tags and internal ids.
- Screenshots regenerated; new ones for the Proxmox VE, PBS and Synology
  panels.

## 0.1.0-alpha.2 — 2026-09-18

### Added

- Proxmox VE: guests panel (status, CPU, RAM, disk size and usage, network,
  uptime, last backup, HA), node disk health and wear, ZFS pools, security
  updates and changed packages, matching rules.
- Proxmox Backup Server: 30-day backup calendar per group, failures list with
  task logs, sync/verify/prune/GC jobs with their last result, disk health.
- Synology: volumes and disks (SMART, temperature, SSD remaining life), and a
  rhythm-aware Active Backup for Business monitor that learns each device's
  usual backup cadence before calling it overdue.
- Remote agent: `ghcr.io/noekan/dumbmonit-agent` Docker image and relay mode
  (`via_agent`) to monitor another network through an agent.
- Two-factor authentication (TOTP with recovery codes), CSRF protection,
  per-IP and per-user login limits, SSRF guard on HTTP monitors, checksum
  verification of agent downloads, hardened container.
- Status pages get their own top-level page; notification channels and
  policy move under Alerts; Settings keeps administration only.

### Changed

- Proxmox VE and PBS credentials are entered as Token ID + Secret; setup
  guides create a dedicated read-only user instead of root/admin.
- Plakar is detected automatically on the agent host and stays invisible
  when absent.
- Copy buttons work on plain-http (LAN) deployments.
- The container runs as user 65532 with no capability and a read-only root
  file system. **Upgrading from alpha.1**: the data volume must be handed over
  once — `docker run --rm -v dumbmonit-data:/data alpine chown -R 65532:65532 /data`
  (the server says so at startup).

### Added

- Remote sites: an agent with `relay: true` runs, on the server's behalf, the
  probes of the devices assigned to it (*Reached through* on the device form
  — SNMP, Proxmox VE, PBS, Synology, HTTP, TCP, DNS, ping, TLS), from its own
  network, over its existing outbound connection. A relay that goes silent
  suppresses the alerts of its devices like a parent would.
- Agent image `ghcr.io/noekan/dumbmonit-agent` (same tags as the server) and
  `docker-compose.agent.yml`, for Docker hosts and remote sites.

### Changed

- The network collectors moved to the `dumbmonit-collectors` crate, shared by
  the server and the agent; the server re-exports them under their old paths.

## 0.1.0-alpha.1 — 2026-09-16

First tagged build, for early testers: `ghcr.io/noekan/dumbmonit:0.1.0-alpha.1`
(also `:latest`). Everything is still moving; see the README status section.

### Added

- Sources: SNMP (auto-profiled), Proxmox VE and PBS, Synology DSM and Active
  Backup for Business, Linux/Windows agent with Docker (restart, update with
  rollback, prune) and Plakar backups, HTTP/TCP/DNS/ping/TLS monitors,
  network discovery.
- Alerting: 41 built-in rules, dependency suppression, seasonal baseline,
  forecasts, maintenance windows, notification policy (hysteresis, flap hold,
  cooldown, quiet hours, batching, hourly cap), 22 channels.
- Accounts (admin/viewer), OIDC single sign-on, API tokens, built-in MCP
  server for assistants, public status pages, wall mode, command palette.
- Single container: the server runs the VictoriaMetrics binary shipped in
  the image as a child process.

### Fixed

- Alerts are keyed on the device id: deleting, pausing or renaming a device
  no longer leaves phantom "Device unreachable" alerts.
- Queued agent commands expire after 10 minutes and can be cancelled; the UI
  says when an agent must be reinstalled to run commands.
- OIDC only links an existing local account on a verified e-mail, never a
  password-holding admin; open redirect on login closed; security headers.
- Phone layouts in Settings and Alerts; status page banner; notification
  lines name the VM/container/service concerned.

### Changed

- **EzyMonit is now DumbMonit.** Every identifier follows: the crates and
  binaries (`dumbmonit-server`, `dumbmonit`, `dumbmonit-agent`), the image
  (`ghcr.io/noekan/dumbmonit`), the environment variables (`DUMBMONIT_*`), the
  database file (`/data/dumbmonit.db`), the session cookie
  (`dumbmonit_session`), the agent token prefix (`dmon_`), the agent paths
  (`/etc/dumbmonit/agent.yaml`, `/usr/local/bin/dumbmonit-agent`, unit
  `dumbmonit-agent.service`; on Windows the `DumbMonitAgent` service under
  `C:\ProgramData\DumbMonit`) and the metric prefix (`dumbmonit_`).
  Compatibility:
    - `EZYMONIT_*` variables are still read as a fallback, with one startup
      warning per variable (`EZYMONIT_X is deprecated, use DUMBMONIT_X`).
    - `/data/ezymonit.db` is renamed to `dumbmonit.db` at startup.
    - Agent tokens `ezym_…` keep working; newly created ones are `dmon_…`.
    - The session cookie changed name: every user logs in again once. The
      browser's theme preference is migrated.
    - The metric prefix changed from `ezymonit_` to `dumbmonit_` with no
      compatibility (pre-1.0). Existing series stay in VictoriaMetrics under
      the old name, orphaned: graphs restart from the upgrade and the old data
      ages out with the retention. Custom alert rules written with the old
      prefix must be edited.
- **One container.** The image ships the VictoriaMetrics binary
  (`/victoria-metrics-prod`, from `victoriametrics/victoria-metrics:v1.152.0`).
  When `DUMBMONIT_VM_URL` is unset, the server starts it as a child process on
  `127.0.0.1:8428`, stores its series under `/data/vm` (the same volume as the
  database and `secret.key`), forwards its log lines into the server log,
  restarts it with a backoff if it dies and stops it at shutdown (SIGTERM, 20 s
  of grace, then kill). Setting `DUMBMONIT_VM_URL` keeps using an external
  instance, as before.
- New environment variables for the embedded VictoriaMetrics:
  `DUMBMONIT_VM_BINARY` (default `/victoria-metrics-prod`),
  `DUMBMONIT_VM_LISTEN` (default `127.0.0.1:8428`), `DUMBMONIT_VM_RETENTION`
  (default `12` months; `30d`, `2y`), `DUMBMONIT_VM_MEMORY` (default `256MB`).
  The flags `-search.maxUniqueTimeseries=100000`,
  `-search.maxConcurrentRequests=4` and `-dedup.minScrapeInterval=10s` are set
  by the server.
- `docker-compose.yml` declares the project name `dumbmonit` and a single
  volume with a fixed name, `dumbmonit-data`. The development overlay sets
  `DUMBMONIT_VM_LISTEN=0.0.0.0:8428` and publishes port 8428.
- `GET /api/health` reports `victoria: {ok, embedded}`; `embedded` is `true`
  when the server runs its own VictoriaMetrics.
- The agent installers (`install.sh`, `install.ps1`) migrate an existing
  `ezymonit-agent` / `EzyMonitAgent` installation in place: old service stopped
  and removed, configuration moved to the new path, new service installed.

### Removed

- The `victoriametrics` service of `docker-compose.yml`, and with it the
  `vm-data` volume and the `depends_on` between the two containers.

### Migration

From the two-container EzyMonit deployment, whose Compose project was named
`ezymonit`: stop it with `docker compose down` in the old directory, copy its
two volumes into the new one, then start the new Compose file.

```bash
docker volume create dumbmonit-data
docker run --rm -v ezymonit_ezymonit-data:/from -v dumbmonit-data:/to alpine cp -a /from/. /to/
docker run --rm -v ezymonit_vm-data:/from -v dumbmonit-data:/to alpine sh -c 'mkdir -p /to/vm && cp -a /from/. /to/vm/'
docker compose up -d
```

The old VictoriaMetrics data directory has the layout the embedded one uses.
Keeping the external VictoriaMetrics is the alternative: set `DUMBMONIT_VM_URL`
and skip the second copy.

On each monitored machine, re-running the agent install one-liner migrates the
old `ezymonit-agent` in place; the existing `ezym_…` token can be reused.
Details in the documentation: [Install with Docker](docs/install/docker.md#upgrading)
and [Linux and Windows agent](docs/devices/agent.md#upgrade).
