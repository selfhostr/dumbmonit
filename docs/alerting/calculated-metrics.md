# Calculated metrics and guided conditions

Two ways to alert on something no collector measures directly, without writing
MetricsQL by hand. Both produce what already exists: a calculated metric is a
MetricsQL expression, and a guided condition is a regular threshold rule. Expert
mode stays: you can always edit the query yourself.

## Calculated metrics

A calculated metric is defined once from existing metrics, then cited by name in
an alert rule, a chart query or a rule backtest. Nothing is stored or collected:
the definition is translated to MetricsQL and VictoriaMetrics evaluates it where
the name appears.

| Kind | What it computes | MetricsQL |
|---|---|---|
| Ratio | `numerator / denominator`, optionally in percent. Series are matched on all their labels, or on the labels listed in `on`. | `100 * a / b` |
| Sum | Several metrics added one series at a time, or, with `group_by`, the per-group totals (an empty list gives one total). | `a + b`, `sum by (target) (a) + sum by (target) (b)` |
| Change | The change over a window: `increase` for a counter, `delta` for a gauge. | `increase(m[1h])` |
| Average | The average, minimum, maximum or sum over a window. | `avg_over_time(m[1d])` |

Inputs are plain selectors (`dumbmonit_mem_used_bytes` or
`dumbmonit_disk_used_percent{mount="/"}`), never expressions, and cannot be
another calculated metric. Windows run from 60 seconds to 14 days. Up to 200
definitions.

The metric is named `dumbmonit_calc_<name>` (the name is lowercase letters,
digits and underscores). Use it like any metric:

```
dumbmonit_calc_memory_used_percent > 90
max_over_time(dumbmonit_calc_memory_used_percent{target="12"}[10m])
```

A label filter after the name is added to every input of the definition, and a
range after it (`[10m]`) becomes a subquery. A name that no definition has stays
as it is and returns no series. Renaming or deleting a definition breaks the
rules that cite it.

```bash
curl -sk -X POST https://dumbmonit.example:8080/api/calculated-metrics \
  -H "Authorization: Bearer $DUMBMONIT_TOKEN" -H "Content-Type: application/json" \
  -d '{"name": "memory_used_percent", "unit": "%",
       "calculation": {"kind": "ratio", "numerator": "dumbmonit_mem_used_bytes",
                       "denominator": "dumbmonit_mem_total_bytes", "percent": true}}'
```

`POST /api/calculated-metrics/preview` shows the expression and the values it
gives now before you save. Definitions are part of backups (`calculated_metrics`).
Pack authors can compute ratios, sums and differences at poll time with
[`derive`](../packs/format.md#derive).

## Guided conditions

The rule editor can build a condition from a few sentences instead of a query:

| Condition | Fires when |
|---|---|
| Above / below (`threshold`) | The metric is above, below or equal to a value, and stays so for the hold duration. |
| No data (`no_data`) | A series that was reporting has sent nothing for the window. It remembers series for 7 days, or twice the window when that is longer. |
| Changed (`changed`) | The value changed at least N times (1 by default) over the window: a version, a state, a mode. |
| Occurrences (`count`) | The metric met a comparison at least N times over the window. It is counted once per minute, so "5 occurrences in 30 minutes" means five minutes out of thirty. |
| All of / any of (`all`, `any`) | Every condition (AND), or at least one (OR), holds for the same monitor. Up to 10 conditions, nested two levels. |

The server turns the condition into the query, operator, threshold and hold
duration of an ordinary rule, and keeps the condition with the rule so the
editor reopens it in guided mode. Editing the query by hand switches the rule
back to expert mode. Combined conditions are matched on the `target` label, so
"disk full AND service down" means the same monitor. Inside a combination, a
hold duration becomes part of the query (`min_over_time(m[5m]) > 90`), because
the rule's own hold can serve only one condition. A guided condition applies to
threshold rules, not to anomaly, forecast, drift, log or error-budget rules.

In the editor, **Add a group** adds conditions that are combined among
themselves first, like parentheses: "disk full AND (service down OR no data)".
The rule joins its lines with AND or OR, and each group joins its own
conditions with AND or OR. That is exactly the nesting the server accepts, so
every guided condition reopens in guided mode, nested ones included.

`POST /api/alerts/conditions/preview` returns the rule a condition produces and
the series that breach now. `POST /api/alerts/rules` accepts the same
`condition` instead of `query`; the response carries it back in `condition`.

```bash
curl -sk -X POST https://dumbmonit.example:8080/api/alerts/rules \
  -H "Authorization: Bearer $DUMBMONIT_TOKEN" -H "Content-Type: application/json" \
  -d '{"name": "Backup job silent", "severity": "warning",
       "condition": {"type": "no_data", "metric": "dumbmonit_backup_last_success_timestamp_seconds",
                     "window_secs": 90000}}'
```

Creating and editing definitions and rules needs the admin role, or a custom
role with the *Manage monitors* permission.
