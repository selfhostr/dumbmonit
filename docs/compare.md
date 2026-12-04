# DumbMonit compared

DumbMonit is a monitoring tool for homelabs and small teams: one container, a
web interface to configure everything, built-in alert rules, and about 120
monitor types. It does not try to be everything. This page says what it does,
what it leaves out, and when another tool is the better choice.

The other tools are described from their public documentation as of November
2026 and may have changed since; check their own pages before deciding.

## What DumbMonit does not do

- **No APM or distributed tracing.** It receives OpenTelemetry metrics (see
  [OTLP](devices/otlp.md)), not traces or application profiling.
- **No free-form dashboard builder.** You get the overview, the metrics explorer,
  per-monitor graphs and [small dashboards](using/dashboards.md) with five kinds of
  widget, not a canvas of panels with transformations and variables. If your team
  lives in custom dashboards, use Grafana (it can read DumbMonit's VictoriaMetrics).
- **No per-second metrics.** Checks run at an interval (60 s by default, 10 s at
  the least).
- **No active/active cluster.** One server runs the checks and the alerting. A
  built-in active/standby pair, PostgreSQL and an external VictoriaMetrics are
  available; see [High availability](install/high-availability.md) for what is
  and is not covered.
- **No user-defined discovery rules.** Agents, SNMP profiles and integrations find
  their own interfaces, disks, containers and services, and a
  [network scan](using/discovery.md) finds devices, but there is no equivalent of
  Zabbix low-level discovery rules or host prototypes that create monitors for you.
- **No event correlation engine.** Alerts are grouped per host and held back behind
  a failed parent; there are no correlation rules across hosts or time windows.
- **No drawn network maps.** The [topology map](using/topology.md) is laid out from
  parents, relays, hypervisors and LLDP/CDP; you cannot draw your own on a
  background image.
- **Network flows are a beta**, built for "what is eating the uplink right now",
  not long-term traffic accounting: see the [limits](devices/flows.md#limits).

## What it does include

Items that are sometimes assumed to be missing:

- [Browser scenarios](monitors/browser.md) in a real Chromium (a separate sidecar
  container), next to multi-step [HTTP scenarios](devices/http-scenario.md).
- [IPMI](devices/ipmi.md) and Redfish for server hardware.
- [NetFlow v5/v9, IPFIX and sFlow](devices/flows.md) (beta): top talkers, ports and
  conversations per device.
- SNMP traps and syslog, received by the server ([logs](using/logs.md)).
- [Custom checks](devices/custom-scripts.md): your scripts or any Nagios plugin on
  a host with the agent.
- [PostgreSQL](install/postgresql.md) instead of the SQLite file, optionally.
- Imports: [Zabbix and snmp_exporter templates](integrations/template-import.md),
  [LibreNMS definitions](integrations/librenms-import.md),
  [Telegraf](integrations/telegraf.md) output, Prometheus exporters, and monitors from
  Uptime Kuma, UptimeRobot, Gatus and Healthchecks.io ([imports](using/imports.md)).
- [Community packs](packs/index.md) from a [registry](packs/registry.md).
- [On-call schedules and escalation](alerting/oncall.md), [SLOs](using/slos.md) and
  SLA reports, public status pages, an MCP server, OIDC, SAML, LDAP and SCIM, all
  in the MIT edition: there is no paid one.

## Side by side

| | What it is best at | Where DumbMonit differs |
|---|---|---|
| **Zabbix** | Large, template-driven monitoring: a huge template library, custom items and preprocessing, nested low-level discovery, event correlation (8.0), dashboards, maps, proxy groups, decades of production use. | DumbMonit installs in one container and works with little configuration, and imports [Zabbix templates](integrations/template-import.md) (SNMP and HTTP items, simple triggers). It has no equivalent of Zabbix's template ecosystem, user-written discovery rules, dashboards or event correlation. |
| **Checkmk** | Agent-based infrastructure monitoring with automatic service discovery, hardware and software inventory and a large plugin catalogue. The free Community edition targets about 100 hosts; PDF/SLA reports, SAML and automated agent rollouts are in the paid editions. | Comparable ground (agents, SNMP, alerting, notification rules). DumbMonit has no paid edition: SLA reports, SAML and agent self-update are included. Checkmk has a much larger plugin catalogue, a hardware/software inventory and proven distributed setups. |
| **Netdata** | Per-second metrics and instant dashboards on each machine, anomaly detection on every metric, a very large set of collectors and stock alerts. | DumbMonit checks at an interval, stores history centrally and adds what Netdata does not focus on: alert dependencies, status pages, on-call, SLA reports, hypervisor and NAS integrations. Netdata's agent is GPLv3 with a closed-source UI and paid Cloud tiers; DumbMonit is MIT. |
| **Prometheus + Grafana** | Maximum flexibility: PromQL, any exporter, any dashboard, Alertmanager routing. | You assemble and maintain several components there. DumbMonit is one container with the UI, rules and notification channels built in, and it can [scrape Prometheus exporters](devices/prometheus.md) itself. Pick Prometheus if you want to write queries and dashboards for everything. |
| **Uptime Kuma** | Simple uptime checks and status pages, very easy to start, a large community and many notification services. | DumbMonit covers the same checks and [status pages](using/status-pages.md) and adds agents, SNMP, hypervisors, logs, topology and alert logic (dependencies, maintenance, forecasts). If you only need uptime checks, Uptime Kuma is lighter. Its monitors can be [imported](using/imports.md). |
| **Beszel** | A lightweight hub and agents for server and Docker stats, including GPU, S.M.A.R.T. and ZFS. | DumbMonit's agent covers servers, containers, S.M.A.R.T. and ZFS too (not GPUs), plus network devices, applications and website checks. Beszel is smaller and has a narrower scope. |
| **Gatus** | Status page and endpoint checks defined entirely in YAML, with an expressive condition language. | DumbMonit can also be configured from [files](using/config-files.md) and imports Gatus endpoints, but is UI-first. |
| **LibreNMS** | Network monitoring with automatic discovery, a very large SNMP device library, BGP/OSPF, billing and weathermaps. | DumbMonit ships a [large set of SNMP profiles](devices/snmp.md) with automatic detection and can [convert LibreNMS definitions](integrations/librenms-import.md), but LibreNMS is the more established tool for network-only estates. |
| **PRTG** | A commercial all-in-one Windows-based monitoring product with sensors and maps. | DumbMonit is free and open source (MIT), runs in a Linux container, and has no sensor-based licensing. PRTG offers a vendor-supported, sensor-licensed model. |

## When to pick something else

- You need **traces, profiling or application performance** monitoring: use an
  APM stack.
- You want to **design your own dashboards** over any metric: Grafana, with
  DumbMonit or Prometheus as a source.
- You monitor **thousands of devices** with custom templates and a dedicated
  team, or need distributed pollers: Zabbix or Checkmk are built for that.
- You want **per-second detail** on every host: Netdata.
- You need **long-term traffic accounting** (billing, 95th percentile): a NetFlow
  collector or LibreNMS.
- You need **active/active high availability** for the monitoring itself.

If none of that applies, and you want something you can run in a minute and keep
open all day, [start here](install/quickstart.md).
