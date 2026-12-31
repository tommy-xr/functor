//! `functor test --play`: random play-testing over a project, headless
//! ([`functor_runtime_common::play_test`]).

use std::io::{Error, Read, Seek, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use functor_runtime_common::failure_gif;
use functor_runtime_common::play_test::{self, Found, Game, Replay, STEPS};

use super::functor_lang_project::FunctorLangProject;
use crate::{command_line, quote};
use crate::output::{emit, CodedError, Event, Severity};

/// Longer than a failure takes to draw, slow assets included.
const DRAW_WITHIN: Duration = Duration::from_secs(60);

/// Play `games` games of the selected entry, or the one in the file `replay`;
/// `Err` (exit 1) on a failure, after printing it, the input and faults that
/// cause it, how to replay it and, if new, its GIF. `flags` select the project
/// again. With `gif`, only draw the replay's.
pub fn execute(
    project: &FunctorLangProject,
    loaded: &functor_lang::project::Project,
    working_directory: &str,
    games: u64,
    replay: Option<&Path>,
    gif: Option<&Path>,
    flags: &[(&str, String)],
) -> Result<(), Error> {
    let replay = replay.map(read_replay).transpose()?;
    let game = load_game(project, loaded)?;
    if let (Some(gif), Some(r)) = (gif, &replay) {
        let picture = play_test::picture(&game, r.game, &r.acts, &r.faults, r.host).map_err(Error::other)?;
        // Not the game that failed if its code was edited since, or a data
        // file that changes the failure. (An edited image isn't noticed.)
        let picture = picture
            .filter(|picture| (game.fingerprint, picture.step, &picture.message) == (r.fingerprint, r.step, &r.failure))
            .ok_or_else(|| Error::other("the game changed after it failed"))?;
        let gif = std::env::current_dir()?.join(gif);
        // Assets resolve from the project, as in `run native`.
        std::env::set_current_dir(working_directory)?;
        functor_runtime_desktop::write_failure(&project.entry, picture, gif);
        return Ok(());
    }
    run(&game, replay, games, flags)
}

/// Run only the fixtures the project has kept. Each play starts from init.
pub fn committed(
    project: &FunctorLangProject,
    loaded: &functor_lang::project::Project,
    working_directory: &str,
) -> Result<(), Error> {
    let dir = Path::new(working_directory).join("replays");
    let entries = match std::fs::read_dir(&dir) {
        Ok(entries) => entries,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound && !dir.is_symlink() => return Ok(()),
        Err(e) => return Err(Error::other(format!("{}: {e}", dir.display()))),
    };
    let mut paths = Vec::new();
    for entry in entries {
        let path = entry?.path();
        if path.extension().is_some_and(|ext| ext == "json") {
            paths.push(path);
        }
    }
    paths.sort();
    let mut game = None;
    for path in paths {
        let meta = path.metadata().map_err(|e| Error::other(format!("{}: {e}", path.display())))?;
        if !meta.is_file() {
            continue;
        }
        emit(Event::Info { message: format!("replay {}", path.display()) });
        let replay = read_replay(&path)?;
        let game = match &game {
            Some(game) => game,
            None => game.insert(load_game(project, loaded)?),
        };
        run(game, Some(replay), 0, &[]).map_err(|e| Error::other(format!("{}: {e}", path.display())))?;
    }
    Ok(())
}

fn read_replay(path: &Path) -> Result<Replay, Error> {
    let explain = |e: String| Error::other(format!("{}: {e}", path.display()));
    let text = std::fs::read_to_string(path).map_err(|e| explain(e.to_string()))?;
    Replay::parse(&text).map_err(explain)
}

fn load_game(project: &FunctorLangProject, loaded: &functor_lang::project::Project) -> Result<Game, Error> {
    // Use the exact sources checked and tested. Bundled modules live outside
    // the entry folder and the embedded player supplies them itself.
    let files = loaded.sources.files();
    let folder = files[0].path.parent();
    let mut sources = Vec::new();
    for file in files.iter().filter(|file| file.path.parent() == folder) {
        let name = file.path.file_name().and_then(|name| name.to_str())
            .ok_or_else(|| Error::other(format!("invalid project filename: {}", file.path.display())))?;
        sources.push((name.to_string(), file.src.clone()));
    }
    Game::load(sources, project.entry_role()).map_err(|message| {
        // The player gives only text. Recover the diagnostic code and position.
        let fault = project.check_contract(loaded).err();
        match fault.as_ref().and_then(CodedError::of) {
            Some(fault) => fault.reworded(message),
            None => Error::other(message),
        }
    })
}

fn run(game: &Game, replay: Option<Replay>, games: u64, flags: &[(&str, String)]) -> Result<(), Error> {
    let info = |message: String| emit(Event::Info { message });
    match &replay {
        Some(replay) => info(format!("replaying game {}, which failed at step {}", replay.game, replay.step)),
        None => info(format!("play-testing: up to {games} game(s) of {STEPS} steps, {}", inputs(game))),
    }
    if !game.has_invariant {
        info("no `invariant`, so only runtime errors can fail".to_string());
    }
    // The failure is reported once, below, not by every replay of it.
    let level = log::max_level();
    log::set_max_level(log::LevelFilter::Off);
    let found = match &replay {
        // To the end: an edit may only have put the failure off.
        Some(r) => play_test::play(game, r.game, &r.acts, &r.faults, r.host, STEPS)
            .map(|failure| failure.map(|failure| Found {
                game: r.game,
                failure,
                acts: r.acts.clone(),
                faults: r.faults.clone(),
            })),
        None => play_test::search(game, games).map(|found| {
            let found = found?;
            // Replaying a late failure many times can take a minute.
            info(format!(
                "game {} failed at step {}; finding the shortest input that still does…",
                found.game, found.failure.step
            ));
            Some(play_test::shrink(game, found))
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
    let requests = &found.failure.requests;
    if found.failure.host != Default::default() || !requests.is_empty() {
        message += "\n  faults:";
    }
    if let Some(load) = found.failure.host.missing_load {
        message += &format!("\n    Persistence.load #{load}: simulate a missing save");
    }
    if let Some(delay) = found.failure.host.late_preload {
        let unit = if delay.late == 1 { "step" } else { "steps" };
        message += &format!("\n    Effect.preloadThen #{} callback delayed by {} {unit}", delay.request, delay.late);
    }
    if let Some(job) = found.failure.host.failed_job {
        message += &format!("\n    worker job #{job} failed");
    }
    if let Some(attempt) = found.failure.host.refused_connection {
        message += &format!("\n    connection attempt #{attempt} failed");
    }
    if let Some(conn) = found.failure.host.connection {
        let unit = |steps| if steps == 1 { "step" } else { "steps" };
        if conn.late > 0 {
            message += &format!("\n    connection #{} opens {} {} late", conn.attempt, conn.late, unit(conn.late));
        } else if conn.disconnect_after == 0 {
            message += &format!("\n    connection #{} opens", conn.attempt);
        }
        if conn.disconnect_after > 0 {
            message += &format!("\n    connection #{} disconnects after {} {}", conn.attempt, conn.disconnect_after, unit(conn.disconnect_after));
        }
    }
    if !requests.is_empty() {
        // An edited game may send fewer than its replay has faults for.
        let sent: Vec<_> = found.faults.iter().filter(|f| f.request as usize <= requests.len()).collect();
        for fault in &sent {
            message += &format!("\n    {}", fault.describe(requests));
        }
        // A request without one still fails, which may be what matters.
        match sent.len() {
            0 => message += "\n    every HTTP request: fails",
            n if n < requests.len() => message += "\n    every other HTTP request: fails",
            _ => {}
        }
    }
    // A replay draws nothing: it is the quick check of an edit.
    let saved = replay.is_none().then(|| save(game, &found));
    match &saved {
        Some(Ok(path)) => {
            let file = quote(&path.display().to_string());
            message += &format!("\n  replay: {} test --play --replay {file}", command_line(flags));
        }
        Some(Err(error)) => message += &format!("\n  no replay file: {error}"),
        None => {}
    }
    emit(Event::Diagnostic {
        severity: Severity::Error,
        code: functor_lang::Code::PlayFailed,
        file: None,
        line: None,
        col: None,
        end_line: None,
        end_col: None,
        message,
        source_line: None,
        related: Vec::new(),
    });
    if let Some(Ok(file)) = saved {
        match draw(&file, flags) {
            Ok(path) => emit(Event::CaptureWritten { path: path.display().to_string() }),
            Err(error) => info(format!("no GIF of it: {error}")),
        }
    }
    Err(Error::other(match replay {
        // Perhaps not the failure it was written for: an edit moves positions.
        Some(_) => "the replay fails".to_string(),
        None => format!("play-testing failed in game {}", found.game),
    }))
}

/// Draw the failure `replay` reaches, in a process of its own: with no GL
/// display the windowing library aborts. The GIF's path.
fn draw(replay: &Path, flags: &[(&str, String)]) -> Result<PathBuf, Error> {
    let name = replay.file_stem().unwrap_or_default().to_string_lossy();
    let dir = failure_gif::default_dir("play");
    let mut log = tempfile::tempfile()?;
    let mut child = Command::new(std::env::current_exe()?)
        .args(flags.iter().flat_map(|(flag, value)| [flag, value.as_str()]))
        .args(["test", "--play", "--replay"])
        .arg(replay)
        .arg("--gif")
        .arg(dir.join(&*name))
        .stdin(Stdio::null())
        .stdout(log.try_clone()?)
        .stderr(log.try_clone()?)
        .spawn()?;
    let deadline = Instant::now() + DRAW_WITHIN;
    let status = loop {
        if let Some(status) = child.try_wait()? {
            break status;
        }
        if Instant::now() > deadline {
            child.kill()?;
            child.wait()?;
            return Err(Error::other("drawing it took too long"));
        }
        std::thread::sleep(Duration::from_millis(50));
    };
    let gif = dir.join(format!("{name}.gif"));
    let mut printed = String::new();
    log.rewind()?;
    log.read_to_string(&mut printed)?;
    // What it says went wrong, if it does.
    let reason = |line: &str| {
        let reason = line.strip_prefix("error: ").or(line.strip_prefix("[functor] no failure GIF: "));
        reason.map(str::to_string)
    };
    match printed.lines().find_map(reason) {
        Some(reason) => Err(Error::other(reason)),
        None if status.success() && gif.exists() => Ok(gif),
        // The windowing library's own panic, which aborts.
        None if printed.contains("GLFW") => Err(Error::other("drawing it needs a display")),
        None => Err(Error::other(format!("drawing it ended with {status}"))),
    }
}

/// Write the failure's replay file, outside the project, as a dev run's
/// failure GIFs are.
fn save(game: &Game, found: &Found) -> Result<PathBuf, Error> {
    let dir = failure_gif::default_dir("play");
    std::fs::create_dir_all(&dir)?;
    // A name of its own: a later run must not replace what a command replays.
    let mut file = tempfile::Builder::new()
        .prefix(&format!("game-{}-", found.game))
        .suffix(".json")
        .tempfile_in(dir)?;
    file.write_all(Replay::new(game.fingerprint, found).to_json().as_bytes())?;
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
