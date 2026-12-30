// retry.fun: keep trying something, with backoff, as a pure state machine.
// Events go in, the new state comes out, and the game reads `phase` to decide
// what to do; nothing here knows about sockets. client.fun runs it, and it
// copies into another game as is.
//
// Every attempt has a number that is never used again. An answer names the
// attempt it is for, so one that comes late, for an attempt already written
// off, changes nothing.
//
// Times are seconds on the game clock (`tts`).

type Policy = {
  base: float,      // the wait after the first miss; it doubles from there…
  cap: float,       // …up to this
  timeout: float,   // an attempt with no answer by now has failed
  limit: float,     // failures in a row before giving up
}

type Phase =
  | Idle
  | Trying(deadline: float)
  | Waiting(until: float)
  | Connected
  | GivenUp

type t = {
  phase: Phase,
  attempt: float,    // the newest attempt's number
  misses: float,     // attempts since the last connection: sets the next wait
  failures: float,   // those that failed since anything last answered `Empty`
  now: float,
}

type Event =
  | Start                        // begin, or begin afresh after giving up
  | Stop                         // the attempt can't be made: Idle until Start, counts kept
  | Time(now: float)             // every tick
  | Succeeded(attempt: float)
  | Failed(attempt: float)
  | Empty(attempt: float)        // answered, but nothing to connect to yet: wait, never give up
  | Lost                         // the connection dropped

let idle: t = { phase: Idle, attempt: 0.0, misses: 0.0, failures: 0.0, now: 0.0 }

// Is attempt `n` the one still waiting for an answer?
let isCurrent = (n: float, r: t): bool =>
  match r.phase with
  | Trying(_) => n == r.attempt
  | _ => false

let begin = (policy: Policy, r: t): t =>
  { r with phase: Trying(r.now + policy.timeout), attempt: r.attempt + 1.0 }

let wait = (policy: Policy, r: t): t =>
  let delay = Math.min(policy.cap, policy.base * Math.pow(2.0, r.misses)) in
  { r with phase: Waiting(r.now + delay), misses: r.misses + 1.0 }

let fail = (policy: Policy, r: t): t =>
  let failed = { r with failures: r.failures + 1.0 } in
  if failed.failures >= policy.limit then { failed with phase: GivenUp }
  else wait(policy, failed)

let step = (policy: Policy, event: Event, r: t): t =>
  match event with
  | Start =>
      (match r.phase with
       | Idle => begin(policy, r)
       | GivenUp => begin(policy, { r with misses: 0.0, failures: 0.0 })
       | _ => r)
  | Stop => if isCurrent(r.attempt, r) then { r with phase: Idle } else r
  | Time(now) =>
      let later = { r with now: now } in
      (match r.phase with
       | Trying(deadline) => if now >= deadline then fail(policy, later) else later
       | Waiting(until) => if now >= until then begin(policy, later) else later
       | _ => later)
  | Succeeded(n) =>
      if isCurrent(n, r) then { r with phase: Connected, misses: 0.0, failures: 0.0 } else r
  | Failed(n) => if isCurrent(n, r) then fail(policy, r) else r
  | Empty(n) => if isCurrent(n, r) then wait(policy, { r with failures: 0.0 }) else r
  | Lost =>
      (match r.phase with
       | Connected => wait(policy, r)
       | _ => r)

// ---- Tests ----

let policy: Policy = { base: 0.25, cap: 8.0, timeout: 5.0, limit: 5.0 }

let later = (seconds: float, r: t): t => step(policy, Time(r.now + seconds), r)

// A script is a list of numbers, each one event; late answers name an earlier attempt.
let play = (code: float, r: t): t =>
  match code with
  | 0 => later(0.125, r)
  | 1 => later(1.0, r)
  | 2 => later(6.0, r)
  | 3 => step(policy, Failed(r.attempt), r)
  | 4 => step(policy, Empty(r.attempt), r)
  | 5 => step(policy, Succeeded(r.attempt), r)
  | 6 => step(policy, Lost, r)
  | 7 => step(policy, Start, r)
  | 8 => step(policy, Stop, r)
  | 9 => step(policy, Failed(r.attempt - 1.0), r)
  | 10 => step(policy, Empty(r.attempt - 1.0), r)
  | _ => step(policy, Succeeded(r.attempt - 1.0), r)

let started: t = step(policy, Start, idle)
let after = (script: List<float>): t => script |> List.fold((r, code) => play(code, r), started)

// It never retries sooner than the backoff. The waits are counted here, apart
// from the module: `misses` in a row, the last at `missedAt`. After Stop the
// game chooses when to start, so nothing is owed for that attempt.
type Watch = { r: t, misses: float, missedAt: float, early: bool }

let owed = (misses: float): float =>
  [0.0, 0.25, 0.5, 1.0, 2.0, 4.0] |> List.nth(misses) |> Option.defaultValue(8.0)

let watch = (w: Watch, code: float): Watch =>
  let r = play(code, w.r) in
  let next = { w with r: r } in
  match r.phase with
  | Waiting(_) =>
      if w.r.phase == r.phase then next
      else { next with misses: w.misses + 1.0, missedAt: r.now }
  | Trying(_) =>
      if r.attempt == w.r.attempt then next
      else { next with early: w.early || r.now - w.missedAt < owed(w.misses) }
  | Idle => { next with missedAt: 0.0 - 8.0 }
  | _ => { next with misses: 0.0 }

expect forall 300 (script in Gen.int(0.0, 11.0) |> Gen.list(40.0)) =>
  let w = script |> List.fold(watch, { r: started, misses: 0.0, missedAt: 0.0, early: false }) in
  not w.early

let toDeadline = (r: t): t =>
  match r.phase with
  | Trying(deadline) => step(policy, Time(deadline), r)
  | Waiting(until) => step(policy, Time(until), r)
  | _ => r

// It always ends connected or given up: whatever came before, once nothing
// answers any more it takes at most a wait, five timeouts and the four waits
// between them.
expect forall 300 (script in Gen.int(0.0, 11.0) |> Gen.list(40.0)) =>
  let quiet =
    List.range(10.0) |> List.fold((r, _) => toDeadline(r), step(policy, Start, after(script))) in
  quiet.phase == Connected || quiet.phase == GivenUp

// It ignores answers from an earlier attempt.
expect forall 300 (script in Gen.int(0.0, 11.0) |> Gen.list(40.0), age in Gen.int(1.0, 5.0)) =>
  let r = after(script) in
  let n = r.attempt - age in
  [Succeeded(n), Failed(n), Empty(n)] |> List.all((late) => step(policy, late, r) == r)

// Five failures give up; an empty answer never does, and Start begins again.
let answer = (n: float, event: (float) => Event): t =>
  List.range(n) |> List.fold((r, _) =>
    let r = if isCurrent(r.attempt, r) then r else toDeadline(r) in
    step(policy, event(r.attempt), r), started)
let empties = answer(50.0, Empty)
expect answer(4.0, Failed).phase != GivenUp
expect answer(5.0, Failed).phase == GivenUp
expect empties.attempt == 50.0
expect empties.phase == Waiting(empties.now + 8.0)
expect isCurrent(6.0, step(policy, Start, answer(5.0, Failed)))
