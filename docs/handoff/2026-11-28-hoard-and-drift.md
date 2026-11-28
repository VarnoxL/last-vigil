# Handoff: 2026-11-28, hoarding, sightings and earned drift

## Done
- PR #7 (merged, `c10c3e4`): `Action::Hoard` and `record_sightings`. Plan in `.scratch/hoard/spec.md`; decisions in `docs/rumor-engine.md` § Hoarding and sightings.
  - Only `truth.hoarder` hoards, in two legs: `Hoard` walks to the market and is busy for 1/48 of a day; `Sim::tick` then paths home as `CarryHome`, which is never chosen. `finish(CarryHome)` sets hunger 0. If there's no path home, it finishes on the spot.
  - Utility `hunger × (0.5 + urgency)`. It's below Eat before urgency 0.5 and above it after. An urgency-only score never won, because the hoarder decides only about 8 times a day and wakes up hungry.
  - The gate, `sim::hoard_gate(watchers, urgency)`: watchers ≤ `floor(urgency × 3)`. It's counted before the agent loop, from start-of-tick positions, only while the hoarder is Idle. `choose(rng, may_hoard, urgency)` adds Hoard as a sixth candidate only then, so nobody else draws an extra jitter.
  - Visible (`Agent::is_hoarding`) while `Busy(Hoard)` and for the whole `CarryHome` leg, but not on the walk to the market.
  - `record_sightings` runs **every tick** (it draws no rng), after the hearing check on the ticks that have one. It gives one `Sighting` root per watcher per proposition and pays +0.10 **once per teller** who told a matching claim. A matching claim heard *after* a sighting pays nothing; this is intended, as the mirror of the free contradicting sighting.
  - `plant` and sightings share `push_root`. The render letters are `H` and `C`, and `summary` has a `hoard` count.
  - Tests: `one_sighting_per_watcher`, `sighting_pays_matching_teller_only` (including the dedup), the wall test's no-sighting case, `hoard_gate_allows_more_eyes_as_urgency_rises`, and `only_the_hidden_hoarder_hoards_and_gets_sighted`. That last one sets `truth.hoarder = Some(0)` itself instead of relying on the seed.
- PR #8 (merged, `42dc928`): `drift_earned`. Plan in `.scratch/drift-earned/spec.md`.
  - `earned *= 0.9^(ticks / ticks_per_day)`, compounded, so a day is exactly 10% however it's split. It never crosses 0, so there's no clamp. It runs after `hearing_check` every `CHECK_EVERY` ticks.
  - Test: `earned_drifts_ten_percent_a_day` (the 10%, plus step-size independence).
  - The PRD item "Stations and influence" is ticked.
- This session Claude wrote both PRs at the user's request. The user reviewed them on GitHub, Claude fixed the comments, and Claude merged.

## State
- On `main` at `42dc928`. The `hoard` and `drift-earned` branches are deleted.
- `cargo test`: 23 passed, 0 ignored.
- Clippy: only the old nits (three `is_multiple_of`, unused `Sim::plant`, one collapsible `if`, one `print!` with a newline).
- A Quick release run takes about 0.002 ms/tick.
- Seeded runs changed from the first time the hoarder considers hoarding (one extra jitter draw). The determinism tests still pass.

## Next
1. `Proposition::bark`: a canned line per proposition, for printing and the dump.
2. Serde plus the `--plant`/`--dump` CLI flags (the PRD's "Ancestry log and JSON export"). `Sim::plant` stops being dead code here.
3. `belief_feedback`, last, per the PRD. Then tune `CHECK_EVERY`, the base of `p_speak`, `BROADCAST_INFLUENCE`, the hoard gate and the drift rate together.
4. Once every `todo!()` is gone, remove `#![allow(dead_code, unused_variables)]` at the top of `rumor.rs`.

## Notes
- The gate is strict. On seed 42 Quick it passes about 5 times a run, all at the home door after sleeping; the market and tavern are too crowded. Tune it later.
- Drift is slow: a +0.3 is still about +0.22 at the end of a Quick run (3 days).
- Still open: can `Busy(Sleep)` agents speak, hear and see? Should the Prophet and Priest start with high loyalty and faith? Stations don't affect behavior yet; the TODOs are on `assign_stations`.
- Workflow: the user reviews the PR and leaves comments, Claude fixes them, and Claude merges with `--merge --delete-branch`. When the user writes the Rust themselves, Claude reviews instead. Ask which one at the start of each piece.
- No Claude attribution in commits or PRs (user preference).
- `cargo` isn't on PATH in PowerShell; use the Bash tool (`cd sim && cargo test`).
- `.scratch/` is untracked and stays local.
