//! Rumor engine. Design: docs/rumor-engine.md; why claims are arena nodes: ADR 0004.
//!
//! The hearing check and sightings run from `Sim::tick`.

use crate::agent::{Action, Agent, Doing, Station};
use crate::rng::Rng;
use crate::world::{Pos, Tile, World};
use serde::Serialize;
use std::collections::BTreeSet;

// Starting values from the design doc; all of them are meant to be tuned.
/// Hearing checks per in-game day. `Preset::check_every` gives the interval in ticks.
pub const CHECKS_PER_DAY: u64 = 24;
pub const HEAR_RANGE: u16 = 3;
pub const SIGHT_RANGE: u16 = 6;
/// Confidence kept per hop, before trust and lean.
pub const HOP_DECAY: f32 = 0.85;
/// A hop that lands below this is dropped.
pub const MIN_CONFIDENCE: f32 = 0.1;
pub const REPEAT_FEEDBACK: f32 = 0.25;
/// Influence at or above this tells everyone in range instead of one agent.
pub const BROADCAST_INFLUENCE: f32 = 0.7;
pub const SIGHTING_CONFIDENCE: f32 = 0.95;
pub const EARNED_MIN: f32 = -0.2;
pub const EARNED_MAX: f32 = 0.3;
/// Fraction of earned influence that decays toward 0 per in-game day.
pub const EARNED_DRIFT_PER_DAY: f32 = 0.1;
pub const CORROBORATION_BONUS: f32 = 0.05;
pub const SIGHTING_MATCH_BONUS: f32 = 0.10;
pub const SIGHTING_CONTRADICT_PENALTY: f32 = -0.10;

/// Index into `RumorEngine::claims`.
pub type ClaimId = usize;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum Proposition {
    DoomIsReal(bool),
    ProphetIsFraud(bool),
    DateMiscalculated(bool),
    /// Agent id accused of hoarding.
    Hoarder(usize),
}

impl Proposition {
    /// CLI form: `doom|fraud|date:true|false` or `hoarder:<id>`.
    pub fn parse(s: &str) -> Option<Self> {
        let s = s.to_ascii_lowercase();
        let (kind, arg) = s.split_once(':')?;
        match kind {
            "doom" => arg.parse().ok().map(Self::DoomIsReal),
            "fraud" => arg.parse().ok().map(Self::ProphetIsFraud),
            "date" => arg.parse().ok().map(Self::DateMiscalculated),
            "hoarder" => arg.parse().ok().map(Self::Hoarder),
            _ => None,
        }
    }

    /// A canned line for printing and the dump.
    pub fn bark(&self) -> String {
        match *self {
            Proposition::DoomIsReal(true) => "The end is coming. The Prophet has seen it.".into(),
            Proposition::DoomIsReal(false) => "Nothing's ending. The sun will rise like always.".into(),
            Proposition::ProphetIsFraud(true) => "The Prophet is a liar, and we're fools to listen.".into(),
            Proposition::ProphetIsFraud(false) => "The Prophet speaks true. I'd stake my life on it.".into(),
            Proposition::DateMiscalculated(true) => "They got the date wrong. It's not when they say.".into(),
            Proposition::DateMiscalculated(false) => "The date is right. Count the days yourself.".into(),
            Proposition::Hoarder(id) => format!("Agent {id} is hoarding food while the rest of us go hungry."),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum Origin {
    Plant,
    Sighting,
    Hop,
}

/// One node in the arena: one agent coming to hold one proposition. Never mutated once pushed.
#[derive(Debug, Clone, Serialize)]
pub struct Claim {
    pub origin: Origin,
    pub parent: Option<ClaimId>,
    pub root: ClaimId,
    /// None for plants and sightings.
    pub teller: Option<usize>,
    pub hearer: usize,
    pub tick: u64,
    pub confidence: f32,
    pub proposition: Proposition,
    pub text: Option<String>,
}

/// A claim an agent holds, and how often they have passed it on.
#[derive(Debug, Clone)]
pub struct Known {
    pub claim: ClaimId,
    pub times_told: u32,
    pub will_repeat: bool,
}

/// A hop decided in the collect phase of a hearing check, applied in the second phase.
#[derive(Debug, Clone)]
pub struct PendingHop {
    pub parent: ClaimId,
    pub teller: usize,
    pub hearer: usize,
    pub confidence: f32,
    /// May differ from the parent's if it mutated.
    pub proposition: Proposition,
}

pub const BRAIN_TIMEOUT_TICKS: u64 = 100;

#[derive(Debug, Serialize)]
pub struct HearRequest {
    pub id: u64,
    pub tick: u64,
    pub hearer: Hearer,
    pub teller: Teller,
    pub claim: HeardClaim,
}

#[derive(Debug, Serialize)]
pub struct Hearer {
    pub id: usize,
    pub station: Station,
    pub faith: f32,
    pub fear: f32,
    pub loyalty: f32,
}

#[derive(Debug, Serialize)]
pub struct Teller {
    pub id: usize,
    pub station: Station,
}

#[derive(Debug, Serialize)]
pub struct HeardClaim {
    pub proposition: String,
    pub confidence: f32,
    pub wording: String,
}

#[derive(Debug, serde::Deserialize)]
pub struct HearReply {
    pub id: u64,
    pub believes: bool,
    pub will_repeat: bool,
    pub rewritten: String,
}

#[derive(Debug)]
struct ParkedHop {
    id: u64,
    deadline: u64,
    hop: PendingHop,
    reply: Option<HearReply>,
}

/// Keep iteration order deterministic for replay (ADR 0003).
#[derive(Debug)]
pub struct RumorEngine {
    /// Arena; never shrinks.
    pub claims: Vec<Claim>,
    /// Pending repeat feedback in hop order, with confidence already scaled.
    pub repeats: Vec<(usize, Proposition, f32)>,
    /// `known[agent_id]`.
    pub known: Vec<Vec<Known>>,
    /// Earned influence per agent, in `EARNED_MIN..=EARNED_MAX`.
    pub earned: Vec<f32>,
    /// (teller, hearer, root) already charged the contradict penalty. Sorted for deterministic debug output.
    /// At most teller × hearer × root entries and never pruned; fine at 50 agents.
    contradicted: BTreeSet<(usize, usize, ClaimId)>,
    pub brain_enabled: bool,
    pub outbox: Vec<HearRequest>,
    next_request_id: u64,
    parked: Vec<ParkedHop>,
    rng: Rng,
}

impl RumorEngine {
    pub fn new(seed: u64, agent_count: usize) -> Self {
        Self {
            claims: Vec::new(),
            repeats: Vec::new(),
            known: vec![Vec::new(); agent_count],
            earned: vec![0.0; agent_count],
            contradicted: BTreeSet::new(),
            brain_enabled: false,
            outbox: Vec::new(),
            next_request_id: 0,
            parked: Vec::new(),
            // Own stream, so rumor draws don't shift the sim's movement draws.
            rng: Rng::new(seed ^ 0x52_554D_4F52), // "RUMOR"
        }
    }

    /// Put a claim straight into `agent`'s head and return its id.
    ///
    /// The new node is a root: no parent, no teller, and `root` is its own id, so every hop that
    /// spreads from it traces back here. Used by tests, `--plant`, and later the god role and omens.
    pub fn plant(&mut self, tick: u64, agent: usize, proposition: Proposition, confidence: f32) -> ClaimId {
        let n = self.known.len();
        debug_assert!(agent < n, "plant into agent {agent}, but there are {n}");
        if let Proposition::Hoarder(id) = proposition {
            debug_assert!(id < n, "accuses agent {id}, but there are {n}");
            // The accused rejects `Hoarder(themselves)` on a hop; a plant mustn't sneak around that.
            debug_assert!(id != agent, "agent {agent} can't be planted with an accusation of themselves");
        }
        // Belief feedback only keeps beliefs in 0..1 for confidence in 0..1.
        debug_assert!((0.0..=1.0).contains(&confidence), "confidence {confidence} outside 0..1");
        self.push_root(tick, agent, Origin::Plant, proposition, confidence)
    }

    /// A new root (plant or sighting) in `agent`'s head.
    fn push_root(&mut self, tick: u64, agent: usize, origin: Origin, proposition: Proposition, confidence: f32) -> ClaimId {
        // The id is the index the node is about to land at, so read it before pushing.
        let claim_id = self.claims.len();
        self.claims.push(Claim {
            origin,
            parent: None,
            root: claim_id,
            teller: None,
            hearer: agent,
            tick,
            confidence,
            proposition,
            text: None,
        });
        self.known[agent].push(Known { claim: claim_id, times_told: 0, will_repeat: true });
        claim_id
    }

    /// `clamp(station_base + derived + earned, 0, 1)`, computed fresh and never stored.
    /// Takes the whole agent list so the id and the agent can't come from different agents.
    /// The engine is always built with the sim's agent count, so `earned` lines up with `agents`.
    pub fn influence(&self, agents: &[Agent], id: usize) -> f32 {
        debug_assert_eq!(self.earned.len(), agents.len(), "RumorEngine built with the wrong agent count");
        let agent = &agents[id];
        let derived = match agent.station {
            Station::Prophet | Station::Priest => 0.2 * (agent.beliefs.loyalty - 0.5),
            _ => 0.1 * (agent.beliefs.fear - 0.5),
        };
        (agent.station.base() + derived + self.earned[id]).clamp(0.0, 1.0)
    }

    /// Run every `Preset::check_every` ticks. Collect first from start-of-check state (the only write is the teller's own `times_told`), then apply in order,
    /// so a claim moves at most one hop per check.
    pub fn hearing_check(&mut self, tick: u64, world: &World, agents: &[Agent]) {
        let hops = self.collect_hops(world, agents);
        for hop in hops {
            let hearer = &agents[hop.hearer];
            let t1 = matches!(hearer.station, Station::TavernKeeper | Station::Elder);
            // Hops the rules drop whatever the model says skip the brain. `known` never shrinks,
            // so a same-root hop held now is still held when a reply would land.
            let root = self.claims[hop.parent].root;
            let doomed = hop.confidence < MIN_CONFIDENCE
                || self.accuses_hearer(&hop)
                || self.holds(hop.hearer, hop.proposition, root);
            if !self.brain_enabled || !t1 || doomed {
                self.apply_hop(tick, hop);
                continue;
            }

            let id = self.next_request_id;
            self.next_request_id += 1;
            let parent = &self.claims[hop.parent];
            self.outbox.push(HearRequest {
                id,
                tick,
                hearer: Hearer {
                    id: hop.hearer,
                    station: hearer.station,
                    faith: hearer.beliefs.faith,
                    fear: hearer.beliefs.fear,
                    loyalty: hearer.beliefs.loyalty,
                },
                teller: Teller { id: hop.teller, station: agents[hop.teller].station },
                claim: HeardClaim {
                    proposition: format!("{:?}", hop.proposition),
                    confidence: hop.confidence,
                    // A mutation (shifted blame) makes the parent's wording name the wrong agent.
                    wording: parent.text.clone().filter(|_| parent.proposition == hop.proposition).unwrap_or_else(|| hop.proposition.bark()),
                },
            });
            self.parked.push(ParkedHop { id, deadline: tick + BRAIN_TIMEOUT_TICKS, hop, reply: None });
        }
    }

    /// Queue the first reply for a still-pending request. Only tick boundaries change claims.
    #[cfg_attr(not(test), allow(dead_code))] // Called by the live worker integration in ticket 03.
    pub fn ingest_reply(&mut self, reply: HearReply) {
        if let Ok(i) = self.parked.binary_search_by_key(&reply.id, |p| p.id) {
            self.parked[i].reply.get_or_insert(reply);
        }
    }

    pub(crate) fn resolve_hearings(&mut self, tick: u64) {
        // Strict request order: stop at the first hop still waiting, so a fast reply never lands
        // before an earlier slow one. Deadlines grow with id, so the wait is at most one timeout.
        let n = self.parked.iter().take_while(|p| p.reply.is_some() || tick >= p.deadline).count();
        let ready: Vec<_> = self.parked.drain(..n).collect();
        for pending in ready {
            self.apply_hearing(tick, pending.hop, pending.reply);
        }
    }

    /// Phase 1: choose an audience and claim, then compute each hearer's hop.
    /// Count the utterance once, even if every hearer rejects it.
    ///
    /// Draw order per teller (id order): empty `known` or asleep draws nothing; then the speak roll; then
    /// one draw for a single hearer (none when broadcasting); then `pick_claim`; then `mutate`.
    /// Nobody in range ends it before `pick_claim`, so `times_told` isn't bumped.
    fn collect_hops(&mut self, world: &World, agents: &[Agent]) -> Vec<PendingHop> {
        let mut hops = Vec::new();
        for t in 0..agents.len() {
            // Sleepers are skipped before the speak roll, so they draw nothing.
            if self.known[t].is_empty() || agents[t].is_asleep() {
                continue;
            }
            let inf = self.influence(agents, t);
            let p = self.p_speak(agents, t);
            if !self.rng.chance(p) {
                continue;
            }
            let here = agents[t].pos;
            let mut audience: Vec<usize> = (0..agents.len())
                .filter(|&h| h != t && !agents[h].is_asleep() && in_range(world, here, agents[h].pos, HEAR_RANGE))
                .collect();
            if audience.is_empty() {
                continue;
            }
            if inf < BROADCAST_INFLUENCE {
                audience = vec![audience[self.rng.below(audience.len())]];
            }
            let Some(parent) = self.pick_claim(t, inf) else { continue };
            let told = self.known[t].iter_mut().find(|k| k.claim == parent);
            told.expect("teller holds the claim they told").times_told += 1;
            let heard = self.claims[parent].proposition;
            // One roll per tell: everyone at a broadcast hears the same version.
            let proposition = self.mutate(heard, t, world, agents);
            for hearer in audience {
                let confidence = self.hearer_confidence(parent, proposition, inf, agents, hearer);
                hops.push(PendingHop { parent, teller: t, hearer, confidence, proposition });
            }
        }
        hops
    }

    /// Phase 2: apply each hearer's hop. Charge the sighting
    /// penalty once per (teller, hearer, root), accepted or not. Then drop the hop
    /// below `MIN_CONFIDENCE` or when it accuses the hearer. A same-root repeat adds no claim,
    /// but a non-`Hoarder` one queues reduced feedback in `repeats`; otherwise credit corroboration, push the node and add it to the hearer's `known`.
    fn apply_hop(&mut self, tick: u64, hop: PendingHop) {
        self.apply_hearing(tick, hop, None);
    }

    /// The accused rejects the accusation even if a mutation has shifted the blame.
    fn accuses_hearer(&self, hop: &PendingHop) -> bool {
        let root = self.claims[hop.parent].root;
        hop.proposition == Proposition::Hoarder(hop.hearer) || self.claims[root].proposition == Proposition::Hoarder(hop.hearer)
    }

    fn apply_hearing(&mut self, tick: u64, hop: PendingHop, reply: Option<HearReply>) {
        let root = self.claims[hop.parent].root;
        // The claim reached a hearer whose sighting says otherwise. Charged here, before the
        // drops, since the ×0.3 lean usually pushes these hops below MIN_CONFIDENCE.
        if self.contradicts_sighting(hop.hearer, hop.proposition)
            && self.contradicted.insert((hop.teller, hop.hearer, root))
        {
            let t = hop.teller;
            self.earned[t] = (self.earned[t] + SIGHTING_CONTRADICT_PENALTY).max(EARNED_MIN);
        }
        if hop.confidence < MIN_CONFIDENCE || self.accuses_hearer(&hop) || reply.as_ref().is_some_and(|r| !r.believes) {
            return;
        }
        if self.holds(hop.hearer, hop.proposition, root) {
            if !matches!(hop.proposition, Proposition::Hoarder(_)) {
                self.repeats.push((hop.hearer, hop.proposition, hop.confidence * REPEAT_FEEDBACK));
            }
            return;
        }
        // Corroboration: the hearer already holds this proposition, necessarily from another root
        // (same root was rejected above). Credit whoever told them first; nobody if it was a root,
        // and nobody if the first teller is telling again (no corroborating yourself).
        let first = self.known[hop.hearer].iter().find(|k| self.claims[k.claim].proposition == hop.proposition);
        if let Some(t) = first.and_then(|k| self.claims[k.claim].teller).filter(|&t| t != hop.teller) {
            self.earned[t] = (self.earned[t] + CORROBORATION_BONUS).min(EARNED_MAX);
        }

        let will_repeat = reply.as_ref().is_none_or(|r| r.will_repeat);
        let id = self.claims.len();
        self.claims.push(Claim {
            origin: Origin::Hop,
            parent: Some(hop.parent),
            root,
            teller: Some(hop.teller),
            hearer: hop.hearer,
            tick,
            confidence: hop.confidence,
            proposition: hop.proposition,
            text: reply.map(|r| r.rewritten),
        });
        self.known[hop.hearer].push(Known { claim: id, times_told: 0, will_repeat });
    }

    /// `(0.1 + 0.3·fear + 0.2·loneliness) × (2 if at the tavern socializing) × (0.5 + influence)`,
    /// capped at 1.
    fn p_speak(&self, agents: &[Agent], id: usize) -> f32 {
        let a = &agents[id];
        // Only once they're at the gathering spot, not while walking there.
        let social = if matches!(a.doing, Doing::Busy(Action::Socialize, _)) { 2.0 } else { 1.0 };
        let base = 0.1 + 0.3 * a.beliefs.fear + 0.2 * a.needs.loneliness;
        (base * social * (0.5 + self.influence(agents, id))).min(1.0)
    }

    /// Weighted random over `known[teller]` by `confidence / (1 + times_told × (1 − influence))`.
    /// Claims flagged `will_repeat = false` are skipped. One `rng.unit()` draw, none if `known[teller]` is empty;
    /// `None` (after the draw) if every claim is flagged.
    fn pick_claim(&mut self, teller: usize, influence: f32) -> Option<ClaimId> {
        if self.known[teller].is_empty() {
            return None;
        }
        let u = self.rng.unit();
        let mut known = self.known[teller].iter().filter(|k| k.will_repeat);
        let weight = |k: &Known| self.claims[k.claim].confidence / (1.0 + k.times_told as f32 * (1.0 - influence));
        let mut r = u * known.clone().map(weight).sum::<f32>();
        for k in known.clone() {
            r -= weight(k);
            if r < 0.0 {
                return Some(k.claim);
            }
        }
        known.next_back().map(|k| k.claim) // float rounding left r at or just above 0
    }

    /// `teller_conf × HOP_DECAY × trust × lean`, capped at 1. Takes the proposition as heard,
    /// which differs from `claim`'s if it mutated, since lean depends on the detail.
    fn hearer_confidence(
        &self,
        claim: ClaimId,
        proposition: Proposition,
        teller_influence: f32,
        agents: &[Agent],
        hearer: usize,
    ) -> f32 {
        let faith = agents[hearer].beliefs.faith;
        let mut lean = match proposition {
            Proposition::DoomIsReal(true) => 0.5 + faith,
            Proposition::ProphetIsFraud(true) => 1.5 - faith,
            _ => 1.0,
        };
        if self.contradicts_sighting(hearer, proposition) {
            lean *= 0.3;
        }
        let trust = 0.5 + teller_influence;
        (self.claims[claim].confidence * HOP_DECAY * trust * lean).min(1.0)
    }

    /// The hearer saw someone else hoarding and never saw the one this claim names.
    /// Only `Hoarder` has a detail to disagree on.
    fn contradicts_sighting(&self, hearer: usize, proposition: Proposition) -> bool {
        let Proposition::Hoarder(named) = proposition else { return false };
        let mut other = false;
        for k in &self.known[hearer] {
            let c = &self.claims[k.claim];
            if let (Origin::Sighting, Proposition::Hoarder(seen)) = (c.origin, c.proposition) {
                if seen == named {
                    return false;
                }
                other = true;
            }
        }
        other
    }

    /// With `p = 0.05 + 0.15 × teller fear`, swap a `Hoarder(id)` to someone in the teller's sight
    /// (or anyone). Never the teller or the one already accused. Yes/no propositions never change
    /// and draw nothing; a `Hoarder` draws one roll, plus one pick if it mutates.
    fn mutate(&mut self, proposition: Proposition, teller: usize, world: &World, agents: &[Agent]) -> Proposition {
        let Proposition::Hoarder(named) = proposition else { return proposition };
        if !self.rng.chance(0.05 + 0.15 * agents[teller].beliefs.fear) {
            return proposition;
        }
        let other = |i: &usize| *i != teller && *i != named;
        let here = agents[teller].pos;
        let mut pool: Vec<usize> =
            (0..agents.len()).filter(other).filter(|&i| in_range(world, here, agents[i].pos, SIGHT_RANGE)).collect();
        if pool.is_empty() {
            pool = (0..agents.len()).filter(other).collect();
        }
        if pool.is_empty() {
            return proposition;
        }
        Proposition::Hoarder(pool[self.rng.below(pool.len())])
    }

    /// Does `agent` already hold this proposition from this root?
    /// Compares the kind, not the detail: a root mutated to name someone else is still the same
    /// rumor, so a hearer keeps only the first version of it. Yes/no kinds never mutate, so for
    /// them this is the same as comparing the whole proposition.
    fn holds(&self, agent: usize, proposition: Proposition, root: ClaimId) -> bool {
        let kind = std::mem::discriminant(&proposition);
        self.known[agent].iter().any(|k| {
            let c = &self.claims[k.claim];
            std::mem::discriminant(&c.proposition) == kind && c.root == root
        })
    }

    /// Give each agent in sight of a hoarding agent one `Sighting` root at `SIGHTING_CONFIDENCE`,
    /// at most one per proposition, and pay the +0.10 bonus to whoever told them a matching claim.
    /// No penalty here: a sighting that contradicts a claim heard earlier costs nothing, and one
    /// that came first is charged in `apply_hop`, so a disagreement is never charged twice.
    /// The bonus is paid once per teller, however many matching claims they told this watcher.
    /// The mirror case, a matching claim heard after the sighting, pays nothing on purpose: the
    /// hearer learned nothing new, just as a contradicting sighting after the claim costs nothing.
    /// Draws nothing from the rng, so it can't shift the hearing check's draw order.
    pub fn record_sightings(&mut self, tick: u64, world: &World, agents: &[Agent]) {
        for h in 0..agents.len() {
            if !agents[h].is_hoarding() {
                continue;
            }
            let seen = Proposition::Hoarder(h);
            for w in 0..agents.len() {
                if w == h || agents[w].is_asleep() || !in_range(world, agents[h].pos, agents[w].pos, SIGHT_RANGE) {
                    continue;
                }
                let claims = &self.claims;
                let held = self.known[w].iter().map(|k| &claims[k.claim]);
                if held.clone().any(|c| c.origin == Origin::Sighting && c.proposition == seen) {
                    continue;
                }
                // Claim first, sighting second: collect the tellers before writing `earned`.
                // Only hops have a teller, so plants and sightings pay nobody.
                let mut tellers: Vec<usize> = held.filter(|c| c.proposition == seen).filter_map(|c| c.teller).collect();
                tellers.sort_unstable();
                tellers.dedup();
                for t in tellers {
                    self.earned[t] = (self.earned[t] + SIGHTING_MATCH_BONUS).min(EARNED_MAX);
                }
                self.push_root(tick, w, Origin::Sighting, seen, SIGHTING_CONFIDENCE);
            }
        }
    }

    /// Shrink earned influence toward 0 by `EARNED_DRIFT_PER_DAY`. Called once per in-game day.
    /// A plain multiply, not `powf`: `powf` goes through the platform's math library and isn't
    /// bit-identical across OSes, which would break replay (ADR 0003). Multiplying by a factor in 0..1
    /// never crosses 0 or leaves the range, so no clamp.
    pub fn drift_earned(&mut self) {
        for e in &mut self.earned {
            *e *= 1.0 - EARNED_DRIFT_PER_DAY;
        }
    }
}

/// Same room (same building, or both outdoors), within `range` tiles, with no wall between them.
/// Used for both hearing (`HEAR_RANGE`) and sight (`SIGHT_RANGE`).
/// Distance is Chebyshev (a square), matching the grid.
pub fn in_range(world: &World, a: Pos, b: Pos, range: u16) -> bool {
    if a.x.abs_diff(b.x).max(a.y.abs_diff(b.y)) > range {
        return false;
    }
    if !world.same_room(a, b) {
        return false;
    }
    // Bresenham can step through different tiles a→b than b→a, so always walk
    // from the smaller endpoint to keep the answer symmetric.
    let (a, b) = if (a.x, a.y) <= (b.x, b.y) { (a, b) } else { (b, a) };
    // A doorway sees past the wall it sits in: a shallow line out of a door steps onto the wall
    // tile beside it (the jamb) in both Bresenham directions, which would hide most of the doorstep.
    let jamb = |p: Pos| {
        [a, b].iter().any(|&e| world.tile(e) == Tile::Door && e.x.abs_diff(p.x) + e.y.abs_diff(p.y) == 1)
    };
    // Walks from -> to. None: hit a wall that isn't a jamb. Some(true): stepped on a jamb.
    let walk = |from: Pos, to: Pos| -> Option<bool> {
        let (x1, y1) = (to.x as i32, to.y as i32);
        let (mut x, mut y) = (from.x as i32, from.y as i32);
        let (dx, dy) = ((x1 - x).abs(), -(y1 - y).abs());
        let (sx, sy) = ((x1 - x).signum(), (y1 - y).signum());
        let mut err = dx + dy;
        let mut on_jamb = false;
        loop {
            let p = Pos { x: x as u16, y: y as u16 };
            if world.tile(p) == Tile::Wall {
                if !jamb(p) {
                    return None;
                }
                on_jamb = true;
            }
            if x == x1 && y == y1 {
                return Some(on_jamb);
            }
            let e2 = 2 * err;
            if e2 >= dy {
                err += dy;
                x += sx;
            }
            if e2 <= dx {
                err += dx;
                y += sy;
            }
        }
    };
    // Any other wall tile on the line blocks. Rooms are plain rectangles, so this only bites
    // outdoors (a line across a building corner). A line that only got through by skipping a jamb
    // must also clear the reverse walk, or a shallow line past the doorstep would skip the jamb and
    // see through the next wall along.
    match walk(a, b) {
        None => false,
        Some(false) => true,
        Some(true) => walk(b, a).is_some(),
    }
}

/// Apply an accepted claim or qualifying repeat to the hearer's beliefs. Raising scales by the room left (`1 − x`)
/// and lowering by what's there (`x`), so beliefs stay in 0..1 with no clamp.
/// `false` mirrors `true` at half strength: fear spreads faster than calm.
pub fn belief_feedback(agent: &mut Agent, proposition: Proposition, confidence: f32) {
    let c = confidence;
    let b = &mut agent.beliefs;
    match proposition {
        Proposition::DoomIsReal(true) => b.faith += 0.5 * c * (1.0 - b.faith),
        Proposition::DoomIsReal(false) => b.faith -= 0.25 * c * b.faith,
        Proposition::ProphetIsFraud(true) => {
            b.loyalty -= 0.5 * c * b.loyalty;
            b.faith -= 0.25 * c * b.faith;
        }
        Proposition::ProphetIsFraud(false) => {
            b.loyalty += 0.25 * c * (1.0 - b.loyalty);
            b.faith += 0.125 * c * (1.0 - b.faith);
        }
        Proposition::DateMiscalculated(true) => b.faith -= 0.25 * c * b.faith,
        Proposition::DateMiscalculated(false) => b.faith += 0.125 * c * (1.0 - b.faith),
        Proposition::Hoarder(_) => b.fear += 0.05 * c * (1.0 - b.fear),
    }
}

// The design doc's test list.
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn proposition_parses_cli_form() {
        assert_eq!(Proposition::parse("hoarder:7"), Some(Proposition::Hoarder(7)));
        assert_eq!(Proposition::parse("Doom:false"), Some(Proposition::DoomIsReal(false)));
        assert_eq!(Proposition::parse("date:true"), Some(Proposition::DateMiscalculated(true)));
        assert_eq!(Proposition::parse("doom:True"), Some(Proposition::DoomIsReal(true)));
        assert_eq!(Proposition::parse("doom:maybe"), None);
        assert_eq!(Proposition::parse("hoarder:-1"), None);
        assert_eq!(Proposition::parse("fraud"), None);
        assert_eq!(Proposition::parse("omen:true"), None);
    }

    #[test]
    fn same_root_repeats_reinforce_only_non_hoarder_beliefs() {
        use crate::sim::{Preset, Sim};

        let mut sim = Sim::new(42, Preset::Quick, 50);
        for proposition in [Proposition::DoomIsReal(true), Proposition::Hoarder(2)] {
            let parent = sim.rumors.plant(0, 0, proposition, 1.0);
            let hop = |confidence| PendingHop { parent, teller: 0, hearer: 1, confidence, proposition };
            sim.rumors.apply_hop(0, hop(1.0));
            let before = sim.rumors.claims.len();
            sim.agents[1].beliefs.faith = 0.5;
            sim.agents[1].beliefs.fear = 0.5;

            sim.rumors.apply_hop(1, hop(0.05));
            sim.rumors.apply_hop(2, hop(0.5));
            sim.feed_back(before);
            sim.feed_back(before); // A second drain must have no effect.

            assert_eq!(sim.rumors.claims.len(), before);
            let expected = if proposition == Proposition::DoomIsReal(true) { 0.53125 } else { 0.5 };
            assert_eq!(sim.agents[1].beliefs.faith, expected);
            assert_eq!(sim.agents[1].beliefs.fear, 0.5);
        }
    }

    #[test]
    fn belief_feedback_follows_the_formulas() {
        let fresh = || {
            let mut a = Agent::new(0, Pos { x: 0, y: 0 }, &mut Rng::new(1));
            a.beliefs.faith = 0.5;
            a.beliefs.fear = 0.5;
            a.beliefs.loyalty = 0.5;
            a
        };
        let close = |x: f32, want: f32| assert!((x - want).abs() < 1e-6, "{x} != {want}");

        let mut a = fresh();
        belief_feedback(&mut a, Proposition::DoomIsReal(true), 1.0);
        close(a.beliefs.faith, 0.75);

        let mut a = fresh();
        belief_feedback(&mut a, Proposition::DoomIsReal(false), 1.0);
        close(a.beliefs.faith, 0.375);

        let mut a = fresh();
        belief_feedback(&mut a, Proposition::ProphetIsFraud(true), 0.5);
        close(a.beliefs.loyalty, 0.375);
        close(a.beliefs.faith, 0.4375);

        let mut a = fresh();
        belief_feedback(&mut a, Proposition::Hoarder(3), 1.0);
        close(a.beliefs.fear, 0.525);
        close(a.beliefs.faith, 0.5);
    }

    #[test]
    fn plant_makes_a_root_claim() {
        let mut rumors = RumorEngine::new(1, 3);
        let id = rumors.plant(0, 0, Proposition::DoomIsReal(true), 0.9);

        assert_eq!(id, 0);
        let claim = &rumors.claims[id];
        assert_eq!(claim.origin, Origin::Plant);
        assert_eq!(claim.parent, None);
        assert_eq!(claim.root, id);
        assert_eq!(claim.teller, None);
        assert_eq!(claim.hearer, 0);
        assert_eq!(rumors.known[0].len(), 1);
        assert_eq!(rumors.known[0][0].claim, id);
        assert_eq!(rumors.known[0][0].times_told, 0);

        // A second plant gets the next id and its own root, in the other agent's head.
        let second = rumors.plant(5, 2, Proposition::Hoarder(1), 0.5);
        assert_eq!(second, 1);
        assert_eq!(rumors.claims[second].root, second);
        assert_eq!(rumors.claims[second].hearer, 2);
        assert_eq!(rumors.known[2][0].claim, second);
        assert_eq!(rumors.known[0].len(), 1);
    }

    #[test]
    fn influence_formula_and_clamp() {
        let mut rumors = RumorEngine::new(1, 1);
        let mut agents = vec![Agent::new(0, Pos { x: 0, y: 0 }, &mut Rng::new(1))];
        let mut check = |station, fear, loyalty, earned, want: f32| {
            agents[0].station = station;
            agents[0].beliefs.fear = fear;
            agents[0].beliefs.loyalty = loyalty;
            rumors.earned[0] = earned;
            let got = rumors.influence(&agents, 0);
            assert!((got - want).abs() < 1e-6, "{station:?}: got {got}, want {want}");
        };
        check(Station::Townsfolk, 0.5, 0.0, 0.0, 0.3);
        check(Station::Townsfolk, 0.9, 0.0, 0.0, 0.34); // fear coefficient and sign, unclamped
        check(Station::Elder, 0.0, 0.0, 0.1, 0.55); // earned is added, unclamped
        check(Station::Prophet, 0.0, 1.0, 0.3, 1.0); // 1.2 clamps down
        check(Station::Beggar, 0.0, 0.0, -0.2, 0.0); // -0.15 clamps up
        check(Station::Priest, 1.0, 0.0, 0.0, 0.5); // loyalty term, not fear
    }

    #[test]
    fn earned_drifts_ten_percent_a_day() {
        let mut r = RumorEngine::new(1, 3);
        r.earned = vec![0.3, -0.2, 0.0];
        r.drift_earned();
        for (got, want) in r.earned.iter().zip([0.27, -0.18, 0.0]) {
            assert!((got - want).abs() < 1e-6, "got {got}, want {want}");
        }
    }

    /// `n` townsfolk at fear 0.5, so each has influence exactly 0.3 (trust 0.8).
    fn town(n: usize) -> (RumorEngine, Vec<Agent>) {
        let mut rng = Rng::new(7);
        let agents = (0..n)
            .map(|_| {
                let mut a = Agent::new(0, Pos { x: 0, y: 0 }, &mut rng);
                a.beliefs.fear = 0.5;
                a
            })
            .collect();
        (RumorEngine::new(1, n), agents)
    }

    /// One unmutated hop of the claim `teller` holds last, computed the way the collect phase will.
    fn tell(r: &mut RumorEngine, agents: &[Agent], teller: usize, hearer: usize) {
        let parent = r.known[teller].last().expect("teller knows something").claim;
        let proposition = r.claims[parent].proposition;
        let confidence = r.hearer_confidence(parent, proposition, r.influence(agents, teller), agents, hearer);
        r.apply_hop(0, PendingHop { parent, teller, hearer, confidence, proposition });
    }

    const PER_HOP: f32 = HOP_DECAY * 0.8; // trust 0.8, lean 1

    #[test]
    fn decay_chain_exact_per_hop() {
        // A yes/no proposition with lean 1.0: never mutates, so the chain is pure decay.
        let (mut r, agents) = town(4);
        let root = r.plant(0, 0, Proposition::DateMiscalculated(true), 1.0);
        for i in 0..3 {
            tell(&mut r, &agents, i, i + 1);
        }
        let mut want = 1.0;
        for (id, c) in r.claims.iter().enumerate().skip(1) {
            want *= PER_HOP;
            assert!((c.confidence - want).abs() < 1e-6, "hop {id}: got {}, want {want}", c.confidence);
            assert_eq!((c.origin, c.parent, c.root), (Origin::Hop, Some(id - 1), root));
            assert_eq!((c.teller, c.hearer), (Some(id - 1), id));
        }
    }

    #[test]
    fn lean_and_cap() {
        let (mut r, mut agents) = town(2);
        agents[1].beliefs.faith = 0.2;
        let doom = r.plant(0, 0, Proposition::DoomIsReal(true), 1.0);
        let got = r.hearer_confidence(doom, Proposition::DoomIsReal(true), 0.3, &agents, 1);
        assert!((got - PER_HOP * 0.7).abs() < 1e-6, "doom lean 0.5 + faith: {got}");
        let fraud = r.plant(0, 0, Proposition::ProphetIsFraud(true), 1.0);
        let got = r.hearer_confidence(fraud, Proposition::ProphetIsFraud(true), 0.3, &agents, 1);
        assert!((got - PER_HOP * 1.3).abs() < 1e-6, "fraud lean 1.5 - faith: {got}");
        // Trust 1.5 and lean 1.3 push it past 1.
        assert_eq!(r.hearer_confidence(fraud, Proposition::ProphetIsFraud(true), 1.0, &agents, 1), 1.0);
    }

    #[test]
    fn contradicting_sighting_cuts_lean_and_costs_teller() {
        let (mut r, agents) = town(10);
        // No sightings exist until Action::Hoard, so fake one: agent 1 saw agent 5 hoarding.
        r.claims.push(Claim {
            origin: Origin::Sighting,
            parent: None,
            root: 0,
            teller: None,
            hearer: 1,
            tick: 0,
            confidence: SIGHTING_CONFIDENCE,
            text: None,
            proposition: Proposition::Hoarder(5),
        });
        r.known[1].push(Known { claim: 0, times_told: 0, will_repeat: true });
        r.plant(0, 0, Proposition::Hoarder(9), 1.0);
        tell(&mut r, &agents, 0, 1);
        assert!((r.claims[2].confidence - PER_HOP * 0.3).abs() < 1e-6);
        assert!((r.earned[0] - SIGHTING_CONTRADICT_PENALTY).abs() < 1e-6);

        // A weak claim drops below the cutoff but still costs the teller.
        r.plant(0, 0, Proposition::Hoarder(8), 0.3);
        tell(&mut r, &agents, 0, 1);
        assert_eq!(r.claims.len(), 4, "0.3 × 0.68 × 0.3 < 0.1: dropped");
        assert!((r.earned[0] - 2.0 * SIGHTING_CONTRADICT_PENALTY).abs() < 1e-6);
    }

    #[test]
    fn contradict_penalty_once_per_teller_hearer_and_root() {
        let (mut r, agents) = town(10);
        for hearer in [1, 2, 4] {
            let claim = r.claims.len();
            r.claims.push(Claim {
                origin: Origin::Sighting,
                parent: None,
                root: claim,
                teller: None,
                hearer,
                tick: 0,
                confidence: SIGHTING_CONFIDENCE,
                text: None,
                proposition: Proposition::Hoarder(5),
            });
            r.known[hearer].push(Known { claim, times_told: 0, will_repeat: true });
        }
        // Even a hop dropped below MIN_CONFIDENCE costs once per hearer.
        r.plant(0, 0, Proposition::Hoarder(9), 0.3);
        tell(&mut r, &agents, 0, 1);
        assert_eq!(r.earned[0], SIGHTING_CONTRADICT_PENALTY);
        tell(&mut r, &agents, 0, 1);
        assert_eq!(r.earned[0], SIGHTING_CONTRADICT_PENALTY);
        tell(&mut r, &agents, 0, 2);
        assert_eq!(r.earned[0], 2.0 * SIGHTING_CONTRADICT_PENALTY);

        // A different teller of the same root to the same hearer is charged too.
        let root = r.known[0][0].claim;
        r.known[3].push(Known { claim: root, times_told: 0, will_repeat: true });
        tell(&mut r, &agents, 3, 1);
        assert_eq!(r.earned[3], SIGHTING_CONTRADICT_PENALTY);

        // A matching hop doesn't use up the charge; two contradicting mutations still cost once.
        r.earned[0] = 0.0;
        let hop = |proposition| PendingHop { parent: root, teller: 0, hearer: 4, confidence: 0.5, proposition };
        r.apply_hop(0, hop(Proposition::Hoarder(5)));
        assert_eq!(r.earned[0], 0.0);
        r.apply_hop(0, hop(Proposition::Hoarder(9)));
        assert_eq!(r.earned[0], SIGHTING_CONTRADICT_PENALTY);
        r.apply_hop(0, hop(Proposition::Hoarder(8)));
        assert_eq!(r.earned[0], SIGHTING_CONTRADICT_PENALTY);
    }

    #[test]
    fn one_version_per_root_and_never_self() {
        let (mut r, _) = town(5);
        let root = r.plant(0, 0, Proposition::Hoarder(1), 1.0);
        let hop = |parent, hearer, proposition| PendingHop { parent, teller: 0, hearer, confidence: 0.5, proposition };

        // Two mutations of one root reach agent 4: only the first is kept.
        r.apply_hop(0, hop(root, 4, Proposition::Hoarder(2)));
        r.apply_hop(0, hop(root, 4, Proposition::Hoarder(3)));
        assert_eq!(r.known[4].len(), 1);
        assert_eq!(r.claims[r.known[4][0].claim].proposition, Proposition::Hoarder(2));

        // A different root naming someone else is a separate rumor: kept.
        let other = r.plant(0, 0, Proposition::Hoarder(3), 1.0);
        r.apply_hop(0, hop(other, 4, Proposition::Hoarder(3)));
        assert_eq!(r.known[4].len(), 2);

        // The accused never takes the claim about themselves.
        r.apply_hop(0, hop(root, 1, Proposition::Hoarder(1)));
        assert!(r.known[1].is_empty());
    }

    #[test]
    fn accused_rejects_mutation_that_shifts_blame() {
        let (mut r, _) = town(3);
        let root = r.plant(0, 0, Proposition::Hoarder(1), 1.0);
        r.apply_hop(0, PendingHop {
            parent: root,
            teller: 0,
            hearer: 1,
            confidence: 0.5,
            proposition: Proposition::Hoarder(2),
        });
        assert!(r.known[1].is_empty());
    }

    #[test]
    fn matching_sighting_cancels_contradiction() {
        let (mut r, _) = town(2);
        for seen in [5, 9] {
            let id = r.claims.len();
            r.claims.push(Claim {
                origin: Origin::Sighting,
                parent: None,
                root: id,
                teller: None,
                hearer: 1,
                tick: 0,
                confidence: SIGHTING_CONFIDENCE,
                text: None,
                proposition: Proposition::Hoarder(seen),
            });
            r.known[1].push(Known { claim: id, times_told: 0, will_repeat: true });
        }
        assert!(!r.contradicts_sighting(1, Proposition::Hoarder(9)), "saw 9 too");
        assert!(r.contradicts_sighting(1, Proposition::Hoarder(3)));
        assert!(!r.contradicts_sighting(0, Proposition::Hoarder(3)), "no sightings at all");
    }

    #[test]
    fn chain_stops_below_cutoff() {
        // 0.68^n first drops below 0.1 at n = 6, so hops 1..=5 land and the 6th is dropped.
        let (mut r, agents) = town(7);
        r.plant(0, 0, Proposition::DateMiscalculated(true), 1.0);
        for i in 0..6 {
            tell(&mut r, &agents, i, i + 1);
        }
        assert_eq!(r.claims.len(), 6);
        assert!(r.claims.iter().all(|c| c.confidence >= MIN_CONFIDENCE));
        assert!(r.known[6].is_empty());
    }

    #[test]
    fn same_root_round_trip_adds_nothing() {
        let (mut r, agents) = town(2);
        r.plant(0, 0, Proposition::DateMiscalculated(true), 1.0);
        tell(&mut r, &agents, 0, 1);
        tell(&mut r, &agents, 1, 0);
        assert_eq!(r.claims.len(), 2);
        assert_eq!(r.known[0].len(), 1);
    }

    #[test]
    fn corroboration_credits_first_teller() {
        let p = Proposition::DateMiscalculated(true);
        let (mut r, agents) = town(4);
        r.plant(0, 0, p, 1.0);
        r.plant(0, 2, p, 1.0);
        r.earned[0] = 0.28;
        tell(&mut r, &agents, 0, 1); // agent 1's first: from 0
        tell(&mut r, &agents, 2, 1); // same proposition, other root: kept, and 0 gets credit
        assert_eq!(r.known[1].len(), 2);
        assert_eq!(r.earned[0], EARNED_MAX, "0.28 + 0.05 clamps to 0.3");
        assert_eq!(r.earned[2], 0.0);

        // Agent 3 first got it as a plant, so a second root credits nobody.
        r.plant(0, 3, p, 1.0);
        tell(&mut r, &agents, 2, 3);
        assert_eq!(r.known[3].len(), 2);
        assert_eq!(r.earned[2], 0.0);
        assert_eq!(r.earned[0], EARNED_MAX);
    }

    #[test]
    fn no_corroborating_yourself() {
        let p = Proposition::DateMiscalculated(true);
        let (mut r, agents) = town(2);
        r.plant(0, 0, p, 1.0);
        tell(&mut r, &agents, 0, 1);
        r.plant(0, 0, p, 1.0); // a second root, also in agent 0's head
        tell(&mut r, &agents, 0, 1);
        assert_eq!(r.known[1].len(), 2);
        assert_eq!(r.earned[0], 0.0);
    }

    /// Fear 1, loneliness 1, `Busy(Socialize)`: speak base 0.6 × 2, so any influence ≥ 1/3 speaks
    /// for sure. A townsfolk lands at 0.35. `p_speak` checks only the action, not the position, so
    /// the tests can stand anywhere.
    fn force_speech(a: &mut Agent) {
        a.beliefs.fear = 1.0;
        a.needs.loneliness = 1.0;
        a.doing = Doing::Busy(Action::Socialize, 5);
    }

    /// Outdoor grass north of the first homes, clear in a straight line along y = 17.
    fn row(x: u16) -> Pos {
        Pos { x, y: 17 }
    }

    #[test]
    fn mutation_rate_and_ancestry() {
        let world = World::town();
        let (mut r, mut agents) = town(5);
        // 0 tells, accusing 1. 2 and 3 are in sight of 0; 4 is 10 tiles away.
        for (a, x) in agents.iter_mut().zip([4, 5, 6, 8, 14]) {
            a.pos = row(x);
        }
        assert!(!in_range(&world, row(4), row(14), SIGHT_RANGE));
        agents[0].beliefs.fear = 1.0;

        let n = 10_000;
        let mut swapped = 0;
        for _ in 0..n {
            match r.mutate(Proposition::Hoarder(1), 0, &world, &agents) {
                Proposition::Hoarder(1) => {}
                Proposition::Hoarder(to) => {
                    assert!(to == 2 || to == 3, "only agents in sight, never the teller: {to}");
                    swapped += 1;
                }
                p => panic!("changed kind: {p:?}"),
            }
            assert_eq!(r.mutate(Proposition::DoomIsReal(true), 0, &world, &agents), Proposition::DoomIsReal(true));
        }
        let rate = swapped as f32 / n as f32;
        assert!((rate - 0.20).abs() < 0.02, "fear 1 should mutate about 20%: {rate}");

        // Nobody in sight: fall back to anyone but the teller and the accused.
        agents[2].pos = row(20);
        agents[3].pos = row(22);
        let mut swapped = 0;
        for _ in 0..200 {
            match r.mutate(Proposition::Hoarder(1), 0, &world, &agents) {
                Proposition::Hoarder(1) => {}
                Proposition::Hoarder(to) => {
                    assert!((2..=4).contains(&to), "fallback picked the teller: {to}");
                    swapped += 1;
                }
                p => panic!("changed kind: {p:?}"),
            }
        }
        assert!(swapped > 0, "fallback never swapped");

        // Ancestry: run real checks until a mutated hop lands; it keeps parent and root.
        // The hearer must be distinct from the teller and both accused agents.
        let (mut r, mut agents) = town(4);
        for (a, x) in agents.iter_mut().zip([4, 5, 6, 7]) {
            a.pos = row(x);
        }
        force_speech(&mut agents[0]);
        // Each hearer keeps only the first version per root, so give each check a fresh root.
        for tick in 0..200 {
            r.plant(tick, 0, Proposition::Hoarder(1), 1.0);
            r.hearing_check(tick, &world, &agents);
        }
        let hops: Vec<_> = r.claims.iter().filter(|c| c.origin == Origin::Hop).collect();
        assert!(hops.iter().any(|c| c.proposition != Proposition::Hoarder(1)), "no mutation in 200 checks");
        for c in hops {
            assert_eq!(r.claims[c.root].proposition, Proposition::Hoarder(1));
            // The parent is exactly the claim the teller held: an earlier node, same root, in the teller's head.
            let parent = c.parent.expect("a hop has a parent");
            assert_eq!(r.claims[parent].hearer, c.teller.expect("a hop has a teller"));
            assert_eq!(r.claims[parent].root, c.root);
            assert!(r.known[r.claims[parent].hearer].iter().any(|k| k.claim == parent));
        }
    }

    #[test]
    fn walls_block_hearing_and_sight() {
        // First home: rect x 2..=6, y 18..=21, top wall at y = 18.
        let world = World::town();
        let p = |x, y| Pos { x, y };

        // Home floor vs grass just outside, 2 tiles apart through the top wall.
        for range in [HEAR_RANGE, SIGHT_RANGE] {
            assert!(!in_range(&world, p(4, 19), p(4, 17), range));
        }
        // Control: two outdoor tiles 2 apart with nothing between.
        assert!(in_range(&world, p(4, 17), p(6, 17), HEAR_RANGE));
        // Both outdoors, so only the wall check decides. Each pair both ways round.
        // The line cuts the home's top-left corner (2, 18): blocked.
        assert!(!in_range(&world, p(1, 19), p(3, 17), SIGHT_RANGE));
        assert!(!in_range(&world, p(3, 17), p(1, 19), SIGHT_RANGE));
        // Grazes the corner; Bresenham's tie-break differs by direction, the answer must not.
        assert!(in_range(&world, p(1, 18), p(3, 17), SIGHT_RANGE));
        assert!(in_range(&world, p(3, 17), p(1, 18), SIGHT_RANGE));

        // Home 0's door (4, 21) is in both rooms; floor and street are not.
        assert!(in_range(&world, p(4, 21), p(4, 22), HEAR_RANGE));
        assert!(in_range(&world, p(4, 22), p(4, 21), HEAR_RANGE));
        assert!(in_range(&world, p(4, 21), p(4, 20), HEAR_RANGE));
        assert!(!in_range(&world, p(4, 20), p(4, 22), HEAR_RANGE));
        // Clear line, but 4 tiles apart.
        assert!(!in_range(&world, p(4, 17), p(8, 17), HEAR_RANGE));

        // End to end, with both outdoors and 2 tiles apart across home 0's corner, so `same_room` passes
        // and only the wall on the line can stop it. A sure speaker: no hop, no sighting.
        let (mut r, mut agents) = town(2);
        agents[0].pos = p(1, 19);
        agents[1].pos = p(3, 17);
        assert!(world.same_room(agents[0].pos, agents[1].pos));
        force_speech(&mut agents[0]);
        r.plant(0, 0, Proposition::DateMiscalculated(true), 1.0);
        for _ in 0..20 {
            assert!(r.collect_hops(&world, &agents).is_empty());
        }
        assert_eq!(r.known[0][0].times_told, 0, "nobody heard it");

        let mut r = RumorEngine::new(1, 2);
        agents[0].doing = Doing::Busy(Action::Hoard, 5);
        r.record_sightings(0, &world, &agents);
        assert!(r.known[1].is_empty(), "walls block sight");
    }

    #[test]
    fn every_door_sees_its_doorstep() {
        // Hoard and CarryHome still stop on doors, and agents pass through them. A doorway must
        // reach every outdoor tile in front of it within hearing range. Bresenham one way clipped
        // the wall beside the door at offsets like (-2, ±1) and (3, ±1).
        let world = World::town();
        for b in &world.buildings {
            let d = b.door;
            // Outside is whichever side of the door isn't in the building. Check every outdoor tile in
            // front of the door and every floor tile behind it; tiles beside the building are rightly hidden.
            let out: i32 = if world.room_of(Pos { x: d.x, y: d.y + 1 }).is_none() { 1 } else { -1 };
            for dy in (1..=HEAR_RANGE as i32).flat_map(|k| [k, -k]) {
                for dx in -(HEAR_RANGE as i32)..=HEAR_RANGE as i32 {
                    let t = Pos { x: (d.x as i32 + dx) as u16, y: (d.y as i32 + dy) as u16 };
                    let want = if dy.signum() == out { world.room_of(t).is_none() } else { world.tile(t) == Tile::Floor };
                    if want {
                        assert!(in_range(&world, d, t, HEAR_RANGE), "{:?} door {d:?} can't reach {t:?}", b.kind);
                    }
                }
            }
        }
        // One tile past the doorstep, a shallow line skips the jamb and would cross the next wall
        // along (tavern (42,26), home corner (6,21)). Sight range reaches it; the wall must still block.
        for (d, t) in [(Pos { x: 40, y: 26 }, Pos { x: 44, y: 25 }), (Pos { x: 4, y: 21 }, Pos { x: 8, y: 22 })] {
            assert!(!in_range(&world, d, t, SIGHT_RANGE), "{d:?} sees {t:?} through a wall");
            assert!(!in_range(&world, t, d, SIGHT_RANGE), "{t:?} sees {d:?} through a wall");
        }
    }

    fn broadcast_to_t1(proposition: Proposition) -> crate::sim::Sim {
        use crate::sim::{Preset, Sim};

        let mut sim = Sim::new(42, Preset::Quick, 4);
        let stations = [Station::Prophet, Station::Elder, Station::TavernKeeper, Station::Priest];
        for (agent, station) in sim.agents.iter_mut().zip(stations) {
            agent.pos = row(6);
            agent.station = station;
            agent.beliefs.faith = 0.5;
        }
        force_speech(&mut sim.agents[0]);
        sim.rumors.brain_enabled = true;
        sim.plant(0, proposition, 1.0);
        sim.rumors.hearing_check(0, &sim.world, &sim.agents);
        sim
    }

    fn reply(id: u64) -> HearReply {
        HearReply { id, believes: true, will_repeat: true, rewritten: format!("heard {id}") }
    }

    #[test]
    fn only_t1_waits_for_a_reply_and_feedback() {
        let p = Proposition::DoomIsReal(true);
        let mut sim = broadcast_to_t1(p);
        assert_eq!(sim.rumors.outbox.len(), 2);
        assert_eq!(sim.rumors.claims.len(), 2);
        assert_eq!(sim.rumors.claims[1].hearer, 3);
        let request = sim.rumors.outbox.remove(0);
        let wire = serde_json::to_value(&request).unwrap();
        assert_eq!(wire["hearer"]["station"], "Elder");
        assert_eq!(wire["teller"]["station"], "Prophet");
        assert_eq!(wire["claim"]["proposition"], "DoomIsReal(true)");
        assert_eq!(wire["claim"]["wording"], p.bark());
        sim.rumors.ingest_reply(reply(request.id));
        assert!(sim.rumors.known[1].is_empty());
        assert_eq!(sim.agents[1].beliefs.faith, 0.5);
        sim.tick();
        let c = &sim.rumors.claims[2];
        assert_eq!((c.tick, c.hearer, c.confidence), (1, 1, request.claim.confidence));
        assert_eq!(c.text.as_deref(), Some("heard 0"));
        assert!(sim.agents[1].beliefs.faith > 0.5);
        assert!(sim.rumors.known[2].is_empty());
    }

    #[test]
    fn disbelief_still_charges_a_contradiction() {
        let mut sim = broadcast_to_t1(Proposition::Hoarder(3));
        let r = &mut sim.rumors;
        let seen = if r.parked[0].hop.proposition == Proposition::Hoarder(2) { 3 } else { 2 };
        r.push_root(0, 1, Origin::Sighting, Proposition::Hoarder(seen), SIGHTING_CONFIDENCE);
        let before = r.claims.len();
        r.ingest_reply(HearReply { believes: false, ..reply(0) });
        r.resolve_hearings(1);
        assert_eq!(r.claims.len(), before);
        assert_eq!(r.earned[0], SIGHTING_CONTRADICT_PENALTY);
    }

    #[test]
    fn private_claim_is_never_picked() {
        let mut sim = broadcast_to_t1(Proposition::DoomIsReal(true));
        let r = &mut sim.rumors;
        r.ingest_reply(HearReply { will_repeat: false, ..reply(0) });
        r.resolve_hearings(1);
        assert_eq!(r.known[1].len(), 1);
        assert_eq!(r.pick_claim(1, 0.5), None);
        let other = r.plant(1, 1, Proposition::DoomIsReal(false), 0.0);
        assert_eq!(r.pick_claim(1, 0.5), Some(other));
    }

    #[test]
    fn timeout_applies_plain_hop_at_deadline() {
        let mut sim = broadcast_to_t1(Proposition::DoomIsReal(true));
        let r = &mut sim.rumors;
        let mut immediate = RumorEngine::new(42, 4);
        immediate.plant(0, 0, Proposition::DoomIsReal(true), 1.0);
        immediate.apply_hop(BRAIN_TIMEOUT_TICKS, r.parked[0].hop.clone());
        r.resolve_hearings(BRAIN_TIMEOUT_TICKS - 1);
        assert!(r.known[1].is_empty());
        r.resolve_hearings(BRAIN_TIMEOUT_TICKS);
        assert_eq!(serde_json::to_value(&r.claims[2]).unwrap(), serde_json::to_value(&immediate.claims[1]).unwrap());
        assert!(r.known[1][0].will_repeat);
    }

    #[test]
    fn late_reply_cannot_repeat_or_rewrite_a_timeout() {
        let mut sim = broadcast_to_t1(Proposition::DoomIsReal(true));
        let r = &mut sim.rumors;
        r.resolve_hearings(BRAIN_TIMEOUT_TICKS);
        r.ingest_reply(reply(0));
        r.resolve_hearings(BRAIN_TIMEOUT_TICKS + 1);
        assert_eq!(r.claims.len(), 4);
        assert!(r.claims[2].text.is_none());
        assert!(r.repeats.is_empty());
    }

    #[test]
    fn a_fast_reply_waits_for_an_earlier_slow_one() {
        let mut sim = broadcast_to_t1(Proposition::DoomIsReal(true));
        let r = &mut sim.rumors;
        r.ingest_reply(reply(1));
        r.resolve_hearings(1);
        assert_eq!(r.claims.len(), 2, "request 1 must not land before request 0");
        r.ingest_reply(reply(0));
        r.resolve_hearings(2);
        assert_eq!(r.claims[2].text.as_deref(), Some("heard 0"));
        assert_eq!(r.claims[3].text.as_deref(), Some("heard 1"));
    }

    #[test]
    fn a_hop_the_rules_drop_skips_the_brain() {
        // The root accuses the Elder (agent 1): their hop is dropped whatever the model says.
        let sim = broadcast_to_t1(Proposition::Hoarder(1));
        assert!(sim.rumors.outbox.iter().all(|q| q.hearer.id != 1));
        assert!(sim.rumors.known[1].is_empty());
    }

    #[test]
    fn replies_apply_in_request_order() {
        let mut sim = broadcast_to_t1(Proposition::DoomIsReal(true));
        sim.rumors.ingest_reply(reply(1));
        sim.rumors.ingest_reply(reply(0));
        sim.tick();
        assert_eq!(sim.rumors.claims[2].text.as_deref(), Some("heard 0"));
        assert_eq!(sim.rumors.claims[3].text.as_deref(), Some("heard 1"));
    }

    #[test]
    fn broadcast_vs_single_hearer() {
        let world = World::town();
        let p = Proposition::DateMiscalculated(true);
        // 0 tells; 1..=3 within 3 tiles; 4 is 4 tiles away.
        let setup = |station| {
            let (mut r, mut agents) = town(5);
            for (a, x) in agents.iter_mut().zip([6, 3, 7, 9, 10]) {
                a.pos = row(x);
            }
            force_speech(&mut agents[0]);
            agents[0].station = station;
            agents[0].beliefs.loyalty = 0.5;
            r.plant(0, 0, p, 1.0);
            (r, agents)
        };

        let (mut r, agents) = setup(Station::Prophet);
        assert!((r.influence(&agents, 0) - 0.8).abs() < 1e-6);
        r.hearing_check(1, &world, &agents);
        assert_eq!(r.known[0][0].times_told, 1);
        let heard: Vec<_> = (1..5).filter(|&id| !r.known[id].is_empty()).collect();
        assert_eq!(heard, [1, 2, 3], "broadcast reaches everyone in range, not 4");

        // All three hearers already know the root on the second telling.
        r.hearing_check(2, &world, &agents);
        assert_eq!(r.known[0][0].times_told, 2);
        assert!(r.known[1..=3].iter().all(|known| known.len() == 1));

        let (mut r, agents) = setup(Station::Prophet);
        r.claims[0].confidence = 0.01;
        r.hearing_check(1, &world, &agents);
        assert_eq!(r.claims.len(), 1, "all hops dropped");
        assert_eq!(r.known[0][0].times_told, 1);

        // Fear 0.5 makes it exactly the doc's 0.3. Speaking is no longer certain, so count checks that spoke.
        let (mut r, mut agents) = setup(Station::Townsfolk);
        agents[0].beliefs.fear = 0.5;
        assert!((r.influence(&agents, 0) - 0.3).abs() < 1e-6);
        let mut spoke = 0;
        for _ in 0..100 {
            let hops = r.collect_hops(&world, &agents);
            assert!(hops.len() <= 1, "one hearer below BROADCAST_INFLUENCE: {}", hops.len());
            if let [h] = &hops[..] {
                assert!((1..=3).contains(&h.hearer));
                spoke += 1;
            }
        }
        assert!(spoke > 0, "never spoke in 100 checks");
    }

    #[test]
    fn one_sighting_per_watcher() {
        let world = World::town();
        // 0 hoards; 1 watches from 2 tiles; 2 is 10 tiles off, out of sight.
        let (mut r, mut agents) = town(3);
        for (a, x) in agents.iter_mut().zip([4, 6, 14]) {
            a.pos = row(x);
        }

        // Walking to the market looks like going to eat: nothing seen.
        agents[0].doing = Doing::Walking(Action::Hoard, vec![row(3)]);
        r.record_sightings(0, &world, &agents);
        assert!(r.known[1].is_empty());

        // Grabbing at the market, then carrying home: seen once, however long 1 watches.
        agents[0].doing = Doing::Busy(Action::Hoard, 5);
        for tick in 1..=5 {
            r.record_sightings(tick, &world, &agents);
        }
        agents[0].doing = Doing::Walking(Action::CarryHome, vec![row(3)]);
        r.record_sightings(6, &world, &agents);

        assert_eq!(r.known[1].len(), 1, "one sighting per proposition");
        let c = &r.claims[r.known[1][0].claim];
        assert_eq!((c.origin, c.proposition, c.teller), (Origin::Sighting, Proposition::Hoarder(0), None));
        assert_eq!((c.root, c.tick, c.confidence), (r.known[1][0].claim, 1, SIGHTING_CONFIDENCE));
        assert!(r.known[0].is_empty(), "the hoarder doesn't sight themselves");
        assert!(r.known[2].is_empty(), "out of sight");
    }

    #[test]
    fn sleepers_dont_hear_see_or_speak() {
        let world = World::town();
        let (mut r, mut agents) = town(3);
        for (a, x) in agents.iter_mut().zip([4, 5, 6]) {
            a.pos = row(x);
        }

        // 0 hoards in plain sight of 1 (asleep) and 2 (walking home to bed, still awake).
        agents[0].doing = Doing::Busy(Action::Hoard, 5);
        agents[1].doing = Doing::Busy(Action::Sleep, 5);
        agents[2].doing = Doing::Walking(Action::Sleep, vec![row(7)]);
        r.record_sightings(0, &world, &agents);
        assert!(r.known[1].is_empty(), "a sleeper sees nothing");
        assert_eq!(r.known[2].len(), 1, "the walk home is awake");

        // A sure speaker with only a sleeper in range tells nobody.
        force_speech(&mut agents[2]);
        agents[0].pos = row(20);
        let before = r.claims.len();
        r.hearing_check(1, &world, &agents);
        assert_eq!(r.claims.len(), before, "a sleeper hears nothing");

        // A sleeper with a claim never speaks, even with a listener right next to it.
        // Awake, fear 1 and loneliness 1 speak about half the time, so 50 checks would catch it.
        agents[1].beliefs.fear = 1.0;
        agents[1].needs.loneliness = 1.0;
        r.plant(1, 1, Proposition::DoomIsReal(true), 1.0);
        agents[2].doing = Doing::Idle;
        for tick in 2..52 {
            r.hearing_check(tick, &world, &agents);
        }
        assert!(r.claims.iter().all(|c| c.teller != Some(1)), "a sleeper says nothing");
    }

    #[test]
    fn sighting_pays_matching_teller_only() {
        let world = World::town();
        // 0 tells 1 a claim; then 1 watches 2 hoarding from 2 tiles. 0 stands off out of sight.
        let setup = |accused| {
            let (mut r, mut agents) = town(4);
            for (a, x) in agents.iter_mut().zip([14, 6, 4, 14]) {
                a.pos = row(x);
            }
            agents[2].doing = Doing::Busy(Action::Hoard, 5);
            r.plant(0, 0, Proposition::Hoarder(accused), 1.0);
            tell(&mut r, &agents, 0, 1);
            r.record_sightings(1, &world, &agents);
            r
        };

        // The claim named 2 and 1 saw 2: claim first, sighting second pays 0.
        let r = setup(2);
        assert!((r.earned[0] - SIGHTING_MATCH_BONUS).abs() < 1e-6);

        // The claim named 3 but 1 saw 2: a sighting after the claim costs nothing.
        let r = setup(3);
        assert_eq!(r.earned[0], 0.0);
        assert_eq!(r.known[1].len(), 2, "the hop and the sighting");

        // Two roots of the same accusation from one teller still pay that teller once.
        let (mut r, mut agents) = town(4);
        for (a, x) in agents.iter_mut().zip([14, 6, 4, 14]) {
            a.pos = row(x);
        }
        agents[2].doing = Doing::Busy(Action::Hoard, 5);
        for _ in 0..2 {
            r.plant(0, 0, Proposition::Hoarder(2), 1.0);
            tell(&mut r, &agents, 0, 1);
        }
        assert_eq!(r.known[1].len(), 2, "both roots kept");
        r.record_sightings(1, &world, &agents);
        assert!((r.earned[0] - SIGHTING_MATCH_BONUS).abs() < 1e-6);
    }
}
