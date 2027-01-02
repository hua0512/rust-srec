# HLS Engine Architecture

This document describes the architecture of the Mesio segment engine: the protocol-neutral core in `crates/mesio/src/segment_engine/` and its HLS front end in `crates/mesio/src/hls/engine/`. The MPEG-DASH engine reuses the same core (see Module layout). The design aims for explicit lifecycle ownership, deterministic scheduling, bounded memory behavior, and minimal media-payload copying.

## Goals

- Keep segment lifecycle state in one authoritative component.
- Prevent duplicate segment downloads across playlist refreshes, retries, and scheduler backpressure.
- Preserve output correctness for fMP4 init segments, discontinuities, byte ranges, and live gaps.
- Keep media bytes zero-copy where possible by moving `bytes::Bytes` handles through the pipeline.
- Make retries, terminal failures, and skipped gaps observable and testable.
- Keep the core modular enough to host further protocols and features (MPEG-DASH uses it today; LL-HLS is not implemented).

## Non-Goals

- Do not maximize zero-copy for metadata at the cost of unclear ownership.
- Do not reintroduce speculative scheduler-side prefetch as core logic.
- Do not make playlist parsing responsible for download execution policy.
- Do not hand-roll protocol parsing when the existing parser crates can represent the data safely.

## Pipeline Overview

The stages below are a logical data flow, not a one-task-per-stage deployment:

```text
PlaylistWatcher
    -> planner                (deterministic snapshot diff, SegmentPlanner)
    -> SegmentStateStore      (identity, lifecycle, scheduling)
    -> fetch-and-process      (download + decrypt -> SegmentPayload)
    -> SequenceAssembler
    -> AssemblerSink          (HLS: HlsEventSink)
```

The runtime collapses these into **two owned loops plus an off-thread crypto
pool**, not a chain of tasks passing work to each other:

```text
Task A  PlaylistWatcher        async playlist polling; emits PlaylistSnapshot
                                   |
                                   v  (snapshot channel)
Task B  Scheduler Reactor      owns SegmentStateStore; runs the planner on
                               each snapshot; drives bounded fetch-and-process
                               futures; applies their outcomes; forwards finished
                               payloads downstream
           |  spawns per-segment tasks (JoinSet, bounded by max_concurrency)
           |  each task: fetch -> CryptoExecutor (spawn_blocking) -> SegmentPayload
                                   |
                                   v  (AssemblerInput channel)
Task C  SequenceAssembler /     reorder by MSN, gap policy, init-before-media,
        AssemblerSink          terminal events

        CryptoExecutor         CPU-bound AES on Tokio's blocking pool, off the
                               reactor thread
```

### Module layout

The protocol-neutral core lives in `crates/mesio/src/segment_engine/` (identity,
descriptors, store, budget, fetch-and-process, reactor, assembler, crypto
executor). The HLS engine (`crates/mesio/src/hls/engine/`) supplies the
protocol side: the playlist watcher, the planner, AES-128 key fetching
(`HlsDecryptor`), and the output sink that turns assembled items into
`HlsStreamEvent`s. The two sides meet at three seams:

- `SegmentPlanner` (`segment_engine/control.rs`): the reactor is generic over it.
  Each manifest snapshot becomes a `PlanOutcome` — descriptors, missing and
  skipped ranges, the prune window, a reset kind, `EngineNotice`s, and the
  snapshot's `TerminalCause`. The planner also words the source failures that
  carry no error of their own (a reset, a lost watcher) as `DownloadError`s.
- `SegmentMeta` on each descriptor: the protocol metadata the core needs only
  through accessors (duration, declared container, `ResourceId`).
- `AssemblerSink`: the assembler hands ordered `AssembledItem`s to it inline, in
  the assembler task. The HLS sink converts them to `HlsStreamEvent`.

Fetch and the assembler read `SegmentCoreConfig`, built from `HlsConfig` once at
engine start; decryption is reached through an optional `SegmentDecryptor`.

The DASH engine (`crates/mesio/src/dash/`) plugs into the same seams: an MPD
watcher publishes snapshots to one reactor per selected track, each with its
own `ByteBudget` and a `DashPlanner` that maps (Period, Representation,
segment) to consecutive per-track ordinals; descriptors carry
`SegmentMeta::Dash` and declare `ContainerKind::Fmp4`. Each track's assembler
sink forwards `AssembledItem`s to a muxer, which merges the tracks with
`mp4::merge` and produces `HlsData`. `SegmentKey::scope` carries the Period and
Representation, so a URL reused across them is a distinct resource (HLS leaves
it `None`).

Control-plane state lives in exactly one place — the reactor (Task B). It owns the
`SegmentStateStore`, so identity, dedup, retry budget, and scheduling priority are
all decided in one loop with no shared lock and no cross-task work-handoff
protocol. Data-plane payloads move by value: out of the spawned futures and across
a single downstream channel to the assembler.

The reactor loop never blocks. Network I/O happens inside the spawned
fetch-and-process futures; AES happens in the crypto executor; the loop itself only
mutates state and decides what to spawn next. Concurrency comes from the spawned
futures, bounded by the dispatch gate's `inflight.len() < max_concurrency` check —
the reactor is the sole spawner, so no semaphore is needed — not from a second
scheduling task.

### Why a reactor, not a stage-per-task pipeline

A task-per-stage design has to hand work between the store and an executor over
channels, which forces lifecycle truth to be split (or duplicated) across tasks
and needs an unbounded feedback channel for outcomes. Folding the store owner and
the download driver into one loop removes both: outcomes return through a
`JoinSet`, which is intrinsically bounded by the dispatch gate's concurrency
limit, and the single source of truth is never copied across a task boundary. Backpressure
becomes one gate (slots ∧ inflight-bytes ∧ pending-bytes) checked in one place,
and shutdown becomes one `select!` arm. See Scheduling Model for the loop itself.

LL-HLS is not implemented. Blocking playlist reload would fit the watcher, and
parts and preload hints could reuse the scheduling and byte-budget machinery, but
`SegmentKey` has no part dimension and there is no preload-to-part promotion rule,
so both would have to be designed before parts could be deduplicated.

## Component Responsibilities

### PlaylistWatcher

Fetches and parses master/media playlists.

Responsibilities:

- Load the initial playlist.
- Select the media playlist variant.
- Refresh live playlists with adaptive interval logic.
- Apply source-specific textual preprocessing before parsing (e.g. rewriting
  `#EXT-X-TWITCH-PREFETCH` tags into standard segment entries), so the parser only
  ever sees standard playlist syntax. Classifying those segments — prefetch
  priority, ad filtering — is the planner's job, not the watcher's.
- Emit `PlaylistSnapshot` values.
- Preserve raw playlist bytes for unchanged-playlist fast path.
- Follow a media playlist that moves to another URL (see Moved media playlists).
- Replace the source URL before it expires, or when the server refuses it, if
  the request carries a source refresher (see Source refresh).

It must not:

- Decide which segments are eligible to download.
- Track in-flight downloads.
- Apply retry policy to individual segments.
- Send consumer-facing events (`EndlistEncountered`, `PlaylistRefreshed`)
  directly. The reactor derives those from the snapshot it plans (see
  `AssemblerInput::Notice`), so the client event channel has exactly one
  producer.

#### Snapshot channel

The watcher publishes snapshots through a **coalescing, single-slot, latest-wins**
channel (`tokio::sync::watch`), not an unbounded queue. Coalescing keeps a busy
reactor from drowning in stale snapshots, but it can drop intermediate generations.
That is safe — but only because of explicit gap handling, not because the latest
snapshot is a superset:

- **A live media playlist is a sliding window, not a true superset.** Segments enter
  and leave the window over time, so "the latest snapshot still contains everything"
  is false. The reactor must not assume contiguity across coalesced generations.
- **Discovery still happens against the store.** The reactor re-runs `plan()` on the
  latest snapshot it reads and diffs against the store, so every segment still in the
  window is discovered regardless of how many generations coalesced before it.
- **Window-slides are marked, never silent.** Each snapshot carries a monotonic
  **generation** and `media_sequence_base`. `plan()` compares the snapshot's first
  MSN against the last contiguous planned MSN; any hole — segments that left the
  window during a coalesced gap, the only genuinely unrecoverable case — is returned
  as an explicit missing range and forwarded as `AssemblerInput::Skipped`. A lost
  segment becomes a visible gap, never a silent stall.
- **Coalescing rarely drops anything in practice.** The reactor loop is non-blocking
  (see The Reactor Loop), so it iterates faster than snapshots arrive; coalescing
  only drops generations under extreme overload, where falling behind the live edge —
  and marking the skipped range — is the correct, honest behavior. An unbounded mpsc
  would instead pile up stale snapshots; a bounded mpsc would stall polling.
- **Snapshots are cheap to clone.** The discovery arm clones the borrowed value on
  every read (`borrow_and_update().clone()`), so `PlaylistSnapshot` keeps its parsed
  segment list behind `Arc` — a clone copies handles, never the parsed playlist.
- **Consumer drop stops the watcher.** If all snapshot receivers are dropped, the
  watcher exits even while a live playlist is byte-identical and nothing is being
  published. Receiver closure is a lifecycle signal, not a terminal stream cause.
- **The terminal cause is carried, never inferred from a sender drop.** A dropped
  watch sender is ambiguous: it happens on a clean finish *and* when the watcher task
  dies on a fetch/parse error. So the snapshot carries the cause explicitly:

  ```rust
  pub enum TerminalCause { End, Failed(SharedError) }
  // PlaylistSnapshot { ..., terminal: Option<TerminalCause> }
  ```

  On `EXT-X-ENDLIST` the watcher publishes a snapshot with
  `terminal = Some(End)` (retained as the latest value), then drops the sender.
  On a fetch/parse failure it publishes `terminal = Some(Failed(error))` if it can,
  then drops. The error keeps its type (HTTP status, network, unsupported, ...);
  every reactor reading the snapshot surfaces its own copy. The reactor reads the retained value before the close, so:
  - `Some(End)` → begin the authoritative-end drain (→ `StreamEnded`).
  - `Some(Failed(_))` → pipeline error (→ `Err`).
  - `changed()` → `Err` with no terminal value seen → the watcher died before
    signalling: pipeline error (`Terminal::PipelineError`), **not** a clean end.

  A watcher failure can therefore never masquerade as a clean ENDLIST drain.

#### Source refresh

Some platforms sign an expiry into the stream URL, after which the server
refuses the playlist and its segments. A caller that can obtain a fresh URL
passes an `HlsSourceRefresh` in `HlsRequestOptions`, and the session moves to the
fresh URL without ending:

- **When.** `SourceRefreshDriver` plans a refresh
  `HlsPlaylistConfig::source_refresh_lead` ahead of the known expiry, or half
  the remaining lifetime ahead when that is shorter. A 401 or 403 for the
  playlist triggers one at once, as does any other 4xx after the expiry, at most
  twice per run of refusals. A source known to have expired is also replaced
  when it is refused at startup.
- **Polling goes on meanwhile.** A proactive refresh runs in its own task, so
  the current URL keeps being polled until the fresh playlist has loaded. A
  failed refresh keeps the current URL and is tried again after
  `source_refresh_retry_interval`, with increasing delay.
- **Only a continuation is accepted.** Segments are ordered by media sequence
  number across the swap, so `continues()` requires every number that both
  windows list to name the same segment. Windows without a shared number are
  accepted only if the stream can have advanced that far in the time since the
  last playlist. Anything else keeps the current URL, and an expired one then
  fails the session, so that the caller can start a new one.
- **Identity survives the swap.** A fresh URL may use another directory and
  other signatures for the same segments. For a session with a refresher, the
  snapshot's `identity_base` makes the planner derive identities from the URI in
  the playlist, resolved against the base URL the session started with and
  without its query. Fetch URLs always come from the current source.

#### Moved media playlists

Some CDNs hand a live stream to another server by answering a refresh of the
media playlist with `200 OK` and a master playlist whose only variant is the
new URL. The watcher treats that like a redirect:

- **Only an unambiguous move is followed.** The master playlist must have exactly
  one variant and no `EXT-X-MEDIA` renditions, and the playlist it names must
  pass `continues()`. Anything else counts as a failed refresh, which is retried
  within `live_max_refresh_retries`.
- **Startup follows one too**, when the chosen variant answers this way. There is
  nothing to compare the new playlist with yet.
- **The new URL is polled from then on.** If it fails, the next attempt goes back
  to the original URL, which may name another server or serve the playlist again.
- **Identity survives the move.** `identity_base` then holds the old base URL and
  query, and the identity policy still applies, so segments listed by both
  servers are downloaded once. Unlike after a source refresh, the query of a
  segment URL still counts.

An HTTP redirect to another base URL is followed on every refresh, without the
`continues()` condition. That check only decides the identity: a continuation
keeps it as above, and otherwise identities follow the new URL, so that other
media under the same names is not taken for recorded segments.

### Planner

Diffs playlist snapshots into normalized segment descriptors. The reactor is
generic over `SegmentPlanner` (`segment_engine/control.rs`) and calls it on each
snapshot; it is not a task. For HLS, `PlannerContext` implements it through the
deterministic `plan(&snapshot, &mut ctx) -> Planned` in `hls/engine/planner.rs`.
`Planned` carries `descriptors` (every plannable segment in the window, including
already-known keys so the store can refresh their fetch metadata), `missing` (MSN
ranges the snapshot proves were dropped from the window before being seen, see
Snapshot channel), `skipped` (MSNs that will never be planned: ads, empty URIs,
uninferable BYTERANGEs, malformed URLs) and `reset`.

`ctx` is a `PlannerContext` owned by the reactor and threaded through every call,
because two pieces of normalization are inherently cross-snapshot and cannot be
derived from a single snapshot:

- **The BYTERANGE inference chain.** A snapshot's first BYTERANGE segment may
  continue a chain started in the previous snapshot, so the chain
  (`PlannerContext::byterange_chain`) must survive across refreshes. Resetting it
  at each refresh would mis-skip every chain-continuing segment at a refresh
  boundary — the property the `byterange_chain_survives_refresh_boundary` test
  pins down.
- **The last contiguous planned MSN**, the baseline for window-slide gap
  detection.

`plan()` is pure over `(snapshot, ctx)` — no I/O, no clock reads — so
normalization stays unit-testable in isolation: tests construct a context, feed a
sequence of snapshots, and assert descriptors, missing ranges, and how the context
evolves. The reactor loop stays thin either way.

Responsibilities:

- Resolve segment, init map, and key URLs once per snapshot.
- Apply inherited playlist query parameters.
- Apply the `IdentityPolicy` to derive each `SegmentKey.uri` (see Identity Normalization), so rotated auth params do not fork identity.
- Track `EXT-X-MAP` scope: a snapshot-level map seeds the scope before the first
  segment on each `plan()` call, segment-scoped maps override as they are
  encountered, and a refresh with no map declaration keeps the carried scope from
  the previous snapshot.
- Detect MSN-base gaps: compare the snapshot's first MSN against the last contiguous planned MSN (tracked in `PlannerContext`) and return any hole as a `missing` range rather than skipping silently.
- Distinguish a window that moved *backwards*: a small regression is a stale CDN
  edge (plan nothing, wait for a fresh window — never re-anchor the BYTERANGE
  chain or regress fetch URLs); a regression beyond a few window-lengths is a
  media-sequence reset, returned as `Planned.reset`. The reactor surfaces a
  reset as a terminal pipeline error, because the assembler's emit cursor never
  regresses — re-based segments would be stale-rejected forever, a silent
  download-and-discard loop. A reset means the stream restarts as a new session.
- Infer BYTERANGE offsets, resolving each to an absolute `ByteRangeKey.offset` (skip when neither explicit nor inferable); the inference chain lives in `PlannerContext` so it survives refresh boundaries. The chain anchor is keyed by **MSN** (a segment at MSN *m* with a matching URI and no explicit offset starts where MSN *m−1* ended): keying on MSN — not just URI — keeps offsets deterministic when an overlapping window is re-scanned, so a new tail segment infers from the true end of its immediate predecessor rather than a stale anchor left over from a prior generation. Already-decided segments are re-emitted on every refresh (the store uses them to refresh volatile fetch metadata), so the chain advances through the whole window each pass.
- Convert Twitch prefetch tags into descriptors with `source = PlaylistPrefetch`, keying them by the same `SegmentKey` they will carry once they appear as normal media.
- Drop ad segments (e.g. Twitch ad-marked segments): no descriptor is emitted, so
  they never enter lifecycle state and never reach the assembler.
- Preserve discontinuity and encryption metadata.
- Emit `SegmentDescriptor` values.

The planner owns all playlist-specific normalization. Later stages should not need to inspect raw `MediaSegment` fields to decide identity.

### Scheduler Reactor

A single task that owns the control plane. It is the only place lifecycle truth
lives, and it is also the thing that drives downloads — so there is no separate
executor task and no work-handoff channel between "the store" and "the executor".

The reactor is a `select!` loop (see Scheduling Model for the body) that:

- Ingests snapshots, runs the planner, and registers new
  descriptors in the `SegmentStateStore`.
- Spawns bounded fetch-and-process futures for ready work, gated by the
  `inflight.len() < max_concurrency` dispatch bound and the byte budgets.
- Applies each finished future's `SegmentOutcome` back into the store.
- Forwards `AssemblerInput` items (payloads, skips, terminal failures, end) to the assembler.
- Wakes on the earliest retry deadline to reschedule due work.
- Tears down deterministically on cancellation or authoritative end.

It must not block. All network I/O is inside the spawned futures; all AES is in
the crypto executor. The loop only mutates state and decides what to spawn.

#### SegmentStateStore

The owned state inside the reactor. Not an `Arc<Mutex<..>>`; it never leaves the
loop.

Responsibilities:

- Deduplicate discovered, queued, pending, and in-flight work by `SegmentKey`.
- On re-discovery of a known `SegmentKey`, refresh volatile fetch metadata
  (`parsed_url`, key fetch URL, byte range, `source`) while preserving lifecycle
  state (see Re-discovery must refresh fetch metadata). Never retry a stale URL.
- Track retry eligibility and terminal failures, owning the lifecycle retry budget.
- Produce ready jobs in priority order via
  `next_ready_jobs_within(slots, inflight.len(), now, &budget, window)`, reserving the estimated download bytes
  against the budget as part of admission (see Byte budget ownership). The returned
  job owns the RAII reservation, so admission and byte-charging are one step.
- Report `has_unfinished_work()` — true while any segment is `Discovered`, `Queued`,
  `InFlight`, or `RetryAt` (any deadline, including future ones). This, not
  "nothing schedulable right now", is the authoritative-end drain predicate: a
  segment waiting on a future retry deadline is unfinished work and must hold the
  stream open until it completes, terminalizes, or is skipped.
- Apply outcomes, mapping `FailureClass` to retryable-vs-terminal. `apply_outcome`
  returns `OutcomeEffects`: the `AssemblerInput` items the outcome implies (a
  `Payload` on success, a `TerminalFailed`/`Skipped` when it terminalizes or skips),
  so the assembler is told about segments that will never complete, and an optional
  `RetryNotice` the reactor turns into `DownloadEvent::RetryScheduled`.
- Prune old state for long-running live streams under one invariant: **never
  evict an entry whose `SegmentKey` can still appear in the playlist window**.
  Evicting a `Completed` entry still inside the window makes the next refresh
  re-discover and re-download it, breaking the no-duplicate guarantee — so
  pruning removes only finished entries below the current window's first MSN,
  keeping init entries and unfinished work. A discovered, queued, or retrying
  segment that slid out of the window is kept as backlog until it completes or
  terminalizes, since CDNs usually still serve it. The backlog is bounded to one
  window's worth of segments and by `max_state_entries`; past that, downloads
  are persistently slower than the stream, so the oldest backlog is dropped and
  each dropped MSN is sent to the assembler as `Skipped` (it waits on every
  planned MSN). In-flight work and unfinished inits are never dropped. The init-retention cap (`max_retained_init_records`) counts every
  finished init record and is itself subject to the invariant: it evicts, oldest
  first, only records whose map was last listed *below* the window start, never an
  in-window init (which the next refresh would otherwise re-discover and
  re-download). The store records the latest MSN each map was listed at for this. `max_state_entries` is a backstop applied *within* that rule, not a
  substitute for it: when nothing can be evicted safely, state temporarily
  exceeds the cap rather than violating the invariant.

#### fetch-and-process future

The per-segment data-plane unit the reactor spawns (`segment_engine/fetch.rs`).
Download and payload processing run in one future, so the payload is finished by
the time the reactor observes the outcome.

Responsibilities:

- Download `descriptor.parsed_url` into `Bytes` with a single request.
- Charge and release the shared `Arc<ByteBudget>` (download bytes reserved before
  reading the body and reconciled to actual; the `processing` permit reserved as an
  upper bound before decrypt and reconciled after) — this is why the budget is shared
  with the task and not owned by the store (see Byte budget ownership).
- Decrypt through the `CryptoExecutor` (off-thread) when the descriptor carries
  encryption; otherwise move the `Bytes` handle unchanged.
- Return a `SegmentOutcome` carrying either a typed `SegmentPayload` or a
  `FailureClass` — it reports the class, it does not decide retry policy.

It must not:

- Dedupe by MSN or URI, or touch the store directly.
- Decide whether a failed segment is globally retried later, or its priority.
- Predict future segments.

### Payload processing

Transforms raw segment bytes into typed payloads. This is the processing half of the
fetch-and-process future, not a separate task — it runs in the same spawned future
that downloaded the bytes, so no channel hop sits between fetch and decrypt.

Responsibilities:

- Decrypt encrypted segments through the crypto executor (via `SegmentDecryptor`;
  HLS supplies `HlsDecryptor`).
- Fetch and cache decryption keys without blocking async I/O.
- Derive the effective IV from the playlist key tag or MSN.
- Preserve `Bytes` when no transform is needed.
- Convert mutable transforms through `BytesMut` only when required.
- Return typed payloads for TS, TS init (`EXT-X-MAP` of a TS stream), fMP4 init
  and fMP4 media data.

This component is where unavoidable byte copies should happen. The rest of the pipeline should move handles.

### SequenceAssembler

Produces ordered stream events from a single typed input stream. The reactor→assembler
channel carries `AssemblerInput`, not bare payloads, so that completions, skips,
terminal failures, and end-of-stream all cross the boundary in order:

```rust
// Abridged; see segment_engine/input.rs and control.rs.
pub enum AssemblerInput {
    Payload(SegmentPayload),
    /// The store gave up on these MSNs (gap-skip policy or terminal failure of a
    /// segment the assembler is waiting on). The assembler must stop waiting and
    /// advance past them.
    Skipped { from_msn: u64, to_msn: u64 },
    /// A specific segment will never arrive (terminal failure), and why;
    /// `init_failed` when it was not fetched because its init failed.
    TerminalFailed { key: SegmentKey, msn: u64, error: SharedError, init_failed: bool },
    /// Notice the planner derived from a snapshot.
    /// Forwarded to the sink immediately on drain, never reordered; counts
    /// toward max_pending_items, never toward payload bytes.
    Notice(EngineNotice),
    /// The stream is ending and no init is unfinished: media still waiting for
    /// its init fails instead of waiting for a map that will not arrive.
    NoMoreInits,
    /// Terminal pipeline error: the buffer is dropped and the error becomes the
    /// stream's terminal `Err`.
    Fatal(DownloadError),
    /// Authoritative end: drain the reorder buffer in order, then emit StreamEnded.
    End,
}

pub enum EngineNotice {
    ManifestRefreshed { sequence_base: u64, target_duration: f64 },
    End,
    /// DASH: a Period has begun that does not carry this track.
    TrackAbsent { section_id: Option<Arc<str>>, section_start: Duration, after_sequence: u64 },
}
```

Without `Skipped`/`TerminalFailed`/`End` on this channel, a segment the store has
already marked `TerminalFailed` or `Skipped` would leave the assembler blocked on an
MSN that can never complete. The reactor derives these items from
`store.apply_outcome` and from planner-detected missing ranges.

`Notice` exists so the consumer-facing channel has exactly one producer; if the
watcher sent `EndlistEncountered`/`PlaylistRefreshed` to the client channel
directly, playlist events could race ahead of in-flight segments. The watcher
never touches the client channel: the
reactor derives notices from the snapshot it just planned (`PlaylistRefreshed` from
a new generation, `EndlistEncountered` from `TerminalCause::End`, both as
`EngineNotice`s in the planner's `PlanOutcome`) and pushes
them through `pending` like any other item. The assembler forwards a `Notice`
immediately on drain — notices carry no MSN and are never reordered — so they keep
at-refresh-time semantics with a single ordered producer. `SegmentTimeout`
and `GapSkipped` remain assembler-generated.

`Skipped` carries an MSN **range**, and the reactor's `PendingQueue` coalesces on
enqueue (`PendingQueue::push`): pushing `Skipped { from, to }` adjacent to or overlapping the tail
of `pending` extends that item instead of appending a new one. This bounds control
items independently of how wide a window-slide is — a 10 000-segment gap is one
`Skipped`, not 10 000 — and complements the `max_pending_items` cap.

Responsibilities:

- Emit fMP4 init segments before applicable media — gated per init *key*, not
  just "any init seen". Each media descriptor carries the `SegmentKey` of its
  governing `EXT-X-MAP` (`SegmentDescriptor::init_key`); the assembler holds a
  media segment until that specific init key has arrived, so a rotated or
  slow-to-fetch init cannot lose the race against the first media it covers. An
  init that terminally fails marks its key failed, and dependent media is then
  skipped as a visible gap rather than gating the stream forever. The store
  does not fetch fMP4 media whose own init failed (declared fMP4 by the
  manifest, or, for HLS, shown fMP4 by other media of that map); it fails it
  with the init's error, and keeps the failed init while such media is
  unfinished. A stream that reaches its end without emitting media
  while segments failed ends with the first failure (an init's first) rather
  than `StreamEnded`; a live stream, which does not end, fails as soon as the
  media it would start with cannot be decoded because its init failed. The
  assembler returns that error as its exit; the reactor stops when the
  assembler does, and the session reports the error as its outcome. Which
  init is
  emitted is decided by the same key, never by MSN: before each media segment
  the assembler emits that segment's init if it differs from the last one
  emitted. Arrived inits are retained by key, so a stream that switches back to
  an earlier map (for example after an inserted ad) re-emits it, and an init no
  emitted media references (a skipped ad's map) is never emitted. The retained
  inits (`max_retained_init_payloads`) and the failed init-key set are bounded.
  Eviction is least-recently-used and spares the active init, an init that
  buffered media references, one at or beyond the cursor, and one not yet
  emitted ahead of the last emitted media. The store does not download a
  completed init again; it keeps the payload and sends it to the assembler
  again when the media it admits switches to a map other than the last one
  admitted, so an evicted map is back before the media that needs it. That
  copy carries the media's MSN and no discontinuity; an init the assembler has
  not emitted yet keeps the discontinuity it arrived with. Media whose init is
  still unknown is treated as unresolved: live streams wait until the reorder
  buffer reaches its configured limit and then force a visible `GapSkipped`,
  while ENDLIST/VOD flush emits a visible `GapSkipped` instead of silently
  dropping the media. Once the stream is ending and the store has no
  unfinished init, the reactor sends `NoMoreInits`, and media still waiting
  for a map fails as if its init had. fMP4 media that completes with no map at
  all is failed by the store; a live stream skips such leading segments as
  gaps unless a declared init has failed.
- Reorder media by MSN.
- Advance past `Skipped`/`TerminalFailed` MSNs instead of waiting on them.
- Apply gap policies.
- Preserve known rate-limited media until its fixed recovery deadline;
  ordinary gap skips stop before any protected MSN in the missing range.
- Emit discontinuity and gap events.
- Forward `Notice` items to the sink immediately, without reordering.
- Reject stale completed segments (stale = MSN below the emit cursor: already
  emitted or already skipped).
- Continue draining `AssemblerInput` even when reorder buffers are under pressure, because the next item may unblock the buffer.

When the reorder buffer is at a `buffer_limits` cap (`max_segments` or
`max_bytes`) and blocked on a missing
MSN, the assembler does not wait out the gap policy's count/duration threshold:
buffer-over-budget forces the skip decision immediately — the blocking gap is
skipped, the gap event is emitted, and emission resumes. A late completion for a
skipped MSN is then rejected as stale. This is the defined enforcement action for
`buffer_limits`; waiting at the cap would recreate exactly the deadlock
the keep-draining rule exists to prevent. The same fail-safe applies when the
cursor media is gated on an unresolved fMP4 init key: below the buffer limit the
assembler still waits for a slow init, but at the limit it skips that media as a
visible `GapSkipped` and advances. For VOD, the reactor's reordering window keeps
the buffer near both limits, and a VOD stream that waits for every segment is
exempt from the forced skip (see "Reordering window (VOD and throttled live
output)").

### Output sink (`AssemblerSink`)

Owns the final consumer-facing stream boundary. It is an `AssemblerSink` the
assembler calls inline (no extra channel hop); for HLS, `HlsEventSink`
(`hls/engine/output.rs`); for DASH, each track's `TrackSink` feeds the muxer.

Responsibilities:

- Convert assembled payloads into `HlsStreamEvent`.
- Convert `EngineNotice` items into their `HlsStreamEvent` counterparts
  (`PlaylistRefreshed`, `EndlistEncountered`).
- Propagate terminal stream events.
- Keep downstream send errors visible.

## Core Data Model

### SegmentKey

`SegmentKey` is the canonical identity for lifecycle and scheduling.

```rust
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct SegmentKey {
    pub kind: SegmentKind,
    pub uri: Arc<str>,
    pub byte_range: Option<ByteRangeKey>,
    /// Manifest context (DASH Period + Representation); `None` for HLS.
    pub scope: Option<Arc<str>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SegmentKind {
    Init,
    Media,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ByteRangeKey {
    pub length: u64,
    pub offset: u64,
}
```

Rules:

- Do not use MSN alone as identity.
- Do not use formatted strings as the primary identity.
- Include BYTERANGE in identity. `ByteRangeKey.offset` is the resolved absolute
  offset, not an `Option`: the planner must infer it from the prior
  segment's end (the BYTERANGE inference chain) before building the
  key. A BYTERANGE that has no explicit offset and no inferable predecessor is a
  skip, not an `offset == 0` guess.
- Init and media at the same URI are distinct resources, so `SegmentKind`
  separates them in identity. Prefetch is **not** a kind: a Twitch
  `PREFETCH_SEGMENT` URL is the same resource that reappears as a normal media
  segment on the next refresh, so keying it by a `PlaylistPrefetch` kind would
  split one resource into two keys and download its bytes twice — exactly the
  cross-refresh duplication this model exists to prevent. Prefetch-ness lives on
  `SegmentDescriptor::source` (scheduling priority only), never on the key.

### Identity Normalization

`SegmentKey.uri` is a typed handle, but typing alone does not make identity
stable — the string it holds still has to be stable across playlist refreshes for
dedup to work. This is the policy that actually decides whether the
"no duplicate downloads across refreshes" goal is met, so it is specified here
rather than left to URL construction.

The problem: token-bearing CDNs (Twitch, signed-URL providers) can rotate auth
query parameters on every refresh while the underlying segment is unchanged. If
the rotated query is part of identity, the same segment looks new on each refresh
and is downloaded repeatedly. If too much of the URL is stripped, distinct
segments collide.

Rules:

- Identity is the normalized path plus an explicit set of **significant** query
  keys. Insignificant keys (rotating tokens, signatures, expiries) are excluded
  from the normalized URI used to build `SegmentKey.uri`.
- Which query keys are significant is **per-source policy**, because sources
  differ (Twitch already has bespoke handling). Expose it as a small hook:

  ```rust
  pub trait IdentityPolicy: Send + Sync {
      /// Produce the canonical identity URI for a resolved segment URL.
      fn canonical_uri(&self, resolved: &Url) -> Arc<str>;
  }
  ```

- The default policy (`FullUrlIdentity`) keeps the full resolved URL, so sources
  without a known token scheme are never under-deduplicated. The consequence is
  that rotated-auth-param dedup is **not** a global guarantee: it holds only for a
  source that has a configured token-aware policy (`StripQueryIdentity`, selected
  through `SegmentIdentityPolicy`). Stripping arbitrary query params by default
  would risk merging genuinely distinct segments, which is the worse failure.
- A session whose source URL can be replaced has an `identity_base`, which takes
  the place of the policy: the caller declares by passing a refresher that the
  query of a segment URL is only a signature (see Source refresh).
- After a media playlist has moved, the policy is applied to the URL the segment
  would have had at the old location (see Moved media playlists).
- Normalization happens once, in the planner, before the key exists.
  Later stages compare keys, never URLs.
- MSN is not a substitute for URI identity: it resets across discontinuities and
  playlist reloads, so it cannot anchor identity (see the MSN-alone rule above).

### SegmentDescriptor

`SegmentDescriptor` is the normalized input to lifecycle scheduling.

```rust
pub struct SegmentDescriptor {
    pub key: SegmentKey,
    pub msn: u64,
    pub source: SegmentSource,
    pub parsed_url: Arc<Url>,
    pub discontinuity: bool,
    pub encryption: Option<EncryptionDescriptor>,
    /// For media governed by an EXT-X-MAP: the key of that init resource. The
    /// assembler gates this media's emission on the init's arrival, so a
    /// rotated init cannot lose the race against the first media it covers.
    pub init_key: Option<SegmentKey>,
    /// Protocol metadata, e.g. `SegmentMeta::Hls(Arc<hls::MediaSegment>)`.
    pub meta: SegmentMeta,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SegmentSource {
    Playlist,
    PlaylistPrefetch,
}
```

The descriptor carries parser-native structures in `meta` for output construction, but identity and scheduling use the typed fields. The core reads `meta` only through its accessors (a declared container for payload classification, and the `ResourceId` for events); HLS declares no container, so fetch detects it from the body.

`source` carries prefetch-ness for scheduling priority only; it is deliberately
absent from `SegmentKey` (see `SegmentKind`). When a prefetch URI later appears
as a normal media segment, it resolves to the same `SegmentKey`, so the state
store recognizes it as already known and the `source` simply upgrades from
`PlaylistPrefetch` to `Playlist`.

`key.uri` and `parsed_url` are not redundant: `key.uri` is the normalized
identity string (auth params stripped per `IdentityPolicy`), while `parsed_url`
is the full URL actually fetched, retaining the rotating auth params the CDN
requires. Identity dedup uses `key.uri`; the fetch-and-process future downloads `parsed_url`.

#### Re-discovery must refresh fetch metadata

Because identity is stable but the fetch URL is not, re-discovering an existing
`SegmentKey` is **not a no-op** — it must refresh the volatile fetch metadata, or
dedup will pin a stale (possibly expired) signed URL and later fetch or retry the
wrong request. When `store.ingest` sees a descriptor whose `SegmentKey` already
exists, it merges by lifecycle state:

- `Discovered`, `Queued`, `RetryAt`: refresh `parsed_url`, the encryption fetch URL
  (see EncryptionDescriptor), and volatile descriptor fields (byte range,
  discontinuity, `source` upgrade) from the newest descriptor. Preserve lifecycle
  state — attempt count, retry deadline, insertion order. The next fetch or retry
  then uses the fresh URL.
- `InFlight`: leave the in-flight attempt's URL alone (it is already downloading),
  but record the refreshed `parsed_url` so that if the attempt fails and reschedules
  to `RetryAt`, the retry uses the fresh URL, not the one that was in flight.
- `Completed`, `TerminalFailed`: no refresh — these are never fetched again.

This is the same identity-stable / fetch-volatile split applied over time rather
than across the prefetch→media transition.

For `SegmentKind::Init`, `msn` is the MSN of the first segment the map governs
at that point of the playlist window; the planner emits one descriptor at every
map change. The store's record keeps the MSN it was first planned with, which
orders and bounds init admission, and tracks the latest MSN the map was listed
at for pruning. The MSN never participates in identity, and the sequence
assembler matches inits to media by `SegmentDescriptor::init_key`, not by MSN:
an init the store sends again carries the MSN of the media it precedes, which
can be later than the earliest media it governs.

### EncryptionDescriptor

`EncryptionDescriptor` is the normalized encryption metadata needed by payload processing. The planner creates it, so processing never reinterprets raw playlist key tags.

```rust
pub struct EncryptionDescriptor {
    pub method: EncryptionMethod,
    /// Normalized cache identity for the key (auth params stripped per the
    /// source's IdentityPolicy). Stable across refreshes.
    pub key_identity_uri: Arc<str>,
    /// Full URL actually fetched, retaining rotating auth params. Refreshed on
    /// re-discovery, exactly like SegmentDescriptor::parsed_url.
    pub key_fetch_url: Arc<Url>,
    pub iv: EffectiveIv,
    pub key_format: KeyFormat,
}

pub enum EncryptionMethod {
    Aes128Cbc,
    /// Any method the processor cannot decrypt yet (SAMPLE-AES, AES-256, ...).
    /// Carries the raw method token for diagnostics. Always maps to a terminal
    /// segment failure; do not add per-method variants until the decrypt path
    /// for that method actually exists.
    Unsupported(Arc<str>),
}

pub enum EffectiveIv {
    Explicit([u8; 16]),
    MediaSequenceDerived(u64),
}

pub enum KeyFormat {
    Identity,
    Unsupported(Arc<str>),
}
```

Rules:

- AES-128 CBC with `KEYFORMAT=identity` is the only supported method.
- If an AES-128 key tag omits IV for media, derive the IV from the segment MSN
  before decryption.
- If an AES-128 key tag applies to an `EXT-X-MAP`, it must include an explicit
  IV. A missing init-map IV is normalized to `EncryptionMethod::Unsupported` so
  the init segment fails terminally instead of being decrypted with a media MSN.
- `EncryptionMethod::Unsupported` and `KeyFormat::Unsupported` map to terminal
  segment failures. SAMPLE-AES is intentionally not a first-class method: it
  needs NAL/container-aware partial decryption, not a cipher swap, so it stays in
  `Unsupported` until that path is implemented.
- Cache fetched keys by `key_identity_uri` and key format — never by the full
  `key_fetch_url`, whose rotating auth params would defeat every cache hit.
  Resolve `key_identity_uri` with the same source-specific `IdentityPolicy` used
  for segment identity.
- Honor a key cache TTL; on expiry, re-fetch using the latest `key_fetch_url`
  (refreshed on re-discovery), not the URL the key was first fetched with.
- Do not store raw key bytes in logs or tracing fields.

### SegmentState

```rust
pub enum SegmentState {
    Discovered,
    Queued,
    InFlight,
    Completed,
    RetryAt { retry_at: Instant },
    TerminalFailed { error: SharedError },
}

pub enum FailureClass {
    Http(u16),
    /// 429, or 503 with `Retry-After`: retried after `delay` without spending
    /// the retry budget, until `StoreConfig::max_throttled` has passed.
    RateLimited { status: u16, delay: Duration, held_back: bool },
    Network,
    Timeout,
    Decode,
    UnsupportedCrypto,
    InvalidFormat,
    /// The byte budget could not grow to fit the body. Retryable.
    OverBudget,
    /// The segment exceeds the configured per-segment maximum. Terminal.
    Oversize,
}
```

Attempt counts and other per-segment bookkeeping live in the store's
`SegmentRecord`, not in the state. Skipped segments leave lifecycle state through
`AssemblerInput::Skipped`; there is no `Skipped` state.

`FailureClass` is the machine-readable classification; `reason: Arc<str>` is the
human-readable detail. Retry policy (see Retry Model) and the per-class
observability counters key off `FailureClass`, so neither parses the string.

Rules:

- A segment can be scheduled only from `Discovered` or `Queued` (a due `RetryAt`
  is promoted to `Queued`).
- `Completed` and `TerminalFailed` are not schedulable.
- The retry budget belongs to the state store; the future never repeats its request.
- State transitions should be unit-tested directly.

### SegmentOutcome

```rust
pub enum SegmentOutcome {
    Completed {
        key: SegmentKey,
        msn: u64,
        payload: SegmentPayload,
    },
    Failed {
        key: SegmentKey,
        msn: u64,
        class: FailureClass,
        reason: Arc<str>,
        /// The precise error when the failure site has one (a key fetch names
        /// the key, not the segment).
        error: Option<DownloadError>,
    },
}
```

The fetch-and-process future reports the observed `FailureClass`; the state store
decides retryable-vs-terminal from that class and the remaining lifecycle budget,
rather than the future pre-deciding a `retryable` bool.

### SegmentPayload

```rust
pub enum SegmentPayload {
    Ts {
        data: Bytes,
        descriptor: Arc<SegmentDescriptor>,
    },
    Mp4Init {
        data: Bytes,
        descriptor: Arc<SegmentDescriptor>,
    },
    /// An `EXT-X-MAP` section of an MPEG-TS stream (PAT/PMT packets).
    TsInit {
        data: Bytes,
        descriptor: Arc<SegmentDescriptor>,
    },
    Mp4Media {
        data: Bytes,
        descriptor: Arc<SegmentDescriptor>,
    },
}
```

`SegmentPayload` moves through channels by value. Cloning clones `Bytes` handles, not byte buffers.

## Zero-Copy Strategy

Use zero-copy where it has a measurable payoff: media payload bytes.

Rules:

- HTTP response bodies should become `Bytes`.
- Scheduler, processor, assembler, and output channels should move payload structs containing `Bytes`.
- Reorder buffers should store payload handles, not copied buffers.
- Metadata should use simple owned or shared types (`Arc<str>`, `Arc<Url>`, typed keys).
- Do not over-optimize small strings or parser metadata if it makes ownership harder to reason about.

Mutable transforms are the exception:

```text
Bytes -> BytesMut -> decrypt/repair/transmux -> Bytes
```

This allows one intentional copy only when mutation is genuinely required. AES-CBC decryption, transmuxing, or repair stages may need new output bytes.

## Encrypted Streams

Encryption and decryption are CPU-bound once the key bytes and encrypted payload are available. The async runtime must not perform AES work on core I/O worker threads.

The encrypted-stream flow runs inside one fetch-and-process future except
the final hand-off:

```text
fetch-and-process future:
    download             -> raw encrypted Bytes
    key cache / key fetch
    CryptoExecutor       -> decrypted Bytes (off-thread)
    wrap                 -> SegmentPayload
                              |
                   (reactor) -> SequenceAssembler
```

### Key and IV Handling

- Fetch keys asynchronously with retry/backoff, using `key_fetch_url` (full URL).
- Cache successful key fetches by `key_identity_uri` and key format, with a TTL;
  signed key URLs rotate, so the identity URI is the cache key and the fetch URL is
  refreshed on re-discovery.
- Coalesce concurrent fetches of the same key (single-flight by
  `key_identity_uri`): at a key rotation, up to `max_concurrency` fetch-and-process
  futures hit the same uncached key at once, and without coalescing each issues its
  own request. One fetch is in flight per identity; the rest await its result.
- Validate AES-128 keys are exactly 16 bytes.
- Parse explicit IV values once during planning or processing.
- Derive missing AES-128 CBC IVs from the segment MSN.
- Avoid logging raw keys, IVs, cookies, or signed URLs.

### CryptoExecutor

Decryption goes through `CryptoExecutor` (`segment_engine/crypto.rs`) so the
execution strategy can change without touching the rest of the pipeline. It
dispatches on a closed backend enum rather than a `dyn` trait: a trait with
`async fn decrypt_aes128_cbc` is not dyn-compatible, and an enum gives runtime
selection with no object-safety problem and no `async_trait` boxing.

```rust
pub enum CryptoBackend {
    /// Decrypt on the calling task. Only for tests or callers already on a
    /// blocking-tolerant thread.
    Inline,
    /// `tokio::task::spawn_blocking`.
    TokioBlocking,
}

impl CryptoExecutor {
    pub async fn decrypt_aes128_cbc(
        &self,
        data: Bytes,
        key: [u8; 16],
        iv: [u8; 16],
    ) -> Result<Bytes, DownloadError>;
}
```

The engine uses `TokioBlocking` (`Inline` when
`offload_decryption_to_cpu_pool` is off):

- It integrates with the existing Tokio runtime and keeps AES off async I/O workers.
- Segment-level parallelism already exists through concurrent segment processing.
- AES-128 CBC is chained within a segment, so useful parallelism is mostly across segments, not within one segment.
- It avoids a second CPU pool. Add a dedicated pool backend only if profiling shows
  encrypted streams contending with other blocking work.

### Copy Behavior

AES-CBC decryption requires mutable output. The expected copy path is:

```text
encrypted Bytes -> mutable buffer -> decrypt in place -> decrypted Bytes
```

This is an intentional exception to the zero-copy payload rule. The no-op clear segment path should remain zero-copy; encrypted segments should perform one controlled copy or allocation for decrypted output.

## Scheduling Model

### The Reactor Loop

The `SegmentStateStore` is owned by the reactor task and never leaves it — not an
`Arc<Mutex<..>>`, and not a separate task the executor messages for work. The same
loop that owns the state also drives the downloads, so the only "channel" between
scheduling and execution is the spawned task itself. In-flight work lives in a
`JoinSet` (chosen deliberately — see below); concurrency is bounded by the
dispatch gate's `inflight.len() < max_concurrency` check (the reactor is the sole
spawner, so the JoinSet's own length is the limit), and outcomes return through
`JoinSet::join_next`, which is intrinsically bounded by that same limit (there is
no separate, sizeable outcome channel to overflow under a failure storm).

The loop must never `.await` a blocking operation inside a `select!` arm — doing so
suspends every other arm (discovery, retry, cancellation, other completions). The
two places this matters are completion forwarding and snapshot intake, handled by a
permit-driven forward and a coalescing watch channel respectively:

A simplified sketch of `run_reactor` (`segment_engine/reactor.rs`); the real loop
also wakes on emit-cursor and rate-limit-hold changes and stops when the assembler
closes on its own:

```rust
// `pending`: reactor-local PendingQueue of AssemblerInput. Carries payloads AND control
// items (Skipped / TerminalFailed / Notice / End). Bounded two ways: payload bytes
// against max_pending_payload_bytes, total items against max_pending_items; adjacent
// Skipped ranges are coalesced on push so control items cannot grow unbounded (see
// SequenceAssembler).
// `pending.payload_bytes()`: running counter of payload bytes in `pending`, maintained
// on push/pop — never recomputed by walking the buffer.
// `planner`: the SegmentPlanner (HLS: PlannerContext — cross-snapshot BYTERANGE
// inference chain and last contiguous planned MSN, see Planner).
// `budget`: Arc<ByteBudget> shared with the spawned tasks (see Byte budget ownership).
// The reactor reserves download bytes at admission (via next_ready_jobs_within) and hands the
// RAII reservation to the task; the task reconciles it to the real size and reserves
// processing bytes itself.
let mut ending = false;     // a terminal cause was seen: drain known work, then finish
let mut end_queued = false; // AssemblerInput::End enqueued exactly once
loop {
    let terminal = tokio::select! {
        // Discovery. `if !ending` disables this arm once ending starts, so a closed
        // watch (changed() returns Err immediately, forever) cannot hot-loop.
        // Also gated on pending capacity: while `pending` is at its item cap, suspend
        // snapshot intake so missing-range pushes can't grow it unbounded. The watch
        // retains the latest value (incl. a terminal one), so nothing is lost — the
        // arm re-enables and re-reads once `pending` drains.
        changed = snapshot_rx.changed(),
            if !ending && pending.len() < max_pending_items => {
            match changed {
                Ok(()) => {
                    let snapshot = snapshot_rx.borrow_and_update().clone();
                    // The terminal cause is explicit on the snapshot, never inferred
                    // from a sender drop. A `Failed` snapshot is the only one not
                    // planned; an ENDLIST snapshot still carries the final window, so
                    // it is planned/ingested like any other *before* `ending` is set.
                    let planned = planner.plan(&snapshot);
                    match planned.terminal.clone() {
                        Some(TerminalCause::Failed(error)) =>
                            Some(Terminal::PipelineError(error.to_string().into())),
                        terminal => {
                            store.ingest(planned.descriptors, Instant::now());
                            for (from_msn, to_msn) in planned.missing {
                                pending.push(AssemblerInput::Skipped { from_msn, to_msn });
                            }
                            // Snapshot-derived notices (PlaylistRefreshed /
                            // EndlistEncountered) cross the same ordered boundary
                            // as payloads — see AssemblerInput::Notice.
                            for notice in planned.notices {
                                pending.push(AssemblerInput::Notice(notice));
                            }
                            if matches!(terminal, Some(TerminalCause::End)) {
                                ending = true;
                            }
                            None
                        }
                    }
                }
                // Sender dropped WITHOUT a terminal snapshot first: the watcher task
                // died (fetch/parse failure), not a clean end. Pipeline error, not End.
                Err(_) => Some(Terminal::PipelineError("watcher failed".into())),
            }
        }
        // Completion: apply_outcome returns the assembler events this outcome implies
        // — Payload on success, TerminalFailed/Skipped when the store terminalizes or
        // skips. All cross the same boundary, in order.
        Some(joined) = inflight.join_next() => {
            match joined {
                Ok(outcome) => {
                    let effects = store.apply_outcome(outcome, Instant::now());
                    for ev in effects.assembler_inputs {
                        pending.push(ev);                // coalesces adjacent Skipped
                    }
                    // effects.retry_notice -> DownloadEvent::RetryScheduled
                    None
                }
                Err(e) if e.is_cancelled() => None,      // aborted on shutdown
                Err(_) => Some(Terminal::PipelineError("segment task panicked".into())),
            }
        }
        // Forward: only when an item is buffered AND downstream has a permit.
        permit = assembler_tx.reserve(), if !pending.is_empty() => {
            match permit {
                Ok(permit) => { permit.send(pending.pop()?); None } // sync send
                Err(_) => Some(Terminal::DownstreamClosed), // sink gone: terminal, visible
            }
        }
        // Due retries are promoted out of the heap every loop pass (not only
        // at admission), so a deadline that elapses while the dispatch gate
        // is closed becomes Queued work and stops driving this arm — a past
        // deadline must never leave the arm permanently ready (busy-spin).
        // next_retry_deadline() returns a far-future Instant when no retry is
        // pending, keeping this arm inert rather than spinning.
        _ = sleep_until(store.next_retry_deadline()) => None,
        _ = cancel.cancelled() => Some(Terminal::Cancelled),
    };
    if let Some(cause) = terminal { break cause; }

    // Authoritative end: enqueue End only once *all lifecycle work is finished*, not
    // merely once nothing is schedulable right now. `has_unfinished_work()` covers
    // Discovered/Queued/InFlight AND every RetryAt (including future deadlines), so a
    // final-window segment waiting on a retry deadline holds the stream open — the
    // sleep_until(next_retry_deadline) arm wakes the loop to run it before End.
    if ending && !store.has_unfinished_work() {
        if !end_queued {
            pending.push(AssemblerInput::End);        // last item; drains via forward arm
            end_queued = true;
        } else if pending.is_empty() {                // End has been forwarded
            break Terminal::AuthoritativeEnd;
        }
    }

    // Top-up gate. The download-byte budget is enforced *at admission*:
    // next_ready_jobs_within reserves the estimated download bytes against `budget` and
    // hands back jobs that own their RAII reservations, stopping early when there is no
    // ready work OR the budget cannot fit the next estimate. Reserving before the spawn (not inside the task) closes
    // the check-then-spawn-then-reserve race where many tasks pass an advisory read
    // before any of them has charged. Pending payload bytes / item count stay reactor-
    // local gates. This runs while `ending` too — the final ENDLIST/VOD window is ready
    // work that must download before the drain condition above can be satisfied.
    if pending.payload_bytes() < max_pending_payload_bytes
        && pending.len() < max_pending_items
    {
        let slots = max_concurrency - inflight.len();
        let (jobs, inputs) =
            store.next_ready_jobs_within(slots, inflight.len(), Instant::now(), &budget, media_window);
        for input in inputs { pending.push(input); }   // admission-time oversize
        for job in jobs { inflight.spawn(fetch_and_process(job, fetch_ctx.clone())); }
    }
}
```

Why this shape:

- **`reserve()`-then-`send` forwarding, not `send().await`.** A bare
  `assembler_tx.send(payload).await` inside the completion arm would stall the whole
  reactor whenever the assembler is backpressured — no snapshots polled, no retries
  fired, no cancellation observed. Buffering into `pending` and forwarding only when
  `assembler_tx.reserve()` yields a permit keeps every arm live. A closed downstream
  (`reserve()` → `Err`) is **terminal and surfaced**, never `.ok()`-swallowed,
  honoring the output sink's "send errors visible" contract.
- **`JoinSet`, not `FuturesUnordered`.** Cancellation semantics differ:
  `JoinSet::drop`/`abort_all` aborts its tasks, whereas a `FuturesUnordered` of
  detached `JoinHandle`s would drop the handles and leave the spawned tasks running.
  The shutdown contract depends on abort-on-drop, so the in-flight set is a `JoinSet`
  (`spawn`/`join_next`/`abort_all`).
- **`pending` is bounded in two dimensions, from both producers.** Payload items
  count against `max_pending_payload_bytes`; *all* items (including near-zero-byte
  `Skipped`/`TerminalFailed`) count against `max_pending_items`. Both producers
  respect the item cap: the dispatch gate stops spawning downloads (so completion
  pushes stay bounded), and the discovery arm is guarded by
  `pending.len() < max_pending_items` (so snapshot-derived missing-range pushes are
  suspended, not unbounded). The only overshoot is the in-flight set's completions
  (≤ `max_concurrency`), which cannot be refused once the work is done. Adjacent
  `Skipped` ranges are also coalesced on push (`PendingQueue::push`), so a
  wide window-slide is one item, not many. `push` never drops items — the bound is
  enforced by suspending the producer, never by discarding an event.
- **One typed boundary to the assembler.** `pending` holds `AssemblerInput`, not
  bare payloads, so terminal failures, skips, and end-of-stream cross the same
  ordered channel as payloads. Without this, the assembler would wait forever on a
  segment the store has already marked `TerminalFailed` or `Skipped` (see
  SequenceAssembler).
- **Explicit terminal cause, not inferred from a sender drop.** The snapshot carries
  `terminal: Option<TerminalCause>` (`End` or a failure). Only `End` begins the
  authoritative-end drain; `Failed`, and a bare `changed()` → `Err` (the watcher task
  died before signalling anything), both become a pipeline-error terminal. A watcher
  fetch/parse failure can never masquerade as a clean ENDLIST.
- **`ending` separates "no more snapshots" from "stop working".** It is disabled on
  the discovery arm via `if !ending`, so the now-closed watch cannot hot-loop the
  reactor. The loop keeps draining already-known work, enqueues `AssemblerInput::End`
  as the final item, forwards it, and only then breaks `Terminal::AuthoritativeEnd`.
  Cancellation, by contrast, breaks immediately.

`store.next_ready_jobs_within(slots, inflight.len(), now, &budget, window)` returns up to `slots`
schedulable segments in priority order, reserves each one's estimated download
bytes against `budget`, and marks it in-flight — all in one call, so dedup,
scheduling, and byte admission share one decision point with no lock, no
work-handoff protocol, and no check-then-reserve race. It stops early when there
is no ready work *or* the budget cannot fit the next estimate. `window` (a
`MediaWindow` from the assembler's emit cursor) limits media admission for VOD and
throttled live output (see Reordering window). While the window bounds segments,
an init is admitted only within `max(2 × segments, 16)` MSNs of the cursor, so a
stream with many maps does not fetch them all ahead of the media that uses them.

The reactor body must stay cheap: `ingest`, `apply_outcome`,
`next_ready_jobs_within`, and the permit-send are in-memory operations. All network
I/O lives in the spawned tasks; all AES lives in the crypto executor. If the loop ever does real work, it stops
being able to dispatch.

### Priority

Priority order:

1. `SegmentKind::Init`.
2. `SegmentKind::Media` with `source == Playlist`.
3. `SegmentKind::Media` with `source == PlaylistPrefetch`.

Prefetch ranks last by reading `SegmentDescriptor::source`, not by a distinct
`SegmentKind`, so a prefetch URI and its later media incarnation still resolve to
one `SegmentKey` (see Core Data Model).

Within the same priority:

1. Lower MSN first.
2. Earlier retry deadline first.
3. Stable descriptor insertion order as tie-breaker.

Lower-MSN-first is a deliberate ordering choice, not a neutral default: after a
stall it drains the oldest pending media before the live edge, favoring ordered
catch-up over latency. That is correct for archival/VOD output. A future
low-latency-live mode would want bounded catch-up or newest-first, so the order
lives in one comparator rather than across the scheduler.

### Ready Queue Structures

The store keeps:

- `BTreeSet<ReadyEntry>` (with a `ready_lookup` map back to keys) for ordered ready work.
- `BinaryHeap<Reverse<RetryEntry>>` for retry deadlines.
- `HashMap<SegmentKey, SegmentRecord>` for authoritative state.

This avoids repeated batch sorting on hot paths and keeps the scheduler simple.

The `HashMap` is the single source of truth; the ready set and retry heap are
**advisory** indexes. Pruning for long-running live streams (`max_state_entries`)
can evict a `HashMap` entry whose `SegmentKey` still sits in the queue or heap, so
a popped key may be stale or absent. Therefore `next_ready_jobs_within` re-validates each
popped key against the `HashMap` and silently drops keys that are gone or no
longer schedulable (lazy deletion / tombstones). Never treat a queue/heap entry as
authoritative on its own.

## Retry Model

A segment has one retry scope: `SegmentStateStore` (in the reactor) reschedules it
after a fetch-and-process attempt fails. An attempt sends one segment request, so
`max_segment_retries` is the number of repeated requests.

The future must not repeat a request itself. It holds a concurrency slot and its
download byte reservation for its whole duration, and it can only use the URL
captured at spawn — re-discovery refreshes the store, never a running future. A
second retry loop inside it would also multiply with the store's budget.
Rescheduling frees the slot and the reservation and re-engages the refreshed-URL
path.

Examples:

- TCP reset, or a timeout while reading the body.
- HTTP 5xx.
- CDN returns a transient 404 for a segment that may appear shortly.

Classification, expressed over `FailureClass`:

- Retryable: `Http(404 | 425 | 429 | 500..=599)`, `Network`, `Timeout`, `Decode`.
- Conditionally retryable: `Http(401 | 403)` — see auth-failure rule below.
- Retried without spending the budget: `RateLimited`, until `max_throttled` has
  passed (see Bounded rate-limit holds).
- `OverBudget` requeues immediately for exclusive admission without spending a network retry.
- Terminal: `UnsupportedCrypto`, `InvalidFormat`, `Oversize`, and malformed URLs
  (which never produce a job).

The state store owns this mapping: the fetch-and-process future reports a
`FailureClass`, and the store decides retryable-vs-terminal from the class and the
remaining lifecycle budget.

#### Auth failures and stale signed URLs

`Http(401 | 403)` is **not unconditionally terminal**, because a signed URL can
expire mid-flight while a newer playlist has already refreshed it (see Re-discovery
must refresh fetch metadata). The store records the descriptor generation each
in-flight attempt used. On a 401/403:

- If the store now holds a **fresher** `parsed_url`/`key_fetch_url` for that
  `SegmentKey` than the failing attempt used (re-discovery advanced the generation),
  treat it as retryable and reschedule against the fresh URL, consuming one
  lifecycle reschedule. The denial was against a URL that is already stale.
- If the attempt already used the freshest URL (no newer generation), terminalize —
  the auth denial is real, not an expiry.

This is bounded: each refreshed-URL retry spends lifecycle budget, so a CDN that
401/403s even the freshest URL terminalizes once the budget is exhausted, with no
retry loop.

## Backpressure and Memory

Backpressure is based on bytes in the pipeline, not only segment count.

Budgets:

- `max_segment_size_bytes` limits each segment body (128 MiB by default,
  zero disables the limit). For a byte range this applies to the requested
  bytes, including when the origin returns the entire file.
- `max_inflight_download_bytes` — raw response bodies, from download start until
  consumed (wrapped on the clear path, or fed to decrypt on the encrypted path).
- `max_processing_bytes` — decrypted/transformed **output** resident in the
  decrypt/transform stage. The encrypted input stays under download bytes, so input
  and output are both counted while they coexist (see release points below).
- `buffer_limits` (`max_bytes`, `max_segments`) — payloads buffered in the
  assembler awaiting order.
- `max_pending_payload_bytes` — completed payloads buffered in the reactor between
  completion and the downstream permit-send.
- `max_pending_items` — total `AssemblerInput` items buffered in the reactor,
  including near-zero-byte control items (`Skipped`/`TerminalFailed`/`Notice`/`End`)
  that `max_pending_payload_bytes` does not bound. Without it, control items pile up
  unbounded under a slow downstream.
- `max_state_entries` — control-plane records, independent of bytes.

A segment's size is not known at admission — no HTTP request has been made yet, so
there is no `Content-Length` to consult. The admission estimate for
`max_inflight_download_bytes` is therefore `ByteRangeKey.length` when the segment
has a byte range (the one size the playlist states exactly), and otherwise a
running estimate of recent actual segment sizes, falling back to a configured
per-segment default before any segment has completed (without that fallback the
budget cannot gate at all). The reservation is then reconciled twice: against
`Content-Length` when the response headers arrive, and against the actual size as
the body streams. A body that exceeds its
reservation does not silently overrun: the task acquires additional capacity before
appending each over-budget chunk and aborts the segment if the budget cannot be
extended (see Byte budget ownership).

### Byte lifecycle and release points

Each budget must have a defined charge and release point, with **no uncounted
window in between**, or encrypted streams undercount and the crypto stage becomes
an unbounded sink. The raw body therefore stays charged until decrypt actually
consumes it — it is never released "on body completion" into a gap while a task
waits for a crypto slot:

- `max_inflight_download_bytes` covers the raw response body from download start
  until the body is no longer resident: on the clear path, until the payload is
  wrapped and its handle moves to `pending`; on the encrypted path, until
  decryption has consumed the encrypted input. The body is continuously charged
  while a task is parked waiting for a crypto slot — there is no release-then-recharge
  hole.
- `max_processing_bytes` covers the **decrypted/transformed output** (and any
  transmux/repair output). Because the output size is unknown until padding is
  removed, it is reserved at an upper bound (the encrypted input length) before
  decrypt dispatches, reconciled to the actual output size after decrypt, and
  released when the payload is wrapped. At peak, an encrypted segment holds its input
  under download bytes and its (reserved) output under processing bytes
  simultaneously, so both are counted. The processing reservation is held by the
  fetch-and-process future until wrap, not released at decrypt return. On the
  clear path the download reservation plays the same role, held until wrap.
- `max_pending_payload_bytes` covers the wrapped payload from when it enters the
  reactor's `pending` buffer until the permit-send downstream.
- `buffer_limits.max_bytes` covers a payload from when the assembler buffers it
  until emit or skip.

Crypto admission is gated by **bytes, not queue depth**: a handful of large
segments can exceed memory while the number of queued decrypts stays low. Because decrypt runs inside the
fetch-and-process task, enforce this with a shared byte-counting gate (a
`max_processing_bytes` semaphore). The decrypted output size is not known until
after padding removal, so the task **reserves an upper bound before dispatching
crypto** — the encrypted input length, since AES-CBC output is never larger than its
input — and reconciles the reservation to the actual output size once decrypt
returns, releasing fully on wrap. A task parked on that gate still holds its
encrypted input's download reservation, so that capacity stays unavailable and the
reactor's admission step (`next_ready_jobs_within`) cannot reserve for new downloads — a
decrypt backlog throttles the front of the pipeline instead of piling up uncounted
bytes.

A segment larger than the shared budget takes all permits for that stage.
It can use up to the configured per-segment maximum. DASH applies this rule
independently to each track. The processing gate admits waiters in FIFO order.
An encrypted segment can hold both the input and the decrypted output in memory
at once, so these budgets do not bound total resident memory.

### Byte budget ownership

The byte budgets are **not** part of `SegmentStateStore`. The store is the reactor's
single-owner control-plane state and is never touched by the spawned tasks (see
fetch-and-process future), but those tasks are exactly who discovers real body sizes
and waits on the crypto byte gate. Putting byte accounting on the store would require
tasks to reach into it, breaking the single-owner property.

Instead, byte accounting lives in a separate `Arc<ByteBudget>` owned by the runtime
and shared by the reactor and every task. Both budgets are **counting reservation
primitives**, not bare counters you read then charge — a reservation is acquired
up front and held by an RAII guard that releases on drop:

```rust
// Abridged; see segment_engine/budget.rs.
pub struct ByteBudget {
    pub download: ByteSemaphore,    // max_inflight_download_bytes
    pub processing: ByteSemaphore,  // max_processing_bytes
}

/// RAII byte reservation. Releases its held bytes on drop. `grow` tries to acquire
/// more capacity so a reservation can track a body whose real size exceeds the
/// initial estimate; it is non-blocking and returns `Err` rather than waiting, so a
/// caller that cannot grow aborts instead of risking a mutual-wait deadlock.
pub struct ByteReservation { /* held: u64, source: ... */ }
impl ByteSemaphore {
    fn try_reserve(&self, bytes: u64) -> Option<ByteReservation>;
}
impl ByteReservation {
    fn grow(&mut self, extra: u64) -> Result<(), BudgetExceeded>;  // non-blocking
    fn reconcile(&mut self, actual: u64);   // shrink to the true size
}
```

- **Download bytes are reserved at admission.** `next_ready_jobs_within`
  charges the known byte range length or the running size estimate up to the
  full download budget. Exclusive retries reserve the entire budget. Admission
  stops when the charge cannot be reserved. Each task receives the reservation
  before it starts and holds it until decrypt consumes the input or the clear
  payload is wrapped.
- **A body larger than its reservation is enforced at chunk granularity.** Chunked or
  under-reported responses can exceed the estimate. Before appending a chunk that
  would push the running size past the current reservation, the task calls
  `reservation.grow(delta)` up to the full budget. The hard limit is checked
  against the real length before charging, including for chunked responses.
  On contention, the task releases its reservation and requeues for exclusive
  admission. A later request that discovers it needs more than the full budget
  also requeues, even if earlier requests just released their permits.
  The reactor collects outstanding outcomes first so earlier retries regain
  their position before a large response can fill the live reorder buffer.
- **Oversize-at-admission requires a *known* size.** Only a `ByteRangeKey.length`
  proves a segment can never fit; a fallback estimate is a guess, so an estimate
  above capacity clamps the reservation to capacity instead of terminalizing —
  the Content-Length and chunk-granularity checks then decide from real sizes.
  Admission-time terminalizations are also capped per top-up pass (the rest of
  the ready index waits for later passes), so they cannot flood `pending` past
  its item bound in one call.
- **Processing permits follow the same reserve-then-reconcile shape.** Reserve a
  charge for the encrypted input length up to the full budget before decrypt,
  shrink it if the actual output is smaller, and release on wrap.
- `pending` bytes remain reactor-local because only the reactor owns the `pending`
  buffer.

**Bounded overshoot of `pending`.** The top-up gate checks
`pending.payload_bytes() < max_pending_payload_bytes` *before spawning*, but tasks
already in flight still push their payloads to `pending` on completion. So `pending`
can exceed its budget by at most the in-flight set's worth of payloads (≤
`max_concurrency` segments). This bounded overshoot is accepted.

Important rule:

The sequence assembler must continue draining completed payloads even when its reorder buffer is near a configured limit. Otherwise, an older segment queued behind newer segments can never arrive at the assembler, which can create a false gap or a deadlock.

**Reordering window (VOD and throttled live output).** A VOD stream waits for every segment, yet the
forced skip at the reorder buffer's limits would still skip one that is slow or
awaiting a lifecycle retry while later segments complete. The assembler
therefore publishes its emit cursor. For VOD, and while known rate-limited
media or initialization holds live output, the reactor admits media only
while what lies beyond that cursor stays inside both limits:

- by count, media below the cursor plus `buffer_limits.max_segments`;
- by bytes, media whose downloading estimate plus the completed media beyond
  the cursor stays within 80% of `buffer_limits.max_bytes`. The store keeps that
  ledger per MSN: the admission estimate while a segment downloads, its real
  size once complete, nothing once it fails or the cursor passes it. The margin
  absorbs estimates that turn out low.

The segment at the cursor is exempt from the byte bound — it is the one that
frees the buffer, so holding it back could only deadlock the stream — and so is
any segment while nothing is held, so a bound below one segment's size still
downloads. Inits are admitted
within their own lookahead (see `next_ready_jobs_within`), and the window re-opens
as the cursor advances. A straggler
therefore stalls new downloads once the window is full; that is the cost of not
giving it up. Unthrottled live streams keep their ordinary admission and gap
policies, but retain the byte ledger so a later hold accounts for media already
downloaded or in flight.

A VOD stream with `WaitIndefinitely` never takes the forced skip at all: the
assembler keeps draining its input, so waiting on the missing segment loses
nothing, and the window above only keeps memory bounded when estimates run low.
Streams with a skipping gap strategy keep the forced skip.

**Bounded rate-limit holds.** A segment refused by rate limiting, including one
held back by another request's origin cooldown, publishes a hold keyed by its
media MSN or init identity. Its deadline is the first refusal plus
`max_throttled`; further refusals do not extend it. The hold survives queued
retries, probes, completed payload backpressure and the one wait for a fresh
URL after a 401/403, and ends when the assembler consumes the payload, the
attempt has an ordinary failure, upstream explicitly skips it, or the deadline
expires. Revisions use a separate watch channel so
payload backpressure cannot hide the hold.

The assembler identifies its blocked media or required init. Fetch transitions
update a clock for that scope at the producer, retaining elapsed pause time
even if a consumer misses intermediate watch updates. Gap timers (VOD segment
timeouts included), live input
watchdogs and DASH audio waits (including queued video slices and final audio
tails) exclude only the time actually paused; they resume their remaining
ordinary budget as soon as the hold ends. The five-minute retry cap bounds an
active hold rather than granting five minutes of grace after a short refusal.
One timeout excludes at most `max_throttled` of pauses in total, across
successive holds, so a session whose origin refuses every next blocker still
times out after its ordinary budget plus one allowance.
The DASH media watchdog uses the union of both tracks' pauses, counting overlap
once, and a stopped track removes its contribution. Unrelated buffered init
holds do not suspend a known media blocker's watchdog. Buffer-pressure skips,
backlog pruning, cancellation and terminal failures still apply. These holds
protect known segment work; a manifest cooldown with no known media blocker
does not itself extend the ordinary media watchdog.

When memory is above budget:

- Stop scheduling new downloads.
- Keep receiving completed outcomes.
- Prefer resolving gaps or emitting ordered payloads.
- If policy allows skipping, mark skipped state explicitly and emit a gap event.

## Lifecycle and Shutdown

Bounded memory and production-grade behavior require a defined teardown, not just
a defined steady state. Shutdown is reached on an authoritative end
(`TerminalCause::End`), on cancellation, or on a terminal pipeline error — where
a pipeline error includes a watcher failure (`TerminalCause::Failed` or a watch
sender dropped before any terminal value was seen).

The reactor's `select!` makes this mostly fall out: each terminal cause is the
value the loop `break`s with, and the in-flight `JoinSet` is already in hand.

The three causes have **different** terminal behavior — they are not interchangeable,
and "always emit `StreamEnded`" is wrong for two of them:

| Cause | In-flight tasks | Reorder buffer | Terminal event |
| --- | --- | --- | --- |
| Authoritative end (`TerminalCause::End`) | awaited to completion; payloads still flow | drained in MSN order after `AssemblerInput::End`, then closed | `EndlistEncountered` (forwarded as an `AssemblerInput::Notice` when the ENDLIST snapshot was planned) then `StreamEnded` |
| Cancellation (caller drop / cancel token) | aborted via `JoinSet` drop/`abort_all` | dropped without emission | none — the caller initiated the stop; the stream just ends |
| Pipeline error (downstream closed, task panic, terminal-failure policy, **watcher failure**) | aborted | dropped | the error is propagated to the consumer as the stream's terminal `Err`; no `StreamEnded` |

The assembler distinguishes the authoritative end from the abnormal closes by the
explicit `AssemblerInput::End` item: it arrives only on the authoritative path, so a
channel close *without* a preceding `End` is a cancel/error and the buffer is
dropped, not drained.

Common to all three: the playlist watcher stops publishing snapshots first (it
closes the watch sender), so no new descriptors enter the store. What happens to
already-known work then **differs by cause**:

- **Authoritative end** keeps scheduling. The final ENDLIST/VOD window is already in
  the store as ready work; the reactor continues topping up and draining it (`ending`
  stops new snapshots, not the dispatch loop) until the store and in-flight set are
  empty. It then enqueues `AssemblerInput::End` as the final item, forwards it, and
  only then breaks `Terminal::AuthoritativeEnd`. In-flight tasks are awaited, not
  aborted; payloads keep flowing.
- **Cancellation and pipeline error** stop scheduling immediately and abort. Because
  in-flight work is a `JoinSet`, dropping it (or `abort_all`) aborts the tasks; this
  is why the set is a `JoinSet` and not a `FuturesUnordered` of detached
  `JoinHandle`s, which would leave the spawned tasks running.
- In all cases, `CryptoExecutor` work already dispatched cannot be cancelled:
  `spawn_blocking` tasks run to completion. `max_processing_bytes` bounds the
  decrypt backlog, so teardown cannot block behind an unbounded queue of pending
  decrypts.

So the output sink emits `StreamEnded` on the authoritative-end path **only**; on
cancellation it emits nothing, and on pipeline error it emits an `Err`. Send errors
during teardown are surfaced, not swallowed.

The ordering requirement is: stop snapshots → for an authoritative end, keep
draining known work then drain the assembler and emit `StreamEnded`; for
cancellation/error, stop scheduling, abort the in-flight set, quiesce the crypto
queue, drop the assembler, and emit nothing / the error. Reversing any step risks
either a lost tail segment or a teardown that hangs on in-flight work.

## Observability

Two channels report on a session, and they are kept separate:

- `PerformanceMetrics` (`segment_engine/metrics.rs`): lossless atomic counters —
  segment downloads, bytes and latency, download errors, decryptions (count, bytes,
  time), prefetch initiated/used. `DownloadHandle::metrics()`
  returns a `MetricsSnapshot`; `output.metrics_enabled` gates collection.
- `DownloadEvent`s: best-effort telemetry derived at the same call sites —
  resource start/progress/finish for playlists, segments and keys,
  `RetryScheduled`, `GapSkipped`, `SegmentTimeout`, `PlaylistRefreshed`, and the
  DASH `TrackStalled`/`TrackDropped`. The event channel drops under backpressure,
  so totals come from the metrics, never from summing events.

Per-segment fields (MSN, segment key, URI) belong on tracing fields and spans, not
on metric labels: a live stream produces unbounded MSNs, so promoting them to labels
would create unbounded cardinality. URLs are logged through the `redact` helpers,
never with raw keys, IVs, cookies or signed query values.

## Testing

- Store, planner, assembler, budget and crypto logic have unit tests beside each
  module (no I/O): state transitions, priority and tombstones, the prune invariant,
  planner context across snapshots, init gating and gap policy.
- `src/hls/engine/tests.rs` is the HLS harness: a scripted mock origin (axum)
  replays playlist generations and serves segment and key bodies with per-path
  fault injection (HTTP errors, timeouts, truncated bodies, rotating tokens,
  ENDLIST, window slides). It checks the invariants below end-to-end against
  the engine's `HlsStreamEvent` stream — the loop-shape properties (admission
  reservation, ENDLIST drain ordering, a 403 retried against a refreshed URL,
  coalesced window-slide skips) that unit tests cannot reach — and runs HLS and
  FLV sessions through `MesioDownloader`.
- `tests/dash_engine.rs` drives the DASH engine through `MesioDownloader` the
  same way, and `src/dash/manifest/fixture_tests.rs` parses the MPD fixtures.

## Invariants (acceptance criteria)

The engine guarantees the following; the integration harness and unit tests check them.

- A segment cannot be downloaded twice while it is queued or in flight.
- A playlist-prefetch segment that later appears as a normal media segment is downloaded at most once.
- Under a source's configured token-aware identity policy, a segment whose only change across refreshes is a rotated auth query parameter is downloaded at most once. (The default full-URL policy does not make this claim.)
- Retryable transient failures are rescheduled only after their retry deadline.
- Terminal failures are never rescheduled.
- Same-MSN init and media segments cannot collide.
- BYTERANGE segments with the same URI but different ranges cannot collide.
- Output does not stall when a later segment fills the reorder buffer before an earlier segment completes.
- A segment that terminally fails or is skipped never leaves the assembler waiting on it: the assembler is told via `AssemblerInput::TerminalFailed`/`Skipped` and advances.
- A segment that rolls out of the live window before it is planned (window-slide, including across coalesced snapshots) surfaces as an explicit `AssemblerInput::Skipped` range, never a silent stall.
- An `Http(403)` against a signed URL that has since been refreshed is retried against the fresh URL; a `403` against the freshest URL terminalizes within the lifecycle budget.
- `TerminalCause::End` drives a drain → `AssemblerInput::End` → `StreamEnded` finish, with the final window's segments downloaded first.
- `AssemblerInput::End` is not enqueued while any segment is still `Discovered`, `Queued`, `InFlight`, or `RetryAt` (including a not-yet-due retry deadline).
- A watcher failure — `TerminalCause::Failed`, or a watch sender dropped before any terminal value — terminates with an error, never a clean `StreamEnded`.
- A closed watch never hot-loops the reactor after `ending` begins.
- `pending` cannot grow unbounded under a slow downstream: it is bounded by `max_pending_payload_bytes` and `max_pending_items`, and adjacent `Skipped` ranges coalesce.
- Download bytes are reserved at admission (before spawning), so a segment above `max_inflight_download_bytes` must hold all permits for its track.
- A response body that exceeds its reservation is enforced at chunk granularity: the task acquires more capacity before each over-budget chunk and aborts the segment if the budget cannot be extended; it never overruns silently.
- Store pruning never causes a re-download: an entry whose `SegmentKey` is still inside the current playlist window is never evicted — including init records under the `max_retained_init_records` cap.
- A BYTERANGE stream whose explicit-offset anchor stays in-window while a new offset-less tail segment appears resolves the new segment's offset from its true predecessor end, not a stale anchor, on every refresh.
- An fMP4 init that terminally fails (including before any media payload) never causes a permanent gated stall: dependent media is skipped as a visible gap.
- A rotated init segment is emitted before the media that depends on it, even when that media completes before the rotated init arrives.
- A media-sequence reset (window regressing far below the planned watermark) terminates the stream with an error, never a silent download-and-discard loop and never a clean `StreamEnded`. A small backward step (stale CDN edge) plans nothing and waits, without manufacturing a `missing` range over already-decided MSNs.
- The decrypted payload of an encrypted segment stays charged to a byte budget continuously until the payload is wrapped.
- A reorder buffer at a `buffer_limits` cap forces the gap-skip decision immediately instead of waiting at the cap (except for a VOD stream that waits for every segment); a late completion for a skipped MSN is rejected as stale.
- The client event channel has a single producer: playlist-level events (`PlaylistRefreshed`, `EndlistEncountered`) reach the consumer via `AssemblerInput::Notice` through the assembler, never directly from the watcher.
- Concurrent fetch-and-process futures needing the same decryption key issue one key fetch (single-flight by `key_identity_uri`).
- No media payload copy happens on the no-op path from fetcher to output.
- The ready queue and retry heap never schedule a `SegmentKey` absent from the authoritative state map after pruning.
