# Synology DSM

Synology NAS through the DSM web API: volumes, storage pools, disk health,
temperature, Hyper Backup tasks, Active Backup for Business tasks, and
Synology Drive and Photos. The first reason to monitor a NAS is its disks: a
disk that heats up or whose SMART status degrades announces a failure long
before a volume falls over.

## Package or API?

You can use either way, or both on the same NAS. In DumbMonit, **Add a monitor
> Synology DSM** offers the two.

| | [Agent package (.spk)](synology-agent.md) | DSM API (this page) |
|---|---|---|
| Connection | The NAS connects out to DumbMonit; no port opened | DumbMonit connects to the NAS (port 5001) |
| Credential | Enrolment token, used once; no DSM account stored | A dedicated read-only DSM account, stored in DumbMonit |
| Reports | CPU, memory, disks, network; RAID arrays, volumes, disk temperatures, packages, SMB/NFS, UPS | Volumes, storage pools, disk health and SMART, temperatures, Hyper Backup and Active Backup tasks, Synology Drive and Photos |
| DSM version | 7.x only | 6 and 7 |
| Needs | Installing the package on each NAS | The NAS reachable from the server (or a relay agent) |

## Network ports to open

From the DumbMonit server (or its relay agent) to the device:

| Port | Protocol | Purpose |
|---|---|---|
| 5001 | TCP | DSM API (HTTPS, default) |
| 5000 | TCP | Only with the HTTP protocol option |

## What it watches

All metrics are prefixed `dumbmonit_synology_`.

| Family | Metrics | Labels |
|---|---|---|
| System | `system_info` (model, DSM version, firmware…), `uptime_seconds`, `temperature_celsius`, `temperature_warning`, `system_crashed`, `system_need_repair`, `storage_health` | `model`, `dsm_version`, `firmware` |
| CPU and memory | `cpu_usage_percent`, `cpu_user/system/other_percent`, `cpu_cores`, `memory_total/used/available/installed_bytes`, `memory_usage_percent`, `swap_usage_percent` | |
| Network | `network_rx_bytes_per_second`, `network_tx_bytes_per_second` | `interface` |
| Volumes | `volume_status`, `volume_total/used/available_bytes`, `volume_used_percent`, `volume_used_warning_percent`, `volume_used_critical_percent` | `volume`, `fs_type`, `raid_type` |
| Storage pools and SSD caches | `pool_status`, `pool_failed_disks`, `pool_total/used_bytes`, and the same four under `ssd_cache_` | `pool` or `ssd_cache`, `name`, `raid_type` |
| Disks | `disk_status`, `disk_smart_status`, `disk_temperature_celsius`, `disk_size_bytes`, `disk_bad_sector_exceeded`, `disk_life_below_threshold`, `disk_remaining_life_percent` (SSD only: the life the drive says it has left), `disk_unc_count` (DSM's unreadable-sector counter, the one it checks against its bad-sector threshold), `disk_info` | `disk`, `name`; on `disk_info`: `model`, `serial`, `vendor`, `firmware`, `type`, `ssd` |
| Volumes and pool operations | `volume_read_only`, `volume_locked`, `volume_inode_full` (`1` when raised); `volume_task_progress_percent`, `pool_task_progress_percent` (only while DSM runs a check, rebuild or resync; the `step` label names it); `pool_scrub_scheduled`, `pool_scrub_age_seconds` (time since the last data scrubbing finished; absent until one has run); `ssd_cache_hit_rate_percent`; `system_rebuilding` | `volume` / `pool`, `step` |
| Disk activity | `disk_busy_percent` (share of time the disk served requests; it stays near 100 % during a scrub or rebuild, so it is a measure, not an alert), `disk_read_bytes_per_second`, `disk_write_bytes_per_second`, `disk_read_iops`, `disk_write_iops` | `device`, `name` |
| Certificates | `certificate_expires_in_seconds` (negative once expired), `certificate_broken` | `certificate`, `subject`, `default` |
| Packages | `packages_installed`, `package_running` (`1` running, `0` stopped or any other state; at most 64) | `package`, `name` |
| Connections | `connections_total`, `connections` (open sessions by protocol: `smb`, `https`, `ssh`…; no user name or address is kept) | `protocol` |
| Hyper Backup | `backup_tasks`, `backup_running`, `backup_last_result`, `backup_last_run_age_seconds`, `backup_last_success_age_seconds`, `backup_next_run_in_seconds` | per task |
| Synology Drive | `drive_up`, `drive_team_folders`, `drive_team_folder_info`, `drive_connections` (see below) | `drive_team_folder_info`: `name` |
| Synology Photos | `photos_installed` (see below) | |
| Virtual machines and containers | `vm_running`, `vm_mac_info`, `container_running` (see below) | `vm`, `mac`, `container` |
| Security settings | `update_available`, `admin_account_enabled`, `autoblock_enabled`, `firewall_enabled` (`0`/`1`; read hourly, administrator account only, optional: absent when DSM refuses) | |
| Collection | `up`, `scrape_errors`, `scrape_duration_seconds` | |

Active Backup for Business metrics are the exception: they are prefixed
`dumbmonit_abb_` (see below).

`volume_status`, `disk_status` and `disk_smart_status` carry DSM's own word in
a label (`status`, `smart_status`) and a value on one scale: `0` normal, `1`
attention (a transient state such as `repairing` or `checking`, or a word DSM
introduced that DumbMonit does not know yet), `2` critical (`degrade`,
`crashed`, `failed`…). The unknown deliberately counts as `1`, never `0`.

A partial failure stays a successful probe: if the storage inventory fails, the
system state and utilisation are still published and the failure is counted in
`scrape_errors`. Only a failure on the API discovery call or on the connection
condemns the whole probe.

!!! note "What the disk rows cannot show"
    Reallocated-sector counts live in the per-disk SMART attribute table, which
    DSM only serves through an undocumented call whose shape DumbMonit has not
    been able to confirm. The rows therefore show what `load_info` gives:
    DSM's bad-sector verdict, its unreadable-sector counter (and its growth),
    and the SSD's remaining life.

!!! note "What changes between DSM versions"
    The same call does not answer the same fields on every DSM, and DumbMonit
    reads both forms rather than assuming one:

    * `disk_bad_sector_exceeded` comes from `exceed_bad_sector_thr` up to
      DSM 7.1 and from `sb_days_left_critical` — DSM's estimate of the days
      left before the drive reaches its bad-sector threshold — on DSM 7.2 and
      later, where the first field is gone. Same for `disk_life_below_threshold`
      and `remain_life_danger`;
    * `disk_remaining_life_percent` is a plain number on older DSM and an
      object carrying the value and whether DSM trusts it on DSM 7.2 and later.
      A value DSM marks untrustworthy is not published;
    * `volume_used_warning_percent` and `volume_used_critical_percent` repeat
      the thresholds set in DSM. DSM 7.4 no longer returns them, so on a recent
      NAS those two series simply do not exist — nothing is invented in their
      place.

## The monitor page

A Synology monitor gets its own panel above the charts:

* **At a glance** — CPU, memory (used of total), temperature and uptime, with
  DSM's own storage verdict as a plate (healthy, attention, crashed, repair
  needed);
* **Volumes** — one row per volume: usage bar, used of total, RAID type and
  file system, the volume's state in DSM's word (normal, degraded, crashed,
  repairing…);
* **Storage pools** — one row per pool: RAID type, the pool's state in DSM's
  word, how many of its disks DSM reports as failed, and how much of it is
  already handed to volumes. This is where redundancy lives: a RAID 5 that
  loses a disk keeps the volume on top of it at `normal` while it rebuilds, so
  the volume row says nothing and this one says everything. A pool fully
  allocated to its volumes is the normal end state, not a warning, so this
  figure is a sentence rather than a coloured gauge;
* **SSD cache** — one row per cache: its RAID type, its state and its size.
  The section is absent on a NAS without a cache. DSM's `load_info` carries no
  cache mode or hit rate, so neither is shown;
* **Disks** — one row per bay: model, size, temperature, SMART verdict, DSM's
  bad-sector verdict, the unreadable-sector counter and, on an SSD, the life
  left as a small bar;
* **Active Backup for Business** — the tasks, then every backed-up device with
  its rhythm and a thirty-day strip (see below).

Everything comes from what the probe stored: opening the page never queries
the NAS.

### Built-in rules for the NAS

| Rule | Severity | Fires when |
|---|---|---|
| Synology disk SMART warning | advisory | DSM no longer reports the disk's SMART status as `normal`, for 15 minutes. |
| Synology disk failed | warning | DSM reports the disk as crashed or failed, for 5 minutes. |
| Synology disk bad sectors | warning | The bad-sector count exceeds the threshold set in DSM, for 15 minutes. |
| Synology disk bad sectors growing | advisory | New unreadable sectors appeared in the last 24 hours (`delta(…disk_unc_count[24h]) > 0`). |
| Synology SSD wearing out | advisory | An SSD has less than 10 % of its rated life left, for an hour. |
| Synology volume degraded | warning | A volume is degraded or crashed, for 5 minutes. |
| Synology storage pool degraded | warning | A storage pool or SSD cache is degraded or crashed, for 5 minutes. A RAID 5 that loses a disk shows here first: DSM keeps the volume on top of it at `normal` while it rebuilds. |
| Synology volume almost full | advisory | A volume is 90 % full or more, for 15 minutes. |
| Synology temperature high | advisory | A disk is above 55 °C, or DSM raised its temperature warning, for 15 minutes. |
| Synology memory high | advisory | Memory usage above 95 % for 15 minutes. |
| Synology system partition crashed | warning | DSM reports `system_crashed`, for 5 minutes. |
| Synology system partition needs repair | advisory | DSM reports `system_need_repair`, for 30 minutes. |
| Synology CPU sustained high | advisory | CPU above 90 % for 15 minutes. |
| Synology swap heavily used | info | More than 60 % of the swap in use for an hour. |
| Synology DSM update available | info | `update_available` is 1 for an hour. |
| Synology Hyper Backup failed | advisory | The last run of a task failed (unreachable destination, checksum error…), for 10 minutes. A run in progress, a cancelled or a never-run task do not fire it. |
| Synology Hyper Backup success too old | info | No successful run of a task for more than 8 days. A monthly task needs a longer limit: edit the rule or silence it for that task. |
| Synology volume read-only | warning | A volume is read-only, for 5 minutes. |
| Synology volume locked | advisory | An encrypted volume is locked, for 10 minutes: its shares are unavailable. |
| Synology volume out of inodes | advisory | A volume has no free inode left, for 10 minutes. |
| Synology data scrubbing overdue | info | The last data scrubbing of a pool ended more than 200 days ago. |
| Synology certificate expiring | advisory | A DSM certificate expires in less than 14 days (an automatic Let's Encrypt renewal normally happens at 30). |
| Synology certificate about to expire | warning | A DSM certificate expires in less than 3 days, or already has. |
| Synology certificate broken | advisory | DSM marks a certificate as broken, for an hour. |

!!! note "Certificates, packages and connections"
    These come from three DSM APIs that Synology does not document
    (`SYNO.Core.Certificate.CRT`, `SYNO.Core.Package`,
    `SYNO.Core.CurrentConnection`); their shape follows the community library
    `synology-api`, and unlike the storage metrics they have not been checked on
    a real NAS yet. They are read as optional: if DSM refuses or answers
    differently, the series are simply absent, no error is counted and the other
    metrics are unaffected. Certificates and packages are read once an hour.

## Active Backup for Business

Active Backup for Business (ABB) backs up PCs, physical servers, virtual
machines and file servers to the NAS. If the package is installed and running,
DumbMonit reads its tasks on every probe; if it is not, the NAS simply does
not advertise the API and nothing is asked. The option `abb` turns the whole
family off.

The same holds for Hyper Backup: DSM lists a package's APIs only while that
package runs, so a NAS whose Hyper Backup is stopped — or which only receives
backups through Hyper Backup Vault — publishes no `backup_*` metric and
reports no error either. DumbMonit asks the NAS which APIs it has before
calling any of them, so a missing package is silence, never a failed probe.

| Metric | Value | Labels |
|---|---|---|
| `dumbmonit_abb_tasks` | Number of tasks. | |
| `dumbmonit_abb_task_last_status` | Last run: `1` success, `0` failed, `2` running, `-1` unknown (never run, cancelled, no backup). A *partial* success counts as failed: at least one device was not backed up. | `task`, `task_id`, `source_type`, `result` |
| `dumbmonit_abb_task_last_success_seconds` | Age of the last successful backup run, in seconds. Absent for a task that never succeeded. | `task`, `task_id`, `source_type` |
| `dumbmonit_abb_task_enabled` | `1` if the task has a schedule and is not paused, `0` if it only runs by hand. | `task`, `task_id`, `source_type` |
| `dumbmonit_abb_task_device_count` | Devices attached to the task. | `task`, `task_id`, `source_type` |

`task` is the task name as shown in ABB; `source_type` is `pc`, `vm`,
`physical_server`, `file_server` or `nas`; `result` is the raw result of the
last run (`success`, `partial_success`, `fail`, `cancel`, `no_backup`,
`running`, `none`).

The age is taken from the task history filtered on successful backup runs,
not from the task's "last result": after a nightly version purge, the last
result is the purge, not the backup. This costs one request per task, capped
at twenty tasks.

Built-in rules on tasks:

| Rule | Severity | Fires when |
|---|---|---|
| Active Backup task failed | warning | The last run failed, or was a partial success, for 10 minutes. The notification names the task. |
| Active Backup too old | advisory | No successful run for more than two days. |
| Active Backup task disabled | info | The task has no schedule, or its continuous backup is paused, for an hour. |

### Devices and their rhythm

A task-level rule is right for a server and wrong for a laptop: people do not
leave their laptops on, and "no backup for 24 hours" is Monday morning for
every office PC. DumbMonit therefore also watches ABB **device by device**,
against the device's own habits.

On every probe, the collector reads the per-device runs ABB keeps
(`SYNO.ActiveBackup.Overview` `list_device_transfer_size`, one call for all
devices, only what changed since the previous probe) and copies them into its
own database — bounded to ninety days per NAS — so that the model survives a
restart without re-reading a month of history. Then, for each device, it looks
at the last thirty days.

| Metric | Value | Labels |
|---|---|---|
| `dumbmonit_abb_device_state` | `0` ok, `1` idle, `2` learning, `3` running, `4` overdue, `5` failing, `6` never. | `device`, `device_id`, `task`, `task_id`, `state` |
| `dumbmonit_abb_device_overdue` | `1` while the device is overdue, `0` otherwise. | `device`, `device_id`, `task`, `task_id` |
| `dumbmonit_abb_device_consecutive_failures` | Failed attempts in a row since the last success (a cancelled run counts as neither). | same |
| `dumbmonit_abb_device_last_success_seconds` | Age of the last successful run of this device. Absent if it never succeeded. | same |
| `dumbmonit_abb_device_typical_interval_seconds` | Median gap between two successes, off-days excluded. Absent while learning. | same |

#### How "overdue" is judged

In plain words, for each device:

1. **Which days is it on?** A weekday on which the device attempted at least
   one backup in the last thirty days — successful or not; a failure proves
   the machine was on as much as a success — is an *active day*. Once there
   are at least two weeks of history, a weekday with no attempt at all is an
   *off-day*. A laptop used Monday to Friday gets Saturday and Sunday as
   off-days; a server has none.
2. **How often does it back up?** The gaps between consecutive successes are
   collected in *active time*: the full off-days a gap contains are not
   counted (Friday evening to Monday evening is one day of active time, not
   three). Their median is the device's *typical interval*; their 90th
   percentile is what "a slow week" looks like.
3. **How long is it allowed?** The allowance is
   `max(1.5 × p90 gap, 2 × typical interval, 36 h)`. A nightly desktop gets
   48 h; a machine backed up every three days gets about six; nobody gets less
   than a day and a half. While fewer than two usable gaps exist (a device
   added this week), the allowance is 72 h — enough to cross a weekend without
   a false alarm.
4. **How much active time has passed?** The time since the last success,
   minus the full off-days it contains. A laptop last backed up Friday at
   20:00 has, on Monday at 08:00, twelve hours of active time behind it, not
   sixty.
5. **The verdict**, in this order: *running* (a backup is in progress);
   *failing* (the last two or more attempts failed — a partial success is a
   failure, a cancelled run is neither); *never* (no success on record);
   *overdue* (active time exceeds the allowance); *idle* (today is one of its
   off-days: off, as usual); *learning* (rhythm not known yet); *ok*.

Only *overdue* raises `dumbmonit_abb_device_overdue`, and only *failing* feeds
the failure rule. An idle laptop on a Sunday raises nothing; the same laptop
still silent on Tuesday night does.

Days and hours are expressed in the server's local time (`TZ` of the
container), which is where the person reading the page lives. The monitor page
shows, per device: the state in a word, the last success and last result, the
rhythm in words ("weekdays, around 20:00", "every ~3 days, on Mon, Wed, Fri,
around 03:00", "still learning (2 runs in 30 days)") and a thirty-day strip —
teal for a day with a success, red for a failure, amber for a cancelled run,
grey for no run.

Built-in rules on devices:

| Rule | Severity | Fires when |
|---|---|---|
| Active Backup device overdue | advisory | The device is late by its own rhythm (`dumbmonit_abb_device_overdue`), for 30 minutes. Nothing to set. |
| Active Backup device failing | warning | Two or more failed attempts in a row, for 10 minutes. |
| Active Backup device backup too old | advisory | The last successful backup of the device is older than a limit you choose (3 days by default), for 30 minutes. |

"Overdue" needs no setting: it learns each device's habits. If you would
rather say "alert me when a device has not been backed up for N days", edit
**Active Backup device backup too old** under Alerts → Rules and type the
number of days (or hours). Both rules can stay on: the first catches a device
that drifts from its routine, the second is your fixed limit.

!!! warning "Permissions"
    ABB only answers an account in the `administrators` group with the package
    allowed in its application permissions, or an account to which the package
    has been delegated (DSM 7: Active Backup for Business → Settings →
    Privileges). An account denied the application cannot read ABB tasks: the
    call is refused (code 105) and counted in `scrape_errors`. Either allow or
    delegate the package to the monitoring account, or untick "Watch Active
    Backup for Business" (`abb = false`) to stop asking.

!!! note "An undocumented API"
    Synology does not document the ABB web API. DumbMonit follows the shape
    recorded by community projects (`SYNO.ActiveBackup.Task` `list`,
    `SYNO.ActiveBackup.Log` `list_result` and `SYNO.ActiveBackup.Overview`
    `list_device_transfer_size`, all version 1) and discovers their path
    through `SYNO.API.Info`. A DSM whose answers differ produces missing
    metrics, never a failed probe; an ABB too old to offer the per-device
    overview keeps its task metrics and simply has no device rhythm.

    Version 1 is deliberate. DSM 7.4 advertises these APIs as versions 1 to 2,
    but only version 1 carries the read methods: asked at version 2 they all
    answer "the requested method does not exist", which looks like a firmware
    difference and is not one. The same answer also comes back when the CSRF
    token is missing, so DumbMonit asks DSM for one at login and sends it on
    every call.

## Synology Drive

DSM does not document the Synology Drive web API. DumbMonit reads three calls
whose name and shape come from the community library `N4S4/synology-api`,
which calls them from the same screens as the Synology Drive admin console,
and follows the same rule as Active Backup for Business: an API a NAS does
not advertise is a package that is not installed, never a failure.

| Metric | Value | Labels |
|---|---|---|
| `dumbmonit_synology_drive_up` | `1` while the service answers `get_status`. Absent if the package is not installed. | |
| `dumbmonit_synology_drive_team_folders` | Number of team folders. | |
| `dumbmonit_synology_drive_team_folder_info` | Value `1` per team folder (at most 32). | `name` |
| `dumbmonit_synology_drive_connections` | Number of active connections (desktop and mobile clients currently synced). | |

!!! note "Why connections are only a count"
    The admin console's "Client list" page shows each connection's device
    name, user, application type, online status, IP address and location,
    but that is a description of the page, not of the API's JSON fields:
    neither Synology nor any community project documents what
    `SYNO.SynologyDrive.Connection` actually names its fields. Rather than
    guess a device's name or last sync date from an unconfirmed key,
    DumbMonit publishes only the connection count. Individual devices will
    plug into the same [client devices](../alerting/rules.md) table used by
    Immich, Proxmox Backup Server and Veeam once that shape is confirmed from
    a real NAS's response.

The `drive` option (on by default) turns the whole family off.

## Synology Photos

Synology Photos ships a well-documented browsing API, but neither Synology
nor the community libraries expose an admin-wide list of mobile backup
devices or their last backup — the mobile app shows its own backup status
locally, and nothing centralises it on the NAS side through an API. DumbMonit
therefore only reports that the package is installed: `dumbmonit_synology_photos_installed`
(value `1`), read from the API catalogue without any extra request to the
NAS — the same catalogue `SYNO.API.Info` already answers for every other
package. The `photos` option (on by default) turns it off.

## Virtual machines and containers

When Virtual Machine Manager or Container Manager runs on the NAS, DumbMonit
lists their guests: `dumbmonit_synology_vm_running` and
`dumbmonit_synology_container_running` (`1` running, `0` not) for each virtual
machine and container, and `dumbmonit_synology_vm_mac_info` for the network
cards of each virtual machine (up to four). The [topology map](../using/topology.md)
draws them under the NAS, and [child monitors](../using/auto-children.md) can
give each one a monitor: a virtual machine is found on the network through its
MAC address by a [scheduled network scan](../using/discovery.md); a container,
which shares the NAS address, is only linked to a monitor that already watches
it. A NAS without these packages is not asked anything, and an account that
may not read them keeps the rest of the monitoring.

## What to prepare on the NAS

The steps below are the ones the notice next to the form shows. The principle: an account reserved for monitoring, stripped of everything DSM's API does not need — never the account you log in with.

1. In DSM, open Control Panel → User & Group → User → Create and name the account as follows, with a long password used nowhere else.

    ```
    dumbmonit
    ```

2. Join groups: tick administrators.
3. Assign shared folder permissions: tick No access on every shared folder.
4. Assign application permissions: Deny every application except DSM, and Active Backup for Business if you want its tasks read.
5. Keep two-step verification off for this account (Control Panel → Security → Account).
6. In DumbMonit, enter the NAS address (HTTPS, port 5001 by default) and this account's user name and password.

### Required permissions

- **Group: administrators** — DSM's storage API answers no other account
- **Application: DSM** — The only application the account needs
- **Application: Active Backup for Business** — Optional: to read its tasks

!!! warning
    The administrators group is required by DSM's storage API, not by DumbMonit: that is why the account gets no shared folder and no other application.

Vendor documentation: [Create a user in DSM](https://kb.synology.com/en-global/DSM/help/DSM/AdminCenter/file_user_create).

### Why these permissions

DSM's API does not need the same rights for every call. System status (model,
version, temperature, uptime) answers to any account. CPU, memory, volumes and,
above all, disk SMART status require the `administrators` group. On DSM 7, the
"System monitoring" delegation (Control Panel → User & Group → Delegation) is
enough for utilisation but not for the storage inventory. An account without
particular rights therefore gives a NAS that is "alive", but nothing about its
disks. The shared folder and application settings take the rest of the group's
rights back.

Two-step verification must stay off: no automated monitor can type a one-time
code. If Control Panel → Security → Account enforces it, restrict the rule to
groups this user is not in, or exempt it.

Backup packages are read only while they are installed and running: DSM does
not advertise a stopped package's API at all, so Hyper Backup tasks then go
quiet instead of failing, and a NAS that only receives backups (Hyper Backup
Vault) has no tasks of its own to show. Active Backup for Business additionally
answers only an account allowed to use it (Active Backup for Business →
Settings → Privileges); otherwise untick DumbMonit's "Watch Active Backup for
Business" option to stop asking.

## Add the monitor

1. Create the DSM account above.
2. In DumbMonit, click **Add a monitor**, pick a site (or **No site**), choose
   **Synology DSM**, then **Use DSM credentials**.
3. Enter a **name**, the **address** (`nas.lan`, `192.168.1.30` or
   `nas.lan:5001`), and the account's **user name** and **password**.
4. Under *More options*, tick **Accept an unverifiable certificate** if the NAS
   has its default self-signed certificate.
5. Click **Add monitor**. Within a minute the page shows the NAS panel:
   overview, volumes and disks.

If the page shows a red message under the address, read it and see
[Common errors](#common-errors). Fix the form with the gear on the monitor
page: leaving the password empty keeps the stored one.

## Credentials

| Credential | Fields |
|---|---|
| DSM account | **User name**: the account created above. **Password**: its password. Two-step verification must be off for this account: no automated monitor can type a one-time code. |

Address: `192.168.1.30`, `nas.lan` or `nas.lan:5001`. Without a port, 5001 is
used over HTTPS and 5000 over HTTP.

## Options

| Key | Label | Default | Help |
|---|---|---|---|
| `scheme` | Protocol | `https` | HTTPS fits a NAS fresh out of the box. HTTP only if DSM listens in clear text only. Choices: `https`, `http`. |
| `port` | DSM port | *(empty)* | Used if the address does not give a port. Empty: 5001 over HTTPS, 5000 over HTTP. |
| `insecure_tls` | Accept an unverifiable certificate | `false` | A NAS ships with a self-signed certificate by default: enable this if the connection is refused for that reason. |
| `request_timeout_seconds` | Timeout per request (seconds) | `15` | Time allowed for each API call, from 1 to 120. The storage inventory can wake up sleeping disks. |
| `abb` | Watch Active Backup for Business | `true` | Reads the Active Backup for Business tasks. Needs the package installed and an account allowed to use it; a NAS without the package is simply skipped. |
| `drive` | Watch Synology Drive | `true` | Reads whether the Synology Drive service responds, its team folders and its active connection count. A NAS without the package is simply skipped. |
| `photos` | Watch Synology Photos | `true` | Shows whether the Synology Photos package is installed, with no extra request to the NAS. Synology does not expose a list of mobile backup devices through any API. |

## Known limits

- The account has to be in the administrators group: DSM's storage API answers no other account. Take its shared folders and applications away, as described above.
- Two-step verification has to stay off for this account.
- Certificates, packages and current connections come from DSM APIs that Synology does not document. They are read as optional and have not been checked on a real NAS yet.
- The container list of Container Manager comes from an API that Synology does not document either; it is read as optional and has not been checked on a real NAS yet.
- A Hyper Backup task that runs monthly trips the eight-day rule: raise the threshold for that task, or silence it.

## Common errors

| Symptom | Likely cause |
|---|---|
| Authentication error | Wrong password, or two-step verification required for this account. DSM answers HTTP 200 even on failure; the error code in the JSON body is what counts, and DumbMonit reads it. |
| Certificate error | Self-signed certificate: enable `insecure_tls`. This is a configuration error, never "unreachable": a NAS that answers is not shown as off. |
| No disk or volume metrics | The account is not in the `administrators` group (see the note above). |
| No `dumbmonit_abb_*` metrics, `scrape_errors` at 1 | The account cannot use Active Backup for Business: delegate the package to it, or disable the `abb` option. Without the package installed there is no error and no metric. |
| Task metrics but no device rows on the page | The NAS does not advertise `SYNO.ActiveBackup.Overview` (older ABB), or the device is probed through a relay agent, which keeps the history in memory on its side: the metrics exist, the calendar does not. |
| A laptop shows "Overdue" the day after it was added | Fewer than three successes: the model is still learning and allows 72 hours between backups; it settles once two weeks of habits are known. |
| No `certificate_*`, `package_*` or `connections*` metrics | The account is not an administrator, or this DSM answers those APIs differently (see the note under the rules). Nothing else is affected. |
| `pool_scrub_age_seconds` is absent | No data scrubbing has ever finished on that pool: schedule one in Storage Manager → Storage Pool → Data Scrubbing. |
| A task progress series appears and disappears | Normal: it exists only while DSM runs a check, a rebuild or a resync. |
| Disks spin up on every probe | The storage inventory wakes sleeping disks. Lengthen the check interval. |
