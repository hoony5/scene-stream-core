# Development kernel

This standalone Rust crate emits an interface contract, system ownership
plan and source for Python, JavaScript, and C# adapters across integer pipelines,
ephemeral record state, and finite event workflows. It does not execute emitted code, manage a task run, grant
authority, call models or assert independent QA. The same kernel is used
by the optional managed integration; the private managed Host is not
included in this source candidate.

```sh
cargo build --locked --manifest-path tools/development-kernel/Cargo.toml
cargo run --locked --quiet --manifest-path tools/development-kernel/Cargo.toml < tools/development-kernel/example.json
```

For a registered natural-language request, use the installed Scene Stream
and standalone kernel together. Pass the install prefix and send one UTF-8
line on standard input.

```powershell
"Create a Python external service interface for PyPI release metadata" |
    python examples/develop_standalone.py D:/tools/scene-stream-0.1.0
```

The launcher returns the interface, system plan and source. It uses the
native development planner with local temporary state. Run and verify the
generated source separately.

## Opt-in local development session

Open the same launcher with a private directory reserved for the session.
Each request and response is one UTF-8 JSON line.

```powershell
python examples/develop_standalone.py D:/tools/scene-stream-0.1.0 --session-root D:/tools/session
```

Send `{"op":"enqueue","text":"create a python workflow for game flow"}`, then
`{"op":"next"}`. Use the returned mission ID with `begin` and `verify`.
`steer` takes a queued item ID and an active mission ID. A valid transition
addition runs after the current workflow. Steer to another registered request
stops the active task before publication. Poll `verify` on the active mission
until it reports `cancelled`, then call `next`. Previously published revisions
keep their original mission IDs.

Use `verify` to poll `generating` or `verifying`. A `verified` response links
the interface, plan, source, and runtime review. This applies to metrics,
records, CLI workflows, and Beacon Circuit. Browser UI, REST, PostgreSQL
and PyPI return `generated` with the interface, plan, and source by default.
Repeat `--verify-domain` to enable review for specific adapters:
`workflow_ui`, `rest_api`, `postgres_database`, or `package_release`.

REST checks use an ephemeral loopback server. UI review requires the approved
Node runtime and evaluates the workflow engine without opening a browser.
PyPI review performs explicit read-only GET requests to public PyPI.
PostgreSQL review requires an absolute `SCENE_DEV_PG_REVIEW` path with its
SHA-256 in `SCENE_DEV_PG_REVIEW_SHA256`, the exact `SCENE_DEV_PG_IMAGE` ID,
and the operator-approved `SCENE_DEV_PG_GOVERNANCE` path. The reviewer must
report PostgreSQL 19 and the eight migration checks on a disposable database.

Python review uses the launcher interpreter. For JavaScript, supply the
approved Node executable with `--node-runtime`. For C#, supply a .NET SDK
version directory and a matching runtime and reference pack, for example
`--dotnet-sdk "C:/Program Files/dotnet/sdk/10.0.405" --dotnet-framework 10.0.16`.
`status` reports the queue and its recovery state. Reopen the same private
directory with the same install prefix. For a recovered input, use `resolve`
with its item ID after checking the interrupted task.

With Python and Node installed, run `python tools/development-kernel/tests/e2e.py PATH_TO_BUILT_KERNEL`
to independently execute the emitted programs against a holdout case.
Set `language` to `csharp` to emit C# source for .NET 10. The CLI returns the
same interface, system plan, and source contracts as the managed adapter while
reporting that managed acceptance and independent QA are unattached.

Inputs are bounded, with named metrics, up to four filter/map steps and
sum/count/min/max reductions. Independent expected cases, including empty
and nonempty arrays, are required. Unknown operations are rejected rather
than invoking a model. This is a small extensible domain, not arbitrary
language or framework synthesis.

For the stateful domain, use `domain: "records"`, a bounded name/language
and independently specified examples. Inputs are ordered put/get/remove/count
operations; outputs are the final ephemeral map and one result per operation.
There is no storage, network access or automatic model decision in this crate.

For `domain: "workflow"`, supply `initial`, `states`, and `transitions`
as a list of `{"from":"draft","event":"submit","to":"pending"}` objects.
Examples are event arrays with expected final state and trace; they must
cover every transition and every state. A graph with conflicting edges or
invalid expectations is rejected. The runtime is a finite state-machine CLI,
not a full UI, API server or game. The same code is consumed by the managed
deployment adapter; this standalone interface deliberately does not execute
or claim managed acceptance.

For `domain: "grid_game"`, give the board `width`, `height`, `start`, `exit`,
`walls`, ordered `beacons`, and starting `energy`. Each example provides
a move list and an expected snapshot containing `position`, `energy`,
`lit`, and `status`. Include an empty list, a winning route, and a route
that exhausts the energy. The emitted Python or JavaScript CLI runs a
fresh game for each JSON move list.

For `domain: "package_release"`, supply a name and `language: "python"`.
Generation emits a client for the
[PyPI JSON API](https://docs.pypi.org/api/json/#get-a-release).
Save the emitted source to `app.py` and run `python app.py --fetch`. Pass a
JSON object with `project` and an exact published `version` on standard input.
The client returns the normalized project, version and Python requirement.
The generator itself needs no network access.

For a Python workflow blueprint with `domain: "rest_api"`, the kernel emits
an approval lifecycle HTTP service. Save the feature source as `app.py` and
run `python app.py` to start it on the printed local port. A JSON event array
sent to `POST /evaluations` returns the final state and trace. The
`GET /health` route checks availability. The listener binds to IPv4 loopback.

For `domain: "postgres_database"`, set `language` to `postgresql` and supply
a table `name` and `title_limit` from 16 to 120. The feature artifact
contains the SQL migration for a PostgreSQL 19 work-item table. The CLI
returns the SQL for separate review and execution against an isolated
database.

Use `domain: "workflow_ui"` and `language: "javascript"` with a finite
workflow graph and independent examples to emit an interactive HTML page.
Save the feature source as `index.html` and open it in a browser. Available
actions follow the current state, and Reset workflow restores the starting
state.
