# Handoff: 2026-12-16, cleanup merged and station behavior (ticket 06)

## Done
- **PR #13** (merged, `280a6de`): audit baseline docs and the previous handoff.
- **PR #14** (merged, `a85e2a6`): the cleanup PR, with one commit per ticket for 01–05 and 15. It covers CLI validation, plant guards, the `rumor.rs` allow and header, `drift_earned` as a once-a-day multiply instead of `powf`, door line-of-sight, and the invariant checker as a test. No handoff was written for that session.
- **PR #15** (merged, `6ddf40d`): ticket 06, station behavior and the clergy floor.
  - `STATION_BONUS = 0.3` (`agent.rs`) is added inside the existing scoring in `choose()`. The tavern keeper gets it on Socialize, and the prophet and priest get it on Pray. The rng draw count is unchanged.
  - `CLERGY_BELIEF_FLOOR = 0.7` (`sim.rs`): in `assign_stations`, after beliefs are rolled, the prophet and priest get `faith` and `loyalty` raised to `max(rolled, 0.7)`. No extra rng draw. The stale TODO is now a pointer to `docs/rumor-engine.md` § Stations and influence.
  - Tests: `station_bonus_changes_action_choice` and `only_clergy_get_a_starting_belief_floor`. The second one copies the setup order inside `Sim::new`, so it breaks if that order changes.
- **Tickets:** 01–06 and 15 in `.scratch/phase3-audit/issues/` are `Status: resolved`, each with a comment naming its PR.
- **Orchestrated workflow, first run.** Claude orchestrated through T3 `delegate_task`:
  - Codex `gpt-6.3-astra` (low effort, worktree) implemented the change and opened the PR.
  - Grok 4.7 (a Cursor-provider model, shown as "Grok Build" in T3) reviewed it and posted a comment review. It found 0 problems, so no fix agent ran.
  - Claude read the diff and merged.

## State
- Branch `main` at `6ddf40d`, plus this handoff, which comes in through its own PR.
- `cargo test`: 35 passed. Clippy: the same 5 old warnings (sim.rs ×3, main.rs ×2).
- Seeded runs changed again, because stations now affect behavior. The numbers in the Baseline in `docs/rumor-engine.md` § Tuning are from before stations.
- No open PRs and no extra worktrees. Git couldn't delete three folders in `.git/worktrees/` (`t3-05e883b5…`, `t3-15a094c7…`, `t3-b661f84b…`): "Permission denied", probably because T3 held them. They're harmless; delete them when you can.

## Next
1. **Measure again** with stations in. Run `.scratch/phase3-audit/tools/sweep.sh` and `audit.rs`, and compare against the Baseline. Then update tickets 07, 09 and 10 with the new numbers.
2. **Decisions before tuning.** These are user decisions; grill them one at a time:
   - 08: should hearing checks be per in-game day rather than per tick?
   - 10: earned floor; should the contradict penalty be charged once per (teller, hearer, root)?
   - 11: should agents go inside buildings?
   - 12: should the accused reject the whole root?
   - 13: does a broadcast count as one telling or N?
3. **Tuning pass** (07 and 09): spread is 5–10× too fast, and feedback is too weak. Tune `STATION_BONUS` too.
4. Ticket 14 (nits): still open.
5. Then Phase 4 (brain service and Ollama).

## Notes
- **Orchestration format** (when the user asks Claude to orchestrate):
  - Codex writes the code: the implementation, and fix rounds if the review finds problems.
  - A Cursor-provider model reviews the PR and posts a comment review only.
  - A fresh Codex agent applies the review findings.
  - Claude reports back to the user and asks before merging.
- **Codex effort:** low when the brief is well scoped (files, lines and tests named), otherwise medium. Never high.
- **Before settling a thread:** write a handoff and update the ticket statuses.
- The other workflow rules from the 2026-12-05 handoff still apply:
  - No Claude attribution in commits or PRs, and never the word "ponytail".
  - Run `cargo` from Bash, not PowerShell.
  - Never run repo-wide `cargo fmt`.
  - Never run the sim binary without a tick count.
