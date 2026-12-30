# Storage setup (FS-54)

Both modes use the existing Rust recorder and fixed query procedures; no new persistence layer is installed. SQLite is the zero-service default. PostgreSQL is a recording backend only, not a replacement for the assistant lexicon/profile/queue databases.

## SQLite

`python scripts/setup.py --backend sqlite --demo` builds and installs a local binary, creates a temporary SQLite recording, closes the recorder, verifies three committed events and reads the final child projection. The temporary database is removed. For persistent use, choose a private SQLite file and call `record` or `record-compact` explicitly.

## PostgreSQL

Install or provision PostgreSQL separately. The setup script does not download, start, configure or administer a database server. Use a dedicated database and a least-privileged role that owns its schema. Example SQL for a local administrator using `psql`:

```sql
CREATE ROLE scene_writer LOGIN;
\password scene_writer
CREATE DATABASE scene_demo OWNER scene_writer;
```

### Optional Docker Compose development instance

If Docker Compose and the reviewed `postgres:19.0-alpine` image are already present, the supplied [compose.postgres.yaml](../compose.postgres.yaml) provisions an isolated development instance on loopback only. It will not pull an image automatically. Set `SCENE_PG_PASSWORD` privately before starting (no default password); optionally set `SCENE_PG_PORT` to a free local port. The Compose user is a dedicated container administrator, not a production least-privilege configuration.

```sh
docker compose -p scene-stream-dev -f compose.postgres.yaml up -d --wait
```

For this instance use DSN fields `host=127.0.0.1 port=55432 dbname=scene_demo user=scene password=YOUR_PRIVATE_PASSWORD` (or your chosen port). Stop with `docker compose -p scene-stream-dev -f compose.postgres.yaml down`; the named data volume is retained. Do not use `down -v` unless deliberately discarding that development database.

Use a private process environment to provide the DSN. Example shape (replace placeholders privately; do not paste actual secrets into a shell history or config file):

```text
host=127.0.0.1 port=5432 dbname=scene_demo user=scene_writer password=YOUR_PRIVATE_PASSWORD
```

Set `SCENE_PG_DSN` through your shell or secret manager. In PowerShell, an interactive prompt avoids entering the password into command history:

```powershell
$env:SCENE_PG_DSN = Read-Host 'Local PostgreSQL DSN' -MaskInput
try { python scripts/setup.py --backend postgres --demo } finally { Remove-Item Env:SCENE_PG_DSN }
```

`-MaskInput` requires PowerShell 7.2+; use your trusted environment/secret manager on earlier versions. On a POSIX shell, `read -r -s SCENE_PG_DSN; export SCENE_PG_DSN` (bash) reads silently; `unset SCENE_PG_DSN` afterwards. A process environment is not an OS-level secret vault.

On first write, the engine creates its `scene_stream` schema and version-2 tables if absent. An existing incompatible schema fails; no fallback to SQLite occurs. `--demo` explicitly writes a session and leaves it in the PG database; use a disposable database, not production data. The setup builds on the host only and does not change PostgreSQL privileges. Local socket or loopback addresses only, no remote TLS.

Run the full live contract against a dedicated empty database:

```sh
cargo test --locked --features postgres-store postgres_live_contract -- --ignored
```

The smoke test is intentionally small: two input batches, three committed events, a closed session, one child and its final x-coordinate of 30. It neither proves throughput nor durability during a server crash. The deeper contract covers rollback, pruning, projection, removal and fixed queries.

## Retention and switching

`record DB [raw_hours=24]` records raw metadata. `record-compact DB [raw_hours=24] [row_budget=100000]` summarizes geometry-only updates while maintaining the current projection and activity counters. The row budget is not a hard physical disk quota. Do not reuse a SQLite file as a PostgreSQL DSN or assume data is migrated when changing backends. Use explicit backups and an independently reviewed migration plan if required.

## Troubleshooting

- `postgres-store feature required`: select the PostgreSQL build.
- `SCENE_PG_DSN required`: inject the DSN privately in the same process environment.
- `PG endpoint must be explicit local socket or loopback`: use the local host; remote endpoints are unsupported.
- Build dependency missing: explicitly fetch the locked dependencies on a trusted network, then rerun the offline setup.
- Low disk space: set `--target-dir` to an explicit volume with sufficient free space; no global cleanup is performed.
