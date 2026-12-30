//! Reload reuse ≡ clean load: after any sequence of edits, a session that
//! reused values holds what a load of the final source from nothing computes.
//!
//! An edit picks another text for one of [`FIXTURE`]'s slots, reorders two
//! definitions, or changes what the host reads. Every subset of a sequence
//! still applies, so a failing one shrinks by dropping edits.

use super::{TestHost, T};
use functor_lang::ir::Module;
use functor_lang::project::{load_sources_with_bundled_modules, BundledModule};
use functor_lang::reuse::{def_types, ReuseStats};
use functor_lang::{RunFailure, Session, Value};
use std::collections::HashSet;
use std::path::PathBuf;

const SEQUENCES: u64 = 150;
const EDITS: usize = 12;

/// One definition: the texts it can have, the first being what it starts as.
type Slot = &'static [&'static str];

/// The project (entry first): each file's slots, in their starting order. A
/// file whose slots are all blank leaves the project.
const FIXTURE: &[(&str, &[Slot])] = &[
    (
        "game.fun",
        &[
            &["", "// a note\n\n", "let unused = (a: float, b) => a + b"],
            &["let speed = 1.0", "let speed = 2.0", "let speed = T.slow(1.0)"],
            &["let level = Level.data", "let level = Level.data + speed", "let level = Build.make(speed)"],
            // The same text up to which local a name means.
            &[
                "let pick = let a = speed in let b = level in a",
                "let pick = let a = speed in let b = level in b",
                "let pick = let b = speed in let a = level in a",
                "let pick = let c = speed in let d = level in c",
            ],
            &["let table = [speed, level]", "let table = List.map(Build.make, [speed, 3.0])", "let table = [level, speed]"],
            &["let shape = Shapes.Box(speed)", "let shape = Shapes.Dot"],
            &["let area = Shapes.area(shape)", "let area = Shapes.area(Shapes.Box(3.0))"],
            &["let total = Shapes.Px(1.0) + Shapes.Px(2.0)", "let total = Shapes.same"],
            &["let extra = 0.0", "let extra = Extra.bonus"],
            &[
                "let init = (level, pick, table, area, total, extra, Level.text, Level.scaled, Level.derived, Level.label, Level.far)",
                "let init = (level, pick, table, area, total, Level.size)",
                "let init = 0.0",
            ],
            &["let tick = (m, dt, tts) => let kept = Shapes.mark in m", "let tick = (m, dt, tts) => let far = Level.at(1.0) in m"],
        ],
    ),
    (
        "level.fun",
        &[
            &["let data = Build.make(21.0)", "let data = Build.make(10.0)", "let data = Build.offset", "let data = Build.Deep.scale"],
            &[
                "let text = T.read(\"a.txt\")",
                "let text = if T.read(\"a.txt\") == \"x\" then T.read(\"b.txt\") else \"none\"",
                "let text = Build.load(\"b.txt\")",
                "let text = \"fixed\"",
            ],
            &["let size = Text.length(text)", "let size = Text.length(Build.load(\"b.txt\"))", "let size = 4.0"],
            &["let label = \"x\"", "let label = \"y\""],
            // `far` needs `base` above it, though only through a function.
            &["let via = () => base"],
            &["let base = 1.0"],
            &["let far = via()"],
            &["let pose = T.live()", "let pose = 1.0"],
            &["let derived = pose + size", "let derived = Build.lazy() + 1.0"],
            &["let handler = Build.scaler(2.0)", "let handler = Build.scaler(3.0)"],
            &["let scaled = handler(5.0)", "let scaled = Build.scaler(2.0)(5.0)"],
            &["let at = (k) => size + k", "let at = (k) => data + k"],
        ],
    ),
    (
        "build.fun",
        &[
            &["let offset = 1.0", "let offset = 2.0"],
            &[
                "let make = (x) ensures result > 2.0 => T.slow(x) + offset",
                "let make = (x) ensures result > 42.0 => T.slow(x) + offset",
                "let make = (x) => x + offset",
            ],
            &["let load = (p) => T.read(p)", "let load = (p) => T.read(\"a.txt\")", "let load = (p) => p"],
            &["let lazy = () => T.live()", "let lazy = () => offset"],
            &["let scaler = (k) => (x) => x * k", "let scaler = (k) => (x: float) => x + k"],
            &["module Deep {\n  let scale = 4.0\n}", "module Deep {\n  let scale = offset\n}"],
        ],
    ),
    ("extra.fun", &[&["let bonus = 7.0", "let bonus = T.slow(7.0)", ""]]),
    (
        "shapes.fun",
        &[
            &["type shape = | Dot | Box(w: float)", "type shape = | Box(w: float) | Dot"],
            &[
                "let area = (s) => match s with | Dot => 0.0 | Box(w) => w * w",
                "let area = (s) => match s with | Dot => 0.0 | Box(w) => w + w",
                "let area = (s) => match s with | Box(w) => 5.0 | Dot => 0.0",
            ],
            &["type px = | Px(v: float)\ntype em = | Em(v: float)"],
            // `Mark` alone is a value, then a function.
            &["type mark = | Mark", "type mark = | Mark(v: float)"],
            &["let mark = Mark"],
            // Operators dispatch on the brand a unit's constructor builds.
            &["unit aa = Px\nunit bb = Em", "unit aa = Em\nunit bb = Px", "unit aa = brand\nunit bb = Em"],
            &["let brand = (v): px => Px(v)"],
            &[
                "unit aa (==) = (x, y) => true\nunit bb (==) = (x, y) => false",
                "unit aa (==) = equal\nunit bb (==) = (x, y) => false",
            ],
            &["unit aa (+) = pick\nunit bb (+) = (x, y) => y"],
            &["let pick = (x, y) => x", "let pick = (x, y) => y"],
            &["let equal = (x, y) => true", "let equal = (x, y) => false"],
            &["let same = Px(1.0) == Px(2.0)", "let same = Em(1.0) == Em(2.0)"],
        ],
    ),
];

const FILES: [&str; 2] = ["a.txt", "b.txt"];
const CONTENTS: [Option<&str>; 4] = [Some("x"), Some("yy"), Some("y y"), None];

#[derive(Clone, Copy)]
enum Edit {
    /// Give a slot of a file its `to`th text.
    Set { file: usize, slot: usize, to: usize },
    /// Swap the definitions at `at` and `at + 1` in a file.
    Swap { file: usize, at: usize },
    /// Write (or delete) a file the game reads.
    Write { file: usize, to: usize },
    /// Change the live state `T.live` reads.
    Live(u64),
}

impl Edit {
    fn random(rng: &mut Rng) -> Edit {
        let file = rng.below(FIXTURE.len());
        let slots = FIXTURE[file].1;
        match rng.below(10) {
            0 => Edit::Write { file: rng.below(FILES.len()), to: rng.below(CONTENTS.len()) },
            1 => Edit::Live(rng.below(3) as u64),
            2..=4 if slots.len() > 1 => Edit::Swap { file, at: rng.below(slots.len() - 1) },
            _ => {
                let slot = rng.below(slots.len());
                Edit::Set { file, slot, to: rng.below(slots[slot].len()) }
            }
        }
    }
}

/// SplitMix64.
struct Rng(u64);

impl Rng {
    fn below(&mut self, n: usize) -> usize {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        ((z ^ (z >> 31)) % n as u64) as usize
    }
}

/// The project as edited so far: per file, its slots in order, each with the
/// text it has now.
struct Source(Vec<Vec<(usize, usize)>>);

impl Source {
    fn new() -> Source {
        Source(FIXTURE.iter().map(|(_, slots)| (0..slots.len()).map(|slot| (slot, 0)).collect()).collect())
    }

    fn apply(&mut self, edit: Edit, host: &mut TestHost) {
        match edit {
            Edit::Set { file, slot, to } => {
                self.0[file].iter_mut().find(|(at, _)| *at == slot).unwrap().1 = to;
            }
            Edit::Swap { file, at } => self.0[file].swap(at, at + 1),
            Edit::Write { file, to } => {
                match CONTENTS[to] {
                    Some(text) => host.files.insert(FILES[file].into(), text.into()),
                    None => host.files.remove(FILES[file]),
                };
            }
            Edit::Live(n) => host.live = Some(n as f64),
        }
    }

    /// What `edit` changes here, before it is applied.
    fn describe(&self, edit: Edit) -> String {
        let text = |file: usize, (slot, to): (usize, usize)| FIXTURE[file].1[slot][to];
        match edit {
            Edit::Set { file, slot, to } => {
                let now = *self.0[file].iter().find(|(at, _)| *at == slot).unwrap();
                format!("{}: {:?} becomes {:?}", FIXTURE[file].0, text(file, now), text(file, (slot, to)))
            }
            Edit::Swap { file, at } => {
                let (a, b) = (self.0[file][at], self.0[file][at + 1]);
                format!("{}: {:?} moves below {:?}", FIXTURE[file].0, text(file, a), text(file, b))
            }
            Edit::Write { file, to } => format!("{} holds {:?}", FILES[file], CONTENTS[to]),
            Edit::Live(n) => format!("live state is {n}"),
        }
    }

    fn files(&self) -> Vec<(PathBuf, String)> {
        let file = |(&(path, slots), order): (&(&str, &[Slot]), &Vec<(usize, usize)>)| {
            let text: String = order.iter().map(|&(slot, to)| format!("{}\n", slots[slot][to])).collect();
            (!text.trim().is_empty()).then(|| (PathBuf::from(path), text))
        };
        FIXTURE.iter().zip(&self.0).filter_map(file).collect()
    }
}

#[derive(Default)]
struct Tally {
    loads: usize,
    /// Edits a producer refuses: a parse, check or load error.
    refused: usize,
    reused: usize,
}

/// Reload with reuse after each edit; the first difference from a clean load,
/// as (edits applied, what differs).
fn run(edits: &[Edit], tally: &mut Tally) -> Option<(usize, String)> {
    let mut host = TestHost { live: Some(0.0), ..TestHost::default() };
    let mut source = Source::new();
    let mut running: Option<Session> = None;
    // Every def a clean load has reached so far, deleted ones too.
    let mut reached = HashSet::new();
    for applied in 0..=edits.len() {
        if applied > 0 {
            source.apply(edits[applied - 1], &mut host);
        }
        tally.loads += 1;
        let Ok(project) = load_sources_with_bundled_modules(source.files(), &[BundledModule::interface("T", T)]) else {
            tally.refused += 1;
            continue;
        };
        let (errors, types) = project.check_with_types();
        if !errors.is_empty() {
            tally.refused += 1;
            continue;
        }
        let types = def_types(&project.module, &types);
        let reloaded = Session::load_reusing(&project.module, &mut host, running.as_ref(), types.clone());
        let clean = Session::load_watched(&project.module, &mut host, None, Some(&reached), types, None, &mut ());
        if let Ok((clean, _)) = &clean {
            reached.extend(clean.records().and_then(|records| records.reached()).into_iter().flatten().cloned());
        }
        if let Some(difference) = difference(&project.module, &reloaded, &clean, &reached) {
            return Some((applied, difference));
        }
        match reloaded {
            Ok((session, stats)) => {
                tally.reused += super::own(stats, &project).count(|_| true).0;
                running = Some(session);
            }
            Err(_) => tally.refused += 1,
        }
    }
    None
}

type Loaded = Result<(Session, ReuseStats), RunFailure>;

/// How `reloaded` differs from `clean`, a load with no previous values.
/// Either must hold what the program `reached`, in this load or before.
fn difference(module: &Module, reloaded: &Loaded, clean: &Loaded, reached: &HashSet<String>) -> Option<String> {
    let (reloaded, clean) = match (reloaded, clean) {
        (Ok((reloaded, _)), Ok((clean, _))) => (reloaded, clean),
        (Err(reloaded), Err(clean)) if reloaded.error.message == clean.error.message => return None,
        (reloaded, clean) => {
            let outcome = |failure: Option<&RunFailure>| failure.map_or("loads".into(), |f| format!("fails: {}", f.error.message));
            return Some(format!(
                "the reload {}\n  a clean load {}",
                outcome(reloaded.as_ref().err()),
                outcome(clean.as_ref().err())
            ));
        }
    };
    let show = |value: Option<Value>| match value {
        Some(value) if value.is_reload_safe_snapshot() => value.to_string(),
        Some(_) => "not plain data".to_string(),
        None => "missing".to_string(),
    };
    let differs = |name: &str| {
        let (value, expected) = (show(reloaded.global(name)), show(clean.global(name)));
        if value == "missing" && reached.contains(name) {
            return Some(format!("{name} is missing, and the running program may still read it"));
        }
        (value != expected).then(|| format!("{name} is {value}, a clean load gives {expected}"))
    };
    let differences: Vec<String> = module.defs.iter().filter_map(|def| differs(&def.name)).collect();
    (!differences.is_empty()).then(|| differences.join("\n  "))
}

/// Drop edits while the rest still diverges.
fn shrink(mut edits: Vec<Edit>) -> (Vec<Edit>, String) {
    let diverges = |edits: &[Edit]| run(edits, &mut Tally::default());
    let (applied, mut difference) = diverges(&edits).expect("a diverging sequence");
    edits.truncate(applied);
    let mut at = 0;
    while at < edits.len() {
        let mut fewer = edits.clone();
        fewer.remove(at);
        match diverges(&fewer) {
            Some((applied, found)) => {
                fewer.truncate(applied);
                (edits, difference, at) = (fewer, found, 0);
            }
            None => at += 1,
        }
    }
    (edits, difference)
}

/// Sequences that need several edits in one order, too rare to leave to a seed.
fn rare() -> Vec<(&'static str, Vec<Edit>)> {
    let slot = |path: &str, text: &str| {
        let file = FIXTURE.iter().position(|(name, _)| *name == path).unwrap();
        let find = |texts: &Slot| texts.iter().position(|t| *t == text);
        let found = FIXTURE[file].1.iter().enumerate().find_map(|(slot, texts)| Some((slot, find(texts)?)));
        let (slot, to) = found.unwrap_or_else(|| panic!("{path} has no {text:?}"));
        (file, slot, to)
    };
    let set = |path, text| {
        let (file, slot, to) = slot(path, text);
        Edit::Set { file, slot, to }
    };
    let swap = |path, text| {
        let (file, at, _) = slot(path, text);
        Edit::Swap { file, at }
    };
    let write = |file, text| Edit::Write { file, to: CONTENTS.iter().position(|t| *t == Some(text)).unwrap() };
    vec![
        (
            "a contract tightened under a kept value",
            vec![
                set("level.fun", "let data = Build.make(10.0)"),
                set("build.fun", "let make = (x) ensures result > 42.0 => T.slow(x) + offset"),
            ],
        ),
        (
            "a dependency moved, after every def's position shifts",
            vec![
                set("game.fun", "let extra = Extra.bonus"),
                swap("level.fun", "let handler = Build.scaler(2.0)"),
            ],
        ),
        (
            "a def reached, let go, deleted and restored",
            vec![
                set("game.fun", "let extra = Extra.bonus"),
                set("game.fun", "let extra = 0.0"),
                set("extra.fun", ""),
                set("extra.fun", "let bonus = 7.0"),
            ],
        ),
        (
            "the second of two files a value read",
            vec![
                write(0, "x"),
                set("level.fun", "let text = if T.read(\"a.txt\") == \"x\" then T.read(\"b.txt\") else \"none\""),
                write(1, "yy"),
            ],
        ),
    ]
}

#[test]
fn reloads_with_reuse_match_a_clean_load() {
    let mut tally = Tally::default();
    let seeded = (0..SEQUENCES).map(|seed| {
        let mut rng = Rng(seed);
        (format!("seed {seed}"), (0..EDITS).map(|_| Edit::random(&mut rng)).collect())
    });
    let rare = rare().into_iter().map(|(name, edits)| (name.to_string(), edits));
    for (name, edits) in rare.chain(seeded) {
        if run(&edits, &mut tally).is_some() {
            let (edits, difference) = shrink(edits);
            let (mut source, mut host) = (Source::new(), TestHost::default());
            let mut steps = String::new();
            for edit in edits {
                steps += &format!("\n  {}", source.describe(edit));
                source.apply(edit, &mut host);
            }
            panic!("{name}: diverged after these edits, a reload after each:{steps}\nthen:\n  {difference}");
        }
    }
    println!("{} loads, {} refused, {} values reused", tally.loads, tally.refused, tally.reused);
    // Most edits must reach the comparison, with values reused in it.
    assert!(tally.refused * 2 < tally.loads, "{} of {} loads refused", tally.refused, tally.loads);
    assert!(tally.reused > 5 * tally.loads, "{} values reused over {} loads", tally.reused, tally.loads);
}
