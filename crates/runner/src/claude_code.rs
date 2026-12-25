//! The Claude Code adapter: print mode, streamed JSON on stdout, the prompt on stdin.

use std::collections::BTreeMap;
use std::path::Path;

use async_trait::async_trait;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::claude_stream::Parser;
use crate::platform;
use crate::redact::for_run;
use crate::{
    AdapterKind, AgentAdapter, McpEndpoint, RunHandle, RunPolicy, RunSpec, RunnerError,
    agent_session, mcp_file, process, restricted,
};

const HINT: &str = "Install Claude Code so `claude` is on PATH, or set `command` in the adapter \
config to the full path of the executable";

/// Keep this in step with [`Config`]. Named in the error when a config sets `args`.
const CONFIG_KEYS: &str = "command, model, effort, permission_mode, allowed_tools, \
disallowed_tools, env, secrets";

/// `--permission-mode` choices from the captured help text.
const PERMISSION_MODES: &[&str] = &[
    "acceptEdits",
    "auto",
    "bypassPermissions",
    "manual",
    "dontAsk",
    "plan",
];

pub struct ClaudeCode;

/// What `RunSpec::config` may hold for this adapter. Every field is optional.
#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub(crate) struct Config {
    /// The program to run instead of `claude`.
    command: Option<String>,
    model: Option<String>,
    /// Passed to `--effort`.
    effort: Option<String>,
    /// Defaults to `bypassPermissions` when omitted.
    permission_mode: Option<String>,
    /// Passed to `--allowedTools` as one argument.
    allowed_tools: Option<String>,
    /// Passed to `--disallowedTools` as one argument: tools the agent may not use at all.
    disallowed_tools: Option<String>,
    /// Extra environment variables.
    env: BTreeMap<String, String>,
    /// Redacted from output, in addition to the MCP token.
    secrets: Vec<String>,
}

#[async_trait]
impl AgentAdapter for ClaudeCode {
    fn kind(&self) -> AdapterKind {
        AdapterKind::ClaudeCode
    }

    async fn start(&self, spec: RunSpec) -> Result<RunHandle, RunnerError> {
        self.start_in_environment(spec, None).await
    }

    async fn start_in_environment(
        &self,
        spec: RunSpec,
        env: Option<crate::env::RunEnvironment>,
    ) -> Result<RunHandle, RunnerError> {
        restricted::policy_support(AdapterKind::ClaudeCode, spec.policy)?;
        if spec.policy == RunPolicy::Summary {
            return start_summary(spec, env).await;
        }
        let config = parse_config(&spec.config)?;
        let program = config.command.as_deref().unwrap_or("claude");
        // Reject the config and resolve the executable before creating the file, so a bad
        // config or a missing command leaves nothing behind.
        let mut command = platform::command_with_env(program, HINT, env.as_ref())?;
        let mcp_file = match &spec.mcp {
            Some(mcp) => Some(mcp_file::write(&mcp_config(mcp)).map_err(|error| {
                RunnerError::InvalidConfig(format!(
                    "could not create the private MCP config: {error}"
                ))
            })?),
            None => None,
        };
        let mcp_path = mcp_file.as_ref().map(|file| file.path().to_path_buf());
        let args = arguments(&spec, &config, mcp_path.as_deref())?;
        command
            .args(&args)
            .current_dir(&spec.cwd)
            .envs(&config.env)
            .envs(spec.env.iter().map(|(name, value)| (name, value)));
        let secrets = for_run(&spec, &config.secrets);
        let session = agent_session::add(&mut command, &spec)?;
        let prompt = spec.prompt.clone();
        // The prompt is not an argument: print mode reads it from stdin when none is given.
        process::start_with_env(
            &spec,
            env.as_ref(),
            command,
            prompt,
            Parser::default(),
            secrets,
            mcp_file.into_iter().chain(session).collect(),
        )
    }
}

/// Strictly tool-free Claude Code summary run (`RunPolicy::Summary`).
/// Uses `--safe-mode` (keeps sign-in, disables plugins/hooks/skills/CLAUDE.md/MCP), `--tools ""`,
/// `--strict-mcp-config` without `--mcp-config`, `dontAsk` + `none` prompts, no session persistence,
/// no slash commands, no agent CLI session/ZEROHEAD_BIN, a fresh empty working folder, and a
/// stream guard that verifies `init` has `tools: []` and `mcp_servers: []` and aborts on any tool.
async fn start_summary(
    spec: RunSpec,
    env: Option<crate::env::RunEnvironment>,
) -> Result<RunHandle, RunnerError> {
    restricted::validate_summary_spec(&spec, env.as_ref())?;
    let config = parse_config(&spec.config)?;
    let program = config.command.as_deref().unwrap_or("claude");
    let mut command = platform::command_with_env(program, HINT, None)?;
    let work_holder = restricted::create_empty_summary_workdir("zerohead-claude-summary-")?;
    let work_dir = work_holder.dir().join("work");
    let args = summary_arguments(&spec, &config);
    restricted::ensure_command_line_fits(&spec, program, &args)?;
    command
        .args(&args)
        .current_dir(&work_dir)
        .envs(&config.env)
        .envs(spec.env.iter().map(|(name, value)| (name, value)));
    restricted::strip_zerohead_tool_envs(&mut command);
    let secrets = for_run(&spec, &config.secrets);
    let prompt = spec.prompt.clone();
    process::start_with_env(
        &spec,
        None,
        command,
        prompt,
        restricted::SummaryStreamGuard::new(AdapterKind::ClaudeCode, Parser::default()),
        secrets,
        vec![work_holder],
    )
}

fn parse_config(config: &Value) -> Result<Config, RunnerError> {
    if config.is_null() {
        return Ok(Config::default());
    }
    if config.get("args").is_some() {
        return Err(RunnerError::InvalidConfig(format!(
            "free-form arguments are not supported; the config keys are {CONFIG_KEYS}"
        )));
    }
    let config = Config::deserialize(config)
        .map_err(|error| RunnerError::InvalidConfig(error.to_string()))?;
    permission_mode(&config)?;
    if let Some(effort) = config.effort.as_deref()
        && zerohead_core::EffortLevel::from_name(effort).is_none()
    {
        return Err(RunnerError::InvalidConfig(format!(
            "effort `{effort}` is not a valid effort level"
        )));
    }
    Ok(config)
}

fn permission_mode(config: &Config) -> Result<&str, RunnerError> {
    let mode = config
        .permission_mode
        .as_deref()
        .unwrap_or("bypassPermissions");
    if PERMISSION_MODES.contains(&mode) {
        Ok(mode)
    } else {
        Err(RunnerError::InvalidConfig(format!(
            "permission_mode `{mode}` is not one of {}",
            PERMISSION_MODES.join(", ")
        )))
    }
}

fn arguments(
    spec: &RunSpec,
    config: &Config,
    mcp_path: Option<&Path>,
) -> Result<Vec<String>, RunnerError> {
    if spec.policy == RunPolicy::Summary {
        return Ok(summary_arguments(spec, config));
    }
    let effective_mode = if spec.policy.answer_only() {
        "plan"
    } else {
        permission_mode(config)?
    };
    let mut args = vec![
        "-p".to_owned(),
        "--output-format".to_owned(),
        "stream-json".to_owned(),
        "--verbose".to_owned(),
        "--permission-mode".to_owned(),
        effective_mode.to_owned(),
    ];
    if let Some(model) = &config.model {
        args.extend(["--model".to_owned(), model.clone()]);
    }
    if let Some(effort) = &config.effort {
        args.extend(["--effort".to_owned(), effort.clone()]);
    }
    if let Some(system_append) = &spec.system_append {
        args.extend(["--append-system-prompt".to_owned(), system_append.clone()]);
    }
    if let Some(session) = &spec.resume_session {
        args.extend(["--resume".to_owned(), session.clone()]);
    }
    if spec.policy.answer_only() {
        // Nobody is there to allow the read-only memory tools of a connected company. The
        // owner's own allowed tools never apply here.
        if spec.mcp.is_some() {
            let tools = spec
                .policy
                .chat_tools()
                .map(|name| format!("mcp__zerohead__{name}"))
                .collect::<Vec<_>>();
            args.extend(["--allowedTools".to_owned(), tools.join(",")]);
        }
    } else if let Some(tools) = &config.allowed_tools {
        args.extend(["--allowedTools".to_owned(), tools.clone()]);
    }
    if spec.policy.answer_only() {
        let disallowed = match config.disallowed_tools.as_deref() {
            Some(existing) if existing == restricted::CLAUDE_ANSWER_ONLY_DISALLOWED_TOOLS => {
                existing.to_owned()
            }
            Some(existing) => {
                format!(
                    "{},{existing}",
                    restricted::CLAUDE_ANSWER_ONLY_DISALLOWED_TOOLS
                )
            }
            None => restricted::CLAUDE_ANSWER_ONLY_DISALLOWED_TOOLS.to_owned(),
        };
        args.extend(["--disallowedTools".to_owned(), disallowed]);
    } else if let Some(tools) = &config.disallowed_tools {
        args.extend(["--disallowedTools".to_owned(), tools.clone()]);
    }
    if let Some(path) = mcp_path {
        args.extend([
            "--mcp-config".to_owned(),
            path.to_string_lossy().into_owned(),
        ]);
    }
    if spec.policy.answer_only() {
        args.push("--strict-mcp-config".into());
    }
    Ok(args)
}

fn summary_arguments(spec: &RunSpec, config: &Config) -> Vec<String> {
    let mut args: Vec<String> = restricted::CLAUDE_SUMMARY_FLAGS
        .iter()
        .map(|flag| (*flag).to_owned())
        .collect();
    if let Some(model) = &config.model {
        args.extend(["--model".to_owned(), model.clone()]);
    }
    if let Some(effort) = &config.effort {
        args.extend(["--effort".to_owned(), effort.clone()]);
    }
    if let Some(system_append) = &spec.system_append {
        args.extend(["--append-system-prompt".to_owned(), system_append.clone()]);
    }
    args
}

fn mcp_config(mcp: &McpEndpoint) -> String {
    json!({
        "mcpServers": {
            "zerohead": {
                "type": "http",
                "url": mcp.url,
                "headers": {"Authorization": format!("Bearer {}", mcp.token)},
            }
        }
    })
    .to_string()
}

#[cfg(test)]
pub(crate) fn parse_config_for_test(config: &Value) -> Config {
    parse_config(config).unwrap()
}

#[cfg(test)]
pub(crate) fn arguments_for_test(
    spec: &RunSpec,
    config: &Config,
    mcp_path: Option<&Path>,
) -> Vec<String> {
    arguments(spec, config, mcp_path).unwrap()
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::time::Duration;

    use serde_json::{Value, json};

    use super::*;
    use crate::{AdapterKind, McpEndpoint, RunSpec};

    fn spec() -> RunSpec {
        RunSpec {
            run_id: "r1".into(),
            agent_id: "agent-1".into(),
            task_id: None,
            adapter: AdapterKind::ClaudeCode,
            config: json!(null),
            cwd: PathBuf::from("."),
            prompt: "Do the thing".into(),
            system_append: None,
            mcp: None,
            env: Vec::new(),
            resume_session: None,
            timeout: Duration::from_secs(60),
            policy: RunPolicy::Normal,
        }
    }

    fn line(spec: &RunSpec, config: Value) -> Vec<String> {
        let config = parse_config(&config).unwrap();
        arguments(spec, &config, None).unwrap()
    }

    #[test]
    fn command_lines() {
        let plain = spec();
        let cases: Vec<(&str, RunSpec, Value, Vec<&str>)> = vec![
            (
                "defaults",
                plain.clone(),
                json!(null),
                vec![
                    "-p",
                    "--output-format",
                    "stream-json",
                    "--verbose",
                    "--permission-mode",
                    "bypassPermissions",
                ],
            ),
            (
                "model, tools and permission mode",
                plain.clone(),
                json!({
                    "model": "opus",
                    "permission_mode": "dontAsk",
                    "allowed_tools": "Bash",
                    "disallowed_tools": "WebFetch Bash(rm *)",
                }),
                vec![
                    "-p",
                    "--output-format",
                    "stream-json",
                    "--verbose",
                    "--permission-mode",
                    "dontAsk",
                    "--model",
                    "opus",
                    "--allowedTools",
                    "Bash",
                    "--disallowedTools",
                    "WebFetch Bash(rm *)",
                ],
            ),
        ];
        for (name, spec, config, expected) in cases {
            assert_eq!(line(&spec, config), expected, "{name}");
            assert!(
                !line(&spec, json!(null))
                    .iter()
                    .any(|arg| arg == "Do the thing"),
                "the prompt stays off the command line"
            );
        }

        let mut full = spec();
        full.system_append = Some("Be brief.".into());
        full.resume_session = Some("s-1".into());
        full.prompt = "p".repeat(40_000);
        let args = line(&full, json!({"model": "opus"}));
        assert_eq!(
            &args[6..],
            [
                "--model",
                "opus",
                "--append-system-prompt",
                "Be brief.",
                "--resume",
                "s-1",
            ]
        );
        assert!(args.iter().all(|arg| arg.len() < 1000), "{args:?}");
    }

    #[test]
    fn the_tool_endpoint_is_a_private_file_and_not_an_argument() {
        let mut spec = spec();
        spec.mcp = Some(McpEndpoint {
            url: "http://127.0.0.1:4747/mcp".into(),
            token: "secret".into(),
        });
        let file = mcp_file::write(&mcp_config(spec.mcp.as_ref().unwrap())).unwrap();
        let config = parse_config(&json!(null)).unwrap();
        let args = arguments(&spec, &config, Some(file.path())).unwrap();
        assert!(args.iter().all(|arg| !arg.contains("secret")), "{args:?}");
        let config_at = args.iter().position(|arg| arg == "--mcp-config").unwrap();
        assert_eq!(args[config_at + 1], file.path().to_string_lossy());
        assert!(!args.iter().any(|arg| arg == "--strict-mcp-config"));
        assert!(!args.iter().any(|arg| arg == "--setting-sources"));
        let text = std::fs::read_to_string(file.path()).unwrap();
        assert!(text.contains("Bearer secret"), "{text}");
        assert!(text.contains("http://127.0.0.1:4747/mcp"), "{text}");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(file.path()).unwrap().permissions().mode() & 0o777;
            let dir_mode = std::fs::metadata(file.dir()).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600, "the config file is current-user only");
            assert_eq!(dir_mode, 0o700, "the config directory is current-user only");
        }
        let path = file.path().to_path_buf();
        let dir = file.dir().to_path_buf();
        drop(file);
        assert!(!path.exists());
        assert!(!dir.exists());
    }

    #[test]
    fn free_form_args_are_rejected() {
        let spellings = [
            json!(["--mcp-config", "value"]),
            json!(["--dangerously-skip-permissions"]),
            json!(["--permission-mode=bypassPermissions"]),
            json!(["-w"]),
            json!(["-w", "my-wt"]),
            json!(["-pw"]),
            json!(["--allow-dangerously-skip-permissions"]),
            json!(["--permission-prompt-tool", "bash"]),
            json!(["--max-budget-usd", "1"]),
            json!("not a list"),
        ];
        for args in spellings {
            let error = parse_config(&json!({"args": args}))
                .unwrap_err()
                .to_string();
            assert!(
                error.contains("free-form arguments are not supported"),
                "{args}: {error}"
            );
            for key in [
                "command",
                "model",
                "permission_mode",
                "allowed_tools",
                "disallowed_tools",
                "env",
                "secrets",
            ] {
                assert!(error.contains(key), "{key} missing from {error}");
            }
        }
    }

    #[test]
    fn unknown_keys_and_bad_values_are_rejected() {
        let error = parse_config(&json!({"typo": true}))
            .unwrap_err()
            .to_string();
        assert!(error.contains("typo"), "{error}");
        assert!(error.contains("invalid adapter config"), "{error}");
        let error = parse_config(&json!({"args": "not a list"}))
            .unwrap_err()
            .to_string();
        assert!(
            error.contains("free-form arguments are not supported"),
            "{error}"
        );
        let error = parse_config(&json!({"permission_mode": "yolo"}))
            .unwrap_err()
            .to_string();
        assert!(error.contains("permission_mode"), "{error}");
        assert!(error.contains("bypassPermissions"), "{error}");
        assert!(parse_config(&Value::Null).unwrap().command.is_none());
        let config = parse_config(&json!({"command": "/bin/fake", "env": {"A": "1"}})).unwrap();
        assert_eq!(config.command.as_deref(), Some("/bin/fake"));
        assert_eq!(config.env["A"], "1");
        assert!(parse_config(&json!({"effort": "bogus"})).is_err());
    }

    #[test]
    fn effort_passes_flag_on_command_line() {
        let spec = spec();
        let config = parse_config(&json!({"model": "opus", "effort": "xhigh"})).unwrap();
        let args = arguments(&spec, &config, None).unwrap();
        let pos = args.iter().position(|a| a == "--effort").expect("--effort");
        assert_eq!(args[pos + 1], "xhigh");
    }

    #[test]
    fn answer_only_adds_strict_mcp_config_independent_of_agent_id_and_normal_does_not() {
        let chat_cfg = json!({
            "permission_mode": "plan",
            "disallowed_tools": crate::restricted::CLAUDE_ANSWER_ONLY_DISALLOWED_TOOLS,
        });
        let mut normal_with_synthetic_id = spec();
        normal_with_synthetic_id.agent_id = "standalone-chat:chat-1".into();
        let normal_args = line(&normal_with_synthetic_id, chat_cfg.clone());
        assert!(!normal_args.iter().any(|a| a == "--strict-mcp-config"));

        let mut answer_only = spec();
        answer_only.agent_id = "agent-regular".into();
        answer_only.policy = RunPolicy::AnswerOnly;
        let expected_standalone_args = vec![
            "-p",
            "--output-format",
            "stream-json",
            "--verbose",
            "--permission-mode",
            "plan",
            "--disallowedTools",
            "Bash,Edit,Write,NotebookEdit,MultiEdit,Read,Glob,Grep",
            "--strict-mcp-config",
        ];
        assert_eq!(line(&answer_only, chat_cfg), expected_standalone_args);

        answer_only.mcp = Some(McpEndpoint {
            url: "http://localhost/mcp".into(),
            token: "secret".into(),
        });
        let args = line(&answer_only, json!({"allowed_tools": "Bash"}));
        let at = args.iter().position(|a| a == "--allowedTools").unwrap();
        assert_eq!(
            args[at + 1],
            "mcp__zerohead__memory_list,mcp__zerohead__memory_search,\
             mcp__zerohead__memory_read,mcp__zerohead__people_resolve"
        );
        answer_only.policy = RunPolicy::BotAnswerOnly;
        let bot = line(&answer_only, json!({"allowed_tools": "Bash"}));
        assert_eq!(
            bot[at + 1],
            format!("{},mcp__zerohead__message_file", args[at + 1])
        );
        assert!(bot.contains(&"--strict-mcp-config".to_string()));
    }
}
