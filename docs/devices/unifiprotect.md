# UniFi Protect

The cameras of a UniFi Protect console, through the integration API of UniFi OS:
which ones are disconnected. Not to be confused with the UniFi Network monitor
(access points, switches, gateway).

!!! note
    The monitor reads the official integration API with an **API key**. That
    API does not publish the recording state of the cameras nor the health of
    the recorder's disks: those are not watched.


## Network ports to open

From the DumbMonit server (or its relay agent) to the device:

| Port | Protocol | Purpose |
|---|---|---|
| 443 | TCP | UniFi OS (HTTPS) |

## Set it up

1. In UniFi OS, **Settings → Control Plane → Integrations**: create an API key
   named DumbMonit and copy it (it is shown once).
2. In DumbMonit, enter the console address and paste the key as API key. Turn
   on *Accept an unverifiable certificate* while the console keeps its factory
   certificate.

The key is sent in the `X-API-KEY` header. The integration API has no read-only
key: keep it as secret as an administrator password.

## What it watches

All metrics are prefixed `dumbmonit_unifiprotect_`.

| Metric | What | Labels |
|---|---|---|
| `camera_online` | 1 while the camera is connected, 0 otherwise | `camera`, `camera_id` |

## Alert rules

Built-in rules, under the uid `unifiprotect_<name>` (for example `unifiprotect_camera_offline`):

| Rule | Fires when |
|---|---|
| `camera_offline` | a camera stays disconnected for 5 minutes |
