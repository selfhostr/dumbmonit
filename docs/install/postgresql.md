# PostgreSQL

DumbMonit stores its configuration, users, alert states and history in a
SQLite file (`/data/dumbmonit.db`) by default, and that stays the right choice
for most installations: nothing to run or back up besides `/data`.

PostgreSQL is optional. It suits you when you already run and back up a
PostgreSQL server, when you want the database on another machine than the
server, or for [high availability](high-availability.md) without the file
replica. Metrics stay in VictoriaMetrics with either database.

## Requirements

- **PostgreSQL 15 or later.** Version 14 reached end of life in
  November 2026. The tests run on the latest release (19).
- A database with the **UTF8** encoding. The **C** locale is recommended:
  text then sorts as with SQLite. Another locale works, with a warning at
  start-up, and lists may sort slightly differently.
- A server built with **ICU** (the official images and the distribution
  packages are). DumbMonit creates a case-insensitive collation named
  `nocase` for user names, team names and similar columns.
- A user that owns the database: the server creates and migrates its schema
  at start-up.

```sql
CREATE USER dumbmonit WITH PASSWORD 'change-me';
CREATE DATABASE dumbmonit OWNER dumbmonit ENCODING 'UTF8' LOCALE 'C' TEMPLATE template0;
```

## Configuration

| Variable | Default | Meaning |
| --- | --- | --- |
| `DUMBMONIT_DATABASE_URL` | unset | `postgres://USER[:PASSWORD]@HOST[:PORT]/DATABASE[?sslmode=…]`. Unset: SQLite in `/data`, as always. |
| `DUMBMONIT_DATABASE_PASSWORD_FILE` | unset | File holding the password, read when the URL carries none (Docker or Kubernetes secret). |
| `DUMBMONIT_DB_POOL` | `10` with PostgreSQL, `4` with SQLite | Maximum number of connections. |

`sslmode` is honoured: `disable`, `prefer` (the default: TLS when the server
offers it), `require`, `verify-ca` and `verify-full`. Certificates are checked
against the system trust store of the image; add `sslrootcert=/path/ca.pem`
to the URL for a private authority.

```yaml
services:
  dumbmonit:
    environment:
      DUMBMONIT_DATABASE_URL: postgres://dumbmonit@db:5432/dumbmonit?sslmode=prefer
      DUMBMONIT_DATABASE_PASSWORD_FILE: /run/secrets/db_password
    secrets:
      - db_password
```

A complete example with a PostgreSQL container is in
`docker-compose.postgres.yml`, an overlay of the main Compose file:

```sh
docker compose -f docker-compose.yml -f docker-compose.postgres.yml up -d
```

With the Helm chart, set `database.url`, or `database.existingSecret` to read
the URL from the `url` key of an existing Secret.

### Start-up checks

Before serving anything, the server checks, and refuses to start with a
message that says what to fix, when:

- the server version is older than 15;
- the database encoding is not UTF8;
- the server has no ICU collations;
- the migrations cannot be applied, for instance because a newer DumbMonit
  already migrated the database (downgrades are not supported, as with
  SQLite);
- the `nocase` collation is missing or case-sensitive.

A database collation other than C only logs a warning.

The `/data` volume is still needed: it holds `secret.key`, the server logs
and the embedded VictoriaMetrics data.

## Moving an existing installation to PostgreSQL

`dumbmonit db copy` copies everything in `/data/dumbmonit.db` into a new,
empty PostgreSQL database.

### What the tool checks

Before copying, it refuses to start when:

- the SQLite file is still open by another process: a running server always
  keeps it open, so the server must be stopped. The check sees processes and
  containers on the same host; it cannot see a server on another machine
  sharing the file over the network, so never run the copy while such a server
  is up;
- high availability is on and this node is not the one holding the lease, or
  still holds it (a clean `docker compose stop` releases it). Run the copy on
  the active node, after stopping it;
- the database is not migrated exactly to the version of the binary: start
  this release of the server once, stop it, then copy (or use the release
  that matches the database);
- some rows point to rows that no longer exist (dangling references);
- the target database already holds tables that DumbMonit did not create, or
  any data beyond what its own migrations insert.

Then, in a single PostgreSQL transaction, it creates the schema, copies every
table in foreign-key order, in batches, resets the identity sequences so new
rows get fresh identifiers, and compares, for every table, the number of rows
and a checksum of the primary keys on both sides. It prints a report with one
line per table. If anything fails, nothing is committed: the target only keeps
the empty schema, and you can drop it and start again.

Text, numbers and binary values are copied byte for byte. Encrypted secrets
(monitor credentials, channel secrets, two-factor keys) are copied as they
are: the same `secret.key` (or `DUMBMONIT_SECRET`) keeps decrypting them, so
keep it with the copied database.

The SQLite file is opened read-only and never modified: it remains your way
back.

### Procedure

1. Create an empty database and its owner (see [Requirements](#requirements)).

2. Stop DumbMonit and make a backup of `/data` (see
   [Backup and restore](backup.md)), `secret.key` included:

    ```sh
    docker compose stop dumbmonit
    ```

3. Run the copy in a one-off container that uses the same volume:

    ```sh
    docker compose run --rm --no-deps dumbmonit \
      db copy --to postgres://dumbmonit@db.example.lan:5432/dumbmonit
    ```

    The password can be in the URL
    (`postgres://dumbmonit:PASSWORD@host/dumbmonit`), but it is then visible in
    the process list and the shell history. Prefer a file, read when the URL
    carries no password:

    ```sh
    docker compose run --rm --no-deps \
      -e DUMBMONIT_DATABASE_PASSWORD_FILE=/run/secrets/db_password \
      -v ./db_password:/run/secrets/db_password:ro \
      dumbmonit db copy --to postgres://dumbmonit@db.example.lan:5432/dumbmonit
    ```

    Other options: `--from PATH` to copy another SQLite file than
    `/data/dumbmonit.db`, and `--batch-size N` (500 rows per insert by
    default). `sslmode` in the URL is honoured, as for the server.

4. Read the report. It ends with the total number of rows copied and confirms
   that row counts and key checksums match.

5. Set `DUMBMONIT_DATABASE_URL` (and `DUMBMONIT_DATABASE_PASSWORD_FILE` if
   needed) on the server and start it. Keep the SQLite file for a while: going
   back is a matter of removing the variable, but changes made on PostgreSQL
   in the meantime stay there (the copy goes from SQLite to PostgreSQL only).

## Backups

The scheduled local backups (Settings, Backups) copy the SQLite file, so they
are turned off with PostgreSQL and the server says so in its log. Back up the
database with the tools of PostgreSQL, for instance a nightly `pg_dump`:

```sh
pg_dump --format=custom --file=dumbmonit-$(date +%F).dump \
  postgres://dumbmonit@db.example.lan:5432/dumbmonit
```

Restore into an empty database with `pg_restore --no-owner --dbname=…`. Keep
`secret.key` (or `DUMBMONIT_SECRET`) with the dumps: without it, the encrypted
secrets in the database cannot be read. Continuous archiving and
point-in-time recovery are PostgreSQL features that work as usual.

The configuration export (Settings, Backups, Export) does not depend on the
database and works the same.

## Differences from SQLite

- Local backups and off-site copies of them are off (see [Backups](#backups)).
- The storage view (Settings, Storage) no longer lists the database: it does
  not live on the data volume. The database size shown in self-monitoring
  comes from `pg_database_size()`.
- [High availability](high-availability.md) keeps the lease but publishes no
  replica: both servers use the same database.
- The public demo mode empties all tables at start-up instead of deleting the
  file.
- Still one active server at a time: the scheduler, the alerting engine and
  the agents' connections live in the server's memory. Two servers started
  against the same database without high availability would both probe and
  alert.
- Importing an Uptime Kuma database still reads an uploaded SQLite file.
