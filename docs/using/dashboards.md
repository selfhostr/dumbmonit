# Dashboards and metrics explorer

A **dashboard** puts the charts and figures you check every day on one page. It
is deliberately small: a 12-column grid and a few kinds of widget, built from the
metrics DumbMonit already stores. There are no panel plugins, variables or
transformations; if you need those, point Grafana at DumbMonit's
VictoriaMetrics.

Open **Dashboards** from the foot of the side rail, or from the command palette
(`Ctrl+K`, type "dashboards") on a phone.

## Widgets

| Widget | What it shows | Settings |
|---|---|---|
| **Chart** | One to four MetricsQL queries over the dashboard's time range, on the same charts as the monitor pages. A query that returns several series draws each of them (twelve lines at most). | The queries, a legend for each, the unit. |
| **Value** | One number: the first series of the query right now, with a *Normal*, *Warning* or *Critical* plate when thresholds are set. | The query (use an aggregation such as `avg(…)` for one value), the unit, whether a high or a low value is bad, the warning and critical thresholds. |
| **Folder** | The monitors of one folder, subfolders included, worst first, with one line that sums them up. Each row opens the monitor. | The folder, or all monitors. |
| **Top list** | The highest (or lowest) series of a query right now, as sorted bars. The server runs `topk` or `bottomk`, so only the rows shown are sent. | The query, the unit, the number of rows (1 to 20), the order. |
| **Map** | The [locations](world-map.md) and the state of their monitors, one pin each. | None. |

The **panels of the Overview** are widgets too, the same as on the Overview page and without
settings besides their title: **Status line** (the pigeon and its sentence), **Key figures**
(monitors up, availability, open problems), **Act now** (the problems in progress, with
acknowledge, snooze and mute), **Coming up** (maintenance windows, expiries, late backups,
disk forecasts), **Fleet by site**, **Services** and **Recent events**. They are filled with
the viewer's own access: an account limited by teams or clients sees only its monitors in them.

Queries are MetricsQL, with the same completion as the
[metrics explorer](#metrics-explorer): `Ctrl+Space` lists metric names, label
names inside `{…}` and label values. Monitors are named rather than numbered in
legends and lists.

## Build and arrange

1. Select **New dashboard**, give it a name: it opens empty, in edit mode.
2. Pick a widget kind under **Add a widget**. Its settings open below; select
   **Apply**.
3. Drag a widget by its grip, resize it from its bottom corner. The other
   widgets make room and everything stays packed to the top. With the keyboard,
   the arrow keys on the grip move it and `Shift` with the arrows resizes it. On
   a phone the grid is one column, with **up** and **down** buttons instead.
4. Set the name, the time range (15 minutes to 30 days) and sharing, then
   **Save**. Nothing is stored until you save; **Cancel** drops the changes.

In read mode, the time range in the header looks further back without changing
the dashboard. Widgets refresh every minute while the tab is visible, and
**Refresh now** does it at once.

## Templates

**New dashboard** offers a starting point: empty, or a template. **Start from the Overview**
(also in the command palette) lays out the Overview's panels as on its page, ready to reshape.
The **Homelab**, **Network** and **Servers** templates mix those panels with charts and top
lists of CPU, memory, disks, interface traffic and errors, and response time. A template is
only a start: the new dashboard is yours to edit.

## Home page

A dashboard can replace the Overview at `/`:

- **Make it my home page** on a dashboard, or **Your home page** on the Dashboards page,
  chooses one of your dashboards or a shared one. You can also keep the Overview, or follow
  the instance's choice (the default).
- An administrator sets **Home page of every account** on the Dashboards page. It must be a
  shared dashboard; every account that has not chosen otherwise opens it.
- The Overview stays at `/overview`, linked from the top of the home dashboard.
- A dashboard that is deleted, or no longer shared, stops being the home page of the accounts
  that cannot open it any more: they get the instance's home page, else the Overview.
- An account limited by its teams or clients does not see shared dashboards: its home page is
  one of its own dashboards, else its monitors as before.
- The wall is not affected.

## Share

A dashboard belongs to the account that made it. Turn on **Share with every
account** to let every signed-in account open it: it then appears under
**Shared with you** for them, and **Copy link** gives its address
(`/dashboards/12`) to paste in a chat or a ticket. Someone who is not signed in
is asked to sign in first.

A shared dashboard only shares its layout and its queries. Each viewer's
widgets are filled through their own access: an account limited by teams or
clients sees only the series and monitors of its folders, exactly as on the
other pages.

- Only the owner changes, shares or stops sharing their dashboard. An
  administrator may also change or delete a shared one (it keeps its owner).
- An account limited by its teams or clients keeps its dashboards to itself:
  it cannot share them and does not see the shared ones of others.
- Deleting an account deletes its dashboards.

To make your own version of someone else's dashboard, export it and import the
file.

## Export and import

**Export** downloads the dashboard as a JSON file: its name, time range and
widgets, never its owner or sharing. **Import** on the Dashboards page creates a
private copy from such a file; a name you already use gets a number, such as
`Ops (2)`. The server checks every widget again on import.

```json
{
  "format": "dumbmonit.dashboard",
  "version": 1,
  "name": "Edge",
  "range_secs": 86400,
  "widgets": [
    { "id": "cpu", "type": "chart", "title": "CPU", "x": 0, "y": 0, "w": 8, "h": 5,
      "config": { "series": [{ "query": "avg by (target) (dumbmonit_cpu_usage_percent)", "label": "" }],
                  "unit": "%" } },
    { "id": "map", "type": "map", "title": "", "x": 8, "y": 0, "w": 4, "h": 5, "config": {} }
  ]
}
```

Limits: 100 dashboards per account, 40 widgets per dashboard, a name of 80
characters at most.

## Backups

Dashboards are part of the [backup](../install/backup.md) (`dashboards`
section), found again by their owner's username and their name, with the home page of each
account and of the instance. A dashboard
whose account is not in the restored instance is skipped and listed in the
report.

The custom dashboards of earlier versions, removed since, are not these: their
data stays in the database but is not read, shown or exported, and old backups
that contain them still restore everything else.

## Metrics explorer

The **metrics explorer** (`/explore`) lets you browse what DumbMonit stores and try a
query before you put it on a dashboard. Open it from the command palette (`Ctrl+K`).

The explorer lists the live `dumbmonit_*` metrics (written during the last hour) with
their number of series and, for the metric you pick, its labels and a few values.
Selecting a metric fills the query box; selecting a label value adds it as a matcher.

The query box completes metric names as you type, label names inside `{…}` and label
values after `label="`. `Ctrl+Space` lists suggestions, `Ctrl+Enter` runs the query.
The result is a chart and a table of the latest value of each series. Queries go
through DumbMonit's own query proxy, never straight to VictoriaMetrics.

Everyone who is signed in can use the explorer; for an account limited by teams or
clients, the series are filtered to the monitors it can see.

## API

`GET|POST /api/dashboards`, `GET|PUT|DELETE /api/dashboards/{id}`,
`GET|PUT /api/dashboards/home`, `PUT /api/dashboards/home/instance` (administrators) and
`GET /api/metrics/catalog` are described in the OpenAPI specification. The
dashboard routes take a signed-in session only: an API token has no account to
own a dashboard. An exported file can be sent as is to `POST /api/dashboards`.
