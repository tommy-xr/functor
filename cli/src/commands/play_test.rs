//! `functor test --play`: random play-testing over a project, headless
//! ([`functor_runtime_common::play_test`]).

use std::io::{Error, Write};
use std::path::{Path, PathBuf};

use functor_runtime_common::failure_gif;
use functor_runtime_common::play_test::{self, Found, Game, Replay, STEPS};

use super::functor_lang_project::{read_project_files, FunctorLangProject};
use crate::quote;
use crate::output::{emit, Event, Severity};

/// Play `games` games of the selected entry, or the one in the file `replay`;
/// `Err` (exit 1) on a failure, after printing it, the input that causes it
/// and how to replay it. `command` is `functor -d … --entry …`.
pub fn execute(
    project: &FunctorLangProject,
    working_directory: &str,
    games: u64,
    replay: Option<&Path>,
    command: &str,
) -> Result<(), Error> {
    let replay = match replay {
        Some(path) => {
            let explain = |e: String| Error::other(format!("{}: {e}", path.display()));
            let text = std::fs::read_to_string(path).map_err(|e| explain(e.to_string()))?;
            Some(Replay::parse(&text).map_err(explain)?)
        }
        None => None,
    };
    let sources = read_project_files(&project.entry_path(working_directory)?)?;
    let game = Game::load(sources, project.entry_role()).map_err(Error::other)?;
    let info = |message: String| emit(Event::Info { message });
    match &replay {
        Some(replay) => info(format!("replaying game {}, which failed at step {}", replay.game, replay.step)),
        None => info(format!("play-testing: up to {games} game(s) of {STEPS} steps, {}", inputs(&game))),
    }
    if !game.has_invariant {
        info("no `invariant`, so only runtime errors can fail".to_string());
    }
    // The failure is reported once, below, not by every replay of it.
    let level = log::max_level();
    log::set_max_level(log::LevelFilter::Off);
    let found = match &replay {
        // To the end: an edit may only have put the failure off.
        Some(Replay { game: seed, acts, .. }) => play_test::play(&game, *seed, acts, STEPS)
            .map(|failure| Some(Found { game: *seed, failure: failure?, acts: acts.clone() })),
        None => play_test::search(&game, games).map(|found| {
            let found = found?;
            // Replaying a late failure many times can take a minute.
            info(format!(
                "game {} failed at step {}; finding the shortest input that still does…",
                found.game, found.failure.step
            ));
            Some(play_test::shrink(&game, found))
        }),
    };
    log::set_max_level(level);
    let Some(found) = found.map_err(Error::other)? else {
        info(match replay {
            Some(_) => "this input no longer fails; `test --play` looks for others that do".to_string(),
            None => format!("{games} game(s) played: no failure"),
        });
        return Ok(());
    };
    let input = match found.acts.as_slice() {
        [] => " none needed".to_string(),
        acts => acts.iter().map(|act| format!("\n    {act}")).collect(),
    };
    let mut message = format!("at step {}: {}\n  input:{input}", found.failure.step, found.failure.message);
    if replay.is_none() {
        message += &match save(&found) {
            Ok(path) => format!("\n  replay: {command} test --play --replay {}", quote(&path.display().to_string())),
            Err(error) => format!("\n  no replay file: {error}"),
        };
    }
    emit(Event::Diagnostic {
        severity: Severity::Error,
        file: None,
        line: None,
        col: None,
        message,
        source_line: None,
    });
    Err(Error::other(match replay {
        // Perhaps not the failure it was written for: an edit moves positions.
        Some(_) => "the replay fails".to_string(),
        None => format!("play-testing failed in game {}", found.game),
    }))
}

/// Write the failure's replay file, outside the project, as a dev run's
/// failure GIFs are.
fn save(found: &Found) -> Result<PathBuf, Error> {
    let dir = failure_gif::default_dir("play");
    std::fs::create_dir_all(&dir)?;
    // A name of its own: a later run must not replace what a command replays.
    let mut file = tempfile::Builder::new()
        .prefix(&format!("game-{}-", found.game))
        .suffix(".json")
        .tempfile_in(dir)?;
    file.write_all(Replay::new(found).to_json().as_bytes())?;
    Ok(file.keep()?.1)
}

/// `keys Left, Right; mouse buttons Left; mouse movement`.
fn inputs(game: &Game) -> String {
    let list = |names: Vec<String>| names.join(", ");
    let mut read = Vec::new();
    if !game.keys.is_empty() {
        read.push(format!("keys {}", list(game.keys.iter().map(|k| format!("{k:?}")).collect())));
    }
    if !game.buttons.is_empty() {
        read.push(format!("mouse buttons {}", list(game.buttons.iter().map(|b| format!("{b:?}")).collect())));
    }
    if game.pointer {
        read.push("mouse movement".to_string());
    }
    if game.wheel {
        read.push("mouse wheel".to_string());
    }
    if read.is_empty() {
        return "with no keyboard or mouse input to send".to_string();
    }
    format!("sending {}", read.join("; "))
}
