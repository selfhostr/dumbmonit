# Linux, macOS, FreeBSD and Windows agent

A small binary installed on the machine to monitor. It measures CPU, memory,
disks, network, services and containers — and, where the machine exposes them,
temperatures, disk health, ZFS pools and KVM virtual machines — then
**pushes** its readings to the DumbMonit server over HTTPS, on an encrypted channel of its own (see [Agent channel security](../install/agent-security.md)).

## Network ports to open

From the agent to the DumbMonit server:

| Port | Protocol | Purpose |
|---|---|---|
| 8443 | TCP | Readings and commands: the encrypted agent channel (TLS 1.3 and a client certificate) |
| 8080 | TCP | Install script and agent download, at install and update time (HTTPS; 443 behind a reverse proxy) |

A remote site can do without 8080: the agent port also serves the install
script and the binaries, and the command shown for a relay uses 8443 only (see
[Monitor a remote site](../install/remote-site.md)).

The other way round, a machine that can only reach the web address (Cloudflare
Tunnel, a reverse proxy that terminates TLS, a network where only web traffic
goes out) can do without 8443: the agent then carries its encrypted channel
inside a WebSocket on 8080 (or 443). See
[Agents behind a proxy](../install/agents-behind-proxy.md).

The direction is deliberate: the agent calls the server, never the other way
round. It crosses NAT and home firewalls, and requires opening **no port** on
the monitored machine.

## What it watches

All metrics are prefixed `dumbmonit_`. Identity labels (`target`, `host`,
`tag_*`) are set by the server on reception, never by the agent: a machine
cannot write into another machine's series, even by forging its labels.

| Family | Metrics | Labels |
|---|---|---|
| CPU | `cpu_usage_percent`, `cpu_count`, `load_average_1/5/15`; `cpu_core_usage_percent` only with `cpu_per_core: true` | `core` |
| Memory | `memory_total/used/available_bytes`, `memory_used_percent`, `swap_total/used_bytes`, `swap_used_percent` | |
| Filesystems | `filesystem_total/used/free_bytes`, `filesystem_used_percent` | `mountpoint`, `device`, `fstype` |
| Network (counters) | `if_octets_in/out`, `if_packets_in/out`, `if_errors_in/out` | `ifname` |
| Disks (counters) | `disk_read_bytes`, `disk_written_bytes`, one series per block device | `device` |
| Host | `uptime_seconds`, `process_count` | |
| Services | `service_up` (1 = running) | `service` |
| Containers | `container_up`, `container_stop_expected` (stopped containers only: 1 when Docker would not restart it — one-shot run finished, never started, stopped by hand without a restart policy), `container_count`, `container_running_count`, `container_series_skipped` (containers beyond `docker_max_containers`), `container_cpu_percent` (percent of one core, from the second cycle), `container_memory_bytes` (cache excluded), `container_memory_limit_bytes` and `container_memory_percent` (only with a limit), `container_net_rx_bytes` / `container_net_tx_bytes` and `container_block_read_bytes` / `container_block_write_bytes` (cumulative counters), `container_pids`, and the host-wide `container_df_images_bytes`, `container_df_containers_bytes`, `container_df_volumes_bytes`, `container_df_build_cache_bytes`, `container_df_reclaimable_bytes` (read every ten minutes) | `container`, `image` |
| Sensors | `agent_sensor_temperature_celsius`, `agent_sensor_temperature_critical_celsius` (the threshold the hardware itself declares), `agent_sensor_fan_rpm` | `sensor`, `fan` |
| Graphics cards | `gpu_utilization_percent`, `gpu_memory_used_bytes`, `gpu_memory_total_bytes`, `gpu_memory_used_percent`, `gpu_temperature_celsius`, `gpu_power_watts`, `gpu_frequency_mhz` — only what the card and its driver expose; see [Graphics cards](#graphics-cards) | `gpu` (`nvidia0`, `amd1`, `intel0`), `name`, `vendor` |
| Disk health (SMART) | `agent_disk_smart_ok` (1 = the disk passes its own self-assessment), `agent_disk_temperature_celsius`, `agent_disk_power_on_hours`, `agent_disk_wearout_percent`, `agent_disk_reallocated_sectors`, `agent_disk_pending_sectors`, `agent_disk_media_errors` | `device`, `model` |
| KVM / libvirt | `agent_libvirt_domains`, `agent_libvirt_domains_running`, `agent_libvirt_pools`; per domain `agent_libvirt_domain_state_info`, `agent_libvirt_domain_running`, `agent_libvirt_domain_crashed`, `agent_libvirt_domain_vcpus`, `agent_libvirt_domain_memory_max_bytes`, `agent_libvirt_domain_memory_used_bytes`, `agent_libvirt_domain_ip_info` (running domains); per storage pool `agent_libvirt_pool_state_info`, `agent_libvirt_pool_active`, `agent_libvirt_pool_capacity_bytes`, `agent_libvirt_pool_allocation_bytes`, `agent_libvirt_pool_used_percent` — see [KVM virtual machines through libvirt](#kvm-virtual-machines-through-libvirt) | `domain`, `pool`, `state`, `ip` |
| ZFS | `agent_zfs_pool_health` (0 online, 1 degraded, 2 worse), `agent_zfs_pool_size/used/free_bytes`, `agent_zfs_pool_used_percent`, `agent_zfs_pool_fragmentation_percent`, `agent_zfs_pool_device_errors`, `agent_zfs_pool_data_errors`, `agent_zfs_pool_scrub_running`, `agent_zfs_pool_scrub_errors`, `agent_zfs_pool_scrub_age_seconds` | `pool` |
| WireGuard | `agent_wireguard_interface_peers`; per peer `agent_wireguard_peer_handshake_age_seconds`, `agent_wireguard_peer_has_handshake`, `agent_wireguard_peer_keepalive_seconds`, `agent_wireguard_peer_rx_bytes`, `agent_wireguard_peer_tx_bytes` (counters) — see [WireGuard tunnels](#wireguard-tunnels) | `interface`, `peer`, `allowed_ips`, `name` |
| IPsec (strongSwan) | `agent_ipsec_tunnel_up`; when up, `agent_ipsec_tunnel_bytes_in/out` (counters) and `agent_ipsec_tunnel_rekey_seconds` — see [IPsec tunnels](#ipsec-tunnels) | `connection`, `tunnel` |
| Internet speed test | `agent_speedtest_ok`, `agent_speedtest_age_seconds`, `agent_speedtest_download_bytes_per_second`, `agent_speedtest_upload_bytes_per_second`, `agent_speedtest_latency_ms`, `agent_speedtest_jitter_ms`; the configured thresholds echoed as `agent_speedtest_download_min_bytes_per_second`, `agent_speedtest_upload_min_bytes_per_second`, `agent_speedtest_max_latency_ms` — see [Internet speed test](#internet-speed-test) | |
| restic / Borg | `agent_backup_repo_reachable`, `agent_backup_repo_last_snapshot_age_seconds`, `agent_backup_repo_last_snapshot_bytes` (restic) — see [restic and Borg backups](#restic-and-borg-backups) | `tool`, `repo` |
| Windows performance counters | `agent_perf_counter`, one series per counter listed in `perf_counters` | `counter` |
| MDaemon (Windows) | `mdaemon_queue_messages`, `mdaemon_queue_frozen`, `mdaemon_sessions_active`, `mdaemon_sessions_total`, `mdaemon_messages_total`, `mdaemon_filtered_messages_total`, `mdaemon_server_active`, `mdaemon_running`, `mdaemon_uptime_seconds` — see [MDaemon](mdaemon.md#mail-queues-through-the-agent) | `queue`, `protocol`, `filter`, `verdict`, `server` |
| Hyper-V (Windows) | `hyperv_vms_health_ok`, `hyperv_vms_health_critical`, `hyperv_host_cpu_percent`, `hyperv_host_cpu_guest_percent`, `hyperv_partitions`; per VM `hyperv_vm_physical_memory_megabytes`, `hyperv_vm_guest_visible_memory_megabytes`, `hyperv_vm_memory_pressure_percent`; per virtual disk `hyperv_vhd_read_bytes_per_second`, `hyperv_vhd_write_bytes_per_second`, `hyperv_vhd_latency_seconds`, `hyperv_vhd_queue_length`, `hyperv_vhd_errors_total` — see [Hyper-V hosts](#hyper-v-hosts) | `vm`, `disk` |
| Agent | `agent_collect_seconds`, `agent_buffered_samples`, `agent_dropped_samples`, `agent_buffer_disk_bytes`; relays: `agent_relay_buffered_results`, `agent_relay_dropped_results` | |

A series that cannot be measured is **absent**, never zero: no `smartctl`, no
`agent_disk_*`; no readable probe, no `agent_sensor_*`; no ZFS, no
`agent_zfs_*`; no `virsh`, no `agent_libvirt_*`. A temperature outside 1–150 °C is dropped rather than published,
and a fan reading 0 rpm is dropped too — a motherboard has more fan headers
than fans, and an empty one reads zero like a dead fan does.

### What is collected where

| | Linux | macOS | FreeBSD | Windows |
|---|---|---|---|---|
| CPU, memory, swap, filesystems, network, uptime, processes | yes | yes | yes | yes |
| Load average | yes | yes | yes | no (Windows has no such notion) |
| Services | systemd (`systemctl`) | launchd (`launchctl`) | rc.d (`service`) | Windows services |
| Docker containers | yes | yes, if `docker_socket` points at Docker Desktop's socket | no (no Docker daemon) | no |
| Temperatures | `/sys/class/hwmon` | SMC sensors | `dev.cpu.N.temperature` (CPU only) | no |
| Fans | `/sys/class/hwmon` | no | no | no |
| Graphics cards | `nvidia-smi`, `amdgpu` and `i915`/`xe` in `/sys/class/drm` | no | no | `nvidia-smi` |
| Disk health (SMART) | `smartctl` | `smartctl` (Homebrew) | `smartctl` (`sysutils/smartmontools`) | `smartctl` |
| ZFS pools | `zpool` (OpenZFS) | no | `zpool` | no |
| KVM virtual machines (libvirt) | `virsh` | no | no | no |
| OS health (updates, reboot, failed units, SELinux) | yes | no | no | no |
| Plakar backups | yes | yes | yes | yes |
| WireGuard tunnels | `wg show` | when `wg` is installed (not tested) | when `wg` is installed (not tested) | no |
| IPsec tunnels | `swanctl` | when `swanctl` is installed (not tested) | when `swanctl` is installed (not tested) | no |
| Internet speed test | yes, opt-in | yes, opt-in | yes, opt-in | yes, opt-in |
| restic and Borg backups | yes | yes | yes | restic only (not tested; Borg has no Windows build) |
| Performance counters, MDaemon queues, Hyper-V | no | no | no | yes |
| Machine identity | `/etc/machine-id` | `IOPlatformUUID` | `kern.hostuuid`, `/etc/hostid` | host name |
| Relay mode | yes | yes | yes | yes |

Windows has no temperature row on purpose: reading sensors there means going
through WMI, with administrative rights, for values most machines do not
expose at all. Publishing nothing is the honest answer.

`smartctl` (smartmontools), `zpool` and `virsh` are looked for at every
reading period and used when present; none is installed by the agent, and none
is required. All need root (`virsh` also works for a member of the `libvirt`
group) — the service the installer registers runs as root, a
hand-started agent under your own account will find nothing.

Counters are sent raw, so that a restart of the agent never produces a fake
rate; apply `rate()` in queries.

Built-in rules that apply: Monitor unreachable, High CPU, Unusual CPU. "Monitor
unreachable" works on agents too: the server checks the age of the last batch
received and declares the machine silent after three missed periods (at least
90 seconds).

Several more fire only on machines that produce the matching series, so they need
no setting up and cannot go off on a machine without the hardware:

| Rule | Fires when |
|---|---|
| **Disk SMART failing** (critical) | a disk's own self-assessment reports it as failing |
| **ZFS pool degraded** (critical) | a pool is no longer `ONLINE` for five minutes |
| **ZFS scrub found errors** (critical) | the last scrub found errors, or the pool reports permanently corrupted files |
| **KVM domain crashed** (critical) | libvirt reports a domain as `crashed` |
| **libvirt pool almost full** (warning) | a storage pool's allocation reaches 90% of its capacity for fifteen minutes |
| **Temperature above critical** (critical) | a sensor exceeds the critical threshold **its own hardware declares** — no value is hard-coded, 85 °C being an emergency on a disk and a normal afternoon on a laptop CPU |
| **GPU temperature high** (warning) | a graphics card stays above 90 °C for ten minutes (clears below 85 °C) |
| **GPU memory full** (warning) | a graphics card uses more than 95 % of its memory for fifteen minutes |

Several more watch what you declare or run yourself, and stay silent otherwise:
**WireGuard peer silent** (a peer with a persistent keepalive and no handshake
for 15 minutes), **IPsec tunnel down** (a configured tunnel with no installed
session for ten minutes), **restic/Borg backup too old** (no snapshot for 48
hours), **restic/Borg repository unreachable**, and **Internet download rate
low** / **Internet upload rate low** / **Internet latency high** (only once a
threshold option is set) — see [WireGuard tunnels](#wireguard-tunnels),
[IPsec tunnels](#ipsec-tunnels), [restic and Borg backups](#restic-and-borg-backups)
and [Internet speed test](#internet-speed-test).

On a Windows server that runs MDaemon or SecurityGateway, **Mail server
Windows service stopped** watches their services, and for MDaemon five more
watch its queues: **MDaemon mail queue growing**, **Mail queue stuck**,
**MDaemon queue frozen**, **MDaemon Bad queue not empty** and **MDaemon Retry
queue high** (see [Rules](../alerting/rules.md#mdaemon-and-securitygateway)).
On a Hyper-V host, three watch the virtual machines: **Hyper-V VM health
critical**, **Hyper-V host CPU high** and **Hyper-V virtual disk errors** (see
[Hyper-V hosts](#hyper-v-hosts)).


## Graphics cards

The agent reports every graphics card it can read, with no setting: it is part
of the hardware readings (`sensors: true`, the default) and stays silent on a
machine without a card or without the tools.

- **Nvidia**: `nvidia-smi` (installed with the driver) is run once per cycle
  with `--query-gpu`: usage, memory used and total, temperature, power draw and
  SM clock. Where `nvidia-smi` is missing, the agent looks for it again every
  ten minutes, so installing the driver later is picked up without a restart.
- **AMD**: the `amdgpu` driver exposes usage (`gpu_busy_percent`), video memory
  (`mem_info_vram_used`, `mem_info_vram_total`) and, through its `hwmon`
  directory, the edge temperature, average power and shader clock.
- **Intel**: `i915` and `xe` expose the actual frequency; usage is reported
  only when the driver publishes `gpu_busy_percent`, which integrated graphics
  rarely do (`intel_gpu_top` reads performance counters the agent does not).

Each card gets a stable `gpu` label (`nvidia0` from `nvidia-smi`'s index,
`amd1` or `intel0` from the DRM card number) and its model in `name`. A value
the card does not expose produces no series at all, never a zero. The host page
shows a **Graphics cards** panel once the first series arrives, and two
built-in rules watch them: **GPU temperature high** and **GPU memory full**
(see above).

Inside a container, the agent needs the card: `--gpus all` (Nvidia Container
Toolkit) for `nvidia-smi`, or `/sys/class/drm` visible for AMD and Intel (the
default with the host's `/sys`).

## Install

There is no account to create on the machine: the enrollment token is the only
secret. The whole flow is on one page of DumbMonit, and it checks each step for you.

### Step by step

1. In DumbMonit, click **Add a monitor**, pick a site (or **No site**), then
   **Server with the agent**.
2. Under *How does the machine reach this server?*, keep **Directly**, or choose
   **Through** a relay for a remote site behind a firewall (see
   [Monitor a remote site](../install/remote-site.md#5-install-agents-behind-the-relay)).
3. Optional: choose the modules to turn on.
4. Choose the machine's system: **Linux / macOS**, **Windows** or **Docker**.
5. Click **Create the install command**. You should see a **Shown once** label,
   the command to copy, and the token (its secret starts with `dmon_`; the token
   is listed as `tok_…` afterwards). Copy the command now.
6. The page checks the agent channel. You should see *Encrypted agent channel
   reachable at … (TLS 1.3)*. A red message here means machines will fail too:
   fix it first (see [Common errors](#common-errors)).
7. Run the command on the machine, with elevated rights:
    - **Linux / macOS**: paste it in a terminal; it uses `sudo`.
    - **Windows**: paste it in a PowerShell opened as administrator.
    - **Docker**: paste the `docker run` command, or the two lines for your
      `docker-compose.yml`, then `docker compose up -d`.
8. Back in DumbMonit, *Waiting for the agent's first report…* turns into
   *`host` is connected (`os`)* within seconds.
9. Give the machine a **Name**, optionally a **Folder** and a **Site**, then
   click **Save**. **Open the machine** shows its page, with its first readings
   a few seconds later.

If the page stays on *Waiting…* for an hour it stops and offers **Wait again**.
Check the machine with the commands in [Outages and diagnostics](#outages-and-diagnostics).

Optional, for Docker: if the agent runs under a dedicated user, add that user
to the `docker` group and restart the agent.

```
usermod -aG docker dumbmonit
```

For a fleet (a playbook, a machine image), tick **Several machines with this
command**; a whole Windows domain goes through the Active Directory kit, offered
on the same page. Revoke a lost token in **Settings → Monitoring → Agents**. See
[Active Directory](agent-active-directory.md).

To change anything later, open the monitor and use the **gear**: the agent
settings (relay mode, log collection, the services to watch, re-enrolment) are
there.

!!! warning
    The agent contacts the server, never the other way round: no port needs to be opened on the monitored machine.

### Good to know

The token is the agent's key to push its measurements to DumbMonit. It is not an
account on the machine. A token created from the monitor form is single use: it
enrols this one machine and nothing else. For a fleet, tick *Several machines
with this command* in the same flow. On that first batch the server gives the agent a secret of
its own and stores it in `/etc/dumbmonit/agent-secret`, readable by nobody else:
from then on, that machine is the only one that can report under this monitor.

Docker: to see the containers and let DumbMonit restart or update them, the
agent must reach the Docker socket. The service the installer registers already
can. Restart and auto-update policies are then set per container on the monitor
page.

Plakar backups are detected automatically: a Plakar monitor appears under the
machine when the plakar binary or a kloset (`~/.config/plakar/stores.yml` of
every user, `~/.plakar`, `/var/lib/plakar`) is found, and nothing is shown
otherwise. Set `plakar_klosets` in `agent.yaml` to watch a fixed list, or
`plakar: false` to opt out.

The services the agent finds (Docker, Plakar, restic/Borg, ZFS, libvirt,
WireGuard, IPsec, speed test) each become their own monitor under the machine,
with their own status and alerts. The machine's "Services found by the agent"
panel lists what was found and what was not: untick a module to drop its
monitor, tick one to watch it before it shows up. See
[Services found by the agent](#services-found-by-the-agent).

Two things are worth reading before you roll this out to more than one machine:
[Binding](#binding-one-machine-one-agent), which is what makes a monitor really
belong to one agent installation, and [Single use or fleet](#single-use-or-fleet),
which is the choice you make when you create a token.

!!! note "The command DumbMonit shows"
    The commands below are the short form, for a server whose certificate your
    machines trust (a reverse proxy with a public certificate). When the server
    uses its own self-signed certificate, the command shown in the interface adds
    the pin of that certificate (`--pinned-key=sha256//…`, `-PinnedKey` on
    Windows) and the SHA-256 of each binary: the download is checked without
    any authority. Always copy the command from DumbMonit.

=== "Linux (systemd or OpenRC)"

    ```sh
    curl -sSL https://server:8080/install.sh | sh -s -- --token=dmon_xxx --url=https://server:8080
    ```

    The script is POSIX `sh` (BusyBox and dash work), downloads the binary for
    the machine's architecture (x86_64 or aarch64) from the server, writes
    `/etc/dumbmonit/agent.yaml` (mode 0600) and registers `dumbmonit-agent` with
    systemd, or with OpenRC on Alpine. The systemd unit is hardened
    (`ProtectSystem=strict`, `NoNewPrivileges`, `MemoryMax=256M`,
    `CPUQuota=20%`).

=== "macOS (launchd)"

    The same command as on Linux, run with `sudo`:

    ```sh
    curl -sSL https://server:8080/install.sh | sudo sh -s -- --token=dmon_xxx --url=https://server:8080
    ```

    The macOS binaries are **not** in the DumbMonit image: building them
    requires Apple's SDK, which its licence forbids redistributing. They are
    attached to each [GitHub release](https://github.com/selfhostr/dumbmonit/releases/latest)
    instead — `dumbmonit-agent-macos-aarch64` (Apple silicon) and
    `dumbmonit-agent-macos-x86_64` (Intel), each with its `.sha256` — and the
    server redirects `/download/dumbmonit-agent-macos-…` there, so the script
    picks the one for the Mac's architecture (`uname -m`). The server does not
    ship those binaries, so the install command carries no checksum for them:
    add `--sha256=macos-aarch64:<hex>` (or `macos-x86_64`) with the value of the
    release's `.sha256`, or the installer refuses the download. The Mac also
    needs to reach github.com.

    Without that access, or to install a binary you already have, download it
    and pass it with `--bin` (compare it with the release's `.sha256` first:
    `--bin` installs what you give it):

    ```sh
    curl -sSLO https://github.com/selfhostr/dumbmonit/releases/latest/download/dumbmonit-agent-macos-aarch64
    curl -sSL https://server:8080/install.sh | sudo sh -s -- \
        --token=dmon_xxx --url=https://server:8080 --bin=./dumbmonit-agent-macos-aarch64
    ```

    The script installs the binary in `/usr/local/bin` (and removes the
    quarantine attribute a browser download carries, which would make
    Gatekeeper refuse to start it), writes
    `/usr/local/etc/dumbmonit/agent.yaml` (mode 0600) and registers the system
    daemon `com.dumbmonit.agent` in `/Library/LaunchDaemons`, started with
    `launchctl bootstrap system`. It runs at boot, with no one logged in.

    !!! note "Prefer to build it yourself?"
        On the Mac itself, with Rust installed:
        `cargo build --release -p dumbmonit-agent`, then
        `--bin=target/release/dumbmonit-agent`. That is the same binary the
        release job produces.

=== "FreeBSD (rc.d)"

    ```sh
    fetch -qo - https://server:8080/install.sh | sh -s -- --token=dmon_xxx --url=https://server:8080
    ```

    x86_64 only. The script downloads `dumbmonit-agent-freebsd-x86_64` from the
    server, writes `/usr/local/etc/dumbmonit/agent.yaml` (mode 0600) and
    installs `/usr/local/etc/rc.d/dumbmonit_agent`, enabled with
    `service dumbmonit_agent enable`. `daemon(8)` supervises the agent,
    restarts it if it stops and writes `/var/log/dumbmonit-agent.log`.

    Works the same on TrueNAS CORE and other FreeBSD-based appliances, where
    the ZFS series are the point of the exercise.

=== "Windows (service)"

    ```powershell
    & ([scriptblock]::Create((irm https://server:8080/install.ps1))) -Token dmon_xxx -Url https://server:8080
    ```

    The script downloads `dumbmonit-agent-windows-x86_64.exe` from the server,
    checks it against its SHA-256, installs it as
    `C:\Program Files\DumbMonit\dumbmonit-agent.exe`, writes
    `C:\ProgramData\DumbMonit\agent.yaml` (readable by SYSTEM and
    Administrators only) and registers the Windows service `DumbMonitAgent`
    ("DumbMonit system agent"): started automatically at boot, as LocalSystem,
    and restarted after a failure (10 s, 30 s, then 60 s). The agent talks to
    the service manager itself (`--service`), so stopping the service lets it
    send what it still holds before exiting.

    A service has no console: the agent writes its log to
    `C:\ProgramData\DumbMonit\agent.log`, set aside as `agent.log.old` past
    10 MB.

    There is no native ARM64 build: on Windows 11 for ARM, the script installs
    the x86_64 binary, which runs under x64 emulation.

    For a whole Windows domain, deploy the agent with one group policy instead of
    running the command on each server: see
    [Deploy the agent with Active Directory](agent-active-directory.md).

One token can enrol several machines: name it after a group or a machine.

### Native binaries

The agent is a single static executable per system, with nothing to install
next to it:

| System | File | Where to get it |
|---|---|---|
| Linux x86_64 | `dumbmonit-agent-linux-x86_64` | the server, `/download/…` |
| Linux aarch64 (64-bit ARM: Raspberry Pi OS 64-bit, ARM servers) | `dumbmonit-agent-linux-aarch64` | the server, `/download/…` |
| Windows x86_64 | `dumbmonit-agent-windows-x86_64.exe` | the server, `/download/…` |
| FreeBSD x86_64 | `dumbmonit-agent-freebsd-x86_64` | the server, `/download/…` |
| macOS Apple silicon | `dumbmonit-agent-macos-aarch64` | the GitHub release (the server redirects there) |
| macOS Intel | `dumbmonit-agent-macos-x86_64` | the GitHub release (the server redirects there) |

The Linux binaries are linked statically against musl: they run on any
distribution, glibc or not (Alpine, NAS firmwares), with no library to match.
Each file has its checksum next to it, `<file>.sha256`, in `sha256sum`
format. Every [GitHub release](https://github.com/selfhostr/dumbmonit/releases/latest)
carries all six binaries and their checksums, for machines that cannot reach
the server's `/download/` or for installing with `--bin`.

Since 0.9.0, every binary of a release is also signed keylessly with
[Sigstore](https://www.sigstore.dev/) (`<file>.sigstore.json`) and comes with
a SLSA provenance attestation. To check that a binary was built by this
repository's release workflow:

```sh
cosign verify-blob dumbmonit-agent-linux-x86_64 \
  --bundle dumbmonit-agent-linux-x86_64.sigstore.json \
  --certificate-oidc-issuer https://token.actions.githubusercontent.com \
  --certificate-identity-regexp '^https://github.com/selfhostr/dumbmonit/\.github/workflows/release\.yml@refs/tags/v'
# or, with the GitHub CLI:
gh attestation verify dumbmonit-agent-linux-x86_64 -R selfhostr/dumbmonit
```

To build the Linux, Windows and FreeBSD binaries yourself, from a clone of the
repository (Docker is the only requirement):

```sh
docker buildx build --target agent-dist --output type=local,dest=dist/agent .
```

### Managing the service

| | Linux (systemd) | Linux (OpenRC) | macOS (launchd) | FreeBSD (rc.d) | Windows (PowerShell) |
|---|---|---|---|---|---|
| Status | `systemctl status dumbmonit-agent` | `rc-service dumbmonit-agent status` | `sudo launchctl print system/com.dumbmonit.agent` | `service dumbmonit_agent status` | `Get-Service DumbMonitAgent` |
| Logs | `journalctl -u dumbmonit-agent -f` | `tail -f /var/log/dumbmonit-agent.log` | `tail -f /var/log/dumbmonit-agent.log` | `tail -f /var/log/dumbmonit-agent.log` | `Get-Content C:\ProgramData\DumbMonit\agent.log -Tail 20 -Wait` |
| Restart | `systemctl restart dumbmonit-agent` | `rc-service dumbmonit-agent restart` | `sudo launchctl kickstart -k system/com.dumbmonit.agent` | `service dumbmonit_agent restart` | `Restart-Service DumbMonitAgent` |
| Stop | `systemctl stop dumbmonit-agent` | `rc-service dumbmonit-agent stop` | `sudo launchctl bootout system/com.dumbmonit.agent` | `service dumbmonit_agent onestop` | `Stop-Service DumbMonitAgent` |
| Configuration | `/etc/dumbmonit/agent.yaml` | `/etc/dumbmonit/agent.yaml` | `/usr/local/etc/dumbmonit/agent.yaml` | `/usr/local/etc/dumbmonit/agent.yaml` | `C:\ProgramData\DumbMonit\agent.yaml` |
| Service file | `/etc/systemd/system/dumbmonit-agent.service` | `/etc/init.d/dumbmonit-agent` | `/Library/LaunchDaemons/com.dumbmonit.agent.plist` | `/usr/local/etc/rc.d/dumbmonit_agent` | service `DumbMonitAgent` (`services.msc`) |

`--uninstall` (`-Uninstall` on Windows) removes all of it, service included,
on every system.

!!! note "The download is verified — always"
    The install command shown by DumbMonit carries the expected SHA-256 of
    each agent binary the server ships (`--sha256=linux-x86_64:…,linux-aarch64:…,freebsd-x86_64:…`,
    `-Sha256 windows-x86_64:…` on Windows). Both installers check the file
    they downloaded against it before installing anything, and **refuse** to
    install when it does not match, when no checksum is given for the platform,
    or when no SHA-256 tool (`sha256sum`, `shasum`, `sha256`) is available.

    The checksums change with every server release: after upgrading DumbMonit,
    copy a fresh install command (add a monitor, **Server with the agent**) rather than re-running an old one, which would stop with
    "checksum mismatch". The same checksums are shown under the install
    command, and published at `/download/<file>.sha256`.

    For air-gapped or manual setups, `--insecure-skip-checksum`
    (`-InsecureSkipChecksum`) installs a downloaded binary unverified and says
    so loudly; `--bin=PATH` installs a local file as is, the file being yours
    to verify.

### Removing an agent {#removing-an-agent}

Deleting a machine's monitor does not uninstall its agent: the agent keeps
running and asks to enrol again. When you delete the monitor, DumbMonit offers
**Remove the agent automatically** if the agent can do it:

- it accepts commands (`commands: true`, the default; an agent configured with
  `commands: false` never receives the request);
- it reported in the last few minutes;
- it was installed by `install.sh` or `install.ps1`, outside a container.

The agent then starts a helper that, a few seconds later, does what
`--uninstall` (`-Uninstall`) does: it stops and removes the service and deletes
the binary and the configuration. Nothing is downloaded. The agent confirms
just before the clean-up and stops; DumbMonit then deletes the monitor. Only an
administrator signed in to the web interface can ask for it (API tokens
cannot), and the request is recorded in the audit log.

An agent running in Docker refuses: remove its container instead
(`docker rm -f dumbmonit-agent`, then `docker volume rm dumbmonit-agent`). If
the agent refuses, does not answer within two minutes or is offline, the page
shows the commands to run on the machine, and **Delete the monitor anyway**.
By hand, at any time, the install command with `--uninstall` (`-Uninstall` on
Windows) in place of its other flags does the same.

### Installer flags

| `install.sh` | `install.ps1` | Effect |
|---|---|---|
| `--token=TOKEN` | `-Token` | Enrollment token (required). |
| `--url=URL` | `-Url` | Server URL, for example `https://server:8080`. On Linux, `DUMBMONIT_URL` in the environment is used if the flag is absent. |
| `--interval=N` | `-Interval` | Sampling period in seconds (default 30). |
| `--services=a,b,c` | `-Services @('a','b')` | Services whose state is reported, named as the host system names them: systemd units on Linux, launchd labels (`com.apple.sshd`) on macOS, rc.d names on FreeBSD, Windows services. |
| `--tags=key=value,…` | `-Tags @{key='value'}` | Tags, copied as `tag_<key>` on every series. |
| `--pinned-key=sha256//…` | `-PinnedKey` | Public key of the server's self-signed certificate. The download of the script and of the binary is accepted from that key only, and the agent keeps it. Included in the command DumbMonit shows when the server uses its own certificate. |
| `--tls-url=URL` | `-TlsUrl` | Address of the encrypted agent channel (default: the host of `--url`, port 8443). |
| `--ca-pin=SHA256` | `-CaPin` | Fingerprint of the server's certificate authority: the agent then only talks to that server, never in clear. |
| `--transport=MODE` | `-Transport` | How the agent reaches its encrypted channel: `auto` (default: the agent port, then the server URL if that port is unreachable), `direct` or `websocket` (through the server URL, behind Cloudflare Tunnel or a reverse proxy). Written to `agent.yaml` as `transport`; the command shown through a proxy carries `websocket`. See [Agents behind a proxy](../install/agents-behind-proxy.md). |
| `--hostname=NAME` | `-HostName` | Name announced to the server (default: the machine's). |
| `--modules=a,b` | `-Modules a,b` | Optional modules to run — see [Choosing the modules](#choosing-the-modules). Without it, every module detects itself; `none` keeps system metrics only. The install command shown by DumbMonit adds it when you tick modules. |
| `--plakar-klosets=a,b` | | Plakar klosets to read (`@name` or a path); default: every kloset found. |
| `--bin=PATH` | `-BinPath` | Local binary to install instead of downloading it. |
| `--sha256=LIST` | `-Sha256` | Expected SHA-256 of the download, as `platform-arch:hex` pairs separated by commas (a bare hex value also works). Included in the command DumbMonit shows; required unless the next flag is given. |
| `--insecure-skip-checksum` | `-InsecureSkipChecksum` | Install a downloaded binary without verifying it, with a warning. Only for air-gapped or manual setups. |
| `--no-start` | | Install everything, but do not contact the server or start the service (machine image, testing). |
| `--open-gateway` | `-OpenGateway` | Relay: open the gateway port on the local firewall (firewalld, ufw, Windows firewall), to the local subnet only. Implied by `--relay`; the command shown for a relay token carries it. `--uninstall` removes the rule. |
| `--gateway-port=N` | `-GatewayPort N` | Port of the relay gateway opened on the firewall (default 8443). |
| `--no-firewall` | `-NoFirewall` | Leave the local firewall alone. |
| `--proxy=URL` | `-Proxy` | Outbound HTTP proxy to reach the server, `http://[user:password@]host:port` or `none` (`-Proxy` also takes `system`). Used for the downloads and written to `agent.yaml`. See [Outbound proxy](#outbound-proxy). |
| `--no-proxy=LIST` | `-NoProxy` | Hosts reached without the proxy, comma-separated. |
| `--version=X.Y.Z` | `-Version` | Install only if the agent binary is exactly this version. The server ships its own binary, so this refuses to install anything else (after a server upgrade, for instance) and leaves the agent already in place untouched. |
| `--dry-run` | `-DryRun` | Print what would be done (system, source of the binary, checksum check, files written, service) and stop: nothing is downloaded, written or started, and no administrator rights are needed. The token is never printed. Works with `--uninstall` too. |
| `--uninstall` | `-Uninstall` | Uninstall the agent and delete its configuration. |
| `--help` | | Show the help. |

### Upgrade

From this version on, agents update themselves (see
[Automatic updates](#automatic-updates)): after upgrading the server there is
nothing to run. The install command below is still the way to do the **first**
update of an agent that predates this feature, and to change its token or URL.
Take the command from the current server; the binary now lives in
`/usr/local/lib/dumbmonit-agent/` on Linux.

Both scripts are idempotent: running the install command again, with the same
token and URL, replaces the binary, rewrites the configuration and restarts the
service. That is the upgrade procedure. Take the command from the current
server (add a monitor, **Server with the agent**): its `--sha256` must match the binaries of the
server version you upgraded to.

## Automatic updates {#automatic-updates}

From this version on, the agent updates itself from your server: after you
upgrade DumbMonit, the agents follow without re-running any install command.
The first update of an agent that predates this feature is manual (see
[Agents installed before this version](#agents-before-automatic-updates)).

!!! note
    This is about the **DumbMonit agent binary**. It has nothing to do with the
    update policies of [Docker containers](#docker-containers), which update the
    containers monitored on a host.

### How it works {#how-automatic-updates-work}

- On every batch the agent reports the SHA-256 of its running binary, its
  platform (`linux-x86_64`, `linux-aarch64`, `freebsd-x86_64`,
  `windows-x86_64`), whether it is able to replace itself, and the outcome of
  its last update attempt.
- The server ships the agent binaries of its own build (`/agents` in the image,
  `DUMBMONIT_AGENT_DIR`). When the agent's SHA-256 differs from the server's
  binary for its platform, and updates are allowed for that agent, the server's
  reply to the batch carries an offer: version, build, file, SHA-256, size and
  Ed25519 signature. The offer is made on the encrypted agent channel (port
  8443) and on the old plain channel.
- The **build** decides, not only the version: a `:edge` server aligns its
  agents on its own build. An agent is never downgraded, unless an administrator
  asks for it: **Update now** on an agent newer than the server offers
  **Install the server's version**.
- The agent downloads the file with `GET /api/agent/update/download/<file>`
  through its own channel (encrypted, pinned, mutual TLS when it has a
  certificate), presenting the enrolment token, the binding secret and the
  machine key. A neighbour holding the fleet token cannot fetch it as another
  machine.
- Before anything is replaced, the agent checks that the size is at most
  128 MiB, that the SHA-256 equals the offer, that the Ed25519 signature
  verifies against a release public key compiled into the agent
  (see [Security](#automatic-updates-security)), and then runs the new binary
  once with `--version`: it must print the offered version.

**Linux and FreeBSD.** The old binary is copied next to the new one
(`dumbmonit-agent.previous`), an update ledger (`dumbmonit-agent.update.json`)
is written, then the new binary replaces the old one with an atomic, fsync'd
rename and the agent `exec()`s it in the same process: systemd, OpenRC and
rc.d see the same PID. Measurements still buffered are flushed, or kept on
disk, first.

**Windows.** A running `.exe` cannot be overwritten. The agent copies itself to
`dumbmonit-agent-update-helper.exe`, starts it detached with `--update-helper`
and stops. The helper waits for the `DumbMonitAgent` service to stop, swaps
`dumbmonit-agent.exe` and the staged `dumbmonit-agent.new.exe` (the old one is
kept as `.previous`), starts the service and watches the trial.

On Linux the install script puts the binary in
`/usr/local/lib/dumbmonit-agent/dumbmonit-agent`; a symlink stays at
`/usr/local/bin/dumbmonit-agent`. The systemd unit gets
`ReadWritePaths=/usr/local/lib/dumbmonit-agent`: with `ProtectSystem=strict`,
that folder is the only place the agent can write besides its cache.

### Settings {#automatic-updates-settings}

**Settings → Agents → Automatic agent updates** (admin session only; API tokens
cannot change these settings). The same settings are available through
`GET`/`PUT /api/agent/updates`, `PUT /api/agent/updates/{id}`,
`POST /api/agent/updates/{id}/now` and `POST /api/agent/updates/all`.

| Setting | Meaning |
|---|---|
| Agents update themselves | On by default, for new and existing installations. Each agent can override it: follow the global setting, on, or off. |
| Window | **Any time** (default), **only during a maintenance window** (an active silence on the device) or **manual only** (Update now). |
| Progressive rollout | Agents marked **canary** get the update first. The others wait until every eligible canary has run the new build for N minutes (default 60, maximum 10080) without failure; a failed canary holds the rollout. With no canary, everyone updates at once. |
| Update now / Update all now | Per agent, or for all of them: ignores the window and the rollout, and retries a failed build once. |
| Accept unsigned builds (development) | Off by default, with a warning in the UI. Turns itself off 24 hours after being turned on: turn it on again if older agents still need it. See [Security](#automatic-updates-security). |

The agent list shows the version and an update status for each agent: up to
date, pending, updating, failed (with the reason), refused, disabled, manual,
waiting for window, waiting for canaries, newer than server, legacy, container,
read-only, disabled locally, unsupported, no binary, reinstall needed, unknown
signing key (see [Agents that cannot update themselves](#automatic-updates-old-agents)).

### Rollout waves {#automatic-updates-waves}

By default, agents marked **canary** update first and everyone else follows (see the table above): nothing to configure for a homelab. For a larger fleet, **Settings → Agents → Automatic agent updates → Rollout → Rollout waves** orders the fleet in successive waves. The same settings are available through `PUT /api/agent/updates/rollout`, `POST /api/agent/updates/rollout/pause` and `POST /api/agent/updates/rollout/resume`.

Each wave takes agents among those the previous waves did not take:

| Wave | Takes |
|---|---|
| A number of agents | That many more agents: a canary of one or two machines. |
| Share of the fleet (%) | Enough agents for the waves so far to cover that share (cumulative: 5, then 25, then 100). The same agents always come first. |
| Site | The agents that declare this site (`site` in the agent configuration). |
| Folder | The agents whose device is in this folder of the Devices page. |
| Tag | The agents whose device carries this tag, with this value if one is given. |

The agents no wave takes form a last wave. Agents marked **canary** are always in the first wave. Names are compared without regard to case.

- A wave opens when the previous one has no agent left to update and its last agent has run the new build for the **delay between waves** (default 60 minutes). An empty wave is skipped.
- **Automatic stop**: if, in a wave, the share of agents that failed (failed, rolled back or refused) among those that tried reaches the threshold (default 20 %, 0 never stops), no agent receives an automatic offer any more and their status reads *Stopped*. The page says in which wave. **Resume rollout** forgives the failures reported so far, so the stop does not trigger again at once; the agents that failed keep their version until **Update now**.
- **Pause**: *Pause rollout* holds every automatic offer until *Resume rollout*.
- **Pinning a version**: an agent whose updates are set to *Off* (per-agent setting) is in no wave and keeps its version.
- **Update now** and **Update all now** ignore waves, pause and stop.
- Agents not seen for a week are left out of the waves, so a decommissioned machine never blocks the rollout.
- Nothing changes on the agent side: agents already report the outcome of each attempt (version, success, failure, rollback) in every batch. With no wave configured, the rollout is exactly the one above.
- The waves, the delay, the threshold and the pause are part of the [backup](../install/backup.md).

### Security {#automatic-updates-security}

- **Integrity**: the SHA-256 comes from the server.
- **Authenticity**: an Ed25519 detached signature, made with the release key
  held only in the GitHub secret `AGENT_SIGNING_KEY`. The public key (several
  are allowed, for rotation) is compiled into the agent
  (`crates/agent/signing/release-keys.pem`). A signature that does not verify
  is always refused, whatever the settings.
- **Unsigned builds** (no `.sig`: local builds, forks, CI without the secret)
  are refused by default. They are accepted only when **both** the server
  setting *Accept unsigned builds (development)* is on **and** the offer
  arrived over the encrypted agent channel, where the server is authenticated
  by the CA pin the agent got from the install command of that same server. On
  the plain channel anyone in the middle could set the flag, so signatures are
  mandatory there. A refusal is reported (status *refused*) without downloading
  anything, and is evaluated again when the setting changes.
- **Agents older than the signing key** (before 0.20.1) cannot check the
  current signature. With *Accept unsigned builds* on, and only then, the server
  sends them the offer without a signature, which they treat as an unsigned
  build (encrypted channel only). Agents from 0.20.1 on always receive the
  signature and verify it. See
  [Agents that cannot update themselves](#automatic-updates-old-agents).
- Signatures are separate files (`<binary>.sig`, 64 raw bytes, also served at
  `/download/<binary>.sig`), so the binaries stay bit-for-bit
  [reproducible](../development/reproducible-builds.md).

To verify a binary by hand:

```sh
openssl pkeyutl -verify -pubin -inkey release-key.pub.pem -rawin \
  -in dumbmonit-agent-linux-x86_64 -sigfile dumbmonit-agent-linux-x86_64.sig
```

How the keys are made and used by the release workflow:
[Signing the agent binaries](../development/agent-signing.md). The agent channel
itself is described in [Agent channel security](../install/agent-security.md).

### Rollback {#automatic-updates-rollback}

The new binary is on trial until the server accepts its first batch. If that
does not happen within 120 s (150 s for the Windows helper), or if the binary
stops at startup more than 3 times (a crash loop under systemd
`Restart=always`, or the Windows recovery actions), the previous binary is
restored and restarted. The failure (`rolled_back` and its reason) is reported
to the server with the next batch.

That build is then not retried automatically on that machine, neither by the
agent nor by the server, until an administrator clicks **Update now**, which
retries once. OpenRC without supervision does not restart a crashed agent: the
rollback then happens at its next start.

### Agents that cannot update themselves {#automatic-updates-old-agents}

Two kinds of older agents cannot finish an automatic update. The server knows
them by their version, offers them nothing that would fail, and says what to do
in the agent list.

**Windows agents up to 0.20.1: *Reinstall needed*.** Every attempt ended with

```
cannot install the new binary: syncing the copy: Access is denied. (os error 5)
```

(the last part is in the language of Windows, `Accès refusé.` in French). The
agent flushed its copy of the binary to disk through a read-only handle, which
Windows refuses. That step is on the only Windows install path, so no server
setting avoids it: the agent has to be reinstalled **once**. Re-run the install
command on the machine (**Get the install command** next to the agent, or add a
monitor, **Server with the agent**). It replaces the binary in place and keeps
the binding secret; from 0.20.2 on, the agent updates itself.

**Agents 0.15.0 to 0.20.0: *Unknown signing key*.** Release builds are signed
since 0.20.1 with a new key (see
[Signing the agent binaries](../development/agent-signing.md#the-first-key)).
Those agents only know the first key, which never signed anything, so they
reject the signature (`the signature does not match any release key of this
agent`); agents before 0.15.0 know no key at all. Two ways out:

- turn on **Accept unsigned builds (development)** until they have updated: the
  server then offers these agents, and only them, the build **without** its
  signature. They accept it only over the encrypted agent channel, where the
  server is authenticated by its pinned CA (see
  [Security](#automatic-updates-security)). Once on 0.20.1 or later they check
  signatures again, and agents that know the key always get the signature
  whatever the setting. Turn the setting off afterwards;
- or re-run the install command on the machine.

A Windows agent in that range is in the first case: the unsigned build would
still fail at the same step.

On the machine, the agent's log (see [Managing the service](#managing-the-service))
tells each step of an attempt: `updating the agent` (with `from` and `to`),
`agent update signature verified` or `installing an unsigned agent build
(allowed by the server)`, then `agent update confirmed` once the new binary has
had a batch accepted. A problem shows as `agent update refused` or `agent update
failed, keeping this version`, with the `reason` the agent list also shows, or
`restoring the previous agent` after a failed trial.

### Docker and other cases {#automatic-updates-other-cases}

- **Docker**: an agent in a container never replaces itself (the image
  `ghcr.io/selfhostr/dumbmonit-agent` sets `DUMBMONIT_AGENT_CONTAINER=1`;
  `/.dockerenv` and `/run/.containerenv` are also detected). The UI says to
  update its image: `docker compose pull && docker compose up -d`.
- **macOS**: the server image does not ship macOS agents. Update them with
  `install.sh` (status *unsupported*).
- <span id="agents-before-automatic-updates"></span>**Agents installed before
  this version** do not know how to update themselves (status *legacy*):
  re-run the install command once.
- **Folder not writable**: an agent that cannot write to its folder reports
  *read-only*. Re-run the install command once (it sets up the new layout).

### Turning it off {#automatic-updates-off}

- For everyone: turn off **Agents update themselves** in Settings → Agents, or
  choose **manual only** to update on demand.
- For one agent: set its override to **off**.
- On the machine itself: `self_update: false` in `agent.yaml`, or
  `DUMBMONIT_AGENT_SELF_UPDATE=false` (status *disabled locally*). It always
  wins over the server.

## Services found by the agent

The machine's own monitor shows the machine: CPU, memory, filesystems, network,
disk health (SMART), sensors, OS health and the services you list in
`services`. Everything else the agent detects is a **service**, and each
service it finds becomes a monitor of its own, of kind `agent_service`, filed
under the machine:

| Service | Its metrics | Monitor name |
|---|---|---|
| Docker | `container_*` | `<machine> · Docker` |
| Plakar | `backup_*` | `<machine> · Plakar` |
| restic / Borg | `agent_backup_repo_*` | `<machine> · restic/Borg` |
| ZFS | `agent_zfs_*` | `<machine> · ZFS` |
| KVM / libvirt | `agent_libvirt_*` | `<machine> · libvirt` |
| WireGuard | `agent_wireguard_*` | `<machine> · WireGuard` |
| IPsec | `agent_ipsec_*` | `<machine> · IPsec` |
| Internet speed test | `agent_speedtest_*` | `<machine> · Speed test` |

The split happens on the server, by metric name, so it works with every agent
version. Each series is written once, with `target` set to the monitor it
belongs to: the service's series carry the service monitor's id, the machine's
series the machine's id. Nothing is counted twice.

A service monitor has its own status, alerts, rules, rule overrides and
silences. It is **unreachable** when the agent stops reporting it while the
machine still reports (the Docker daemon stopped, `wg` removed…), after the
same three missed periods as the machine itself. When the machine goes silent,
its services are shown as hidden behind it (`suppressed`) instead of raising
alerts of their own. A new service monitor starts with the machine's tags, so
tag-based silences and rules keep applying.

There is nothing to choose before the install. After the first report, the
machine's page lists every module in **Services found by the agent**:

- a found service is ticked and links to its monitor;
- a service not found is unticked; tick it to create its monitor anyway (it
  stays unreachable until the agent reports it — useful to be told when a
  service you rely on is missing);
- untick a found service to delete its monitor and drop its readings. The
  server tells the agent in its next acknowledgement, and the agent stops
  collecting it (an older agent keeps collecting, and the server keeps
  dropping). Deleting a service monitor has the same effect. Tick it again to
  bring it back.

Deleting the machine deletes its service monitors. Container actions and
policies work from the Docker monitor page; the commands still go to the
machine's agent.

The same as the monitor notice:

1. Install the agent on the machine: each service it finds becomes a monitor under that machine on its first report.
2. To stop watching one, untick it in the machine's "Services found by the agent" panel or delete its monitor.

!!! warning
    If the machine stops reporting, its services are shown as hidden behind it rather than raising alerts of their own.

Once a monitor is deleted, the agent's readings for that service are dropped.

### Upgrading an existing installation

Nothing to do. The first time the agent reports a service after the upgrade,
the server creates its monitor and moves onto it what concerned that service on
the machine:

- rule overrides of the rules that read the service's metrics are copied to
  the service monitor;
- rules limited to the machine (`ids` selector) that read the service's
  metrics now also select the service monitor;
- the machine's silences (maintenance windows) are copied to the service
  monitor;
- alerts in progress on the service's series are moved to the service monitor
  under their new fingerprint, so they do not resolve and fire again.

The history stays where it was written: VictoriaMetrics cannot relabel
existing series, so readings from before the upgrade remain under the machine
(they age out with the retention), and the service monitor's charts start at
the upgrade. Anomaly baselines of the moved series start learning again. The
alert history (resolved alerts) also stays with the machine.

## Choosing the modules

By default every optional module detects itself and reports what it finds:
Docker, Plakar, system health (pending updates, reboot required, failed
units, SELinux), sensors, SMART, ZFS, KVM (libvirt), WireGuard, IPsec and, on Windows, the MDaemon
and Hyper-V counter sets. To watch only some of them, list them:

```yaml
modules: [docker, plakar]
```

or pick them in the enrolment screen (**Choose the modules**, an advanced
option: by default the install command asks nothing), which adds
`--modules=docker,plakar` to the install command. Only the listed modules run;
the others send no series, so they get no monitor and raise no alert. To stop
watching a service on a machine already enrolled, untick it in
[Services found by the agent](#services-found-by-the-agent) instead: no need to
touch `agent.yaml`. CPU,
memory, filesystems, network and the machine's OS identity are always
collected. `modules: []` (or `--modules=none`) keeps those only.

Known names: `docker`, `plakar`, `system_health`, `sensors`, `smart`, `zfs`,
`libvirt`, `wireguard`, `ipsec`, `perf_counters`. An unknown name stops the agent at start-up with
the list, rather than silently switching a module off.
`DUMBMONIT_AGENT_MODULES=docker,plakar` overrides the file (an empty value is
ignored). An explicit flag (`smart: true`, `DUMBMONIT_AGENT_SMART=1`) still
wins over the list. The agent logs the modules it runs at start-up.

## Configuration file

`/etc/dumbmonit/agent.yaml` on Linux, `/usr/local/etc/dumbmonit/agent.yaml` on
macOS and FreeBSD, `C:\ProgramData\DumbMonit\agent.yaml` on Windows:

```yaml
server_url: https://server:8080
token: dmon_...
interval_secs: 30          # sampling period
hostname: nas-basement     # optional: name announced to the server
services:                  # systemd units or Windows services
  - sshd
  - docker
tags:                      # free labels, prefixed "tag_" on the server
  role: nas
  room: basement
docker: true               # container inventory (default: true)
docker_socket: /var/run/docker.sock
sensors: true              # temperatures and fans (default: true)
smart: true                # disk health through smartctl (default: true)
smart_bin: smartctl        # path, when it is not in the service's PATH
smart_interval_secs: 300   # minimum 60: a sleeping disk is never woken to be read
zfs: true                  # ZFS pools through zpool (default: true)
zfs_bin: zpool
zfs_interval_secs: 120     # minimum 30
libvirt: true              # KVM domains and storage pools through virsh (default: true)
libvirt_bin: virsh
libvirt_uri: qemu:///system
libvirt_interval_secs: 60  # minimum 15
wireguard: true            # WireGuard tunnels through wg (default: true), see below
ipsec: true                # IPsec tunnels through swanctl (default: true), see below
speedtest: false           # Internet speed test (default: false, opt-in), see below
speedtest_download_url: https://speed.example.lan/backend/garbage.php?ckSize=50
speedtest_upload_url: https://speed.example.lan/backend/empty.php
inventory: true            # daily list of installed packages, for the CVE scan (default: true)
restic_repos: []           # restic repositories to watch, see "restic and Borg backups"
borg_repos: []             # Borg repositories to watch
mdaemon: auto              # Windows: MDaemon queues when its service exists (true / false / auto)
hyperv: auto               # Windows: Hyper-V counters when the vmms service exists (true / false / auto)
perf_counters:             # Windows: performance counters to publish
  - '\Memory\Available MBytes'
  - path: '\Processor(_Total)\% Processor Time'
    name: cpu_total        # value of the "counter" label; the path when omitted
max_buffered_samples: 20000
buffer_max_mb: 256         # disk buffer for outages, in MB (0 = memory only)
transport: auto            # encrypted channel: auto, direct (agent port) or websocket (web address)
log_level: info
```

`transport` (or `DUMBMONIT_AGENT_TRANSPORT`) says how the agent reaches its
encrypted channel: `auto` (default) tries the agent port first and, after
repeated connection failures, the WebSocket of `server_url`, then keeps the one
that answers; `direct` and `websocket` force one. A typo stops the agent at
startup. See [Agents behind a proxy](../install/agents-behind-proxy.md).

`sensors`, `smart`, `zfs` and `libvirt` are detected, never assumed: left at
`true` on a machine with no probe, no `smartctl`, no pool or no `virsh`, they
cost one look per period and emit nothing at all. Set one to `false` to stop even looking — worth doing
on a NAS whose disks you would rather `smartctl` never touched, although the
agent already passes `-n standby` so that a sleeping disk is measured only when
it is awake for other reasons.

### KVM virtual machines through libvirt

On a KVM hypervisor (a plain Linux host with libvirt, not Proxmox VE, which has
its [own integration](proxmox.md)), install the agent on the host itself, not
in a guest. The agent runs `virsh -c qemu:///system` with `list --all --name`,
`dominfo --domain <name>`, `pool-list --all --name` and `pool-info --pool
<name>`: it never defines, starts, stops or migrates a domain, and never
changes a storage pool. The explicit `qemu:///system` URI matters for an agent
run by a member of the `libvirt` group rather than root: without it, `virsh`
would read that user's private, empty session. Set `libvirt_uri` to read
another connection.

`agent_libvirt_domain_memory_used_bytes` is absent for a domain that is shut
off: libvirt only knows its configured maximum. Storage pool sizes come from
`virsh`'s human-readable output, rounded to two decimals, so
`agent_libvirt_pool_used_percent` is an approximation, close enough to warn
before a pool fills up. At most 200 domains and 64 pools are detailed.

For a running domain, the agent also asks `virsh domifaddr --domain <name>` for
its addresses: first from the QEMU guest agent (`--source agent`), then from the
DHCP lease of a libvirt network (`--source lease`), then from the host's ARP
table (`--source arp`). Up to four addresses, loopback and link-local left out,
go to `agent_libvirt_domain_ip_info`: the [topology map](../using/topology.md)
and [child monitors](../using/auto-children.md) use them to recognise or create
the guest's monitor.

Next to it, `/etc/dumbmonit/agent-secret` (`C:\ProgramData\DumbMonit\agent-secret`
on Windows) holds the binding secret the server handed this machine. The agent
writes it with mode `0600` and rereads it at every start; it is not part of
`agent.yaml` because it is not something you set — see
[Binding](#binding-one-machine-one-agent). `DUMBMONIT_AGENT_SECRET_FILE` moves
it, which is what you want for an agent in a container.

Each key can be overridden by the environment, which makes the agent usable in
a container without mounting a file:

| Variable | Effect |
|---|---|
| `DUMBMONIT_AGENT_CONFIG` | Path of the configuration file |
| `DUMBMONIT_AGENT_URL` | Server URL |
| `DUMBMONIT_AGENT_URLS` | Backup servers, comma-separated (see [Backup servers](#backup-servers)) |
| `DUMBMONIT_AGENT_TOKEN` | Enrollment token |
| `DUMBMONIT_AGENT_SECRET_FILE` | Where to keep the binding secret (default: `agent-secret`, next to the configuration file) |
| `DUMBMONIT_AGENT_INTERVAL_SECS` | Sampling period |
| `DUMBMONIT_AGENT_HOSTNAME` | Name announced to the server |
| `DUMBMONIT_AGENT_SERVICES` | Services to watch, comma-separated |
| `DUMBMONIT_AGENT_TAGS` | `key=value`, comma-separated |
| `DUMBMONIT_AGENT_DOCKER` | `true` / `false` |
| `DUMBMONIT_AGENT_DOCKER_SOCKET` | Docker socket path |
| `DUMBMONIT_AGENT_DOCKER_MAX_CONTAINERS` | Containers detailed per host, default `200` (`0`: counts only) |
| `DUMBMONIT_AGENT_INTERFACES_IGNORE` | Interfaces left out, comma-separated names or regexes; default `^(veth|br-|docker|virbr|lo$|vEthernet)` |
| `DUMBMONIT_AGENT_INTERFACES_ONLY` | Interfaces to keep; when set, replaces the ignore list |
| `DUMBMONIT_AGENT_MOUNTS_IGNORE` | Mount points left out of filesystems and disk I/O; default skips `/var/lib/docker/`, `/run/…`, `/sys/`, `/proc/`, `/dev/`, `/snap/` |
| `DUMBMONIT_AGENT_CPU_PER_CORE` | `true` to also send one CPU series per core (default `false`) |
| `DUMBMONIT_AGENT_SENSORS` | `true` / `false`: temperatures and fans (default `true`) |
| `DUMBMONIT_AGENT_SMART` | `true` / `false`: disk health through `smartctl` (default `true`) |
| `DUMBMONIT_AGENT_SMART_BIN` | Path of `smartctl` |
| `DUMBMONIT_AGENT_SMART_INTERVAL_SECS` | Period between two SMART readings, default `300`, minimum `60` |
| `DUMBMONIT_AGENT_ZFS` | `true` / `false`: ZFS pools through `zpool` (default `true`) |
| `DUMBMONIT_AGENT_ZFS_BIN` | Path of `zpool` |
| `DUMBMONIT_AGENT_ZFS_INTERVAL_SECS` | Period between two ZFS readings, default `120`, minimum `30` |
| `DUMBMONIT_AGENT_LIBVIRT` | `true` / `false`: KVM domains and storage pools through `virsh` (default `true`) |
| `DUMBMONIT_AGENT_LIBVIRT_BIN` | Path of `virsh` |
| `DUMBMONIT_AGENT_LIBVIRT_URI` | libvirt connection URI, default `qemu:///system` |
| `DUMBMONIT_AGENT_LIBVIRT_INTERVAL_SECS` | Period between two libvirt readings, default `60`, minimum `15` |
| `DUMBMONIT_AGENT_WIREGUARD` | `true` / `false`: WireGuard tunnels through `wg` (default `true`) |
| `DUMBMONIT_AGENT_WIREGUARD_BIN` | Path of `wg` |
| `DUMBMONIT_AGENT_IPSEC` | `true` / `false`: IPsec tunnels through `swanctl` (default `true`) |
| `DUMBMONIT_AGENT_IPSEC_BIN` | Path of `swanctl` |
| `DUMBMONIT_AGENT_SPEEDTEST` | `true` / `false`: run the Internet speed test (default `false`) |
| `DUMBMONIT_AGENT_SPEEDTEST_DOWNLOAD_URL` | Address downloaded to measure the download rate |
| `DUMBMONIT_AGENT_SPEEDTEST_UPLOAD_URL` | Address posted to, to measure the upload rate |
| `DUMBMONIT_AGENT_SPEEDTEST_DOWNLOAD_BYTES_CAP` | Bytes read at most per test, default `50000000` |
| `DUMBMONIT_AGENT_SPEEDTEST_UPLOAD_BYTES` | Bytes sent per test, default `10000000` |
| `DUMBMONIT_AGENT_SPEEDTEST_INTERVAL_SECS` | Period between two tests, default `21600` (6 h), minimum `300` |
| `DUMBMONIT_AGENT_SPEEDTEST_MIN_DOWNLOAD_MBPS` | Alert threshold, download rate in Mbps (unset: no alert) |
| `DUMBMONIT_AGENT_SPEEDTEST_MIN_UPLOAD_MBPS` | Alert threshold, upload rate in Mbps (unset: no alert) |
| `DUMBMONIT_AGENT_SPEEDTEST_MAX_LATENCY_MS` | Alert threshold, latency in milliseconds (unset: no alert) |
| `DUMBMONIT_AGENT_RESTIC_BIN` | Path of `restic` |
| `DUMBMONIT_AGENT_BORG_BIN` | Path of `borg` |
| `DUMBMONIT_AGENT_BACKUP_REPOS_INTERVAL_SECS` | Period between two readings of the restic and Borg repositories, default `600`, minimum `60` |
| `DUMBMONIT_AGENT_MDAEMON` | `true`, `false` or `auto`: MDaemon's performance counters (default `auto`, read when the `MDaemon` Windows service exists) |
| `DUMBMONIT_AGENT_HYPERV` | `true`, `false` or `auto`: Hyper-V's performance counters (default `auto`, read when the `vmms` Windows service exists) |
| `DUMBMONIT_AGENT_PERF_COUNTERS` | Windows performance counter paths, separated by **semicolons** (a comma can be part of an instance name); replaces `perf_counters` |
| `DUMBMONIT_AGENT_SYSTEM_HEALTH` | `true` / `false`: operating-system health, the master switch of the next four (default `true`) |
| `DUMBMONIT_AGENT_CHECK_UPDATES` | `true` / `false`: pending updates (default `true`) |
| `DUMBMONIT_AGENT_UPDATES_INTERVAL_SECS` | Period between two pending-updates checks, default `3600`, minimum `300` |
| `DUMBMONIT_AGENT_CHECK_REBOOT` | `true` / `false`: reboot required (default `true`) |
| `DUMBMONIT_AGENT_CHECK_FAILED_UNITS` | `true` / `false`: failed systemd units (default `true`) |
| `DUMBMONIT_AGENT_MAX_BUFFERED_SAMPLES` | Size of the catch-up buffer |
| `DUMBMONIT_AGENT_LOG` | `trace`, `debug`, `info`, `warn`, `error` |
| `DUMBMONIT_AGENT_RELAY` | `true` to run, for the server, the probes of the monitors assigned to this agent (see [Run the agent in Docker / on another network](#run-the-agent-in-docker--on-another-network)) |
| `DUMBMONIT_AGENT_SITE` | Site label shown next to the agent when it is offered as a relay |
| `DUMBMONIT_AGENT_GATEWAY_LISTEN` | A relay's gateway for the agents of its site, for example `0.0.0.0:8443` (`gateway_listen:`); wins over the port set in the UI (see [Install agents behind the relay](../install/remote-site.md#5-install-agents-behind-the-relay)) |
| `DUMBMONIT_AGENT_GATEWAY_MAX_CONNECTIONS` | Connections the gateway holds at once, 256 by default, 2048 at most (`gateway_max_connections:`) |
| `DUMBMONIT_AGENT_GATEWAY_RATE_KIB` | Rate of each tunnel through the gateway, per direction, in KiB/s, 4096 by default (`gateway_rate_kib:`) |

## Windows performance counters

On Windows, the agent reads performance counters — the values Performance
Monitor (`perfmon`) shows — through the PDH library, and publishes them every
sampling period. Some software publishes its state nowhere else.

**MDaemon.** When the Windows service named `MDaemon` exists, the agent reads
the MDaemon performance object: queue sizes, sessions, message and spam
totals, the state of MDaemon's internal servers and its uptime. The series,
the rules and the page that shows them are described on the
[MDaemon](mdaemon.md#mail-queues-through-the-agent) page. `mdaemon: true`
reads them even without the service (a renamed service), `mdaemon: false`
never does. The presence of the service is checked again every ten periods,
so an MDaemon installed after the agent is picked up without a restart.

**Mail servers (MDaemon and SecurityGateway).** On the same detection, the
agent also reads, with no setting, what only the server itself can tell: the
state and start mode of the product's Windows services, the version of its
executable, the number of messages and the age of the oldest one in its queue
folders, and the free space of the volume that holds its data. It asks
Windows through one PowerShell call per period (every tenth period while no
product is found). The series are `agent_mail_*` and are described on the
[MDaemon](mdaemon.md#mail-queues-through-the-agent) and
[SecurityGateway](securitygateway.md#read-by-the-agent) pages, which also say
how a monitor is linked to its agent. `mdaemon: false` switches this off too.

**Hyper-V.** When the Hyper-V Virtual Machine Management service (`vmms`)
exists, the agent reads Hyper-V's performance objects; see
[Hyper-V hosts](#hyper-v-hosts). `hyperv: true` and `hyperv: false` force the
choice, as for MDaemon.

**Any other counter.** List its full path under `perf_counters`, as
`\Object(Instance)\Counter` or `\Object\Counter` for an object with a single
instance, and it is published as `dumbmonit_agent_perf_counter{counter="…"}`,
with the name you give or the path itself:

```yaml
perf_counters:
  - '\LogicalDisk(C:)\% Free Space'
  - path: '\MSExchangeTransport Queues(_total)\Messages Queued For Delivery'
    name: exchange_queue
```

- Write the counter names **in English**, as they appear in Performance
  Monitor on an English Windows: the agent adds them with
  `PdhAddEnglishCounterW`, so the same `agent.yaml` works on a French or
  German Windows.
- Put each path between single quotes in YAML, so that the backslashes and
  the `%` are kept as they are.
- A malformed path stops the agent at startup with the key and the reason. A
  path that Windows does not know (the software is not installed, the name is
  misspelt) is reported once in the log, `performance counter not
  available`, and the other counters are still read; it is tried again every
  ten periods.
- Rates (`…/sec`) need two readings: they appear from the second period on.
- At most 200 counters are read. On Linux, macOS and FreeBSD the setting is
  accepted and nothing is read.

To see the exact names on the machine, run `typeperf -q MDaemon` (or any
other object name) in a command prompt.

## Hyper-V hosts

Installed on a Hyper-V host — Windows Server with the Hyper-V role, or
Windows with Hyper-V enabled — the agent finds the `vmms` service and reads
Hyper-V's own performance counters, with nothing to configure. The agent's
monitor page then shows a Hyper-V panel: how many virtual machines report
healthy, the host's real CPU load, the memory each running VM holds, and the
throughput, latency and errors of each virtual disk.

!!! warning "Validated against the vendor documentation only — not yet tested on a real system"

    The counter names come from Microsoft's Hyper-V performance
    documentation and were checked against the logic with a simulated
    counter source, not on a running Hyper-V host. A counter Windows does
    not know is reported once in the agent's log and the others are still
    read. Tell us what breaks.

| Counter | Series | Labels |
|---|---|---|
| `\Hyper-V Virtual Machine Health Summary\Health Ok`, `…\Health Critical` | `hyperv_vms_health_ok`, `hyperv_vms_health_critical`: virtual machines in each state | |
| `\Hyper-V Hypervisor Logical Processor(_Total)\% Total Run Time` | `hyperv_host_cpu_percent`: the host's load, guests included | |
| `\Hyper-V Hypervisor Logical Processor(_Total)\% Guest Run Time` | `hyperv_host_cpu_guest_percent`: the share spent running guests | |
| `\Hyper-V Hypervisor\Partitions` | `hyperv_partitions`: running VMs plus the host itself | |
| `\Hyper-V Dynamic Memory VM(*)\Physical Memory`, `…\Guest Visible Physical Memory` | `hyperv_vm_physical_memory_megabytes`, `hyperv_vm_guest_visible_memory_megabytes` | `vm` |
| `\Hyper-V Dynamic Memory VM(*)\Current Pressure` | `hyperv_vm_memory_pressure_percent`: memory demand over memory assigned; above 100 the VM wants more than it has | `vm` |
| `\Hyper-V Virtual Storage Device(*)\Read Bytes/sec`, `…\Write Bytes/sec` | `hyperv_vhd_read_bytes_per_second`, `hyperv_vhd_write_bytes_per_second` | `disk` |
| `\Hyper-V Virtual Storage Device(*)\Latency`, `…\Queue Length` | `hyperv_vhd_latency_seconds` (average), `hyperv_vhd_queue_length` | `disk` |
| `\Hyper-V Virtual Storage Device(*)\Error Count` | `hyperv_vhd_errors_total`, a counter | `disk` |

On a Hyper-V host, `\Processor(_Total)\% Processor Time` only measures the
host's own partition, not what the virtual machines consume: the hypervisor's
logical processor counter is the one that tells whether the machine is
saturated. `vm` is the virtual machine's name as Hyper-V Manager shows it;
`disk` is the instance name Windows gives each virtual disk, derived from its
file path. The `_Total` instances are left out, and at most 200 VMs or disks
are read per counter.

Three [built-in rules](../alerting/rules.md#hyper-v) apply:

- **Hyper-V VM health critical**: Hyper-V reports a VM in critical health for
  five minutes (Warning) — most often a disk that ran out of space.
- **Hyper-V host CPU high**: the logical processors more than 90 % busy for
  fifteen minutes (Advisory).
- **Hyper-V virtual disk errors**: a virtual disk reported I/O errors in the
  last hour (Advisory).

## Windows event log alerts

The Windows agent can also raise alerts on Windows events (failed logons,
unexpected reboots, crashed services, disk errors): rules are set per machine
on its device page, none exists by default. See
[Windows event log alerts](agent-windows-events.md).

## Backup servers {#backup-servers}

With a [standby server](../install/high-availability.md), list it after the
primary: the agent moves to it when the primary stops answering, and comes
back to the primary on its own.

```yaml
server_url: https://monitor-a.lan:8080
server_urls:
  - https://monitor-b.lan:8080
  # When the standby's agent channel is on another host or port:
  # - url: https://monitor-b.lan:8080
  #   tls_url: https://agents-b.example.com:443
```

- `server_urls` (or `DUMBMONIT_AGENT_URLS`, comma-separated): the backup
  servers, in order. Without `server_url`, the first address of the list is
  the primary. `server_url` and `tls_url` keep their meaning; nothing changes
  without the key.
- After three failed attempts in a row (no answer, timeout, `5xx`), the agent
  moves to the next address, with the same certificate and pinning: both
  servers share the agent authority, no re-enrolment. The channel of a backup
  is its own host on the port of the primary's channel (8443 by default),
  unless `tls_url` gives another one.
- On a backup, the agent tries the primary every two minutes and goes back as
  soon as it answers as an active server. A standby answers nothing: while no
  server is active, the agent keeps its measurements and tries the addresses
  in turn.
- The machine page shows **Server: primary**, or **Backup** with the address
  in use, since when, and the last error seen on the primary.
- An agent that goes through the WebSocket of the web address
  (`transport: websocket`, or `auto` after a fallback) follows the server in
  use: the WebSocket moves to the backup's address, and the primary is tried
  through its own WebSocket, which a standby does not open.
- Only `https://` addresses (or the loopback) are accepted.

## Outbound proxy {#outbound-proxy}

Where machines only go out through an HTTP proxy, the agent reaches the
server through it with `CONNECT`: the proxy opens a TCP pipe to the agent port,
and the agent's TLS 1.3 session (client certificate, pinned authority) goes end
to end to the server. The proxy only sees the host name and port, then
ciphertext; a proxy that inspects TLS is refused by the pinning, like any other
man in the middle.

```yaml
proxy: http://proxy.corp.example:3128   # or none, or system (Windows)
no_proxy: [.corp.example, 10.0.0.0/8]    # reached directly
proxy_user: CORP\monitoring             # optional, instead of user:password@ in the URL
proxy_password: …
```

- `proxy` (or `DUMBMONIT_AGENT_PROXY`): `http://[user:password@]host:port`,
  percent-encoded in the URL, or the separate `proxy_user` / `proxy_password`
  keys (`DUMBMONIT_AGENT_PROXY_USER`, `DUMBMONIT_AGENT_PROXY_PASSWORD`). Only
  `http://` proxies: the connection to the proxy itself is not encrypted, what
  it carries is. `none` always goes direct.
- `no_proxy` (or `DUMBMONIT_AGENT_NO_PROXY`, comma-separated): hosts, domains
  (with their subdomains), addresses or networks reached directly.
- Without `proxy`, the usual variables apply: `HTTPS_PROXY`, `HTTP_PROXY`,
  `ALL_PROXY` and `NO_PROXY` (lowercase too). A service does not inherit your
  shell: put them in the unit (`systemctl edit dumbmonit-agent`,
  `Environment=HTTPS_PROXY=…`) or use the key.
- The installers take `--proxy=URL --no-proxy=LIST` (`-Proxy`, `-NoProxy`): they
  use it for their own downloads and write it to `agent.yaml`.
- `proxy: system` on Windows uses the machine's WinHTTP proxy (the one services
  use), then the Internet Explorer proxy of the service account. Set it with:

```powershell
netsh winhttp set proxy proxy-server="proxy.corp.example:3128" bypass-list="*.corp.example"
netsh winhttp import proxy source=ie   # or copy the Internet Explorer settings
```

  Automatic configuration (PAC, WPAD) is not followed: give the proxy
  explicitly.
- The proxy only applies to the connections to the DumbMonit server
  (measurements, commands, relay, updates, sentinel). A relay probes the devices
  of its site, and tests its own gateway, directly.
- Variables such as `HTTPS_PROXY`, on the other hand, apply to every connection of the agent, relay probes included: exclude the site's networks with `NO_PROXY`.

The agent logs the proxy it uses at startup (`outbound proxy to the server`),
never its credentials.

A proxy that only lets web traffic out, or inspects TLS, cannot carry the agent
port: set `transport: websocket` (or keep `auto`) and the agent goes through
the server URL instead, its TLS session inside a WebSocket that the proxy
forwards like any HTTPS request. See
[Agents behind a proxy](../install/agents-behind-proxy.md).

## Run the agent in Docker / on another network

The agent is also published as a container image, with the same tags as the
server: `ghcr.io/selfhostr/dumbmonit-agent:latest` (last release), `:edge` (last
commit on `main`). It is a `FROM scratch` image holding the agent binary and
the Mozilla CA bundle, configured entirely by environment variables. The
repository ships a ready-to-use `deploy/compose/docker-compose.agent.yml`:

```sh
DUMBMONIT_AGENT_URL=https://monitor.example.org \
DUMBMONIT_AGENT_TOKEN=dmon_… \
DUMBMONIT_AGENT_HOSTNAME=docker-host-1 \
docker compose -f deploy/compose/docker-compose.agent.yml up -d
```

What the container sees, and what to mount:

| Need | What to do | Why |
|---|---|---|
| CPU, memory, load, disk I/O of the host | Nothing | `/proc/stat`, `/proc/meminfo`, `/proc/loadavg` and `/proc/diskstats` are host-wide inside any container. |
| Host name | `DUMBMONIT_AGENT_HOSTNAME` | A container's hostname is a random id; the monitor would be named after it. |
| Containers of the host | `- /var/run/docker.sock:/var/run/docker.sock:ro` | Optional. Read-only lists and inspects; Restart/Update actions need it writable and `DUMBMONIT_AGENT_COMMANDS=true`. Without the socket, the agent simply reports no containers. |
| Filesystem usage | `- /:/host:ro` (or the mounts you care about) | The agent reports the mounts visible *inside* the container, under their container path. |
| Host network counters | `network_mode: host` | Interfaces are namespaced: without it the agent sees one `veth`. |
| Ping monitors relayed through this agent | `sysctls: net.ipv4.ping_group_range: "0 2147483647"` | ICMP uses an echo socket, which this sysctl allows: no capability needed. See [ICMP ping without a capability](../install/docker.md#icmp-ping-without-a-capability). |
| Private CA | `- ./ca-bundle.crt:/etc/ssl/certs/ca-certificates.crt:ro` | Server behind an internal reverse proxy, monitors with self-signed certificates. |
| Keeping the binding across recreations | `- agent-state:/var/lib/dumbmonit-agent` and `DUMBMONIT_AGENT_SECRET_FILE=/var/lib/dumbmonit-agent/agent-secret` | The binding secret lives in the container's filesystem, which a `docker compose up --force-recreate` throws away. Without the volume, the agent comes back unbound and someone has to allow re-enrolment from the monitor page each time. |

`pid: host` and `privileged: true` are never needed: the agent collects no
per-process metrics.

### Relay mode: monitor another site

An agent can do more than watch its own machine. With `relay: true` (or
`DUMBMONIT_AGENT_RELAY=true`), the server **delegates probes** to it: monitors
whose *Reached through* setting names this agent are not polled by the server
but by the agent, from its own network, with exactly the same collectors —
SNMP, Proxmox VE, Proxmox Backup Server, Synology, HTTP, TCP, DNS, ping, TLS.
The results land under the monitor as if the server had polled it: same
metrics, same *last probe*, same alerts. A remote office, a second homelab or
a customer's network thus show up in the one DumbMonit you already have,
without a VPN and with nothing to open on the remote side.

How to set it up, step by step, is in [Monitor a remote site](../install/remote-site.md).

A relay can also be a **gateway** for the agents of its site that cannot reach
the server (TCP 8443 by default, every interface, `gateway_listen` to change
it). The relay reports what it really opened — the bound address, or why it
cannot listen — and its page shows it under *Relay*. The add screen shows the
*Through &lt;relay&gt;* install command only once the gateway listens and has
passed the relay's own test; otherwise it says why and how to fix it. See
[Install agents behind the relay](../install/remote-site.md#5-install-agents-behind-the-relay).

## Binding: one machine, one agent

An enrollment token says *this machine is allowed to talk*. It does not say
*which* machine is talking — that is what the identity key
(`/etc/machine-id`, or the host name) is for, and that key is no secret: it can
be read on any machine in seconds.

So on the first batch the server hands each machine a **binding secret** of its
own. It keeps only a fingerprint; the agent writes the secret to
`/etc/dumbmonit/agent-secret` with mode `0600` and presents it in the
`X-DumbMonit-Agent-Secret` header on every request afterwards — measurements,
container commands and relayed probes alike. From then on:

- no other machine can push measurements under this monitor, or rewrite its host
  name and operating system;
- no other machine can fetch — and therefore consume — the Restart and Update
  commands queued for it.

The monitor page shows where a machine stands, under **Agent → Binding**:

| State | What it means | What to do |
|---|---|---|
| **Bound** | The agent holds a secret of its own. | Nothing. |
| **Not bound — re-enrol this host** | A host enrolled before binding existed, and never bound since. The server refuses its measurements, container commands and relayed probes. | Click **Allow re-enrolment** on the monitor page, then restart the agent. If the agent predates binding, re-run the install command on the host first. |

### Hosts that predate binding

!!! warning "Changed: unbound hosts are refused"
    Earlier releases kept accepting hosts enrolled before binding, as long as
    they used the token that had enrolled them, and bound them silently once
    their agent was updated. That transition window is closed: a host that never
    bound is now **refused on every agent route** — measurements, container
    commands and relayed probes — until an administrator re-enrols it. A fleet
    token is shared by many machines and the identity key can be guessed, so
    nothing else proves that the agent asking is the host's own.

    An agent binary too old to receive a binding secret is refused as well,
    including on its first enrolment.

To bring such a host back:

1. If its agent predates binding, re-run the install command on it (the agent
   binary must be able to store a binding secret).
2. Open its monitor page and click **Agent → Allow re-enrolment**. This opens a
   one-hour window.
3. Restart the agent, or wait for its next retry: that batch binds the host
   with a fresh secret and closes the window. A token other than the one that
   enrolled the host must still be able to enrol (not used up, not expired).

Until then, the agent's log carries the server's explanation:

```
WARN this agent is not recognised for this machine
     reason: This machine was enrolled before agent binding and was never bound
     to its agent installation, so the server no longer accepts it. Re-enrol
     this host: open its device page in DumbMonit, click 'Allow re-enrolment',
     then restart the agent (re-run the install command first if the agent is
     older than binding).
```

### Re-enrolment after a reinstall

If the machine is rebuilt, its disk replaced, or its agent container recreated
without the volume holding the secret, the agent comes back without it and the
server refuses its batches. That refusal is deliberate: a machine that is bound
stays bound until a human says otherwise, otherwise the binding would protect
nothing.

The way back in is on the monitor page: **Agent → Allow re-enrolment**. It opens
a one-hour window during which an agent presenting a valid enrollment token
binds that machine again, with a fresh secret; the old secret stops working,
and the window closes as soon as it is used. The agent retries on its own in
the meantime, so there is nothing to restart on the machine — and nothing is
lost, since its readings stay buffered until the link is accepted again.

Opening the window takes a confirmation click, needs an administrator signed in
to the web interface (an API token cannot open it, even with the `write`
scope), and is recorded in the audit log. The same goes for switching relay
mode on or off.

A **relay** receives the credentials of the devices it carries, so its window
is stricter: it binds again only with the enrollment token that enrolled it, or
with a new single-use token. A fleet token (reusable, or from the Active
Directory kit) is refused. If the original token is used up or gone, create a
single-use token in **Settings → Agents** and re-run the install command with
it.

Until someone opens that window, the agent's log says what to do:

```
WARN this agent is not recognised for this machine
     reason: This machine is already enrolled and bound to another agent
     installation. If you reinstalled it, open its device page in DumbMonit and
     click 'Allow re-enrolment', then restart the agent.
```

The agent forgets its secret only on that exact refusal. Any other `403`, for
instance from a reverse proxy or a web application firewall in front of
DumbMonit, is logged and retried with the secret kept.

## Enrolment tokens

- Tokens are created when adding a monitor of type agent (single use, or
  reusable for several machines) and by the Active Directory kit. The server keeps only a fingerprint: the clear token is shown once, in
  the creation response, with the two install commands.
- The agent sends it as `Authorization: Bearer dmon_…` on `POST /api/ingest`, over the encrypted agent channel.
  It never appears in the agent's logs, not even truncated.
- **Settings → Agents** lists tokens by their opaque identifier (`tok_…`, never
  the secret), scope, creation date and last use. **Revoke** stops every agent that uses that token at its next push;
  the machines then become *unreachable* after three missed periods. Re-run the
  installer with a new token to re-enrol them.
- Machines are separate monitors: revoking a token does not delete them.

### Single use or fleet

A token's scope is chosen when it is created, and it is a choice, not a
default that happens to you:

| Scope | What it enrols | When |
|---|---|---|
| **Single use** (the default) | Exactly one machine. | One install. An install command lives on in shell history, in a ticket, in a chat log; a single-use one is worth nothing once used. |
| **Reusable for a fleet** | As many machines as you allow — a number, or no limit. | A playbook, a machine image, a batch of installs. |

A new machine enrolling with a fleet token can wait for an administrator's
approval, and a fleet token that enrolled nothing for 30 days goes to sleep: see
[Protecting enrolment](../install/agent-security.md#protecting-enrolment).

Both can carry a deadline in days. A deadline only stops *enrolments*: machines
already enrolled keep reporting after it passes, which is what you want for an
install window. Revoking is what cuts a fleet off.

A token that can no longer enrol — used up, or past its deadline — is shown as
**Enrols no more** in Settings → Agents. Its machines keep reporting; it just
cannot let a new one in.

## Outages and diagnostics

When the server is unreachable, the agent keeps measuring and keeps its
readings with their original timestamps. They are sent as soon as the link is
back: a server restart or a WAN outage leaves no hole in the graphs.

- **In memory while all is well.** A batch leaves every cycle and nothing is
  written to disk (an SD card does not take every reading).
- **On disk as soon as a send fails.** What was waiting moves to a disk buffer
  (`spool/` next to the binding secret), and every following cycle is written
  there as it is collected, each record checksummed and flushed to disk. A
  power cut during the outage loses nothing that was already collected; a
  record torn by the cut is detected and dropped at the next start.
- **Bounded.** The disk buffer is capped by `buffer_max_mb` (environment
  `DUMBMONIT_AGENT_BUFFER_MAX_MB`, default 256 MB, compressed: several days for
  an ordinary machine). When full, the oldest readings go first, and
  `agent_dropped_samples` counts what was lost. `0` turns the disk buffer off
  (memory only, `max_buffered_samples`, about an hour). An empty buffer takes
  no space.
- **Catch-up.** Once the server answers, the backlog is sent oldest first, in
  batches with a short pause between them so the link stays usable; the
  server takes timestamps up to 30 days old. A batch resent because its
  acknowledgement was lost is de-duplicated by the time-series database.

Retries back off from 2 to 30 seconds with jitter, and resume at once when the
relay channel reaches the server again. A relay also keeps probing its site
during an outage: see [Remote site](../install/remote-site.md#when-the-link-to-the-server-drops).

```sh
dumbmonit-agent --dry-run          # print the readings, send nothing
dumbmonit-agent --once             # send one batch then exit
journalctl -u dumbmonit-agent -f   # service log (systemd)
tail -f /var/log/dumbmonit-agent.log   # service log (OpenRC)
```

## Common errors

| Symptom | Likely cause |
|---|---|
| Installer says "could not reach the server" | Wrong URL or token. The configuration is written: fix `agent.yaml`, then restart the service. |
| Installer says "the encrypted agent channel … refuses the connection" | The agent port (8443) is not published or not open on the server: add `"8443:8443"` under `ports:` in `docker-compose.yml`, then `docker compose up -d`, and open the port in the firewall. See [Network ports](../install/ports.md#troubleshooting-the-agent-channel). |
| `irm https://<relay>:8443/install.ps1` or `curl` fails with *Unable to connect* / *Failed to connect* | Installing through a relay whose gateway does not accept the machine. The relay's page says whether its gateway listens and why not; see [Install agents behind the relay](../install/remote-site.md#5-install-agents-behind-the-relay). |
| Download fails with 404 | The server has no agent binaries (`DUMBMONIT_AGENT_DIR` empty). Use `--bin=PATH` with a binary you built. |
| Installer stops with "checksum mismatch" | The command was copied before a server upgrade (copy a fresh one when adding a server with the agent), or the binary received is not the one the server serves: a proxy or a cache in the way, or a tampered download. |
| Installer stops with "no expected checksum" | The command has no `--sha256` for this platform: an old command, or a macOS binary (not shipped by the server). Copy a fresh command, or pass `--sha256=<platform>-<arch>:<hex>` from the release's `.sha256`. |
| Machine never appears | The push goes to `/api/ingest` on the URL in the install command; behind a reverse proxy, make sure it is forwarded and that bodies up to 16 MB are allowed. |
| *Unreachable* although the agent runs | The token was revoked, or the pushes are rejected. Check `journalctl -u dumbmonit-agent`: the error is logged there. |
| Log says "this agent is not recognised for this machine" | The machine is bound to an agent installation whose secret this one does not have — a reinstall, or a container recreated without its state volume. Open the monitor page and click **Allow re-enrolment**; see [Re-enrolment after a reinstall](#re-enrolment-after-a-reinstall). |
| Log says "this machine was enrolled before agent binding" | A host that never bound to its agent. Click **Allow re-enrolment** on its monitor page, then restart the agent; see [Hosts that predate binding](#hosts-that-predate-binding). |
| Log says "this agent is too old to be bound to its machine" | The agent binary cannot store a binding secret. Re-run the install command on the host; if the monitor already exists, click **Allow re-enrolment** first. |
| Log says "this enrollment token has already enrolled all the machines it was allowed to" | A single-use token being reused. Create a new one, or tick *Several machines with this command* when adding the server. |
| Windows | The Windows service parts had not been exercised in the project's build image at the time of writing; report issues on GitHub. |

## Docker containers

When the agent can read the Docker socket (`docker: true`, the default, and a
user in the `docker` group or root — `usermod -aG docker dumbmonit`, then
restart the agent), every container becomes a handful of series, labelled
`container` and `image` (the `name:tag` shown by `docker ps`). If the monitor
page says "No Docker on this machine" while Docker is installed, that is the
first thing to check.

| Metric | Meaning |
|---|---|
| `container_up` | 1 running, 0 otherwise |
| `container_health` | 0 no healthcheck, 1 healthy, 2 unhealthy, 3 starting |
| `container_restart_count` | Docker's restart counter for the container |
| `container_started_seconds` | Seconds since the container last started (0 when stopped) |
| `container_image_age_seconds` | Seconds since the image was built |
| `container_update_available` | 1 when the registry has a newer image for the same tag, 0 when up to date, -1 unknown |

The update check compares the digest of the local image with the one the
registry announces for the tag (`HEAD /v2/<name>/manifests/<tag>`, anonymous
token flow on Docker Hub and GHCR). It runs in the background at most once an
hour per image and never delays the 30-second cycle; a private registry that
refuses anonymous access simply reads as -1. Disable it with
`docker_update_check: false` (`DUMBMONIT_AGENT_DOCKER_UPDATE_CHECK`).

Built-in rules: **Container stopped** (`container_up == 0` for 2 minutes),
**Container unhealthy** (`container_health == 2` for 3 minutes), **Container
restarting** (three or more restarts in 15 minutes), **Container update
available** (info, after one hour, repeated daily). The alert names the
container.

### Actions

On the monitor page, each container has two actions and two switches. Actions
travel through a **command channel**: the server queues the command, the agent
fetches it after its next batch (`GET /api/agent/commands`, same enrollment
token), runs it, and reports the outcome (`queued → running → done | failed`),
with a short log you can unfold in the interface. Commands older than ten
minutes are never executed; the agent runs one command at a time.

A queued command can be **cancelled** from the interface as long as the agent
has not picked it up. A command nobody came to fetch **expires** after ten
minutes, on the server, whether or not the agent ever polls — so a machine
whose agent is stopped never keeps a stale "Queued" forever, and never blocks
the next action on that container.

The agent tells the server, with every batch, whether it accepts commands.
When it does not — an agent older than the command channel, or installed with
`commands: false` — the monitor page says so instead of showing Restart and
Update, the API refuses the commands (`409`), and policies do not queue
anything. Reinstall the agent with the current installer to enable actions.

- **Restart** — `docker restart` for a running container, `docker start` for a
  stopped one, then a 20-second check that it runs.
- **Update now** — pulls the tag the container already uses, creates a new
  container with the same configuration (environment, mounts, ports, labels,
  networks, restart policy), stops the old one, swaps the names, starts the new
  one and waits for its healthcheck (or 20 seconds plus a running check when
  the image has none). If anything fails, the agent **rolls back**: the new
  container is removed and the old one restarted, and the command reports
  `failed` with the reason. On success the old container is removed and, when
  "prune" is on, the old image too — unless another container still uses it.

Compose-managed containers (labels `com.docker.compose.*`) are updated all the
same, but the result warns that the next `docker compose up` will recreate the
container from the compose file. Containers whose name starts with `dumbmonit`
or `dumbmonit` are refused: the monitor never updates itself.

### Policies

A per-container **policy** is evaluated by the server every minute:

- **Restart if down** — a container reporting `container_up == 0` is restarted
  automatically, at most once every ten minutes.
- **Auto-update in maintenance windows** — a container with an update available
  is updated automatically, but only while a maintenance window (silence)
  covers the monitor, at most once every six hours. Schedule one on the Alerts
  page, or silence the monitor from its page. Policies default to pruning the
  old image and to maintenance windows only.

Two places set them:

- the **Docker strip** under the monitor header: "28 containers · 27 running ·
  3 updates available · policies: 2 auto-restart, 0 auto-update", the last
  action and its status, **Manage containers** (opens the list below) and
  **Policies…**, a table of every container with the two switches and an
  "Apply to all" row — the quickest way to turn auto-restart on for a whole
  machine;
- the switches inside each row of the **Containers** section, next to the
  Restart and Update now buttons.

Every switch saves on its own (`PUT /api/targets/<id>/containers/<name>/policy`);
a failure only concerns that row and is shown next to it.

Automatic actions show in "Recent actions" as requested by `policy`.

### Safety rules

- The agent only acts when `commands: true` (the default); set it to `false`
  for a machine that must only be measured.
- The agent fetches commands itself, with its enrollment token — nothing
  connects to the machine. They expire after ten minutes and run one at a time;
  the agent never pulls a different tag than the one the container already
  uses.
- An update that does not come back healthy is rolled back to the previous
  container, and the old image is only removed once the new container runs.
- Containers named `dumbmonit*` are refused, by hand or by
  policy: the monitor never acts on its own containers. The check is made twice
  — the server refuses to queue the command, and the agent refuses to run it —
  and the agent makes it again on the name Docker reports after inspecting the
  container, so naming one by its id changes nothing. The agent also refuses to
  act on its own container, whatever it is called: it would not be there to
  finish the job or report on it.
- Compose-managed containers are updated, but the next `docker compose up`
  recreates them from the compose file: bump the tag there too.

## Plakar backups

The agent can watch [Plakar](https://plakar.io) klosets (repositories): every
ten minutes, in the background, it runs `plakar at <kloset> ls` and `info` on
each one and re-emits the last reading each cycle.

Plakar is **detected, never assumed**. At startup and then on every cycle
until it finds something, the agent looks for the `plakar` binary (on `PATH`,
or `plakar_bin`) and for klosets in the standard locations. When there is no
binary, no kloset and no trace of Plakar (`~/.cache/plakar`), the agent emits
no `backup_*` series at all, says so once at `debug` level, and the monitor
page shows no Backups panel — nothing to configure on machines without Plakar.
To skip the detection entirely:

```yaml
plakar: false                        # or DUMBMONIT_AGENT_PLAKAR=false
```

### Discovery

Nothing to configure: when `plakar_klosets` is empty, the agent finds the
klosets itself, in this order, and reads each location only once:

1. the agent's own configuration directory — `$XDG_CONFIG_HOME/plakar`, or
   `~/.config/plakar` of the account it runs under (`plakar_home` when set);
2. `/root/.config/plakar`;
3. `/home/*/.config/plakar`, alphabetically;
4. `/var/lib/plakar`, when that directory exists.

In each directory it reads `stores.yml` (or `stores.yaml`; the legacy
`plakar.yml` is accepted too) and takes every entry of the `stores` map (also
`repositories` and `klosets`) that has a `location`. Only the location is read:
passphrases and rclone secrets that sit next to it are never kept nor logged.
Each entry becomes the kloset `@<name>`, read with `plakar -configdir <dir> at
@<name>`, so a kloset created by a user is read even when the agent runs as
root. `~/.plakar` of every account is added when it exists (the default kloset
of `plakar create`). Two accounts naming different klosets the same way are told
apart as `@name` and `<user>:@name`.

The result is logged once at `info` (and again only when it changes). Two
gauges, emitted only once Plakar is detected, let the interface tell the
remaining cases apart: `backup_plakar_present` (1 when the binary runs) and
`backup_klosets_found` (number of klosets read). The monitor page then says
"Plakar is installed but no kloset was found", or lists the klosets. When
klosets exist but the binary does not run (a service `PATH` without `plakar`,
typically), they are listed as unreadable with a hint to set `plakar_bin`, and
the agent warns once.

To watch a fixed list instead, name it — discovery is then skipped:

```yaml
plakar: true                         # default: detect Plakar; false hides it entirely
plakar_bin: /usr/bin/plakar          # default: "plakar" on PATH
plakar_klosets:                      # explicit list: overrides discovery
  - /srv/backups/main
  - "@diskext"                       # a named store of the agent's account
plakar_home: /home/user              # optional: HOME (and config dir) used when running plakar
plakar_interval_secs: 600            # minimum 60
```

| Variable | Effect |
|---|---|
| `DUMBMONIT_AGENT_PLAKAR` | `true` / `false` — watch Plakar backups when detected (default `true`) |
| `DUMBMONIT_AGENT_PLAKAR_BIN` | Path of the `plakar` binary |
| `DUMBMONIT_AGENT_PLAKAR_KLOSETS` | Klosets, comma-separated (overrides discovery) |
| `DUMBMONIT_AGENT_PLAKAR_HOME` | Home directory used when running `plakar` |
| `DUMBMONIT_AGENT_PLAKAR_INTERVAL_SECS` | Seconds between two readings |
| `DUMBMONIT_AGENT_DOCKER_UPDATE_CHECK` | `true` / `false` — registry check for container updates |
| `DUMBMONIT_AGENT_COMMANDS` | `true` / `false` — accept actions from the server |

An encrypted kloset needs its passphrase: put it in the store entry
(`plakar store set <name> passphrase=…`, which is what `plakar store add` does)
or export `PLAKAR_PASSPHRASE` in the agent's service environment. Without it
the kloset reads as "Cannot be opened" (`backup_last_status = 0`), the agent
logs why once (and again when it recovers), and the rule "Plakar kloset
unreadable" warns after 30 minutes. A kloset you do not care about (an
offsite copy only reachable by hand, say) is left out with `plakar_klosets`.

The agent runs `plakar` as root, with `HOME` set to the account where the
kloset was found, `-datadir` pointing to that account's
`~/.local/share/plakar` (its plugins, rclone included) and `-cachedir` in the
agent's own cache directory (`/var/cache/dumbmonit-agent` under systemd).
Installs made before October 2026 hid `/home` from the agent
(`ProtectHome=yes`): discovery then found nothing, and the agent now warns
about it. Run the install command again to get the current unit
(`ProtectHome=read-only`).

### Metrics and rules

Metrics, labelled `kloset` and `source` (the directory that was backed up):
`backup_last_success_seconds` (age of the newest snapshot),
`backup_snapshot_count`, `backup_last_status` (1 when the newest snapshot has
no error, 0 when it has errors or the kloset cannot be opened),
`backup_size_bytes{kloset}` (storage size of the repository), plus
`backup_plakar_present` and `backup_klosets_found` described above. None of
them exists while Plakar is not detected, so the built-in rules below cannot
fire on a machine without Plakar.

Built-in rules: **Plakar backup too old** (advisory, no snapshot for more than
two days) and **Plakar backup failed** (warning). The monitor page shows one
block per kloset — age of the last backup, snapshot count, size, last status —
and one line per source, with a "Backup too old" hint past two days.

### Run a first backup

With Plakar 1.1 installed on the machine (`plakar version`), as the user who
will own the backups:

```sh
# 1. a kloset store, named so the agent finds it in ~/.config/plakar/stores.yml
plakar store add diskext /mnt/diskext/plakar passphrase=…   # or any location Plakar accepts
plakar at @diskext create                                   # add -plaintext to skip encryption

# 2. a first backup, then check it
plakar at @diskext backup /srv/photos
plakar at @diskext ls
```

`plakar at <path> create` and `plakar at <path> backup <dir>` work the same with
a plain directory instead of `@name`; `plakar create` without `at` uses
`~/.plakar`, which the agent also finds. Schedule `plakar at @diskext backup
/srv/photos` with cron or a systemd timer: the agent reports the age of the
newest snapshot, and alerts when a day goes by without one — two days for the
built-in rule.

To try it locally with an unencrypted kloset:

```sh
mkdir -p /tmp/plakar-demo-src && echo hello > /tmp/plakar-demo-src/a.txt
plakar at /tmp/plakar-demo create -plaintext
plakar at /tmp/plakar-demo backup /tmp/plakar-demo-src
plakar at /tmp/plakar-demo ls
```

then add `plakar_klosets: ["/tmp/plakar-demo"]` to `agent.yaml` (a bare path
outside a home is not discovered) and check with `dumbmonit-agent --dry-run`
that `backup_*` samples appear.

## restic and Borg backups

The agent can watch [restic](https://restic.net) and
[Borg](https://www.borgbackup.org) repositories: every ten minutes, in the
background, it opens each repository you declare and reports whether it could
be read and how old its newest snapshot is. Nothing is discovered: a
repository has no standard location and cannot be opened without its password,
so each one is listed in `agent.yaml`, with the way to get its password.

**The password never leaves the machine.** The agent hands it to `restic` or
`borg` through the environment of the child process only; it is never logged,
never sent to the server, and the series only carry the repository's name.

```yaml
restic_repos:
  - name: nas                                   # the "repo" label; default: the repository, without credentials
    repository: sftp:backup@nas.lan:/srv/restic  # passed as RESTIC_REPOSITORY, never on the command line
    password_file: /etc/dumbmonit/restic-nas.pass
    host: web-01                                # optional: only this host's snapshots (--host), for a shared repository
    args: ["-o", "sftp.command=ssh -i /etc/dumbmonit/id_backup -o UserKnownHostsFile=/etc/dumbmonit/known_hosts backup@nas.lan -s sftp"]
  - name: b2
    repository: s3:https://s3.eu-central-003.backblazeb2.com/my-bucket
    password_command: cat /etc/dumbmonit/restic-b2.pass   # or any command that prints it (RESTIC_PASSWORD_COMMAND)
    env:                                        # extra environment for this repository only
      AWS_ACCESS_KEY_ID: "…"
      AWS_SECRET_ACCESS_KEY: "…"
borg_repos:
  - name: offsite
    repository: ssh://borg@offsite.example.net/./backups   # passed as BORG_REPO
    password_file: /etc/dumbmonit/borg-offsite.pass        # read by the agent, passed as BORG_PASSPHRASE
    glob_archives: "web-01-*"                   # optional: only these archives (--glob-archives)
    env:
      BORG_RSH: "ssh -i /etc/dumbmonit/id_borg -o UserKnownHostsFile=/etc/dumbmonit/known_hosts"
restic_bin: restic                              # default: on PATH
borg_bin: borg
backup_repos_interval_secs: 600                 # minimum 60
```

Keep `agent.yaml` and the password files readable by root only
(`chmod 600`), as the installer does for `agent.yaml`. `password_command`
maps to `RESTIC_PASSWORD_COMMAND` or `BORG_PASSCOMMAND`. Anything the tools
read from their environment can go under `env` (`RESTIC_PASSWORD`,
`BORG_PASSPHRASE`, cloud keys, `BORG_RSH`…), and the agent's own service
environment is passed through as well.

What the agent runs, read-only in the strictest sense:

- `restic snapshots --json --latest 1 --no-lock --no-cache`: no lock is
  written, so a read-only or append-only repository can be watched, and a
  `prune` holding the exclusive lock does not make the repository look down;
  no cache either, since the installed service cannot write to `/root`.
- `borg --bypass-lock list --json --last 1`: without `--bypass-lock`, the
  reading would fail for the whole duration of every `borg create`, which holds
  the exclusive lock. Borg writes a small security record under
  `~/.config/borg`; when that home is not writable (the installed service runs
  with `ProtectHome=yes`), the agent points `BORG_BASE_DIR` to its private
  `/tmp` instead, unless you set `BORG_BASE_DIR` yourself. A repository in
  `keyfile` mode then needs `BORG_KEY_FILE` in its `env`.

Because the service runs with `ProtectHome=yes`, keep what the tools need
outside the home directories: password files, SSH keys and `known_hosts` under
`/etc/dumbmonit/`, as in the example, and local repositories under `/srv`,
`/mnt` or `/var` rather than `/home`. The readings run one after the other,
inside the memory limit of the service (128 MiB with the agent itself).

Metrics, labelled `tool` (`restic` or `borg`) and `repo`:
`agent_backup_repo_reachable` (1 when the last reading succeeded, 0 otherwise:
repository unreachable, password refused, binary missing — the agent logs the
reason once, and again when it changes), `agent_backup_repo_last_snapshot_age_seconds`
(age of the newest snapshot, absent while the repository is empty), and
`agent_backup_repo_last_snapshot_bytes` (bytes the newest restic snapshot
processed, restic 0.17 and later). With `--latest 1`, restic returns the
newest snapshot of each host and path set; the newest of them all is kept, so
set `host` on a repository shared by several machines.

Built-in rules: **restic/Borg backup too old** (no snapshot for more than 48
hours) and **restic/Borg repository unreachable** (for 30 minutes). The monitor
page shows a Backup repositories panel, one line per repository.

To check a declaration, run the agent once in the foreground and look for the
`agent_backup_repo_*` samples:

```sh
sudo dumbmonit-agent --config /etc/dumbmonit/agent.yaml --dry-run
```

## WireGuard tunnels

On a machine that runs WireGuard, the agent reads every interface and every
peer with `wg show all dump`, at each cycle. Nothing to configure: without the
`wg` command (wireguard-tools) or without an interface, no series is emitted
and no panel shown. `wg` needs root (`CAP_NET_ADMIN`); the installed service
has it, an agent started by hand under your own account logs the refusal once
and reports nothing.

The dump also holds the interface's private key and each peer's preshared key:
the agent skips both fields without ever copying them.

Per peer, labelled `interface`, `peer` (its public key) and `allowed_ips`:
`agent_wireguard_peer_handshake_age_seconds` (seconds since the latest
handshake), `agent_wireguard_peer_has_handshake` (0 while the peer has never
completed one), `agent_wireguard_peer_keepalive_seconds` (its persistent
keepalive, 0 when off), and the counters `agent_wireguard_peer_rx_bytes` and
`agent_wireguard_peer_tx_bytes`; per interface,
`agent_wireguard_interface_peers`. For a peer that has never completed a
handshake, the age counts from the moment the agent first saw it: a tunnel
that never came up is silent too, and is reported as such.

WireGuard has no peer names. Give yours in `agent.yaml`, by public key, and
they become the `name` label:

```yaml
wireguard: true                     # default; false stops even looking
wireguard_bin: wg                   # default: on PATH
wireguard_peer_names:
  "zonmO992nrIL4FgJ3B/wccmu/SBkoX2kDhSYr8KpgRU=": office-gateway
  "UsKpqhrXNlYy/+rh2DLAOOEqesn8L8okEwNNorZ09lQ=": laptop
```

The built-in rule **WireGuard peer silent** fires when a peer **with a
persistent keepalive** has not completed a handshake for more than 15
minutes. While a tunnel is up, WireGuard renews its handshake every two
minutes, and a keepalive keeps it up even without traffic; a peer without
keepalive (a phone, a laptop) may idle for days with nothing broken, so it is
left out. Set `PersistentKeepalive = 25` on the tunnels that must stay up
(site-to-site links, remote gateways). N is the rule's threshold: change it in
**Alerts → Rules**, or remove the `and on (…)` part of its query to watch
every peer. The monitor page shows a WireGuard panel with each peer, the time
since its last handshake, its traffic and its keepalive.

## IPsec tunnels

On a machine running strongSwan, the agent reads every configured tunnel with
two read-only commands: `swanctl --list-conns`, for the CHILD_SAs declared in
`swanctl.conf` (or `ipsec.conf` through `swanctl --load-all`, strongSwan's own
compatibility layer — the agent does not care which wrote the configuration),
and `swanctl --list-sas`, for the ones actually installed. Nothing to
configure: without the `swanctl` command or without a configured connection, no
series is emitted and no panel shown. The agent never sends `--initiate`,
`--terminate` or any other command that would change a tunnel's state; it only
reads what `swanctl` already shows on the command line.

Reading both commands, rather than only the active one, is what lets a tunnel
that has **never** come up be reported as down instead of invisible: a CHILD_SA
declared in the configuration but absent from `--list-sas` counts as down from
the first cycle.

Per tunnel, labelled `connection` (the IKE_SA's name) and `tunnel` (the
CHILD_SA's name): `agent_ipsec_tunnel_up` (1 installed, 0 otherwise), and, only
while up, the counters `agent_ipsec_tunnel_bytes_in` / `agent_ipsec_tunnel_bytes_out`
and `agent_ipsec_tunnel_rekey_seconds` (time left before the next rekey).

```yaml
ipsec: true                # default; false stops even looking
ipsec_bin: swanctl          # default: on PATH
```

The built-in rule **IPsec tunnel down** fires when a configured tunnel has no
installed CHILD_SA for ten minutes. The monitor page shows an IPsec panel with
each tunnel, up or down, its traffic and the time to its next rekey.

## Internet speed test

Off by default: unlike everything else the agent measures, this test
**consumes bandwidth** — and, on a metered or capped connection, money — every
time it runs. Turning it on needs both `speedtest: true` and a download
address; without the address, nothing runs even if `speedtest` is `true`.

**No server is chosen for you.** DumbMonit does not ship a default endpoint and
never contacts a third party unless you name one: you decide whose server your
line is measured against, and who sees the agent's address while it runs.

The test is plain HTTP, read-only on the far end: a `GET` on
`speedtest_download_url`, read chunk by chunk and stopped as soon as
`speedtest_download_bytes_cap` bytes have been read (default 50 MB,
whichever ends first), gives the download rate; a `POST` of
`speedtest_upload_bytes` bytes (default 10 MB) to `speedtest_upload_url`, if
set, gives the upload rate; a handful of `HEAD` requests on the download
address give the latency (the smallest round trip) and the jitter (the spread
between the smallest and the largest). A server that refuses `HEAD` simply
leaves latency and jitter unmeasured — the rest of the test does not depend on
it.

This works against a self-hosted [LibreSpeed](https://github.com/librespeed/speedtest)
backend (`backend/garbage.php?ckSize=N` for download, `backend/empty.php` for
upload), against [Cloudflare's speed test endpoints](https://speed.cloudflare.com/)
(`https://speed.cloudflare.com/__down?bytes=N` and
`https://speed.cloudflare.com/__up`, which anyone may call without an
account), or against any plain HTTP file and upload endpoint of your own —
there is no vendor-specific protocol to implement, and no new dependency
beyond the HTTP client the agent already uses.

```yaml
speedtest: false                    # default: opt-in, this test uses bandwidth
speedtest_download_url: https://speed.cloudflare.com/__down?bytes=50000000
speedtest_upload_url: https://speed.cloudflare.com/__up
speedtest_download_bytes_cap: 50000000   # default; read at most this many bytes
speedtest_upload_bytes: 10000000         # default; sent in one block
speedtest_interval_secs: 21600           # default: 6 hours, minimum 300
speedtest_min_download_mbps: 50          # optional: arms "Internet download rate low"
speedtest_min_upload_mbps: 10            # optional: arms "Internet upload rate low"
speedtest_max_latency_ms: 80             # optional: arms "Internet latency high"
```

The test runs in the background, at most once per `speedtest_interval_secs`
(default 6 hours, never less than 300 seconds: a smaller value stops the agent
at start-up); one test also runs a few seconds after each agent start;
the collection cycle only reads its last result, exactly like the restic/Borg
and Plakar readings. `agent_speedtest_ok` is 0 when the download itself failed
(unreachable address, timeout, HTTP error) — the only failure that stops the
test from measuring anything at all.

The three threshold options are deliberately optional: without
`speedtest_min_download_mbps`, no one at DumbMonit knows what "slow" means for
your line, so **Internet download rate low**, **Internet upload rate low** and
**Internet latency high** stay silent until you set the one that applies.
Each threshold is published as its own series
(`agent_speedtest_download_min_bytes_per_second`, and so on), which is what
the built-in rules compare the measurement against; change the threshold in
`agent.yaml`, not in **Alerts → Rules**. The monitor page shows a speed test
panel with the last download and upload rate, latency, jitter and how long ago
the test ran.

## TLS certificates (Certbot / Let's Encrypt)

The agent does not read `/etc/letsencrypt` directly. Every certificate
Certbot renews is served somewhere — a web server, a mail server, a reverse
proxy — and that is where DumbMonit reads it: add a
[TLS certificate](services.md#tls) monitor (or a
[Website or web API](services.md#http) one, for a site already watched that
way) pointed at the port the certificate is actually presented on. It reads
the live certificate, not a file on disk, so it also catches a renewal that
succeeded in `/etc/letsencrypt` but was never picked up by the service (a
reverse proxy that needs a reload to see the new file is the usual case, and
exactly the gap that matters).

Reading `/etc/letsencrypt/live/*/cert.pem`, the renewal configuration and the
Certbot log from the agent was considered and set aside: it would duplicate
the expiry date the TLS monitor already reports, while adding a second,
host-local path to the same information — one more thing to keep in sync
after a certificate is moved or a domain renamed. A host where Certbot runs
but serves nothing DumbMonit can reach directly (an internal CA step, a DNS
validation hook) is the one case this leaves uncovered; it is also the case
where a TLS monitor could not help either, since nothing on that host speaks
TLS to probe.

## The installation in short

1. In DumbMonit, add a monitor and pick Server with the agent, then choose how the machine reaches the server: directly, or through the relay of a remote site behind a firewall.
2. An enrollment token (its secret starts with dmon_; the token is listed as tok_… afterwards) is shown once, with the install command ready to copy for Linux/macOS, Windows and Docker.
3. Run that install command on the machine, with elevated rights (sudo on Linux and macOS, an elevated PowerShell on Windows).
4. The page waits for the first report (a few seconds), then lets you name the machine, file it in a folder and place it at a site, on the spot.
5. Optional, for Docker: if the agent runs under a dedicated user, add that user to the "docker" group and restart the agent.\nusermod -aG docker dumbmonit
6. For a fleet (a playbook, a machine image), tick Several machines with this command; a whole Windows domain goes through the Active Directory kit, offered on the same page.
