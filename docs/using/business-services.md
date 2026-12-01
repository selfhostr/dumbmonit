# Business services

A business service is what your users rely on, seen as one thing: **Mail**,
**Billing**, **Customer portal**. It is made of **components**, which are
monitors or other business services, and its state is worked out from theirs by
a rule you choose. When the service is down, the page tells you which component
is at fault and why.

Business services live under **Status → Services**. Everyone can read them;
administrators (and custom roles with the *Edit monitors* permission) create,
edit and delete them. Accounts restricted by [teams](teams.md) do not see this
page: a service gathers monitors from every team.

## Create a service

**New service**, then:

| Field | What it does |
| --- | --- |
| **Name** | Unique. It is also the name of the service's monitor. |
| **Description** | Free text, shown when the row is open. |
| **Folder** | The folder of the service's monitor in the monitor list. Optional. |
| **Rule** | How the components' states become the service's: see below. |
| **Alert when down** | On by default. Off, the service is still computed and recorded but raises no *Service down* alert. |
| **Components** | Monitors, or other business services, picked from a searchable list. A service that would contain itself, directly or through another service, is not offered. |

## Rules

A component is **healthy** (it answers), **degraded** (it answers but an alert
is active on it), **down** (unreachable, failing its check, or a *Monitor
unreachable* or *Service down* alert is firing) or **unknown** (never checked
yet, or a configuration error: that is not an outage). Paused monitors and
unknown components are left out of the calculation; a service with nothing left
to evaluate is unknown.

| Rule | The service is… |
| --- | --- |
| **All** | down as soon as one component is down, healthy otherwise. A warning on a component does not count. |
| **At least N** | down when fewer than N components are healthy; degraded when N or more are healthy but some are down or degraded (the redundancy is worn); healthy otherwise. *Two nodes out of three* is `at least 2`. |
| **Worst** | in the worst state of its components: down if one is down, else degraded if one is degraded, else healthy. |

Services nest, up to 8 levels deep: *Shop* can contain *Storage*, which contains
the database nodes. The tree under each row shows every level with its state
and, for what is not healthy, the cause, from the service down to the monitor
that fails.

## Where the state is kept

The state is recomputed every 30 seconds and when you save a service.
Every **change of state** is recorded with its cause (the last 200 per service)
and listed under *Latest changes* when the row is open.

## Use it like a monitor

Each service is also a monitor of type `business`. It writes
`dumbmonit_probe_success` (1 when healthy or degraded, 0 when down) like an
HTTP check, plus `dumbmonit_business_state` (0 healthy, 1 degraded, 2 down) and
the number of components and healthy components. So, with nothing more to
configure, you can:

- pick it in an [**SLO**](slos.md) and follow its error budget;
- pick it in an [**SLA report**](reports.md);
- list it on a [**status page**](status-pages.md): visitors see *Mail*, not the
  servers behind it.

A degraded service counts as available in all three: only *down* spends the
error budget.

## Alerts

When the service goes down, the built-in rule **Service down** fires for it,
like for any availability monitor, with the cause as its detail. Notification
channels, silences and maintenance windows apply as usual. **Alert when down**
off switches that rule off for this service only (the per-monitor exclusion
shown on the monitor's alert rules).

## Backups and API

To change a service, use **Edit** under Status, Services, or **Settings** in
the menu of its monitor: both open the service's own form (components and
rule), not the generic monitor form. A business monitor cannot be duplicated
like other monitors; create a new service instead.

Services and their components are part of [backups](../install/backup.md)
(section `business_services`; the service's monitor travels with the
monitors). They stay out of [configuration files](config-files.md): an
export leaves them out, applying a file never prunes them, and a file that
declares a monitor of type `business` is refused. Creating, editing and
deleting a service is recorded in the audit log (`business_service.created`,
`.updated`, `.deleted`). The REST API is under `/api/business-services`, see the
[API reference](../reference/api.md).
