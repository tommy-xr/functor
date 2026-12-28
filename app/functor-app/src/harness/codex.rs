//! Codex CLI: `codex exec --json <prompt>`.

use functor_app_core::tasks::{TokenUsage, UsageDetail};
use functor_app_core::{AgentEvent, Scope};
use serde_json::Value;
use tokio::process::Command;
use tokio::sync::mpsc;

use super::{Agent, BoxFut, Permissions, RunOpts, MCP_SERVER, MCP_TOKEN_ENV};

pub struct CodexAgent;

/// `-c` overrides offering `url` as MCP server [`MCP_SERVER`], its bearer
/// token read from [`MCP_TOKEN_ENV`] and its tools approved (else `exec`
/// refuses to call them).
fn mcp_args(url: &str) -> Vec<String> {
    let key = format!("mcp_servers.{MCP_SERVER}");
    [
        format!("{key}.url=\"{url}\""),
        format!("{key}.bearer_token_env_var=\"{MCP_TOKEN_ENV}\""),
        format!("{key}.default_tools_approval_mode=\"approve\""),
        format!("{key}.tool_timeout_sec={}", super::MCP_CALL_WAIT.as_secs()),
    ]
    .into_iter()
    .flat_map(|kv| ["-c".to_string(), kv])
    .collect()
}

/// `-c` overrides for `p` (which passed `check`): the workspace-write sandbox
/// (cwd plus `folders` writable, network on, as git push and package installs
/// need it). `exec` refuses MCP calls no config approves: the run's server is
/// approved in [`mcp_args`], and the user's config may approve others.
fn permission_args(p: &Permissions) -> Vec<String> {
    let roots = toml::Value::Array(p.folders.iter().map(|f| f.clone().into()).collect());
    [
        r#"sandbox_mode="workspace-write""#.to_string(),
        format!("sandbox_workspace_write.writable_roots={roots}"),
        "sandbox_workspace_write.network_access=true".into(),
    ]
    .into_iter()
    .flat_map(|kv| ["-c".to_string(), kv])
    .collect()
}

/// Map one `--json` line to zero or more events.
fn parse_line(line: &str) -> Vec<AgentEvent> {
    let Ok(v) = serde_json::from_str::<Value>(line) else {
        return vec![];
    };
    let item = &v["item"];
    match (v["type"].as_str(), item["type"].as_str()) {
        (Some("thread.started"), _) => {
            vec![AgentEvent::Started {
                session: v["thread_id"].as_str().map(String::from),
                // `thread.started` carries no model.
                model: None,
            }]
        }
        (Some("item.completed"), Some("agent_message")) => {
            vec![AgentEvent::Text {
                text: item["text"].as_str().unwrap_or("").trim_end().to_string(),
            }]
        }
        (Some("item.completed"), Some("error")) => {
            vec![AgentEvent::Text {
                text: format!("error: {}", item["message"].as_str().unwrap_or("")),
            }]
        }
        (Some("item.started"), Some("command_execution")) => with_use_meta(
            AgentEvent::ToolUse {
                name: "shell".into(),
                input: serde_json::json!({ "command": item["command"] }),
            },
            item,
        ),
        (Some("item.completed"), Some("command_execution")) => with_result_meta(
            AgentEvent::ToolResult {
                content: item["aggregated_output"].as_str().unwrap_or("").to_string(),
            },
            item,
        ),
        // Named like claude's, `mcp__<server>__<tool>`.
        (Some("item.started"), Some("mcp_tool_call")) => with_use_meta(
            AgentEvent::ToolUse {
                name: format!(
                    "mcp__{}__{}",
                    item["server"].as_str().unwrap_or(""),
                    item["tool"].as_str().unwrap_or("")
                ),
                input: item["arguments"].clone(),
            },
            item,
        ),
        (Some("item.completed"), Some("mcp_tool_call")) => with_result_meta(
            AgentEvent::ToolResult {
                content: super::claude::tool_result_text(&item["result"]["content"]),
            },
            item,
        ),
        // One turn per `exec`, so its usage is the run's total; codex reports no
        // per-call usage. `input_tokens` already includes the cached ones (whether it
        // includes cache writes is unknown: every capture has none).
        (Some("turn.completed"), _) => {
            let n = |k: &str| v["usage"][k].as_u64().unwrap_or(0);
            let cached = n("cached_input_tokens");
            vec![
                AgentEvent::Usage {
                    input: n("input_tokens"),
                    output: n("output_tokens"),
                },
                AgentEvent::UsageDetail(UsageDetail {
                    total: TokenUsage {
                        input: n("input_tokens").saturating_sub(cached),
                        cache_read: cached,
                        cache_creation: n("cache_write_input_tokens"),
                        output: n("output_tokens"),
                        reasoning_output: v["usage"]["reasoning_output_tokens"].as_u64(),
                    },
                    ..Default::default()
                }),
                AgentEvent::Finished {
                    ok: true,
                    summary: None,
                },
            ]
        }
        (Some("turn.failed"), _) => vec![AgentEvent::Finished {
            ok: false,
            summary: v["error"]["message"].as_str().map(String::from),
        }],
        _ => vec![],
    }
}

/// `call` and its `ToolUseMeta`: an item's `id` names it in both of its events.
/// Codex runs no subagents here, so there is no parent.
fn with_use_meta(call: AgentEvent, item: &Value) -> Vec<AgentEvent> {
    let meta = item["id"].as_str().map(|id| AgentEvent::ToolUseMeta {
        id: id.into(),
        parent_id: None,
    });
    std::iter::once(call).chain(meta).collect()
}

/// `result` and its `ToolResultMeta`: an error if the item's `status` is `failed`,
/// none if `completed`, unknown otherwise.
fn with_result_meta(result: AgentEvent, item: &Value) -> Vec<AgentEvent> {
    let meta = item["id"].as_str().map(|id| AgentEvent::ToolResultMeta {
        id: id.into(),
        is_error: match item["status"].as_str() {
            Some("failed") => Some(true),
            Some("completed") => Some(false),
            _ => None,
        },
    });
    std::iter::once(result).chain(meta).collect()
}

/// [`parse_line`], with what a line alone doesn't say.
struct Reader<'a> {
    /// The model asked for: `thread.started` names none.
    model: Option<&'a str>,
    /// The last message, which is the run's summary: codex reports none.
    last_text: Option<String>,
}

impl Reader<'_> {
    fn line(&mut self, line: &str) -> Vec<AgentEvent> {
        let mut events = parse_line(line);
        for event in &mut events {
            match event {
                AgentEvent::Started { model, .. } => *model = self.model.map(String::from),
                AgentEvent::Text { text } => self.last_text = Some(text.clone()),
                AgentEvent::Finished { summary, .. } if summary.is_none() => {
                    *summary = self.last_text.take()
                }
                _ => {}
            }
        }
        events
    }
}

impl CodexAgent {
    /// `codex`'s argv for one run: `exec [opts] -- <prompt>`, or `exec resume
    /// [opts] -- <session> <prompt>` to continue a session.
    fn argv(&self, prompt: &str, o: &RunOpts) -> Vec<String> {
        let mut a: Vec<String> = vec!["exec".into()];
        a.extend(o.resume.map(|_| "resume".into()));
        a.extend(["--json", "--skip-git-repo-check"].map(String::from));
        a.extend(o.permissions.into_iter().flat_map(permission_args));
        // One `=` token, so a model starting with '-' can't be read as a flag.
        a.extend(o.model.map(|m| format!("--model={m}")));
        a.extend(o.mcp.into_iter().flat_map(|m| mcp_args(&m.url)));
        a.push("--".into());
        a.extend(o.resume.map(String::from));
        a.push(prompt.into());
        a
    }
}

impl Agent for CodexAgent {
    fn run<'a>(
        &'a self,
        prompt: &'a str,
        opts: RunOpts<'a>,
        tx: mpsc::Sender<AgentEvent>,
    ) -> BoxFut<'a> {
        Box::pin(async move {
            // Nothing skips the user's AGENTS.md or skills (`--ignore-user-config`
            // skips only config.toml), so codex can't read less than all of it.
            anyhow::ensure!(
                opts.scope == Scope::UserAndProject,
                "codex can't run without the user's own instructions and skills ({:?} setup)",
                opts.scope
            );
            let mut reader = Reader {
                model: opts.model,
                last_text: None,
            };
            let mut codex = Command::new("codex");
            codex.args(self.argv(prompt, &opts));
            super::stream("codex", codex, opts, tx, |line| reader.line(line)).await
        })
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::plain;
    use super::*;

    #[test]
    fn parses_probe_output() {
        assert_eq!(
            parse_line(r#"{"type":"thread.started","thread_id":"t1"}"#),
            vec![AgentEvent::Started {
                session: Some("t1".into()),
                model: None,
            }]
        );
        assert_eq!(
            parse_line(
                r#"{"type":"item.completed","item":{"id":"item_2","type":"agent_message","text":"I’ll run the command.\n"}}"#
            ),
            vec![AgentEvent::Text {
                text: "I’ll run the command.".into()
            }]
        );
        assert_eq!(
            plain(parse_line(
                r#"{"type":"item.started","item":{"id":"item_3","type":"command_execution","command":"/bin/zsh -lc 'echo hi'","aggregated_output":"","exit_code":null,"status":"in_progress"}}"#
            )),
            vec![AgentEvent::ToolUse {
                name: "shell".into(),
                input: serde_json::json!({"command": "/bin/zsh -lc 'echo hi'"})
            }]
        );
        assert_eq!(
            plain(parse_line(
                r#"{"type":"item.completed","item":{"id":"item_3","type":"command_execution","command":"x","aggregated_output":"hi\n","exit_code":0,"status":"completed"}}"#
            )),
            vec![AgentEvent::ToolResult {
                content: "hi\n".into()
            }]
        );
        assert_eq!(
            plain(parse_line(
                r#"{"type":"turn.completed","usage":{"input_tokens":21015,"cached_input_tokens":12160,"cache_write_input_tokens":0,"output_tokens":5,"reasoning_output_tokens":0}}"#
            )),
            vec![
                AgentEvent::Usage {
                    input: 21015,
                    output: 5
                },
                AgentEvent::Finished {
                    ok: true,
                    summary: None
                }
            ]
        );
        assert_eq!(
            parse_line(r#"{"type":"turn.failed","error":{"message":"boom"}}"#),
            vec![AgentEvent::Finished {
                ok: false,
                summary: Some("boom".into())
            }]
        );
        assert!(parse_line(r#"{"type":"turn.started"}"#).is_empty());
        // Its checklist is not shown.
        let list = r#"{"type":"item.updated","item":{"id":"i","type":"todo_list","items":[{"text":"a","completed":false}]}}"#;
        assert!(parse_line(list).is_empty());
    }

    /// `exec --json` 0.167 calling an MCP tool (`echo`, trimmed and anonymised).
    #[test]
    fn mcp_tool_calls_are_named_like_claudes() {
        let fixture = include_str!("fixtures/codex-mcp.jsonl");
        let tools: Vec<AgentEvent> = (fixture.lines().flat_map(parse_line))
            .filter(|e| {
                matches!(
                    e,
                    AgentEvent::ToolUse { .. } | AgentEvent::ToolResult { .. }
                )
            })
            .collect();
        assert_eq!(
            tools,
            [
                AgentEvent::ToolUse {
                    name: "mcp__mis__echo".into(),
                    input: serde_json::json!({"text": "hi"}),
                },
                AgentEvent::ToolResult {
                    content: "echo: hi".into()
                },
            ]
        );
    }

    /// A real `codex exec --json` run (0.167; thread id zeroed, config warnings
    /// dropped): `echo one`, then `exit 3`. Each item's id names its call and result,
    /// a failed one is an error; usage, split by cache, comes once at the end.
    #[test]
    fn tool_items_carry_ids_and_failures_and_turns_end_with_usage_detail() {
        let fixture = include_str!("fixtures/codex-exit.jsonl");
        let events: Vec<AgentEvent> = fixture.lines().flat_map(parse_line).collect();
        let meta: Vec<String> = (events.iter())
            .filter_map(|e| match e {
                AgentEvent::ToolUseMeta { id, parent_id } => Some(format!("{id} in {parent_id:?}")),
                AgentEvent::ToolResultMeta { id, is_error } => Some(format!("{id} {is_error:?}")),
                _ => None,
            })
            .collect();
        assert_eq!(
            meta,
            [
                "item_3 in None",
                "item_3 Some(false)",
                "item_4 in None",
                "item_4 Some(true)"
            ]
        );
        let n = events.len();
        assert_eq!(
            events[n - 3..],
            [
                AgentEvent::Usage {
                    input: 42810,
                    output: 55
                },
                AgentEvent::UsageDetail(UsageDetail {
                    total: TokenUsage {
                        input: 42810 - 33408,
                        cache_read: 33408,
                        cache_creation: 0,
                        output: 55,
                        reasoning_output: Some(0),
                    },
                    ..Default::default()
                }),
                AgentEvent::Finished {
                    ok: true,
                    summary: None
                },
            ]
        );
    }

    #[test]
    fn a_run_reports_the_model_asked_for_and_its_last_message_as_summary() {
        let mut reader = Reader {
            model: Some("gpt-5"),
            last_text: None,
        };
        let fixture = include_str!("fixtures/codex-exit.jsonl");
        let events: Vec<AgentEvent> = fixture.lines().flat_map(|l| reader.line(l)).collect();
        let started = |e: &AgentEvent| matches!(e, AgentEvent::Started { model: Some(m), .. } if m == "gpt-5");
        assert!(events.iter().any(started), "{events:?}");
        let said = events.iter().rev().find_map(|e| match e {
            AgentEvent::Text { text } => Some(text.clone()),
            _ => None,
        });
        assert!(said.is_some());
        assert_eq!(events.last(), Some(&AgentEvent::Finished { ok: true, summary: said }));
    }

    #[tokio::test]
    async fn a_narrowed_setup_fails_before_codex_starts() {
        // Rather than reading more than asked.
        let (tx, mut rx) = mpsc::channel(4);
        let opts = RunOpts {
            scope: Scope::Project,
            ..Default::default()
        };
        super::super::run_guarded(&CodexAgent, "hi", opts, tx).await;
        let Ok(AgentEvent::Finished { ok: false, summary }) = rx.try_recv() else {
            panic!()
        };
        assert!(summary.unwrap().contains("Project setup"));
    }

    #[test]
    fn argv_new_and_resumed() {
        let new = RunOpts {
            model: Some("gpt-5"),
            ..Default::default()
        };
        assert_eq!(
            CodexAgent.argv("hi", &new),
            ["exec", "--json", "--skip-git-repo-check", "--model=gpt-5", "--", "hi"]
        );
        let resumed = RunOpts {
            resume: Some("t-1"),
            ..Default::default()
        };
        assert_eq!(
            CodexAgent.argv("-more", &resumed),
            ["exec", "resume", "--json", "--skip-git-repo-check", "--", "t-1", "-more"]
        );
    }

    #[test]
    fn the_sandbox_writes_to_each_folder_and_the_tool_server_is_approved() {
        let p = Permissions {
            folders: vec!["/u/game".into(), r#"/u/a "b""#.into()],
            commands: vec!["python3".into()],
        };
        let mcp = super::super::Mcp {
            url: "http://127.0.0.1:9/mcp".into(),
            token: "secret".into(),
        };
        let o = RunOpts {
            mcp: Some(&mcp),
            permissions: Some(&p),
            ..Default::default()
        };
        assert_eq!(
            CodexAgent.argv("hi", &o)[3..],
            [
                "-c",
                r#"sandbox_mode="workspace-write""#,
                "-c",
                r#"sandbox_workspace_write.writable_roots=["/u/game", '/u/a "b"']"#,
                "-c",
                "sandbox_workspace_write.network_access=true",
                "-c",
                r#"mcp_servers.mis.url="http://127.0.0.1:9/mcp""#,
                "-c",
                r#"mcp_servers.mis.bearer_token_env_var="MIS_MCP_TOKEN""#,
                "-c",
                r#"mcp_servers.mis.default_tools_approval_mode="approve""#,
                "-c",
                "mcp_servers.mis.tool_timeout_sec=2100",
                "--",
                "hi"
            ]
        );
    }
}
