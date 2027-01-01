# Scene Stream — mathematical contract framework
Status: normative design + proof candidates; Rust refinement tests are independent bounded checks, not a deductive proof.
Upstream: https://github.com/anthropics/rattle @ 3237c1496bb7566637d2bacf51c67d8c984d4e56.
Scope: streaming and persistence contract; deductive reference kernel is pure only; macOS AX/Swift, GPU damage coverage, clocks, IPC, scheduler and LLM are external assumptions. No Rattle theorem covers the production Rust/Swift binary.

## Abstract state
S = (N, O, T, q, Q, C, H), where:
- N : Id ⇀ Node, finite map; Node = (id, parent: Option Id, role, bounds, flags).
- O : Id ⇀ Scope, a partial function with dom O = dom N.
- T : Id ⇀ ℕ, last accepted change time in milliseconds, dom T = dom N.
- q ∈ ℕ is the committed delta revision; Q is a sequence of (revision, operation);
  C ∈ ℕ, C > 0; H holds the prior non-idle strategy per scope.
- Parent graph has edges child → parent when parent is present. Every edge has an endpoint in N; following parent terminates. Thus N forms a forest (not necessarily a single rooted tree).
- In implementation q uses u64; unbounded abstract q refines Rust only while q + |Δ| ≤ u64::MAX; exhaustion currently panics, not certified.

## FS-01 — authoritative snapshot, ownership and atomicity
Given scope s and an ordered batch B of distinct nodes, candidate N' = remove_scope(N,s) ⊎ map(B).
Defined iff B's ids do not belong to a different scope, and the candidate forest invariant holds.
Invalid input returns error with logical state and ring unchanged (internal scratch and last clock may change).
If defined, Δ = Remove for old scope ids absent from B, then Upsert each node in B differing from old N.
Each id appears at most once in Δ. Remove order is unspecified; upsert order is input order. Consumer must apply whole committed interval before exposing state.
N' is exactly replay(N,Δ); no unchanged node is emitted. Membership and forest hold after successful transaction.
A partial patch P requires distinct ids in existing scope and exact existing parent and role; updates fields only. It cannot change ownership/topology. All checks precede mutation.
Bindings: Scene::replace_at, replace_full_inner, patch_at. Proof status: model/refinement test; general deductive proof OPEN.

## FS-02 — bounded journal / resynchronization
emit sequence Δ of length k: q' = q + k; Q' = last_C(Q ++ tag(q+1,...,q+k,Δ)).
Invariant |Q| = min(q,C), ids strictly contiguous in [q-|Q|+1,q].
For committed cursor r: replay accepted iff r≤q and q-r≤C. Accepted output exactly ordered revisions r+1...q; otherwise explicit ResyncRequired. Coherent snapshot = (q,N) read under same single owner transaction.
Safety is independent of delivery/polling rate. Consumer replay may be transiently inconsistent during a batch; publish only after whole interval. No claims about arbitrary mid-transaction cursor or lock-free concurrency.
Bindings: Scene::emit, Scene::since. AnTT cursor arithmetic / Rattle guard candidate. Full functional ring refinement OPEN.

## FS-03 — independent density and policy
Semantic same-membership density d = |{i∈scope | before(i)≠after(i)}|/|scope|.
For patch, denominator is entire scope, not packet size. Structural change takes priority, and density is intentionally absent for changed topology.
For total t and count c, valid iff 0≤c≤t. bps(c,t)=0 if t=0; otherwise floor(10000c/t), in [0,10000].
Default strategy: Structural if structural; else Idle if c=0; else Dense iff bps≥(3000 if previous Dense else 5000); Sparse otherwise.
Prior non-idle state retained across Idle. Thresholds are policy settings, not physical constants. Correctness does not depend on choosing fastest route.
Bindings: Density::new/basis_points, Policy::choose; Scene metadata. AnTT arithmetic and Rattle classifier candidates. Full refinement OPEN.

## FS-04 — generations / clocks
Given an existing node i, age(i,t)=max(0,t−T(i)).
Gen(age)=0 if age<250; 1 if age<2000; 2 if age<30000; else 3, in ms.
No change -> age nondecreasing for monotonic time. Accepted changed node resets T to max(last accepted clock, input time); removal removes T.
Generation is a lazy classification, not authorization to discard changes. No scan required to promote. Node classification does not require a periodic sweep. Independent storage scheduler is specified in FS-07; hard real-time liveness OPEN.
Bindings: policy::generation, Scene::generation_at/emit. Generation reference in AnTT and Rattle.

## FS-05 — visual union / pixel tolerance
Display D = {0,...,W−1} × {0,...,H−1}. Damage U = D ∩ union of half-open rectangles.
damage count = |U|, independent of order/duplicates. Actual RGB changed count inside candidate U = |{p∈U : max over B,G,R |a(p)-b(p)| > tolerance}|. Alpha excluded. If no damage list, U=D.
0≤actual≤damage≤WH. Exact for supplied region; global exactness requires all changed pixels are covered by U. BGRA8 packed lengths exactly 4WH, no row padding. FS-13 connects native compositor tile changes separately; this exact pixel-tolerance function is not the tile metric.
Bindings: policy::damage_density, pixel_density_bgra. Independent finite bitmap oracle; general geometry theorem OPEN.

## FS-06 — adapter boundary / liveness
Native provider may omit AX events, reject reads, change graph concurrently. A full snapshot is authoritative only if enumeration is complete. Property patch requires verified membership and parent/role, and a follow-up reconciliation (currently 100ms scheduled after patch, not a hard real-time guarantee).
A successful complete snapshot converges to its sampled state. Eventual convergence requires event delivery or subsequent successful reconciliation, plus a quiescent or consistent source; no guarantee when OS stops reporting.
Capture/permission, external process and events are not included in Rattle's pure proof target. No secret/text capture.
Bindings: native/Mac.swift, main LineAdapter. Fixture evidence; proof OPEN.

## Proof discipline
No postulate, axiom, unchecked proof, admitted hole or weakened claim to obtain green. Runtime tests and formal proof verdict are separate. A theorem of Rattle reference kernel is not a theorem about Rust unless a refinement relation is separately proven. The current framework binds obligations to concrete APIs using integration tests; source-to-MIR Rust proof is OPEN. Time/space resource bounds are measured, not proved.

## FS-07 — durable event prefix and GC scheduler
For session j, q is accepted revision, d is SQLite committed revision, P is the pending ordered batch suffix. While healthy: 0 ≤ d ≤ q and P = Δ[d+1..q]; P owns full batches independently of the bounded live ring. A batch exceeding C must still be recorded in full. Bounded channel applies backpressure, never drops; a process crash can lose the uncommitted suffix. On restart new session identity is mandatory; prior sessions are historical, never asserted live. Transaction either advances d by a contiguous whole batch interval and updates event rows, node projection and minute counts together, or changes none. A recorder failure is fatal, not a retry with silent gaps. Current state is replay of committed events; deleted nodes retain tombstones and last known metadata. ID scope is (session,id); no cross-session identity inference.
Scheduler uses elapsed monotonic time: flush by 16ms from first pending batch or 256 events (whole batches; not a hard deadline); cold maintenance every 2s, stable passive WAL checkpoint every 30s. Missed periods coalesce into one invocation. Generations of live nodes remain lazy FS-04; maintenance jobs are independent of per-node age. Each collection removes at most 2048 raw events older than session retention, already represented by committed node projection and aggregate. Aggregates and known nodes are retained until explicit database deletion; raw exact replay beyond retained prefix is not promised. Default 24h retention per recording session, metadata only; no screenshot/text/credentials. SQL clock is wall time clamped within a session; wall clock jumps can affect expiry. Disk-full/SQLite failures stop recording; no claim of lossless process crash or hard bounded total DB size.
Bindings: Scene delta capture, Recorder, Store, Schedule. Proof obligations: contiguous prefix, whole-batch commit, count conservation, bounded prune, no deletion before projection; Rust tests + Rattle scalar candidate, full SQLite refinement OPEN.

FS-07 compact SQLite group-commit refinement: once the existing flush trigger fires,
the writer may consume already available FIFO whole batches until it has eight
pending batches (or the queue is empty, disconnected, or finishes). No waiting
for future batches, no changed threshold/deadline, no event coalescing or loss.
The channel capacity remains eight; under sustained load up to eight queued
batches plus eight grouped batches may be uncommitted (small batches accumulated
before the existing trigger retain their original bound). The atomic commit is
one ordered whole-batch prefix, including projection and counters; a failed
group rolls back its entire prefix, not just the last batch. Clean finish drains
all accepted batches. FULL synchronous durability, retention and pressure rules
are unchanged. SQLite cache target and auto-checkpoint threshold are bounded
configuration hints, not a hard memory or WAL size guarantee; readers may delay
checkpoints. Raw SQLite and PostgreSQL transaction cadence are unchanged.
For SQLite compact groups containing only upserts, classify the first change
of each ID against the committed projection and every later change against the
exact preceding in-group node and scope. Write the final node once, with the
first observation timestamp for new rows and last timestamp/revision for all
rows. Existing first timestamps and tombstone resurrection semantics stay
unchanged. All raw rows, geometry counts/first/last and activity counts are
still emitted in event order; the transaction-local map is discarded at commit
or rollback. A group containing any removal uses sequential projection updates.
For compact SQLite pressure, raw rows are deleted through the sequence of the
nth oldest existing raw row (or all if fewer); it is an ordered-row cutoff,
not sequence arithmetic, so summary gaps cannot over-prune. Only when the
transaction's rollup counter proves none remain may the empty rollup deletion
be skipped. PostgreSQL pressure SQL is unchanged. Deferred raw upserts in a
folded group are inserted in original order with one prepared statement.

## FS-08 — read-only agent query boundary
Queries use fixed parameterized procedures with explicit session, bounded result count and depth; never accept arbitrary SQL. A query observes one SQLite read transaction and committed data only. Node IDs are fixed-width hex encoding of u64. `sessions` exposes committed revision and raw-pruned count; session ending is recorded only on clean drain, missing end is not proof the process is alive. History is raw retained events; minute counts are exact accepted-operation counts, not historical graph snapshots. Known nodes are last observed changed values, not continuous presence measurements. No cross-session aggregate identity. Tool output contains metadata only. Bindings: query CLI and skills/scene-memory/SKILL.md. End-to-end external agent invocation OPEN.

## FS-09 — opt-in density compaction and pressure GC
Raw mode FS-07 is unchanged. Compact mode accepts every delta in order, but for an upsert whose preceding live node has identical scope, parent, role and flags, and only bounds differ, store a geometry summary instead of a raw row. First observation, removal, resurrection, parent/role/flag change remain raw events. Bucket k=floor(clamped timestamp/1000), key (session,node,k). Each summary is (count, first revision and bounds, last revision and bounds), folding disjoint ordered inputs by summing count and retaining first/last; if a lifecycle or structural change occurs within a bucket, geometry summary can span it and cannot represent a continuous path. Node projection and activity still reflect every accepted operation. Let d be committed, s summarized, p raw pruned, g live summary rows: raw_count=d-s-p, each summary count is positive, total live summary counts ≤ s. Every commit atomically advances counters/projection/activity/summary. Compact session row budget B>0 bounds raw_count+g after each successful commit. Under pressure remove oldest summaries first, then oldest raw events; count and last state are preserved, exact history and older structural events may be unavailable. No pressure deletion of prior sessions. Raw age prune retains existing FS-07 semantics. SQLite main-file max pages on compact writer defaults to 256 MiB; not a hard bound on WAL or other writers, failure stops recording. Known state and activity are never quota-evicted. Existing v1 is migrated transactionally to v2 on write; all prior raw history preserved apart from existing age policy. Raw mode continues exact journal semantics. Proof obligation: scalar budget arithmetic and fold conservation; full SQLite proof OPEN.

## FS-10 — typed command router and bounded execution
Intent tree: IO → Create/Read/Update/Delete; Action → Execute/Control. Every registered skill has exactly one typed leaf and explicit effect, target selector, argument contract, primitive and postcondition. A direct exact skill key bypasses the model entirely; any classification question with exactly one option skips the model for that step. Ambiguous candidates are classified via at most 2 root options, 4 leaf options and 4 compatible skill options; larger sets abstain. A provider is advisory and may only select an existing option; invalid/low-confidence selection is no execution. At most four explicitly configured ordered providers may attempt each ambiguous question; no implicit remote fallback. Each question requires confidence in [0.85,1] and membership in the candidate set, or abstains. No generated shell strings. Registry is trusted user-supplied configuration, not model output. Target identity is session-local; resolve uniquely by identifier/role and compatible capability, refresh immediately before dispatch; unknown/ambiguous/stale target fails closed. Commands reference earlier IDs; bounded queue and ID ledger reject duplicate or out-of-order dependencies; only verified predecessors unlock dependents. Side-effect dispatch at most once per command in process; ambiguous timeout/failed postcondition is Unknown, never retry automatically. No durable exactly-once claim after restart. Current screen revision alone cannot prove action success; verify skill-specific postcondition against fresh observation and observed diff, not arbitrary unrelated change. Read is successful only with observed target. Control operations have explicit executor semantics. Cache verified route choice only for same request/observation/candidate set; re-resolve target and capability at every execution. Cache may be discarded without semantic impact. Local provider transport explicit and read-only to model; no global agent registration. Native test selected PID only; no arbitrary desktop action. FS-10 reference obligations: branch bound, valid selection, dependency, at-most-once and conservative failure. Rust checks finite scenarios; deductive Rust/native proof OPEN.

State machine: for accepted command ID i, L(i) ∈ {queued,verified,rejected,unknown,blocked}. Enqueue requires i ∉ dom L, |Q| < 64, |dom L| < 4096 and dependencies D(i) ⊆ dom L. IDs are not reused in the process; dependency edges go from earlier-enqueued to later-enqueued, so the graph is acyclic. Execution requires every d ∈ D(i) to have L(d)=verified. Terminal states never transition. The dispatch count A(i) ∈ {0,1}; no transition from any terminal state dispatches again. For mutation, permit = explicit_write ∧ skill_authorized ∧ unique_target ∧ capability ∧ fresh_identity ∧ valid_parameter. Postcondition checked against fresh observation; postcondition already true means verified with A(i)=0. A dispatched mutation whose result cannot be independently observed yields unknown; an unrelated revision increase alone is insufficient. Caches cannot replace permit or observation. The provider-selection bound is <=4 questions and <=4 attempts per question (<=16 attempts per command), direct IDs require 0. Runtime access/OS changes, timeout of a blocked pipe write, cross-process idempotence and actual model calibration are not covered by the pure candidate-selection theorem.

## FS-11 — standalone deterministic runtime
A trusted startup registry R maps stable command IDs to typed parameter schemas and fixed implementations. Binding is total only on exactly the declared input keys, each valid in its type/domain; references substitute entire typed arguments, never shell interpolation. External process execution is explicit allowlisted executable plus argv, with mandatory explicit write authorization for every process because declared read semantics cannot constrain a subprocess. Relative existing path parameters resolve beneath a canonical configured root; new mode canonicalizes parent and requires absent destination. Both reject traversal and escaping symlinks; TOCTOU/child-process confinement is not proven. No generated executable/path of executable. AX uses FS-10 explicit skills. Recipe is a bounded ordered sequence of registered command calls with whole-argument bindings; all steps prebind and check policy before first action, stop on any nonverified state; no rollback claim. Runtime accepts distinct request IDs within bounded session, never retries unknown. Policy startup allowlist and per-request mutation permission are intersected; triggers disabled unless separately enabled and listed in autonomous allowlist. Mutating triggers additionally require a separate startup write opt-in and must have max_fires=1; all external processes are treated as mutations.
Stream ingress accepts existing FS-01 adapter format in explicitly scoped message; AX command observations use scope 1, event adapter scopes use pid-derived high IDs (separate identities, no dedup claim). Stream changes apply to the same Scene and ring as command observations. Triggers match positive committed diff count in a selected scope, bounded once per matching batch with cooldown and max fire count; no trigger on unchanged input or internal command-induced observation, no recursive trigger. Snapshot/diff (up to 128 events) read cache is bounded to one entry, keyed by exact bound command args and Scene revision; only pure scene read results cached, no stale external process/UI cache. Cache invalidated by any scene change, resync explicitly represented. SQLite recording optional with FS-07/09, ordered captured batches; no command text/arguments persisted. Runtime event source may miss provider events as FS-06. Continuous selected-PID observer is owned by runtime and stopped on shutdown; EOF reports stream_end, subsequent reads are last-known, not proof of live data. No hard real-time guarantee, no cross-process exactly-once. Pure contract candidate: authorization intersection and cache revision equality; full refinement OPEN. AC: same native operations with independent post-state verification; stream replay, trigger suppression, recipe preflight and permission denial, parameter/type/path safety, cache invalidation, SQLite committed cursor, model-free standalone execution.

## FS-12 — bounded conditional recipes, shared identity, adapter isolation and sustained load
Workflow step IDs unique within recipe; references resolve only earlier completed step IDs and bounded JSON pointers to scalar results. Guard is Boolean or equality of two scalar bindings. A bounded repeat (0..32) executes sequentially; last verified iteration result is available, skipped/failed result is unavailable. Maximum 128 potential dispatches per invocation, no recursive recipe. All command capabilities checked before first dispatch; statically bindable steps preflight as before, dynamic result-dependent parameters validate just before dispatch. No rollback or retry of unknown outcomes; dynamic bind failure after a prior successful effect is partial/blocked. Native unified watch mode uses one provider session and one scoped node namespace for event and action observations; full native snapshot serial numbers strictly increasing, stale/coalesced snapshots never overwrite a newer accepted snapshot. Latest full snapshot can coalesce intermediate native notifications; this is not exact capture of every external event. Legacy observation-only and old dual-process interfaces remain separate. Provider object ID is local to PID + adapter process session, no cross-restart reuse claim. Native adapter callbacks and RPC responses use one provider object map; no geometry/identifier matching across processes. OS external process isolation defaults to fail-closed if platform isolation cannot be established; macOS tested Seatbelt restrictions on network, fork/exec, writes outside approved roots, and user-data reads in protected roots; not a complete confidentiality sandbox, TOCTOU and platform limitations documented. Linux bwrap and Windows UI adapter require target OS validation. Runtime input accepts paced frames with commands concurrently offered; single scene owner serializes application and command verification. Accepted frame effects and DB journal prefix must be exact; deadline miss measured, not hidden/coalesced. A 60/120Hz paced metadata load is not 60/120 captured display FPS. Reference/pure proof obligations: bounded repeat, no forward result reference, monotonic observed sequence; native/OS/clock refinement open.

FS-12 optimization: an exact registered read is a single complete sampled observation, no action dispatch. Mutation and model-selected read still require fresh second observation; result is explicitly a sampled value, not a promise of unchanged future state.

## FS-13 — independent read overlap and selected-window visual changes
An opt-in overlapping read is eligible iff direct registered capability is Read, request keys/ID/parameters and policy validate, backend exists, command ledger not full/stopped, and triggers are disabled. A single outstanding read owns the native backend; no other native command, recipe or mutation may execute until it rejoins. The main thread retains sole Scene/Recorder ownership. During its wait it may accept intervening independent stream observations, stopping at the next command, error, or EOF (one deferred message, bounded input queue). A sampled read completion is ingested once through the existing validation path; the prefetched observation is consumed once or discarded and never reused. Command responses retain command input order. Stream acknowledgements may precede an earlier read response, and its reported Scene revision represents commit time, not capture time. No rollback, trigger overlap, simultaneous mutation or hard deadline claim. Failure/EOF does not leave a detached backend. Wall time includes waiting for observation.
Visual capture is an explicitly selected PID/window ID, rate 60 or 120 requested, with fixed maximum 1920×1080 BGRA. Source frame F_k is a complete compositor sample; no idle/incomplete samples counted. Partition identical dimensions into disjoint clipped 64×64 tiles. Tile T changes iff any actual BGRA byte in T differs between F_k and F_(k−1), or first sample/dimensions change. First frame publishes full graph, later samples only changed tiles; flags are monotonic source frame ordinal (not color/hash), bounds are tile coordinates. Bytes are transient in the adapter only; no image file, OCR, window text, audio, or raw pixels transmitted/recorded. Tiles are geometry/visual-change metadata, not inferred accessibility hierarchy. Tile coverage is not exact changed-pixel fraction FS-05. Separate scope PID<<32 + 2, root local ID 0x40000000, up to 1024 reserved child IDs; only capture-source messages may enter this scope, wrong ID/role/parent rejected. AX and visual scopes share Scene revision, bounded ring, and optional durable prefix, not object identity. Source capture EOF is failure, permission must already be granted, no display-wide fallback. Hardware/source may deliver fewer frames than requested; sample-gap accounting cannot establish capture of all physical frames. Native byte comparison and async refinement not deductively proved; finite tests and actual source fixture evidence separate.

## FS-14 - selected-window Windows/X11 capture and row-wise exact diff
Preconditions: explicit positive PID and window ID; requested frequency in {60,120}; dimensions 1..1920 by 1..1080, valid BGRA row stride >= 4*w, no revision wrap. WGC checks HWND owner and retains process identity; X11 requires XRes 1.2 local PID equal to selected PID (no _NET_WM_PID trust), mapped window and supported XRGB format; alpha is normalized to opaque. WSLg PID namespace discrepancy is rejection, not permission to capture other targets. X11 reads visible window content; obscured regions are not a reliable visual oracle. X11 server and clients are trusted; PID recheck is not an atomic XID lifetime lock. Windows window resize fails closed; Linux same-window dimensions may change and trigger full snapshot. No physical display fallback. Native Wayland is not implemented.

Let B_k(y,x,c) be normalized byte c of complete sample k, T_{i,j} its clipped tile. For same dimensions, R_k(y) = OR_{x,c}(B_k(y,x,c) != B_{k-1}(y,x,c)). D_k(i,j) = OR_{y in tile row}(R_k(y) AND OR_{x in tile col,c}(B_k != B_{k-1})). Full sample => all tiles changed. Since the inner predicate implies R_k(y), this is logically equal to FS-13's exact tile-byte predicate. Skipping an equal row is therefore exact; updating only unequal rows leaves prior == B_k. Row padding is outside the domain. Each changed tile emitted once in row-major order; no hash collision or approximate threshold. Sample ordinal increments exactly once; unchanged sample emits empty patch. Bound: one normalized prior buffer <= 8,294,400 bytes, <=510 tile flags; native GPU staging/OS capture buffers excluded. Verification mode has independent extra reference buffer and full scalar byte scan, not enabled for production timing. No raw pixels serialized or persisted. D_k is tile identity, not count of changed pixels.

WGC callback and X11 polling sample rates are not hardware refresh rates; X11 may sample the same displayed contents repeatedly. Timing acceptance: measure exact same deterministic source inputs at requested pacing and separately actual capture source; deadline is 1/hz from scheduled time, not just tile processing duration. Rattle proof target is only row-skip Boolean refinement; native memory and clocks are external assumptions. Full deductive refinement remains open.

## FS-15 - Korean text and explicit audio input, bounded intent resolution
Input is UTF-8 text (max 4096 bytes, no control characters). Trusted explicit registry has 1..256 anchored templates (literal or exactly one unsigned decimal slot parsed into i64); commands are registered IDs, never input-derived executables. Normalization removes surrounding whitespace and terminal punctuation, collapses whitespace and folds ASCII case; no translation, fuzzy correction, semantic inference, or Hangul normalization claim. Let C(s) be the set of distinct (command, typed arguments) produced by complete template matches. State is Missing if |C|=0, Resolved if |C|=1, Ambiguous if 2<=|C|<=4, Conflict if |C|>4 or invalid input. Only Resolved produces a request; other states produce no side effect. Explicit opt-in runtime ingress accepts exactly id and text, then uses normal FS-11 command validation, permission and duplicate ledger; no implicit write authorization. No model is invoked by this resolver; fallback is a future caller decision. Existing JSON commands and streams preserve their contracts.

Speech is an optional file adapter; it owns an isolated local Unix socket and the model process for a batch and stops it on exit. Only explicitly supplied mono PCM16/16kHz WAV files <=60s/2MB; no microphone capture, persistent server, cloud request or raw audio logging in Scene. Transcripts are untrusted text, not authoritative evidence of user intent. Optional English translation produces preview only, not an executable natural-text envelope. Model output can be erroneous; never authorize mutation based on speech. Actual file inference and synthetic voice evidence do not establish human speech accuracy or real-time microphone latency. The proof target is the bounded candidate-count state only, not matching, audio or Rust refinement.

## FS-16 — bilingual semantic dictionary
A trusted dedicated SQLite dictionary maps (language, alias, context) to stable semantic IDs independent of language. Schema v1; atomic initialization into an empty database only. Alias templates compile once into FS-15 bounded router; request IDs and parameters retain FS-11 meaning. No SQL from user input. Dictionary read-only at runtime; no automatic learning of untrusted transcripts. IDs for scene reads are existing capability IDs; recognition cannot authorize a new command.

## FS-17 — contextual ASR vocabulary
For language l and explicitly selected context c, G(l,c) is the ordered prefix of at most 12 registered public vocabulary terms with matching l,c, subject to UTF-8 byte bound 256. Unknown context yields empty. No observed screen content or user text sent to Whisper as prompt. Vocabulary is fixed during the owned ASR batch; a different context requires a new batch. Accuracy and latency are empirical rather than guaranteed.

## FS-18 — deterministic six-slot routing
For resolved existing scene capability, annotate (when,where,who,what,how,why) with immediate, local scene, requester, stable capability ID, IO.Read, unspecified purpose. These represent routing defaults, not inferred personal motivations. Other combinations abstain; no default action on an unknown target. FS-10 root/leaf bounds and FS-15 ambiguity bound are unchanged. No extra execution authority. FS-19 mobile MCP and FS-20 native direct calls/local ASR require independent device transport and app-owned capability verification; no arbitrary mobile cross-app function access.

FS-18 target-only plans: exact YouTube open request without channel yields three nonexecuting candidates (browser/app/terminal), explicit channel yields Unbound until a trusted capability is configured. Unknown or compound unmatched input is Missing. Only a Resolved FS-15 request can reach runtime. Why is never guessed. Current implementation covers scene read and selected YouTube target patterns, not unrestricted 5W1H parsing.

## FS-21 — optional local VAD
Explicit mono 16kHz PCM WAV ≤60s; optional conservative digital VAD skips constant PCM (including exact silence and DC) without model inference. All nonconstant waveforms remain byte-identical, including leading/trailing silence; no threshold or trimming. Empty/no-speech result is non-executable; inference failure remains an error. Neural VAD candidate declined on measured command accuracy regression. No claim of acoustic speech detection on noisy audio or streaming microphone latency.

## FS-22 — resident contextual ASR
One owned Whisper server process per session. Each request uses an explicit language and prompt from FS-17 (including empty to clear). Requests serialized; context changes do not restart the model. No prior transcript supplied as context. Files and request manifest are bounded, no implicit microphone/network input, translation remains preview only.

## FS-23 — direct scene reads
A typed capability (Stats, Node, Diff, Revision, Contains) reads the authoritative Scene through borrowed references. No model, IPC or UI action is needed. Node absence is distinct from resync-required diff. Existing runtime registry and permission checks remain in force; only previously supported read commands are routed through the same implementation. No write capability added.

## FS-24 — optional bounded local model advisory
Exact resolved, unbound, missing and conflict states do not invoke a model; only ambiguity with 2..4 existing candidates may invoke one configured worker once. Output is a candidate index or abstain; invalid/failed output abstains. Advisory choice never emits executable request or authorizes action. Missing candidates cannot be invented. Local model process setup is explicit; no implicit cloud fallback.

## FS-25 — mobile correctness boundary
Physical Android/iOS latency, memory, power and long-duration validation require authorized online devices and an app-owned integration; host compilation, synthetic PCM and mock transport cannot discharge the device obligation.

### FS-25 mobile app-owned ABI (opt-in)
A single-owner opaque handle opens an explicitly supplied absolute lexicon path and uses FS-16/23 rather than duplicating natural-language matching. Valid UTF-8 input ≤4096 bytes; typed call kind is Stats=1, Node=2, Diff=3 with unsigned argument, no arbitrary function name/command. Exact resolution may dispatch an app-owned registered callback once; missing/ambiguous/conflicting/unbound never dispatch. Output cleared on failure; caller owns buffers, lifetime, synchronization and callback implementation. Context glossary has explicit language/context and bounded output ≤256 bytes; native Whisper model remains resident and constant PCM returns no_speech with no decode. No OS-wide app internal access. C ABI compile/link and simulator fixture are independent of physical-device or power evidence.

## FS-26 — observable speech stages (diagnostic)
The serialized ASR request progresses from PCM validation to either NoSpeech (constant PCM, no inference) or Inference, TextReady, then existing intent resolution. Invalid input or inference failure produces no executable transcript. Segment callback marks first generated segment relative to inference start; it is not a live mic partial or authoritative command. Timing-only optional trace stores monotonic wall durations (ms), process CPU duration, count of segments, and -1 for stages not reached. No audio, text, model paths, or inferred intent content is recorded. An invocation never executes a partial. A file fixture excludes capture and endpoint latency; live audio timing remains a separate obligation.

## FS-28 — bounded speech scheduler and preview-only reduced context
One owner accepts explicit 16 kHz mono f32 PCM, chunks of 1..320 samples, finite in [-1,1]. An utterance has an explicit begin/end (caller supplies endpoint; no acoustic VAD claim), at most 160000 samples (10 s), no silent truncation. Overflow/invalid PCM aborts the utterance; a new begin is required. A preallocated contiguous utterance buffer is lossless until finalization (a ring that overwrites would break final correctness). One decode ticket at a time; preview eligible every 6400 new samples, latest cumulative PCM only, no queued previews. End takes priority over previews and schedules exactly one final whole-utterance decode after the outstanding ticket completes. Cancellation invalidates the epoch but does not release the occupied worker until its completion; stale ticket results cannot affect later utterances. Partial text only updates a display when changed; final text must be emitted once even if same as preview. Invalid/error/empty final yields failure, never command execution. Caller may resolve only final text through FS-15/23; scheduler never dispatches actions. Reduced Whisper context 256 (5.12 s acoustic window) is opt-in **preview only** for <=81920 samples; longer input and all finals use the original full context. Preview disables temperature fallback retries and uses a 32-token per-segment cap; final parameters remain unchanged. A nonblocking caller abort callback can request stopping the current preview on endpoint; the worker must still acknowledge completion before final scheduling. Cancellation latency depends on backend checks and is not a hard bound. No crop, no automatic model substitution. Inference and recording are separate caller-owned tasks; capture loss must abort rather than overwrite. Runtime microphone permission and endpoint detection are adapter obligations. Finite tests are not a Rattle proof.

## FS-29 — opt-in macOS live comparison diagnostic
Independent diagnostic only; no action dispatch, no always-on microphone, no raw PCM or transcript persistence. User arms one trial, microphone authorization is required, Siri is invoked through its normal app entry point. Both hear an external acoustic signal; OS capture processing may differ. Scene adapter states: Ready → Armed → Listening → Ending → Final/Failed; Armed may time out, capture loss/overflow fails, final or failure terminates capture. At 16 kHz, power threshold and trailing silence are explicitly heuristic, not ground-truth speech boundaries. Attach the current utterance to a monotonic onset and endpoint; preview/final timing are separate from VAD delay. FS-28 remains the only decoder scheduler; preview never dispatches, one worker, endpoint aborts preview. Siri only reports positively observed public log start/completion/failure; unavailable events/hidden transcript are unknown, never inferred successes. Shared acoustic onset is an estimate from Scene's microphone, Siri log receipt is an observation upper bound, not an internal latency. Comparison never equates failed timeouts with successful completion. Metrics must distinguish current measured values, missing fields, and independent fixture replay. No formal proof or cross-device claim.

## FS-30 — bounded phase metering and exact-first gate
An opt-in process-local meter records monotonic duration in nanoseconds for reached stages only: input parsing, scope validation, diff commit, persistence, observation, deterministic intent, uncertain model selection, binding/authorization, execution, verification and their enclosing totals. Nested intervals are inclusive and must not be summed. Each stage keeps a fixed logarithmic histogram (64 buckets), count, saturated cumulative time, maximum and budget misses; p50/p95/p99 are bucket upper bounds, not exact samples; empty stages have no percentile. No raw text, objects, arguments, model outputs or per-frame allocation is required; the disabled meter allocates no histogram and does not read clocks. A summary is emitted to stderr only when explicitly enabled, never changes normal stdout or executable authorization. Errors retain timings for stages already entered; unattempted stages have count zero. Budget thresholds are engineering targets, not timeouts or correctness criteria. At 60/120 Hz compare full frame observation/commit service time against 16.667/8.333 ms respectively without claiming display cadence. Model budget counts attempted work, not completed inference. FS-24 gates the advisory worker on 2..4 trusted candidates and never executes its suggestions; an exact registered skill token that lacks a target or permission must be rejected, not reinterpreted by a model. Unknown/missing/denied inputs are not automatically promoted to ambiguity. The command engine's existing bounded candidate selection and independent authorization/verification remain unchanged for genuine free-text uncertainty. Optimize only if independent correctness and rejection outcomes agree, paired cold/warm and latency/memory results improve beyond repeat variation, and neither changed-state verification nor resource bounds regress. No autonomous model tuning, auto-deployment, or real microphone performance claim.

## FS-31 — independent bilingual command axes, bounded advisory batch
Exact FS-15 patterns remain first. The same read-only semantic router is shared by CLI, runtime and mobile direct bindings. A trusted bounded alias dictionary (synonym/related relation, stable concept ID, full 1–4 word phrase) is loaded once, including the shipped compatibility dictionary for old v1 databases without the additive axis_alias table. Full input must be consumed; unknown tokens, conflicting fields, unsupported target, negation, and oversized values do not produce a request. Related verbs are not blindly substituted: candidate actions depend on target. Six orthogonal axes are represented independently: who (requester's logical principal, asserted actor, recipient), when (relative mode, optional minute-of-day; not scheduled automatically), where (device and channel), what (concept and numeric parameter), how (FS-10 IO/Action and six leaf intents), why (optional, never guessed). A spoken user/other/system/agent role does not grant identity or authority. Only previously registered immediate local pure scene reads bind directly; plan-only actions, other actor/recipient, device, purpose or scheduling never execute automatically. Runtime may resolve an explicit previous-object reference only from an immediately previous successful natural node read at the unchanged scene revision; reset on intervening requests. A 2–4 step explicit read-only sequence is preflighted entirely before execution; unsupported or mutating steps never begin. Existing registered recipes retain result binding/conditions. A single bounded lexical cache reuses only unchanged complete phrases before the maximum lookahead boundary; always rebind request ID and context; no persistent speech/text log. The exact fast path creates no model worker. Legacy advisor retains 2–4 joint candidates; axis provider accepts up to six compatible tuples in the implemented domain and emits only 2–4 choices per varying axis, one batch envelope with up to two concurrent individual requests. Explicitly selected Jev batch transport sends one SystemOne request for 2..4 varying axes contained in {when,where,what,how}; envelopes containing who, why, or joint retain the individual request path. Single-axis requests retain the existing path. No failed batch is retried or split. Jev remains local by default; a remote Jev worker requires explicit kind, exact HTTPS endpoint, explicit consent and a process-environment credential, pins jev-1.16.0, rejects redirects, and sends only eligible advisory text and options. No implicit network, remote fallback, transcript persistence or credential logging. Attempts count reached axis decisions, not completed inference. Returned choices must match the original candidate set, all axes must agree to exactly one legal tuple and confidence >=0.85 (provisional, no calibration claim for Korean or quantization); suggestion remains advisory, never authorizes execution. Missing model or malformed response abstains. A single-entry advisory cache keyed by exact text and candidate tuple list is reused only for consecutive validated numeric-confidence answers; clear on other inputs or changed scene revision. Cached results have zero model attempts/batch calls and no fresh latency. No autonomous learning, model deployment or Rattle proof claim. Timing includes provider service, not GPU concurrency guarantees.

## FS-33 — independent work taxonomy and lifecycle
A semantic router first preserves FS-31 exact/resolved, conflict, unbound and ambiguous results. Only a missing result may enter the work classifier. A bounded, whole-clause, bilingual action/target grammar matches independently indexed trusted aliases (no arbitrary substrings, ignored unknown text, inferred principal or executable requests). Stable paths are four roots, four groups per root, four leaves per group, exactly 64 paths; workflow stage is NOT encoded in a path. Six domains share the same paths. Unknown/conflicting clauses remain missing; ambiguous paths expose at most four candidates through the existing FS-31 advisory interface; classification alone never binds a command. A deterministic match reports unbound, model_calls=0. Known actor/time/channel/purpose modifiers are explicitly observed, never inferred; task-specific required axes are planning hints (not permission or data validation); omissions remain unknown and options/clarification are advisory. No arbitrary execution, domain policy or workflow completion is inferred from language.
The independent workflow state owns a monotonic revision and initial, middle, finish, feedback stages. Explicit caller events begin, prepared, completed, accepted, revise, reset transition only from the allowed current stage; invalid, stale or duplicate revision events leave the state unchanged. A new work item is classified or matched to an existing registered read before begin; the beginning revision becomes a task ID retained until reset; no execution is performed by this lifecycle. Caller events report progress, not independent verification of actual work. CLI workflow uses a bounded JSONL envelope and the same router. Scope: lexical classification and lifecycle only, no domain-specific integrations or new formal proof.

## FS-34 — compositional work plans and contextual lexicon
FS-33's 64 leaves and independent lifecycle remain unchanged. FS-31 exact registered read sequences (2..4) retain executable preflight; every new compound is advisory only. Bounded text grammar accepts explicit sequence, parallel, condition (then/otherwise or suffix/prefix condition), and repeat (positive count <=100; until requires a separate limit). Maximum 8 leaves, 16 nodes, depth 4, 4096 UTF-8 bytes. A failed/unsupported clause rejects the whole plan; no partial execution, implicit conjunction, inferred condition truth or invented target. Conditions are unbound evidence, never executable predicates. Each leaf uses the same atomic router; strip request/capability payloads from advisory leaves, retain original evidence and typed axes. Mixed legacy sequence retains legacy top-level missing status while work_graph reports classification. Single guarded body exposes its work type. Only complete graphs with 2..4 trusted alternatives on an ambiguous leaf use existing advisory provider; no model for fixed, missing or conflicting clauses. Advice and attempted counts are per leaf, never change authorization or graph completion; unresolved choices wait for the user. No unbounded execution loop is introduced.
Contextual phrase frames match bounded, fully anchored literals with named nonempty slots; independent domain/target anchors must match a whole phrase or explicitly recognized particle, not arbitrary substring; captured text is plan data (not shell or model instructions). Known negative constraints are retained verbatim; direct negation, unknown connectors and conflicting inputs cannot become executable. Pure aliases, task-domain terms, slang and named-place aliases remain distinct from authenticated actor, device and channel. A place mention does not infer the user's current location; no automatic geocoding/permission. Trusted shipped tables load lazily once; ordinary exact requests preserve path. No claimed general language accuracy or formal proof.

## FS-35 — opt-in contextual advisory memory and incremental transcript
FS-34 stable paths and ordinary router remain unchanged. A local explicitly selected profile SQLite file stores bounded, domain-scoped approved verb aliases and named entities (project/company/person), never executable commands, raw transcripts, or inferred authority. Registration validates canonical verbs/targets against shipped work tables; conflicts require explicit replacement (not silent overwrite); the last 512 approved profile changes are recorded transactionally and queryable by domain; same entity ID cannot change kind or canonical domain binding through another alias. Session domain is explicit; runtime scene binding requires an existing node and exact revision and is invalidated on any revision change. Context applies only to missing atomic or missing compound classification, never overrides exact/ambiguous/conflicting input. Expansion is whole-token/phrase, bounded, no arbitrary shell text; outputs are advisory, source evidence is explicit and no request is emitted. References resolve only the last final typed target/entity in the same valid context; missing/stale/ambiguous references stay missing. A person entity is not an authenticated principal or inferred recipient. Input preview is a revisioned per-utterance observation, at most one bounded text and axis snapshot; identical input is not reclassified, axes stable across two observations may be emitted as deltas, revised/removed axes are retracted; final/cancel clears the preview. No model or execution during preview. Existing final model gate remains unchanged. Work glossary adds bounded domain hints from trusted shipped tables; personal aliases/names remain local and are not automatically injected into STT. No implicit application recognition, physical audio or domain execution is claimed.

## FS-36 — macOS voice diagnostic endpoint and transcript visibility
FS-29 live comparison gains explicit modes: Scene-only, paired independent VAD, paired assisted by a positively observed Siri ASR-completion log. Assisted endpoint is externally supplied evidence, not independent Scene VAD or a verified Siri transcript. No Siri text is extracted from private logs. A live trial estimates ambient RMS during the instructed 200 ms pre-utterance period; threshold max(0.012,3×ambient), release max(0.009,1.8×ambient); 600 ms release silence is heuristic. The existing FS-28 160000-sample bound and one-worker rule remain. At capacity, decode only the complete captured prefix as explicitly incomplete diagnostic text, never route it or report success. All valid complete endpoints invoke final decode once; latest partial updates are displayed, first latency remains fixed. Numeric phase metrics record endpoint source, capture duration, voiced duration, thresholds and explicit failure reason/ASR code when available, but never raw PCM or transcript. Siri ASR log completion is not evidence of correct transcription. Fixture mode may supply calibration and a synthetic external endpoint; fixture measures do not prove live microphone or Siri parity.

## FS-36 — bounded free-language candidate refinement (advisory only)
Following FS-15/31/33/34 exact/explicit routes, a missing atomic clause may enter a bilingual cue index keyed by normalized whole-word windows of at most five words, at most 64 words and 4096 UTF-8 bytes. The shipped cue and object tables reference stable work paths and domain semantic IDs; no model-generated IDs, executable strings, or inferred identities. Explicit modifiers are separated before action/target evidence. A known target and action evidence are required; contradictory modifiers, negation, unsupported connectors and over-budget input abstain. The highest-scoring action evidence and longest target evidence form a bounded product; more than four distinct candidate tuples or a single weak cue abstains instead of truncating. A single supported work tuple is unbound and has zero model calls; otherwise only differing candidate axes reach the existing FS-31 advisory interface, subject to existing confidence and joint-membership checks. Missing axes lacking evidence are clarification hints, never inferred permissions. Exact registered reads, compound preflight, approved context aliases, task workflow semantics, and no-execution barriers are preserved. A free match is explicitly labelled source=free_cues; no new authorization or execution path. During an utterance preview, cache only the previous bounded lexical windows; reuse a start position only if its complete lookahead token slice is identical (including end boundary), recompute affected windows, then recompute the small evidence reduction and report stable axis deltas/retractions. Preview never invokes a model; final routing revalidates the complete input; finish/cancel/context reset discard the preview. Observability: preview lexical_scan scanned/reused start counts, model_calls for reached ambiguous axes; no persistent transcript or raw API secret. This is bounded lexical retrieval, not general Korean morphology, open-world inference, or a deductive proof. Timing claims require same fixed corpus and builds; unclassified and false classifications are separately counted.

## FS-37 - verified What context and independent judgment frames
FS-35/36 advisory context is extended only for free-cue work. Existing exact registered commands, compound plans and executable authority remain untouched. A selected object is represented by (approved SQLite domain/entity ID, current scene node, application root, exact scene revision). All IDs are validated against the local approved dictionary and live scene; follow at most 64 parent links to the root, reject foreign PID namespaces, stale revisions, missing nodes and unknown entities. Binding is ephemeral, cleared on revision or context change; on Windows native adapter runtime the foreground PID must match the root PID at binding and continued use, best-effort only, not transactional focus proof. Manual stream mode is explicitly fixture/caller evidence; other OS adapters provide caller-observed app context, not automatic foreground discovery. No arbitrary screen names, text, pixels or private object IDs are sent as model options. Existing explicitly named entities or previous final typed entities are valid only in the current scope; conflicting distinct referents abstain. A title/geometry/active app alone never identifies the target. Filter existing free-cue candidate tuples by unique compatible approved name or a directly marked object phrase; a verified scene focus with explicit grammatical object boundary may correct a longer secondary noun in a strong unbound free-cue plan while preserving action and modifiers and recomputing domain requirements. Weak predicates are not certified by narrowing What. Uncertain axes retain the bounded existing advisor, no authority upgrade or unverified dispatch. Preview is local-only, final revalidates current context; missing/negation/stale input stays advisory or missing. Judgment frames take immutable canonical six-axis evidence (or its delta) and return an independent view; no effect on tool contracts, candidate authorization or model gate. The default 5w1h canonical form is preserved, custom declarative frames partition exactly the six canonical axes into 1-4 groups of 1-4 axes, reject duplicate/missing/unknown axes, and can be applied on final and preview deltas. Additional semantic detectors require trusted Rust Frame implementations; no dynamic execution or automatic inference of arbitrary new axes. Finite tests and paired native CLI benchmarks are evidence, not deductive proof.

## FS-38 - retained identity deltas and independent evidence profiles
FS-35/37 exact-revision binding admission is unchanged. After admission, cache at most 64 ancestor nodes and the last observed scene sequence. On refresh, inspect retained events since that sequence without allocating a diff vector. Changes outside the ancestor set or bounds-only changes preserve identity and advance the binding revision; ancestor removal (even if reinserted), parent/role/flags change, unprovable chain or a ring gap invalidate the entire context. No geometry is used as identity. No event is applied twice; active app mismatch/unknown invalidates native focus. Windows uses the foreground window PID; macOS reads NSWorkspace frontmost application; Linux EWMH X11 uses bounded read-only xprop on a configured display, not a Wayland focus guess. Manual scene mode is explicitly caller fixture. No automatic app selection, microphone capture, or dispatch. Foreground-watch is a bounded PID-only observation. OODA and PDCA own independent revisioned event machines: OODA new observed evidence supersedes any pending decision, oriented/decided/acted require the preceding phase; PDCA planned/done/check_pass|check_fail/adjusted|standardized enforce order, standardization requires passed check. AARRR counts distinct opaque subjects (max 1024; 5 bits each); acquisition precedes activation, activation precedes retention/referral/revenue which are independently ordered; duplicates are idempotent and do not advance revision. Only explicit caller evidence changes state, stale or invalid envelopes leave state unchanged. Natural-language classification can suggest a phase, never assert a completed activity or grant action authority; preview, profile output and model advice do not advance the state. Existing 5W1H and configuration-defined grouping profiles still operate independently. No additional model call or raw identity transmission. Profile state is per process/session, not persistently stored; no sales or retention metric inferred from speech alone. Timing evidence must distinguish native foreground observation, controlled scene replay, and actual speech.
Independent bounded bilingual explicit phase cues are advisory fallback for OODA/PDCA when canonical work evidence cannot suggest a phase; AARRR stage-specific cues also work when canonical work is missing, with multiple cues kept as candidates. The original route, event revision, and execution permissions are unchanged. macOS AppKit is loaded lazily on the first foreground query, never for an ordinary semantic/manual scene process.

## FS-39 — local channel availability and transcription-only adapter
An optional trusted inventory maps stable target IDs to a pair of observed booleans (native application registered, browser handler registered for an approved service). The current semantic grammar identifies YouTube; arbitrary application names require independent approved identity registration. A native scan only queries Launch Services, never opens anything or establishes endpoint/network health. In eligible immediate local requester advisory routes, explicit available channel wins; otherwise app then browser, each at most once. Explicit unavailable app/browser may produce the alternate as a confirmation-required plan; neither available stays unbound; terminal and unknown targets are not automatically substituted. Distinct action candidates survive channel reduction; no channel model question is needed after deterministic selection. No new dispatch permission, no implicit URL or command execution. Snapshot is opt-in, refresh by caller when availability changes. Native Apple Speech uses an explicitly supplied 16kHz mono WAV and installed local language assets, one analyzer per file; no microphone, Siri invocation, translation, model-generated actions or stored spoken data. Batch output is bounded, one final transcript per valid file; invalid, unavailable or failed native requests fall back to existing Whisper only before any output is emitted. No live streaming latency claim. Apple process RSS excludes OS-owned shared recognition services; report separately from whole-system memory, do not infer resource savings from process RSS alone.

## FS-40 — progressive transcription and independent evidence during an utterance
Input is explicit paced or live mono signed little-endian PCM16 at 16 kHz, at most 160000 samples, nonempty; EOF is the only successful utterance endpoint. No sound device is opened implicitly. Apple Speech progressive mode emits ordered revisable phrase hypotheses; immutable finalized phrases are accumulated, volatile hypotheses replaced (including revocation), and only a successful EOF, producer sample-count match and analyzer finalization publish one final transcript. Queue limit 64 input blocks; dropped, invalid, oversized, empty or failed input invalidates the attempt, never silent truncation. Each feed block is at most 320 samples; caller pace/VAD ownership is external. Native adapter uses installed language assets; explicit model installation only. Whisper fallback uses existing resident server for the current utterance, single-flight cumulative previews every >=6400 new samples, final decode supersedes pending preview and sees all PCM. Auto mode retains at most one bounded source utterance for a failure retry; failure after partial retracts by cancel/reset, increments local attempt ID and publishes at most one final. No autonomous microphone, action execution, cross-engine confidence comparison or transcript persistence. Final inference cannot be guaranteed if process/OS fails; failure is explicit.
Each accepted preview revision produces advisory explicit observed deltas across six orthogonal evidence slots from shared bounded longest-match lexical scan (32 words, phrase <=4; unknown words skipped only in this observation). Contradictions retract only the affected slot; unobserved is not inferred, unmatched modifiers and partial numbers cannot grant authority. Cache complete exact token spans when possible; full existing semantic route and stable deltas remain unchanged except nested candidate maps no longer qualify as stable. Independent slot updates are fused in a single local reduction while ASR continues on its own worker; no six redundant model/thread invocations. Existing stable two-revision evidence is distinct from provisional observed_delta and neither is execution-ready. Preview always listen, no model calls or request; an invalid/stale revision is rejected, final revalidates complete text using existing contextual router and optional explicitly configured bounded ambiguity advisor. Missing/uncertain final asks for clarification, never silently executes. Existing FS-39 channel inventory remains optional and applied before advisory gating. Existing Whisper remains default until live quality superiority is established; Apple and auto failure fallback are opt-in. Timing measured with externally paced fixtures, not actual microphone or OS-private Siri; client RSS excludes shared speech service allocations. No proof claim.

Only on the speech adapter path, a word-final comma immediately followed by whitespace or EOF may be removed before routing; original transcript is preserved for display. Numeric or internal punctuation and negation/connectors are unchanged. Independent expected-axis scoring uses the same recorded ASR outputs; no claim this normalization improves ASR CER itself.

## FS-44 — independent work surface, artifact contract and bounded mission lanes
Opt-in contextual mission enrichment preserves the existing six axes, registered requests, and advisory-only authority. Independent area (design/develop/operate/general), tool class, explicit provider, artifact kind/format, and subject reference are derived from bounded bilingual action/target evidence, not app focus alone. A previous unambiguous planned subject may be referenced in the same session; it is a session-local logical subject, not a verified scene object or permission. Explicit context reset clears reference. Unknown, contradictory, conditional/repeated or unsupported negated clauses do not become runnable missions. Explicit no-deploy is retained as a prohibition; no deploying task is generated. Whole utterance is bounded to 4096 UTF-8 bytes, at most 8 clauses; preserve each clause as evidence. Explicit sequential work dependencies, concurrent preparation/reporting and same-subject artifact handoff are independent of six-axis evidence. No implicit external dispatch. A generic web target without a tool distinction exposes only two trusted candidates; optional explicitly selected Qwen4 worker receives candidate-only structured JSON, can suggest an existing index or abstain, cannot authorize or resolve the plan. Determinate plans do not call the worker. Delivery is a versioned typed JSON contract for the selected local model/external adapter; no automatic model execution.
Mission state admits one explicitly started plan at a time, bounded tasks with monotonically increasing revision; atomic claim of all ready tasks, dependent steps become ready only after successful prerequisite evidence, failure/cancel cannot imply success. Each task has independent lane and state; stale/replayed events reject unchanged. Completion requires an asserted artifact kind and bounded opaque reference, not verified artifact existence. Report lane emits typed status snapshots on actual accepted changes, not guessed progress; report completion waits for all non-report tasks terminal. External adapters own authorization, actual work and artifact verification. Audio output begin/end requires matching token; no input preview/final admitted during output, no partial authority, playback must be deferred until an in-flight utterance ends; this is half-duplex feedback prevention, not acoustic echo cancellation. All new events are opt-in, in-memory, no automatic microphone or playback, no persistence. Explicit local TTS adapter may render status WAV on separate thread with bounded queue. Test evidence distinguishes same recorded TTS input, router/classifier, fixture execution and native playback. No new proof claim.

### FS-45 - mission scene focus
Opt-in runtime missions may bind a caller-selected existing node to a design/development surface and bounded canonical target. Binding requires current Scene revision, root ancestry and matching PID namespace; native runtime additionally checks foreground PID. Retained nonstructural deltas advance observation revision; removals, changed identity/ancestry, ring gaps or foreground mismatch invalidate. No opaque ID is inferred from pixels or model output. Bound scene evidence attaches only to compatible non-create tasks in that surface, never transferred to a different tool; dependent artifact IDs remain logical. Invalidated pending plans cannot start and new claims against stale scene evidence fail closed. Running external effects are not rolled back and still require adapter authorization and validation.
Voice generation: an explicit capture_token on preview/final envelopes must equal the active capture token; stale or post-playback callbacks are rejected before semantic parsing. Plain caller text remains independent; this is not acoustic echo cancellation or protection against a dishonest producer. An explicit abort may terminate unclaimed work when no external task is running.
Registered runtime external task handoff requires an explicit approved task/request pair including provider, subject, artifact and action; actual scheduler snapshot must match excluding only state/completion. Scene-bound handoffs require a caller-provided live scene check before command effects. A rejected/unknown command never creates successful artifact evidence. External authorization, OS isolation, independent readback and non-atomic boundary remain explicit.

### FS-46 — mission model availability
For FS-44 candidate-only advisory calls, explicit `index:null` means model abstention; worker startup, transport, model mismatch, malformed response or explicit `unavailable:true` means advice unavailable. Both preserve clarification and unbound execution; neither grants authority. `model_calls` counts attempted calls. Legacy non-mission worker envelopes retain the existing response shape.

### FS-47 — explicit VS Code provider identity
For FS-44 missions, whole-word VS Code, VSCode, Visual Studio Code and explicit Korean variants (including an attached supported Korean particle) indicate develop/code_editor with provider=vscode. Generic code and Visual Studio alone do not imply VS Code. Conflicting design/development evidence continues to clarify, and explicit provider identity never authorizes execution. Reference and dependency identities remain unchanged.

### FS-48 — native Qwen4 candidate request compatibility
FS-44 tool-choice envelope targets the explicitly configured loopback Qwen4 model only. Use a bounded native chat request with JSON index schema, no llama-server-specific cache_prompt parameter, a 384 completion-token cap and the existing 20-second HTTP deadline; request off reasoning but do not assume the provider honors it. The exact model ID and single integer index shape must validate; truncated, invalid or unavailable responses remain unavailable and never execute. Non-mission requests retain the llama-server cache option and 32-token cap. No automatic retry, model switch or authority escalation.

## FS-49 — tool-neutral focus, digital voice QA and Qwen completion budgets
The optional Qwen mission advice completion budget supersedes FS-48's 384-token cap: default 2048, explicit 4096 or 8192 via SCENE_QWEN4_MAX_TOKENS. Invalid settings fail closed. HTTP timeout is 120/240/480 s and the parent worker receive deadline 125/245/485 s respectively; response body is bounded to 1 MiB. This is a completion ceiling, not a request to generate the whole budget, a context-window change or a guaranteed throughput. Final ambiguous choice remains synchronous advisory only; preview and determinate cases invoke no model, existing legacy workers retain their prior deadlines and token bounds, no automatic retries. Model output still contains only an existing candidate index or abstention, never authority.
Scene focus accepts explicit general/document, operate/test_suite, operate/service and develop/service in addition to the existing design/develop target kinds. The area determines the default tool class; provider remains unbound unless explicitly supported. Reject incompatible combinations, preserve revision, ancestry, foreground and retained-diff guards. No tool-specific requirement or implicit dispatch.
The optional digital regression harness synthesizes bilingual text locally, converts each waveform to PCM16 mono 16 kHz, transcribes via the selected local ASR, and feeds the SAME final transcript to paired engines. Independently labeled area/lane/dependency/artifact tuples and direct text controls check the mission contract. Playback/capture token rejection is digital event replay; no microphone/speaker, acoustic cancellation, live partial STT or external tool execution is demonstrated. Tests fail nonzero on contract mismatch. No audio or model weights committed.

## FS-50 — bounded speculative mission advice (opt-in)
With SCENE_QWEN4_SPECULATE=1 and an explicitly configured mission-model worker, two consecutive identical unresolved-clause candidate envelopes for the same utterance may start one background candidate-only request. Preview exposes attempt count but never advice, a runnable plan or request. When speculation is enabled, only the unresolved clause is included in the provider prompt; disabled mode preserves the original full-text provider contract. Local recomputation on the full final utterance is authoritative; reuse only the identical utterance ID and complete clause/candidate envelope, with no intervening cancellation, different candidate envelope, context/scene identity change or playback/capture boundary. Appending other clauses is compatible only when the local final reclassification yields the same unresolved clause and candidates; a guard, conflict, deterministic resolution or changed clause invalidates advice. At most one background request per session and one speculative attempt per utterance. An invalidated in-flight request is drained, never used; if a different final remains ambiguous, the existing ordinary call follows the drain. Determinate final never waits for or consumes speculative advice. No automatic retry of failed identical advice, no claim of shorter latency on a changed ambiguous final. Explicit start/claim is rejected while a new utterance or capture is active; prior already-running work may report completion. No authority is granted by model output. Distinguish new final calls and preview attempts from reuse. Default disabled until explicit opt-in; missing worker means local-only. Worker deadlines remain FS-49.
Optional POSIX resident planning service exposes a user-private Unix socket (0700 parent, 0600 socket), single owner/session and bounded single-line requests; only status, preview, final and cancel. It does not open microphone/screen, execute tools or expose TCP. Caller-owned input only. A local model is explicitly configured; the installed local-only service does not claim a running Qwen gateway.

## FS-51 — incremental semantic judgment and bounded exploration contract

Six fixed axis bits in order who,when,where,what,how,why; equality is exact JSON canonical evidence (no hash collision authority). A session opt-in feed retains at most one current projection and one preceding delta. The semantic location (4), target (12), query (46: When/Where/What/Why) and operation (63) keys depend on explicit masks; recompute only when input masks intersect. Unknown/retracted evidence is represented by JSON null and does not inherit from prior utterances. A stable semantic key is not a verified screen ID, search result, artifact existence or execution permission. Final local classification remains authoritative; no speculative/pre-final change commits. Context bind/clear, identity gaps, cancel and no-speech invalidate prior projection. A reader of the immediately preceding revision receives only changes, an equal revision receives no changes, an older/gapped reader gets explicit resync snapshot, future revisions reject. Feed is process-local, explicit opt-in, no raw audio/text, no external mutation. Current projection is bounded by existing classifier limits. Final routing remains the existing full contextual classification; no preview executable request is reused. Unknown strings or candidate sets remain evidence, never verified objects. Code-workspace adapter and native exploration follow Discover/Locate/Inspect/Verify and independently verify identity, structured state and capture; actual Git/LSP and native UI integrations require separate live validation.

Selection is a separate read-only advisory event: at most 64 caller-supplied candidate IDs with explicit eligibility and bounded unsigned integer metric values. Filter ineligible candidates, then compare one to four distinct ordered metrics; news uses live/latest/views/likes, timeliness, quality, preference and efficiency have independent default orders; caller override is explicit. Cost and duration ascend, other metrics descend, absent values sort last. Exact top rank ties abstain; stable ID ordering is presentation only. Return at most four IDs and an unbound search/rank/select/open|play|inspect/verify outline. No live search, truth assertion about metadata, model call, execution or persistent user preferences. Query events do not consume an utterance ID or invalidate model advice. Resident private socket exposes both read-only operations.

## FS-52 — scoped exploration, environment inventory and code observation
An exploration request is a dedicated advisory event (no request, side effect, model call or utterance ID consumption). Discover environment/foreground/defaults, locate an existing scene object through at most 64 ancestors, inspect only at current scene revision, verify continuity through retained scene events. Any changed ancestor conservatively invalidates (including visual-only change); unrelated changes retain, absent object invalidates, ring gap/future revision returns resync. Verify assumes previously observed scoped identity and cannot confer authorization. Existing scene is the sole AX/UIA/AT-SPI owner; capture remains independent. Native foreground observation reports best-effort PID, Darwin process start tuple and parent, bundle ID when available; not a transaction or a verified stable external identity.
Basic environment returns OS/architecture/available parallelism only. Explicit Mac defaults query reads fixed http/https/mailto handlers, PDF/PNG viewing/plain-text editing handlers, nominal main display mode and calling-process AX/screen preflight; unavailable fields null, microphone unqueried. Nominal refresh is not measured compositor FPS. No permission prompt, grant, setting write, app launch, title, clipboard, history, text or pixels. Native frameworks load lazily. Optional startup inventory is admitted by trusted startup --inventory on, one snapshot in process memory; explicit inventory_refresh refreshes, no periodic background poll. Default remains disabled. Non-Mac defaults unavailable; existing native platform adapters not replaced.
Workspace startup requires explicit canonical Git repository root. Git read-only fixed argv, bounded 64KiB output/3s per subprocess, no network or command execution selection, optional index writes/fsmonitor disabled, submodule traversal suppressed. Read HEAD before/after status; reject changed HEAD or overflow, maximum 256 UTF-8 safe relative status paths. Return base revision and status-only delta; tombstone on clean; dirty paths always returned since unchanged status does not prove unchanged content. No source content, model prompt, or automatic build. An impact request at current workspace revision computes reverse transitive closure over caller-supplied dependent/dependency edges (256 IDs/1024 edges, cycles terminate), reports graph completeness unverified.
Caller DOM/LSP/AST/buffer observation sources are independent (one stream per source, code sources require approved workspace). Snapshot begins at revision 1 in strictly newer positive epoch. Delta requires consecutive revision in current epoch; gap marks stream desynced until new snapshot; malformed events leave state unchanged. Upserts carry positive numeric opaque ID, parent/null, version; remove explicit; IDs retired within epoch, new IDs above high-water, parent and version validated, max 256 rows/patch, max ancestry 64. Validate combined topology before commit; unchanged rows not copied/rebound. Return changed and affected IDs (old/new ancestry and descendants), no raw content, authority, or object identity outside source/epoch. DOM producer on an explicitly selected root reconciles bounded element hierarchy on MutationObserver, emits diff only; not a global incremental browser traversal. VS Code extension API producer sends buffer open/close/version and explicit document symbol tree; no actual extension installed by default. Symbol snapshots use a new epoch to avoid guessing AST identity; local producer resolves opaque IDs while source remains valid. Python AST adapter parses one approved root-relative regular file (64KiB, no symlink components), emits topology only and never executes source. Codespaces remote transport and live VS Code/LSP host remain separately authorized/verified targets. No new deductive proof claim.

## FS-53 — resource constraints, advisory routing and scratch ownership

Optional mission constraints collect OS resource observation at accepted capture start and final plan, not every partial or frame. Resources cached 2 s; fixed tool candidate existence cached 60 s. No tool execution or authorization inferred from files; version hint is not verified version. Mac physical/free-page memory and default /tmp free bytes, Linux MemTotal/MemFree, other unsupported values null. Cap worker hints 1..4; free memory below 512 MiB implies one; disk below 64 MiB is low. Snapshot is neither a reservation nor an OS sandbox. Existing intent constraints are preserved, final records voice capture/playback/in-flight tasks. Explicit query supports constraints, refresh, dependencies (max 16 known IDs) and route. Route accepts at most 16 unique caller-evidenced candidates; hard filter authorization and availability, lexicographic ascending time_ms,memory_mib,token_cost,failure_ppm,recovery_ms, exact ties abstain, top four IDs only. No automatic dispatch. Advice request serialized UTF-8 bounded to 8192 bytes; no token-count inference or change to Qwen completion ceiling. On graceful session destruction cancel pending speculative read, terminate and reap the direct child; external remote computation/grandchildren cancellation is not asserted.

POSIX scratch: private user-owned root; each job directory name is 32 hexadecimal digits from SHA-256 of 256 random bits; manifest includes full hash, kind, owner PID, optional child PID and optional parent ID, creation and expiry=creation+900s. Neither hash nor manifest is a content digest or authorization. Directory mode 0700 and manifest/lease mode 0600. At most 64 jobs and 128 registry entries; admission requires at least 64 MiB free on actual job volume; no continuous quota. The registry lock serializes admission/collection, job lease protects active work, inherited descriptor and tracked child PID protect crash recovery. Close requires no live tracked child and removes owned directory; normal failure uses same close. GC deletes only valid, expired, unlocked, inactive owned jobs; targeted ID purge may remove a valid inactive job before expiry; unknown, symlink or unverified entry preserved. PID reuse can conservatively preserve stale jobs. GC at a new job admission (process/root throttled to 60 s) or explicit request; no idle timer. Files persisted by explicit output publication are outside scratch GC. TTS scratch single WAV reused, 8 MiB post-generation bound, unique explicit output publication via no-overwrite hardlink on same volume. No general hard subprocess storage/memory quota. Audio plaintext excluded from manifests. Local installation accepts explicit private root, approved artifact/version/SHA-256, bounded regular file up to 64 MiB, validates staged copy then atomically renames immutable versioned payload; exact repeat idempotent, conflict rejected. No download, hooks, execution, elevation, arbitrary rollback or PATH mutation. Windows job lease and resource adapter not implemented under FS-53. No new machine-checked proof.

## FS-54 — durable-storage equivalence and bounded visual advisory

The recording projection, revision/update order, row-budget pruning, rollups and fixed query domain are shared across SQLite and optional PostgreSQL. Backend transaction is the atomic boundary; failed append never advances committed projection/counters. PostgreSQL serializes engine writer transactions by advisory lock, uses a dedicated version-2 scene_stream schema and signed 64-bit SQL integers; SQLite id encodings and query outputs are preserved. PG accepts only an explicit local DSN from SCENE_PG_DSN for pg:env, with bounded server statement and lock timeouts. No implicit replication/migration, physical PG disk quota, server-global checkpoint or remote TLS claim. Existing lexicon/profile storage stays SQLite.

Native visual advisory is opt-in; input is an explicitly scoped capture frame and one fixed digit goal. The canvas comparison is exact tile bytes, not a lossy hash. If canvas and goal equal the previous admitted input, reuse single-target result; otherwise evaluate using the full contextual canvas (upstream retains tile features internally). This is not per-semantic-object inference and does not preserve multi-step policy history. A bounded worker retains at most one in-flight and one latest pending job; replaced jobs may be dropped. Reject results with mismatched scope or source capture revision. Coordinate mapping can produce only a current capture tile ID, never an AX identity. Proposal never mutates the scene, creates a command or authorizes execution. Pixel memory remains in the native capture process; no raw frames persisted or forwarded to the Rust runtime. No synchronous frame deadline guarantee. Mac selected-window path only; Windows native model replay is supported but live vision unavailable pending independent window verification. No new machine-checked proof.

## FS-55 — single one-shot assistant ingress

`assist` converts explicit text or an explicitly supplied bounded PCM16 mono 16 kHz WAV (maximum 10 s) to one existing natural runtime envelope. The WAV adapter uses only a caller-supplied absolute local Whisper CLI and model, fixed arguments, bounded output and a 90 s wait; an exact constant waveform is no-speech without inference. No microphone capture, automatic install, model-controlled executable, implicit retry, or autonomous trigger activation. The existing runtime owns graph, routing, tool authorization, mutation and verification. A selected AX watch must publish an initial nonempty observation within 5 s before the one-shot request is sent. This is not a cross-app UI or physical microphone guarantee. An input/end event separately reports ingress and runtime session timing; session close does not prove the requested operation succeeded. Normal runtime CLI remains unchanged.

FS-55 voice profile extension: explicit macOS `--apple ABS` uses the existing on-device file transcriber, one final JSON record bounded to 4096 decoded UTF-8 bytes, 15 s adapter deadline. Only adapter failure (invalid/empty result or process failure) permits one explicit Whisper fallback; no second runtime request or automatic retry on ambiguous intent. No implicit asset installation. Optional `--status-bank ABS` selects a fixed 24 kHz mono PCM16 WAV up to 10 s from an operator-provided local directory only after the runtime produces its actual reply and finishes. Verified selects verified.wav; non-verified selects unverified.wav; no speech or missing reply emits no status. Invalid/missing audio emits unavailable without changing the command outcome. No automatic playback, network inference, cloning, or arbitrary model-generated paths. Offline OmniVoice bank preparation is an opt-in, non-commercial development/installation helper; neither model nor Python is loaded by the Rust runtime. No new formal proof claim.

FS-55 optional resident file ingress: an explicitly selected absolute curl executable and nonzero loopback port address a caller-owned trusted Whisper server only. No service discovery, listener startup, proxy, redirect, external host, implicit retry or fallback. Submit the same validated PCM bytes, with fixed multipart name and requested language; a bounded JSON final transcript, nonempty and control-free, is required before routing. Silence bypasses the server. Deadline 16 s. The caller owns server authentication/exclusivity and lifetime; loopback alone does not authenticate another local process. Optional trailing `--tts-request` emits only fixed status narration or a verified scene stats count from the actual final reply. No speech or missing reply emits nothing. Existing bank may still be selected. A separately invoked offline OmniVoice helper can consume at most 32 such local result events, validated against fixed templates, publishing unique bounded PCM WAVs to an exclusively created directory, without playback or changing command state. Python and GPU stay outside the Rust engine. No new formal proof claim.

FS-55 bounded read extension: explicitly configured scene.list reports total and first 64 nodes by ascending ID with truncation; scene.recent reports at most the most recent 64 retained events, with since and truncation (not complete history). Both read the existing projection only, use bounded output, participate in existing revision cache and read-only sequence preflight. A narrow composition of registered scene reads (2..4) and explicit read-only wrappers accepts only exact registered clauses; no fuzzy write dispatch. A fixed repeat-object phrase requires the existing current verified node reference, invalidated by revision change. Same-utterance sequential explicit Figma-to-VS Code implementation may inherit the immediately preceding design subject; the plan remains externally authorized/unbound. Standalone explicit no-deploy prohibitions remain unbound with constraint, not a deployment operation. Narration reports only actual verified counts/steps; no playback, new permission, or proof claim.


FS-55 guarded mission extension: only an explicit test-run predecessor with a verified completed test_report and explicit passed/failed outcome can open a guarded sequential body. A single explicit otherwise/else/아니면 introduces an exclusive complementary body; every guarded task depends on the test and its own earlier branch tasks, never on the other branch. Maximum eight total tasks, no parallel or nested guard, no arbitrary predicate, no join, no guarded reporting/preparation, no automatic authorization. Test execution failure or missing evidence opens neither branch. Unexecuted conditional subjects are not published as next-turn references. Unknown/unsupported clauses reject before dispatch. Existing exact task adapter registry, independently verified result and no-deploy constraints unchanged. Finite Rust scenario checks, not a deductive proof.

FS-55 fixed-scope one-shot executor extension: only explicit `assist ... -- --mission on --mission-executor ABSOLUTE_MANIFEST` (with the existing runtime context) permits an operator-owned adapter process. Manifest <=64 KiB, absolute executable, fixed arguments, scope label, unique exact six-field capability tuples and operation IDs; <=32 registrations. Preflight all <=8 tasks (including untaken branches) before spawning any process; reject scene binding, prepare/report, duplicate fixed operation or unregistered action/provider. The scope is operator-selected, not inferred from uttered resource names; use only dedicated fixed resources, not a general permission sandbox. No raw transcript/model args/paths sent to adapter; request carries task/plan/operation IDs and bounded guard/no-deploy flags. Scheduler remains Rust-owned and serially consumes claimed tasks; only correlated, contract-valid readback evidence completes a task. Invalid, missing or timed-out reply stops dispatch, no retry; pending work aborted or blocked. Default remains unbound. Trusted adapter owns authorization, independent result verification and containment of actual effects; no implicit scope discovery or claim of OS sandboxing. No proof claim.

FS-55 Korean polite ending normalization: only existing positive action terms ending in 줘/해/어/아 may also match the corresponding 요 suffix; no general arbitrary suffix or sentence registration. Explicit Korean negation (including spaced/attached polite prohibitions, 안/못 and 지 않) remains clarification before planning or effects. Standalone polite no-deploy remains a non-executable constraint.

FS-55 fixed receipt replay extension: optional manifest required_chain lists the unique registered operations in mandatory order with immediate predecessor dependencies only, no guards. This permits operator-scoped FS-47 prior Figma receipt -> actual VS Code implementation replay while rejecting standalone edits or reordered/parallel plans. The imported Figma receipt is prior mutation evidence, not a new mutation or independent connector post-read. Only an isolated new VS Code project/profile is written, with exact independent readback.

## FS-56 — bounded task-owned editor reuse and explicit selected-window recording

FS-55 retains sole Rust mission ownership and its preflight/exact operation
registry. Reuse only an explicitly created isolated editor profile and its
fresh fixture root. Operator pins unique safe file IDs with exact before and
after text (1–32 entries, at most 65536 characters each); no utterance-selected
path, shell, plugin, user editor or arbitrary external command. Loopback only,
256-bit random token, bounded request/response, one in-flight edit, exact
preimage/clean buffer/regular-file checks, one use consumed before mutation,
WorkspaceEdit/save plus independent exact disk readback. Mismatch, duplicate,
unknown response or timeout is failure/unknown, never implicit retry. Explicit
close or 600-second server lease; process isolation is not an OS sandbox and
only direct owned child termination is guaranteed on startup failure. New short
private root required; user profile, installed extensions and general editor
access remain untouched. No always-on session or cross-user trust claim.

Separate explicit selected-window recording only: Mac unique approved process
set + window title, permission preflight, no display fallback; Windows exact
HWND/PID and held process handle, unchanged default tile metadata mode. Fresh
output directory, bounded 1–20 s, up to 4 frames/s, bounded image dimensions,
no screen pixels passed into Rust state or model. Recording clock independent
of mission timing, variable WGC arrivals are not a guaranteed frame rate.
No automatic audio recording, permission request, embedding of raw frames in
Git, or new machine-checked proof. Native fixture verification is not a
production arbitrary-workspace integration guarantee.

## FS-57 — bounded resident resources, not implicit authority

FS-56 and FS-55 retain the existing Rust scheduler and exact preflight registry.
A runtime stdin manifest may explicitly set max_missions (1–32, default 1),
reuse_worker (default false; requires max_missions > 1) and idle_seconds
(5–600, default 60). One-shot assist remains max_missions=1. Multi-mission
mode accepts only final natural-text or no-speech envelopes, with no native
AX/watch/stream/capture/trigger inputs or direct tool commands. Each plan is
independently preflighted; a dispatch consumes one attempt before execution.
Only correlated contract-valid results can complete tasks. Failure/unknown
poisons the executor, drops the worker and prevents further dispatch; worker
idle expiry is terminal with no automatic retry or restart. The remaining
idle deadline drives input wait; EOF drops the owned worker. Bounded count and
idle are not an absolute runtime lifetime guarantee. The operator-owned
adapter remains the trust boundary and not a general OS sandbox.

The editor session has an explicit 5–600 s idle limit (default 60 s) in
addition to its 600 s absolute lease. No new mutation starts after observed
expiry/disconnect; preimage and regular-file checks are repeated immediately
before WorkspaceEdit. An already-issued WorkspaceEdit may still settle after
disconnect or expiry: its receipt is unknown, not rolled back, and must not
be retried automatically. The session stops accepting and waits for the
in-flight mutation to settle before closing. No new resource scope.

Caller-owned resident Whisper uses the existing Rust resident-curl input
path and an explicitly owned local server with checked listener PID, same
model and WAV. No automatic server or new microphone ingress; partial
hypotheses remain non-executable. The benchmark's repeated prefix decoding
is not adopted. Windows recording rejects unselected arrivals before GPU
copy/map; record mode logs R frame-index elapsed-microseconds. Existing
selection, bounded recording, tile-only default and privacy contracts stand.

OmniVoice request worker may explicitly opt into reuse-identical: only one
immediately preceding exact text/waveform, format-checked immutable bytes
written to each new output path, no global cache. This is not semantic
verification, voice cloning, automatic playback or shared GPU admission.
Generation tested on Windows CUDA; Mac independently transcribes that PCM.
No new mathematical proof or unbounded reliability claim.

## FS-58 — explicit Korean sequence and bounded multi-lease QA

Extend FS-55 positive action vocabulary with explicit creation forms of 생성,
and 주세요 honorific endings only on existing positive 해/어/아 stems. Korean
colloquial 돌려줘/돌려 줘 denotes run only with an explicit test/regression cue
and without document/report/result/file/log cues. The full token sequence
비주얼 스튜디오 코드 is an explicit VS Code provider; incomplete or
misrecognized provider names never acquire that identity. The connective
생성하고 follows the existing soft conjunction semantics. 이어서/마지막으로
are sequential markers only following a recognizable positive action, not
when modifying a single action. Existing negation/conditional guards include
attached 말아주세요; explicit negative or unsupported inputs clarify before
dispatch. Exact capability, order, dependencies, scope, bounded execution and
independent result receipts remain unchanged. No new tool, model call or
permission; no whole-sentence registration or assertion of arbitrary
free-language coverage.

QA may rotate fresh owned editor leases while retaining an explicitly owned
local ASR server. The existing 600 s absolute lease and bounded entries are
not relaxed. The harness limits cycles to 8, missions per lease to 16 and
target interval to 5–30 s; failure stops, close owned resources, no retry.
A target interval is not a hard timing guarantee. The audio-context
experiments change only caller-owned test requests; all production ASR
defaults remain unchanged. Synthetic digital noise is not microphone input.

## FS-59 — compact sequential cue and explicit local TTS backend

The complete Korean token 그다음 is a sequential separator only between
recognizable positive actions. Existing bounded clause analysis, negation
and condition guards, explicit provider identity, dependency order and
full registered capability preflight are unchanged. Do not infer a provider
from a phonetic misrecognition or retry an already dispatched action.

The optional local OmniVoice status generator may explicitly select MPS
on macOS; CUDA remains the default. Use the same offline model, bounded
requests and immutable output contract. Admit the selected backend only if
it is available and its reported memory budget permits at least 5 GiB; this
is a process-local admission hint, not a hard system memory guarantee.
No auto CPU/GPU fallback, model installation or permission changes.

## FS-60 — final utterance control and exact-zero compaction

Only final WAV or capture-generation-validated speech input uses the bounded
voice control classification. Ordinary caller text and previews retain their
existing semantics. Explicit contemplation endings are noncommands; explicit
standalone cancellation or a correction ending in cancellation discards the
uncommitted utterance. Explicit `아니 정정할게` replaces a single recognizable
positive unconditional clause only with another single recognizable positive
unconditional clause. Ambiguous replacement, numeric replacement or a prior
constraint is non-executing, never silently inferred. Positive `실행해줘` and
`실행해 줘` follow existing run capability and authorization checks.

A generation-validated stop of the explicitly identified current task cancels
only Pending work, clears pending plans and invalidates/cancels speculation.
Running work stays Running until a valid correlated receipt; completed work
and evidence are preserved. A draft cancellation does not cancel an unrelated
active run. Snapshot revision advances; stale receipts must use the current
revision. No asynchronous interruption promise for synchronous fixed-scope
external execution. No auto rollback, retry or permission expansion. Existing
half-duplex audio gate and capture epochs remain mandatory; no acoustic echo
cancellation claim without a physical capture/reference path.

Opt-in `--compact-silence` on final resident Whisper WAV ingress only:
validate bounded mono 16kHz PCM first. Preserve all nonzero samples in order;
for exact zero runs >=16000 samples retain 4000 samples at each boundary and
return removed half-open original sample ranges in the input event. No
threshold/noise heuristic, no endpoint change, no preview crop, no original
file mutation or new temp WAV. Constant PCM remains no-speech. Rebuild RIFF
only if removing samples; otherwise pass original bytes. The map specifies
where elapsed time was removed; it does not estimate human speech timing.

## FS-61 — explicit current-task stop and owned playback interruption

For validated final capture only, a complete current-task target (current,
previously ongoing, in progress) followed by a complete positive Korean
stop predicate admits polite and attached honorific variants, including the
observed ASR variant 주죠. No standalone 주죠, negation, additional clause or
partial match grants active cancellation. As FS-60, only pending tasks are
cancelled; a running effect is not claimed undone. A correction ending in a
stop is draft cancellation, not authority to cancel another mission.

An exact mission ID permits a non-mutating status read without revision;
all mutating events still require the current revision. The explicit
contextual embedding executor may refresh after a revision conflict,
then submit an already produced correlated receipt once with the latest
revision, only while that task remains running. Never rerun the external
handler; no automatic arbitrary worker kill or rollback.

The optional owned native WAV player starts only when the existing Rust
audio gate admits its token. A caller may interrupt only its current
token, terminating only the directly owned player process. The gate
remains closed until process exit and the existing 200 ms tail guard;
an unacknowledged stop is not capture authority. No automatic listening,
voice-triggered barge-in, physical AEC or speaker identity claim.

## FS-62 — explicit capture priority and cooperative tool checkpoints

For an explicitly authorized new capture, the embedding PCM adapter may own
one existing native player. It reserves capture priority within that player,
interrupts only its direct current process, waits for the existing exit and
tail acknowledgement, and obtains a fresh Rust capture epoch before
consuming any PCM. New playback cannot start during that reservation; failures
leave capture unadmitted. No automatic microphone activation, continuous
listening, acoustic barge-in, speaker identity or digital echo attribution.
A different player is not interruptible by this adapter.

A validated final active-stop sets a mission-local sticky cancellation
request and retains FS-60 pending cancellation and running receipts. An
explicitly registered cooperative handler may query the Rust owner with
its exact mission ID and running task ID at a caller-defined safe boundary.
A true response prevents subsequent effects if the handler invokes the
checkpoint before them; a verified completed effect can still report its
receipt. No other caller state grants cancellation; no polling by default,
arbitrary process termination, rollback, or claim that a partially applied
effect was undone. A checkpoint is read-only, independent of revision,
and rejected for wrong mission, task or non-running task. Noncooperative
handlers and the resident synchronous executor remain unchanged.

## FS-74 — Windows native audio worker and portable compiler boundary

The approved versioned audio.cpp worker receives only bounded mono PCM16 at
16 kHz (1–160000 samples), an explicit model path and `ko`/`en`; a successful
ASR response is bounded UTF-8 text and enters the same FS-60 final-voice gate.
The parent owns the 90-second deadline, kills and joins its child on failure,
and never retries or acts on partial text. Invalid PCM, incompatible ABI,
missing artifacts, nonzero exit, invalid output and timeout fail closed.
VAD is observation only; it removes no speech and grants no action authority.
No new automatic microphone activation, network download, system install,
or cross-platform changes. Windows WAV ingress without an adapter name resolves
only the worker packaged under the executable directory's audio/libs; the
model path remains explicit. Existing explicit Whisper and text paths are retained.
FTLC is eligible for the portable C++ capture contract; the Windows SDK/WGC
adapter retains the existing compiler unless the same SDK build and native
contract pass. Allocator changes preserve ownership, alignment, and all public
outputs; compare identical scene workloads and peak process memory before
promoting a candidate to default. Fixture VAD does not establish Korean ASR/TTS
quality or actual microphone/capture behavior.

## FS-75 — Windows bounded ASR memory and platform verification

The evaluated 0.6B Q8 checkpoint shape selects three 64 MiB graph arenas;
the declared 10-second PCM bound, f32 KV precision, text output and final
voice gate are unchanged. Shape is not authenticity or authorization; the
caller still approves the model. Other checkpoint shapes retain upstream
settings. Failed allocation remains a failure, never partial execution.
The compiler boundary separates the portable contract from the MSVC SDK
adapter; unsupported build modes fail. Observed capture cadence is measured,
not inferred from nominal Hz. Silent TTS uses PCM
in memory, does not play sound or establish physical microphone coverage.

## FS-76 — Presented-window capture evidence

Windows live verification uses a separate, explicitly owned DXGI test HWND
whose source submits independent D3D11 frames. It records successful Present
cadence and display-state observations, not merely UI property updates. The
fixture does not request display wake, change display mode, activate the user
foreground, or capture a different HWND. The 60 mode is synchronized and the
120 mode submits on a high-resolution timer without waiting for vblank.
Neither the request nor Present count proves WGC delivery: verify actual
frame count, pixel oracle, PID rejection, event order, rate and stalls.
Report the complete measured interval and a fixed two-second startup-excluded
steady interval. For Windows DXGI verification runs of at least 12 seconds,
steady mean must reach 98% of requested Hz, each full 10-second steady bucket
95%, and maximum steady gap must not exceed 250 ms. Failed observations are
not passed by the requested cadence. Existing WPF remains an explicit
diagnostic source; absent or suspended producer frames are not synthesized.
Production Rust, selected-window WGC, audio and other platform paths retain
their contracts. Physical monitor scanout rate is a separate measurement.

## FS-77 — Independent producer cadence and idle-source recovery

The owned DXGI fixture may explicitly submit at 60 or 120..240 Hz while
the capture request remains 60 or 120. Report the producer rate and actual
WGC rates separately; a faster producer is a capacity stress test, not proof
of lossless delivery from an exactly 120 Hz producer. Retain FS-76 rate
criteria; do not assume the WGC interval is an exact upper rate bound.
For the owned pause probe, stop Present after five seconds for eight seconds
without closing the selected HWND or changing the active WGC session. The
capture must emit no changed samples in the middle of the pause (0.5-second
edge exclusions), then emit more than 100 changed samples with the first
within one second of the producer resume report. Use the existing pixel
oracle and scope checks. Paused or static source is indistinguishable from
missing frame delivery without independent source evidence; absence alone
never warrants forced redraw, display wake, another window, or retry loops.
A true adapter disconnect retains the existing runtime fail-closed/resync
contract. Reopening a capture during producer inactivity may yield an initial
snapshot; this is not evidence of fresh source frames or a recovery. No
production Windows or Rust behavior is changed by the verification options.

## FS-78 — Capture observation freshness and scoped resynchronization

Capture-only status is awaiting initial snapshot, recently received (last
validated frame read from adapter stdout within 250 ms), or idle unknown.
This is receiver age, not a proof of compositor freshness or actual source
activity. The timestamp is taken before the bounded input queue; proposal
messages, cached reads and errors never renew it. Historical reads annotate
the status on every response, including cache hits; an idle visual node
cannot be verified as a current observation. Visual roots/tiles are not
semantic focus or reference targets, even while recently received. A stale
visual proposal is unbound. No automatic source wake or inferred frame.

For same-item supported resize, release old frame and staging, recreate WGC
pool with the original item/retained process identity, invalidate the tile
baseline without resetting ordinal, and require the next complete snapshot.
The runtime-only X message identifies the exact capture scope, clears freshness
and revision binding. A partial update before a complete initial/resync
snapshot is rejected; snapshot validates root bounds and the entire ordered
tile grid before atomic replacement. Old projection remains historical until
the next full snapshot replaces it. A disconnected adapter emits explicit
resync-required status and exits; new target authorization and new runtime
session are required, not reuse of potentially recycled HWND/PID or stale
patches. Supported bounds remain 1920x1080; recording resize still fails closed.

FS-78 explicit Windows hires mode: the default 64-pixel grid and FHD limit
are unchanged. `--capture-hires` selects an exact 128-pixel grid and maximum
3840x2160, without resizing the source; each cell changes iff at least one
source BGRA byte differs. Root dimensions and clipped tile geometry are
native source dimensions, not a scaled or semantic object projection.
This option does not support recording or visual inference. A partial patch
must refer to a live tile with unchanged bounds and nonzero frame ordinal.
An owned-process observation supervisor is separate from the runtime. Only
explicit absolute executable, SHA-256, fixed caller arguments and bounded
restart count may launch a process; no existing application discovery beyond
that child's own unique visible unowned window, no focus control or action
replay. On observed process exit plus adapter disconnect and verified durable
drain, a new authorized child/generation gets a fresh runtime, scope and SQL
session; ambiguity, adapter failure while app is alive, or unverified close
fails closed. This is not arbitrary external-app identity continuity.

FS-07 durable observation: a runtime stream event optionally
publishes a monotonic `durable_revision` from an atomic post-commit watermark;
it cannot assert current pixels or certify revisions above the watermark.

## FS-92 - opt-in Windows inventory deltas and resource observations

Windows registration discovery is an explicitly invoked bounded producer, never authority. Registry uninstall/App Paths identities are namespaced by view and key; package family+architecture and start shortcut ID+label are independent identities. Full source snapshots are compared locally; only upserts/removals are published after the first snapshot, with monotonic content revision. Failed/oversized source collection retains its previous inventory; no fabricated removals. Slow package/start enumeration is separately scheduled; no global scheduler or startup service. Optional resource samples use Windows aggregate CPU counter deltas, physical memory, and scoped scratch disk; unavailable values are null and observations are not hard admission guarantees. Rust constraints reads native Windows physical memory and default temporary-volume availability on the existing on-demand path. Portable candidates come only from an explicit nonrecursive root, reject reparse entries, and require bounded PE-header evidence; path-derived identity, timestamp and size are discovery hints, not authenticity or execution authority. No screen, process command line, credentials, application contents, raw path dispatch, automatic installation or model use. Normalized alias index updates only changed rows. All new discovery remains advisory; actual capability binding, permissions and independent verification are separate.

Explicit route_cost query preserves legacy route ordering. It requires caller-provided maximum time_ms and failure_ppm, filters unauthorized/unavailable and over-limit candidates, and ranks cost then time then failure then memory then recovery lexicographically. Equal metrics stay unresolved; no unknown estimates fabricated, no execution authority. Quality/compatibility must be independently admitted before candidate construction.

## FS-96/97/98/99 implementation contract — unresolved slots only

FS-96: explicitly selected private SQLite discovery cache, source snapshots and global revision committed together; restart preserves delta base, independent readers never grant authority; portable identity must match exact approved executable and fresh hash, no label-based binding. Source failure retains prior evidence and emits stale, never removals. State scope cannot silently change.

FS-97: optional registered command partial envelope contains only target hint and known intent; known skill and exact alias take precedence. For known skill, target alternatives must be explicitly registered and unique, same primitive/postcondition; missing/disabled capability, permission, numeric parameter and failed dependency are local stops. No unknown-tool substitution. At most one advisory question selecting from 2–3 registered currently available choices plus abstain; only unresolved hint and enumerated labels go to provider. No model call for zero or one proven equivalent target, exact alias, or absent/invalid preconditions. Non-equivalent singleton without matching alias is clarification, not automatic selection. Reobserve before a selected alternative or model result is used. Mutations still require explicit matching skill approval and independent postcondition. Never replay unknown effects. Legacy model pipeline remains separate; partial path cannot cascade or retry.

FS-98: record per-request model attempts and elapsed time, distinguish actual usage from estimates, no charge estimate without price basis. Cache exact observation/intent/hint/candidate identity only; no cached execution or authorization.

FS-99: exercise actual approved external process using native AX and Rust command engine. Compare local exact/alternative/blocked and one bounded ambiguity; test stale, missing, unauthorized, abstain, and dependency preservation independently. No monitor, recording, mic, Qwen, endurance or raw model task execution.

Direct whole-task Codex dispatch and reusable mission adapter are superseded, not shipped. Fresh mission workers retain their established contract; only Rust partial semantic selection uses an optional bounded resident provider. Partial writes require native foreground ownership before routing and immediately before dispatch (no focus acquisition); unsupported adapters fail closed.

Main subset retains only the verified command and inventory APIs. Full voice queue / installed-app capability integration and diverse native app acceptance are separate pending work.

### FS-100: development refinement queue

A bounded typed generation delta is recognized only in the explicitly enabled development domain. Each task exposes six semantic axes derived from its capability identity and dependency graph; external authority is never inferred. Queue/Steer persist via the existing Rust queue; valid Add/Remove steers preserve active generation and retain FIFO order among refinements. Execution is permitted only by a registered executor and a dedicated absolute marker scope. The revision contract is immutable, bounded (32 revisions), and verified against both artifacts before publication. Duplicate changes are no-ops; unknown features and unavailable capabilities must not create artifacts. No raw transcript, inferred path, arbitrary model command, editor launch or deployment is authorized. Interrupted publication fails closed and may require operator recovery. No claim of general framework or arbitrary application support.

### FS-101 - optional portable harness handoff

Standalone remains the default and has no portable-harness dependency or subprocess.
An operator may pin an absolute trusted local `boiled-lightweight-harness` binary
by SHA-256 and select the exact reported Agent Flow Git revision. The original
revision remains the default for existing configurations. The optional adapter
projects only a finalized, unbound native
mission's bounded task IDs and dependency edges (1..8 tasks) into its existing
`ballistic/order` contract. It excludes utterance, axes, paths, project content,
artifact data and authority. A strict matching portable envelope and a complete
topologically valid permutation are required before the existing approved
executor starts. Projection is advisory graph validation, not a claim, new
scheduler, worker, acceptance, independent QA, or authority grant. The native
Rust mission/queue and approved executor remain the sole state/effect owners.
Unknown, invalid, incompatible, unpinned or timed-out integration fails closed;
no auto-fallback, retries, installs, network calls or model calls. A separate
stdin CLI permits a host to project a plan without dispatching it. No new
persistent store or exposure of private ontology or product sources.

### FS-102 - optional ontology review port

Standalone remains independent of the ontology checkout and the portable harness.
An explicitly pinned local native ontology binary and reviewed registry identity
(and optional personal work-map pin) are used via the existing
communication-review operation with a bounded finalized input. No preview,
capture or routing poll triggers a review. The request is an exclusive temporary
file under an explicitly approved private marker scope; it is removed after the
child has exited. The local ontology owner controls activation and canonical
meaning. No automatic activation, model call, raw transcript logging, project
snapshot mutation, or new state owner. Only the local ontology receives the
utterance; the public harness still receives numeric dependency edges only.

The response must bind the independently supplied registry, source digest,
request digest, status and non-authority flags. A resolved candidate is not
execution authorization. Native plans and input queues remain authoritative.
Unsupported interpretation explicitly preserves a determinate native path;
unavailable, ambiguous, context-mismatched and unbound interpretations hold
automatic and manual dispatch in the integrated text UI until the operator
discards/revises the input. The headless port is advisory and dispatches nothing.
The existing feature-spec authoring and change-impact contracts remain in
agent-ontology; no invented project bindings or duplicate schema.

### FS-103 - local feature reference and source observation

An explicitly enabled feature-review adapter maps only the existing typed
checklist delta and current generation state to the canonical native ontology
feature-spec request, using its operator-pinned system template and the
exact formal/SPEC.md source digest. All twelve lenses are declared, including
reasoned inapplicability for components absent from this bounded product.
No arbitrary-language authoring, catalog copy or new ontology state owner.
Stable record identities are retained; requirement, feature and acceptance
use the immutable project revision. This is a transient review candidate,
not an installed ontology or migration. The native reference status and
request/snapshot/catalog pins must match before generation. If configured,
portable harness ontology_order binds only the opaque review digest and
numeric dependency graph before generation. No semantic data leaves the
local owner, and neither review nor schedule confers execution authority.
An explicitly enabled feature gate handles determinate native checklist
plans directly instead of an additional generic communication review.
Explicit personal communication-map reviews are not bypassed.
A finalized clarification without a mission ID is identified by its
dequeued input and local request ID for advisory review only.

The existing approved Rust generator still owns all mutation and revision
publication. The optional adapter independently parses the actual generated
Python AST feature declaration and HTML control IDs and hashes the source
bytes. The local source observation binds the existing feature ID and exact
review digest to the observed assignment location and artifact byte pins;
no new graph or authoritative source observation is inferred. A mismatch
fails the mission, not retroactively undoing an immutable
revision. It does not verify all source semantics or model/worker execution.
Standalone and prior optional integration modes remain unchanged.

## FS-104: registered managed development

The `scene-development-dsl` Rust crate is the shared source for registered
text-to-blueprint parsing, semantic slots and workflow refinement. It takes
text or data and returns data, with no runtime, process or filesystem effects.
Scene uses it from its existing intake, and other Hosts can pin it independently.

Explicit managed adapter setup reads `development.contract/v1` once from the
operator-pinned Host. Scene admits only declared domain, language and capability
combinations. The contract digest travels with each managed execution request;
a schema or digest mismatch stops before development. Plan inspection reuses
the loaded contract. Artifact publication also checks the accepted language and
entry point against the registered output descriptor.

Recognized English/Korean integer metric requests or explicit bounded typed
blueprints yield a single unbound no-deploy capability, never shell text.
Unknown operations in the recognized grammar clarify locally; no new
permissions are inferred. The Rust queue remains the sole Scene state owner.
The operator supplies a pinned actual managed Host executable, local config,
and owned generation root. The Host independently owns interface ->
system -> feature ordering, candidate review, QA and exact ACK. The adapter
publishes only accepted artifacts, checks all candidate and QA digests and
ACK order, and checkpoints before publication. Cancel at a safe boundary
does not imply an already-running external Host or runtime was aborted.
The registered local data-pipeline backend supports Python and JavaScript
with bounded integer arrays and typed filter/map/reduce operations. It
cannot generate arbitrary applications or execute unregistered model text.
No provider, deployment, arbitrary interpreter path or shell input is
authorized by the blueprint. The existing checklist and 64-frame engine
paths remain independent. A standalone public projection is not a managed
execution or independent runtime verification.

## FS-105: registered stateful record domain

A bounded, explicit records blueprint and recognized record-management requests
select the same managed Host contract -> system -> feature path as metrics.
Each invocation owns an initially empty in-memory map. Ordered put/get/remove/count
operations produce one result per operation and a final map. Keys are bounded
ASCII identifiers; integer values are bounded; malformed operations fail without
a published result. There is no persistence, network, deployment or new permission.
Python and JavaScript adapters must satisfy independently specified runtime examples
and negative cases before Host ACK. Unregistered semantics clarify; known domain
selection and generation require zero model calls. Existing metrics remain compatible.

In the registered English metric grammar, `how many values` and `determine
how many values` select the same count operation as `count values`. The
language, comparison and threshold validation remains unchanged. Neither
preview nor finalized intake delegates these explicit count requests.

For a finalized metric request with a valid language/comparison/threshold but
an unresolved reduction phrase, an explicitly operator-configured semantic
worker may choose only sum, count, or abstain. Only the reduction fragment and
finite options leave the native owner. No preview call, retry, code, path, or
permission is delegated. Below 0.85 confidence, malformed or unregistered
answers and known unsupported operations clarify. Rebuild the native plan with
the selected enum; the normal queue and independent managed QA still apply.

## FS-106: typed event workflow and scoped refinement

The registered workflow IR is a finite deterministic state graph independent of
the source language. A contract declares initial state, state identifiers, unique
(state,event) transitions and independent example traces. At most 16 states,
32 edges and 128 events per execution; all states must be reachable and every
edge covered by an example. Unknown events and invalid inputs fail without a
result. Python and JavaScript are adapters; UI navigation, API lifecycle and
game flow are registered state-machine presets, not complete UI/server/game apps.
The existing managed Host owns interface -> system -> feature and ACK.

While a managed workflow is active, an explicitly steered
"add transition FROM EVENT TO TO_STATE" request can add one edge between known
states, only if no existing edge conflicts. The next immutable blueprint is
derived from that exact active contract, retains all existing examples and adds
an independent witness for the new edge. The revised input is persisted in the
existing queue, never mutates a published artifact, and runs after the current
mission safely ends. Conflicting, stale, unbound or unsupported refinements
clarify without execution; a checklist edit cannot steer a managed contract.
No additional authority, runtime, network, model,
or new scheduler is required. A complete revised contract is revalidated by
the Host; its changed interface invalidates downstream system/source.

An otherwise valid workflow request with an unknown purpose phrase may invoke
one final-only advisory choice among the three registered presets and abstain.
The worker receives the purpose fragment only; the existing confidence and
authorization constraints apply. It does not create states, edges, code or tools.
For these context-free registered generation grammars only, keep at most eight
exact full-request/validated-choice entries in memory for five minutes, scoped
to the configured worker. The same request reconstructs a new native plan and
passes fresh Host QA; never cache execution, authorization, failures, or previews.
Report cache hits separately from real model attempts. Reset on worker change.

## FS-107: bounded nested portable discovery

An explicitly selected absolute portable root may opt in to a depth of
0..3 (zero preserves the previous default). Inspect at most 4096 total
directory entries per poll, never follow reparse points, and reject an
unavailable/changed directory snapshot without removing prior data.
The durable inventory binds both root and depth; old databases remain
depth-zero, and a different scope requires a different database.
Aliases remain non-authoritative. A registered pinned executable must
remain inside the scope and depth, with no reparse-point ancestor and
the exact executable hash. Inventory does not start a program or grant
authority. No whole-disk scan, screenshot identification or background
permission change is introduced.

## FS-110: Beacon Circuit game logic

The `grid_game` blueprint defines an orthogonal board with each dimension
between 2 and 8, a start, an exit, one to eight ordered beacons, walls, and
one to 64 units of energy. Coordinates are zero-based `[column, row]`.
Landmark and wall locations are distinct and within the board. Independent
examples must cover the start, a win, and exhaustion.

Commands are `north`, `south`, `east`, and `west`. Each legal move uses
one unit of energy. Entering the next unlit beacon advances progress.
Entering the exit after lighting every beacon wins, including on the
last unit of energy. Otherwise reaching zero energy loses. Unknown
directions, wall collisions, leaving the board, more than 64 moves, or
any move after a win or loss rejects the whole input.

The native intake recognizes the registered Beacon Circuit game for
Python or JavaScript. The same language-neutral board and move interface
drives both emitters. The output contains position, remaining energy,
beacons lit, and status. The managed Host verifies the emitted executable
logic with independent expected outputs and rejected inputs before ACK.
Each invocation starts a fresh game. The CLI exposes JSON game logic
without a graphical client, external services, or deployment.

## FS-113: PyPI release metadata interface

The registered Python package-release brief emits a client for the PyPI
release JSON endpoint. Input contains a public project name and the
exact published version. Project names normalize punctuation according
to the package index naming rule. Both tokens are bounded and encoded
as path segments. The client accepts only the matching release identity
and projects the project, version, and Python requirement as JSON.

The generated client makes a read-only GET to the fixed HTTPS PyPI origin
only with an explicit runtime switch. It rejects redirects, bounds reads,
and never installs distributions. Invalid input fails before any request.
Missing releases and service failures have separate outcomes without a
successful result. No user input can select an endpoint or credential.

Generation sends no natural-language text to PyPI. With explicit operator
authorization, the Host reviews the exact client using fixed public release
fixtures and invalid inputs before ACK. Standalone generation emits the
same contract and source without contacting the service. Independent
integration verification runs the emitted clients against the real API.

## FS-114: selective runtime verification of a queued workflow refinement

A queued add-transition refinement carries the native base mission ID into the
existing managed execution bridge. The bridge resolves the original run in the
same artifact scope from the blueprint retained at steer time. Requests that
carry the typed refinement identify the exact base bytes and appended edge.
The Host independently reconstructs the base contract by
removing exactly the final transition and its final example. It validates both
contracts and accepts the previous result only from its own completed run
journal, with the same runtime binding, exact registered base candidate,
passing QA tied to that candidate, and an accepted runtime validation receipt.

The new and old graphs differ by one previously absent edge. Valid old examples
cannot traverse that edge, and generic malformed-input checks do not depend on
it. The revised candidate always runs an empty-input check and its new edge
witness. Other existing runtime observations may be reused under the pinned
conditions above. A missing or ineligible prior result triggers full runtime
verification. A mismatched base digest or appended edge also triggers full
verification. The changed contract, dependent plan and detailed source keep
their own validation and acknowledgements. The journal records the executed
and reused counts with the prior run ID when used. No authority or model call
is inherited. Published revisions remain immutable.

## FS-108: managed C# source adapter

For the registered metric, record, and finite workflow contracts, native
intake accepts `csharp` and the natural-language spelling `C#`. Canonical
blueprints carry `language: "csharp"`. Other languages resolve under the
existing rules. The language leaves interface semantics and legal inputs
unchanged. Preview has no execution authority. A complete registered
request needs no model.

The same pinned managed Host owns interface, system, feature, runtime QA,
and ACK. C# runtime paths and versions come from the operator environment.
The bridge publishes one immutable `Program.cs` beside the existing
interface, system, and receipt artifacts, only after validating the
accepted candidates and confirming the language. No binaries, package
restore, network, deployment, or new user authority are introduced.

## FS-109: approval lifecycle REST API

The registered Python `rest_api` delivery profile reuses the finite workflow
IR, including its transition coverage, event limits and state/trace result.
Natural-language approval API requests select the existing approval lifecycle
graph. Its interface records HTTP transport, and the system plan records an
explicit IPv4 loopback listener without deployment authority. Generation
publishes source only. Starting a published service is a separate local action.

The service binds `127.0.0.1` to an operating-system-assigned port. It serves
`GET /health` and `POST /evaluations`. The POST accepts an event array in a
UTF-8 JSON body of at most 8192 bytes and returns status 200 with the computed
state and trace. Invalid JSON or events return 400, excessive bodies return
413, and unsupported media types return 415. Unknown paths return 404.
Each evaluation starts from the initial state and never changes stored data.

The pinned Host runs the accepted source with an independent loopback HTTP
client in an owned temporary process. Example outputs, bad inputs, and HTTP
status are checked before ACK. Other languages and unregistered API requests
clarify without a model or listener; no external service is contacted.

## FS-111: PostgreSQL work-item database generation

A registered PostgreSQL database request for work-item tracking emits a
`schema.sql` migration. The closed blueprint controls the table identifier
and a title length limit of 16 to 120. The migration creates a bigint
primary key, required nonblank title, and a required status that defaults
to `open` and accepts `open` or `done`. Arbitrary SQL, endpoints, and
connection settings cannot be supplied by a blueprint.

The Host verifies the exact emitted SQL with an operator-pinned reviewer.
The reviewer starts its own disposable PostgreSQL 19 instance and verifies
the live `server_version_num`, default status, insert, read, update, title
limits, allowed statuses, primary key uniqueness, and rollback. Host ACK
requires the complete successful report. Standalone generation emits the
same contract and SQL without acquiring authority to apply the migration.
Scene publishes SQL source into the owned artifact scope after managed ACK.
No current database is migrated or selected by natural-language intake.

## FS-112: interactive workflow UI

A registered approval or screen-navigation UI request produces an
offline `index.html` artifact. The `workflow_ui` profile reuses the finite
workflow IR and its independent state and trace examples. The system
contract declares a browser HTML entry with JavaScript logic and no
third-party packages, service connections, or deployment.

The page displays the current state and only events available from that
state. A button or keyboard activation advances the same transition
logic verified by the Host. It records the event and resulting state,
announces state changes, moves focus to the status after a transition,
and supports resetting to the starting state. A completed workflow
shows no transition buttons. The session holds at most 128 actions.

Host review executes the exact embedded transition logic against the
workflow examples and invalid inputs. Independent browser verification
covers rendering, controls, terminal states, and reset. The bridge
publishes the page into the approved artifact scope after Host ACK.

## FS-116: model-free natural-language source generation in standalone mode

The standalone launcher accepts one bounded UTF-8 line on standard input
and a local installation prefix supplied by the operator. It initializes a
temporary Scene lexicon and submits the text through the same native mission
queue used by managed development. Only a single unbound, no-deploy
registered development task supplies its typed blueprint to the standalone
kernel in that prefix. Invalid, ambiguous or unsupported requests fail before
any generation when the local planner cannot bind them. The kernel validates
the blueprint and returns the interface, system plan and source on standard
output. No generated code runs, and the result grants no execution, deployment
or managed QA authority. No model or network provider is configured by this
launcher. The typed kernel input remains available.

### FS-116 candidate — registered local session

The opt-in session owns one private workspace and reuses the Rust queue.
A typed workflow refinement retains its parent mission, existing published
artifacts, and eligible workflow runtime observations. An explicitly steered
registered replacement is checked before changing the active mission. It
requests cooperative cancellation and runs as an independent mission.
The active task drains its worker at a safe point before accepting a new
mission. A cancelled task has no published revision. Queued items persist in
the Rust queue across reopen.

Generated interface, plan and source are prepared inside a private staging
directory. Before publishing them under the immutable mission ID, the session
confirms the task's current cancellation checkpoint. Metrics, records, CLI
workflows and Beacon Circuit report `verified` after registered local runtime
observations. Browser UI, REST, PostgreSQL and PyPI default to `generated`
and `execution_authorized: false`. Operators can select their runtime review
explicitly at session start. UI review uses the configured Node runtime for
the embedded workflow engine. REST review binds only to ephemeral loopback.
PyPI performs only the registered public read requests. PostgreSQL requires a
pinned reviewed adapter, an exact PostgreSQL 19 image and a passing isolated
migration receipt. Stage review is bound to the same source bytes. Review
failure prevents publication. Only an acknowledged CLI workflow review can
supply observations for a later refinement.

## FS-117: source checkout installation publication

The source checkout installer accepts a new prefix under an existing writable
directory. It builds both locked Rust CLIs into a staging prefix on the same
filesystem and runs the installed engine and kernel smoke checks there. On
Windows, compiler intermediates use a separate owned temporary directory.
When set, CARGO_TARGET_DIR supplies its parent and must be outside the new
installation prefix. Otherwise, the installer prefers a shorter available
user temporary path on the same drive as the default temporary path.
Cargo's output and errors are forwarded to the calling process. A build or
smoke check failure leaves the requested prefix absent. Publication reserves the
prefix exclusively, moves the Cargo metadata, then publishes the directory
containing both binaries. On Windows, a move to an absent destination
can briefly retry access or sharing errors before reporting failure.
A competing installer that reaches the reserved prefix receives the same
existing-prefix error. An existing prefix is preserved. A reported move failure
rolls back entries moved by this installer.

## FS-115: selected Windows read-only observation

The Windows commands adapter accepts an optional explicit native window handle
along with the selected PID. The bridge observes only that top-level window and
its same-process accessibility descendants. It checks ownership, process start
identity and the selected accessibility element identity before publishing
metadata. A missing, foreign or changed selection does not fall back to a
desktop-wide observation. The opt-in path denies all writes, including when
the caller requests explicit write authorization. Windows command workers
launch without a console.

The binding may target an owned window on a separate desktop without activating
it. The existing registry, bounded unresolved semantic choice, abstention,
candidate verification and exact validated-choice cache apply to reads.

## FS-118: repeated native references in selected-window reads

A repeated accessibility runtime ID in selected-window read mode can refer
to the same native child. Resolve the repeat only when both references name
the same verified child handle and return identical control metadata. The
handle must belong to the selected process and descend from the selected
window. Coalesce references that share the same parent. If references
disagree on their parent and both are leaves, omit that control from the
snapshot and its action index. Any other repeat rejects the snapshot. Every
encounter counts toward the traversal cap.
## FS-119 — explicit pinned optional STT provisioning

The default setup remains offline core-only. `--stt whisper` selects a local CPU
worker and one allowlisted multilingual model; `--stt qwen` selects the Windows
x64 CPU Q8 worker using FS-74 and the exact audio.cpp v0.9.9 C ABI archive. Only `--stt-download` authorizes
network retrieval of fixed URLs, exact sizes and SHA-256 digests. No implicit
model fallback, microphone capture, PATH change, system installation, elevation,
or remote inference. Reject missing, corrupt or oversize artifacts; preserve
existing corrupt cache for diagnosis rather than overwriting. Stage downloads
and native builds in private job directories; only verified completed artifacts
and locally built executable receipts become visible. Archive entries must be
regular files/directories under the pinned prefix with bounded expansion, no
links or path traversal. The native build uses the existing CMake and compiler;
local build hash verification is not a cross-host reproducible-binary guarantee.
A demo independently checks a known English phrase in the upstream sample and
executes the actual Rust WAV ingress and clean session closure with no action
permissions. This is a smoke test, not a Korean accuracy or microphone benchmark.
Separate model and adapter licenses apply; no third-party source, weights or
executables are redistributed in the source package.

The optional Qwen installer verifies its pinned ZIP (regular entries only,
bounded expansion), model and license artifacts, locally compiles the project
worker with MSVC and stages DLLs together; the receipt checks the worker,
local DLLs and worker source digest before reuse. Qwen rejects other platforms.

## FS-120 — Paired OpenAI evaluation

Generate synthetic fixed-seed tasks and independently derive expected IDs. Verify
full and patch recorder projection and event conservation before any API request.
Use the same task, model and schema in each pair; alternate request order. API
requests require explicit live opt-in and a process-local credential. Stop on
unmeasured response or model mismatch; no retry, no real user scene data. Distinguish
serialized bytes from token usage, partial attempts from measured pairs, and unknown
usage/cost from zero. Public preflight must not claim model success.

## FS-121 — Independent GPL STT companion boundary

The optional TinyASR worker is built in the separate GPL companion repository.
Never link or redistribute it, its upstream source, or weights in the Apache
core. Explicit downloads use pinned source/model sizes and hashes, preserve
upstream notices, verify decompressed models, and expose only a completed
local install. Accept bounded PCM16 mono input or an independently validated
16 kHz PCM16 WAV; output UTF-8 transcript without action authority. Core text
entry preserves existing intent verification and permission checks. Any
missing/corrupt artifact or incompatible audio fails closed. This boundary
records operational separation, not a legal determination of license scope.
