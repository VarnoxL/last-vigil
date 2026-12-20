use crate::agent::{Action, Agent, Doing, Station, SPECIAL_STATIONS};
use crate::rng::Rng;
use crate::rumor::{belief_feedback, in_range, Claim, ClaimId, Proposition, RumorEngine, CHECKS_PER_DAY, SIGHT_RANGE};
use crate::world::{BuildingKind, Pos, World};
use serde::Serialize;

pub const TICKS_PER_SEC: u64 = 10;
/// Ticks per tile walked (0.3 s).
const STEP_TICKS: u64 = 3;
const CLERGY_BELIEF_FLOOR: f32 = 0.7;

/// Run length: countdown days and real minutes per in-game day.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Preset {
    Quick,
    Standard,
    Long,
}

impl Preset {
    pub fn parse(s: &str) -> Option<Self> {
        match s.to_ascii_lowercase().as_str() {
            "quick" => Some(Self::Quick),
            "standard" => Some(Self::Standard),
            "long" => Some(Self::Long),
            _ => None,
        }
    }

    /// (countdown days, real minutes per day)
    pub fn shape(self) -> (u64, u64) {
        match self {
            Self::Quick => (3, 4),     // 12 min
            Self::Standard => (5, 8),  // 40 min
            Self::Long => (10, 20),    // 3 h 20 min
        }
    }

    pub fn ticks_per_day(self) -> u64 {
        self.shape().1 * 60 * TICKS_PER_SEC
    }

    /// Ticks between hearing checks. `CHECKS_PER_DAY` must be non-zero and divide `ticks_per_day()`:
    /// otherwise the interval truncates, or is 0 and `is_multiple_of(0)` silently disables checks.
    pub fn check_every(self) -> u64 {
        let day = self.ticks_per_day();
        assert!(
            CHECKS_PER_DAY > 0 && day.is_multiple_of(CHECKS_PER_DAY),
            "CHECKS_PER_DAY ({CHECKS_PER_DAY}) must divide ticks_per_day ({day})"
        );
        day / CHECKS_PER_DAY
    }

    pub fn total_ticks(self) -> u64 {
        self.shape().0 * self.ticks_per_day()
    }
}

/// What is actually going on in this run. No agent ever reads this.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Truth {
    pub doom_is_real: bool,
    pub prophet_is_fraud: bool,
    pub date_miscalculated: bool,
    /// Agent id secretly hoarding supplies.
    pub hoarder: Option<usize>,
}

/// One piece of the hidden truth, as a ghost would hold it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fragment {
    DoomIsReal(bool),
    ProphetIsFraud(bool),
    DateMiscalculated(bool),
    Hoarder(usize),
}

impl Truth {
    pub fn generate(rng: &mut Rng, agents: usize) -> Self {
        let doom_is_real = rng.chance(0.5);
        // A false doom needs an explanation: fraud, a bad calculation, or both.
        let (prophet_is_fraud, date_miscalculated) = if doom_is_real {
            (false, false)
        } else {
            let fraud = rng.chance(0.6);
            (fraud, !fraud || rng.chance(0.3))
        };
        // `agents > 0` first: with no agents there's nobody to hoard (and `below(0)` would divide
        // by zero). Short-circuit, so the rng draws are unchanged when there are agents.
        let hoarder = (agents > 0 && rng.chance(0.5)).then(|| rng.below(agents));
        Self { doom_is_real, prophet_is_fraud, date_miscalculated, hoarder }
    }

    pub fn fragments(&self) -> Vec<Fragment> {
        let mut f = vec![
            Fragment::DoomIsReal(self.doom_is_real),
            Fragment::ProphetIsFraud(self.prophet_is_fraud),
            Fragment::DateMiscalculated(self.date_miscalculated),
        ];
        f.extend(self.hoarder.map(Fragment::Hoarder));
        f
    }
}

/// The `--dump` file: `{ seed, tick, claims }`, one flat node per claim with its `id` and `bark`.
/// A struct rather than `json!`, so `f32`s serialize as `f32` (`0.6377019`, not `0.6377019882202148`).
#[derive(Serialize)]
pub struct Dump<'a> {
    pub seed: u64,
    pub tick: u64,
    pub claims: Vec<Node<'a>>,
}

#[derive(Serialize)]
pub struct Node<'a> {
    pub id: ClaimId,
    pub bark: String,
    #[serde(flatten)]
    pub claim: &'a Claim,
}

/// The whole sim state. `Debug` output doubles as the determinism fingerprint,
/// so keep every field ordered (`Vec`/`BTreeMap`, never `HashMap`; see ADR 0003).
#[derive(Debug)]
pub struct Sim {
    pub tick: u64,
    pub preset: Preset,
    pub truth: Truth,
    pub world: World,
    pub agents: Vec<Agent>,
    pub rumors: RumorEngine,
    rng: Rng,
}

impl Sim {
    pub fn new(seed: u64, preset: Preset, agent_count: usize) -> Self {
        let mut rng = Rng::new(seed);
        let world = World::town();
        let truth = Truth::generate(&mut rng, agent_count);
        let homes: Vec<usize> =
            (0..world.buildings.len()).filter(|&i| world.buildings[i].kind == BuildingKind::Home).collect();
        let mut agents: Vec<Agent> = (0..agent_count)
            .map(|id| {
                let home = homes[id % homes.len()];
                Agent::new(home, world.buildings[home].door, &mut rng)
            })
            .collect();
        assign_stations(seed, &mut agents);
        let rumors = RumorEngine::new(seed, agent_count);
        Self { tick: 0, preset, truth, world, agents, rumors, rng }
    }

    pub fn plant(&mut self, agent: usize, proposition: Proposition, confidence: f32) -> ClaimId {
        let id = self.rumors.plant(self.tick, agent, proposition, confidence);
        self.feed_back(id);
        id
    }

    /// Belief feedback for new claims since `from`, then qualifying repeats. Every new claim is an accepted one
    /// (hop, sighting or plant), so this covers all of them in one place. Run after each rumor
    /// phase rather than inside the engine: the engine only borrows `agents` immutably, and
    /// nothing in a phase reads beliefs after its collect step, so applying afterwards matches.
    pub(crate) fn feed_back(&mut self, from: ClaimId) {
        // `rumors` and `agents` are separate fields, so one can be read while the other is mutated.
        for c in &self.rumors.claims[from..] {
            belief_feedback(&mut self.agents[c.hearer], c.proposition, c.confidence);
        }
        for (hearer, proposition, confidence) in self.rumors.repeats.drain(..) {
            belief_feedback(&mut self.agents[hearer], proposition, confidence);
        }
    }

    /// The `--dump` file.
    pub fn dump(&self, seed: u64) -> Dump<'_> {
        let claims = self
            .rumors
            .claims
            .iter()
            .enumerate()
            .map(|(id, claim)| Node { id, bark: claim.proposition.bark(), claim })
            .collect();
        Dump { seed, tick: self.tick, claims }
    }

    /// 0 at run start, 1 at countdown zero.
    pub fn urgency(&self) -> f32 {
        (self.tick as f32 / self.preset.total_ticks() as f32).min(1.0)
    }

    pub fn countdown_left(&self) -> u64 {
        self.preset.total_ticks().saturating_sub(self.tick)
    }

    pub fn tick(&mut self) {
        self.tick += 1;
        let tick = self.tick;
        let before = self.rumors.claims.len();
        self.rumors.resolve_hearings(tick);
        self.feed_back(before);

        let day = self.preset.ticks_per_day() as f32;
        let urgency = self.urgency();
        // Counted before the loop, from start-of-tick positions: the loop holds `agents` mutably.
        // Only an idle hoarder is about to choose, so only then is it worth counting.
        let hoarder = self.truth.hoarder.filter(|&h| matches!(self.agents[h].doing, Doing::Idle)).filter(|&h| {
            let here = self.agents[h].pos;
            let watchers = (0..self.agents.len())
                .filter(|&i| i != h && !self.agents[i].is_asleep() && in_range(&self.world, here, self.agents[i].pos, SIGHT_RANGE))
                .count();
            hoard_gate(watchers, urgency)
        });
        let Sim { agents, world, rng, .. } = self;

        // Fixed agent order: every rng draw happens in the same sequence each run.
        for (id, a) in agents.iter_mut().enumerate() {
            // Needs fill over a fraction of a day, so behavior per day is the same for every preset.
            let n = &mut a.needs;
            n.hunger = (n.hunger + 3.0 / day).min(1.0);
            n.fatigue = (n.fatigue + 1.5 / day).min(1.0);
            n.loneliness = (n.loneliness + 2.0 / day).min(1.0);

            // Fear drifts toward what the countdown means to this agent: believers dread it, doubters a little.
            let b = &mut a.beliefs;
            b.fear += (urgency * (0.2 + 0.8 * b.faith) - b.fear) * (8.0 / day);

            a.doing = match std::mem::replace(&mut a.doing, Doing::Idle) {
                Doing::Idle => {
                    let action = a.choose(rng, hoarder == Some(id), urgency);
                    let goal = goal(world, a, action, rng);
                    match world.path(a.pos, goal) {
                        Some(path) => Doing::Walking(action, path),
                        None => Doing::Idle,
                    }
                }
                Doing::Walking(action, mut path) => {
                    if tick.is_multiple_of(STEP_TICKS) && let Some(p) = path.pop() {
                        a.pos = p;
                    }
                    if path.is_empty() { Doing::Busy(action, duration(action, day)) } else { Doing::Walking(action, path) }
                }
                // Before the general `Busy(_, 0)` arm, which would otherwise catch it.
                Doing::Busy(Action::Hoard, 0) => match world.path(a.pos, world.buildings[a.home].door) {
                    Some(path) => Doing::Walking(Action::CarryHome, path),
                    // No way home: they eat the stash where they stand, so the hoard still lands.
                    None => {
                        a.finish(Action::CarryHome);
                        Doing::Idle
                    }
                },
                Doing::Busy(action, 0) => {
                    a.finish(action);
                    Doing::Idle
                }
                Doing::Busy(action, left) => Doing::Busy(action, left - 1),
            };
        }

        let before = self.rumors.claims.len();
        if tick.is_multiple_of(self.preset.check_every()) {
            self.rumors.hearing_check(tick, &self.world, &self.agents);
        }
        // Once a day, at the end of it. A step, not a smooth decay, so it's a plain multiply.
        if tick.is_multiple_of(self.preset.ticks_per_day()) {
            self.rumors.drift_earned();
        }
        // Every tick, so a short hoard or a walk past can't slip between two checks. It draws no
        // rng, and it runs after the hops, so a claim told this check and sighted now pays the bonus.
        self.rumors.record_sightings(tick, &self.world, &self.agents);
        // Neither phase reads beliefs, so one pass over both phases' new claims is the same as two.
        self.feed_back(before);
    }

    /// Text frame of the town: `#` wall, `+` door, `=` road, `.` grass, and each agent
    /// as the letter of what it's doing (Eat, Sleep, sOcialize, Pray, Wander, Hoard, Carry home, Idle).
    /// A stand-in view until the Three.js client lands in Phase 5.
    pub fn render(&self) -> String {
        use crate::world::{Tile, H, W};
        let mut grid: Vec<char> = self
            .world
            .tiles
            .iter()
            .map(|t| match t {
                Tile::Grass => '.',
                Tile::Road => '=',
                Tile::Wall => '#',
                Tile::Floor => ' ',
                Tile::Door => '+',
            })
            .collect();
        for a in &self.agents {
            let action = match a.doing {
                Doing::Walking(act, _) | Doing::Busy(act, _) => Some(act),
                Doing::Idle => None,
            };
            grid[a.pos.y as usize * W + a.pos.x as usize] = match action {
                Some(Action::Eat) => 'E',
                Some(Action::Sleep) => 'S',
                Some(Action::Socialize) => 'O',
                Some(Action::Pray) => 'P',
                Some(Action::Wander) => 'W',
                Some(Action::Hoard) => 'H',
                Some(Action::CarryHome) => 'C',
                None => 'I',
            };
        }
        (0..H).map(|y| grid[y * W..(y + 1) * W].iter().collect::<String>() + "\n").collect()
    }

    pub fn summary(&self) -> String {
        let mut counts = [0; 7];
        for a in &self.agents {
            if let Doing::Walking(act, _) | Doing::Busy(act, _) = a.doing {
                counts[act as usize] += 1;
            }
        }
        let fear = self.agents.iter().map(|a| a.beliefs.fear).sum::<f32>() / self.agents.len().max(1) as f32;
        let secs = self.countdown_left() / TICKS_PER_SEC;
        let countdown = if secs >= 3600 {
            format!("{}:{:02}:{:02}", secs / 3600, secs / 60 % 60, secs % 60)
        } else {
            format!("{}:{:02}", secs / 60, secs % 60)
        };
        format!(
            "tick {} | day {}/{} | countdown {countdown} | eat {} sleep {} socialize {} pray {} wander {} hoard {} | fear {:.2}",
            self.tick,
            (self.tick / self.preset.ticks_per_day() + 1).min(self.preset.shape().0),
            self.preset.shape().0,
            counts[0],
            counts[1],
            counts[2],
            counts[3],
            counts[4],
            counts[5] + counts[6],
            fear,
        )
    }
}

fn goal(world: &World, a: &Agent, action: Action, rng: &mut Rng) -> Pos {
    match action {
        Action::Eat => world.random_floor(world.door_of(BuildingKind::Market), rng),
        Action::Sleep => world.random_floor(world.buildings[a.home].door, rng),
        Action::Socialize => world.random_floor(world.door_of(BuildingKind::Tavern), rng),
        Action::Pray => world.random_floor(world.door_of(BuildingKind::Chapel), rng),
        Action::Wander => world.random_open(rng),
        Action::Hoard => world.door_of(BuildingKind::Market),
        Action::CarryHome => world.buildings[a.home].door,
    }
}

/// Sneaky: the hoarder only starts with at most `floor(urgency × 3)` agents in sight,
/// so early in the run nobody may be watching at all.
pub fn hoard_gate(watchers: usize, urgency: f32) -> bool {
    watchers <= (urgency * 3.0).floor() as usize
}

/// How long an action keeps the agent busy at its destination, in ticks.
fn duration(action: Action, day: f32) -> u64 {
    let frac = match action {
        Action::Eat => 1.0 / 24.0,
        Action::Sleep => 1.0 / 4.0,
        Action::Socialize => 1.0 / 12.0,
        Action::Pray => 1.0 / 16.0,
        Action::Wander => 0.0,
        Action::Hoard => 1.0 / 48.0,
        Action::CarryHome => 0.0,
    };
    (day * frac) as u64
}

/// Give `SPECIAL_STATIONS` to distinct random agents. Own rng stream, so the sim rng's draws
/// (needs, beliefs, movement) are unchanged. Rumor spread does change, since stations feed `influence`.
/// See "Stations and influence" in docs/rumor-engine.md for behavior and starting beliefs.
fn assign_stations(seed: u64, agents: &mut [Agent]) {
    let mut rng = Rng::new(seed ^ 0x53_5441_5449_4F4E); // "STATION"
    let mut ids: Vec<usize> = (0..agents.len()).collect();
    for station in SPECIAL_STATIONS {
        if ids.is_empty() {
            break;
        }
        let id = ids.swap_remove(rng.below(ids.len()));
        agents[id].station = station;
        if matches!(station, Station::Prophet | Station::Priest) {
            let beliefs = &mut agents[id].beliefs;
            beliefs.faith = beliefs.faith.max(CLERGY_BELIEF_FLOOR);
            beliefs.loyalty = beliefs.loyalty.max(CLERGY_BELIEF_FLOOR);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agent::{Beliefs, Needs};
    use crate::world::Tile;

    #[test]
    fn building_goals_use_the_right_floor_or_door() {
        let sim = Sim::new(42, Preset::Quick, 10);
        let world = &sim.world;
        let market = world.door_of(BuildingKind::Market);
        let mut rng = Rng::new(42);
        for agent in &sim.agents {
            let home = world.buildings[agent.home].door;
            for (action, door) in [
                (Action::Eat, market),
                (Action::Sleep, home),
                (Action::Socialize, world.door_of(BuildingKind::Tavern)),
                (Action::Pray, world.door_of(BuildingKind::Chapel)),
            ] {
                let pos = goal(world, agent, action, &mut rng);
                assert_eq!(world.tile(pos), Tile::Floor);
                assert_eq!(world.room_of(pos), world.room_of(door));
            }
            assert_eq!(goal(world, agent, Action::Hoard, &mut rng), market);
            assert_eq!(goal(world, agent, Action::CarryHome, &mut rng), home);
        }
    }

    #[test]
    fn station_bonus_changes_action_choice() {
        let mut sim = Sim::new(42, Preset::Quick, 1);
        let agent = &mut sim.agents[0];
        // Eat leads Socialize and Pray by 0.15, more than the jitter in either direction.
        agent.needs = Needs { hunger: 0.55, fatigue: 0.0, loneliness: 0.5 };
        agent.beliefs = Beliefs { faith: 1.0, fear: 0.2, loyalty: 0.8 };
        for (station, expected) in [
            (Station::Townsfolk, Action::Eat),
            (Station::Elder, Action::Eat),
            (Station::Beggar, Action::Eat),
            (Station::TavernKeeper, Action::Socialize),
            (Station::Prophet, Action::Pray),
            (Station::Priest, Action::Pray),
        ] {
            agent.station = station;
            assert_eq!(agent.choose(&mut Rng::new(42), false, 0.0), expected, "{station:?}");
        }
    }

    #[test]
    fn only_clergy_get_a_starting_belief_floor() {
        for seed in 0..32 {
            let mut sim = Sim::new(seed, Preset::Quick, 50);
            let mut rng = Rng::new(seed);
            Truth::generate(&mut rng, sim.agents.len());
            for agent in &sim.agents {
                let rolled = Agent::new(agent.home, agent.pos, &mut rng).beliefs;
                let clergy = matches!(agent.station, Station::Prophet | Station::Priest);
                let floor = if clergy { 0.7 } else { 0.0 };
                assert_eq!(agent.beliefs.faith, rolled.faith.max(floor));
                assert_eq!(agent.beliefs.loyalty, rolled.loyalty.max(floor));
                assert_eq!(agent.beliefs.fear, rolled.fear);
            }
            assert_eq!(sim.rng.next_u64(), rng.next_u64());
        }
    }

    #[test]
    fn planting_moves_the_hearers_beliefs() {
        let mut sim = Sim::new(42, Preset::Quick, 50);
        sim.agents[0].beliefs.loyalty = 0.5;
        sim.plant(0, Proposition::ProphetIsFraud(true), 1.0);
        let loyalty = sim.agents[0].beliefs.loyalty;
        assert!((loyalty - 0.25).abs() < 1e-6, "{loyalty} != 0.25");
    }

    #[test]
    fn dump_has_one_node_per_claim_with_id_and_bark() {
        let mut sim = Sim::new(42, Preset::Quick, 50);
        sim.plant(0, Proposition::Hoarder(7), 1.0);
        // Long enough for hops at 24 checks a day, so the hop fields are dumped too.
        for _ in 0..6000 {
            sim.tick();
        }
        let dump = serde_json::to_value(sim.dump(42)).unwrap();
        assert_eq!(dump["seed"], 42);
        assert_eq!(dump["tick"], 6000);
        let claims = dump["claims"].as_array().unwrap();
        assert_eq!(claims.len(), sim.rumors.claims.len());
        assert_eq!(claims[0]["id"], 0);
        assert_eq!(claims[0]["origin"], "Plant");
        assert_eq!(claims[0]["proposition"]["Hoarder"], 7);
        assert_eq!(claims[0]["bark"], Proposition::Hoarder(7).bark());
        assert!(claims[0]["parent"].is_null());
        let hop = claims.iter().find(|c| c["origin"] == "Hop").expect("a hop by tick 6000");
        assert_eq!(hop["root"], 0);
        assert!(hop["parent"].is_u64() && hop["teller"].is_u64());
    }

    fn stations(seed: u64, agent_count: usize) -> Vec<Station> {
        Sim::new(seed, Preset::Quick, agent_count).agents.iter().map(|a| a.station).collect()
    }

    #[test]
    fn stations_assigned_from_seed() {
        let s = stations(42, 50);
        let count = |st| s.iter().filter(|&&x| x == st).count();
        assert_eq!(count(Station::Prophet), 1);
        assert_eq!(count(Station::Priest), 1);
        assert_eq!(count(Station::TavernKeeper), 1);
        assert_eq!(count(Station::Elder), 2);
        assert_eq!(count(Station::Beggar), 3);
        assert_eq!(count(Station::Townsfolk), 42);

        assert_eq!(s, stations(42, 50));
        assert_ne!(s, stations(43, 50));

        // A town smaller than the special list fills from the front and doesn't panic.
        let mut small = stations(42, 3);
        small.sort_by_key(|st| *st as u8);
        assert_eq!(small, [Station::Prophet, Station::Priest, Station::TavernKeeper]);
    }

    #[test]
    fn hoard_gate_allows_more_eyes_as_urgency_rises() {
        assert!(hoard_gate(0, 0.0));
        assert!(!hoard_gate(1, 0.33), "floor(0.99) = 0: nobody may watch");
        assert!(hoard_gate(1, 0.34));
        assert!(hoard_gate(3, 1.0));
        assert!(!hoard_gate(4, 1.0));
    }

    #[test]
    fn only_the_hidden_hoarder_hoards_and_gets_sighted() {
        let mut sim = Sim::new(42, Preset::Quick, 50);
        // Set, not rolled: the test shouldn't hang on whether this seed happens to pick a hoarder.
        let hoarder = 0;
        sim.truth.hoarder = Some(hoarder);
        let mut hoarded = false;
        for _ in 0..Preset::Quick.total_ticks() {
            sim.tick();
            for (id, a) in sim.agents.iter().enumerate() {
                if let Doing::Walking(act, _) | Doing::Busy(act, _) = a.doing {
                    if matches!(act, Action::Hoard | Action::CarryHome) {
                        assert_eq!(id, hoarder, "tick {}", sim.tick);
                        hoarded = true;
                    }
                }
            }
        }
        assert!(hoarded, "the hoarder hoards at least once in a whole run");
        let sightings = sim.rumors.claims.iter().filter(|c| c.origin == crate::rumor::Origin::Sighting);
        assert!(sightings.clone().count() > 0, "someone saw it");
        assert!(sightings.clone().all(|c| c.proposition == Proposition::Hoarder(hoarder)));
    }

    const TEN_MINUTES: u64 = 10 * 60 * TICKS_PER_SEC;

    fn run(seed: u64) -> String {
        let mut sim = Sim::new(seed, Preset::Quick, 50);
        for _ in 0..TEN_MINUTES {
            sim.tick();
        }
        format!("{sim:?}")
    }

    #[test]
    fn same_seed_same_final_state() {
        assert_eq!(run(42), run(42));
    }

    #[test]
    fn different_seeds_diverge() {
        assert_ne!(run(1), run(2));
    }

    #[test]
    fn earned_drifts_at_the_end_of_each_day() {
        // One agent: nobody to tell or hear, so nothing but drift touches `earned`.
        let mut sim = Sim::new(1, Preset::Quick, 1);
        sim.rumors.earned[0] = 0.3;
        for _ in 1..Preset::Quick.ticks_per_day() {
            sim.tick();
        }
        assert_eq!(sim.rumors.earned[0], 0.3, "no drift mid-day");
        sim.tick();
        assert!((sim.rumors.earned[0] - 0.27).abs() < 1e-6, "{}", sim.rumors.earned[0]);
    }

    #[test]
    fn hearing_checks_per_day_match_on_all_presets() {
        for preset in [Preset::Quick, Preset::Standard, Preset::Long] {
            assert_eq!(preset.check_every() * CHECKS_PER_DAY, preset.ticks_per_day());
        }
        assert_eq!(Preset::Quick.check_every(), 100);
        assert_eq!(Preset::Standard.check_every(), 200);
        assert_eq!(Preset::Long.check_every(), 500);
    }

    #[test]
    fn tick_runs_hearing_checks_at_the_preset_interval() {
        // Two agents socializing on the tavern door: a loyal prophet always speaks, a faithful hearer accepts.
        let preset = Preset::Standard;
        let mut sim = Sim::new(42, preset, 2);
        sim.truth.hoarder = None;
        let door = sim.world.door_of(BuildingKind::Tavern);
        for a in &mut sim.agents {
            a.pos = door;
            a.doing = Doing::Busy(Action::Socialize, 1000);
            a.beliefs = Beliefs { faith: 1.0, fear: 1.0, loyalty: 1.0 };
            a.needs.loneliness = 1.0;
        }
        sim.agents[0].station = Station::Prophet;
        sim.plant(0, Proposition::DoomIsReal(true), 1.0);
        let hops = |sim: &Sim| sim.rumors.claims.iter().filter(|c| c.origin == crate::rumor::Origin::Hop).count();
        for _ in 1..preset.check_every() {
            sim.tick();
        }
        assert_eq!(hops(&sim), 0, "no check before tick {}", preset.check_every());
        sim.tick();
        assert_eq!(hops(&sim), 1, "one check at tick {}", preset.check_every());
    }

    #[test]
    fn zero_agents_never_panics() {
        // Seeds that roll a hoarder used to hit `below(0)`; the rest printed `fear NaN`.
        for seed in 0..20 {
            let mut sim = Sim::new(seed, Preset::Quick, 0);
            assert_eq!(sim.truth.hoarder, None);
            for _ in 0..Preset::Quick.check_every() * 2 {
                sim.tick();
            }
            assert!(!sim.summary().contains("NaN"), "{}", sim.summary());
        }
    }
}
