# Rumor engine design (Phase 3)

Settled in a design session on 2026-10-18. Terms are defined in `GLOSSARY.md`; why claims are arena nodes is in ADR 0004. All numbers are starting values to tune.

## Data

```rust
// rumor.rs
pub type ClaimId = usize; // index into `claims`

pub enum Proposition { DoomIsReal(bool), ProphetIsFraud(bool), DateMiscalculated(bool), Hoarder(usize) }
pub enum Origin { Plant, Sighting, Hop }

pub struct Claim {
    pub origin: Origin,
    pub parent: Option<ClaimId>,
    pub root: ClaimId,
    pub teller: Option<usize>, // None for plants and sightings
    pub hearer: usize,
    pub tick: u64,
    pub confidence: f32,
    pub proposition: Proposition,
}

pub struct Known { pub claim: ClaimId, pub times_told: u32 }

pub struct RumorEngine {
    pub claims: Vec<Claim>,     // arena, never shrinks
    pub repeats: Vec<(usize, Proposition, f32)>, // (hearer, proposition, scaled confidence), drained by Sim::feed_back each tick
    pub known: Vec<Vec<Known>>, // known[agent_id]
    pub earned: Vec<f32>,       // earned influence per agent
    contradicted: BTreeSet<(usize, usize, ClaimId)>, // (teller, hearer, root) charged the contradict penalty
    rng: Rng,                   // forked from the seed: Rng::new(seed ^ CONST)
}
```

- `Agent` gains only `station: Station`. `Sim` gains `rumors: RumorEngine`.
- `Proposition::bark()` returns a canned line for printing and the dump. Claims store no text until Phase 4.
- Everything is a `Vec` indexed by id, plus the `contradicted` `BTreeSet` and the `repeats` queue (in hop order); never a `HashMap` or `HashSet` (ADR 0003).

## Stations and influence

| Station | Count | Base |
|---|---|---|
| Prophet | 1 | 0.8 |
| Priest | 1 | 0.6 |
| Tavern keeper | 1 | 0.5 |
| Elder | 2 | 0.5 |
| Townsfolk | 42 | 0.3 |
| Beggar | 3 | 0.1 |

Stations are assigned from the seed. The tavern keeper works at the tavern, and the prophet and priest favor the chapel. The hoarder can be any station.

Station behavior and the clergy belief floor are built. The bonus still awaits tuning.

- **Behavior is a utility bonus, +0.3 to start.** The tavern keeper gets it on Socialize, and the prophet and priest get it on Pray. There's no new action. Hunger or fatigue that is really urgent still wins. The size is tuned in the joint pass.
- **Elders and beggars get no behavior.** Their station only sets base influence.
- **Clergy belief floor:** the prophet and priest roll beliefs like everyone else, then loyalty and faith are raised to `max(rolled, 0.7)`. This draws no extra rng, and `belief_feedback` can still wear them down.

```
influence = clamp(station_base + derived + earned, 0, 1)    // computed fresh, never stored
derived   = 0.2 × (loyalty − 0.5)   prophet and priest
            0.1 × (fear − 0.5)      everyone else
earned    ∈ [−0.2, +0.3], drifts toward 0 at 10% per in-game day
            +0.05  corroboration: hearer gets the same proposition from a different root;
                   credited to whoever told the hearer first (none if that was a sighting,
                   and none if the first teller is the one telling again: no corroborating yourself)
            +0.10  a hearer sights something matching a claim you told them
                   (paid in record_sightings: claim first, sighting second)
            −0.10  your claim reaches a hearer whose sighting contradicts it
                   (charged in apply_hop: sighting first, claim second; charged even if the
                   hop is rejected, but once per (teller, hearer, root): telling the same
                   hearer the same root again costs nothing more. A sighting that
                   contradicts a claim heard earlier costs nothing, so nothing is charged twice)
```

## Hearing check (24 per in-game day)

The interval is `ticks_per_day / CHECKS_PER_DAY`, or 100 ticks on Quick, 200 on Standard and 500 on Long, so hearing checks run at the same rate per day on every preset.

Two phases. First, collect `Vec<PendingHop>` from the state at the start of the check. The only write is each teller's own `times_told`, made after their pick, so it can't change anyone else's hop. Then apply them all in order. A claim moves at most one hop per check.

- **Range:** hearing is ≤ 3 tiles and sight is ≤ 6 tiles. Both require the same room (same building, or both outdoors), and walls block them.
- **Sleepers** (`Busy(Sleep)`, not the walk home) don't hear, see or speak. They're left out of every audience, they don't count as watchers for `record_sightings` or the hoard gate, and they're skipped before the speak roll, so they draw nothing. Built in PR #9; seeded runs changed.
- **Speak:** `p_speak = (0.1 + 0.3·fear + 0.2·loneliness) × (2 if Socializing else 1) × (0.5 + influence)`, capped at 1. The ×2 needs `Busy(Socialize)`, at the tavern; walking there doesn't count.
- **Pick a claim:** weighted random by `confidence / (1 + times_told × (1 − influence))`. Each utterance counts once, even if every hearer rejects it, so a teller whose neighbours already hold a claim moves on to others.
- **Audience:** influence ≥ 0.7 broadcasts to everyone in hearing range. Otherwise the teller picks one random agent in range.
- **Hearer confidence:** `teller_conf × 0.85 × trust × lean`, capped at 1.
  - `trust = 0.5 + teller influence`
  - `lean`: `DoomIsReal(true)` → `0.5 + faith`; `ProphetIsFraud(true)` → `1.5 − faith`; otherwise `1.0`
  - Multiply `lean` by 0.3 if the hearer holds a sighting of the same kind with a different detail and none matching it.
- **Reject the hop** if the result is below 0.1, if either the hop or its root claim is `Hoarder(hearer)`, or if the hearer already holds a claim of the same kind with the same root. The accused never accepts a mutation that shifts the blame to someone else. For `Hoarder` "same kind" ignores who is named, so a hearer keeps only the first version of a mutated rumor. A same-root hold that is not `Hoarder` and passed the first two checks is a **repeat**: no new claim, but it queues `belief_feedback` at `REPEAT_FEEDBACK` (0.25) × confidence. A rejected or dropped hop still counts as told: the telling was counted when it was spoken.
- **Keep duplicates** that come from a different root; corroboration fires on them.
- **Mutation:** `p = 0.05 + 0.15 × teller fear`. It swaps only `Hoarder(id)`: to a random agent in the teller's sight range, otherwise any agent. Yes/no claims never flip. The mutated node keeps `parent` and `root`.
- **Draw order** (rumor rng, tellers in id order): an empty `known` draws nothing; then the speak roll; then the listener pick when not broadcasting; then `pick_claim`; then `mutate` (only `Hoarder` draws). A teller with nobody in range stops after the speak roll, and nothing counts as told. Right after `pick_claim`, `collect_hops` bumps the teller's `times_told` once per utterance, however many hear it. One mutation roll per telling, so a broadcast's hearers all get the same version. Changing this order changes every seeded run.
- **Chain length:** the 0.1 cutoff implies about 5 hops at trust 0.8, but tellers with influence ≥ 0.676 have `0.85 × trust ≥ 1`, so they don't decay a claim. Through them, chains run 9–11 hops in smoke runs. This is intended (kept in PR #5).

## Hoarding and sightings

- `Action::Hoard` means walking to the market and carrying supplies home. Its utility rises with urgency.
- **Sneaky:** the hoarder starts only if the number of agents in sight is ≤ `floor(urgency × 3)`. They can still be seen on the walk home.
- **Sighting:** an agent in sight range of a hoarding agent gets a `Sighting` claim `Hoarder(id)` at high confidence (about 0.95). Each agent gets at most one sighting per proposition.

Decided when building it (`.scratch/hoard/spec.md`):

- **Only `truth.hoarder` hoards.** With no hoarder in the truth, nobody does.
- **Two legs, two actions.** `Hoard` walks to the market and is busy there for 1/48 of a day. When it ends, `Sim::tick` paths home as `CarryHome`, which is never chosen directly. `finish(CarryHome)` sets `hunger = 0`, because they eat from the stash.
- **Utility** `hunger × (0.5 + urgency)`: a greedy trip to the market, below Eat before urgency 0.5 and above it after. An urgency-only score lost to hunger at every chance, since the hoarder only decides about 8 times a day and usually wakes up hungry.
- **The gate** is counted from start-of-tick positions, only while the hoarder is `Idle`.
- **Visible** while `Busy(Hoard)` at the market and for the whole `CarryHome` leg. The walk to the market looks like going to eat.
- **Sampled** in `record_sightings` every tick, after the hearing check on the ticks that have one, so a short hoard or a walk past can't slip between checks. The +0.10 match bonus is paid once per teller who told the watcher the same proposition. A matching claim heard *after* the sighting pays nothing: it's the mirror of the free contradicting sighting, and the hearer learned nothing new.
- **No path home:** the hoarder eats the stash at the market (`finish(CarryHome)`), so the hoard isn't lost.
- **Draw order:** Hoard is a candidate in `choose` only for the hoarder, and only when the gate passes, so nobody else draws an extra jitter. The hoarder's extra draw still shifts later sim-rng draws, so seeded runs change from the first time it's offered. `record_sightings` draws nothing.
- On seed 42 (Quick), the gate passes about 5 times a run, all at the home door after sleeping. The market and tavern are too crowded. (Measured before ticket 11 moved agents inside.)

Drift: `earned *= 0.9`, once at the end of each in-game day (`tick % ticks_per_day == 0`). It was `0.9^(ticks / ticks_per_day)` every check until the audit: `powf` isn't bit-identical across platforms, which breaks replay (ADR 0003), so it's now a daily step with plain multiplication. It never crosses 0, so it needs no clamp. On Quick (3 days) a +0.3 is still about +0.22 at the end.

## Belief feedback

On accepting a claim with confidence `c`:

```
DoomIsReal(true)        faith   += 0.5  × c × (1 − faith)
ProphetIsFraud(true)    loyalty −= 0.5  × c × loyalty;  faith −= 0.25 × c × faith
DateMiscalculated(true) faith   −= 0.25 × c × faith
Hoarder(_)              fear    += 0.05 × c × (1 − fear)
```

Decided 2026-11-28:

- **`false` mirrors at half strength:** the same belief moves the other way at half the rate. Fear spreads faster than calm.
  ```
  DoomIsReal(false)        faith   −= 0.25  × c × faith
  ProphetIsFraud(false)    loyalty += 0.25  × c × (1 − loyalty);  faith += 0.125 × c × (1 − faith)
  DateMiscalculated(false) faith   += 0.125 × c × (1 − faith)
  ```
- A same-root repeat of the same kind adds no claim. At confidence ≥ 0.1, it applies feedback at 0.25 × the incoming confidence unless it is a `Hoarder` claim. Hoarder repeats never reinforce fear. `Sim::feed_back` applies repeats in hop order after all new claims.
- **Every accepted claim counts, whatever its origin:** accepted hops, sightings (at 0.95) and plants. Every new node in the arena is an accepted claim, so `Sim::feed_back` runs over the nodes pushed since a given id: after the rumor phases each tick, and in `Sim::plant`. It lives in `Sim`, not the engine, because the engine only borrows `agents` immutably; no rumor phase reads beliefs after its collect step, so applying afterwards gives the same result.

## Bark lines

A draft for the user to edit. `Proposition::bark` returns one of these. Phase 4 replaces them with model text.

| Proposition | Line |
|---|---|
| `DoomIsReal(true)` | "The end is coming. The Prophet has seen it." |
| `DoomIsReal(false)` | "Nothing's ending. The sun will rise like always." |
| `ProphetIsFraud(true)` | "The Prophet is a liar, and we're fools to listen." |
| `ProphetIsFraud(false)` | "The Prophet speaks true. I'd stake my life on it." |
| `DateMiscalculated(true)` | "They got the date wrong. It's not when they say." |
| `DateMiscalculated(false)` | "The date is right. Count the days yourself." |
| `Hoarder(id)` | "Agent {id} is hoarding food while the rest of us go hungry." |

## Tuning (after stations)

The 2026-12-19 sweep picked ×5 rates for yes/no claims and a 0.25 repeat share, giving about +0.09 mean faith per whole-town doom rumor on Quick and Long.

Tune `CHECKS_PER_DAY`, the base of `p_speak`, `BROADCAST_INFLUENCE`, the hoard gate, the station bonus and the drift rate together. The 2026-12-19 sweep picked 24 checks per day, which gives about 1.6–1.8 days to reach half the town, while below 24 some seeds stall before the rumor reaches 10 agents.

- **Target:** on a Quick run, a planted rumor reaches about half the town by the end of day 2 of 3.
- **Hoard gate:** no target yet. Re-measure after stations, then decide. After the sleeper change (PR #9), hoards per Quick run on seeds 42/1/2/3/4 went 2/2/4/0/1 → 2/2/4/3/2, sightings 29/27/38/0/23 → 26/22/40/37/22.
- **Drift:** keep 10% a day, and revisit it in this pass.

### Baseline: Phase 1–3 audit, 2026-12-05

Measured on `main` at `1f4a8ba` (after belief feedback, before stations). The full findings, with the tools to measure them again, are in `.scratch/phase3-audit/` (local). Measure again after stations, then tune against these:

- **Spread is 5–10× too fast.** With `doom:true` planted on seeds 1–10, half the town has it at 0.10–0.43 days on Quick and the whole town at 0.37–0.96 days. Every planted run ends with all 50 agents holding the claim.
- **Spread speed depends on the preset.** `CHECK_EVERY` is in ticks, but needs and fear are scaled per day, so Long gets 5× as many hearing checks per day as Quick: half the town at about 0.04 days on Long vs about 0.2 on Quick. Decide whether checks should be per day before tuning the spread. Fixed in ticket 08: checks are now per day.
- **Feedback is too weak.** Mean faith moves 0.02 or less over a whole Long run. Fear drift (8/day) erases `Hoarder` fear feedback within hours: end fear on Quick is the same with or without a hoarder. With no plant, faith and loyalty never change.
- **`earned` gets pinned at −0.2.** The contradict penalty is charged on every telling, including rejected same-root hops, and mutation keeps producing wrong-name `Hoarder` claims. End means on Long are about −0.16 to −0.20; on Standard, −0.08 to −0.17. Decide whether to charge once per (teller, hearer, root). Ticket 10 now charges once per (teller, hearer, root), but that barely helped: after 08 and 10, Long ends at −0.15 to −0.11. Breadth drives the pin (each distinct contradicting hearer costs 0.10, and the match bonus is rare), so balance it in the tuning pass.
- **Agents never go inside.** Every goal is a door tile (0 agent-ticks on floors on seed 42 Standard), so the same-room and wall rules almost never apply. Fixed in ticket 11: Eat, Sleep, Socialize and Pray go to a floor tile inside; Hoard and CarryHome still stop on doors.
- **Hoard gate:** 0–12 passes and 0–4 hoards per Quick run; about 15 passes and 4–6 hoards on Standard; 29–36 passes and 9–13 hoards on Long.
- **Wander** is almost never chosen (4 of 1,166 actions started on Quick seed 0); Eat is about 44%.
- **Budget:** speed isn't a constraint. 0.001–0.002 ms/tick against 2 ms, and claims stop at about 2,500 per run.

## Entry points

- `Sim::plant(agent, proposition, confidence)` adds a root with `origin: Plant`. It is used by tests, the CLI, and later by the god role and omens.
- `--plant hoarder:7` plants a claim in agent 0 at tick 0, at confidence 1.0. Forms: `doom|fraud|date:true|false`, `hoarder:<id>` (id below the agent count, and not 0: agent 0 is the planter).
- `--dump <file>` (needs a tick count) writes `{ seed, tick, claims: [...] }` at the end of a headless run, one flat node per claim (with its `id` and `bark`), using serde/serde_json. Enums use serde's default external tagging: `"origin": "Hop"`, `"proposition": {"Hoarder": 7}` or `{"DoomIsReal": true}`. The client reads it as a union keyed on the variant name.

## Tests

1. Decay chain: confidence is exact per hop, with mutation off.
2. Cutoff: a chain stops at the first hop below 0.1.
3. Same-root skip: A→B→A adds no node.
4. Corroboration: two independent plants reach one hearer, and the first teller gets +0.05.
5. Mutation: about 20% at fear 1, never on bools, and `parent`/`root` are kept.
6. Walls: a pair 2 tiles apart through a wall gets no hop and no sighting.
7. Broadcast: influence 0.8 reaches all agents in range, and influence 0.3 reaches exactly one.
8. Sighting: a watcher gets exactly one sighting, however long they watch.

The existing determinism test must still pass. The manual exit check is to plant a claim, run 10 sim minutes, `--dump`, and confirm the tree has more than one hop.
