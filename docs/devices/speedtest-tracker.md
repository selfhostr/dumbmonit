# Speedtest Tracker

Download, upload, latency and health of the latest internet speed test run by
[Speedtest Tracker](https://github.com/alexjustesen/speedtest-tracker), read
through its v1 API.

## Set it up

1. In Speedtest Tracker, open **Settings → API Tokens** and create a token with
   only the `results:read` ability.
2. Add a monitor of type **Speedtest Tracker** with the address of the
   application and paste the token. DumbMonit reads the latest result on every
   probe.

## What it watches

All metrics are prefixed `dumbmonit_speedtest_tracker_`: `ping_milliseconds`,
`jitter_milliseconds`, `packet_loss_percent`, `download_bits_per_second`,
`upload_bits_per_second`, `healthy` (the test met the thresholds set in
Speedtest Tracker) and `completed` (0 when the latest test failed).

## Alert rules

| Rule | Fires when |
|---|---|
| `speedtest_tracker_unhealthy` | the latest test missed the thresholds set in Speedtest Tracker, for 1 hour (info) |
| `speedtest_tracker_test_failed` | the latest test did not complete, for 2 hours |
