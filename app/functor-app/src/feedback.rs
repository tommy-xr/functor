//! Draft PRs of a run's change to Functor itself (D49). The agent makes the
//! change on a feedback branch in a worktree of `functor_repo`; its sandbox
//! cannot reach GitHub's API, so the app pushes that branch and opens the
//! PR with the user's own `gh` login, which setting `functor_repo` allows.
//!
//! Guardrails: only `app/feedback-*` branches, from a worktree of the
//! checkout (never the checkout itself); never a branch origin already has
//! at another commit, never forced; always a draft, on origin's repo; and
//! never git that runs the checkout's config or hooks, which the run can write.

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
    static ONE: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
    let _one =
        (ONE.try_lock()).map_err(|_| "a draft PR is being opened already: try again once it is")?;
    let gh = std::env::var_os(GH_ENV).map_or_else(|| PathBuf::from("gh"), PathBuf::from);
    let opened = open_with(&gh, &[], repo, worktree, title, body);
    let secs = TIMEOUT.as_secs();
    (tokio::time::timeout(TIMEOUT, opened).await)
        .unwrap_or_else(|_| Err(format!("pushing and opening the PR took over {secs}s")))
}

/// [`open`] with `gh`, and `env` for the git that pushes (tests: a fake origin).
async fn open_with(
    gh: &Path,
    env: &[(String, String)],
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
    let canonical =
        |p: &Path| std::fs::canonicalize(p).map_err(|e| format!("{}: {e}", p.display()));
    let dir = canonical(Path::new(worktree))?;
    let dot_git = canonical(&repo.join(".git"))?;
    // Only reads from here on: the run can write the checkout's config and
    // hooks, so nothing that runs what they name (status, fetch, push) runs there.
    let args = ["rev-parse", "--path-format=absolute", "--git-dir", "HEAD"];
    let found = git(
        &dir,
        &[],
        &[&args[..], &["--symbolic-full-name", "HEAD"]].concat(),
    )
    .await?;
    let [git_dir, head, head_ref] = found.lines().collect::<Vec<_>>()[..] else {
        return Err(format!("{worktree}: git rev-parse said {found:?}"));
    };
    // A linked worktree's git dir is `<repo>/.git/worktrees/<name>`.
    let git_dir = canonical(Path::new(git_dir))?;
    if git_dir == dot_git {
        return Err(format!(
            "{worktree} is functor_repo's own checkout: push only from a new worktree of it"
        ));
    }
    if git_dir.parent() != Some(dot_git.join("worktrees").as_path()) {
        return Err(format!(
            "{worktree} is not a worktree of functor_repo ({})",
            repo.display()
        ));
    }
    let branch = (head_ref.strip_prefix("refs/heads/"))
        .ok_or(format!("{worktree} has no branch checked out"))?
        .to_string();
    if branch.len() <= BRANCH_PREFIX.len() || !branch.starts_with(BRANCH_PREFIX) {
        return Err(format!(
            "only {BRANCH_PREFIX}* branches are pushed, not {branch}"
        ));
    }
    let url = (git(repo, &[], &["config", "--get", "remote.origin.url"]).await)
        .map_err(|_| "the checkout has no origin remote".to_string())?;
    let slug = github_repo(&url).ok_or(format!("origin is not a GitHub repository: {url}"))?;
    let base = git(
        repo,
        &[],
        &["symbolic-ref", "--short", "refs/remotes/origin/HEAD"],
    )
    .await;
    let base = base
        .ok()
        .and_then(|b| b.strip_prefix("origin/").map(str::to_string));
    let base = base.unwrap_or_else(|| "main".to_string());

    // Pushed from a new bare repo of the app's, borrowing the checkout's
    // objects: only the user's own config applies, with their credentials.
    let scratch = Scratch::new()?;
    let push_repo = scratch.0.join("push.git");
    git(
        &scratch.0,
        env,
        &["init", "-q", "--bare", &push_repo.to_string_lossy()],
    )
    .await?;
    let alternates = format!("{}\n", dot_git.join("objects").display());
    std::fs::write(push_repo.join("objects/info/alternates"), alternates)
        .map_err(|e| format!("cannot set up the push: {e}"))?;
    let ref_name = format!("refs/heads/{branch}");
    let remote = git(&push_repo, env, &["ls-remote", "--heads", &url, &ref_name]).await?;
    match remote.split_whitespace().next() {
        // Not there yet: a plain push of the commit checked makes it.
        None => {
            let spec = format!("{head}:{ref_name}");
            git(
                &push_repo,
                env,
                &["push", "--quiet", "--no-verify", &url, &spec],
            )
            .await?;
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
    // Outside the checkout: `--repo` and `--head` say all gh needs.
    let args = [
        "pr", "create", "--draft", "--repo", &slug, "--base", &base, "--head", &branch,
    ];
    let out = Command::new(gh)
        .args(args)
        .args(["--title", title, "--body", body])
        .current_dir(&scratch.0)
        .env("GH_PROMPT_DISABLED", "1")
        .stdin(std::process::Stdio::null())
        .kill_on_drop(true)
        .output()
        .await
        .map_err(|e| format!("cannot run gh: {e}"))?;
    let (stdout, stderr) = (
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr),
    );
    // Also on a failure saying the branch's PR already exists (a retry).
    let pull = stdout
        .lines()
        .chain(stderr.lines())
        .map(str::trim)
        .find(|l| pr_url(l));
    match pull {
        Some(url) => Ok(DraftPr {
            url: url.to_string(),
            branch,
        }),
        None => {
            let why = stderr
                .lines()
                .chain(stdout.lines())
                .find(|l| !l.trim().is_empty());
            Err(format!(
                "pushed {branch}, but gh pr create failed: {}",
                why.unwrap_or("no output")
            ))
        }
    }
}

/// Whether `line` is a GitHub PR's URL, e.g. `https://github.com/o/r/pull/7`.
fn pr_url(line: &str) -> bool {
    let Some(rest) = line.strip_prefix("https://github.com/") else {
        return false;
    };
    let parts: Vec<&str> = rest.split('/').collect();
    matches!(parts[..], [_, _, "pull", n] if !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
}

/// A new directory of the app's, removed when dropped.
struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Result<Self, String> {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("functor-app-pr-{}-{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).map_err(|e| format!("cannot set up the push: {e}"))?;
        Ok(Self(dir))
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// `owner/name` of a GitHub remote URL (https, ssh or scp-like).
fn github_repo(url: &str) -> Option<String> {
    let rest = [
        "https://github.com/",
        "ssh://git@github.com/",
        "git@github.com:",
    ]
    .iter()
    .find_map(|p| url.strip_prefix(p))?;
    let rest = rest.trim_end_matches('/');
    let rest = rest.strip_suffix(".git").unwrap_or(rest);
    let (owner, name) = rest.split_once('/')?;
    let plain = |s: &str| {
        !s.is_empty()
            && s.chars()
                .all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c))
    };
    (plain(owner) && plain(name)).then(|| format!("{owner}/{name}"))
}

/// `git args` in `dir`, with `env`: its trimmed output, or why it failed.
async fn git(dir: &Path, env: &[(String, String)], args: &[&str]) -> Result<String, String> {
    let mut command = Command::new("git");
    command.arg("-C").arg(dir).args(args);
    command.envs(env.iter().map(|(k, v)| (k, v)));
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
            let first = err
                .lines()
                .find(|l| !l.trim().is_empty())
                .unwrap_or("failed");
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
        assert!(
            out.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    }

    fn script(path: &Path, text: &str) {
        std::fs::write(path, format!("#!/bin/sh\n{text}")).unwrap();
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
    }

    const FAKE: &str = "https://github.com/test/functor.git";
    const PR: &str = "https://github.com/test/functor/pull/7";

    /// A checkout whose origin claims to be GitHub's `test/functor`, with a
    /// feedback worktree holding one commit; the push's git (`env`: no user
    /// config) reaches a local bare repo instead; a fake `gh` logs its arguments.
    struct Fixture {
        _tmp: tempfile::TempDir,
        root: PathBuf,
        repo: PathBuf,
        origin: PathBuf,
        wt: PathBuf,
        env: Vec<(String, String)>,
        gh: PathBuf,
        log: PathBuf,
    }

    fn fixture() -> Fixture {
        let tmp = tempfile::tempdir().unwrap();
        let root = std::fs::canonicalize(tmp.path()).unwrap();
        let (repo, origin) = (root.join("functor"), root.join("origin.git"));
        std::fs::create_dir_all(&repo).unwrap();
        sh_git(&root, &["init", "-q", "--bare", "-b", "main", "origin.git"]);
        sh_git(&repo, &["init", "-q", "-b", "main"]);
        std::fs::write(repo.join("a.txt"), "a").unwrap();
        sh_git(&repo, &["add", "-A"]);
        sh_git(&repo, &["commit", "-qm", "init"]);
        sh_git(&repo, &["remote", "add", "origin", FAKE]);
        sh_git(&repo, &["push", "-q", &origin.to_string_lossy(), "main"]);
        let wt = repo.join(".worktrees/feedback-x");
        sh_git(
            &repo,
            &[
                "worktree",
                "add",
                "-q",
                "-b",
                "app/feedback-x",
                ".worktrees/feedback-x",
            ],
        );
        std::fs::write(wt.join("b.txt"), "b").unwrap();
        sh_git(&wt, &["add", "-A"]);
        sh_git(&wt, &["commit", "-qm", "fix: b"]);
        let env = [
            ("GIT_CONFIG_GLOBAL", "/dev/null".to_string()),
            ("GIT_CONFIG_NOSYSTEM", "1".to_string()),
            ("GIT_CONFIG_COUNT", "1".to_string()),
            (
                "GIT_CONFIG_KEY_0",
                format!("url.{}.insteadOf", origin.display()),
            ),
            ("GIT_CONFIG_VALUE_0", FAKE.to_string()),
        ];
        let env = env.map(|(k, v)| (k.to_string(), v)).to_vec();
        let (gh, log) = (root.join("gh"), root.join("gh.log"));
        script(
            &gh,
            &format!("printf '%s\\n' \"$@\" > '{}'\necho {PR}\n", log.display()),
        );
        Fixture {
            _tmp: tmp,
            root,
            repo,
            origin,
            wt,
            env,
            gh,
            log,
        }
    }

    async fn open_at(f: &Fixture, repo: Option<&Path>, wt: &Path) -> Result<DraftPr, String> {
        open_with(&f.gh, &f.env, repo, &wt.to_string_lossy(), "fix: b", "Why.").await
    }

    #[tokio::test]
    async fn a_feedback_branch_is_pushed_and_opened_as_a_draft() {
        let f = fixture();
        let pr = open_at(&f, Some(&f.repo), &f.wt).await.unwrap();
        assert_eq!(
            pr,
            DraftPr {
                url: PR.to_string(),
                branch: "app/feedback-x".into()
            }
        );
        let pushed = sh_git(&f.origin, &["rev-parse", "app/feedback-x"]);
        assert_eq!(pushed, sh_git(&f.wt, &["rev-parse", "HEAD"]));
        let args = std::fs::read_to_string(&f.log).unwrap();
        let args: Vec<&str> = args.lines().collect();
        let want = [
            "pr",
            "create",
            "--draft",
            "--repo",
            "test/functor",
            "--base",
            "main",
        ];
        assert_eq!(args[..7], want);
        assert_eq!(
            args[7..],
            [
                "--head",
                "app/feedback-x",
                "--title",
                "fix: b",
                "--body",
                "Why."
            ]
        );
        // Again (the PR step failed before): nothing to push, the PR is asked for again.
        assert!(open_at(&f, Some(&f.repo), &f.wt).await.is_ok());
        // Main is as it was.
        assert_eq!(sh_git(&f.origin, &["log", "--format=%s", "main"]), "init");
    }

    #[tokio::test]
    async fn the_guardrails_refuse_before_anything_is_pushed() {
        let f = fixture();
        let refused = |r: Result<DraftPr, String>| r.unwrap_err();
        let unset = refused(open_at(&f, None, &f.wt).await);
        assert!(unset.starts_with("functor_repo is not set"), "{unset}");
        // The checkout itself, on main, or a folder posing as it.
        let own = refused(open_at(&f, Some(&f.repo), &f.repo).await);
        assert!(own.contains("functor_repo's own checkout"), "{own}");
        let posing = f.root.join("posing");
        std::fs::create_dir(&posing).unwrap();
        std::fs::write(
            posing.join(".git"),
            format!("gitdir: {}/.git\n", f.repo.display()),
        )
        .unwrap();
        let own = refused(open_at(&f, Some(&f.repo), &posing).await);
        assert!(own.contains("functor_repo's own checkout"), "{own}");
        // A worktree of another repo.
        let other = refused(open_at(&f, Some(&f.wt), &f.wt).await);
        assert!(
            other.contains("is not a worktree of functor_repo"),
            "{other}"
        );
        // Another branch name.
        let wt2 = f.repo.join(".worktrees/other");
        sh_git(
            &f.repo,
            &[
                "worktree",
                "add",
                "-q",
                "-b",
                "fix/other",
                ".worktrees/other",
            ],
        );
        let named = refused(open_at(&f, Some(&f.repo), &wt2).await);
        assert_eq!(
            named,
            "only app/feedback-* branches are pushed, not fix/other"
        );
        // Origin has the branch at another commit: never pushed over.
        let elsewhere = f.repo.join(".worktrees/feedback-y");
        let add = [
            "worktree",
            "add",
            "-q",
            "-b",
            "app/feedback-y",
            ".worktrees/feedback-y",
        ];
        sh_git(&f.repo, &add);
        sh_git(
            &elsewhere,
            &["push", "-q", &f.origin.to_string_lossy(), "app/feedback-y"],
        );
        sh_git(
            &elsewhere,
            &["commit", "-q", "--allow-empty", "-m", "later"],
        );
        let over = refused(open_at(&f, Some(&f.repo), &elsewhere).await);
        assert!(over.contains("never pushed over"), "{over}");
        // None of it pushed anything or ran gh.
        let heads = sh_git(&f.origin, &["for-each-ref", "--format=%(refname:short)"]);
        assert_eq!(
            heads.lines().collect::<Vec<_>>(),
            ["app/feedback-y", "main"]
        );
        assert!(!f.log.exists());
    }

    /// The run can write the checkout's config: hooks, an fsmonitor or a
    /// push URL there never run or apply with the user's credentials.
    #[tokio::test]
    async fn the_checkouts_own_config_never_runs() {
        let f = fixture();
        let ran = f.root.join("ran");
        let hooks = f.root.join("hooks");
        std::fs::create_dir(&hooks).unwrap();
        let touch = format!("touch '{}'\n", ran.display());
        script(&hooks.join("pre-push"), &touch);
        script(&f.root.join("monitor"), &touch);
        sh_git(
            &f.repo,
            &["config", "core.hooksPath", &hooks.to_string_lossy()],
        );
        sh_git(
            &f.repo,
            &[
                "config",
                "core.fsmonitor",
                &f.root.join("monitor").to_string_lossy(),
            ],
        );
        sh_git(
            &f.repo,
            &["config", "remote.origin.pushurl", "/nowhere.git"],
        );
        open_at(&f, Some(&f.repo), &f.wt).await.unwrap();
        assert!(!ran.exists());
        sh_git(&f.origin, &["rev-parse", "app/feedback-x"]);
    }

    #[tokio::test]
    async fn gh_failing_names_the_pushed_branch_unless_the_pr_exists() {
        let f = fixture();
        script(&f.gh, "echo 'HTTP 422: Validation Failed' >&2\nexit 1\n");
        let err = open_at(&f, Some(&f.repo), &f.wt).await.unwrap_err();
        assert_eq!(
            err,
            "pushed app/feedback-x, but gh pr create failed: HTTP 422: Validation Failed"
        );
        // A retry: gh says the branch's PR exists, and where.
        let exists = format!("echo 'a pull request for branch \"app/feedback-x\" already exists:' >&2\necho {PR} >&2\nexit 1\n");
        script(&f.gh, &exists);
        assert_eq!(open_at(&f, Some(&f.repo), &f.wt).await.unwrap().url, PR);
    }

    #[test]
    fn github_urls_name_their_repo_or_pr() {
        for url in [
            "https://github.com/tommy-xr/functor.git",
            "https://github.com/tommy-xr/functor",
            "git@github.com:tommy-xr/functor.git",
            "ssh://git@github.com/tommy-xr/functor.git",
        ] {
            assert_eq!(
                github_repo(url).as_deref(),
                Some("tommy-xr/functor"),
                "{url}"
            );
        }
        for url in [
            "/tmp/origin.git",
            "https://gitlab.com/a/b.git",
            "https://github.com/a",
        ] {
            assert_eq!(github_repo(url), None, "{url}");
        }
        assert!(pr_url("https://github.com/Tommy-XR/Functor/pull/12"));
        for line in [
            "https://github.com/o/r/pull/",
            "https://github.com/o/r/issues/1",
            "x https://github.com/o/r/pull/1",
        ] {
            assert!(!pr_url(line), "{line}");
        }
    }
}
