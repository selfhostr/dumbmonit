# Telegraf

Already running Telegraf? Keep it. DumbMonit can do two things with it:

1. **Receive** what Telegraf collects: point one of its outputs at DumbMonit, and every numeric
   field becomes a series you can graph and alert on, attached to a device.
2. **Import** a `telegraf.conf`: the inputs DumbMonit knows how to probe on its own (ping,
   HTTP, TCP/UDP ports, DNS, certificates, SNMP) become native monitors.

Both are for administrators.

## Receive Telegraf metrics

### 1. Create an ingestion token

In **Settings, Monitoring, Telegraf**, give the token a name and select **Create a token**. Copy
it at once: it is shown only this time (DumbMonit keeps only its SHA-256 fingerprint). An
ingestion token starts with `dmi_` and can do one thing only: write Telegraf series. It is not an
API token and opens nothing else. Revoke it from the same place; it stops working at once.

Several hosts can share a token, or each can have its own. A token can write for any device
that accepts Telegraf data (see step 3): treat it like a password, and give each site or team its
own token so that one can be revoked without the others.

### 2. Add an output to telegraf.conf

Any of the three outputs works. `https://monit.example.com` stands for your DumbMonit address.

=== "outputs.influxdb_v2 (recommended)"

    ```toml
    [[outputs.influxdb_v2]]
      urls = ["https://monit.example.com/api/telegraf"]
      token = "dmi_..."
      organization = "dumbmonit"   # required by Telegraf, ignored
      bucket = "telegraf"          # required by Telegraf, ignored
    ```

=== "outputs.influxdb (v1)"

    ```toml
    [[outputs.influxdb]]
      urls = ["https://monit.example.com/api/telegraf"]
      skip_database_creation = true
      username = "telegraf"        # any value
      password = "dmi_..."         # the ingestion token
      content_encoding = "gzip"
    ```

=== "outputs.http"

    ```toml
    [[outputs.http]]
      url = "https://monit.example.com/api/telegraf/write"
      data_format = "influx"
      content_encoding = "gzip"
      # Do not resend a batch DumbMonit refused for good (bad lines, too large).
      non_retryable_statuscodes = [400, 413]
      [outputs.http.headers]
        Authorization = "Bearer dmi_..."
    ```

    Without `non_retryable_statuscodes`, `outputs.http` keeps retrying a batch that can never be
    accepted. Remove the line only if your Telegraf is too old to know it.

Restart Telegraf. Keep the token in Telegraf's secret store or an environment variable
(`token = "${DUMBMONIT_TOKEN}"`) rather than in clear in the file.

### 3. Attach hosts to devices

Each line carries a `host` tag (Telegraf adds it unless `omit_hostname = true`). DumbMonit sends
the line to:

1. the device chosen for that host in **Settings, Monitoring, Telegraf, Host mappings** (any
   device type);
2. otherwise the **Telegraf host** device, then the **agent**, whose **address or name** equals
   the host tag (case does not matter). Other device types (a website, a router...) are never
   attached automatically: map the host to them explicitly, so that an ingestion token cannot
   write under their identity on its own.

The simplest is to add a **Telegraf host** device (Add monitor, search "Telegraf") whose address
is the host name. It shows when the host last wrote, and turns unreachable when the host stays
quiet for three intervals (one minute at least).

A line whose host matches no device is refused, with the same message whether or not a device of
another type has that name. The hosts refused since the server started are listed under Host
mappings, with the number of refused lines and a **Map** button. A change to the mappings applies
at once; a new device is seen on the next write, and an edited or deleted one within 30 seconds.

### Series names

Every numeric field becomes `telegraf_<measurement>_<field>`; a field named `value` becomes
`telegraf_<measurement>`. Names are lowercased, and characters outside `[a-z0-9_]` become `_`.
Like every series, they are stored with the `dumbmonit_` prefix, so the PromQL name is for
example `dumbmonit_telegraf_cpu_usage_idle`. The forced `telegraf_` prefix means a Telegraf
measurement can never overwrite a DumbMonit series.

The line's tags become labels (32 at most, values cut at 256 characters). The device's own
labels (`target`, `host`, its tags) are added as for any other series; Telegraf's own `host` is
kept as `exported_host` when it differs from the device name. Booleans are stored as 1 or 0;
string fields are skipped. All series are gauges: for a Telegraf counter, use `rate()` in your
rules and charts as usual.

### Limits and errors

| Limit | Value | What Telegraf sees |
|---|---|---|
| Request body | 1 MiB | `413`: outputs.influxdb splits the batch by itself; for the others, lower `metric_batch_size` |
| Decompressed body (gzip) | 8 MiB | `413` |
| Lines per request | 10,000 | `413` |
| Values per request | 50,000 | `413` |
| Distinct hosts per request | 100 | the lines of further hosts are refused |
| Requests per token | 600 per minute | `429` with `Retry-After` |
| New series per token | 10,000 per 10 minutes | the line is refused |
| Timestamps | 30 days back, 1 hour ahead | the line is refused |

A series is a measurement field with one set of tags: a host usually has a few hundred. A series
counts as new when the token has not sent it during the current or previous 10 minutes (and once
again after a server restart). The limit stops a leaked token, or a tag that changes on every
line, from flooding the time series database; a fleet starting at once under one token is
accepted over a few windows.

A missing or unknown token answers `401`. Lines are accepted one by one:

- when **at least one line is written**, the answer is `204`, even if others were refused
  (syntax, unknown host, timestamp out of range, series limit). Refused lines are dropped and
  logged by DumbMonit (count and first reason, at most once per minute and per token): Telegraf
  must not resend a batch it cannot fix;
- when **no line could be written**, the answer is `400` with
  `no line written: N of M lines rejected` and the first reason, which Telegraf prints in its log;
  or `429` with `Retry-After` when every line was refused for the series limit, so the batch is
  retried in the next window.

`outputs.http` retries every error unless told otherwise: keep
`non_retryable_statuscodes = [400, 413]` in its section, as above, and lower its
`metric_batch_size` if you see `413`.

The token is checked before the body is read. `/api/telegraf/query` answers the
`CREATE DATABASE` that `outputs.influxdb` sends at startup, without doing anything.

## Import a telegraf.conf

In **Add monitor**, open the **Import** category and choose **Import from Telegraf**. Paste the
file or choose it, then **Preview**: each row says what it becomes. Tick the rows to create and
confirm. Nothing is created before that.

| Input | Becomes |
|---|---|
| `inputs.ping` | one `ping` monitor per URL (`count`, `timeout`, `size`, `ipv6` kept) |
| `inputs.http_response` | one `http` monitor per URL (method, timeout, expected status, `insecure_skip_verify`, a plain `response_string_match` as keyword) |
| `inputs.net_response` | a `tcp` or `udp` monitor |
| `inputs.dns_query` | one `dns` monitor per domain and resolver (record type kept) |
| `inputs.x509_cert` | one `tls` monitor per network source (`https://`, `tcp://`) |
| `inputs.snmp` | one `snmp` device per agent (version 1 or 2c); fields and tables are left to the SNMP profile |
| `cpu`, `mem`, `disk`, `diskio`, `net`, `system`… | one **Telegraf host** device named after `[agent] hostname`, which receives them through ingestion |
| anything else | listed as skipped: its series keep arriving through ingestion as `telegraf_<plugin>_*` |

The interval of the input, or of `[agent]`, is kept (10 seconds at least). Settings without an
equivalent (a regular expression, request headers, `send`/`expect` of a UDP check, local
certificate files) are named in the row's message. **Credentials are never imported**:
passwords, bearer tokens, SNMP communities and SNMPv3 keys stay in your file; set them on the
device afterwards. Credentials written in an address (`https://user:password@host/`) are removed
from both the monitor name and its address, and the row says so. Addresses that point at the Telegraf host itself (`localhost`) are flagged:
from DumbMonit they mean the DumbMonit server.

The import goes through the same validation as a device added by hand, and a device that already
exists (same type and address) is skipped. See also [Imports](../using/imports.md).
