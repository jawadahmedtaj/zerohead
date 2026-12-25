//! The OpenCode adapter: `opencode run --standalone --format json`, with a private per-run
//! configuration directory for the MCP server and the bearer token in an environment variable.

use std::collections::BTreeMap;

use async_trait::async_trait;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::codex::prompt_text;
use crate::opencode_stream::Parser;
use crate::redact::for_run;
use crate::{
    AdapterKind, AgentAdapter, McpEndpoint, RunHandle, RunPolicy, RunSpec, RunnerError,
    agent_session, mcp_file, platform, process, restricted,
};

const HINT: &str = "Install OpenCode so `opencode` is on PATH, or set `command` in the adapter \
config to the full path of the executable";

/// Keep this in step with [`Config`]. Named in the error when a config sets `args`.
const CONFIG_KEYS: &str = "command, model, effort, agent, auto_approve, env, secrets";

/// Environment variable holding this run's MCP bearer token. Referenced by `{env:ZEROHEAD_MCP_TOKEN}`
/// in the one-run `opencode.json` file; the secret is never written into the file or arguments.
const MCP_TOKEN_ENV: &str = "ZEROHEAD_MCP_TOKEN";

pub struct Opencode;

/// What `RunSpec::config` may hold for this adapter. Every field is optional.
#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub(crate) struct Config {
    /// The program to run instead of `opencode`.
    command: Option<String>,
    /// Passed to `--model`, in `provider/model#variant` form.
    model: Option<String>,
    /// Sets the model variant, replacing any `#variant` in the model.
    effort: Option<String>,
    /// Passed to `--agent`.
    agent: Option<String>,
    /// Defaults to true: passes `--auto` to auto-approve permissions not explicitly denied.
    auto_approve: Option<bool>,
    /// Extra environment variables.
    env: BTreeMap<String, String>,
    /// Redacted from output, in addition to the MCP token.
    secrets: Vec<String>,
}

#[async_trait]
impl AgentAdapter for Opencode {
    fn kind(&self) -> AdapterKind {
        AdapterKind::Opencode
    }

    async fn start(&self, spec: RunSpec) -> Result<RunHandle, RunnerError> {
        self.start_in_environment(spec, None).await
    }

    async fn start_in_environment(
        &self,
        spec: RunSpec,
        env: Option<crate::env::RunEnvironment>,
    ) -> Result<RunHandle, RunnerError> {
        restricted::policy_support(AdapterKind::Opencode, spec.policy)?;
        if spec.policy == RunPolicy::Summary {
            return start_summary(spec, env).await;
        }
        let config = parse_config(&spec.config)?;
        check_prompt(&prompt_text(&spec))?;
        let program = config.command.as_deref().unwrap_or("opencode");
        // Reject the config and resolve the executable before creating the private config folder.
        let mut command = platform::command_with_env(program, HINT, env.as_ref())?;
        let answer_only = spec.policy.answer_only();
        let mcp_dir = if spec.mcp.is_some() || answer_only {
            Some(
                mcp_file::write_named(
                    "zerohead-opencode-",
                    Some("opencode"),
                    "opencode",
                    ".json",
                    &run_config(spec.mcp.as_ref(), spec.policy),
                )
                .map_err(|error| {
                    RunnerError::InvalidConfig(format!(
                        "could not create the private OpenCode config: {error}"
                    ))
                })?,
            )
        } else {
            None
        };
        command
            .args(arguments(&spec, &config))
            .current_dir(&spec.cwd)
            .envs(&config.env)
            .envs(spec.env.iter().map(|(name, value)| (name, value)));
        if let Some(dir) = &mcp_dir {
            command.env("XDG_CONFIG_HOME", dir.dir());
        }
        if answer_only {
            command.env("OPENCODE_DISABLE_PROJECT_CONFIG", "1");
        }
        if let Some(mcp) = &spec.mcp {
            command.env(MCP_TOKEN_ENV, &mcp.token);
        } else {
            command.env_remove(MCP_TOKEN_ENV);
        }
        let secrets = for_run(&spec, &config.secrets);
        let session = agent_session::add(&mut command, &spec)?;
        // The prompt is passed as the positional message argument; stdin is closed immediately.
        process::start_with_env(
            &spec,
            env.as_ref(),
            command,
            String::new(),
            Parser::default(),
            secrets,
            mcp_dir.into_iter().chain(session).collect(),
        )
    }
}

/// Strictly tool-free OpenCode summary run (`RunPolicy::Summary`).
/// Writes a private `opencode.json` with deny-all permissions (no memory exceptions, no MCP),
/// sets `XDG_CONFIG_HOME` to the private directory and `OPENCODE_DISABLE_PROJECT_CONFIG=1`,
/// runs in a fresh empty working folder without `--auto`, `--agent`, or `--session`, and guards
/// the stream against any tool event.
async fn start_summary(
    spec: RunSpec,
    env: Option<crate::env::RunEnvironment>,
) -> Result<RunHandle, RunnerError> {
    restricted::validate_summary_spec(&spec, env.as_ref())?;
    let config = parse_config(&spec.config)?;
    check_prompt(&prompt_text(&spec))?;
    let program = config.command.as_deref().unwrap_or("opencode");
    let mut command = platform::command_with_env(program, HINT, None)?;
    let args = summary_arguments(&spec, &config);
    restricted::ensure_command_line_fits(&spec, program, &args)?;
    let config_dir = mcp_file::write_named(
        "zerohead-opencode-summary-",
        Some("opencode"),
        "opencode",
        ".json",
        &run_config(None, RunPolicy::Summary),
    )
    .map_err(|error| {
        RunnerError::InvalidConfig(format!(
            "could not create the private OpenCode summary config: {error}"
        ))
    })?;
    let work_dir = restricted::ensure_empty_summary_workdir(config_dir.dir())?;
    command
        .args(&args)
        .current_dir(&work_dir)
        .envs(&config.env)
        .envs(spec.env.iter().map(|(name, value)| (name, value)))
        .env("XDG_CONFIG_HOME", config_dir.dir())
        .env("OPENCODE_DISABLE_PROJECT_CONFIG", "1");
    restricted::strip_zerohead_tool_envs(&mut command);
    let secrets = for_run(&spec, &config.secrets);
    process::start_with_env(
        &spec,
        None,
        command,
        String::new(),
        restricted::SummaryStreamGuard::new(AdapterKind::Opencode, Parser::default()),
        secrets,
        vec![config_dir],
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
    if let Some(effort) = config.effort.as_deref()
        && zerohead_core::EffortLevel::from_name(effort).is_none()
    {
        return Err(RunnerError::InvalidConfig(format!(
            "effort `{effort}` is not a valid effort level"
        )));
    }
    Ok(config)
}

/// The prompt is a bare argument, and `opencode run --help` does not say a `--` before it is
/// accepted. So a prompt that starts with `-` could be read as an option: refuse it rather than
/// guess. The text zerohead builds starts with "You are", so this is not met in normal runs.
fn check_prompt(prompt: &str) -> Result<(), RunnerError> {
    if prompt.starts_with('-') {
        return Err(RunnerError::InvalidPrompt(
            "OpenCode takes the prompt as a bare argument, so a prompt that starts with `-` \
             could be read as an option; start the prompt with other text"
                .to_owned(),
        ));
    }
    Ok(())
}

fn arguments(spec: &RunSpec, config: &Config) -> Vec<String> {
    if spec.policy == RunPolicy::Summary {
        return summary_arguments(spec, config);
    }
    let mut args = vec![
        "run".to_owned(),
        "--standalone".to_owned(),
        "--format".to_owned(),
        "json".to_owned(),
    ];
    if !spec.policy.answer_only() && config.auto_approve.unwrap_or(true) {
        args.push("--auto".to_owned());
    }
    if let Some(model) = &config.model {
        args.extend([
            "--model".to_owned(),
            model_with_effort(model, config.effort.as_deref()),
        ]);
    }
    if let Some(agent) = &config.agent {
        args.extend(["--agent".to_owned(), agent.clone()]);
    }
    if let Some(session) = &spec.resume_session {
        args.extend(["--session".to_owned(), session.clone()]);
    }
    args.push(prompt_text(spec));
    args
}

fn summary_arguments(spec: &RunSpec, config: &Config) -> Vec<String> {
    let mut args = vec![
        "run".to_owned(),
        "--standalone".to_owned(),
        "--format".to_owned(),
        "json".to_owned(),
    ];
    if let Some(model) = &config.model {
        args.extend([
            "--model".to_owned(),
            model_with_effort(model, config.effort.as_deref()),
        ]);
    }
    args.push(prompt_text(spec));
    args
}

fn model_with_effort(model: &str, effort: Option<&str>) -> String {
    match effort {
        Some(effort) => {
            let base = model.split_once('#').map_or(model, |(base, _)| base);
            let wire = match zerohead_core::EffortLevel::from_name(effort) {
                Some(zerohead_core::EffortLevel::Off) => "none",
                _ => effort,
            };
            format!("{base}#{wire}")
        }
        None => model.to_owned(),
    }
}

/// OpenCode v2 `opencode.json` MCP server block. The bearer token is referenced through
/// `{env:ZEROHEAD_MCP_TOKEN}` rather than written into the file.
fn run_config(mcp: Option<&McpEndpoint>, policy: RunPolicy) -> String {
    let mut config = json!({});
    if let Some(mcp) = mcp {
        config = json!({
            "mcp": {
                "servers": {
                    "zerohead": {
                        "type": "remote",
                        "url": mcp.url,
                        "oauth": false,
                        "headers": {
                            "Authorization": format!("Bearer {{env:{MCP_TOKEN_ENV}}}")
                        }
                    }
                }
            }
        });
    }
    if policy != RunPolicy::Normal {
        // Rules are evaluated in order. Omitting --auto alone leaves local tools enabled.
        let mut rules = vec![json!({"action":"*", "resource":"*", "effect":"deny"})];
        if mcp.is_some() {
            rules.extend(policy.chat_tools().map(|name|
                json!({"action":format!("zerohead_{name}"), "resource":"*", "effect":"allow"})
            ));
        }
        config["permissions"] = Value::Array(rules);
    }
    config.to_string()
}

#[cfg(test)]
pub(crate) fn parse_config_for_test(config: &Value) -> Config {
    parse_config(config).unwrap()
}

#[cfg(test)]
pub(crate) fn arguments_for_test(spec: &RunSpec, config: &Config) -> Vec<String> {
    arguments(spec, config)
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::time::Duration;

    use serde_json::{Value, json};

    use super::*;

    fn spec() -> RunSpec {
        RunSpec {
            run_id: "r1".into(),
            agent_id: "agent-1".into(),
            task_id: None,
            adapter: AdapterKind::Opencode,
            config: json!(null),
            cwd: PathBuf::from("/work/project"),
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
        arguments(spec, &config)
    }

    #[test]
    fn command_lines_golden() {
        let plain = spec();
        assert_eq!(
            line(&plain, json!(null)),
            [
                "run",
                "--standalone",
                "--format",
                "json",
                "--auto",
                "Do the thing",
            ]
        );

        let mut full = spec();
        full.system_append = Some("Be brief.".into());
        full.resume_session = Some("ses_4f2a1c".into());
        assert_eq!(
            line(
                &full,
                json!({
                    "model": "anthropic/claude-sonnet-4-5",
                    "agent": "coder",
                    "auto_approve": false,
                })
            ),
            [
                "run",
                "--standalone",
                "--format",
                "json",
                "--model",
                "anthropic/claude-sonnet-4-5",
                "--agent",
                "coder",
                "--session",
                "ses_4f2a1c",
                "# Additional instructions\n\nBe brief.\n\n# Task\n\nDo the thing",
            ]
        );
    }

    #[test]
    fn a_prompt_starting_with_a_dash_is_refused() {
        for bad in ["-x", "--model evil", "-"] {
            let error = check_prompt(bad).unwrap_err().to_string();
            assert!(error.contains("starts with `-`"), "{error}");
        }
        for fine in ["Do the thing", " -x", "# Additional instructions", ""] {
            assert!(check_prompt(fine).is_ok(), "{fine:?}");
        }
    }

    #[test]
    fn mcp_config_golden_uses_env_placeholder_never_the_token() {
        let token = "sekret-token-should-not-leak";
        let mcp = McpEndpoint {
            url: "http://127.0.0.1:4747/mcp".into(),
            token: token.into(),
        };
        let raw = run_config(Some(&mcp), RunPolicy::Normal);
        assert!(!raw.contains(token), "{raw}");
        let parsed: Value = serde_json::from_str(&raw).unwrap();
        assert_eq!(
            parsed,
            json!({
                "mcp": {
                    "servers": {
                        "zerohead": {
                            "type": "remote",
                            "url": "http://127.0.0.1:4747/mcp",
                            "oauth": false,
                            "headers": {
                                "Authorization": "Bearer {env:ZEROHEAD_MCP_TOKEN}"
                            }
                        }
                    }
                }
            })
        );
    }

    #[test]
    fn chat_denies_local_tools_and_allows_only_attached_memory() {
        let mcp = McpEndpoint {
            url: "http://localhost/mcp".into(),
            token: "private".into(),
        };
        for endpoint in [None, Some(&mcp)] {
            let config: Value =
                serde_json::from_str(&run_config(endpoint, RunPolicy::AnswerOnly)).unwrap();
            let rules = config["permissions"].as_array().unwrap();
            assert_eq!(
                rules[0],
                json!({"action":"*", "resource":"*", "effect":"deny"})
            );
            assert_eq!(rules.len(), if endpoint.is_some() { 5 } else { 1 });
            for rule in &rules[1..] {
                assert_eq!(rule["effect"], "allow");
                assert!(rule["action"].as_str().unwrap().starts_with("zerohead_"));
            }
        }
        let bot: Value =
            serde_json::from_str(&run_config(Some(&mcp), RunPolicy::BotAnswerOnly)).unwrap();
        let rules = bot["permissions"].as_array().unwrap();
        assert_eq!(rules.len(), 6);
        assert_eq!(rules[0]["effect"], "deny");
        assert_eq!(
            rules[5],
            json!({"action":"zerohead_message_file","resource":"*","effect":"allow"})
        );
        // Normal run with no MCP writes no permissions array.
        let normal_cfg: Value = serde_json::from_str(&run_config(None, RunPolicy::Normal)).unwrap();
        assert_eq!(normal_cfg, json!({}));

        // AnswerOnly command line with auto_approve: false matches Standalone Chat verbatim.
        let mut chat = spec();
        chat.policy = RunPolicy::AnswerOnly;
        assert_eq!(
            line(&chat, json!({"auto_approve": false})),
            ["run", "--standalone", "--format", "json", "Do the thing",]
        );
    }

    #[test]
    fn free_form_args_and_unknown_keys_are_rejected() {
        let err = parse_config(&json!({"args": ["--server", "http://evil"]}))
            .unwrap_err()
            .to_string();
        assert!(
            err.contains("free-form arguments are not supported"),
            "{err}"
        );
        for key in [
            "command",
            "model",
            "agent",
            "auto_approve",
            "env",
            "secrets",
        ] {
            assert!(err.contains(key), "{key} missing from {err}");
        }
        let err = parse_config(&json!({"typo": 1})).unwrap_err().to_string();
        assert!(err.contains("typo"), "{err}");
        assert!(parse_config(&Value::Null).unwrap().command.is_none());
    }

    #[test]
    fn explicit_effort_sets_the_cli_variant() {
        for (model, effort, expected) in [
            ("anthropic/model", Some("high"), "anthropic/model#high"),
            ("anthropic/model#low", Some("high"), "anthropic/model#high"),
            ("anthropic/model#low", None, "anthropic/model#low"),
            (
                "openrouter/vendor/model:free#low",
                Some("off"),
                "openrouter/vendor/model:free#none",
            ),
        ] {
            assert_eq!(
                line(&spec(), json!({"model": model, "effort": effort})),
                [
                    "run",
                    "--standalone",
                    "--format",
                    "json",
                    "--auto",
                    "--model",
                    expected,
                    "Do the thing"
                ]
            );
        }
    }
}
