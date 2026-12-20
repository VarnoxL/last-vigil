# Handoff: 2026-12-19, ticket 14 and the first Phase 4 slice (brain + deferred hearing)

## Done
- **PR #26** (merged, `b5ebd66`), ticket 14 (mechanical nits):
  - The `--plant` usage text now reads `<doom|fraud|date>:<true|false>|hoarder:<id>`. The parser is unchanged.
  - The countdown shows `h:mm:ss` once an hour or more is left, so Long no longer shows `200:00`.
  - The 4 old clippy warnings are fixed.
- **Ticket 14 triage:**
  - Wander and the hoard gate moved to the new ticket 16 (`.scratch/phase3-audit/issues/16-tune-wander-and-hoard.md`), for after Phase 4, because they'd shift the tuned spread and feedback numbers.
  - The chapel item is wontfix.
- **The "fear depends on the preset" question is closed, no ticket.** The handoff's numbers came from 3-day runs, which cover 100%, 60% and 30% of the countdown. Over full-length games, every preset ends at about 0.53.
- **Phase 4 grilled and specced:** `.scratch/phase4-brain/spec.md`, tickets 01–03.
- **PR #27** (merged, `239b59b`), ticket 01:
  - The brain (`python -m brain`) gained `POST /hear`, which calls `qwen3:8b` through Ollama with a JSON schema.
  - It preloads the model with `keep_alive -1` before binding its port.
  - A bad request gets a 400 and an Ollama failure gets a 502.
  - `--stub` sends fixed replies for testing.
  - `rewritten` is trimmed to the first line and capped at 240 characters.
- **PR #28** (merged, `96d4fb1`), ticket 02:
  - With `rumors.brain_enabled`, hops to T1 hearers (the tavern keeper and the elders) are parked, and a `HearRequest` goes to `rumors.outbox`.
  - `ingest_reply` stores replies. At tick start, replies are applied in strict request order: `believes`, `will_repeat` (now `Known.will_repeat`) and `rewritten` (now `Claim.text`).
  - A hop with no reply after 100 ticks falls back to plain `apply_hop`.
  - Hops the rules would drop anyway skip the brain.

## State
- Branch `main` at `96d4fb1`, plus this handoff, which comes in through its own PR.
- `cargo test`: 50 passed. Clippy: 0 warnings. `python -m unittest` (brain): 4 passed.
- **Brain off,** sim output is byte-identical to before Phase 4, apart from the new `text: null` in `--dump`. Tuning numbers from the last handoff still hold.
- **Nothing calls the brain from the sim yet.** That is ticket 03.
- **Live `qwen3:8b`** with the model already loaded takes about 1.1–1.4 s per `/hear`, about 11–14 ticks, well inside the 100-tick timeout.

## Next
1. **Ticket 03** (`.scratch/phase4-brain/issues/03-brain-wiring.md`, `ready-for-agent`), connecting the sim to the brain:
   - a `ureq` worker thread with mpsc channels,
   - a `--brain` flag, live mode only,
   - printing the latest rewritten line.
   The API notes are in its comment.
2. **Then the rest of Phase 4,** as their own tickets: the replay log (ADR 0003), T2 memory and reflection, the eval harness, and re-checking the model rule under load.
3. **Prompt quality ticket.**
   - **Example:** in a live test, a tavern keeper with low faith "disbelieved" `ProphetIsFraud(true)` and then said "I don't trust the prophet, but I won't spread lies either." The model confuses believing the *claim* with believing *in the prophet*.
   - **Fix:** the prompt should spell the proposition out in plain words instead of `ProphetIsFraud(true)`.

## Notes
- **Phase 4 decisions** (all in the spec):
  - End-to-end slice first.
  - Deferred hearing with a rule fallback.
  - T1 is the tavern keeper and the 2 elders; the prophet and priest are kept for T2.
  - The brain is on only in live mode with `--brain`. Headless runs never call it.
  - One `ureq` worker thread with mpsc channels.
  - Wire format `{id, believes, will_repeat, rewritten}`. Confidence stays rule-computed.
- **Accepted consequence of parking:** while a hop waits, the hearer doesn't hold it. A sighting in that window earns no corroboration bonus, and a contradicting one charges the teller when the hop lands. This is in the spec.
- **Strict request order:** a fast reply waits behind an earlier slow one, for at most one timeout. A Cursor review found that per-tick ordering let a later same-root telling land first.
- **Workflow change:**
  - Every PR now gets a **blind Claude reviewer** (Opus, medium effort) alongside Cursor. Its brief is only the PR link: no spec and no hints.
  - In this session it found the mutated-wording bug, which Cursor missed. Cursor found the ordering bug, which the blind reviewer missed.
  - Small findings were fixed directly. The user approves each merge.
- **Gotchas:**
  - `.scratch/` is untracked, so it isn't in agent worktrees. Give delegated agents absolute paths to tickets.
  - `cargo clippy ... | grep -c` exits 1 when the count is 0, which breaks `&&` chains.
- Still apply:
  - No Claude attribution in commits or PRs.
  - Run cargo from Bash.
  - Never run repo-wide `cargo fmt`.
  - Never run the sim without a tick count. Live mode loops forever.
  - CRLF line endings.
  - Grill decisions one question at a time, each with a recommendation.
