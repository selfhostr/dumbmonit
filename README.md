<p align="center">
	<img src="https://img.shields.io/badge/license-MIT-blue.svg?style=for-the-badge">
	<a href="https://github.com/selfhostr/dumbmonit/stargazers">
		<img src="https://img.shields.io/github/stars/selfhostr/dumbmonit.svg?style=for-the-badge">
	</a>
	<br><br>
	<picture>
		<source media="(prefers-color-scheme: dark)" srcset="docs/assets/logo-dark.svg">
		<img src="docs/assets/logo-light.svg" width="300" alt="dumbmonit">
	</picture>
</p>

dumbmonit is a self-hosted monitoring tool that comes as a single Docker image. It watches servers,
network gear, hypervisors, storage, applications and websites, and tells you when something is down.

- [Quick Setup](#quick-setup)
- [Full Setup](https://selfhostr.io/dumbmonit/docs/)
- [Screenshots](https://selfhostr.io/dumbmonit/docs/screenshots/)

## Project Goal

Monitoring should be easy to run and hard to fool. dumbmonit is one Rust binary with the web UI built in.
It starts its own metrics store and keeps its configuration in SQLite, so there is one thing to deploy
and one thing to back up.

## Features

- Over 100 integrations for servers, network gear, hypervisors, storage and websites
- Alerts held back behind a failed parent device, maintenance windows, silences and 38 notification channels
- Agents for Linux, Windows, macOS and FreeBSD over an encrypted channel
- Wall mode for a spare screen, and public status pages
- Sign-in with TOTP, passkeys, OIDC, SAML or LDAP
- An HTTP API and an MCP server

## Quick Setup

1. [Install Docker](https://docs.docker.com/install/)
2. Create a docker-compose.yml file similar to this:

```yml
services:
  dumbmonit:
    image: ghcr.io/selfhostr/dumbmonit:latest   # or codefloe.com/selfhostr/dumbmonit:latest
    restart: unless-stopped
    ports:
      - '8080:8080'   # web console
      - '8443:8443'   # encrypted agent channel
    volumes:
      - ./data:/data
```

This is the bare minimum configuration required. See the [documentation](https://selfhostr.io/dumbmonit/docs/) for more.

3. Bring up your stack by running

```bash
docker compose up -d
```

4. Log in to the web console

Read the one-time code for the first admin account with `docker compose logs dumbmonit`, then open
[https://127.0.0.1:8080](https://127.0.0.1:8080). The certificate is self-signed: accept the browser warning once.

## Contributing

Pull requests are welcome against `main`. All checks must pass before a change is merged.

The code is also mirrored on [CodeFloe](https://codefloe.com/selfhostr/dumbmonit).

## Getting Support

1. [Found a bug?](https://github.com/selfhostr/dumbmonit/issues)
2. [Documentation](https://selfhostr.io/dumbmonit/docs/)

## License

MIT
