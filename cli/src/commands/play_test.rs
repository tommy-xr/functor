//! `functor test --play`: random play-testing over a project, headless
//! ([`functor_runtime_common::play_test`]).

use std::io::Error;

use functor_runtime_common::play_test::{self, Game, STEPS};

use super::functor_lang_project::{read_project_files, FunctorLangProject};
use crate::output::{emit, Event, Severity};

/// Play `games` games of the selected entry; `Err` (exit 1) on a failure,
/// after printing it and the input that causes it.
pub fn execute(project: &FunctorLangProject, working_directory: &str, games: u64) -> Result<(), Error> {
    let sources = read_project_files(&project.entry_path(working_directory)?)?;
    let game = Game::load(sources, project.entry_role()).map_err(Error::other)?;
    emit(Event::Info {
        message: format!("play-testing: up to {games} game(s) of {STEPS} steps, {}", inputs(&game)),
    });
    if !game.has_invariant {
        emit(Event::Info {
            message: "no `invariant`, so only runtime errors can fail".to_string(),
        });
    }
    // The failure is reported once, below, not by every replay of it.
    let level = log::max_level();
    log::set_max_level(log::LevelFilter::Off);
    let found = play_test::search(&game, games).and_then(|found| {
        let Some(found) = found else { return Ok(None) };
        // Replaying a late failure many times can take a minute.
        emit(Event::Info {
            message: format!(
                "game {} failed at step {}; finding the shortest input that still does…",
                found.game, found.failure.step
            ),
        });
        play_test::shrink(&game, found).map(Some)
    });
    log::set_max_level(level);
    let Some(found) = found.map_err(Error::other)? else {
        emit(Event::Info { message: format!("{games} game(s) played: no failure") });
        return Ok(());
    };
    let input = match found.acts.as_slice() {
        [] => " none needed".to_string(),
        acts => acts.iter().map(|act| format!("\n    {act}")).collect(),
    };
    emit(Event::Diagnostic {
        severity: Severity::Error,
        file: None,
        line: None,
        col: None,
        message: format!("at step {}: {}\n  input:{input}", found.failure.step, found.failure.message),
        source_line: None,
    });
    Err(Error::other(format!("play-testing failed in game {}", found.game)))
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
