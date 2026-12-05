# Handoff: 2026-12-05, Phase 3 complete and Phase 1–3 audit

## Done
- **PR #10** (merged, `4328250`): `Proposition::bark`. It returns one canned line per proposition, using the lines from `docs/rumor-engine.md` § Bark lines. `Hoarder(id)` formats the id. In the README flowchart, the rumor.rs node now says "bark built".
- **PR #11** (merged, `7009681`): serde and the `--plant`/`--dump` CLI flags. This is the PRD item "Ancestry log and JSON export".
  - `Serialize` on `Proposition`, `Origin` and `Claim`. `Sim::dump(seed)` returns a `Dump { seed, tick, claims: Vec<Node> }`. Each `Node` is `{ id, bark, #[serde(flatten)] claim: &Claim }`. It is a struct, not `json!`, so `f32`s print short (`0.9548611`, not `0.6377019882202148`).
  - Enums use serde's default external tagging (`"Plant"`, `{"Hoarder": 7}`). This is recorded in the design doc before the client starts depending on it.
  - `Proposition::parse("doom|fraud|date:true|false" | "hoarder:<id>")` lowercases the whole argument. Test: `proposition_parses_cli_form`.
  - `main.rs`: `--plant` plants in agent 0 at tick 0 with confidence 1.0, and rejects `hoarder:<id ≥ 50>`. A second `--plant` replaces the first. `--dump <file>` needs a tick count. Unknown `--` flags exit 2 through `usage()`; a failed write exits 1. `AGENT_COUNT = 50` is a const.
  - Test: `dump_has_one_node_per_claim_with_id_and_bark`. Usage: `cargo run --release -- 6000 42 quick --plant hoarder:7 --dump dump.json`.
- **PR #12** (merged, `1f4a8ba`): `belief_feedback`, the last `todo!()`. **Phase 3 is complete**: every PRD item is ticked, including "Unit tests for propagation and mutation".
  - It's a `match` with the doc's formulas. A rise scales by `1 − x` and a fall by `x`, so no clamp is needed. `false` mirrors `true` at half strength.
  - It's called from `Sim::feed_back(from)` over every claim pushed since `from`: once per tick after the hearing check and sightings, and inside `Sim::plant`. It lives in `Sim`, not the engine, because the engine only takes `&[Agent]`. `Sim` can read `self.rumors.claims` while mutating `self.agents` because they are separate fields (split borrow). Nothing reads beliefs after `collect_hops`, so the result is the same as applying it inline. The audit confirmed this bit for bit.
  - Tests: `belief_feedback_follows_the_formulas` and `planting_moves_the_hearers_beliefs`.
- **Test report page** (local only): `python .scratch/test-report/report.py` runs `cargo test` and opens an HTML page. It shows pass/fail per test with the test's source when you click a row, plus the raw output. The user wants to see real test runs, not just "all passed", so use it.
- **Phase 1–3 audit.** Four parallel subagents ran: core, rumor spreading, hoard/earned/feedback/dump, and an integration stress test.
  - Nothing broke: 240 full-length CLI runs and about 480 invariant-checked runs. Determinism holds even with sims ticked in turn and run on separate threads. Speed is about 0.001–0.002 ms/tick against a 2 ms budget. Claims stop growing at about 2,500 per run.
  - The problems are tuning and design. All 15 findings are tickets in `.scratch/phase3-audit/` (`spec.md` plus `issues/01–15`). The tools to measure again are in `tools/`: `audit.rs` (the invariant checker), the sweep script and its CSV, the per-day belief numbers, and `analyze.py` for dumps.
- **PR #13** (open, branch `audit-baseline`): docs only. It adds a "Baseline: Phase 1–3 audit" subsection to `docs/rumor-engine.md` § Tuning with the exact numbers to tune against. This handoff is committed on the same branch.

## State
- `main` is at `1f4a8ba`. The open branch is `audit-baseline` (PR #13: the baseline docs and this handoff). **Merge PR #13 first**, so this handoff is on `main`.
- `cargo test`: 28 passed, 0 ignored. Clippy: 5 old warnings (sim.rs:215 ×2, sim.rs:240, main.rs:87, main.rs:89).
- Seeded runs changed with belief feedback (beliefs feed choices). The determinism tests pass, but seed-42 numbers in older handoffs no longer match.
- Leftovers: three audit worktrees in `.claude/worktrees/` (untracked). Everything useful has been copied to `.scratch/phase3-audit/`. Delete them with `git worktree remove --force <path>` and `git branch -D worktree-agent-*`.

## Next
Follow `.scratch/phase3-audit/spec.md`, "Suggested order":
1. **Cleanup PR** (tickets 01–05 and 15):
   - CLI validation: a mistyped preset or seed silently falls back to a default, and `-5` or `10k` as the tick count runs forever in real time;
   - plant guards (`hoarder:0` self-accusation, confidence outside 0..1, 0 agents panics);
   - remove `#![allow(dead_code, unused_variables)]` and the stale header in `rumor.rs`, and drop the unused `agents` parameter of `apply_hop`;
   - replace `powf` in `drift_earned`;
   - fix the line-of-sight tie-break next to doors;
   - strengthen the three weak tests;
   - add the invariant checker as a test.
2. **Station behavior and the clergy floor** (ticket 06). The doc decided these on 2026-11-28, but they aren't built. That's a +0.3 utility bonus (tavern keeper on Socialize, clergy on Pray), and clergy loyalty/faith raised to `max(rolled, 0.7)`. The stale TODO is at `sim.rs:349-352`.
3. **Decisions before tuning:**
   - 08: should hearing checks be per in-game day rather than per tick?
   - 10: should the contradict penalty be charged once per (teller, hearer, root)?
   - 11: should agents go inside buildings?
   - 12: should the accused reject the whole root?
   - 13: does a broadcast count as one telling or N?
4. **Tuning pass** (07 and 09): rumors spread 5–10× too fast, and feedback barely moves beliefs. Measure against the Baseline in `docs/rumor-engine.md` § Tuning, then run `tools/sweep.sh` and `audit.rs` again.
5. Then Phase 4 (brain service and Ollama). The user said a rough browser viewer (Phase 5's websocket plus colored dots) can wait.

Ask who writes each piece.

## Notes
- **Workflow:**
  - At the start of each piece, ask who writes it.
  - When Claude writes it: Claude shows a plan first if the user asks, then opens a branch and PR. The user reviews on GitHub and leaves comments. Claude fixes them and replies on the PR. Claude merges with `gh pr merge N --merge --delete-branch`, or the user merges it themselves.
  - The user is learning Rust. Explain concepts in teaching terms when asked, for example split borrows, `-> !`, let-chains and serde flatten.
- **No Claude attribution** or co-author trailers in commits or PRs.
- **Never** label simplifications as "ponytail" in code or docs.
- **Commands:**
  - `cargo` isn't on PATH in PowerShell; use the Bash tool (`cd sim && cargo test`).
  - Don't run repo-wide `cargo fmt`; the repo isn't fmt-clean.
  - The binary is `sim/target/release/last-vigil-sim.exe`. Never run it without a tick count from a tool, because it then runs forever in real time.
- **To watch the sim:** run `cd sim && cargo run --release` in a real Git Bash terminal. It shows an ASCII town with agents as action letters; stop it with Ctrl+C. The Three.js view is Phase 5.
- **Preset lengths:** Quick is 7,200 ticks, Standard 24,000, Long 120,000.
- `.scratch/` is untracked and stays local.
- **Still open from before:**
  - `truth_link` in the PRD's claim-field list (line 54); `Claim` has no such field. Drop it or plan it (in ticket 03).
  - Add a Phase 3 result line to the PRD, like the one Phase 2 has.
