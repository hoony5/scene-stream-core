# Scene Stream (0.1.0)

Local screen/voice assistant with a single Rust state owner and opt-in
native platform and tool adapters. A local development prototype; this is a review-only source candidate, not an installed product.

## Install the source checkout

Run these commands from the checkout root with stable Rust, Python and the
platform linker installed. Use PowerShell 7 and the MSVC build tools on Windows.
Choose an unused install directory under an existing writable parent. The
examples use a directory in your home folder. Set `SCENE_STREAM_PREFIX`
to choose a different location.

### Windows

```powershell
$prefix = $env:SCENE_STREAM_PREFIX
if (-not $prefix) { $prefix = Join-Path $HOME 'scene-stream-0.1.0' }
python tools/install_checkout.py "$prefix"
```

### Debian

```sh
prefix="${SCENE_STREAM_PREFIX:-$HOME/scene-stream-0.1.0}"
python3 tools/install_checkout.py "$prefix"
```

The installer builds both Rust CLIs from their lockfiles, verifies them with
a temporary lexicon and runs a generated program with a known result. The
executables are under `bin` in the selected directory. If the build or smoke
check fails before publishing, retry with the same prefix. The installer
rejects an existing prefix.

## Generate and verify a Python program

Keep the same shell and checkout directory after installation. Run the
commands in a checkout where you can write `generation.json` and
`generated-count.py`. The prompt asks for a deterministic count of positive
values.

### Windows

```powershell
'Create a Python program to count values greater than 0' |
    python examples/develop_standalone.py "$prefix" |
    Set-Content -Encoding utf8 generation.json
python -c "import json, pathlib; data = json.loads(pathlib.Path('generation.json').read_text(encoding='utf-8-sig')); pathlib.Path('generated-count.py').write_bytes(data['artifacts']['feature']['source'].encode('utf-8'))"
'[-3,0,4,6]' | python generated-count.py
```

### Debian

```sh
printf '%s\n' 'Create a Python program to count values greater than 0' |
    python3 examples/develop_standalone.py "$prefix" > generation.json
python3 -c "import json, pathlib; data = json.loads(pathlib.Path('generation.json').read_text(encoding='utf-8')); pathlib.Path('generated-count.py').write_bytes(data['artifacts']['feature']['source'].encode('utf-8'))"
printf '%s\n' '[-3,0,4,6]' | python3 generated-count.py
```

The expected output is `{"result": 2}`.

For agent integrations, send one UTF-8 request line on stdin and read the
JSON response on stdout. It includes `artifacts.interface`,
`artifacts.system` and `artifacts.feature.source`. The launcher reports
`model_requests: 0` and `execution_authorized: false`. Review the emitted
source and verify it separately before running other generated programs.
For supported domains, see the [development kernel](../tools/development-kernel/README.md).

## Selected-window commands on Windows

The commands below use example paths. Set the executable path to match
your install prefix and choose a writable output directory for the bridge.


Build the optional UI Automation bridge from the same checkout with the .NET
10 SDK. Running it requires the .NET 10 Windows Desktop Runtime. Pass the known process ID and its exact top-level window handle with a
registry containing the intended read selectors.

```powershell
dotnet build native/windows/SceneBridge.csproj -c Release -o D:/tools/scene-bridge
& 'D:/tools/scene-stream-0.1.0/bin/scene-stream.exe' commands registry.json 'D:/tools/scene-bridge/SceneBridge.exe' PID --read-window HWND --partial-only
```

Replace `PID` and `HWND` with positive decimal integers from the selected app.
Supply a JSON request such as `{"id":1,"text":"read folder address"}` on
standard input, with an exact alias from the registry. The Windows bridge
limits readings to the selected window and denies writes. An unavailable
selection or uncertain identity is rejected. A model provider is optional.

## Text-only development quick start (FS-103)

Use Windows with stable Rust (edition 2024), the native build toolchain and
Python with Tk. No account, GPU, microphone, display capture or model key
is needed for the deterministic checklist example:

```powershell
cargo build --release --locked
$engine = (Resolve-Path target/release/scene-stream.exe).Path
$scope = Join-Path $PWD 'target/checklist-demo'
New-Item -ItemType Directory $scope
python -c "from pathlib import Path; Path('target/checklist-demo/scope.marker').write_bytes(b'scene-generation-v1'+bytes([10]))"
& $engine lexicon seed "$scope/lexicon.db"
python examples/voice_queue.py --engine $engine --lexicon "$scope/lexicon.db" --profile "$scope/profile.db" --queue-db "$scope/queue.db" --generation-root $scope
```

Enter `create checklist with search`, then `add sort` or `remove search`.
The native engine publishes local immutable revisions only inside the
explicit scope. Optional independent ontology and portable-harness
connections are documented in FS-101 through FS-103 below. The prototype
is not a general arbitrary-framework developer or a managed AI worker.

**Distribution scope:** this source release excludes internal Git history,
local evidence, captured content, model weights and private configuration.
Physical microphone, Qwen, endurance and FHD/4K 120 FPS verification are
not completion claims of this text-only feature gate.


## Local integration

### FS-100 - queued development deltas (Windows text path)

`examples/voice_queue.py --engine ABS_ENGINE --lexicon ABS_DB --profile ABS_PROFILE --queue-db ABS_PRIVATE_DB --generation-root ABS_OWNED_ROOT` starts the queue UI. Create the dedicated root and write the exact marker `scene-generation-v1` followed by LF to its `scope.marker` before launch. Optionally provide `--executor-manifest ABS_MANIFEST` for explicit existing fixed-scope capabilities. The approved executors run automatically by default; without a registered scope execution is not authorized. Queue input waits for the current mission; Steer for recognized checklist feature changes preserves the current generation and schedules changes in input order after the next completed revision. Other steer inputs retain the existing cooperative cancellation semantics.

The initial closed development domain is checklist Create/Add/Remove with Search/Sort/Filter. Example: `create checklist with search`, then `add sort`, `add filter`. The Rust contract drives HTML and Python CLI emitters. Each accepted change creates a verified immutable revision; duplicate feature changes are no-ops. The queue exposes six-axis capability metadata, with authority external and unspecified purpose unknown. Unsupported features clarify rather than execute arbitrary model output. Editor launch, arbitrary frameworks, external app bindings, microphone/ASR and unrestricted language generation are not provided by this initial domain. Generated HTML runtime item data is not migrated between revisions. The existing partial-only commands entry remains separate from the queue adapter, not an implicit model fallback.

### FS-101 - optional portable harness (standalone or integrated)

Standalone needs no other repository or harness. The existing Rust contextual
JSONL interface supplies finalized unbound mission plans to embedding hosts;
the existing queue UI and approved generation/fixed executors work as before.

Integrated mode uses the public offline `boiled-lightweight-harness` executable
built from its own locked checkout. An operator verifies and pins the local
binary's SHA-256 and adds `--portable-harness ABS_BINARY --portable-sha256 SHA256`
to the existing queue invocation with an approved executor scope. Only numeric
task IDs and dependency edges cross the process boundary. The existing public
`ballistic/order` operation checks the graph; its order is independently
validated without changing the native queue, execution permissions or schedule.
A missing or incompatible executable, invalid graph or timeout blocks execution
rather than silently switching to standalone. No model request is made.

A host may also pass an actual finalized unbound Rust mission plan as UTF-8 JSON
on stdin to `python examples/harness_bridge.py --harness ABS_BINARY --sha256 SHA256`.
The `scene-stream.harness-handoff.v1` response contains ordered task IDs and
explicit non-authorization metadata only. It does not dispatch a task. This is a
portable graph projection adapter, not a managed Agent Flow worker connection,
ontology integration, or unrestricted natural-language development runtime.

### FS-102 - optional local ontology review

The ontology remains its own checkout-bound native CLI, with its original
registry, meaning contracts, feature-spec lenses and activation owner. Scene
Stream is independent by default. To use the optional local semantic reference,
build the existing ontology-native from its approved checkout and verify its SHA.
Have its operator explicitly admit REVIEW_ONLY or an already approved ACTIVE
configuration, export the exact pin from `communication-catalog --view summary`,
and provide a dedicated private scratch directory marked with
`scene-ontology-review-v1` followed by LF. Do not copy private definitions into
the public harness. For the optional personal map pin use the exact pin from
`communication-catalog --view work-map`; it selects work-interpret instead of
generic interpret. Do not activate an owner as a side effect of this integration.

Add `--ontology ABS_NATIVE --ontology-sha256 SHA --ontology-registry-pin ABS_PIN_JSON --ontology-scratch ABS_PRIVATE_SCRATCH`
to the existing queue command. Optionally add `--ontology-work-map-pin ABS_MAP_PIN_JSON`,
`--ontology-namespace` and `--ontology-slice` for an explicit scope. Reviews run
only when a finalized queued item is dequeued; previews stay local and never
call ontology. A candidate is advisory and cannot initiate a task. Unsupported
means the existing determinate native plan may proceed; other unresolved or
unavailable responses hold dispatch for explicit revision/discard. No implicit
model fallback. Existing public-harness integration is independent and sends
only the numeric dependency graph.

For a headless caller, run `python examples/ontology_bridge.py --ontology ABS_NATIVE --sha256 SHA --registry-pin ABS_PIN_JSON --scratch ABS_PRIVATE_SCRATCH`
with UTF-8 JSON `{"text":"next","source_ref":"INPUT-1","context":{}}` on stdin;
optionally select `--work-map-pin`. The returned native semantic message or
unresolved candidates are wrapped in `scene-stream.ontology-review.v1` without
granting authority. The full utterance is local to the explicit private review
directory, removed after the process exits, and never sent to the public
harness. Private ACL and local disk protection remain the operator's responsibility.
Abrupt host/process death can leave an owned review file; normal-exit cleanup
is verified, crash cleanup is not. Never sweep unrelated temporary files.
Feature-spec snapshot authoring, actual source/AST binding and managed Agent Flow
execution are separate existing boundaries, not implicitly provided by this port.

### FS-103 - automatic reference review for the existing checklist domain

In addition to FS-102 options and an approved generation root, provide
`--feature-template ABS_AUTHORING_TEMPLATES_JSON --feature-template-sha256 SHA --feature-source-sha256 SHA_OF_FORMAL_SPEC_MD`.
The template is the exact existing ontology owner's template, not bundled
with Scene Stream. From the finalized Rust typed delta, the adapter authors
the twelve-lens request and invokes its native feature-spec review. A HOLD,
drift or an unavailable reference prevents generation. With an updated
portable harness the local host forwards only the SHA-256 of the ready
review and the numeric DAG. The original Rust generator runs only within
the approved queue scope and still owns immutable output. The optional
adapter observes the generated Python feature AST and HTML control IDs and
returns their SHA-256 pins. No model requests, permissions or arbitrary
source operations. The current adapter covers only checklist create/add/remove
and the known Search/Sort/Filter feature set. No general AST dependency graph,
arbitrary stack generation, full runtime proof, managed dispatch, cross-host
activation or public distribution is implied.

With this feature gate enabled, a deterministic native generation plan does
not need a separate generic communication review. Personal-map mode keeps
its distinct communication review; unsupported/non-generation input keeps
the original routing rules.

### FS-104 - optional actual managed development

The queue also recognizes bounded integer-metric requests, for example
`create a python program to sum values greater than 0` or
`create a javascript program to count values less than 2`, and explicit
`develop blueprint { ... }` typed intake. A registered local managed Host
emits, checks and accepts interface, system and feature artifacts in order.
Unknown metric operations/languages clarify without execution.

The existing QueuePanel takes `--managed-development ABS_HOST_EXE`,
`--managed-development-sha256 SHA`, `--managed-development-config ABS_CONFIG`
and the existing owned `--generation-root`. The authorized Host must support
`agent-flow-local-development` and run with its provider disabled; its
operator selects Python/Node runtime executables. The private Host or
ontology data is not bundled. See [the standalone kernel](../tools/development-kernel/README.md)
for independent source emission; it does not perform managed acceptance.

### FS-105 - two registered development domains

The native queue and standalone kernel cover integer pipelines and ephemeral
record state. Example: `create a python program to manage inventory records`.
Python and JavaScript adapters accept ordered put/get/remove/count operations.
This is an in-memory command-line program, not a persistent application.

An optional operator-pinned Codex adapter can answer exactly one unresolved
metric-reduction slot. Configure `--generation-slot-codex ABS_CODEX_EXE
--generation-slot-sha256 SHA --generation-slot-root ABS_SCOPE` alongside the
authorized managed Host settings. The advisory scope requires a separate
`scope.marker` with `scene-semantic-slot-v1` followed by LF. Known inputs
require no model; unsafe, unsupported or low-confidence input clarifies.
Only a bounded phrase and enum choices are sent. The private Host and its
approval/evidence system remain external. The integrated scripts require
that separately installed Host; the standalone tests require only Rust,
Python and Node.

### FS-106 - finite workflow IR

The registered Python/JavaScript workflow adapter supports custom state and
event graphs plus UI-navigation, API-lifecycle and game-flow presets.
These generate CLI state machines, not complete applications. The native
queue can bind one additional transition to an active managed workflow:
`add transition paused quit to finished`, then select Steer. The revised
contract is persisted in the queue and independently validated by the
external FS-106 Host after the original finishes. Existing artifacts remain
immutable. The optional bounded purpose advisor and short-lived exact
semantic choice cache never grant execution authority.

The standalone kernel includes the same workflow IR and requires no Host or
model. See its README and actual Python/Node holdout test.

### FS-107 - scoped portable discovery

An operator may use `windows_inventory.py --portable-root ABS_DIR
--portable-depth 2` with its owned state file. Depth zero is the default;
maximum depth three and 4096 total entries. The cache rejects scope changes,
skips junctions, retains data on collection failure, and never authorizes
execution. Catalog verification requires the exact scoped path and pinned
hash.

## License

Scene Stream Core is covered by the [Apache-2.0 license](../LICENSE).
Imported standalone material retains its [MIT notice](standalone-MIT.txt).
See the [license review](standalone-license-review.md) for dependency terms.
