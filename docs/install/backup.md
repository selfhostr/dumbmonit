# Backup and restore

Two different things, for two different accidents.

| | Encrypted bundle | Scheduled local backup |
|---|---|---|
| What it holds | The configuration: monitors and their credentials, rules, channels, status pages, accounts, tokens. | The whole database, as one file, plus `secret.key`. |
| Where it goes | Wherever you put it — it is encrypted with a passphrase you choose. | `/data/backups/`, inside the same volume. |
| What it saves you from | A lost server, a move to new hardware, a fresh install. | The change you regret ten minutes later, an upgrade that went wrong. |
| What it does not hold | Metrics history, alert state and history, the audit log, sessions. | Metrics history (`vm/`, `vm-long/`) and logs (`vlogs/`). |

Neither replaces an archive of the whole volume if you want the graphs back
too; that is at the bottom of this page.

!!! note "With PostgreSQL"
    The scheduled local backup copies the SQLite file, so it is off when the
    server uses [PostgreSQL](postgresql.md#backups): back up that database
    with `pg_dump`. The encrypted bundle works the same with both databases.

!!! danger "`/data/secret.key` is what decrypts your monitor credentials"
    SNMP communities, Proxmox tokens, SMTP passwords and heartbeat URLs are
    stored encrypted with a key derived from the instance secret. On first start
    DumbMonit writes it to `/data/secret.key` (or reads it from
    `DUMBMONIT_SECRET` if you set one).

    **A copy of the database without that file restores an instance that cannot
    talk to anything.** The server notices and refuses to start with an explicit
    message rather than failing on every probe — but the credentials are gone,
    and every monitor has to be entered again.

    The encrypted bundle is the one exception: its secrets are re-encrypted with
    your passphrase, so it restores onto a fresh instance that has its own,
    brand-new secret.

## The encrypted bundle

**Settings → Backup → Download the bundle.** Choose a passphrase of at least 16
characters — three words is enough — and confirm it. The file that comes down is
plain JSON with an encrypted body:

```json
{
  "format": "dumbmonit-backup",
  "version": 1,
  "created_at": "2026-09-22 19:04:11",
  "source_version": "0.1.0-alpha.3",
  "summary": { "targets": 12, "channels": 2, "rules": 41 },
  "kdf": { "algorithm": "argon2id", "salt": "…", "m_cost": 32768, "t_cost": 3, "p_cost": 1 },
  "cipher": "aes-256-gcm",
  "payload": "…"
}
```

The header stays readable so you can tell what a file is before typing anything.
Everything else — addresses included — is inside `payload`, encrypted with
AES-256-GCM under a key derived from your passphrase by Argon2id. There is **no
recovery**: a bundle whose passphrase is lost is lost.

!!! warning "The bundle holds every credential of this instance"
    Anyone with the file and the passphrase can read the password of every
    monitor you monitor. Keep it where you keep passwords.

### What is in it

| Section | Contents |
|---|---|
| `targets` | Monitors: name, kind, address, interval, options, parent, relay agent, and the credential. |
| `rules` | Alert rules, including built-in ones you have retuned or disabled. |
| `rule_overrides` | Per-monitor thresholds and exclusions. |
| `alert_correlations` | [Event correlation](../alerting/correlation.md) rules: cause, symptoms, scope and window. |
| `channels` | Notification channels, their settings, their per-channel policy and their secrets. |
| `notify_policy` | The global notification policy (grouping, hourly cap, flapping, public URL). |
| `silences` | Maintenance windows. |
| `status_pages` | Public status pages and the services each one lists. |
| `incidents` | Incidents and maintenance announcements, with their updates and post-mortems. |
| `slos` | Service level objectives: target, window, alerting on or off, and the monitors and folders they cover. |
| `monitor_templates` | Monitor templates: name, type, settings and tags (never a secret), check interval and notification channels, by name. |
| `target_channels` | The notification channels each monitor picked for itself, by channel name. |
| `business_services` | Business services: aggregation rule, minimum of healthy components and components, by monitor reference. |
| `network_maps` | Drawn network maps: placed devices (by type and address), links setting and background image. |
| `annotations` | Change markers drawn on the charts, with the monitors, folder or tags they apply to. |
| `calculated_metrics` | Metrics you defined from other metrics (ratio, sum, change, average). |
| `dashboards` | Each account's dashboards: widgets, time range and sharing, by owner and name, and each account's and the instance's home page. A dashboard whose account is missing is skipped. |
| `auto_children` | Automatic child monitors: each parent's settings, and the children it already knows with their origin keys, so none is created twice after a restore. |
| `variables` | Global variables, secret ones included, with their value (the bundle itself is encrypted by your passphrase). |
| `value_maps` | Value maps: the word and tone given to each code a metric reports, and the metric families they describe. |
| `users` | Accounts: username, display name, email address, role, SSO link, enabled or not. |
| `auth_policy` | The authentication policy: whether admins and operators must use two-factor authentication. |
| `agent_tokens` | Agent enrolment tokens, as hashes. Installed agents keep pushing after a restore. Tokens from an older backup are renamed to opaque `tok_…` identifiers. |
| `agent_update_rollout` | The rollout waves of the automatic agent updates: waves, delay, failure threshold and pause. |
| `api_tokens` | API tokens, as hashes. Existing tokens keep working. |
| `push_monitors` | Heartbeat tokens, so the URLs your cron jobs already call stay the same. |
| `locations` | World map locations (name, address, spot, site); each monitor keeps its location. |
| `backup_destinations` | Off-site destinations of the local backups, their settings (confirmed SFTP host key included) and their credentials. Upload results are not in it. |

Monitors are matched on **kind + address**, which is also the unique key of the
table: importing the same bundle twice never creates a second copy of anything.

### Account passwords

By default accounts are exported **without** their password hash, TOTP secret or
recovery codes. Restored accounts then exist with the right name and role, but
nobody can sign in with them until an administrator sets a password — or until
they sign in through SSO, which needs nothing from the bundle.

Turn on **Include account passwords and 2FA secrets** when you are moving an
instance rather than copying its configuration. An Argon2 hash in a file that
travels can be attacked offline for as long as the attacker likes; the default
is the safe one.

### What is not in it

Metrics history (that lives in VictoriaMetrics, not in the database), alert
state and history, anomaly baselines, the audit log, open sessions, the
registration and last-seen of agents, and the probe caches of the Proxmox and
Synology panels. They are observations, not settings: they come back on their
own.

And **not the instance secret**. That is the point: the bundle carries its
secrets re-encrypted under your passphrase precisely so that it can be restored
somewhere that has never seen `secret.key`.

### Restoring onto a fresh instance

1. Start the new container and create the first administrator account at
   `/setup`, with the setup code printed in its logs. That account is yours; the restore will not touch it.
2. **Settings → Backup → Restore a bundle.** Pick the file, type the passphrase,
   and press **Check this backup**.
3. Read the report. It says, section by section, what would be **created**, what
   would be **updated** because it differs from what is already here, and what is
   already identical — plus a note for anything it could not place, such as a
   rule that pointed at a monitor the bundle does not contain.
4. Press **Restore for real**.

Three rules the restore never breaks:

- **Nothing is ever deleted.** A restore makes what the bundle describes exist;
  anything the instance has in addition stays.
- **Nothing is ever duplicated.** Every item is matched on its natural key —
  kind + address for a monitor, `uid` for a rule, name for a channel, slug for a
  status page. Restoring the same bundle twice reports everything as already
  identical and writes nothing.
- **Existing accounts are left alone.** An account whose username is already
  here is skipped, never overwritten: a file must not be able to change the role
  or the password of the administrator running the restore.

A dry run is not a simulation of the restore, it *is* the restore, run inside a
transaction that is rolled back at the end. The report cannot be wrong about
what applying would do.

A bundle written by a newer DumbMonit is refused with a sentence that says so —
upgrade first, then restore. A bundle that has been modified, or whose
passphrase is wrong, is refused too: AES-GCM cannot tell the two apart, and
neither can the message.

### From the command line

Both routes need an administrator **session**, not an API token: a token lives
in a script, and a script has no business exporting every credential of the
instance.

```bash
# Sign in
curl -s -c jar -X POST https://localhost:8080/api/auth/login \
  -H 'content-type: application/json' -H 'X-Requested-With: DumbMonit' \
  -d '{"username":"admin","password":"…"}'

# Export
curl -s -b jar -X POST https://localhost:8080/api/backup \
  -H 'content-type: application/json' -H 'X-Requested-With: DumbMonit' \
  -d '{"passphrase":"three words are enough"}' -o backup.json

# Dry run, then apply
jq -n --slurpfile b backup.json \
  '{bundle: $b[0], passphrase: "three words are enough", apply: false}' > restore.json
curl -s -b jar -X POST https://localhost:8080/api/backup/restore \
  -H 'content-type: application/json' -H 'X-Requested-With: DumbMonit' \
  -d @restore.json | jq
```

## Scheduled local backups

DumbMonit writes a copy of its own database on a schedule, by default **once a
day, keeping the last seven**, into `/data/backups/`:

```
/data/backups/dumbmonit-20260922-030000.db
/data/backups/dumbmonit-20260922-030000.key
```

The `.db` file is produced with SQLite's `VACUUM INTO`: an online, consistent
copy written while the server keeps running, not a file copy that could catch
the database mid-write. `sqlite3` opens it as it is, with no journal to replay.
The `.key` beside it is the copy of `secret.key` — together, the pair is enough
to rebuild the instance.

They live in the same volume as the database, so they undo a mistake, not a lost
disk. [Off-site copies](#off-site-copies) send each one to an S3 bucket, a
WebDAV folder or an SFTP server as soon as it is written.

### Settings

| Variable | Default | Role |
|---|---|---|
| `DUMBMONIT_BACKUP_ENABLED` | `1` | `0`, `false`, `no` or `off` to stop writing scheduled backups. |
| `DUMBMONIT_BACKUP_DIR` | `<data dir>/backups` | Where they are written. Point it at a second volume to survive the first one. |
| `DUMBMONIT_BACKUP_INTERVAL_HOURS` | `24` | Hours between two backups. The first one happens one interval after startup, not at startup. |
| `DUMBMONIT_BACKUP_KEEP` | `7` | How many are kept. The oldest are removed, with their `.key`. |

The schedule (on or off, hours between backups, copies kept) can also be changed
in **Settings → Backup**. A value saved there applies without a restart and
travels with the encrypted bundle. A variable above that is set in the
environment still wins for its own setting, and the screen then says it is
managed by the environment. The directory is always the one from
`DUMBMONIT_BACKUP_DIR`.

Nothing else in the directory is ever touched: only files named
`dumbmonit-<timestamp>.db` and their `.key` are rotated.

When the instance secret comes from `DUMBMONIT_SECRET` there is no file to copy,
and none is written — keep that value in your password manager instead. The
Backup section says which of the two cases you are in.

### Downloading a copy

**Settings → Backup** lists the copies on disk and downloads the `.db` of any of
them (administrator signed in to the web interface only; each download is
written to the audit log). The `.key` is never served: take it from the volume.

### Knowing that it ran

Each run publishes three series:

| Metric | Meaning |
|---|---|
| `dumbmonit_instance_backup_last_success_seconds` | Unix timestamp of the last **successful** backup. A failed attempt never refreshes it. |
| `dumbmonit_instance_backup_last_status` | `1` if the last attempt succeeded, `0` if it failed. |
| `dumbmonit_instance_backup_size_bytes` | Size of the last file written. |

The built-in rule **DumbMonit backup did not run**
(`instance_backup_missing`) fires when the last success is more than two days
old — one missed night can be a restart, two is a problem. The series only
exists once a first backup has been written, so an instance with the schedule
turned off is never nagged about it.

`GET /metrics` also exposes `dumbmonit_backup_last_success_timestamp_seconds`
and `dumbmonit_backup_last_run_ok` (0 when the last attempt failed), for a
Prometheus that scrapes the instance; see [Metrics](../reference/metrics.md).

**Settings → Backup** shows the same thing without MetricsQL: the last run and
whether it succeeded, the files kept and their size, and **Back up now** to
write one immediately.

### Restoring one

Stop the stack, put the file back under the database's name, and restore the key
next to it:

```bash
docker compose stop
docker run --rm -v dumbmonit-data:/data alpine sh -c '
  cp /data/backups/dumbmonit-20260922-030000.db /data/dumbmonit.db &&
  cp /data/backups/dumbmonit-20260922-030000.key /data/secret.key &&
  rm -f /data/dumbmonit.db-wal /data/dumbmonit.db-shm'
docker compose start
```

Removing the `-wal` and `-shm` files matters: they belong to the database you
just replaced, and SQLite would try to apply them to the new one.

To read a backup without restoring it, copy it out and open it with `sqlite3`:

```bash
docker run --rm -v dumbmonit-data:/data -v "$PWD:/out" alpine \
  cp /data/backups/dumbmonit-20260922-030000.db /out/
sqlite3 dumbmonit-20260922-030000.db 'SELECT name, kind, address FROM targets;'
```

Credentials in that file stay unreadable without the matching `secret.key`.

## Off-site copies

**Settings → Backup → Off-site copies.** After each local backup — scheduled or
**Back up now** — the same `.db` file is uploaded to every enabled destination.
Each destination keeps its own number of copies: beyond it, the oldest
`dumbmonit-<timestamp>.db` files there are deleted, with their `.key`. Nothing
else at the destination is ever touched, so the folder or prefix can be shared
with other files; it should not be shared with **another DumbMonit instance**,
whose copies would count against yours.

A failed upload never affects the local backup. It is retried twice for a
network error or a busy server (not for a refused password), then shown on the
destination with its cause, and the local copy stays exactly as it was.

| Kind | Fields | Notes |
|---|---|---|
| S3-compatible | Endpoint, region, bucket, folder in the bucket, access key ID, secret access key, path-style | Leave the endpoint empty for AWS. MinIO and most self-hosted servers need **path-style**, as does an endpoint given as an IP address. Cloudflare R2 uses the region `auto`. One upload per file, up to 5 GiB. |
| WebDAV | Folder address, user name, password | The folder must exist. On Nextcloud, use `https://<server>/remote.php/dav/files/<user>/<folder>` and an app password. |
| SFTP | Host, port, user name, remote folder, host key fingerprint, password and/or private key | The private key must be Ed25519 or ECDSA in OpenSSH format; RSA keys are refused. The remote folder must exist. |

The S3 access key needs permission to put, list and delete objects in the
bucket (`s3:PutObject`, `s3:ListBucket`, `s3:DeleteObject` on AWS).

**Test** writes a small `dumbmonit-connection-test-….txt` file, checks that it
appears in the listing (pruning depends on it), and deletes it.

### The SFTP host key

DumbMonit never trusts an SFTP server on first use. Until a fingerprint is
confirmed, the connection is closed **before** any password or key is sent:
**Test** then shows the fingerprint the server presented. Compare it with the
server's own, then press **Confirm this key**:

```bash
# On the SFTP server
ssh-keygen -lf /etc/ssh/ssh_host_ed25519_key.pub
```

You can also paste the `SHA256:…` fingerprint in the form directly. If the
server later presents another key, uploads stop and the test says so: confirm
the new key only if you know the server was reinstalled. Changing the host or
the port drops the confirmed key.

### The encryption key

By default only the database goes off-site, **not** `secret.key`. That is
deliberate: whoever can read the destination could otherwise decrypt every
stored credential. Keep the key somewhere safe yourself (a password manager is
fine: it is one line), or a copy taken back from the destination restores an
instance that cannot talk to anything.

Turn on **Also upload the encryption key** for a destination only if you trust
it as much as this server. The `.key` is then uploaded next to each `.db`.

### Credentials

Secret access keys, passwords and private keys are stored encrypted with the
instance key, like monitor credentials, and are never sent back to the browser.
Leave a secret field empty when editing to keep what is saved. When the server
or the account of a destination changes, the secrets must be typed again: they
are never sent to a server they were not entered for. Creating, changing,
deleting and testing a destination are written to the audit log.

### Knowing that it was copied

Each destination shows its last upload: when, the size, and the cause of a
failure. `GET /metrics` exposes, per destination that has succeeded at least
once:

| Metric | Meaning |
|---|---|
| `dumbmonit_backup_offsite_last_success_timestamp_seconds{destination}` | Unix time of the last successful upload; `destination` is its name. |

Alert on `time() - dumbmonit_backup_offsite_last_success_timestamp_seconds > 2 * 86400`
to know when off-site copies stopped.

### From the command line

The routes are under `/api/backup/destinations`, administrator session only,
like the rest of `/api/backup` (see the [API reference](../reference/api.md)):

```bash
curl -s -b jar -X POST https://localhost:8080/api/backup/destinations \
  -H 'content-type: application/json' -H 'X-Requested-With: DumbMonit' \
  -d '{"name": "B2", "kind": "s3", "keep": 14,
       "settings": {"endpoint": "https://s3.eu-central-003.backblazeb2.com",
                    "region": "eu-central-003", "bucket": "my-backups",
                    "prefix": "dumbmonit", "access_key_id": "…"},
       "secrets": {"secret_access_key": "…"}}'
```

### Restoring from an off-site copy

Download the `.db` (and the `.key`, or take `secret.key` from where you keep
it), copy both into the volume, then follow [Restoring one](#restoring-one).

## Archiving the whole volume

The only way to keep the graphs as well. One named volume, `dumbmonit-data`,
holds everything: the database, the secret, the local backups and the
VictoriaMetrics data.

```bash
docker compose stop
docker run --rm -v dumbmonit-data:/data -v "$PWD:/backup" alpine \
  tar czf /backup/dumbmonit-data.tgz -C /data .
docker compose start
```

To restore, create the volume, extract the archive into it the same way, then
`docker compose up -d`.

If space matters, `--exclude=./vm --exclude=./vm-long --exclude=./vlogs` keeps the
archive small: the database and the secret are the setup; `vm/` (raw metrics),
`vm-long/` (5-minute aggregates) and `vlogs/` (logs) are only history. Stop the
container first if you want these directories consistent.

## What to do before an upgrade

1. **Settings → Backup → Back up now** — thirty seconds, and it includes the
   secret.
2. Download a bundle as well if the upgrade is a big one, or if you are moving
   to another machine.
3. `docker compose pull && docker compose up -d`. Migrations run at startup.

If it goes wrong, [restore the local backup](#restoring-one) and start the
previous image tag.
