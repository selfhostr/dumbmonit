# PostgreSQL

!!! warning "Not released yet"
    DumbMonit stores its configuration in SQLite, and that is still the only
    database the server runs on. PostgreSQL support is being built in stages
    (schema, copy tool, then the server itself). This page describes the copy
    tool, which already exists so that the migration path can be tested; a
    server cannot use the copied database until runtime PostgreSQL support is
    released and announced in the changelog.

## Copying a SQLite database to PostgreSQL

`dumbmonit db copy` copies everything in `/data/dumbmonit.db` into a new,
empty PostgreSQL database. Metrics stay in VictoriaMetrics and are not
concerned.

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

1. Create an empty database and a user that owns it (the minimum
   PostgreSQL version is not settled yet; the tests run on PostgreSQL 19):

    ```sql
    CREATE USER dumbmonit WITH PASSWORD 'change-me';
    CREATE DATABASE dumbmonit OWNER dumbmonit;
    ```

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
    default).

4. Read the report. It ends with the total number of rows copied and confirms
   that row counts and key checksums match.

5. Start DumbMonit again: it keeps running on SQLite. Once runtime PostgreSQL
   support is released, pointing the server at the copied database will be a
   matter of setting `DUMBMONIT_DATABASE_URL`; until then, the copy is only a
   rehearsal, and a later real migration starts again from step 1 with a new
   empty database.

### Limits

- The connection does not use TLS yet: run the copy on a trusted network, or
  on the same host as PostgreSQL.
- The copy goes from SQLite to PostgreSQL only.
- The copy must run with the binary of the release that last migrated the
  SQLite file.
