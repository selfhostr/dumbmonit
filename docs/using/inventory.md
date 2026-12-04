# Inventory

**Inventory** gives every monitor a hardware and software sheet, in the spirit of
the Checkmk HW/SW inventory: model, manufacturer, serial number, BIOS and
firmware, operating system, processors, memory, disks and installed packages. It
also keeps the history of what changed: a firmware update, a replaced disk, a
package added or removed.

You find it in two places:

- the **Inventory** tab of a monitor's page, for one device;
- the **Inventory** tab of the Monitors page (`/targets?tab=inventory`), for the
  whole fleet, with filters and a CSV export.

Nothing here is a new probe of your devices unless a collector says otherwise (see
below): the sheet aggregates what DumbMonit already reads.

## Where the sheet comes from

Each source owns its own rows of a device, so a failing source never wipes the
others.

| Source | What it gives | How often |
| --- | --- | --- |
| Agent | Host name, operating system, kernel, architecture, distribution, and every installed package (`dpkg`, `rpm`, `apk`, or Windows programs and hotfixes). On Linux, also the manufacturer, model, motherboard and BIOS (`/sys/class/dmi/id`) and the disks (`/sys/block`: model, size, SSD or HDD, serial number and firmware revision when readable) | Daily, with the agent's software inventory |
| Metrics | Logical CPUs and memory of agents and Proxmox nodes, the operating system of each Proxmox guest, the product versions the collectors already report (the same list the [CVE scan](cves.md) uses) | Hourly, read from the metrics database |
| Collector | **Redfish**: manufacturer, model, serial number, SKU or service tag, BIOS, management controller firmware, processors, memory, drives (model, size, media, serial number, firmware revision). **SNMP**: system description, host name and the ENTITY-MIB chassis, stack and module entries (model, serial number, hardware and firmware revisions) | Daily, or on demand |

The collector pass asks the device a few extra read-only questions once a day.
A device reached through a relay agent is read by its relay, like its metrics
(relay agents of this version or later; an older relay simply leaves the sheet
as it was). A device that does not answer keeps its last sheet.

The Linux agent reads `/sys` without running anything and without root.
The serial numbers of the machine and of its motherboard are readable by root
only on most systems: an agent running as an ordinary user leaves them out.
Placeholder values written by manufacturers ("To Be Filled By O.E.M.",
`00000000`) are dropped. Virtual, removable and empty block devices (loop,
device-mapper, software RAID, optical drives, card readers) are not disks.

!!! info "Serial numbers are values, not labels"
    A serial number is stored as a row of the inventory tables in the database.
    It is never a label of a metric series, so it cannot multiply your series.

## Reading the sheet

The tab groups the rows by category: **System**, **Firmware**, **Operating system**,
**Processors**, **Memory**, **Disks** and **Packages**. Use the search box to find an
item or a value (a package name, a serial number); the counter on each category
tab ignores the category filter, so you can see where matches are.

A row shows the value and *since when* it has been in place. The global view adds
the monitor name, filters by category and search text, and pages through the
result.

## History

The first reading of a source only sets the reference: it records no change. Every
following reading compares itself with the previous one and records, for each item,
whether it was **added**, **removed** or **changed**, with the old and the new
value. A replaced disk changes its row (the serial number is part of the value); a
BIOS update changes the BIOS row; a new package is an addition.

A reading that changes more than 200 packages at once (a distribution upgrade)
keeps the first 200 and one summary line. The history is kept for one year.

## Export

**Export CSV** downloads the global view with the filters in place (monitor,
category, item, value, source, since). Cells a spreadsheet could read as a formula
(starting with `=`, `+`, `-` or `@`) are neutralised.

## Permissions

Everyone who can see a monitor can see its sheet. Accounts restricted by
[teams](teams.md) only see the sheets of their monitors, in the global
view, the history and the export. **Read now** (administrators) asks the collectors
for their sheet without waiting for the daily pass.

## API

See the **Inventory** section of the API reference:

- `GET /api/inventory`, `GET /api/inventory/changes`, `GET /api/inventory/export.csv`
- `GET /api/targets/{id}/inventory`, `GET /api/targets/{id}/inventory/changes`
- `POST /api/inventory/refresh`

## Writing a collector that fills the sheet

A collector implements the optional `Collector::inventory` method and returns
`InventoryFact` values (category, stable key, label, value). The key identifies the
item between two readings: reuse the same key for the same thing (a drive slot, a
package name), and put what may change, such as a serial number or a version, in
the value. The default implementation returns nothing, so a monitor type with no
hardware to describe does not appear in the inventory. Override `Collector::has_inventory` to
return `true` as well: devices behind a relay agent are only asked for a sheet
when their type says it has one.
