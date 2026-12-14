# Linux host (node_exporter)

CPU, memory, filesystems, disks and network of a host running Prometheus
[node_exporter](https://github.com/prometheus/node_exporter), without an agent.
Only a curated subset of its families is kept, not its ~1,000 series. For any
other exporter, use the generic [Prometheus](prometheus.md) monitor.

## Network ports to open

From the DumbMonit server (or its relay agent) to the host:

| Port | Protocol | Purpose |
|---|---|---|
| 9100 | TCP | node_exporter `/metrics` |

## Set it up

1. Run node_exporter on the host, for example in Docker:
   `docker run -d --net=host --pid=host -v /:/host:ro,rslave quay.io/prometheus/node-exporter --path.rootfs=/host`
2. Allow DumbMonit to reach port 9100 through the host's firewall.
3. Check from the DumbMonit host: `curl http://192.168.1.20:9100/metrics`
4. Add a monitor of type **Linux host (node_exporter)**. When node_exporter runs
   with basic authentication (`--web.config.file`), give the user name and
   password.

node_exporter answers anyone who reaches port 9100: restrict it to your
monitoring network.

## What it watches

All metrics are prefixed `dumbmonit_node_exporter_`: `cpu_seconds_total`,
`load1`, `load5`, `load15`, `memory_total_bytes`, `memory_available_bytes`,
`swap_total_bytes`, `swap_free_bytes`, `filesystem_size_bytes`,
`filesystem_avail_bytes`, `filesystem_readonly`, `disk_read_bytes_total`,
`disk_written_bytes_total`, `network_receive_bytes_total`,
`network_transmit_bytes_total`, `boot_time_seconds` and `uname_info` (labels
`release`, `machine`). Pseudo-filesystems, container layers and virtual
interfaces are left out.

## Alert rules

Built-in rules, under the uid `node_exporter_<name>`. Their limits are options
of each monitor.

| Rule | Fires when |
|---|---|
| `filesystem_full` | a filesystem stays above the **Filesystem alert** limit (90 % by default) for 15 minutes |
| `memory_low` | memory used stays above the **Memory alert** limit (90 % by default) for 15 minutes |
