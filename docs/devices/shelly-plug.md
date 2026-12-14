# Shelly plug (Gen2+)

Power, energy, voltage and temperature of a Shelly Plus, Pro or Gen3 plug or
relay, read through its local RPC API. One monitor per switch channel.

## Network ports to open

From the DumbMonit server (or its relay agent) to the plug:

| Port | Protocol | Purpose |
|---|---|---|
| 80 | TCP | Local RPC API |

## Set it up

1. Give the plug a fixed address in your router (DHCP reservation).
2. Check that DumbMonit can read it:
   `curl http://192.168.1.50/rpc/Switch.GetStatus?id=0`
3. Add a monitor of type **Shelly plug (Gen2+)**. For a relay with several
   channels, add one monitor per channel and set its **Switch channel**.

Shelly protects its API with HTTP digest authentication, which this monitor does
not speak yet: leave the device password off and keep the plug on a trusted
network.

## What it watches

All metrics are prefixed `dumbmonit_shelly_plug_`: `output_on`, `power_watts`,
`voltage_volts`, `current_amperes`, `energy_watthours_total` (since the plug last
restarted) and `temperature_celsius`.

## Alert rules

| Rule | Fires when |
|---|---|
| `shelly_plug_overheating` | the internal temperature stays above the **Temperature alert** option (70 °C by default) for 5 minutes |
