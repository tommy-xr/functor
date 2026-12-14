//! Draft PRs of a run's change to Functor itself (D49). The agent makes the
//! change on a feedback branch in a worktree of `functor_repo`; its sandbox
//! cannot reach GitHub's API, so the app pushes that branch and opens the
//! PR with the user's own `gh` login, which setting `functor_repo` allows.
//!
//! Guardrails: only `app/feedback-*` branches, from a worktree of the
//! checkout (never the checkout itself); never a branch origin already has
//! at another commit, never forced; always a draft, on origin's repo.

use std::path::{Path, PathBuf};
use std::time::Duration;

use tokio::process::Command;

/// The only branches pushed.
pub const BRANCH_PREFIX: &str = "app/feedback-";
/// `gh` to run instead of the one on `PATH` (tests: a fake).
const GH_ENV: &str = "FUNCTOR_APP_GH";
/// Pushing and opening the PR, at most.
pub const TIMEOUT: Duration = Duration::from_secs(120);

/// A draft PR the app opened.
#[derive(Debug, PartialEq, Eq)]
pub struct DraftPr {
    pub url: String,
    pub branch: String,
}

/// Pushes the feedback branch checked out in `worktree`, a worktree of
/// `repo`, and opens it as a draft PR titled `title`; one at a time.
pub async fn open(
    repo: Option<&Path>,
    worktree: &str,
    title: &str,
    body: &str,
) -> Result<DraftPr, String> {
    static ONE: std::sync::OnceLock<tokio::sync::Mutex<()>> = std::sync::OnceLock::new();
    let _one = ONE.get_or_init(Default::default).lock().await;
    let gh = std::env::var_os(GH_ENV).map_or_else(|| PathBuf::from("gh"), PathBuf::from);
    let opened = open_with(&gh, repo, worktree, title, body);
    let secs = TIMEOUT.as_secs();
    (tokio::time::timeout(TIMEOUT, opened).await)
        .unwrap_or_else(|_| Err(format!("pushing and opening the PR took over {secs}s")))
}

async fn open_with(
    gh: &Path,
    repo: Option<&Path>,
    worktree: &str,
    title: &str,
    body: &str,
) -> Result<DraftPr, String> {
    let repo = repo.ok_or(
        "functor_repo is not set, so no Functor PR can be opened: tell the user it needs \
         a Functor change, and that setting functor_repo lets you make it",
    )?;
    let title = title.trim();
    if title.is_empty() {
        return Err("give the PR a title".to_string());
    }
    let canonical = |p: &Path| std::fs::canonicalize(p).map_err(|e| format!("{}: {e}", p.display()));
    let dir = canonical(Path::new(worktree))?;
    // One git for all four: its top, its repo's `.git`, HEAD, and HEAD's ref.
    let args = ["--path-format=absolute", "--show-toplevel", "--git-common-dir", "HEAD"];
    let found = git(&dir, &[&["rev-parse"], &args[..], &["--symbolic-full-name", "HEAD"]].concat()).await?;
    let [top, common, head, head_ref] = found.lines().collect::<Vec<_>>()[..] else {
        return Err(format!("{worktree}: git rev-parse said {found:?}"));
    };
    let (top, head) = (PathBuf::from(top), head.to_string());
    let of_repo = std::fs::canonicalize(common).ok().zip(std::fs::canonicalize(repo.join(".git")).ok());
    if !of_repo.is_some_and(|(a, b)| a == b) {
        return Err(format!("{worktree} is not a worktree of functor_repo ({})", repo.display()));
    }
    if canonical(&top)? == canonical(repo)? {
        return Err(format!(
            "{worktree} is functor_repo's own checkout: push only from a new worktree of it"
        ));
    }
    let branch = (head_ref.strip_prefix("refs/heads/"))
        .ok_or(format!("{worktree} has no branch checked out"))?
        .to_string();
    if branch.len() <= BRANCH_PREFIX.len() || !branch.starts_with(BRANCH_PREFIX) {
        return Err(format!("only {BRANCH_PREFIX}* branches are pushed, not {branch}"));
    }
    if !git(&top, &["status", "--porcelain"]).await?.is_empty() {
        return Err(format!("{worktree} has uncommitted changes: commit them first"));
    }
    let url = git(&top, &["config", "--get", "remote.origin.url"]).await
        .map_err(|_| "the checkout has no origin remote".to_string())?;
    let slug = github_repo(&url).ok_or(format!("origin is not a GitHub repository: {url}"))?;
    let ref_name = format!("refs/heads/{branch}");
    let remote = git(&top, &["ls-remote", "--heads", "origin", &ref_name]).await?;
    match remote.split_whitespace().next() {
        // Not there yet: a plain push makes it, which never moves another branch.
        None => {
            let spec = format!("{ref_name}:{ref_name}");
            git(&top, &["push", "--set-upstream", "origin", &spec]).await?;
        }
        // Pushed before (a retry after the PR step failed): nothing to push.
        Some(sha) if sha == head => {}
        Some(_) => {
            return Err(format!(
                "origin already has {branch} at another commit; it is never pushed over: \
                 commit on a new {BRANCH_PREFIX}* branch"
            ))
        }
    }
    let base = git(&top, &["symbolic-ref", "--short", "refs/remotes/origin/HEAD"]).await;
    let base = base.ok().and_then(|b| b.strip_prefix("origin/").map(str::to_string));
    let base = base.unwrap_or_else(|| "main".to_string());
    let args = ["pr", "create", "--draft", "--repo", &slug, "--base", &base, "--head", &branch];
    let out = Command::new(gh)
        .args(args)
        .args(["--title", title, "--body", body])
        .current_dir(&top)
        .env("GH_PROMPT_DISABLED", "1")
        .stdin(std::process::Stdio::null())
        .kill_on_drop(true)
        .output()
        .await
        .map_err(|e| format!("cannot run gh: {e}"))?;
    let stdout = String::from_utf8_lossy(&out.stdout);
    let prefix = format!("https://github.com/{slug}/pull/");
    let pr = stdout.lines().map(str::trim).find(|l| l.starts_with(&prefix));
    match (out.status.success(), pr) {
        (true, Some(url)) => Ok(DraftPr {
            url: url.to_string(),
            branch,
        }),
        _ => {
            let err = String::from_utf8_lossy(&out.stderr);
            let why = err.lines().chain(stdout.lines()).find(|l| !l.trim().is_empty());
            Err(format!(
                "pushed {branch}, but gh pr create failed: {}",
                why.unwrap_or("no output")
            ))
        }
    }
}

/// `owner/name` of a GitHub remote URL (https, ssh or scp-like).
fn github_repo(url: &str) -> Option<String> {
    let rest = ["https://github.com/", "ssh://git@github.com/", "git@github.com:"]
        .iter()
        .find_map(|p| url.strip_prefix(p))?;
    let rest = rest.trim_end_matches('/');
    let rest = rest.strip_suffix(".git").unwrap_or(rest);
    let (owner, name) = rest.split_once('/')?;
    let plain = |s: &str| {
        !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c))
    };
    (plain(owner) && plain(name)).then(|| format!("{owner}/{name}"))
}

/// `git args` in `dir`: its trimmed output, or why it failed.
async fn git(dir: &Path, args: &[&str]) -> Result<String, String> {
    let mut command = Command::new("git");
    command.arg("-C").arg(dir).args(args);
    for var in crate::changes::REPO_ENV {
        command.env_remove(var);
    }
    let out = command
        .env("GIT_TERMINAL_PROMPT", "0")
        .stdin(std::process::Stdio::null())
        .kill_on_drop(true)
        .output()
        .await
        .map_err(|e| format!("cannot run git: {e}"))?;
    match out.status.success() {
        true => Ok(String::from_utf8_lossy(&out.stdout).trim().to_string()),
        false => {
            let err = String::from_utf8_lossy(&out.stderr);
            let first = err.lines().find(|l| !l.trim().is_empty()).unwrap_or("failed");
            Err(format!("git {}: {first}", args[0]))
        }
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    /// `git` as the fixtures run it: no user config, a fixed identity.
    fn sh_git(dir: &Path, args: &[&str]) -> String {
        let out = std::process::Command::new("git")
            .arg("-C")
            .arg(dir)
            .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
            .args(args)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .output()
            .unwrap();
        assert!(out.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&out.stderr));
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    }

    /// A checkout whose origin claims to be GitHub's `test/functor` but is a
    /// local bare repo (`insteadOf`, `pushurl`), with a feedback worktree holding one
    /// commit, and a fake `gh` logging its arguments.
    struct Fixture {
        _tmp: tempfile::TempDir,
        repo: PathBuf,
        origin: PathBuf,
        wt: PathBuf,
        gh: PathBuf,
        log: PathBuf,
    }

    fn fixture(gh_exit: u8) -> Fixture {
        let tmp = tempfile::tempdir().unwrap();
        let root = std::fs::canonicalize(tmp.path()).unwrap();
        let (repo, origin) = (root.join("functor"), root.join("origin.git"));
        std::fs::create_dir_all(&repo).unwrap();
        sh_git(&root, &["init", "-q", "--bare", "-b", "main", "origin.git"]);
        sh_git(&repo, &["init", "-q", "-b", "main"]);
        std::fs::write(repo.join("a.txt"), "a").unwrap();
        sh_git(&repo, &["add", "-A"]);
        sh_git(&repo, &["commit", "-qm", "init"]);
        let fake = "https://github.com/test/functor.git";
        sh_git(&repo, &["remote", "add", "origin", fake]);
        let rewrite = format!("url.{}.insteadOf", origin.display());
        sh_git(&repo, &["config", &rewrite, fake]);
        // Explicit, so no `pushInsteadOf` of the user's could push to GitHub.
        sh_git(&repo, &["config", "remote.origin.pushurl", &origin.to_string_lossy()]);
        sh_git(&repo, &["push", "-q", "origin", "main"]);
        let wt = repo.join(".worktrees/feedback-x");
        sh_git(&repo, &["worktree", "add", "-q", "-b", "app/feedback-x", ".worktrees/feedback-x"]);
        std::fs::write(wt.join("b.txt"), "b").unwrap();
        sh_git(&wt, &["add", "-A"]);
        sh_git(&wt, &["commit", "-qm", "fix: b"]);
        let (gh, log) = (root.join("gh"), root.join("gh.log"));
        let script = format!(
            "#!/bin/sh\nprintf '%s\\n' \"$@\" > '{}'\necho https://github.com/test/functor/pull/7\nexit {gh_exit}\n",
            log.display()
        );
        std::fs::write(&gh, script).unwrap();
        std::fs::set_permissions(&gh, std::fs::Permissions::from_mode(0o755)).unwrap();
        Fixture { _tmp: tmp, repo, origin, wt, gh, log }
    }

    async fn open_at(f: &Fixture, repo: Option<&Path>, wt: &Path) -> Result<DraftPr, String> {
        open_with(&f.gh, repo, &wt.to_string_lossy(), "fix: b", "Why.").await
    }

    #[tokio::test]
    async fn a_feedback_branch_is_pushed_and_opened_as_a_draft() {
        let f = fixture(0);
        let pr = open_at(&f, Some(&f.repo), &f.wt).await.unwrap();
        let url = "https://github.com/test/functor/pull/7".to_string();
        assert_eq!(pr, DraftPr { url, branch: "app/feedback-x".into() });
        let pushed = sh_git(&f.origin, &["rev-parse", "app/feedback-x"]);
        assert_eq!(pushed, sh_git(&f.wt, &["rev-parse", "HEAD"]));
        let args = std::fs::read_to_string(&f.log).unwrap();
        let args: Vec<&str> = args.lines().collect();
        let want = ["pr", "create", "--draft", "--repo", "test/functor", "--base", "main"];
        assert_eq!(args[..7], want);
        assert_eq!(args[7..], ["--head", "app/feedback-x", "--title", "fix: b", "--body", "Why."]);
        // Again (the PR step failed before): nothing to push, the PR is asked for again.
        assert!(open_at(&f, Some(&f.repo), &f.wt).await.is_ok());
        // Main is as it was.
        assert_eq!(sh_git(&f.origin, &["log", "--format=%s", "main"]), "init");
    }

    #[tokio::test]
    async fn the_guardrails_refuse_before_anything_is_pushed() {
        let f = fixture(0);
        let refused = |r: Result<DraftPr, String>| r.unwrap_err();
        let unset = refused(open_at(&f, None, &f.wt).await);
        assert!(unset.starts_with("functor_repo is not set"), "{unset}");
        // The checkout itself, on main.
        let own = refused(open_at(&f, Some(&f.repo), &f.repo).await);
        assert!(own.contains("functor_repo's own checkout"), "{own}");
        // A repo that is not the checkout's.
        let other = refused(open_at(&f, Some(&f.origin), &f.wt).await);
        assert!(other.contains("is not a worktree of functor_repo"), "{other}");
        // Another branch name.
        let wt2 = f.repo.join(".worktrees/other");
        sh_git(&f.repo, &["worktree", "add", "-q", "-b", "fix/other", ".worktrees/other"]);
        let named = refused(open_at(&f, Some(&f.repo), &wt2).await);
        assert_eq!(named, "only app/feedback-* branches are pushed, not fix/other");
        // Uncommitted work.
        std::fs::write(f.wt.join("c.txt"), "c").unwrap();
        let dirty = refused(open_at(&f, Some(&f.repo), &f.wt).await);
        assert!(dirty.contains("uncommitted changes"), "{dirty}");
        std::fs::remove_file(f.wt.join("c.txt")).unwrap();
        // Origin has the branch at another commit: never pushed over.
        let elsewhere = f.repo.join(".worktrees/feedback-y");
        let add = ["worktree", "add", "-q", "-b", "app/feedback-y", ".worktrees/feedback-y"];
        sh_git(&f.repo, &add);
        sh_git(&elsewhere, &["push", "-q", "origin", "app/feedback-y"]);
        sh_git(&elsewhere, &["commit", "-q", "--allow-empty", "-m", "later"]);
        let over = refused(open_at(&f, Some(&f.repo), &elsewhere).await);
        assert!(over.contains("never pushed over"), "{over}");
        // None of it pushed anything or ran gh.
        let heads = sh_git(&f.origin, &["for-each-ref", "--format=%(refname:short)"]);
        assert_eq!(heads.lines().collect::<Vec<_>>(), ["app/feedback-y", "main"]);
        assert!(!f.log.exists());
    }

    #[tokio::test]
    async fn a_failed_gh_says_the_branch_was_pushed() {
        let f = fixture(1);
        let err = open_at(&f, Some(&f.repo), &f.wt).await.unwrap_err();
        assert!(err.starts_with("pushed app/feedback-x, but gh pr create failed"), "{err}");
    }

    #[test]
    fn github_remotes_name_their_repo() {
        for url in [
            "https://github.com/tommy-xr/functor.git",
            "https://github.com/tommy-xr/functor",
            "git@github.com:tommy-xr/functor.git",
            "ssh://git@github.com/tommy-xr/functor.git",
        ] {
            assert_eq!(github_repo(url).as_deref(), Some("tommy-xr/functor"), "{url}");
        }
        for url in ["/tmp/origin.git", "https://gitlab.com/a/b.git", "https://github.com/a"] {
            assert_eq!(github_repo(url), None, "{url}");
        }
    }
}
