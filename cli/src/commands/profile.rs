//! `functor profile`: a running game's `POST /profile` as a table.

use std::io::Error;
use std::time::Duration;

use functor_runtime_common::function_profile::{FunctionKind, FunctionProfile, ProfileCommand};

#[derive(Clone, Copy, Debug, clap::ValueEnum)]
pub enum Sort {
    /// Time in the function, but not in what it called.
    #[value(name = "self")]
    Own,
    /// Time in it and all it called.
    Total,
}

pub fn execute(addr: &str, frames: u32, top: usize, sort: Sort, json: bool) -> Result<(), Error> {
    let addr = addr.trim_start_matches("http://").trim_end_matches('/');
    let command = ProfileCommand { frames }.check().map_err(Error::other)?;
    let body = serde_json::to_vec(&command)?;
    // Longer than the runtime waits, so its reason arrives.
    let timeout = Duration::from_secs(30);
    let answer = super::functor_lang_project::http_post_bytes(addr, "/profile", "application/json", &body, timeout);
    let (status, body) = answer.map_err(|error| {
        Error::other(format!(
            "cannot reach http://{addr}/profile: {error} — is the game running with a debug server \
(`functor develop`, or `run native --debug-port <port>`)?"
        ))
    })?;
    match status {
        200 if json => println!("{body}"),
        200 => print!("{}", table(serde_json::from_str(&body)?, top, sort)),
        404 => return Err(Error::other("the game's runtime is older than `POST /profile` (protocol v69)")),
        _ => return Err(Error::other(format!("profile refused ({status}): {body}"))),
    }
    Ok(())
}

fn table(mut profile: FunctionProfile, top: usize, sort: Sort) -> String {
    if let Sort::Total = sort {
        profile.functions.sort_by(|a, b| b.total_us.total_cmp(&a.total_us));
    }
    let mut out = format!("per frame, over {} frames\n{:>10} {:>10} {:>9}  function\n", profile.frames, "self ms", "total ms", "calls");
    for f in profile.functions.iter().take(top) {
        let lambda = if f.kind == FunctionKind::Lambda { "a lambda in " } else { "" };
        let at = f.at.as_ref().map(|at| format!("  {at}")).unwrap_or_default();
        out += &format!("{:>10.3} {:>10.3} {:>9.1}  {lambda}{}{at}\n", f.self_us / 1000.0, f.total_us / 1000.0, f.calls, f.name);
    }
    if profile.functions.len() > top {
        out += &format!("{} more: --top {}\n", profile.functions.len() - top, profile.functions.len());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_table_sorts_and_cuts() {
        let body = r#"{"frames": 2, "functions": [
            {"name": "heightAt", "kind": "lambda", "at": "waves.fun:12", "calls": 3.0, "self_us": 900.0, "total_us": 900.0},
            {"name": "draw", "kind": "function", "at": "game.fun:9", "calls": 1.0, "self_us": 100.0, "total_us": 1000.0}]}"#;
        let cut = |sort| table(serde_json::from_str(body).unwrap(), 1, sort);
        let own = cut(Sort::Own);
        assert!(own.contains("     0.900      0.900       3.0  a lambda in heightAt  waves.fun:12\n1 more: --top 2"), "{own}");
        let total = cut(Sort::Total);
        assert!(total.contains("     0.100      1.000       1.0  draw  game.fun:9\n1 more"), "{total}");
    }
}
