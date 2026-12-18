# Handoff: 2026-12-17, re-measure and decision tickets 08, 10 and 11

## Done
- **Re-measured** on `main` with stations in. Stations changed almost nothing. Tickets 07, 09 and 10 have a "Re-measured 2026-12-17" section with the numbers.
- **Seeds without a hoarder never make claims.** Only seeds whose truth rolls a hoarder produce sightings, so seeds 1–5 make zero claims unless something is planted. This isn't a regression. Hoarder seeds in 1–30 are 6, 7, 9, 11, 12, 13, 14, 16, 17, 19, 20, 22, 24–27, plus 42. Use them to measure `earned` and `Hoarder` feedback.
- **PR #17** (merged, `b187f58`), ticket 08:
  - `CHECK_EVERY` became `CHECKS_PER_DAY = 240`, plus `Preset::check_every()`. The interval is 10, 20 and 50 ticks on Quick, Standard and Long.
  - `check_every()` asserts that `CHECKS_PER_DAY` divides the day. Without that, a bad tuning value gives an interval of 0, and `is_multiple_of(0)` silently turns off every check.
  - Quick runs are byte-identical to before.
- **PR #18** (merged, `26f1106`), ticket 10:
  - The contradict penalty is charged once per (teller, hearer, root), through `RumorEngine.contradicted: BTreeSet`.
  - It's a `BTreeSet`, not a `HashSet`, because the determinism test compares `Debug` output.
  - The effect was small. See Notes.
- **PR #19** (merged, `6637aa2`), ticket 11:
  - New `World::random_floor(door, rng)`. Eat, Sleep, Socialize and Pray go to a floor tile inside the building. Hoard still stops at the market door and CarryHome at the home door.
  - Floor share went from 0% to 78–94%. The most agents on one door dropped from 20–35 to 4–5. Hoards are unchanged.
- **Tickets:** 08, 10 and 11 are resolved. 07 is no longer blocked. The `earned` balancing moved from 10 to 09 (see "Carried from 10" there).
- **Memory:** `orchestration-roles` now records the workflow below.

## State
- Branch `main` at `6637aa2`, plus this handoff, which comes in through its own PR.
- `cargo test`: 40 passed. Clippy: the same 5 old warnings (sim.rs ×3, main.rs ×2).
- All seeded runs changed in #19, because of the extra rng draw. Standard and Long runs also changed in #17.
- Current numbers (hoarder seeds 6, 7, 9, 11, 12, 42, with doom planted):

| Preset | Days for doom to reach half the town (median, seeds 1–10) | Mean `earned` at the end | Hoards per run |
|---|---|---|---|
| Quick | 0.25 | −0.05 to −0.02 | 2–4 |
| Standard | 0.33 | −0.10 to −0.01 | 4–6 |
| Long | 0.38 | −0.17 to −0.11 | 8–13 |

- **Leftover worktrees:**
  - About 9 T3 worktrees from this session are still in `C:/Users/danie/.t3/worktrees/last-vigil/`.
  - Four scratch worktrees (`bis`, `pr`, `pr2`, `pr3`) are in the session scratchpad.
  - Git hits "Permission denied" on the `.git/worktrees/*` folders, as it did last session.
  - All of it is harmless. Clean up with `git worktree prune` once T3 lets go of them.

## Next
1. **Ticket 12 is waiting for the user's answer.** Should the accused reject every claim from a root whose original claim was `Hoarder(themselves)`?
   - Claude recommended yes: a one-line change in `apply_hop` (`rumor.rs:251`), to also reject when `self.claims[root].proposition == Hoarder(hop.hearer)`.
   - The other option is to keep the deflection as a deliberate quirk and write that down.
2. **Ticket 13:** does a broadcast count as one telling or N? Put the answer in `docs/rumor-engine.md`.
3. **Tuning pass, tickets 07 and 09.** This is now clearly a balancing problem, not a rule problem:
   - **Spread** is about 8× too fast: half the town in 0.25–0.38 days, against a target of about 2. Knobs: the `p_speak` base, `HEAR_RANGE`, `CHECKS_PER_DAY` (it must divide 2400, 4800 and 12000), the broadcast settings, and `STATION_BONUS`.
   - **Feedback:** faith moves +0.01 to +0.02 and loyalty never moves.
   - **`earned`:** balance `SIGHTING_CONTRADICT_PENALTY` against `SIGHTING_MATCH_BONUS`, `CORROBORATION_BONUS` and `EARNED_DRIFT_PER_DAY`.
4. Ticket 14 (nits) is still open.
5. Then Phase 4 (brain service and Ollama).

## Notes
- **Why 08, 10 and 11 didn't fix the tuning numbers.** Each was a correct rule fix, but:
  - Spread is fast because 50 agents gather in the same three single-room buildings every day. Leaking through doors wasn't the cause: #19 only slowed spread about 10%.
  - `earned` is pinned by *how many* different contradicting hearers a teller reaches, not by repeat tellings. Even charging once per (teller, hearer, proposition), which was tried and not committed, leaves Long at −0.16 to −0.08.
- **Measuring tools:**
  - `.scratch/phase3-audit/tools/sweep.sh` has stale hardcoded paths.
  - What worked this session:
    1. Build the release binary and run it with `--dump`.
    2. Run a small Python script that finds the first tick each hearer gets the plant's root.
    3. For belief, `earned`, occupancy and hoard stats, add a temporary `#[ignore]` test to `audit.rs`, then `git checkout` the file afterwards.
  - Ticks per day: Quick 2,400, Standard 4,800, Long 12,000.
- **Orchestration workflow** (the user's preference, also in memory):
  1. Claude orchestrates and scopes each ticket fully.
  2. Codex `gpt-6.3-astra` (provider `codex`, low effort, worktree) implements and pushes a branch. It doesn't open the PR.
  3. Claude smoke-tests it and shows what was done and the results in tables (HTML through `html_render`) before the PR.
  4. Claude opens the PR.
  5. Cursor Auto (provider `cursor`, model `default`) reviews it as a fresh agent that gets only the PR link, and posts one comment review.
  6. A fresh Opus 5.5 agent (provider `claudeAgent`) applies the findings, pushes and replies on the PR.
  7. Claude verifies the fix commit and asks before merging.

  Keep the user updated at every step.
- **Fix small things directly.** Claude fixed an overstated doc line in #18 itself before the review.
- Still apply:
  - No Claude attribution in commits or PRs, and never the word "ponytail".
  - Run cargo from Bash.
  - Never run repo-wide `cargo fmt`.
  - Never run the sim binary without a tick count.
  - Decisions are grilled one question at a time, each with a recommendation.
