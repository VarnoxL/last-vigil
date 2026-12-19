# Handoff: 2026-12-19, tickets 12, 13, 07 and 09 (decisions and the tuning pass)

## Done
- **PR #21** (merged, `05f25ea`), ticket 12:
  - The accused now rejects every hop whose *root* claim is `Hoarder(themselves)`, so they no longer pass the blame on through a mutated version.
  - In `hoarder:7` runs, agent 7 now holds 0 claims from the planted root, down from 1. Mutations drop by about one per seed.
  - The ancestry test now uses 4 agents and plants a fresh root on every check.
- **PR #22** (merged, `c01f9b7`), ticket 13:
  - A broadcast counts as one telling. `times_told` is bumped once in `collect_hops`, right after `pick_claim`, and `apply_hop` no longer touches it.
  - 1-day runs are unchanged. 10-day runs average 0.8% fewer claims.
- **PR #23** (merged, `2051046`), ticket 07:
  - `CHECKS_PER_DAY` went from 240 to 24, so the interval is 100, 200 and 500 ticks on Quick, Standard and Long.
  - The audit test samples the full checker every 10 ticks again.
- **PR #24** (merged, `2654103`), ticket 09:
  - The `DoomIsReal`, `ProphetIsFraud` and `DateMiscalculated` feedback rates are ×5. `Hoarder` → fear is unchanged.
  - New `REPEAT_FEEDBACK = 0.25`. A non-Hoarder same-root hop that is rejected only because the hearer already holds it queues reduced feedback in `RumorEngine.repeats`. `Sim::feed_back` drains the queue every tick.
- **Tickets:** 07, 09, 12 and 13 are resolved, and the sweep tables are in their files. Ticket 14 gained a nit: the `--plant` usage text.

## State
- Branch `main` at `2654103`, plus this handoff, which comes in through its own PR.
- `cargo test`: 42 passed. Clippy: 4 old warnings (one fewer than last session).
- Every seeded run changed in #21–#24.
- Current numbers (3-day runs):

| Metric | Quick | Standard | Long | Target |
|---|---|---|---|---|
| Days for a planted rumor to reach half the town (median, `doom:true`, seeds 1–10) | 1.56 | 1.75 | 1.83 | about 2 |
| Δ mean faith from one planted `doom:true` (hoarder seeds) | +0.094 | +0.104 | +0.087 | about +0.10 |
| Δ mean loyalty from one planted `fraud:true` | −0.043 | −0.047 | −0.037 | — |
| Mean `earned` at the end | 0 to +0.07 | about 0 | 0 | not negative |

- **Leftover worktrees:**
  - The same `.git/worktrees/*` "Permission denied" as before, from T3 and scratch worktrees.
  - It's harmless. Run `git worktree prune` when it lets go.

## Next
1. **Ticket 14 (nits):**
   - Wander is almost never chosen.
   - The chapel covers the north road.
   - The `--plant` usage text in `main.rs:19` says `doom|fraud`, but the parser needs `doom:true`.
2. **Possible new ticket:** fear at the end of a game depends only on the preset: about 0.55 on Quick, 0.35 on Standard and 0.17 on Long, with or without rumors. The countdown drift sets it. Decide whether that's intended before Phase 4.
3. **Phase 4:** the brain service and Ollama.

## Notes
- **Why 24 checks:** below 24, some seeds stall and the rumor reaches only 9 or 10 agents in 3 days. At 24, every run reaches at least 38. The ticket 07 file has the full sweep.
- **Why ×5 and 0.25:** the user chose "both" (scale the rates and let repeats reinforce). ×5 with 0.25 hit the +0.10 target on Quick and Long, while 0.5 overshot on Quick. Fraud moves loyalty about half as much as doom moves faith, because the loyalty term is multiplied by loyalty itself.
- **`earned` was fixed as a side effect of 07.** Fewer checks mean fewer contradicting hearers, so its separate tuning isn't needed.
- **Measuring tips:**
  - The binary is `sim/target/release/last-vigil-sim.exe`.
  - `--plant` needs `doom:true`, not `doom`.
  - Sightings only appear after day 1, so `pick_claim` changes only show up in multi-day runs.
  - For sweeps, build one binary per constant value into the scratchpad.
  - For belief stats, add a temporary `#[ignore]` `measure_feedback` test to `audit.rs`, then `git checkout` the file afterwards.
  - The `.rs`, `.md` and README files use CRLF line endings, so scripted edits must match them.
- **Workflow:**
  - It went as described in the last handoff: Codex implements, Claude smoke-tests and shows tables, Claude opens the PR, Cursor reviews, then the fix round.
  - This session every review finding was small or doc-only, so Claude fixed them directly instead of starting a fix agent. The user was fine with that.
  - The user approves each merge.
- Still apply: no Claude attribution in commits or PRs, run cargo from Bash, never run repo-wide `cargo fmt`, never run the sim without a tick count, and grill decisions one question at a time, each with a recommendation.
