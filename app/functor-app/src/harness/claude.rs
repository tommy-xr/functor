//! Claude Code: `claude -p <prompt> --output-format stream-json --verbose --include-partial-messages`.

use std::collections::{HashMap, HashSet};

use functor_app_core::tasks::{TokenUsage, UsageDetail, Usd};
use functor_app_core::{AgentEvent, Scope};
use serde_json::Value;
use tokio::process::Command;
use tokio::sync::mpsc;

use super::{Agent, BoxFut, Mcp, Permissions, RunOpts, MCP_SERVER, MCP_TOKEN_ENV};

#[derive(Default)]
pub struct ClaudeAgent {
    /// Extra CLI flags, e.g. `--tools ""` for a tool-less turn.
    pub extra_args: Vec<String>,
}

/// `--mcp-config` JSON offering `mcp` as [`MCP_SERVER`]. Claude expands the
/// env var in the header, so the token stays out of argv.
fn mcp_config(mcp: &Mcp) -> String {
    let config = serde_json::json!({"mcpServers": {MCP_SERVER: {
        "type": "http",
        "url": mcp.url,
        "headers": {"Authorization": format!("Bearer ${{{MCP_TOKEN_ENV}}}")},
        "timeout": super::MCP_CALL_WAIT.as_millis() as u64,
    }}});
    config.to_string()
}

/// The Bash sandbox: an allowed command (say `python3 -c ...`) can write only
/// the cwd, the folders and a temp dir, enforced by the OS; network stays
/// open. No unsandboxed retry, and no run at all where the sandbox can't
/// start (Linux without bubblewrap). Allowed commands still need their rule.
const SANDBOX: &str = r#"{"sandbox":{"enabled":true,"failIfUnavailable":true,"allowUnsandboxedCommands":false,"autoAllowBashIfSandboxed":false,"network":{"allowedDomains":["*"]}}}"#;

/// Flags for `p` (which passed `check`): edits auto-accepted in the cwd and
/// each folder, shell commands sandboxed to them; each command prefix goes to
/// `allowed`. Anything else is denied, as nobody can answer a prompt.
fn permission_args(p: &Permissions, allowed: &mut Vec<String>) -> Vec<String> {
    let mut a = ["--permission-mode", "acceptEdits"].map(String::from).to_vec();
    a.extend(sandbox_args(p));
    allowed.extend(p.commands.iter().map(|c| format!("Bash({c} *)")));
    a
}

fn sandbox_args(p: &Permissions) -> Vec<String> {
    let mut a = ["--settings", SANDBOX].map(String::from).to_vec();
    for f in &p.folders {
        a.extend(["--add-dir".into(), f.clone()]);
    }
    a
}

/// Told to a read-only run, so it keeps investigating past a denial.
const READ_ONLY_NOTE: &str = "This run is read-only: edits, and shell commands that could \
    change anything (writes, commits, `git config`), are denied. Read-only ones such as \
    `git log` and `ls` work.";

/// Flags for a read-only run in `p`'s folders. `dontAsk` denies what no rule
/// allows; claude itself allows reading files and read-only git. The user's
/// settings and MCP servers are left out, as their rules could allow more
/// (say `Bash(gh *)`), and so are `p`'s commands.
fn read_only_args(p: &Permissions) -> Vec<String> {
    let mut a = [
        "--permission-mode",
        "dontAsk",
        "--setting-sources=",
        "--strict-mcp-config",
        "--append-system-prompt",
        READ_ONLY_NOTE,
    ]
    .map(String::from)
    .to_vec();
    a.extend(sandbox_args(p));
    a
}

/// Denied by `no_merge`, whatever else allows them: merging a PR or moving
/// main (gh's merge, API merges, ref and file writes, gh aliases, pushes to
/// main or master), and the token a direct API call would need. Each matches
/// anywhere in a command, so wrappers (`sh -c "…"`, `xargs`, `cd x && …`) are
/// caught too, at the cost of some reads (`gh api …/merge`). Best effort: a
/// shell that reaches GitHub another way, say a script it writes, isn't.
const NO_MERGE: [&str; 16] = [
    "Bash(*gh pr merge*)",
    "Bash(*gh api*merge*)",
    "Bash(*gh api*Merge*)",
    "Bash(*gh api*PUT*)",
    "Bash(*gh api*git/refs*)",
    "Bash(*gh alias set*)",
    "Bash(*gh auth token*)",
    "Bash(*gh auth status*)",
    "Bash(*--show-token*)",
    "Bash(*credential fill*)",
    "Bash(*git*push*main)",
    "Bash(*git*push*main *)",
    "Bash(*git*push*master)",
    "Bash(*git*push*master *)",
    "Bash(*git*push*--mirror*)",
    "Bash(*git*push*--all*)",
];

/// Reads stream-json lines, with a running `Usage` and `UsageDetail`. Each
/// assistant API message repeats its usage on every content block line, so it
/// counts once per message id (latest line wins); the `result` line's session
/// totals replace the tally. Those lines carry the output count so far; the
/// main agent's `message_delta` has the final.
#[derive(Default)]
pub struct Parser {
    /// Latest usage per message id; lines of different messages may interleave.
    messages: HashMap<String, TokenUsage>,
    sent: Option<(u64, u64)>,
    /// The main agent's latest message: its id and usage.
    last: Option<(String, TokenUsage)>,
    /// The model `init` named, to find its context window in `result`.
    model: Option<String>,
    sent_detail: Option<UsageDetail>,
    /// Ids of tool calls `events` hid, so it can hide their results too.
    hidden: HashSet<String>,
    /// The call that started each subagent, by Claude's id for the subagent.
    subagents: HashMap<String, String>,
}

impl Parser {
    /// A subagent going on in the background, or ending. One that is sent a
    /// message after its end starts again under that call's id, while its own
    /// calls keep the first one's, so the first is what names it.
    fn background(&mut self, v: &Value) -> Option<AgentEvent> {
        if v["type"] != "system" {
            return None;
        }
        let task = v["task_id"].as_str()?;
        let running = match v["subtype"].as_str()? {
            "task_started" => {
                let call = v["tool_use_id"].as_str()?;
                self.subagents.entry(task.into()).or_insert_with(|| call.into());
                v["is_backgrounded"] == true
            }
            // It may move there later, or end with no notification.
            "task_updated" if v["patch"]["is_backgrounded"] == true => true,
            "task_updated" => match v["patch"]["status"].as_str()? {
                "completed" | "failed" | "killed" => false,
                _ => return None,
            },
            "task_notification" => false,
            _ => return None,
        };
        let id = self.subagents.get(task)?.clone();
        Some(AgentEvent::Background { id, running })
    }

    pub fn line(&mut self, line: &str) -> Vec<AgentEvent> {
        let Ok(v) = serde_json::from_str::<Value>(line) else {
            return vec![];
        };
        let mut out = events(&v, &mut self.hidden);
        out.extend(self.background(&v));
        let (total, detail) = match v["type"].as_str() {
            Some("system") if v["subtype"] == "init" => {
                self.model = v["model"].as_str().map(String::from);
                (None, None)
            }
            Some("assistant") => match tokens(&v["message"]["usage"]) {
                Some(t) => {
                    let id = v["message"]["id"].as_str().unwrap_or_default();
                    self.messages.insert(id.to_string(), t);
                    if v["parent_tool_use_id"].is_null() {
                        self.last = Some((id.to_string(), t));
                    }
                    let sum = sum(self.messages.values().copied());
                    (Some(sum), Some(self.detail(sum, &Value::Null)))
                }
                None => (None, None),
            },
            // The final usage of the main agent's latest message (subagents stream none).
            Some("stream_event") if v["event"]["type"] == "message_delta" => {
                let id = v["api_message_id"].as_str();
                match (&mut self.last, tokens(&v["event"]["usage"])) {
                    (Some((last, t)), Some(u)) if Some(last.as_str()) == id => *t = u,
                    _ => return out,
                }
                let tally = sum(self.messages.values().copied());
                (None, Some(self.detail(tally, &Value::Null)))
            }
            Some("result") => {
                // `modelUsage` counts subagents too; `usage` is the main agent's.
                let models = v["modelUsage"].as_object();
                let all = models.map(|m| sum(m.values().map(model_tokens)));
                let tally = sum(self.messages.values().copied());
                let detail = self.detail(all.unwrap_or(tally), &v);
                (tokens(&v["usage"]), Some(detail))
            }
            _ => (None, None),
        };
        // Before any `Finished`.
        if let Some(d) = detail.filter(|d| self.sent_detail != Some(*d)) {
            self.sent_detail = Some(d);
            out.insert(0, AgentEvent::UsageDetail(d));
        }
        let total = total.map(|t| (t.prompt(), t.output));
        if let Some((input, output)) = total.filter(|t| self.sent != Some(*t)) {
            self.sent = total;
            out.insert(0, AgentEvent::Usage { input, output });
        }
        out
    }

    /// `UsageDetail` for `total`, with the end-of-run figures of a `result` line
    /// (Null mid-run).
    fn detail(&self, total: TokenUsage, result: &Value) -> UsageDetail {
        let models = &result["modelUsage"];
        // The main model's window; the only model's if `init` named another.
        let window = (self.model.as_deref())
            .and_then(|m| models[m]["contextWindow"].as_u64())
            .or_else(|| match models.as_object() {
                Some(m) if m.len() == 1 => m.values().next()?["contextWindow"].as_u64(),
                _ => None,
            });
        UsageDetail {
            total,
            last: self.last.as_ref().map(|(_, t)| *t),
            turns: result["num_turns"].as_u64(),
            cost_usd: result["total_cost_usd"].as_f64().map(Usd),
            api_ms: result["duration_api_ms"].as_u64(),
            context_window: window,
        }
    }
}

/// A message or session `usage` object's counts.
fn tokens(u: &Value) -> Option<TokenUsage> {
    let n = |k: &str| u[k].as_u64().unwrap_or(0);
    u.is_object().then(|| TokenUsage {
        input: n("input_tokens"),
        cache_read: n("cache_read_input_tokens"),
        cache_creation: n("cache_creation_input_tokens"),
        output: n("output_tokens"),
        reasoning_output: u["output_tokens_details"]["thinking_tokens"].as_u64(),
    })
}

/// One `result.modelUsage` entry's counts.
fn model_tokens(m: &Value) -> TokenUsage {
    let n = |k: &str| m[k].as_u64().unwrap_or(0);
    TokenUsage {
        input: n("inputTokens"),
        cache_read: n("cacheReadInputTokens"),
        cache_creation: n("cacheCreationInputTokens"),
        output: n("outputTokens"),
        reasoning_output: m["thinkingTokens"].as_u64(),
    }
}

/// Field-wise sum; reasoning stays None only if every item's is.
fn sum(items: impl Iterator<Item = TokenUsage>) -> TokenUsage {
    items.fold(TokenUsage::default(), |a, b| TokenUsage {
        input: a.input + b.input,
        cache_read: a.cache_read + b.cache_read,
        cache_creation: a.cache_creation + b.cache_creation,
        output: a.output + b.output,
        reasoning_output: match (a.reasoning_output, b.reasoning_output) {
            (None, None) => None,
            (x, y) => Some(x.unwrap_or(0) + y.unwrap_or(0)),
        },
    })
}

/// Claude's checklist tool. A transcript doesn't show the main agent's list,
/// nor its lookup of the tool.
const TODO_WRITE: &str = "TodoWrite";

/// Whether the call in block `b` of assistant line `v` is not shown.
fn hides(v: &Value, b: &Value) -> bool {
    match b["name"].as_str() {
        Some(TODO_WRITE) => v["parent_tool_use_id"].is_null(),
        Some("ToolSearch") => b["input"]["query"] == format!("select:{TODO_WRITE}"),
        _ => false,
    }
}

/// Events for one line. The ids of calls it [`hides`] go into `hidden`, and
/// their results are dropped when they arrive.
fn events(v: &Value, hidden: &mut HashSet<String>) -> Vec<AgentEvent> {
    match v["type"].as_str() {
        Some("system") if v["subtype"] == "init" => {
            vec![AgentEvent::Started {
                session: v["session_id"].as_str().map(String::from),
                model: v["model"].as_str().map(String::from),
            }]
        }
        Some("assistant") => blocks(v)
            .filter_map(|b| match b["type"].as_str()? {
                // A subagent's words are for the main agent, not the user.
                "text" if !v["parent_tool_use_id"].is_null() => None,
                "text" => Some(vec![AgentEvent::Text {
                    text: b["text"].as_str()?.to_string(),
                }]),
                "tool_use" if hides(v, b) => {
                    hidden.insert(b["id"].as_str()?.to_string());
                    None
                }
                "tool_use" => Some(tool_use(v, b, b["name"].as_str()?)),
                _ => None,
            })
            .flatten()
            .collect(),
        // `--include-partial-messages`: a text block's pieces as they arrive, the main
        // agent's only (a subagent's carry its Task call's id).
        Some("stream_event") if v["parent_tool_use_id"].is_null() => {
            let d = &v["event"]["delta"];
            match (
                v["event"]["type"].as_str(),
                d["type"].as_str(),
                d["text"].as_str(),
            ) {
                (Some("content_block_delta"), Some("text_delta"), Some(t)) if !t.is_empty() => {
                    vec![AgentEvent::TextDelta { text: t.into() }]
                }
                _ => vec![],
            }
        }
        Some("user") => blocks(v)
            .filter(|b| b["type"] == "tool_result")
            .filter(|b| {
                !b["tool_use_id"]
                    .as_str()
                    .is_some_and(|id| hidden.remove(id))
            })
            .flat_map(|b| {
                let result = AgentEvent::ToolResult {
                    content: tool_result_text(&b["content"]),
                };
                let meta = b["tool_use_id"]
                    .as_str()
                    .map(|id| AgentEvent::ToolResultMeta {
                        id: id.into(),
                        is_error: b["is_error"].as_bool(),
                    });
                std::iter::once(result).chain(meta)
            })
            .collect(),
        Some("result") => vec![AgentEvent::Finished {
            ok: v["is_error"] != true && v["subtype"].as_str().is_none_or(|s| s == "success"),
            summary: v["result"].as_str().map(String::from),
        }],
        _ => vec![],
    }
}

/// A `tool_use` block of assistant line `v` as `ToolUse` and, when it has an id,
/// `ToolUseMeta` (the line's `parent_tool_use_id` is the subagent's Agent call).
fn tool_use(v: &Value, b: &Value, name: &str) -> Vec<AgentEvent> {
    let call = AgentEvent::ToolUse {
        name: name.into(),
        input: b["input"].clone(),
    };
    let meta = b["id"].as_str().map(|id| AgentEvent::ToolUseMeta {
        id: id.into(),
        parent_id: v["parent_tool_use_id"].as_str().map(String::from),
    });
    std::iter::once(call).chain(meta).collect()
}

fn blocks(v: &Value) -> impl Iterator<Item = &Value> {
    v["message"]["content"].as_array().into_iter().flatten()
}

/// A tool result's text: a string, or its text blocks joined.
pub fn tool_result_text(c: &Value) -> String {
    match c {
        Value::String(s) => s.clone(),
        Value::Array(parts) => parts
            .iter()
            .filter_map(|p| p["text"].as_str())
            .collect::<Vec<_>>()
            .join("\n"),
        _ => String::new(),
    }
}

impl ClaudeAgent {
    /// `claude`'s argv for one run; the MCP token goes in the env.
    pub fn argv(&self, prompt: &str, o: &RunOpts) -> Vec<String> {
        let mut a: Vec<String> = [
            "-p",
            "--output-format",
            "stream-json",
            "--verbose",
            "--include-partial-messages",
        ]
        .map(String::from)
        .to_vec();
        let mut allowed = vec![];
        if let Some(m) = o.mcp {
            a.extend(["--mcp-config".into(), mcp_config(m)]);
            allowed.push(format!("mcp__{MCP_SERVER}"));
        }
        match o.permissions {
            Some(p) if o.read_only => a.extend(read_only_args(p)),
            p => {
                a.extend(scope_args(o.scope));
                a.extend(p.into_iter().flat_map(|p| permission_args(p, &mut allowed)));
            }
        }
        // One list: each value is its own argv entry, as rules may hold spaces.
        if !allowed.is_empty() {
            a.push("--allowedTools".into());
            a.extend(allowed);
        }
        if o.no_merge {
            a.push("--disallowedTools".into());
            a.extend(NO_MERGE.map(String::from));
        }
        a.extend(self.extra_args.iter().cloned());
        // One `=` token each, so a value starting with '-' can't be read as a flag.
        a.extend(o.model.map(|m| format!("--model={m}")));
        a.extend(o.resume.map(|s| format!("--resume={s}")));
        a.extend(["--".into(), prompt.into()]); // prompt may start with '-'
        a
    }
}

/// Flags narrowing what claude reads of the user's setup. Its setting sources also
/// decide which CLAUDE.md files, skills, agents, commands and plugins load; MCP
/// servers come from their own files, so only the run's `--mcp-config` stays. A
/// read-only run already reads no setting sources or MCP servers.
fn scope_args(s: Scope) -> Vec<String> {
    let sources = match s {
        Scope::UserAndProject => return vec![],
        Scope::Project => "--setting-sources=project,local",
        Scope::Isolated => "--setting-sources=",
    };
    vec![sources.into(), "--strict-mcp-config".into()]
}

/// Env turning off claude's auto memory, kept under the user's home, for any
/// narrowed [`Scope`] (the setting sources don't cover it).
fn scope_env(s: Scope) -> Option<(&'static str, &'static str)> {
    (s != Scope::UserAndProject).then_some(("CLAUDE_CODE_DISABLE_AUTO_MEMORY", "1"))
}

impl Agent for ClaudeAgent {
    fn run<'a>(
        &'a self,
        prompt: &'a str,
        opts: RunOpts<'a>,
        tx: mpsc::Sender<AgentEvent>,
    ) -> BoxFut<'a> {
        Box::pin(async move {
            // Current models get no checklist tool unless asked; tasks off picks
            // `TodoWrite` over the TaskCreate/TaskUpdate set, which would show.
            let mut claude = Command::new("claude");
            claude
                .args(self.argv(prompt, &opts))
                .env("CLAUDE_CODE_ENABLE_TODO_TOOLS", "1")
                .env("CLAUDE_CODE_ENABLE_TASKS", "0")
                .envs(scope_env(opts.scope));
            let mut parser = Parser::default();
            super::stream("claude", claude, opts, tx, |line| parser.line(line)).await
        })
    }
}

#[cfg(test)]
mod tests {
    use functor_app_core::activity::activity;
    use functor_app_core::tasks;

    use super::super::tests::plain;
    use super::*;

    /// Events for one line on its own, without usage.
    fn parse_line(line: &str) -> Vec<AgentEvent> {
        let mut hidden = HashSet::new();
        serde_json::from_str(line).map_or(vec![], |v| events(&v, &mut hidden))
    }

    /// A real `--include-partial-messages` run (haiku: a sentence, a Bash call, a
    /// sentence; ids zeroed): each text block streams as deltas, then its `assistant`
    /// line repeats it whole. Tool input, thinking and signature deltas aren't text.
    #[test]
    fn partial_messages_stream_each_text_block_before_it_lands() {
        let mut p = Parser::default();
        let fixture = include_str!("fixtures/claude-partial.jsonl");
        let got: Vec<String> = fixture
            .lines()
            .flat_map(|l| plain(p.line(l)))
            .map(|e| match e {
                AgentEvent::TextDelta { text } => format!("+{text}"),
                AgentEvent::Text { text } => format!("={text}"),
                AgentEvent::ToolUse { name, .. } => format!("tool {name}"),
                AgentEvent::ToolResult { content } => format!("result {content}"),
                AgentEvent::Started { .. } => "started".into(),
                AgentEvent::Usage { .. } => "usage".into(),
                AgentEvent::Finished { ok, .. } => format!("finished {ok}"),
                other => format!("{other:?}"),
            })
            .collect();
        assert_eq!(
            got,
            [
                "started",
                "+I",
                "+ will",
                "+ run `",
                "+echo probe-ok`",
                "+ now.",
                "usage",
                "=I will run `echo probe-ok` now.",
                "tool Bash",
                "result probe-ok",
                "usage",
                "+The command",
                "+ print",
                "+ed `probe-ok`",
                "+.",
                "=The command printed `probe-ok`.",
                "usage",
                "finished true",
            ]
        );
        // A subagent's text streams under its Task call: not the reply.
        let sub = r#"{"type":"stream_event","event":{"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"x"}},"parent_tool_use_id":"toolu_1"}"#;
        assert!(parse_line(sub).is_empty());
    }

    /// A real run (haiku, told to plan 3 steps and tick them off; ids zeroed,
    /// deltas dropped): its `TodoWrite` calls, their lookup and their results
    /// are not shown.
    #[test]
    fn the_main_agents_checklist_is_hidden() {
        let mut p = Parser::default();
        let fixture = include_str!("fixtures/claude-todowrite.jsonl");
        assert!(fixture.contains("select:TodoWrite"));
        let got: Vec<String> = fixture
            .lines()
            .flat_map(|l| p.line(l))
            .filter_map(|e| match e {
                AgentEvent::ToolUse { name, .. } => Some(format!("tool {name}")),
                AgentEvent::ToolResult { content } => Some(format!("result {content}")),
                _ => None,
            })
            .collect();
        assert_eq!(got, ["tool Bash", "result one", "tool Bash", "result two"]);
        assert!(p.hidden.is_empty());
        // A subagent's, and any other lookup, still show.
        let call = |parent: &str, name: &str, input: &str| {
            let line = format!(
                r#"{{"type":"assistant","parent_tool_use_id":{parent},"message":{{"content":[{{"type":"tool_use","id":"t","name":"{name}","input":{input}}}]}}}}"#
            );
            plain(parse_line(&line)).len()
        };
        assert_eq!(call("null", "TodoWrite", "{}"), 0);
        assert_eq!(call(r#""toolu_1""#, "TodoWrite", "{}"), 1);
        assert_eq!(call("null", "ToolSearch", r#"{"query":"select:TodoWrite"}"#), 0);
        assert_eq!(call("null", "ToolSearch", r#"{"query":"select:mcp__mis__step"}"#), 1);
    }

    #[test]
    fn parses_probe_output() {
        let init = r#"{"type":"system","subtype":"init","session_id":"abc","tools":[],"model":"claude-sonnet-4-5"}"#;
        assert_eq!(
            parse_line(init),
            vec![AgentEvent::Started {
                session: Some("abc".into()),
                model: Some("claude-sonnet-4-5".into()),
            }]
        );

        let asst = r#"{"type":"assistant","message":{"role":"assistant","content":[{"type":"text","text":"pong"},{"type":"tool_use","id":"t1","name":"Bash","input":{"command":"ls"}}]}}"#;
        assert_eq!(
            plain(parse_line(asst)),
            vec![
                AgentEvent::Text {
                    text: "pong".into()
                },
                AgentEvent::ToolUse {
                    name: "Bash".into(),
                    input: serde_json::json!({"command": "ls"})
                },
            ]
        );

        let user = r#"{"type":"user","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"t1","content":"a\nb"}]}}"#;
        assert_eq!(
            plain(parse_line(user)),
            vec![AgentEvent::ToolResult {
                content: "a\nb".into()
            }]
        );

        let res = r#"{"type":"result","subtype":"success","is_error":false,"result":"pong","stop_reason":"end_turn"}"#;
        assert_eq!(
            parse_line(res),
            vec![AgentEvent::Finished {
                ok: true,
                summary: Some("pong".into())
            }]
        );

        let err = r#"{"type":"result","subtype":"error_max_turns","is_error":true}"#;
        assert_eq!(
            parse_line(err),
            vec![AgentEvent::Finished {
                ok: false,
                summary: None
            }]
        );

        assert!(parse_line(r#"{"type":"rate_limit_event"}"#).is_empty());
        assert!(parse_line("not json").is_empty());
    }

    /// What the app shows after each line that changed it: the subagents
    /// running, each with how many calls it has out, and the agent's words.
    fn shown(lines: &str) -> Vec<String> {
        let mut task = tasks::from_stored(
            r#"{"version": 1, "transcript": [{"kind": "user", "text": "hi"}], "task": {
                "id": 1, "project": "p", "title": "hi", "status": {"kind": "in_progress"},
                "harness": "claude", "model": null, "session_id": null,
                "run": {"id": 0, "usage": null}}}"#,
        )
        .unwrap();
        let mut p = Parser::default();
        let mut seen: Vec<String> = vec![];
        for line in lines.lines() {
            for event in p.line(line) {
                if let AgentEvent::Text { text } = &event {
                    seen.push(format!("says {}", text.chars().take(16).collect::<String>()));
                }
                tasks::apply(&mut task, event);
            }
            let subagents = activity(&task, &Default::default()).subagents;
            let now = format!("{:?}", subagents.iter().map(|s| s.calls.len()).collect::<Vec<_>>());
            if seen.iter().rfind(|s| s.starts_with('[')) != Some(&now) {
                seen.push(now);
            }
        }
        seen
    }

    /// Real runs (haiku; ids renumbered, fields and lines not read dropped).
    #[test]
    fn a_background_subagent_shows_until_it_ends_and_its_words_do_not() {
        // It ends, and is sent a message that starts it again.
        let log = include_str!("fixtures/claude-background.jsonl");
        assert_eq!(
            shown(log),
            [
                "[0]",
                "[1]",
                "[0]",
                "says The first subage",
                "[]",
                "[0]",
                "[1]",
                "[0]",
                "[1]",
                "[0]",
                "says The first report",
                "[]",
                "says Both reports are",
            ]
        );
        // It is stopped during a call.
        let log = include_str!("fixtures/claude-stopped.jsonl");
        assert_eq!(shown(log), ["[0]", "[1]", "[]", "says Stopped. The sub", "says The background s"]);
    }

    #[test]
    fn a_subagent_moved_to_the_background_shows_until_it_ends() {
        let log = r#"{"type":"assistant","message":{"content":[{"type":"tool_use","id":"t","name":"Agent","input":{}}]}}
{"type":"system","subtype":"task_started","task_id":"a","tool_use_id":"t","is_backgrounded":false}
{"type":"system","subtype":"task_updated","task_id":"a","patch":{"is_backgrounded":true}}
{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"t","content":"moved"}]}}
{"type":"assistant","parent_tool_use_id":"t","message":{"content":[{"type":"tool_use","id":"r","name":"Read","input":{}}]}}
{"type":"system","subtype":"task_updated","task_id":"a","patch":{"status":"killed"}}"#;
        assert_eq!(shown(log), ["[0]", "[1]", "[]"]);
        // Not moved, it ends with its call.
        let fore: Vec<&str> = log.lines().filter(|l| !l.contains("backgrounded\":true")).collect();
        assert_eq!(shown(&fore.join("\n")), ["[0]", "[]"]);
    }

    #[test]
    fn tallies_usage_once_per_message_then_takes_result_totals() {
        let asst = |id: &str, out: u64| {
            format!(
                r#"{{"type":"assistant","message":{{"id":"{id}","content":[{{"type":"text","text":"x"}}],"usage":{{"input_tokens":2,"cache_creation_input_tokens":100,"cache_read_input_tokens":8,"output_tokens":{out}}}}}}}"#
            )
        };
        let usage = |input, output| AgentEvent::Usage { input, output };
        let text = AgentEvent::Text { text: "x".into() };
        let mut p = Parser::default();
        assert_eq!(plain(p.line(&asst("m1", 4))), [usage(110, 4), text.clone()]);
        // Same message again (next content block): replaced, not added; unchanged is not resent.
        assert_eq!(plain(p.line(&asst("m1", 9))), [usage(110, 9), text.clone()]);
        assert_eq!(plain(p.line(&asst("m1", 9))), std::slice::from_ref(&text));
        assert_eq!(plain(p.line(&asst("m2", 1))), [usage(220, 10), text.clone()]);
        // Interleaved (e.g. a subagent's messages): m1 still counted once.
        assert_eq!(plain(p.line(&asst("m1", 12))), [usage(220, 13), text]);
        let res = r#"{"type":"result","subtype":"success","is_error":false,"result":"ok","usage":{"input_tokens":4,"cache_creation_input_tokens":200,"cache_read_input_tokens":16,"output_tokens":83}}"#;
        assert_eq!(
            plain(p.line(res)),
            [
                usage(220, 83),
                AgentEvent::Finished {
                    ok: true,
                    summary: Some("ok".into())
                }
            ]
        );
        assert!(p.line(r#"{"type":"system","subtype":"init"}"#).len() == 1);
    }

    /// A real run (haiku 2.1.323, `--tools Bash,Agent`; ids renumbered; text
    /// deltas, system task lines and thinking dropped): a subagent runs `echo sub-ok`, then the main
    /// agent runs `exit 3`. Each call and result carries its id; the subagent's its
    /// Agent call as parent; results their `is_error`. Usage detail tallies every
    /// message, `last` only the main agent's, and `result` adds the run's figures.
    #[test]
    fn subagent_run_reports_tool_ids_and_usage_detail() {
        let mut p = Parser::default();
        let fixture = include_str!("fixtures/claude-subagent.jsonl");
        let events: Vec<AgentEvent> = fixture.lines().flat_map(|l| p.line(l)).collect();
        let tools: Vec<String> = (events.iter())
            .filter_map(|e| match e {
                AgentEvent::ToolUse { name, .. } => Some(format!("use {name}")),
                AgentEvent::ToolUseMeta { id, parent_id } => Some(format!("{id} in {parent_id:?}")),
                AgentEvent::ToolResult { content } => Some(format!("result {}", &content[..6])),
                AgentEvent::ToolResultMeta { id, is_error } => Some(format!("{id} {is_error:?}")),
                _ => None,
            })
            .collect();
        assert_eq!(
            tools,
            [
                "use Agent",
                "toolu_01 in None",
                "use Bash",
                r#"toolu_02 in Some("toolu_01")"#,
                "result sub-ok",
                "toolu_02 Some(false)",
                "result   <too",
                "toolu_01 None",
                "use Bash",
                "toolu_03 in None",
                "result Exit c",
                "toolu_03 Some(true)",
            ]
        );
        let tokens = |input, cache_read, cache_creation, output, reasoning_output| TokenUsage {
            input,
            cache_read,
            cache_creation,
            output,
            reasoning_output,
        };
        let details: Vec<_> = (events.iter())
            .filter_map(|e| match e {
                AgentEvent::UsageDetail(d) => Some(d.last),
                _ => None,
            })
            .collect();
        // The first message's output so far, then its final count (`message_delta`);
        // the subagent's message (third) leaves `last` on the main agent's.
        let (so_far, done) = (
            tokens(2, 0, 7957, 6, None),
            tokens(2, 0, 7957, 275, Some(120)),
        );
        assert_eq!(details[..3], [Some(so_far), Some(done), Some(done)]);
        let done = events.iter().rev().find_map(|e| match e {
            AgentEvent::UsageDetail(d) => Some(*d),
            _ => None,
        });
        let UsageDetail { total, last, turns, cost_usd, api_ms, context_window } = done.unwrap();
        // `modelUsage`: the subagent's tokens included, unlike `result.usage`.
        assert_eq!(total, tokens(10, 21431, 14233, 467, Some(120)));
        // The main agent's last message: 8633 tokens of context.
        assert_eq!(last, Some(tokens(2, 8512, 119, 3, Some(0))));
        assert_eq!(last.unwrap().prompt(), 8633);
        assert_eq!(
            (turns, api_ms, context_window),
            (Some(3), Some(4193), Some(1_000_000))
        );
        assert!((cost_usd.unwrap().0 - 0.00287526).abs() < 1e-9);
        assert!(matches!(
            events.last(),
            Some(AgentEvent::Finished { ok: true, .. })
        ));
    }

    fn mcp() -> Mcp {
        Mcp {
            url: "http://127.0.0.1:9/mcp".into(),
            token: "secret".into(),
        }
    }

    #[test]
    fn mcp_config_names_the_url_and_only_the_tokens_env_var() {
        let config: Value = serde_json::from_str(&mcp_config(&mcp())).unwrap();
        let mis = serde_json::json!({
            "type": "http",
            "url": "http://127.0.0.1:9/mcp",
            "headers": {"Authorization": "Bearer ${MIS_MCP_TOKEN}"},
            "timeout": 2_100_000,
        });
        assert_eq!(config, serde_json::json!({"mcpServers": {"mis": mis}}));
    }

    #[test]
    fn argv_resumes_and_keeps_the_prompt_last() {
        let agent = ClaudeAgent {
            extra_args: vec!["--max-turns".into(), "1".into()],
        };
        let o = RunOpts {
            model: Some("haiku"),
            resume: Some("s-1"),
            ..Default::default()
        };
        assert_eq!(
            agent.argv("-hi", &o),
            [
                "-p",
                "--output-format",
                "stream-json",
                "--verbose",
                "--include-partial-messages",
                "--max-turns",
                "1",
                "--model=haiku",
                "--resume=s-1",
                "--",
                "-hi"
            ]
        );
    }

    #[test]
    fn folders_accept_edits_in_each_dir_and_allow_listed_commands_only() {
        let p = Permissions {
            folders: vec!["/u/game".into(), "/u/my assets".into()],
            commands: vec!["python3".into(), "git log".into()],
        };
        let mcp = mcp();
        let o = RunOpts {
            mcp: Some(&mcp),
            permissions: Some(&p),
            no_merge: true,
            ..Default::default()
        };
        let a = ClaudeAgent::default().argv("hi", &o);
        let denied = a.iter().position(|x| x == "--disallowedTools").unwrap();
        assert_eq!(
            a[7..denied],
            [
                "--permission-mode",
                "acceptEdits",
                "--settings",
                SANDBOX,
                "--add-dir",
                "/u/game",
                "--add-dir",
                "/u/my assets",
                "--allowedTools",
                "mcp__mis",
                "Bash(python3 *)",
                "Bash(git log *)",
            ]
        );
        assert_eq!(a[denied + 1..a.len() - 2], NO_MERGE);
        // Unset: only the tool server's tools are allowed.
        let o = RunOpts {
            mcp: Some(&mcp),
            ..Default::default()
        };
        let a = ClaudeAgent::default().argv("hi", &o);
        assert_eq!(a[7..], ["--allowedTools", "mcp__mis", "--", "hi"]);
    }

    #[test]
    fn read_only_allows_no_edits_and_no_commands() {
        let mcp = mcp();
        let p = Permissions {
            folders: vec!["/u/game".into()],
            commands: vec!["python3".into()],
        };
        let o = RunOpts {
            mcp: Some(&mcp),
            permissions: Some(&p),
            read_only: true,
            ..Default::default()
        };
        assert_eq!(
            ClaudeAgent::default().argv("hi", &o)[7..],
            [
                "--permission-mode",
                "dontAsk",
                "--setting-sources=",
                "--strict-mcp-config",
                "--append-system-prompt",
                READ_ONLY_NOTE,
                "--settings",
                SANDBOX,
                "--add-dir",
                "/u/game",
                "--allowedTools",
                "mcp__mis",
                "--",
                "hi"
            ]
        );
    }

    #[test]
    fn scope_narrows_what_is_read_and_keeps_permissions_and_our_server() {
        let mcp = mcp();
        let p = Permissions {
            folders: vec!["/u/game".into()],
            ..Default::default()
        };
        let argv = |scope, read_only| {
            let o = RunOpts {
                mcp: Some(&mcp),
                permissions: Some(&p),
                read_only,
                scope,
                ..Default::default()
            };
            ClaudeAgent::default().argv("hi", &o)
        };
        let user = argv(Scope::UserAndProject, false);
        assert!(!user.iter().any(|a| a.starts_with("--setting-sources")));
        assert!(!user.contains(&"--strict-mcp-config".into()));
        assert_eq!(scope_env(Scope::UserAndProject), None);
        for (scope, sources) in [
            (Scope::Project, "--setting-sources=project,local"),
            (Scope::Isolated, "--setting-sources="),
        ] {
            let mut a = argv(scope, false);
            let i = a.iter().position(|x| x == sources).unwrap();
            assert_eq!(a[i + 1], "--strict-mcp-config", "{scope:?}");
            // The rest is as the caller set it: our server, the folders' rules.
            a.drain(i..i + 2);
            assert_eq!(a, user);
            assert_eq!(
                scope_env(scope),
                Some(("CLAUDE_CODE_DISABLE_AUTO_MEMORY", "1"))
            );
            // Read-only already reads no setting sources: no second set of flags.
            assert_eq!(argv(scope, true), argv(Scope::UserAndProject, true));
        }
    }
}
