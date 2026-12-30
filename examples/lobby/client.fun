// client.fun — the lobby client (`client` is the default entry):
//
//   functor -d examples/lobby run native
//
// The full discovery flow, all typed: connect to the master, ask
// ListServers, pick the FIRST listed server, connect to it, Join, and land
// in Playing on its Welcome. The connection to the game server exists only
// in `subscriptions` once the model holds a discovered addr — the runtime's
// per-frame reconciler opens it on the next frame (a model-driven
// connection set).
//
// One attempt is that whole flow, ask to Welcome, and retry.fun paces them:
// an empty list is asked for again after a growing wait, for as long as it
// takes; a listed server that fails five attempts in a row is given up on
// until Space is pressed. Losing the server goes back to asking.
//
// The master link needs none of this: it is one address that should stay
// connected, which a plain `Sub.connect` already does.

type Phase =
  | Discovering
  | Joining(addr: string)
  | Playing(addr: string, motd: string)

type Model = { masterConn: Option.t<float>, phase: Phase, retry: Retry.t }

type Msg =
  | MasterUp(id: float)
  | MasterGone
  | FromMaster(wire: Protocol.Wire)
  | ServerUp(id: float)
  | FromServer(wire: Protocol.Wire)
  | ServerGone
  | Ignore

let fromMaster = (ev: Net.NetEvent): Msg =>
  match ev with
  | Net.Connected(id) => MasterUp(id)
  | Net.Data(_, wire) => FromMaster(wire)
  | Net.Disconnected(_) => MasterGone
  | _ => Ignore

let fromServer = (ev: Net.NetEvent): Msg =>
  match ev with
  | Net.Connected(id) => ServerUp(id)
  | Net.Data(_, wire) => FromServer(wire)
  | Net.Disconnected(_) => ServerGone
  | Net.Error(_, _) => ServerGone
  | _ => Ignore

let policy: Retry.Policy = { base: 0.25, cap: 8.0, timeout: 5.0, limit: 5.0 }

let init: Model = { masterConn: Option.None, phase: Discovering, retry: Retry.idle }

// Step the retry protocol and do what it now calls for. A new attempt starts by
// asking the master; without a master link it can't, so it stops until MasterUp.
let retry = (event: Retry.Event, m: Model): (Model, Effect.t) =>
  let next = { m with retry: m.retry |> Retry.step(policy, event) } in
  let searching = { next with phase: Discovering } in
  match next.retry.phase with
  | Retry.Connected => (next, Effect.none())
  | Retry.Trying(_) =>
      if next.retry.attempt == m.retry.attempt then (next, Effect.none())
      else
        (match m.masterConn with
         | Option.Some(id) =>
             (searching, Effect.sendMsg(id, Protocol.ListServers(next.retry.attempt)))
         | Option.None =>
             ({ searching with retry: next.retry |> Retry.step(policy, Retry.Stop) }, Effect.none()))
  | _ => (searching, Effect.none())

let update = (m: Model, msg: Msg): (Model, Effect.t) =>
  match msg with
  | MasterUp(id) =>
      let linked = { m with masterConn: Option.Some(id) } in
      // Only Space undoes giving up.
      if m.retry.phase == Retry.GivenUp then (linked, Effect.none())
      else linked |> retry(Retry.Start)
  | MasterGone =>
      let alone = { m with masterConn: Option.None } in
      // The reply being waited for died with the link; a join goes on without it.
      if m.phase == Discovering then alone |> retry(Retry.Stop) else (alone, Effect.none())
  | FromMaster(wire) =>
      (match wire with
       | Protocol.Servers(attempt, servers) =>
           if not Retry.isCurrent(attempt, m.retry) then (m, Effect.none())
           else
             (match servers with
              | [first, ..rest] => ({ m with phase: Joining(first.addr) }, Effect.none())
              | _ => m |> retry(Retry.Empty(attempt)))
       | _ => (m, Effect.none()))
  | ServerUp(id) => (m, Effect.sendMsg(id, Protocol.Join(m.retry.attempt, "newcomer")))
  | FromServer(wire) =>
      (match wire with
       | Protocol.Welcome(attempt, motd) =>
           (match m.phase with
            | Joining(addr) =>
                if Retry.isCurrent(attempt, m.retry)
                then { m with phase: Playing(addr, motd) } |> retry(Retry.Succeeded(attempt))
                else (m, Effect.none())
            | _ => (m, Effect.none()))
       | _ => (m, Effect.none()))
  | ServerGone =>
      (match m.phase with
       | Playing(_, _) => m |> retry(Retry.Lost)
       | _ => m |> retry(Retry.Failed(m.retry.attempt)))
  | Ignore => (m, Effect.none())

let input = (m: Model, key: Key.t, isDown: bool): (Model, Effect.t) =>
  if isDown && key == Key.Space then m |> retry(Retry.Start) else (m, Effect.none())

let subscriptions = (m: Model) =>
  match m.phase with
  | Discovering => Sub.connect(Protocol.masterUrl, fromMaster)
  | Joining(addr) =>
      Sub.batch([Sub.connect(Protocol.masterUrl, fromMaster), Sub.connect(addr, fromServer)])
  | Playing(addr, _) =>
      Sub.batch([Sub.connect(Protocol.masterUrl, fromMaster), Sub.connect(addr, fromServer)])

let tick = (m: Model, dt: float, tts: float): (Model, Effect.t) => m |> retry(Retry.Time(tts))

let draw = (m: Model, tts: float) =>
  // One cube, colored by phase: grey while discovering, blue while joining,
  // green once Playing (the Welcome landed), red after giving up.
  let color =
    match m.phase with
    | Discovering =>
        if m.retry.phase == Retry.GivenUp then Color.rgb(0.9, 0.3, 0.3)
        else Color.rgb(0.6, 0.6, 0.6)
    | Joining(_) => Color.rgb(0.35, 0.60, 0.95)
    | Playing(_, _) => Color.rgb(0.35, 0.85, 0.45) in
  View.frame([Scene.cube() |> Scene.lit(color)])

let status = (m: Model): string =>
  match m.phase with
  | Playing(_, motd) => $"playing: {motd}"
  | Joining(addr) => $"joining {addr}"
  | Discovering =>
      (match m.retry.phase with
       | Retry.Idle => "no master server yet"
       | Retry.Waiting(until) =>
           let wait = Text.fixed(Math.ceil(until - m.retry.now), 0.0) in
           if m.retry.failures > 0.0
           then $"attempt failed ({m.retry.failures} of {policy.limit}), next try in {wait}s"
           else $"looking for a server, next try in {wait}s"
       | Retry.GivenUp => $"gave up after {policy.limit} failed attempts: press Space to retry"
       | _ => "asking the master for servers")

let ui = (m: Model) => Ui.text(status(m)) |> Ui.panel(Ui.topLeft())

// The wiring drops late replies too: attempt 1 timed out, attempt 2 is running,
// and only a reply to 2 counts.
let after = (msgs: List<Msg>, m: Model): Model =>
  msgs |> List.fold((m, msg) => (match update(m, msg) with | (next, _) => next), m)
let at = (tts: float, m: Model): Model => match tick(m, 0.0, tts) with | (next, _) => next
let servers = (attempt: float): Msg =>
  FromMaster(Protocol.Servers(attempt, [Protocol.serverInfo("a", "ws://a")]))
let second: Model = init |> after([MasterUp(7.0)]) |> at(5.0) |> at(6.0)
let joining = second |> after([servers(2.0)])

expect second.retry.attempt == 2.0
expect after([servers(1.0)], second) == second
expect joining.phase == Joining("ws://a")
expect after([FromServer(Protocol.Welcome(1.0, "late"))], joining) == joining
expect after([FromServer(Protocol.Welcome(2.0, "hi"))], joining).phase == Playing("ws://a", "hi")

// A master that comes and goes neither resets the count nor undoes giving up.
let missed = second |> after([servers(2.0), ServerGone]) |> at(6.5) |> after([MasterGone, MasterUp(8.0)])
let gaveUp = List.range(5.0) |> List.fold((m, _) => m |> after([servers(m.retry.attempt), ServerGone]) |> at(m.retry.now + 8.0), second)
expect missed.retry.attempt == 4.0
expect missed.retry.failures == 2.0
expect after([MasterGone, MasterUp(8.0)], gaveUp).retry == gaveUp.retry
expect gaveUp.retry.phase == Retry.GivenUp
