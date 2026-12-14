# dumbmonit

Self-hosted monitoring for servers, network gear, hypervisors, storage, applications and websites, in one container.

[Docs](https://selfhostr.io/dumbmonit/docs/) · [Demo](https://selfhostr.io/dumbmonit/demo/) · Source: [GitHub](https://github.com/selfhostr/dumbmonit) · [CodeFloe (mirror)](https://codefloe.com/selfhostr/dumbmonit)

[![License: MIT](https://img.shields.io/badge/license-MIT-blue.svg)](LICENSE)

<img src="docs/assets/readme/hero.gif" alt="dumbmonit: overview, a monitor and the wall mode" width="900">

## Quickstart

```bash
curl -fsSLO https://raw.githubusercontent.com/selfhostr/dumbmonit/main/docker-compose.yml
docker compose up -d
docker compose logs dumbmonit   # one-time code for the first admin account
```

Open https://localhost:8080 (self-signed certificate, accept the browser warning once). Images: `ghcr.io/selfhostr/dumbmonit` and `codefloe.com/selfhostr/dumbmonit`. Back up *Settings, Backup* and `/data/secret.key`. Kubernetes: Helm chart and manifests in [`deploy/`](deploy/). Everything else is in the [docs](https://selfhostr.io/dumbmonit/docs/).

## Features

- Over 100 integrations for servers, network gear, hypervisors, storage and websites.
- Alerts held back behind a failed parent device, maintenance windows, silences and 38 notification channels.
- Wall mode for a spare screen and public status pages.
- Agents for Linux, Windows, macOS and FreeBSD over an encrypted channel.
- Sign-in with TOTP, passkeys, OIDC, SAML or LDAP. API and MCP server included.
- One Rust binary with the UI embedded, VictoriaMetrics started by it, SQLite for configuration.

## Limits

- Some integrations have only met test instances, not years-old production hardware. Validate it in your own environment first.
- Before 1.0, the HTTP API and the database schema can still change between minor versions (see the [changelog](CHANGELOG.md)).
- No custom dashboards, and auto-discovery is partial.
- Native mobile apps are not released yet; the console is an installable PWA.

## License

MIT, see [LICENSE](LICENSE). Provided "as is", without warranty of any kind.
