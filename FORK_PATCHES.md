# Fork Patch Manifest (`blx10/LokalBot`)

Tracks fork-only features and upstream PRs layered on top of `upstream/master` (`stevyhacker/LokalBot`).
This file is **fork-only** and MUST NOT be included in pull requests sent to `stevyhacker/LokalBot`.

## Active on `master` (rebased onto `upstream/master` `1781f47a`, v0.15.1)

| Branch | Summary | Scope | Upstream PR | Status |
| --- | --- | --- | --- | --- |
| `feat/windows-outlook-lync` | Classic Outlook COM calendar provider, instant `lync.exe` + `SkypeMeetingsApp.exe` detection, PID-safe auto-stop, and on-prem ICS meeting URLs | Windows (`LinuxWindows/`) | — | `local-only` |
| `feat/speaker-voice-ux` | Speaker voice suggestion/enrollment thresholds, deleted-recording voice preservation, header speaker chip focus, voice similarity badges & quick-pick, Remembered People voice previews/merge, and native Win32 LDAP Active Directory person lookup & 300ms debounce | macOS (`LokalBot/`) + Windows/Linux (`LinuxWindows/`) | — | `local-only` |
| `feat/windows-waveform-selection` | Windows (`LinuxWindows/`) port of meeting player waveform zoom/pan, 2-click range selection, trim & extract to new meeting | Windows (`LinuxWindows/`) | — | `local-only` |
| `feat/lokalbot-config-toml` | Unlocked bidirectional `lokalbot-config.toml` profile resolution/seeding, origin auto-approval, onboarding skip, API key masking/redaction, and `Settings → Models` configuration UI | Windows/Linux (`LinuxWindows/`) | — | `local-only` |
| `feat/asymmetric-multi-stt` | Bundled 3-model asymmetric STT (`whisper-turbo`, `whisper-turbo-tr-khan`, `zipformer-oayk`), sequential `MultiSttRunner` without ROVER voting, beam size 1 + same-speaker piece coalescing, pass telemetry logging, and model license notices | Windows/Linux (`LinuxWindows/`) + `THIRD_PARTY_NOTICES.md` | — | `local-only` |
| `feat/remote-post-correction-think` | Two-stage remote LLM post-correction (`gemma-4-31B-it` critic + `Qwen3.8-27B` judge + `asr-post-correction-audit.json`), raw transcript persistence & per-batch fallback, critic reply preview & 3-failure circuit breaker, remote OpenAI-compatible Think key precedence/fallback + `disable_local_llama_server`, and cross-crate pipeline wiring | Windows/Linux (`LinuxWindows/`) | — | `local-only` |
| `feat/windows-system-ca-certs` | Opt-in `trust_system_root_certs` setting loading Windows certificate store CAs (`ROOT`, `CA`, `AuthRoot`), `Settings → Advanced` TLS certificates UI, and proxy bypass for private networks | Windows (`LinuxWindows/`) | — | `local-only` |
| `feat/windows-audio-output` | Shared `open_default_sink_simple` output helper, device-key reuse check, pause output handle release, concrete endpoint/config fallback, and full sink error source formatting in `lokalbot-audio` | Windows/Linux (`LinuxWindows/crates/lokalbot-audio`) | — | `local-only` |
| `feat/toast-copy-on-double-click` | Double-click bottom toast/error banner to copy message to clipboard with `"Copied."` feedback | Windows/Linux (`LinuxWindows/crates/lokalbot-app`) | — | `local-only` |
| `feat/live-model-metrics` | Settings-toggleable (`showModelMetrics`) live model metrics card in sidebar & Resource Monitor showing active model, start time, elapsed time, progress, `Completed/Fallback/Failed` status, and recent `tok/s` speeds | Windows/Linux (`LinuxWindows/`) | — | `local-only` |
| `feat/meeting-processing-log` | Per-meeting `processing-log.json` history, `Processing` tab in meeting details, preset-based reprocess (`Lightweight`, `Balanced`, `Asymmetric Multi-STT`), and per-step retry | Windows/Linux (`LinuxWindows/`) | — | `local-only` |
| `feat/windows-pipeline-speaker-ux` | Speaker naming UX, transcript seek/play, speaker ignore/dedup, Diagnose job titles, mic audio balance, Turkish Multi-STT default, job cancel, queued trim, and parallel pipeline hardening | Windows/Linux (`LinuxWindows/`) | — | `local-only` |
| `feat/remote-llm-context-thinking` | Disable Qwen3/QwQ thinking on generic OpenAI-compatible APIs via `chat_template_kwargs` + `extra_body`, scope notes `Speaker roster` per chunk, soften remote `prompt_size` byte bound, and add optional `think.context_tokens` / `openAIContextTokens` fallback in `lokalbot-config.toml`, `Settings`, and Settings UI | Windows/Linux (`LinuxWindows/`) | — | `local-only` |
| `feat/ui-polish-settings-playback` | Format model context limit (`128k` / `16.4k`), dedupe Think settings UI & add config `Open` button, report capabilities in check connection, and refine transcript/playback speaker UX | Windows/Linux (`LinuxWindows/`) | — | `local-only` |
| `feat/atomic-online-service-post-correction` | Unify `[online_service]` in `lokalbot-config.toml` with legacy migration, route post-correction to local models or Online Services, and simplify the Post-correction Settings UI to enable + active model picker | Windows/Linux (`LinuxWindows/`) | — | `local-only` |
| `feat/ui-accordions-speaker-bar` | Single-line accordion-expandable speaker bar in Meetings header and app-wide collapsible accordions across `SectionPanel` (Meetings, Today, Timeline), Settings (with search auto-expand), and People/Projects | Windows/Linux (`LinuxWindows/crates/lokalbot-app`) | — | `local-only` |
| `feat/meeting-rename-calendar` | Meeting `More (…)` menu actions to rename a meeting or pull title/metadata from overlapping calendar events, with a multi-event picker dialog when more than one event matches | Windows/Linux (`LinuxWindows/crates/lokalbot-{engine,app}`) | — | `local-only` |
| `fork-meta` (`disable-auto-update`, `origin-badge`) | Fork policy, patch manifest, sync skill/script, opt-in `disable-auto-update` Cargo feature in `lokalbot-update` / `lokalbot-app`, and fork-only `origin` build badge in `lokalbot-app` (`build.rs`, `shell.rs`, `main.rs`) | Fork-only (`AGENTS.md`, `FORK_PATCHES.md`, `Scripts/fork/sync-upstream.sh`, `.agents/skills/fork-sync/SKILL.md`, `LinuxWindows/crates/lokalbot-{update,app}`) | — | `fork-only` |

## Open Upstream PRs (kept on separate branches, not yet stacked on `master`)

_None — all open upstream PRs are currently stacked on `master`._

## Dropped (merged or superseded in `upstream/master`)

| Branch | Summary | Upstream PR | Merged / Dropped Date | Notes |
| --- | --- | --- | --- | --- |
| `feat/apple-speech` | Built-in macOS `AppleSpeechEngine` (`SpeechAnalyzer`) transcription engine | `stevyhacker/LokalBot#529` | 2026-11-19 | Merged into `upstream/master`; dropped from fork stack. Local worktree `Local/worktrees/apple-speech` and local branch `feat/apple-speech` removed. |
| `feat/meeting-waveform-selection` | Meeting player waveform zoom/pan, 2-click range selection, trim & extract to new meeting | `stevyhacker/LokalBot#574` | 2026-11-22 | Merged into `upstream/master` at `e8cce541` (all 5 commits including `352707c3`/`12d19383` LinuxWindows i18n catalog sync); dropped from fork stack. Windows port tracked separately on `feat/windows-waveform-selection`. |
