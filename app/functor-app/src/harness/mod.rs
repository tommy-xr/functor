//! Runs a coding agent (`claude` or `codex`) on one prompt and reports what
//! it does as [`AgentEvent`]s.

use std::future::Future;
use std::path::Path;
use std::pin::Pin;
use std::process::Stdio;

use anyhow::Context;
use functor_app_core::{AgentEvent, Scope};
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::Command;
use tokio::sync::mpsc;

use crate::cli::executable;

pub mod claude;
pub mod codex;

pub type BoxFut<'a> = Pin<Box<dyn Future<Output = anyhow::Result<()>> + Send + 'a>>;

/// Env var carrying the tool server's bearer token, so the secret stays out
/// of the agent's argv (visible to `ps`).
const MCP_TOKEN_ENV: &str = "MIS_MCP_TOKEN";
/// The name each harness knows the run's tool server by. Tool names carry it
/// (`mcp__mis__get_state`), so prompts and stored transcripts depend on it.
const MCP_SERVER: &str = "mis";
/// How long a harness lets one tool call take: well past its own limit
/// (claude's is 60 s), as playing a game can be slow.
const MCP_CALL_WAIT: std::time::Duration = std::time::Duration::from_secs(35 * 60);

/// The tool server a run may call, on loopback.
pub struct Mcp {
    /// e.g. `http://127.0.0.1:53817/mcp`.
    pub url: String,
    /// Sent as `Authorization: Bearer <token>`; passed via [`MCP_TOKEN_ENV`].
    pub token: String,
}

/// What the app lets a run do without asking: write in its working directory
/// and `folders`, and run `commands`. What nothing allows is denied; the
/// user's own settings, when read ([`RunOpts::scope`]), can allow more.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Permissions {
    /// Extra writable directories, absolute.
    pub folders: Vec<String>,
    /// Shell command prefixes, e.g. "cargo test". Codex runs any command in
    /// its sandbox.
    pub commands: Vec<String>,
}

/// How to run one prompt; `Default` is the harness's defaults.
#[derive(Clone, Copy, Default)]
pub struct RunOpts<'a> {
    /// `None`: this process's.
    pub cwd: Option<&'a str>,
    pub model: Option<&'a str>,
    pub mcp: Option<&'a Mcp>,
    /// Session to continue.
    pub resume: Option<&'a str>,
    /// Must pass [`check`]. `None` leaves it to the harness's defaults and
    /// the settings it reads.
    pub permissions: Option<&'a Permissions>,
    /// Narrow `permissions` to reads (see `claude::read_only_args`). Claude
    /// only.
    pub read_only: bool,
    /// Deny merging PRs and pushing to main (see `claude::NO_MERGE`). Codex
    /// has no deny rules, so it ignores this.
    pub no_merge: bool,
    /// How much of the user's own setup to read: instructions, settings,
    /// skills, plugins, memory and MCP servers. Codex can't narrow it: such a
    /// run fails.
    pub scope: Scope,
}

pub trait Agent: Send + Sync {
    /// Runs to completion, with one `Finished` at least unless it is an `Err`.
    fn run<'a>(
        &'a self,
        prompt: &'a str,
        opts: RunOpts<'a>,
        tx: mpsc::Sender<AgentEvent>,
    ) -> BoxFut<'a>;
}

/// [`Agent::run`], with an `Err` or a panic inside it reported as a failed
/// `Finished`.
pub async fn run_guarded(
    agent: &dyn Agent,
    prompt: &str,
    opts: RunOpts<'_>,
    tx: mpsc::Sender<AgentEvent>,
) {
    let run = agent.run(prompt, opts, tx.clone());
    let run = futures_util::FutureExt::catch_unwind(std::panic::AssertUnwindSafe(run));
    let why = match run.await {
        Ok(Ok(())) => return,
        Ok(Err(e)) => e.to_string(),
        Err(_) => "agent panicked".into(),
    };
    let failed = AgentEvent::Finished {
        ok: false,
        summary: Some(why),
    };
    let _ = tx.send(failed).await;
}

/// Runs `cmd` (named `name` in errors), sending the events `parse` reads
/// from each line of its stdout, then a `Finished` from its exit status if
/// there was none.
pub async fn stream(
    name: &str,
    mut cmd: Command,
    opts: RunOpts<'_>,
    tx: mpsc::Sender<AgentEvent>,
    mut parse: impl FnMut(&str) -> Vec<AgentEvent>,
) -> anyhow::Result<()> {
    if let Some(mcp) = opts.mcp {
        cmd.env(MCP_TOKEN_ENV, &mcp.token);
    }
    if let Some(dir) = opts.cwd {
        cmd.current_dir(dir);
    }
    // stderr inherits so it can't fill a pipe and block.
    cmd.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .kill_on_drop(true);
    let mut child = cmd.spawn().with_context(|| format!("spawning {name}"))?;
    // Declared after `child`, so it drops first, while the tree still hangs off it.
    let mut tree = Tree(child.id());
    let mut lines = BufReader::new(child.stdout.take().expect("piped")).lines();
    let mut finished = false;
    while let Some(line) = lines.next_line().await? {
        for event in parse(&line) {
            finished |= matches!(event, AgentEvent::Finished { .. });
            // Nobody listens: `tree` kills it all on return.
            if tx.send(event).await.is_err() {
                return Ok(());
            }
        }
    }
    let status = child.wait().await;
    // It was reaped, so its pid may be reused.
    tree.0 = None;
    if !finished {
        let status = status?;
        let ended = AgentEvent::Finished {
            ok: status.success(),
            summary: Some(format!("{name} exited: {status}")),
        };
        let _ = tx.send(ended).await;
    }
    Ok(())
}

/// Kills a process and everything it started when dropped, unless emptied.
/// Held over a running agent so a cancelled (dropped) run takes its tools'
/// processes with it: claude starts each Bash command in a process group of
/// its own, so killing the agent's group would miss them.
struct Tree(Option<u32>);

impl Drop for Tree {
    fn drop(&mut self) {
        if let Some(pid) = self.0 {
            kill_tree(pid);
        }
    }
}

/// Kills `pid` and its descendants, found by parent pid. Best effort: a
/// process started after the snapshot survives.
pub fn kill_tree(pid: u32) {
    use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System};
    let mut sys = System::new();
    sys.refresh_processes_specifics(ProcessesToUpdate::All, true, ProcessRefreshKind::nothing());
    let mut tree = vec![Pid::from_u32(pid)];
    let mut i = 0;
    while i < tree.len() {
        let parent = tree[i];
        let born = sys.process(parent).map_or(0, |p| p.start_time());
        // Started after its parent: Windows keeps a dead parent's pid on its
        // children, so an older process naming a reused pid is not one.
        let kids = sys
            .processes()
            .iter()
            .filter(|(_, p)| p.parent() == Some(parent) && p.start_time() >= born);
        tree.extend(kids.map(|(pid, _)| *pid));
        i += 1;
    }
    for pid in tree {
        if let Some(p) = sys.process(pid) {
            p.kill();
        }
    }
}

/// `Err` naming the first entry that can't become a permission rule: folders
/// must be absolute and not `/`; commands are plain words, e.g. "cargo test".
pub fn check(p: &Permissions) -> Result<(), String> {
    for f in &p.folders {
        let path = Path::new(f);
        if !path.is_absolute() || path.parent().is_none() {
            return Err(format!("folder {f:?}: must be an absolute path below /"));
        }
    }
    for c in &p.commands {
        let plain = |ch: char| ch.is_ascii_alphanumeric() || "-_./:=@+ ".contains(ch);
        if c.trim() != c
            || c.is_empty()
            || c.starts_with('-')
            || c.contains("  ")
            || !c.chars().all(plain)
        {
            return Err(format!("command {c:?}: use words like \"python3\" or \"git log\""));
        }
    }
    Ok(())
}

/// Whether `bin` can be run from `PATH`.
pub fn which(bin: &str) -> bool {
    std::env::var_os("PATH")
        .is_some_and(|path| std::env::split_paths(&path).any(|dir| executable(&dir.join(bin))))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `events` without tool ids and usage detail.
    pub(super) fn plain(events: Vec<AgentEvent>) -> Vec<AgentEvent> {
        use AgentEvent::{ToolResultMeta, ToolUseMeta, UsageDetail};
        let detail = |e: &AgentEvent| matches!(e, ToolUseMeta { .. } | ToolResultMeta { .. } | UsageDetail(_));
        events.into_iter().filter(|e| !detail(e)).collect()
    }

    /// Whether `pid` still runs (a zombie waiting to be reaped doesn't count).
    #[cfg(unix)]
    fn alive(pid: u32) -> bool {
        use sysinfo::{Pid, ProcessRefreshKind, ProcessStatus, ProcessesToUpdate, System};
        let mut sys = System::new();
        let pid = Pid::from_u32(pid);
        let kind = ProcessRefreshKind::nothing();
        sys.refresh_processes_specifics(ProcessesToUpdate::Some(&[pid]), true, kind);
        sys.process(pid)
            .is_some_and(|p| p.status() != ProcessStatus::Zombie)
    }

    #[cfg(unix)]
    #[test]
    fn a_dropped_tree_kills_grandchildren_in_their_own_process_group() {
        use std::io::BufRead;
        // `set -m`: the background sleep gets a process group of its own, like claude's Bash calls.
        let mut sh = std::process::Command::new("sh")
            .args(["-c", "set -m; sleep 37 & echo $!; wait"])
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut line = String::new();
        std::io::BufReader::new(sh.stdout.take().unwrap())
            .read_line(&mut line)
            .unwrap();
        let sleep: u32 = line.trim().parse().unwrap();
        drop(Tree(None));
        assert!(alive(sleep));
        drop(Tree(Some(sh.id())));
        sh.wait().unwrap();
        let gone = (0..50).any(|_| {
            std::thread::sleep(std::time::Duration::from_millis(20));
            !alive(sleep)
        });
        assert!(gone, "sleep {sleep} outlived its tree");
    }

    /// Cancelling a run drops its future: what the agent started dies too.
    #[cfg(unix)]
    #[tokio::test]
    async fn a_dropped_run_takes_its_processes_with_it() {
        let (tx, mut rx) = mpsc::channel(4);
        let mut sh = Command::new("sh");
        sh.args(["-c", "set -m; sleep 37 & echo $!; wait"]);
        let said = |line: &str| vec![AgentEvent::Text { text: line.into() }];
        let run = stream("sh", sh, RunOpts::default(), tx, said);
        let sleep: u32 = tokio::select! {
            _ = run => panic!("the run ended"),
            Some(AgentEvent::Text { text }) = rx.recv() => text.parse().unwrap(),
        };
        let gone = (0..50).any(|_| {
            std::thread::sleep(std::time::Duration::from_millis(20));
            !alive(sleep)
        });
        assert!(gone, "sleep {sleep} outlived its run");
    }

    /// The events `sh -c script` ends with, read as claude's.
    #[cfg(unix)]
    async fn streamed(script: &str) -> Vec<AgentEvent> {
        let (tx, mut rx) = mpsc::channel(64);
        let mut sh = Command::new("sh");
        sh.args(["-c", script]);
        let mut parser = claude::Parser::default();
        stream("sh", sh, RunOpts::default(), tx, |l| parser.line(l))
            .await
            .unwrap();
        std::iter::from_fn(|| rx.try_recv().ok()).collect()
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_run_that_reports_no_end_ends_with_its_exit_status() {
        let [AgentEvent::Finished { ok: false, summary }] = &streamed("exit 3").await[..] else {
            panic!()
        };
        assert_eq!(summary.as_deref(), Some("sh exited: exit status: 3"));
        // One it did report stands, whatever the exit status.
        let said = r#"echo '{"type":"result","subtype":"success","result":"ok"}'; exit 3"#;
        let events = streamed(said).await;
        let ends = |e: &&AgentEvent| matches!(e, AgentEvent::Finished { .. });
        let ends: Vec<_> = events.iter().filter(ends).collect();
        assert!(matches!(ends[..], [AgentEvent::Finished { ok: true, .. }]), "{events:?}");
    }

    #[test]
    fn check_refuses_entries_that_widen_or_inject_rules() {
        let with = |folders: &[&str], commands: &[&str]| Permissions {
            folders: folders.iter().map(|s| s.to_string()).collect(),
            commands: commands.iter().map(|s| s.to_string()).collect(),
        };
        // Absolute on this platform: `/u/…` is relative on Windows.
        let folder = if cfg!(windows) { r"C:\u\assets" } else { "/u/assets" };
        let ok = with(&[folder], &["python3", "git log", "./make.sh"]);
        assert_eq!(check(&ok), Ok(()));
        for f in ["/", "assets", "~/assets", ""] {
            assert!(check(&with(&[f], &[])).is_err(), "{f:?}");
        }
        for c in ["", "*", "git *", "rm -rf /;", "python3 (x)", " python3", "-x", "a,b", "a  b"] {
            assert!(check(&with(&[], &[c])).is_err(), "{c:?}");
        }
    }
}
