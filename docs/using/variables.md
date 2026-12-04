# Variables and value maps

Two things you write once and reuse everywhere: **global variables**, cited as
`{$NAME}` in monitor and pack settings, and **value maps**, which put words on
the codes a metric reports. Both live in **Settings → Monitoring** and are
managed by administrators.

## Global variables

A variable has a name in capital letters, digits, `_` and `.`
(`SNMP_COMMUNITY`, `SITE.NAME`), a value and, optionally, a description. Write
its reference — `{$SNMP_COMMUNITY}` — in any text setting of a monitor or of an
integration pack: the address, an option, or a credential field such as an
SNMP community, a user name, a password or an API token. The syntax is the one
of Zabbix user macros, so a template imported from Zabbix reads the same.

The server puts the value in **each time it probes**: change the variable and
every monitor that cites it uses the new value at its next probe, without
being opened again. The monitor itself keeps the reference — editing it shows
`{$SNMP_COMMUNITY}`, not the value. **Probe now** on a monitor page expands
the references the same way.

Each variable lists the monitors that cite it. Deleting a variable still cited
leaves the `{$NAME}` text in those monitors, and their probe then fails with a
message that quotes it: a reference to an unknown variable is never replaced by
an empty value.

### Secret variables

Tick **Secret** for a password, a community or a token. A secret variable:

- is encrypted with the instance key (`/data/secret.key`), like every
  credential — plain variables are encrypted too, but shown;
- is **never returned** by the interface or the API, which only say that it
  has a value; leave the value empty when you edit it to keep the stored one;
- is only expanded in **credentials** and in options whose name says secret
  (`password`, `token`, `key`, `secret`…). Elsewhere — an address, an ordinary
  option, which DumbMonit copies as a label on every series — the reference is
  left as it is, so a secret never ends up in the metrics database or in a
  notification.

Variables, their values included, are part of the configuration backup, which
is itself encrypted with your passphrase.

## Value maps

A value map gives a word, and a tone, to each code a metric reports: `1` →
*Online* (`ok`), `2` → *On battery* (`warning`), `3` → *Fault* (`critical`). Attach
it to one or more metric families, by the name Explore shows (`ups_status`; the
`dumbmonit_` prefix is accepted and dropped): device pages then show the word
in the row of figures, coloured by its tone, instead of the bare number. The
series keep the code, so alert rules still compare numbers (`== 3`).

Tones are `ok`, `warning`, `critical` and `neutral` (the default when none is
given); any other value is refused. The word is always written, the colour
only adds to it.

### From Zabbix

**Import from Zabbix** reads a Zabbix template or host export (YAML or XML,
5.x `value_maps` and 6.0/7.0 `valuemaps`) and creates one value map per value
map of the file — the same tables the [template import](imports.md) quotes in
the metric labels. Exact numeric values are taken; ranges, regular expressions
and the default value of Zabbix 6.0+ are counted and left out. A value map
whose name already exists is left as it is. Attach the imported maps to the
metrics of the converted pack afterwards.

## API

| Method | Path | |
|---|---|---|
| `GET` | `/api/variables` | Variables, with `used_by`; never a secret's value. Admin. |
| `POST` | `/api/variables` | `{"name", "value", "secret", "description"}`. Admin; audited. |
| `PUT` | `/api/variables/{id}` | Same body; omit `value` to keep it. Admin; audited. |
| `DELETE` | `/api/variables/{id}` | Admin; audited. |
| `GET` | `/api/value-maps` | Value maps. Any signed-in account. |
| `POST` | `/api/value-maps` | `{"name", "mappings": [{"value", "label", "tone"}], "metrics"}`. Admin; audited. |
| `PUT` / `DELETE` | `/api/value-maps/{id}` | Admin; audited. |
| `POST` | `/api/value-maps/import-zabbix` | `{"text": "<export>"}`. Admin; audited. |

A value map attached to a metric turns it into a `state` metric in
`GET /api/collectors`, with the map's codes in `states`.
