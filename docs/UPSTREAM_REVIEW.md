# Upstream Fix Review

## Course Features Follow-up (2026-10-16)

Integration branch: `feature/windows-desktop-setup`, based on fork main `93d1782`.
Adapted `1c56b0f`, `2961d91`, `46fa89a` and the metadata concurrency part of
`b7ddbe9`: online collection multiselect, exact part identities, part titles,
duration and cached previews. Auxiliary metadata requests are bounded and
cancellable between batches; failure preserves the original candidates.
Batch submission reuses fork plan validation, frozen configuration, transaction
rollback and task deduplication. Existing notes are excluded from select-all;
manual selection visibly warns that processing creates another version.
Local folder import, translation and credential references retain their paths.
The upstream redesign, AI token counters and Ollama configuration are excluded.

Root tests passed. Desktop tests: 245 passed, 4 ignored, using an isolated
`XDG_CACHE_HOME` inside the workspace (the sandbox denies the normal user cache).
New regressions cover title fallbacks, distinct part identities, same-part
deduplication and frozen plans after restart. Native verification is recorded in
the Windows usability follow-up below when completed.

Reviewed on 2026-10-16. Integration branch: `feature/upstream-fixes`.

## Sources and Scope

- Fork baseline `main`: `8c958af14d3730983f85b830955f1baf20039e9f`.
- Upstream snapshot `sync/upstream-main`: `dcaa270cf3f7d6693e6bf9de5fb884f2a756f177` (rc.9).
- Upstream follow-up `upstream/refactor/review-fixes`: `a8b744d951aeba895eda8997e41aaa95e23ad290` (64 commits after the snapshot).
- Common ancestor: `edad2ee0f9008cd82110c450e6ed6eb942da62a6`.

The upstream follow-up is the review source; there is no literal `copy` branch.
Changes below adapt individual issues to this fork, rather than merging the
upstream UI or replacing fork modules. Translation, FunASR Flash, folder batch
processing, exports, durable request receipts, recovery, the reader and Windows
window closing remain supported. No push, main merge, release tag or published
asset replacement was performed.

## Absorbed Changes

| Issue in this fork | Upstream reference | Fork commit | Adaptation |
| --- | --- | --- | --- |
| Qwen prefix could split a UTF-8 character; unknown duration could drop speech; control errors became generic failures | `2359826`, `55e1e65`, `6861cd5`, `ff2d664`, `38ea131` | `ec5c028` | Validate duration, retain typed pause/cancel, defer energy analysis until needed. |
| Repeated empty endpoint results could poison checkpoints and transcript caches | `367fb64`, `9a773ea`, `db96e35` | `b691109` | Bound empty results, archive invalid completed caches, retain per-segment progress. |
| Unbounded probes, corrupt cached audio, incomplete sidecar subtitle discovery | `ed26a0e` | `23d61f9` | Bound ffprobe, rebuild unverified audio, include language-qualified SRT/VTT sidecars. |
| Model commands ignored the configured directory; displayed defaults diverged from runtime | `f9ecf9a` | `49864f8` | Share defaults and honor explicit model-directory overrides. |
| Metadata replacement and download verification could leave unsafe recovery inputs | `b7ddbe9` | `c39c824` | Atomic metadata saves, reject unverified existing downloads, cancellable bounded Bilibili backoff. Metadata enrichment concurrency is not imported. |
| Large media hashes and file verification blocked async workers | `8e9ec73` | `2973a98` | Move expensive work to blocking workers without changing fork task identity. |
| Summary-only output was missing from exports or required another request | `92692a9` | `a51d603` | Export saved summaries repeatedly; preserve legacy summary recovery and atomic legacy writes. |
| Windows default encoding and CRLF broke packaging inputs and fixtures | `0b3425e` | `2a1a2f2` | Explicit UTF-8 manifest reads and CRLF-safe fixture expectations. |
| Model aliases, cache checks and preparation could disagree | `c763561` | `e3bee4f` | Match canonical loader identity, reject non-GGUF cache files, check task control before preparation. |
| Text proofreading created one request per small screenshot section | `7459e22`, `ed4a437` | `cc4a4cb` | Batch up to 20 text items across sections; persist batch strategy so legacy request receipts remain reusable. Preserve image-aware and translation behavior. |
| Temporary desktop Bearer header retained secret bytes after use | `e840eba` | `93f2bf6` | Zeroize the temporary header; preserve existing bounded, redacted diagnostic errors. HTTP-library internal copies are outside this change. |
| Windows PATH lookup missed `.cmd`, `.bat` and custom launcher extensions | `d118e62` | `f2b6d34` | Honor PATHEXT in the existing helper without adding the upstream `which` dependency. |
| ASR and model-download retry waits delayed pause/cancel | `bb8aa54` | `86ba5e8` | Shared interruptible backoff; retain fork protocols and retry classification. |
| Online tasks without selected text skipped subtitle discovery | `2961d91` | `b924be6` | Discover subtitles at execution, retain user title, fill missing author/duration. Published results resume without network discovery. Online collection multi-selection and candidate identity changes are deferred. |
| NPU session token was derived from predictable process/time values | `c763561` | `36d0931` | Use 32 bytes from OS randomness. Add direct `getrandom` declaration using the already locked version. Existing token authorization remains. |
| Rewriting timeline JSONL could truncate the old file or hide flush failures | `ac8426e` | `ccf4aa2` | Serialize first, then reuse the existing atomic-write helper. |
| HTML export rescanned and copied the growing document for each image | `ac8426e` | `6cd5530` | Set image data URLs before rendering; retain portable output and no-overwrite guarantees. |

## Existing Protections Retained

The fork already has equivalents of the following fixes, so they were not copied
again: Windows close/quit (`7e100db`), per-session NPU authorization (`4bfe373`),
bounded ASR subprocesses (`00452d8`), sibling cancellation (`44ac0ac`), blocking
publication outside async workers (`f579c92`), screenshot cache verification
(`9947969`), and the applicable small engine fixes in `feb89cc` and `04a8e5b`.
The energy-analysis fallback warning from `85e2e80` is included in the ASR work;
the fork already supports USERPROFILE tilde expansion and shared filename safety.

## Deferred or Excluded

| Group | References | Reason |
| --- | --- | --- |
| Desktop redesign and related shared UI cleanup | rc.9 UI; `01eb02d`, `37c0d3c`, `cdc3195`, `8f7f553`, `93d4310`, `b777a3c`, `bb9c194`, `859813d`, `fc3de7f`, `f943806`, `1b57020`, `9042ea3`, `6efdcad`, `739cfde`, `5170cbc`, `7c7c32e`, `6ca463f`, `8cfb492`, `f38dd80`, `6a7077e`, `a8b744d` | User explicitly excluded upstream UI. No layout, colors, motion, scrollbar or desktop navigation changes imported. |
| Codex/Ollama authentication | `b489689`, `01439cc`, `86bf39b`, `8be1165`, `b842031` | New authentication, credential and service-editor workflows require a separate feature review. |
| Bundled yt-dlp and platform packaging policy | `e62d833`, `50b1e08`, `4b3dccf`, `d2382e3`, `27164bc`, `ef9721c`, `39add82`, `65c1733` | Installation, dependency provenance, CI or benchmark policy; not required for these runtime fixes. |
| Live usage/progress and collection previews | `fbb9bc8`, `1c56b0f`, remaining `2961d91` | Requires desktop/event-contract changes and collection batch workflow absent from this fork. |
| In-memory unresolved receipt cache | `a9a8170` | Keep disk receipts authoritative. Current recovery behavior observes durable receipt updates; changing consistency needs its own validation. |
| Unix publication permissions | `15ea5d0` | Explicit 0644 changes privacy and umask behavior; not validated in this Windows session. |
| Structural refactors | `4a2946e`, `acb12f7`, `756be14`, `37f2283`, `b443632`, `17a9178`, `5e9c623` | Existing fork interfaces already provide the required behavior. Avoid unrelated module churn. |
| Removal of legacy compatibility | `959681f`, `34a9703` | Would remove recovery paths retained by this fork. |
| Documentation, wording, assets and development rules | `7b90bda`, `d57a254`, `9597829`, `4ed48b0`, `b36e4db`, `b9afd37`, `d618d47`, `8624df1`, `323c11e`, `0feb89c` | No required runtime fix; preserve fork documentation and release identity. |

## Verification

- Final root `cargo test`: 196 passed, 0 failed, 2 ignored (166 library,
  13 CLI, 3 login CLI, 1 model preparation, 13 task execution).
- Final desktop build and `model_discovery::tests`: 8 passed.
- Earlier desktop `service_test::tests`: 9 passed.
- Python packaging/source tests: 9 passed.
- Root `cargo fmt --check` and `git diff --check main` passed. The modified
  desktop HTTP helper passes standalone rustfmt checking. Whole-desktop formatting
  check reports existing differences in unchanged files (including course library,
  import, reader, settings, tasks and workspace); those files were not reformatted.
- Regression cases include cross-section batching (24 items become 2 requests),
  legacy receipt reuse, typed cancellation during retry, repeat summary export
  without network requests, model cache identity, multi-image portable HTML,
  timeline replacement, and existing translation/recovery workflows.

The two ignored tests require live Bilibili access. No live paid ASR/LLM calls,
macOS/Linux validation, Apple native inference, Intel NPU inference, or fresh
native GUI walkthrough was performed for this backend-only integration. Existing
desktop compiler warnings remain. Timeline atomic writes inherit the helper's
documented lack of parent-directory fsync on sudden power loss; NPU tokens are
still passed to the local worker through process arguments.

## Upstream Progress Survey (2026-11-11)

Read-only survey. Nothing in this section has been integrated, built or tested;
no commit was made for it. It records what upstream (`mizorewww/course2md`) has
done since the previous review and which of it still matches a real gap in this
fork.

### Snapshots and distance

- Previous review source: `a8b744d9` (2026-10-16), already contained in
  `upstream/main`. That review covered upstream through rc.9 (`dcaa270`).
- Upstream now: `486a5a83` (2026-11-11), `v3.0.0-alpha.6`.
- This fork's merge base with upstream: `edad2ee` (2026-09-10). From that base
  the fork has 181 commits of its own and upstream has 1836; the histories
  diverge rather than one containing the other.
- Between `dcaa270` and `upstream/main`: 1546 commits, of which 298 touch the
  engine sources and span 2026-10-17 onward — i.e. new material since the last
  review, not re-treads of already-absorbed fixes.

### Structural change: upstream is no longer copyable wholesale

Upstream split one crate into a workspace on 2026-10-31 (`757c2a3a`):
`crates/c2m-{core,config,process,protocol,i18n,artifact,ai,asr,source,dispatch,engine,test-http}`,
the CLI as `crates/course2md`, and the desktop as `desktop/{ui,tasks,store,prefs,reader-core,accounts}`.
This fork keeps `src/` as one library plus a single `desktop` crate, and its
desktop is a different UI (fork-specific reader, library, settings) rather than
the upstream Material 3 rebuild. Consequences:

- Engine fixes committed before the split (through 2026-10-30) still apply to
  `src/*.rs` and can be adapted file by file.
- Engine fixes after the split live in `crates/*` and need porting by hand; the
  file paths no longer line up.
- Desktop changes land in the upstream desktop, which the standing decision
  excludes. Only desktop *behaviour* is listed below; layout, motion, colour and
  navigation changes are not candidates.
- Upstream also depends on three crates it published from this codebase
  (`subtitle-parse 0.1`, `slide-detect 0.1`, `mirror-fetch 0.1`). Adopting them
  would replace fork modules; treat as a separate architectural decision.

### Still a real gap in this fork (candidates to absorb)

Ordered by risk to this fork. Each was confirmed against current fork code, not
inferred from the upstream commit message.

| # | Gap in this fork | Upstream reference | Notes for adaptation |
| --- | --- | --- | --- |
| 1 | `src/checkpoint.rs:235` reads the JSONL with `read_to_string`; a crash that tears the last line inside a multi-byte character makes the **whole** checkpoint unreadable, losing every earlier segment and failing every resume. `valid_len` repair is only reachable after a successful read. | `84c0e0c4` | ~60 lines, self-contained (`complete_text` + test). Highest value per line changed. |
| 2 | `src/runtime.rs:131` `drain_stderr` uses `lines().map_while(Result::ok)`; one non-UTF-8 line (a Windows tool writing GBK) ends the drain thread, freezing `StderrTail` and eventually blocking the child on a full pipe. `src/fetch.rs` already does this correctly with `read_until` + `from_utf8_lossy`. | `440144a4` (lossy half) | Also adds `\r` handling for progress redraws. |
| 3 | `src/scene.rs:191` requires `stable_for >= 0.8s` in the default `stable` mode and the EOF flush also requires stability, so continuously moving footage (no stable frame) yields **zero** screenshots. The fork has a text-only fallback (`acba5456`), so the run does not fail, but it silently loses all imagery. | `d8e042e2` | Behaviour fix: after finding no stable picture, rescan with `stable_secs = 0` (one picture per cooldown). A small local change; `slide-detect` is not required. |
| 4 | `src/subtitle.rs:440` dedups only byte-identical adjacent cues; real YouTube rolling captions (`hello` → `hello world` → `hello world again`) keep duplicating words. The existing test only covers the identical-cue shape. | `62c7546d` | Larger (228 lines) but self-contained in `src/subtitle.rs`; also fixes `<`/`>` in authored text (see #5). |
| 5 | `src/subtitle.rs:470` `clean_cue_text` strips everything between `<` and `>`, so literal `a < b` in captions is destroyed, and a stray `<` drops the rest of the line. | `62c7546d` (`is_cue_tag`) | Same commit as #4; take together. |
| 6 | Subtitle track ranking (`src/subtitle.rs:190`) is preferences → interface language → original language, so a Chinese interface outranks the video's own language; and no track can be identified as a machine **translation** (`tlang=`), so an auto-translated `zh` track can beat `en` original. | `56b1f880` (mark `translated`), `cd6e1d0a`, `29a53c74` | Needs a `translated` field on `SubtitleTrack` (serde-default, so saved evidence stays readable) and the ordering rule; medium size. |
| 7 | `src/fetch.rs:718` fetches only `tracks.first()`; if that track fails to download (429 etc.) the run fails instead of trying the next candidate. | `640cfb2e` | Needs a bounded fallback loop; touches CLI and desktop selection. |
| 8 | yt-dlp probe/subtitle calls (`src/fetch.rs:975` `run_output`) have no overall timeout and no `tokio::select!` against `watch_control`, so a hung yt-dlp ignores pause/cancel until it returns; stdin is also inherited (no `--no-input`), so an interactive prompt can block. Downloads are already cancellable. | `138ef2bf` | The fork already has `runtime::run_bounded`; adaptation is narrower than upstream's. |
| 9 | `src/models.rs:314` downloads never resume (`fs::File::create` per attempt, no `Range`), and verification is `Content-Length` + GGUF magic only — no content hash. `src/models.rs` even states "retrying starts a fresh download". Mirror choice is `HF_ENDPOINT` only. | `acea4195` (620-line `download.rs` + `hub.rs`), `mirror-fetch` | Largest item. Upstream's host list/mirror probing is a project decision (domestic mirrors by IP), not a mechanical port. Recommend adopting resume + verification first, mirror policy later. |
| 10 | `src/llm.rs:195` sets only a 300 s total deadline; there is no "no bytes for N seconds" stall test, so a slow-but-alive stream holds a worker for the full 300 s (× up to 10 retries). `test_connection` (`src/llm.rs:1162`) uses `into_json` with no size cap. | `b1c65dee` (ureq 3, needs dependency upgrade), `f4b56372` (size cap, portable) | `f4b56372` alone can be adapted; the stall fix would need `timeout_read` (present in ureq 2) and does not require ureq 3. |
| 11 | `src/runtime.rs` `ManagedChild` kills only the direct child; `src/fetch.rs` never sets `process_group`, so yt-dlp's own ffmpeg merge child is orphaned when a download is cancelled. On Windows the NPU worker's Python grandchild survives because only `uv` is killed. | `440144a4` (`terminate_tree`), `e22569ae` (Windows NPU) | Behaviour, applies to `src/`, not just desktop. |
| 12 | NPU is bound to the Linux device node (`src/npu.rs:15` `/dev/accel/accel0`) and the default alias maps `""` to `Qwen3-ASR-1.7B`, which upstream found cannot load. NPU therefore cannot be selected or work on Windows. | `e22569ae`, `c67446eb`, `3959a49a` | Relevant to this fork's Windows branch specifically; large (PowerShell device query, launcher, default migration). |
| 13 | `src/llm.rs:60/111` and `src/settings.rs` derive `Debug` on structs holding `api_key`; nothing prints them today, and CLI output already masks keys, so this is latent rather than active. Desktop redaction (`desktop/src/backend.rs:84`) also omits `translation.api_key`. | `381680fa` | Cheap hardening; `Redacted` wrapper + one test. |
| 14 | `src/render.rs:37` parses any string with `url::Url::parse`; a Windows path rendered on another platform becomes a bogus `c:/…?t=30` link. On Windows itself `from_file_path` handles it, so this only affects cross-platform notes. | `83af80b9` | ~15 lines; also needs `md_link_target`-style escaping that the fork lacks. |
| 15 | No parent-process watchdog: if the desktop is killed (not quit), the engine keeps running invisibly — its output goes to a dead pipe and it keeps writing the task. Shutdown is cooperative via `control.json` only. | `1678b878`, `f29950d6` | 30 lines, unix-only as upstream ships it; on Windows it would need its own mechanism. |
| 16 | `src/doctor.rs:13` runs tool version checks with no timeout; a hung `yt-dlp --version` hangs `doctor`. | `c86e1a15`/`fd317a44` context | Trivial with `run_bounded`. |

### Present upstream, but already equivalent or not needed here

- Free-service 5xx classification: this fork already returns `retryable: true,
  uncertain: false` (`src/dispatch.rs:747`), so `f5eb0fca` changes nothing.
- API keys in CLI output: `config show`, `llm status` and `doctor` already mask
  them (`src/settings.rs:376`, `src/llm.rs:1287`, `src/doctor.rs:161`).
- Windows process-tree kill on cancel: the desktop already uses
  `killpg`/`taskkill /T` (`desktop/src/backend.rs:306`); the gaps are the core
  `src/` spawns (#11), not the desktop path.
- Large-file hashing and publishing off async workers, sidecar `.srt`/`.vtt`
  discovery at absolute paths, atomic timeline rewrite, HTML image inlining,
  UTF-8 manifests, bearer-header zeroization, PATHEXT launchers, cancellable
  retry waits, NPU session tokens: absorbed in the previous review and still
  present.
- i18n, four-language catalog, Codex/Ollama login, Qwen ASR chat mode, one-note-
  per-video rewrite, library sorting, Windows installer: out of scope (UI,
  authentication, artifact model or packaging policy), as recorded above.
- Large upstream refactors that only reshuffle modules (`757c2a3a` and the
  `engine:`/`crates:` series): behaviour-preserving, no value to port.

### Recommended order if this is taken up

1. #1 checkpoint torn tail, #2 stderr decoding, #16 doctor timeout — small,
   self-contained, testable, no API change.
2. #5 + #4 subtitle text handling, then #6 `translated` ranking and #7 track
   fallback — the two are adjacent in the same file but should stay separate
   commits.
3. #3 zero-screenshot fallback, #11 process-tree termination, #15 parent
   watchdog — behaviour, needs a real run to verify, not just tests.
4. #10 stall timeout + size cap, #8 yt-dlp bound/cancel, #14 link parsing.
5. #9 download resume + verification; #12 Windows NPU — largest, and #13 is
   folded in whenever those files are touched.

None of these were applied. The fork's `main` is 2 commits ahead of
`origin/main` and `feature/windows-desktop-setup` is 3 commits behind `main`
with no commits of its own, as it stood before this survey.
