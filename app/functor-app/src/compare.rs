//! Plays a change against the code before it (`functor_app_core::compare`):
//! two hidden games replayed to the task's moment, then stepped together,
//! every step's input the same in both.

use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use functor_app_core::compare::{CompareCall, CompareState};
use functor_app_core::transport::{enqueue, SessionCall};
use functor_app_core::Event;
use serde_json::json;
use tokio::sync::mpsc::{self, error::TryRecvError, UnboundedReceiver, UnboundedSender};
use tokio::time::Instant;

use crate::agent::AbortOnDrop;
use crate::cli::Cli;
use crate::evidence::{json_of, Game, Job, Replay, JOB_TIMEOUT};
use crate::session::{parse_state, request};

const HZ: f64 = 60.0;
/// Steps made up for at once when the games fall behind; more are dropped.
const MOST_STEPS: f64 = 4.0;
/// Failed steps in a row that end it.
const MOST_REFUSED: u32 = 5;

/// A comparison under way. Dropping it kills both games.
pub struct Comparison {
    calls: UnboundedSender<CompareCall>,
    _task: AbortOnDrop,
}

impl Comparison {
    /// Plays `job`'s change, reporting as comparison `id`.
    pub fn start(id: u64, job: Job, cli: Arc<Cli>, home: PathBuf, events: UnboundedSender<Event>) -> Self {
        let (calls, rx) = mpsc::unbounded_channel();
        let task = tokio::spawn(async move {
            let report = |state| {
                let _ = events.send(Event::Compare { id, state });
            };
            if let Err(reason) = run(job, &cli, home, rx, &report).await {
                report(CompareState::Failed { reason });
            }
        });
        Self {
            calls,
            _task: AbortOnDrop(task),
        }
    }

    pub fn call(&self, call: CompareCall) {
        let _ = self.calls.send(call);
    }
}

/// Runs until its caller is gone, or why it cannot.
async fn run(
    job: Job,
    cli: &Cli,
    home: PathBuf,
    mut calls: UnboundedReceiver<CompareCall>,
    report: &impl Fn(CompareState),
) -> Result<(), String> {
    let functor = cli.path()?;
    let replay = Replay::new(&job, &home).await?;
    loop {
        let games = tokio::time::timeout(JOB_TIMEOUT, replay.open(&functor)).await;
        let mut games = games.map_err(|_| format!("starting them took longer than {} s", JOB_TIMEOUT.as_secs()))??;
        if !play(&mut games, replay.frame(), &mut calls, report).await? {
            return Ok(());
        }
        // Too far on to go back: from the start again.
        report(CompareState::Starting);
    }
}

/// Steps both `games` until their moment is wanted again and out of their
/// reach (true), or the caller is gone.
async fn play(
    games: &mut [Game; 2],
    frame: u64,
    calls: &mut UnboundedReceiver<CompareCall>,
    report: &impl Fn(CompareState),
) -> Result<bool, String> {
    let body = request(&games[0].url, "GET", "/state?model=0", &[], "").await?;
    let state = parse_state(&body)?;
    let running = |playing| CompareState::Running {
        before: games[0].url.clone(),
        after: games[1].url.clone(),
        surface: state.surface.unwrap_or([1, 1]),
        pointer: state.pointer,
        playing,
    };
    let (playing_now, paused_now) = (running(true), running(false));
    // Nobody holds what the recorded run left down.
    let releases = crate::scenes::releases(&json_of(&body)?).into_iter().map(SessionCall::Input);
    let mut input: VecDeque<_> = releases.clone().collect();
    let mut playing = true;
    report(playing_now.clone());
    let mut refused = 0;
    let (mut owed, mut at) = (0.0, Instant::now());
    loop {
        // Played from here: once paused, or from the moment again.
        let (mut resumed, mut restart) = (false, false);
        loop {
            let call = match playing {
                true => match calls.try_recv() {
                    Ok(call) => call,
                    Err(TryRecvError::Empty) => break,
                    Err(TryRecvError::Disconnected) => return Ok(false),
                },
                false => match calls.recv().await {
                    Some(call) => call,
                    None => return Ok(false),
                },
            };
            match call {
                CompareCall::Play => {
                    resumed |= !playing;
                    playing = true;
                }
                CompareCall::Pause => {
                    playing = false;
                    report(paused_now.clone());
                }
                CompareCall::Restart => (playing, restart) = (true, true),
                CompareCall::Input { input: i } => enqueue(&mut input, SessionCall::Input(i)),
            }
        }
        if resumed || restart {
            (owed, at) = (0.0, Instant::now());
            report(playing_now.clone());
        }
        if restart {
            let seek = json!({ "frame": frame }).to_string();
            post(games, "/seek", &seek).await?;
            // Out of reach, it lands on the oldest frame there is.
            for game in games.iter() {
                let state = request(&game.url, "GET", "/state?model=0", &[], "").await?;
                if json_of(&state)?["frame"] != frame {
                    return Ok(true);
                }
            }
            input = releases.clone().collect();
        }
        let now = Instant::now();
        owed = (owed + (now - at).as_secs_f64() * HZ).min(MOST_STEPS);
        at = now;
        if owed < 1.0 {
            tokio::time::sleep(Duration::from_secs_f64((1.0 - owed) / HZ)).await;
            continue;
        }
        let steps = owed.floor();
        owed -= steps;
        let input: Vec<_> = input
            .drain(..)
            .filter_map(|call| match call {
                SessionCall::Input(input) => Some(input),
                _ => None,
            })
            .collect();
        let step = json!({"type": "advance", "dts": 1.0 / HZ, "frames": steps as u32, "input": input});
        // One may be a refused event (a 400), which stops nothing.
        let stepped = post(games, "/time", &step.to_string()).await;
        refused = if stepped.is_err() { refused + 1 } else { 0 };
        if let Err(e) = stepped {
            for (game, name) in games.iter_mut().zip(["old", "new"]) {
                if let Some(cause) = game.ended() {
                    return Err(format!("the {name} code: the game stopped: {cause}"));
                }
            }
            eprintln!("functor-app: comparing: {e}");
            if refused == MOST_REFUSED {
                return Err(e);
            }
        }
    }
}

/// Posts `body` to both, each answering once a frame of its own has it: one's
/// refusal does not keep it from the other.
async fn post(games: &[Game; 2], path: &str, body: &str) -> Result<(), String> {
    let one = |game: &Game| {
        let url = game.url.clone();
        async move { request(&url, "POST", path, &[], body).await }
    };
    let (before, after) = tokio::join!(one(&games[0]), one(&games[1]));
    before.and(after).map(|_| ())
}
