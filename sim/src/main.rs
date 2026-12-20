mod agent;
#[cfg(test)]
mod audit;
mod rng;
mod rumor;
mod sim;
mod world;

use std::thread::sleep;
use std::time::{Duration, Instant};

use rumor::Proposition;
use sim::{Preset, Sim, TICKS_PER_SEC};

const AGENT_COUNT: usize = 50;

fn usage(msg: &str) -> ! {
    eprintln!(
        "{msg}\nusage: sim [ticks] [seed] [quick|standard|long] [--plant <doom|fraud|date>:<true|false>|hoarder:<id>] [--dump <file>]\n(a second --plant replaces the first)"
    );
    std::process::exit(2);
}

fn main() {
    // Args: [ticks] [seed] [quick|standard|long], plus flags anywhere.
    // With a tick count, run headless as fast as possible; without, run in real time forever.
    // --plant puts a claim in agent 0's head at tick 0, at confidence 1.0.
    // --dump writes the claim arena as JSON at the end of a headless run.
    let mut args: Vec<String> = Vec::new();
    let mut plant: Option<Proposition> = None;
    let mut dump: Option<String> = None;
    let mut raw = std::env::args().skip(1);
    while let Some(arg) = raw.next() {
        match arg.as_str() {
            "--plant" => {
                let p = raw.next().and_then(|s| Proposition::parse(&s)).unwrap_or_else(|| usage("bad --plant"));
                if let Proposition::Hoarder(id) = p
                    && id >= AGENT_COUNT
                {
                    usage(&format!("--plant hoarder:{id}: there are only {AGENT_COUNT} agents"));
                }
                if p == Proposition::Hoarder(0) {
                    usage("--plant hoarder:0: agent 0 is the planter and knows they aren't hoarding");
                }
                plant = Some(p);
            }
            "--dump" => dump = Some(raw.next().unwrap_or_else(|| usage("--dump needs a file"))),
            // Single dash too, so `-5` is an error rather than a tick count that fails to parse.
            flag if flag.starts_with('-') => usage(&format!("unknown flag {flag}")),
            _ => args.push(arg),
        }
    }
    if args.len() > 3 {
        usage("too many arguments");
    }
    // A missing argument gets its default; a malformed one is an error, never a silent default.
    let limit: Option<u64> =
        args.first().map(|s| s.parse().unwrap_or_else(|_| usage(&format!("bad tick count {s}"))));
    let seed: u64 = args.get(1).map_or(1, |s| s.parse().unwrap_or_else(|_| usage(&format!("bad seed {s}"))));
    let preset = args
        .get(2)
        .map_or(Preset::Standard, |s| Preset::parse(s).unwrap_or_else(|| usage(&format!("bad preset {s}"))));

    if dump.is_some() && limit.is_none() {
        usage("--dump needs a tick count");
    }

    let mut sim = Sim::new(seed, preset, AGENT_COUNT);
    println!("seed {seed} | {preset:?} | fragments {:?}", sim.truth.fragments());
    if let Some(p) = plant {
        sim.plant(0, p, 1.0);
        println!("planted in agent 0: {}", p.bark());
    }

    match limit {
        Some(n) => {
            let start = Instant::now();
            for _ in 0..n {
                sim.tick();
            }
            let elapsed = start.elapsed();
            print!("{}", sim.render());
            println!("{}", sim.summary());
            if n > 0 {
                println!("{n} ticks in {elapsed:.2?} ({:.4} ms/tick)", elapsed.as_secs_f64() * 1000.0 / n as f64);
            }
            if let Some(path) = dump {
                let text = serde_json::to_string_pretty(&sim.dump(seed)).expect("dump serializes");
                if let Err(e) = std::fs::write(&path, text) {
                    eprintln!("can't write {path}: {e}");
                    std::process::exit(1);
                }
                println!("dumped {} claims to {path}", sim.rumors.claims.len());
            }
        }
        None => {
            // Fixed timestep: sleep until the next tick's deadline, so slow ticks don't drift the clock.
            let tick_len = Duration::from_millis(1000 / TICKS_PER_SEC);
            let mut next = Instant::now();
            loop {
                sim.tick();
                if sim.tick.is_multiple_of(TICKS_PER_SEC) {
                    // ANSI: cursor home + clear, so the frame redraws in place.
                    println!("\x1b[H\x1b[2J{}{}", sim.render(), sim.summary());
                }
                next += tick_len;
                if let Some(wait) = next.checked_duration_since(Instant::now()) {
                    sleep(wait);
                }
            }
        }
    }
}
