//! Invariant checker from the Phase 1–3 audit, trimmed to a test. It runs whole seeded games and
//! checks every rule the sim promises, so a tuning change can't quietly break one.
use std::mem::discriminant;

use crate::agent::Doing;
use crate::rumor::{Origin, Proposition, EARNED_MAX, EARNED_MIN, MIN_CONFIDENCE};
use crate::sim::{Preset, Sim};

const N: usize = 50;

fn unit(x: f32) -> bool {
    x.is_finite() && (0.0..=1.0).contains(&x)
}

/// Panics, naming the tick and agent or claim, on the first broken invariant.
fn check(sim: &Sim) {
    let t = sim.tick;
    let n = sim.agents.len();
    for (i, a) in sim.agents.iter().enumerate() {
        let (b, nd) = (&a.beliefs, &a.needs);
        for (name, v) in [
            ("faith", b.faith),
            ("fear", b.fear),
            ("loyalty", b.loyalty),
            ("hunger", nd.hunger),
            ("fatigue", nd.fatigue),
            ("loneliness", nd.loneliness),
        ] {
            assert!(unit(v), "tick {t} agent {i} {name}={v}");
        }
        assert!(sim.world.tile(a.pos).walkable(), "tick {t} agent {i} on a wall at {:?}", a.pos);
        if let Doing::Walking(_, path) = &a.doing {
            assert!(path.iter().all(|&p| sim.world.tile(p).walkable()), "tick {t} agent {i} path through a wall");
        }
        let e = sim.rumors.earned[i];
        assert!(e.is_finite() && (EARNED_MIN..=EARNED_MAX).contains(&e), "tick {t} agent {i} earned {e}");
    }

    let claims = &sim.rumors.claims;
    let mut per_agent = vec![0usize; n];
    let mut prev_tick = 0;
    for (id, c) in claims.iter().enumerate() {
        assert!(c.hearer < n, "claim {id} hearer {}", c.hearer);
        assert!(prev_tick <= c.tick && c.tick <= t, "claim {id} tick {} out of order", c.tick);
        prev_tick = c.tick;
        assert!(unit(c.confidence), "claim {id} confidence {}", c.confidence);
        assert_ne!(c.proposition, Proposition::Hoarder(c.hearer), "claim {id} accuses its own hearer");
        if let Proposition::Hoarder(x) = c.proposition {
            assert!(x < n, "claim {id} names agent {x}");
        }
        per_agent[c.hearer] += 1;
        match c.parent {
            None => {
                assert_eq!(c.root, id, "root claim {id} has root {}", c.root);
                assert!(c.teller.is_none(), "root claim {id} has a teller");
                assert_ne!(c.origin, Origin::Hop, "claim {id} is a hop without a parent");
            }
            Some(p) => {
                assert!(p < id, "claim {id} parent {p} isn't older");
                let pc = &claims[p];
                assert_eq!(c.origin, Origin::Hop, "claim {id} has a parent but isn't a hop");
                assert_eq!(c.root, pc.root, "claim {id} root doesn't match its parent's");
                let teller = c.teller.expect("a hop has a teller");
                assert_eq!(teller, pc.hearer, "claim {id}: teller {teller} didn't hold parent {p}");
                assert_ne!(teller, c.hearer, "claim {id}: told themselves");
                assert!(c.confidence >= MIN_CONFIDENCE, "claim {id} below the cutoff: {}", c.confidence);
                assert_eq!(discriminant(&c.proposition), discriminant(&pc.proposition), "claim {id} changed kind");
                if !matches!(c.proposition, Proposition::Hoarder(_)) {
                    assert_eq!(c.proposition, pc.proposition, "claim {id} flipped a yes/no");
                }
            }
        }
        if c.origin == Origin::Sighting {
            let seen = sim.truth.hoarder.map(Proposition::Hoarder);
            assert_eq!(Some(c.proposition), seen, "claim {id} sights someone who isn't the hoarder");
        }
    }

    // `known` is exactly the arena, split by hearer, with one (kind, root) and one sighting each.
    for (a, known) in sim.rumors.known.iter().enumerate() {
        assert_eq!(known.len(), per_agent[a], "agent {a}: known doesn't match the arena");
        let mut seen = Vec::new();
        let mut sightings = Vec::new();
        for k in known {
            let c = &claims[k.claim];
            assert_eq!(c.hearer, a, "agent {a} holds claim {} heard by {}", k.claim, c.hearer);
            let key = (discriminant(&c.proposition), c.root);
            assert!(!seen.contains(&key), "agent {a} holds two same-root {:?} (root {})", c.proposition, c.root);
            seen.push(key);
            if c.origin == Origin::Sighting {
                assert!(!sightings.contains(&c.proposition), "agent {a} has two sightings");
                sightings.push(c.proposition);
            }
        }
    }
}

#[test]
fn invariants_hold_through_whole_quick_runs() {
    for seed in 1..=3 {
        for plant in [None, Some(Proposition::DoomIsReal(true)), Some(Proposition::Hoarder(7))] {
            let mut sim = Sim::new(seed, Preset::Quick, N);
            // Always a hoarder, so sightings and their bonuses and penalties get exercised too.
            sim.truth.hoarder.get_or_insert(seed as usize * 7 % N);
            // Seed 3 runs brain-on with no replies, so every T1 hearing resolves by timeout.
            sim.rumors.brain_enabled = seed == 3;
            if let Some(p) = plant {
                sim.plant(0, p, 1.0);
            }
            check(&sim);
            for _ in 0..Preset::Quick.total_ticks() {
                let (tick, claims) = (sim.tick, sim.rumors.claims.len());
                sim.tick();
                assert_eq!(sim.tick, tick + 1, "the clock skipped");
                assert!(sim.rumors.claims.len() >= claims, "the arena shrank");
                // Every 10 ticks, not every hearing check (now 100 apart), so short-lived breaks show up.
                if sim.tick.is_multiple_of(10) {
                    check(&sim);
                }
            }
            check(&sim);
        }
    }
}

#[test]
#[should_panic(expected = "same-root")]
fn checker_catches_a_corrupt_claim() {
    let mut sim = Sim::new(1, Preset::Quick, N);
    let id = sim.plant(0, Proposition::DoomIsReal(true), 1.0);
    check(&sim);
    // A valid hop from 0 to 1, delivered twice: each node passes alone; only the pair is wrong.
    let mut hop = sim.rumors.claims[id].clone();
    (hop.origin, hop.parent, hop.teller, hop.hearer) = (Origin::Hop, Some(id), Some(0), 1);
    for _ in 0..2 {
        sim.rumors.claims.push(hop.clone());
        let claim = sim.rumors.claims.len() - 1;
        sim.rumors.known[1].push(crate::rumor::Known { claim, times_told: 0, will_repeat: true });
    }
    check(&sim);
}
