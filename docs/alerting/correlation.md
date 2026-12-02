# Event correlation

[Dependency suppression](index.md#dependency-suppression) knows that a switch
going down explains the monitors behind it, because you declared the parent.
Some causes do not follow the topology: a UPS switching to battery two minutes
before half a rack starts complaining, a storage pool filling up and taking the
HTTP checks of the virtual machines it holds with it, a service restart that
trips three checks on the same host.

A **correlation rule** says it in one sentence: *when an alert matching the
cause and alerts matching the symptoms start less than N minutes apart on the
same device, site or tag value, it is one incident.* The cause notifies as
usual; the symptoms are suppressed and say nothing while the cause lasts.

## Where

**Alerts → Rules**, under the list of rules: the *Correlation* panel lists the
rules, and **Add a correlation** opens the form. Administrators and accounts
whose role has *Manage monitors* can edit them; everyone else reads them.
Team-restricted accounts do not see the panel.

## A rule

| Field | Meaning |
|---|---|
| Name | Unique. Shown in the list. |
| Cause | The alerts that explain the incident. |
| Symptoms | The alerts they explain. |
| On the same | **Device**, **Site** or **Tag value** (with the tag name, for example `rack`). |
| Window | Largest gap, in minutes, between the start of the cause and the start of a symptom, either way round (1 minute to 24 hours). |
| Hold symptoms | Seconds a symptom that fires before its cause waits before notifying (0 to 600, 0 by default). See [Holding a symptom](#holding-a-symptom). |
| On | A rule that is off does nothing; it stays in the list. |

The cause and the symptoms are written with the same conditions as the
[routing filter of a channel](notifications.md): a **rule** (its id, such as
`host_down`), a **device kind** (`proxmox`, `synology`…) or a **tag** of the
device (`role=storage`), each either required (*Only*) or excluded (*Except*).
Conditions on the same field read as OR, different fields as AND, and
exclusions always win. Each side needs at least one required condition: a
filter made only of exclusions would match every alert of the instance.

**Site** is the `site` tag of the device (case and surrounding spaces do not
matter). A device without one is grouped with the other devices polled by the
same relay agent. A device with neither is never correlated on a site.

The window works both ways because a symptom often starts first: an HTTP check
fails in thirty seconds, while *Monitor unreachable* waits three minutes
without data. Count the hold (`for`) of the slower rule in the window.

### Examples

- *Power cut*: cause `ups_on_battery`, symptoms `host_down` and `service_down`,
  same site, 5 minutes.
- *Storage full*: cause `disk_almost_full` with the tag `role=storage`,
  symptoms `service_down` and `service_slow`, same tag value `cluster`,
  10 minutes.
- *One alert per host*: cause and symptoms both "rule `cpu_high`,
  `service_slow`, `service_down`", same device, 5 minutes. When the cause and the symptoms
  overlap, the alert that started first is the cause and speaks for the others.

## What happens

At every evaluation, after dependency suppression and before maintenance
windows:

1. Every pending or firing alert that has a device takes part.
2. For each symptom, the oldest matching cause in the window and in the same
   scope is chosen.
3. The symptom gets `effective_phase: suppressed`, with `suppressed_by` naming
   the device of the cause and `correlated_to` the fingerprint of the cause
   (`correlation_id` names the rule). Its `phase` stays `firing` underneath,
   like any suppressed alert, so it is not announced again later as if it had
   just started.
4. Its transitions are recorded in the history with the reason
   `correlated: symptom of …`.

In the *Now* list, a symptom says which alert it belongs to, and the cause
lists its symptoms.

Everything is recomputed at each evaluation from the start time of each alert,
which does not move while the alert lasts: the same set of alerts always gives
the same incident. When the cause resolves, the symptoms still active become
ordinary alerts again and are notified: a symptom that outlives its cause was
not only a symptom.

### The rules that keep someone informed

- An alert already suppressed by a parent keeps that explanation; it is never
  attached to a correlation cause.
- A cause is never itself a symptom, and a symptom is never a cause: there are
  no chains and no loops, so every incident keeps one alert that speaks.
- When two rules could attach the same alert, the older rule (lower id) wins.
- An alert still learning its baseline cannot be a cause: it will not notify,
  so its symptoms would be announced by nobody.
- A cause that is only *building up* (pending) already holds its symptoms back,
  which is usually what you want while *Monitor unreachable* confirms. If the
  cause never fires, the symptoms are released as soon as it clears.
- With clients (MSP mode), a cause and its symptoms belong to the same client.

A symptom that was already announced before its cause appeared stays
announced; correlation stops its reminders and escalations from then on.

### Holding a symptom

Without a hold, a symptom that fires before its cause is announced at once,
then goes quiet when the cause appears: one message too many. Set **Hold
symptoms** to make such a symptom wait: it fires without notifying
(`effective_phase: suppressed`, `correlation_id` set, no `correlated_to`; the
*Now* list says it is waiting for its cause, and the history records
`correlated: held while waiting for its cause`).

- If the cause arrives within the hold, the symptom joins its incident and
  stays silent for as long as the cause lasts.
- If it does not, the symptom is announced when the hold ends, as an ordinary
  alert.

The hold counts from the moment the symptom fires and never exceeds ten
minutes. It never delays an alert no correlation rule names as a symptom, an
alert the same rule could also name as the cause, an alert without a value
for the rule's scope (no `site` or tag), or an alert already announced.

Creating, editing and deleting a correlation rule is recorded in the audit
log (`alert_correlation.created`, `.updated`, `.deleted`).

[Testing a rule on history](rules.md) replays one rule on its own: it does not
simulate dependencies, correlation or maintenance windows.

## API

| Method | Route | |
|---|---|---|
| `GET` | `/api/alerts/correlations` | Every rule, oldest first. |
| `POST` | `/api/alerts/correlations` | Create one. |
| `PUT` | `/api/alerts/correlations/{id}` | Replace one. |
| `DELETE` | `/api/alerts/correlations/{id}` | Delete one. |

```json
{
  "name": "Power cut",
  "enabled": true,
  "cause": { "include": [{ "field": "rule", "value": "ups_on_battery" }] },
  "symptom": {
    "include": [
      { "field": "rule", "value": "host_down" },
      { "field": "rule", "value": "service_down" }
    ],
    "exclude": [{ "field": "tag", "key": "role", "value": "lab" }]
  },
  "scope": { "kind": "site" },
  "window_secs": 300
}
```

`scope` is `{"kind": "device"}`, `{"kind": "site"}` or
`{"kind": "tag", "key": "rack"}`. Correlation rules are part of the
[configuration backup](../install/backup.md) (section `alert_correlations`).
