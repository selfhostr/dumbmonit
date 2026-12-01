# TrueNAS

ZFS storage server (TrueNAS SCALE, now TrueNAS Community Edition): the health of
every pool and the disk that failed, scrubs and resilvers, pool and dataset usage
against their quotas, snapshots and replication, disk temperature and SMART
self-tests, the alerts TrueNAS raises itself, services and the machine.

## Network ports to open

From the DumbMonit server (or its relay agent) to the device:

| Port | Protocol | Purpose |
|---|---|---|
| 443 | TCP | Web UI and API (HTTPS, default) |
| 80 | TCP | Only with the HTTP protocol option |

!!! warning "Tested against a test instance only"

    This integration was built and verified against TrueNAS 25.04.2.6, installed
    from the official ISO in a virtual machine for the purpose — a RAIDZ1 pool,
    datasets, snapshot and replication tasks, then the same pool with a disk taken
    offline — not against a NAS that has been holding a household's photos for
    years. A virtual machine has no disk temperatures and no SMART results, so
    those follow TrueNAS's source code rather than an observed answer. Every call
    is a read. Tell us what breaks.

## The failure this is for

A mirror or RAIDZ vdev that loses a disk keeps serving the data. The share stays
mounted, backups keep running, the web interface of every other tool stays
green — and the pool now has no redundancy left. The second disk takes the pool.
`truenas_pool_healthy` drops to 0 on the first one, the **NAS pool degraded**
rule fires, and the monitor page names the disk.

## The monitor page

Beyond the generic charts, a TrueNAS monitor shows three panels, read from what
the probe stored — opening the page never queries the NAS itself:

* **Pools and disks** — each pool with its state in a word, ZFS's own sentence
  when something is wrong, how full it is, its layout (mirror, RAIDZ, cache,
  log), its read, write and checksum error counts, and above all the name of any
  disk that is not `ONLINE`. A scrub or resilver in progress shows its progress.
  Then every disk: model, serial, type, size, pool, temperature and the result
  of its last SMART self-test.
* **Datasets and protection** — each dataset with its usage against its quota,
  its snapshot count and when a snapshot task last covered it; the last scrub of each
  pool and whether it is overdue; every replication and periodic snapshot task
  with its state, its last run, the last snapshot it handled and, when it
  failed, TrueNAS's own error sentence.
* **NAS health** — the alerts TrueNAS has raised itself, most severe first, then
  the stopped services, then the machine: version, uptime, load, memory, CPU.

## What it watches

All metrics are prefixed `dumbmonit_truenas_`.

| Family | Metrics | Labels |
|---|---|---|
| Identity | `version_info` (the version, without the `TrueNAS-SCALE-` prefix older releases put in front) | `version` |
| Machine | `uptime_seconds`, `load1/5/15`, `memory_total_bytes`, `cpu_count` | |
| Pools | `pool_healthy` (ZFS's own verdict: 0 on `DEGRADED` as on `FAULTED`), `pool_warning` (resilvering, features not enabled), `pool_status_info`, `pool_size/allocated/free_bytes`, `pool_used_percent`, `pool_fragmentation_percent` | `pool`, and `status` for the info series |
| Pool devices | `pool_device_errors` (cumulated since the last `zpool clear`), `pool_devices_unhealthy` (both absent when the pool cannot be opened) | `pool`, `kind` (`read`, `write`, `checksum`) |
| Scrubs | `pool_scan_running`, `pool_scan_percent` (only while running), `pool_last_scrub_age_seconds`, `pool_last_scrub_errors`, `pool_scrub_threshold_days` | `pool`, `function` (`SCRUB`, `RESILVER`) |
| Datasets | `dataset_used_bytes`, `dataset_available_bytes`, `dataset_quota_bytes` and `dataset_quota_used_percent` (absent without a quota), `dataset_snapshots`, `dataset_snapshot_age_seconds` (age of the last snapshot taken by a periodic task covering the dataset; absent when none does), `dataset_locked` (encrypted datasets only) | `dataset`, `pool` |
| Snapshots | `snapshots` (total) | |
| Disks | `disk_temperature_celsius`, `disk_size_bytes`, `disk_smart_failed` (absent for a disk never tested) | `disk`, `serial` |
| Alerts | `alerts` — the number of active alerts per level, zero included | `level` (`INFO` … `EMERGENCY`) |
| Tasks | `replication_error`, `replication_last_run_age_seconds`, `snapshot_task_error`, `snapshot_task_last_run_age_seconds` (enabled tasks only) | `task` |
| Services | `service_running` (services set to start with the NAS only) | `service` |
| Collection | `up`, `scrape_errors`, `scrape_duration_seconds` | |

A few things TrueNAS does that are worth knowing:

* **The last scrub lives only in the pool's scan record.** There is no scrub
  history in the API, and a resilver overwrites the scan record: after a
  resilver, the date of the last scrub is simply unknown until the next one
  finishes, and `pool_last_scrub_age_seconds` is absent rather than wrong.
* **A pool that cannot be opened** — exported, or with too many disks missing —
  still appears, with no layout and no sizes. Its `pool_healthy` is 0; the
  device and size series are absent rather than zero.
* **An unset quota is not a quota of zero.** TrueNAS answers `parsed: null` for
  "no quota" and DumbMonit publishes no quota series for that dataset.
  `quota` takes precedence over `refquota` when both are set.
* **Snapshot counts come from ZFS's own cache** (`snapshots_count`), and the
  total from TrueNAS's fast snapshot count — no snapshot is ever listed. The
  total is larger than the sum of the per-dataset counts: it includes the
  snapshots of TrueNAS's internal datasets, which the dataset list hides.
* **The age of the newest snapshot of a dataset** is the last run of the
  periodic snapshot task that covers it, directly or through a recursive parent.
  TrueNAS cannot give the date of the newest snapshot without listing them all,
  so a dataset no task covers has no age — which is itself worth knowing.
* **Temperatures are read from TrueNAS's cache** (`only_cached`), refreshed by
  TrueNAS every five minutes or so. A sleeping disk is never woken up, and a
  disk with no reading has no series.
* **Nothing is ever started.** No scrub, no SMART test, no update check, no
  replication run. The probe reads.
* **Paths that changed between versions are optional.** `zfs/snapshot` became
  `pool/snapshot` in 25.10 and both are tried; `smart/test/results` disappeared
  in 25.10 and is then skipped in silence.

### Deeper checks

Besides pools, disks and tasks, the collector reads a few more places where a
NAS fails quietly. Each call is optional: a TrueNAS version that does not have
it, or a refused call, costs those metrics and nothing else.

* **Web interface certificate.** `certificate_expiry_days` per certificate
  (negative once expired). Only the certificate that serves the web interface
  is marked `in_use="1"`, and only that one raises an alert: a spare
  certificate that lapsed bothers nobody. Certificate signing requests are
  ignored.
* **Boot pool.** `boot_pool_healthy` and `boot_pool_used_percent`. A degraded
  boot mirror still boots; the next device to fail leaves the NAS without a
  system. Old boot environments pile up with each update and a full boot pool
  blocks the next one.
* **Remote backup tasks.** Cloud sync, rsync and cloud backup tasks:
  `backup_task_failed` (1 when the last job failed, 0 when it succeeded) and
  `backup_task_last_run_age_seconds`. Disabled tasks, tasks never run and jobs
  still running publish no failure. Governed by the `tasks` option.
* **Apps and virtual machines.** `app_running`, `app_crashed` and
  `app_upgrade_available` per app, and `vm_running` for the virtual machines
  set to start with the NAS only (a machine you stopped on purpose has no
  series). Governed by the `services` option. The [topology map](../using/topology.md)
  draws these apps and virtual machines under the NAS, and
  [child monitors](../using/auto-children.md) can link each one to the monitor
  that already watches it.

Added built-in rules: NAS certificate expiring (14 days), NAS certificate
expired (2 days), NAS boot pool degraded, NAS boot pool almost full (85%), NAS
remote backup task failed, NAS app crashed, NAS virtual machine stopped.

Built-in rules that apply: Monitor unreachable, NAS pool degraded, NAS disk
errors, NAS pool almost full, NAS scrub found errors, NAS scrub overdue, NAS disk
failed its SMART test, NAS disk too hot, NAS dataset near its quota, NAS
replication failed, NAS snapshot task failed, NAS snapshots stale, TrueNAS alert
raised, NAS service stopped. Notifications name the pool, disk, dataset, task or
service concerned.

## What to prepare in TrueNAS

The steps below are the ones the notice next to the form shows.

1. Open Credentials → Groups → Add, name the group as follows and give it the Local Administrator privilege.

    ```
    dumbmonit
    ```

2. Open Credentials → Users → Add, name the account as follows and make dumbmonit its primary group. Leave shell access, sudo and SSH off.

    ```
    dumbmonit
    ```

3. Open Credentials → Users → API Keys → Add, pick the dumbmonit user, name the key and copy it: TrueNAS shows it only once.
4. On TrueNAS 24.10, the path is the user menu at the top right → API Keys → Add.
5. In DumbMonit, enter the NAS address (for example nas.lan) and paste the key. Keep HTTPS.

### Required permissions

- **Local Administrator (group privilege)** — The only privilege the REST API accepts for a key

!!! warning
    This key can change anything on the NAS, because TrueNAS offers no read-only key over its REST API: keep it for DumbMonit alone and revoke it if it leaks. TrueNAS ships a self-signed certificate: if the connection is refused, tick "Accept an unverifiable certificate" in the options.

Vendor documentation: [Managing API keys](https://www.truenas.com/docs/scale/25.04/scaletutorials/toptoolbar/managingapikeys/).

### Why these permissions

Over the REST API that DumbMonit uses, **TrueNAS has no read-only key**. Its
read-only roles were only wired into its newer WebSocket API; a key whose user
is a Read-Only Administrator is refused, with an empty `403`, on every REST
call. This was checked on TrueNAS 25.04.2.6: a Read-Only Administrator key got
`403` on all 55 REST paths tried, and the very same key worked over the
WebSocket API. The key must belong to a user with the Local Administrator
privilege, so it gets a user and a group of its own, and nothing else.
DumbMonit itself only ever reads: it never starts a scrub, a SMART test, an
update or a replication.

Keep HTTPS: TrueNAS revokes a key it ever receives over plain HTTP from another
machine. Shell access, sudo and SSH are not needed. On TrueNAS 24.10 a key
belongs to no user.

Address: `192.168.1.20`, `nas.lan`, `nas.lan:8443`, `[fd00::20]` or a full URL.
The `https` scheme and port 443 are added if missing.

TrueNAS has announced that the REST API will be removed in TrueNAS 26, in favour
of the WebSocket API. Until then, REST is what every release up to 25.10 serves.

## Options

| Key | Label | Default | Help |
|---|---|---|---|
| `scheme` | Protocol | `https` | Keep HTTPS: TrueNAS revokes an API key it receives over plain HTTP from another machine. |
| `port` | Web interface port | `443` | Used if the address does not give a port. |
| `insecure_tls` | Accept an unverifiable certificate | `false` | TrueNAS ships with a self-signed certificate by default. |
| `request_timeout_seconds` | Timeout per request (seconds) | `20` | Time allowed for each API call, from 1 to 120. |
| `datasets` | Watch the datasets | `true` | Usage against quota, snapshot count, last snapshot change. |
| `disks` | Watch the disks | `true` | Inventory and cached temperatures; a sleeping disk is never woken. |
| `smart` | Read the SMART test results | `true` | The last self-test of each disk; none is ever started. |
| `alerts` | Read TrueNAS's own alerts | `true` | The alert list TrueNAS keeps itself, dismissed alerts left out. |
| `tasks` | Watch replication and snapshot tasks | `true` | State, last run and last snapshot of each task. |
| `services` | Watch the services | `true` | Services set to start with the NAS, and whether they run. |

## Built-in alert rules

These rules come with DumbMonit and are enabled from the start. Each one can be edited or turned off under Alerts; the [built-in rules reference](../alerting/rules.md#truenas) lists every rule of every integration.

| Rule | What | Default threshold | Hold | Severity | Reminder |
|---|---|---|---|---|---|
| NAS pool degraded | ZFS no longer calls a pool healthy (`dumbmonit_truenas_pool_healthy`). A degraded pool still serves its data, which is exactly why nobody notices until the next disk fails. The monitor page names the disk. | < 1 | 5 min | Warning (`critical`) | 6 h |
| NAS disk errors | Disks of a pool have reported read, write or checksum errors since the last `zpool clear` (`dumbmonit_truenas_pool_device_errors`, one series per kind). | > 0 | 15 min | Advisory (`warning`) | 24 h |
| NAS pool almost full | A pool is more than 85 % full (`dumbmonit_truenas_pool_used_percent`). ZFS slows down well before it is full. Clears at 80 %. | > 85 % | 30 min | Advisory (`warning`), escalates after 7 d | 24 h |
| NAS scrub found errors | The last scrub of a pool found damaged data (`dumbmonit_truenas_pool_last_scrub_errors`). | > 0 | 5 min | Warning (`critical`) | 24 h |
| NAS scrub overdue | A pool has not completed a scrub in more than 45 days (`dumbmonit_truenas_pool_last_scrub_age_seconds`). Absent after a resilver, which erases the record of the last scrub. | > 45 d | 1 h | Info (`info`) | 7 d |
| NAS disk failed its SMART test | A SMART self-test in a disk's log failed (`dumbmonit_truenas_disk_smart_failed`). A disk never tested has no series. | > 0 | 5 min | Warning (`critical`) | 24 h |
| NAS disk too hot | A disk is above 55 °C (`dumbmonit_truenas_disk_temperature_celsius`, read from TrueNAS's cache). Clears at 50 °C. | > 55 °C | 15 min | Advisory (`warning`) | 6 h |
| NAS dataset near its quota | A dataset has used more than 90 % of its quota (`dumbmonit_truenas_dataset_quota_used_percent`): at 100 % its writes fail while the pool still has room. No quota, no series. | > 90 % | 30 min | Advisory (`warning`) | 24 h |
| NAS replication failed | An enabled replication task is in error (`dumbmonit_truenas_replication_error`): the copy on the other side is getting older. | > 0 | 10 min | Advisory (`warning`) | 12 h |
| NAS snapshot task failed | An enabled periodic snapshot task is in error (`dumbmonit_truenas_snapshot_task_error`). | > 0 | 10 min | Advisory (`warning`) | 12 h |
| NAS snapshots stale | An enabled periodic snapshot task has not run for more than eight days (`dumbmonit_truenas_snapshot_task_last_run_age_seconds`): a task that stops running does not fail, it goes quiet. | > 8 d | 1 h | Advisory (`warning`) | 24 h |
| TrueNAS alert raised | TrueNAS itself has raised an alert of level ERROR or above (`dumbmonit_truenas_alerts`). Its own sentence is on the monitor page. | > 0 | 10 min | Advisory (`warning`) | 12 h |
| NAS service stopped | A service set to start with the NAS is stopped (`dumbmonit_truenas_service_running`). A service switched off on purpose has no series. | < 1 | 10 min | Advisory (`warning`) | 6 h |
| NAS certificate expiring | The certificate that serves the TrueNAS web interface expires in less than 14 days: browsers, apps and replication peers will refuse it (`dumbmonit_truenas_certificate_expiry_days{in_use="1"}`). | < 14 d | 1 h | Advisory (`warning`) | 24 h |
| NAS certificate expired | The certificate that serves the TrueNAS web interface expires in less than 2 days, or already has (`dumbmonit_truenas_certificate_expiry_days{in_use="1"}`). | < 2 d | 15 min | Warning (`critical`) | 12 h |
| NAS boot pool degraded | The boot pool is no longer healthy: the NAS still boots from the remaining device, until that one fails too (`dumbmonit_truenas_boot_pool_healthy`). | < 1 | 10 min | Advisory (`warning`) | 12 h |
| NAS boot pool almost full | The boot pool is more than 85 % full: old boot environments pile up with every update and block the next one. Clears below 80 % (`dumbmonit_truenas_boot_pool_used_percent`). | > 85 % | 1 h | Advisory (`warning`) | 24 h |
| NAS remote backup task failed | The last run of a cloud sync, rsync or cloud backup task failed: the remote copy is getting older (`dumbmonit_truenas_backup_task_failed`). | > 0 | 10 min | Advisory (`warning`) | 12 h |
| NAS app crashed | An app is in the crashed state (`dumbmonit_truenas_app_crashed`). | > 0 | 10 min | Advisory (`warning`) | 6 h |
| NAS virtual machine stopped | A virtual machine set to start with the NAS is not running (`dumbmonit_truenas_vm_running`). | < 1 | 10 min | Advisory (`warning`) | 6 h |

## Known limits

- Over the REST API DumbMonit uses, TrueNAS has no read-only key: the key belongs to a full administrator. DumbMonit only ever reads, and never starts a scrub, a SMART test or a replication.
- The age of the newest snapshot of a dataset is the last run of the snapshot task that covers it. A dataset no task covers has no age.
- Temperatures come from TrueNAS's cache, refreshed about every five minutes. A sleeping disk is never woken up.
- SMART test results left the API in TrueNAS 25.10 and are skipped from that version on.
- The certificate rules only watch the certificate that serves the web interface.

## Common errors

| Symptom | Likely cause |
|---|---|
| Authentication error mentioning Local Administrator | The key's user is not a full administrator — typically a Read-Only Administrator. TrueNAS refuses such a key on every REST call, with an empty `403`. |
| Authentication error "Invalid API key" | The key was mistyped, deleted, expired — or revoked by TrueNAS because it was sent once over plain HTTP from another machine. Create a new one and keep HTTPS. |
| Certificate error | Self-signed certificate: install a trusted one (ACME is built in) or enable `insecure_tls`. |
| No disk temperatures | The NAS runs in a virtual machine, or TrueNAS has not polled the disks yet since it started. Readings come from its cache. |
| No SMART series | No self-test has ever run on that disk, or the NAS runs TrueNAS 25.10, which removed that call. Schedule SMART tests in Data Protection. |
| No `pool_last_scrub_age_seconds` | The last scan of that pool was a resilver, which erases the record of the last scrub, or the pool was never scrubbed. |
| A dataset has no quota series | It has no quota. An unset quota is not a quota of zero. |
| "NAS pool degraded" and the page shows no disk name | The pool cannot be opened at all (exported, or too many disks missing): TrueNAS then reports no layout. |
| `scrape_errors` above zero | One optional call failed for a reason other than a missing path — a timeout, usually. The other metrics are unaffected. |
