# Drawn network maps

The [topology map](topology.md) places every device by itself. A **drawn
map** is the opposite: you decide where each device sits, over a floor plan,
a rack diagram or a blank board, and you keep as many maps as you like (one
per room, per site, per rack row). What is not drawn by hand stays true: the
links come from the topology (LLDP and layer-2 neighbours), their colour and
thickness from the interface counters DumbMonit already collects, and each
device wears its live state.

Open **Monitors → Map → Drawn**. The automatic map stays the default view and
is not changed by any drawn map.

## What a map shows

- **Devices** where you put them. Each one carries a state badge and, when it
  needs attention, its state written under its name (*Unreachable*, *Suppressed
  by parent*…): a state is never shown by colour alone. Click a device to open
  its page.
- **Links** between two placed devices, one line per pair. A link whose switch
  port has counters is a pipe: its width and tint follow the load (0–25 %,
  25–50 %, 50–75 %, 75–100 % of the port speed), it is dashed when the port
  loses frames, and its rate and percentage are written on it from 50 % and on
  hover or focus. Click a link for the rates each way and the last hour. A
  link behind a device that is down is greyed out, as on the automatic map.
- **The ranked list** of the busiest links under the map, the same figures as
  text (and the readable form on a phone).

Choose which links are drawn in the editor:

| Setting | Links drawn |
|---|---|
| **Cabling** (default) | LLDP and layer-2 neighbours, and links drawn by hand on the automatic map (*manual*). |
| **Every link** | Also declared parents, hypervisor and service links, and the other kinds the topology knows. |

Port counters come from the SNMP interface table (`ethernet-switch` and other
IF-MIB profiles) or an agent: a link without them is drawn thin and neutral.

## Create a map

An administrator selects **New map**, names it and picks how it starts:

- **Cabled devices**: the devices that have a cabling link, placed as the
  automatic map places them and fitted to the plan.
- **All devices**: every device (500 at most).
- **An empty map**.

The new map opens in the editor.

## Edit a map

Select **Edit**:

- **Drag a device** to move it, or select it (in the list on the right, or on
  the map) and use the **arrow keys** (**Shift** for bigger steps). The
  position is kept as a fraction of the plan, so it does not depend on the
  screen, and it is **saved by itself** a moment after the last move.
- **Add or remove devices**: search by name or type. Guests of a hypervisor
  and cluster nodes can be placed like any device.
- **Background image**: PNG, JPEG or WebP, **2 MiB at most**. The type is
  checked from the file's content, never from its name, and SVG is refused
  (it can carry scripts). The map takes the image's proportions. Remove it
  and the map keeps its size.
- **Rename** the map and choose the **links drawn**.

A device that was deleted from DumbMonit leaves every map by itself. A placed
guest the topology no longer reports (a VM deleted on its hypervisor) is
reported in the editor and leaves the map at the next change.

## Export and import

**Export** downloads the map as JSON: its name, links setting, plan size,
background image (in base64) and devices with their positions. Devices are
designated by **type and address**, not by internal number, so the file can be
imported on another instance. **Import** creates a new map from such a file;
a name already taken gets a number (*Rack (2)*), and devices the instance does
not have are left out and counted. Both are administrator gestures
(`GET /api/network-maps/{id}/export`, `POST /api/network-maps/import`).

Maps are part of the [configuration backup](../install/backup.md) (section
`network_maps`) in the same portable form.

## On the wall

**On the wall** (or `/wall?map=<id>`) shows one map full screen with the
[wall mode](wall.md): the plan fills the screen, a line on top says whether
anything on it is down, and it refreshes every 30 seconds. A wall-display
account can read it; one limited by teams only sees its own devices on it.

## Who can do what

Everyone with a session reads maps. Creating, editing, importing, exporting
and deleting are administrator gestures, like corrections on the automatic
map. API: `GET/POST /api/network-maps`, `GET/PUT/DELETE /api/network-maps/{id}`,
`GET /api/network-maps/{id}/view`, and `GET/PUT/DELETE
/api/network-maps/{id}/background`; see the
[API reference](../reference/api.md). Positions (`x`, `y`) are fractions of
the plan from 0 to 1: a value outside is refused (400), never moved to the
edge. `PUT /api/network-maps/{id}/background` takes the image in base64
(`data`) **and** its pixel size, `width` and `height` (100 to 8192, both
required): they set the plan's proportions.
