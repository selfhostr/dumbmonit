# Import LibreNMS definitions

DumbMonit can turn the definition of a device family that LibreNMS knows into
an [integration pack](../packs/index.md). You give it the LibreNMS OS
definition and its discovery file; DumbMonit converts them on your server,
reports what it took over, approximated or ignored, and you install the result
like any other pack. It works like the [template import](template-import.md).

## Bring your own files

LibreNMS is released under the GPL. DumbMonit does not ship, copy or embed any
LibreNMS definition: you bring the files, from your own LibreNMS checkout, and
you are responsible for respecting their licence. The converted pack stays on
your instance and is never published anywhere.

## Files

| File | Where it lives in LibreNMS | Used for |
|---|---|---|
| OS definition | `includes/definitions/<os>.yaml` | Pack name, `sysObjectID` prefixes |
| Discovery definition | `includes/definitions/discovery/<os>.yaml` | Sensors, memory pools, processors |

Give the discovery file alone, or both files (the import accepts several
files for LibreNMS only). A zip or tar archive is not read: extract the two
files first. An OS definition alone holds no measurement and converts nothing.
Each file may be at most 2 MiB (all files together).

## Mapping

| LibreNMS | DumbMonit |
|---|---|
| `os`, `text` | Pack id and name |
| `discovery` with `sysObjectId` (string or list) | `sysObjectID` prefixes of the SNMP profile (a prefix you set yourself wins) |
| Sensor `num_oid` (or a numeric `value` / `oid`) | SNMP metric; `….{{ $index }}` gives a walked table column, an OID ending in `.0` a scalar |
| `descr` | Metric label; a `{{ $var }}` template is removed |
| `divisor`, `multiplier` | `scale` = `multiplier / divisor` |
| Sensor class | Unit: temperature `C`, voltage `V`, current `A`, power `W`, frequency `Hz`, fanspeed `rpm`, humidity, percent and load `%`, dbm `dBm`… |
| `high_limit`, `low_limit` | Alert rule, severity critical (`>` or `<`) |
| `warn_limit`, `low_warn_limit` | Alert rule, severity warning |
| `state` sensor `states` | Texts written in the label (`Status (1 = ok, 2 = failed)`); one rule for the `generic` 1 values (warning), one for the `generic` 2 values (critical); `generic` 0 is normal, 3 (unknown) raises no alert |
| `mempools` with `percent_used` | Percentage metric, and a warning rule from `warn_percent` |
| `mempools` with `used`, `free`, `total` | Byte metrics (`precision` as multiplier), no computed percentage |
| `processors` | Usage metric in `%` (`precision` multiplies, or divides when negative) |

Limits are read in the unit of the converted series (after `scale`), as
LibreNMS writes them. For a mempool or a processor, a `<field>_num_oid` entry
is used when present.

## Approximated

Listed as *partly converted* with the reason:

- Templated labels (`Probe {{ $name }}`): the template is dropped, rows are
  told apart by their index.
- `user_func`, `offset`, `skip_values`: ignored, the raw value is kept.
- A limit that is not a number (a template or a reference): no rule.
- An OID that neither ends in `.0` nor in `{{ $index }}`: read as a table
  column.
- Memory pools without `percent_used`: bytes only.

## Not converted

Listed as *ignored* with the reason:

- Names resolved from MIB files (`ACME-MIB::acmeTemp`) with no `num_oid`:
  DumbMonit does not read MIB files.
- OIDs with a template other than `{{ $index }}`.
- Discovery rules testing `sysDescr` or anything but `sysObjectId`.
- Modules other than `sensors`, `mempools` and `processors` (`ports`,
  `storage`, `wireless`, `os`…), and `pre-cache`.
- PHP-based discovery, and OS settings such as `over`, `mib_dir`,
  `poller_modules` or `icon`.

## Where

The same page as the other imports: **Settings → Monitoring → Integration
packs → Import a template**. The format is recognised from the file content. Select the OS file and the discovery
file together in the file picker (Ctrl or Shift click); the preview shows the report before
anything is installed.
