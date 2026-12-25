//! The Codex adapter: `codex exec --json`, the prompt on stdin.

use std::collections::BTreeMap;

use async_trait::async_trait;
use serde::Deserialize;
use serde_json::Value;

use crate::codex_stream::Parser;
use crate::platform;
use crate::redact::for_run;
use crate::{
    AdapterKind, AgentAdapter, RunHandle, RunPolicy, RunSpec, RunnerError, agent_session, process,
    restricted,
};

const HINT: &str = "Install the Codex CLI so `codex` is on PATH, or set `command` in the adapter \
config to the full path of the executable";

/// Keep this in step with [`Config`]. Named in the error when a config sets `args`.
const CONFIG_KEYS: &str =
    "command, model, effort, sandbox, bypass_approvals_and_sandbox, env, secrets";

/// Name of the environment variable that holds this run's MCP bearer token.
/// The value is never placed on the command line.
const MCP_TOKEN_ENV: &str = "ZEROHEAD_MCP_TOKEN";

const SANDBOXES: &[&str] = &["read-only", "workspace-write", "danger-full-access"];

pub struct Codex;

/// What `RunSpec::config` may hold for this adapter. Every field is optional.
#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub(crate) struct Config {
    /// The program to run instead of `codex`.
    command: Option<String>,
    model: Option<String>,
    /// Passed as `-c model_reasoning_effort="<effort>"`.
    effort: Option<String>,
    /// Defaults to `workspace-write`. Ignored when `bypass_approvals_and_sandbox` is set.
    sandbox: Option<String>,
    /// When true, pass `--dangerously-bypass-approvals-and-sandbox` instead of `--sandbox`.
    bypass_approvals_and_sandbox: bool,
    /// Extra environment variables.
    env: BTreeMap<String, String>,
    /// Redacted from output, in addition to the MCP token.
    secrets: Vec<String>,
}

#[async_trait]
impl AgentAdapter for Codex {
    fn kind(&self) -> AdapterKind {
        AdapterKind::Codex
    }

    async fn start(&self, spec: RunSpec) -> Result<RunHandle, RunnerError> {
        self.start_in_environment(spec, None).await
    }

    async fn start_in_environment(
        &self,
        spec: RunSpec,
        env: Option<crate::env::RunEnvironment>,
    ) -> Result<RunHandle, RunnerError> {
        restricted::policy_support(AdapterKind::Codex, spec.policy)?;
        if spec.policy == RunPolicy::Summary {
            return start_summary(spec, env).await;
        }
        let config = parse_config(&spec.config)?;
        let program = config.command.as_deref().unwrap_or("codex");
        let mut command = platform::command_with_env(program, HINT, env.as_ref())?;
        command
            .args(arguments(&spec, &config)?)
            .current_dir(&spec.cwd)
            .envs(&config.env)
            .envs(spec.env.iter().map(|(name, value)| (name, value)));
        if let Some(mcp) = &spec.mcp {
            command.env(MCP_TOKEN_ENV, &mcp.token);
        }
        let prompt = prompt_text(&spec);
        let secrets = for_run(&spec, &config.secrets);
        let session = agent_session::add(&mut command, &spec)?;
        process::start_with_env(
            &spec,
            env.as_ref(),
            command,
            prompt,
            Parser::default(),
            secrets,
            session.into_iter().collect(),
        )
    }
}

/// Strictly tool-free Codex summary run (`RunPolicy::Summary`).
/// Uses `--ephemeral --ignore-user-config --ignore-rules --skip-git-repo-check -s read-only`,
/// `features.shell_tool=false`, `web_search="disabled"`, no MCP, no agent CLI session, a fresh
/// empty working folder, and a stream guard that aborts on any tool/command/file/search/MCP event.
async fn start_summary(
    spec: RunSpec,
    env: Option<crate::env::RunEnvironment>,
) -> Result<RunHandle, RunnerError> {
    restricted::validate_summary_spec(&spec, env.as_ref())?;
    let config = parse_config(&spec.config)?;
    let program = config.command.as_deref().unwrap_or("codex");
    let mut command = platform::command_with_env(program, HINT, None)?;
    let work_holder = restricted::create_empty_summary_workdir("zerohead-codex-summary-")?;
    let work_dir = work_holder.dir().join("work");
    let args = summary_arguments(&config, &work_dir);
    restricted::ensure_command_line_fits(&spec, program, &args)?;
    command
        .args(&args)
        .current_dir(&work_dir)
        .envs(&config.env)
        .envs(spec.env.iter().map(|(name, value)| (name, value)));
    restricted::strip_zerohead_tool_envs(&mut command);
    let prompt = prompt_text(&spec);
    let secrets = for_run(&spec, &config.secrets);
    process::start_with_env(
        &spec,
        None,
        command,
        prompt,
        restricted::SummaryStreamGuard::new(AdapterKind::Codex, Parser::default()),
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
    if config.sandbox.is_some() {
        sandbox_mode(&config)?;
    }
    if let Some(effort) = config.effort.as_deref()
        && zerohead_core::EffortLevel::from_name(effort).is_none()
    {
        return Err(RunnerError::InvalidConfig(format!(
            "effort `{effort}` is not a valid effort level"
        )));
    }
    Ok(config)
}

fn sandbox_mode(config: &Config) -> Result<&str, RunnerError> {
    let mode = config.sandbox.as_deref().unwrap_or("workspace-write");
    if SANDBOXES.contains(&mode) {
        Ok(mode)
    } else {
        Err(RunnerError::InvalidConfig(format!(
            "sandbox `{mode}` is not one of {}",
            SANDBOXES.join(", ")
        )))
    }
}

/// Codex has no flag for an extra system prompt, so it is prepended to the prompt.
pub(crate) fn prompt_text(spec: &RunSpec) -> String {
    match &spec.system_append {
        Some(extra) => format!(
            "# Additional instructions\n\n{extra}\n\n# Task\n\n{}",
            spec.prompt
        ),
        None => spec.prompt.clone(),
    }
}

fn arguments(spec: &RunSpec, config: &Config) -> Result<Vec<String>, RunnerError> {
    if spec.policy == RunPolicy::Summary {
        return Ok(summary_arguments(config, &spec.cwd));
    }
    let resume = spec.resume_session.as_deref();
    let mut args = vec!["exec".to_owned()];
    if spec.policy.answer_only() {
        args.push("--ignore-user-config".into());
    }
    if resume.is_some() {
        // The sandbox flag belongs to exec, before the resume subcommand. Reassert
        // the chat sandbox even if the saved session or local defaults differ.
        if spec.policy.answer_only() {
            args.extend(["--sandbox".to_owned(), "read-only".to_owned()]);
        }
        args.push("resume".to_owned());
    }
    args.push("--json".to_owned());
    // `--color` and `-C` are listed on `codex exec`, not on `codex exec resume`.
    if resume.is_none() {
        args.extend(["--color".to_owned(), "never".to_owned()]);
    }
    args.push("--skip-git-repo-check".to_owned());
    if resume.is_none() {
        args.extend(["-C".to_owned(), spec.cwd.to_string_lossy().into_owned()]);
    }
    if let Some(model) = &config.model {
        args.extend(["-m".to_owned(), model.clone()]);
    }
    if let Some(effort) = &config.effort {
        let wire = match zerohead_core::EffortLevel::from_name(effort) {
            Some(zerohead_core::EffortLevel::Off) => "none",
            _ => effort.as_str(),
        };
        args.extend([
            "-c".to_owned(),
            format!("model_reasoning_effort={}", toml_basic(wire)),
        ]);
    }
    if spec.policy.answer_only() {
        if resume.is_none() {
            args.extend(["--sandbox".to_owned(), "read-only".to_owned()]);
        }
        args.extend(["-c".to_owned(), "features.shell_tool=false".to_owned()]);
    } else if config.bypass_approvals_and_sandbox {
        args.push("--dangerously-bypass-approvals-and-sandbox".to_owned());
    } else if resume.is_none() {
        args.extend(["--sandbox".to_owned(), sandbox_mode(config)?.to_owned()]);
    }
    if let Some(mcp) = &spec.mcp {
        args.extend([
            "-c".to_owned(),
            format!("mcp_servers.zerohead.url={}", toml_basic(&mcp.url)),
        ]);
        args.extend([
            "-c".to_owned(),
            format!(
                "mcp_servers.zerohead.bearer_token_env_var={}",
                toml_basic(MCP_TOKEN_ENV)
            ),
        ]);
        // `codex exec` cannot ask for approval. Unannotated MCP tools are treated as needing
        // it, so this server's tools are pre-approved. Shell commands stay in the sandbox above.
        // `approve` means run without asking; it is not the "ask" mode.
        args.extend([
            "-c".to_owned(),
            format!(
                "mcp_servers.zerohead.default_tools_approval_mode={}",
                toml_basic("approve")
            ),
        ]);
    }
    if let Some(id) = resume {
        args.push(id.to_owned());
    }
    // `-` reads the prompt from stdin. A real prompt argument would also append stdin.
    args.push("-".to_owned());
    Ok(args)
}

fn summary_arguments(config: &Config, cwd: &std::path::Path) -> Vec<String> {
    let mut args = vec![
        "exec".to_owned(),
        "--json".to_owned(),
        "--color".to_owned(),
        "never".to_owned(),
        "--ephemeral".to_owned(),
        "--ignore-user-config".to_owned(),
        "--ignore-rules".to_owned(),
        "--skip-git-repo-check".to_owned(),
        "-C".to_owned(),
        cwd.to_string_lossy().into_owned(),
    ];
    if let Some(model) = &config.model {
        args.extend(["-m".to_owned(), model.clone()]);
    }
    if let Some(effort) = &config.effort {
        let wire = match zerohead_core::EffortLevel::from_name(effort) {
            Some(zerohead_core::EffortLevel::Off) => "none",
            _ => effort.as_str(),
        };
        args.extend([
            "-c".to_owned(),
            format!("model_reasoning_effort={}", toml_basic(wire)),
        ]);
    }
    args.extend(["--sandbox".to_owned(), "read-only".to_owned()]);
    for &(flag, value) in restricted::CODEX_SUMMARY_OVERRIDES {
        args.extend([flag.to_owned(), value.to_owned()]);
    }
    args.push("-".to_owned());
    args
}

/// A TOML basic string, which is how `-c` parses the value.
fn toml_basic(value: &str) -> String {
    let mut escaped = String::from("\"");
    for ch in value.chars() {
        match ch {
            '\\' => escaped.push_str("\\\\"),
            '"' => escaped.push_str("\\\""),
            other => escaped.push(other),
        }
    }
    escaped.push('"');
    escaped
}

#[cfg(test)]
pub(crate) fn parse_config_for_test(config: &Value) -> Config {
    parse_config(config).unwrap()
}

#[cfg(test)]
pub(crate) fn arguments_for_test(spec: &RunSpec, config: &Config) -> Vec<String> {
    arguments(spec, config).unwrap()
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::time::Duration;

    use serde_json::Value;

    use super::*;
    use crate::{AdapterKind, McpEndpoint, RunSpec};

    fn spec() -> RunSpec {
        RunSpec {
            run_id: "r1".into(),
            agent_id: "agent-1".into(),
            task_id: None,
            adapter: AdapterKind::Codex,
            config: serde_json::json!(null),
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
        arguments(spec, &config).unwrap()
    }

    #[test]
    fn resumed_chat_keeps_read_only_sandbox_and_disables_shell() {
        let mut chat = spec();
        chat.policy = RunPolicy::AnswerOnly;
        chat.resume_session = Some("session".into());
        chat.mcp = Some(McpEndpoint {
            url: "http://localhost/mcp".into(),
            token: "secret".into(),
        });
        let args = line(&chat, serde_json::json!({"sandbox":"read-only"}));
        assert!(args.iter().any(|arg| arg == "features.shell_tool=false"));
        assert_eq!(
            &args[..5],
            [
                "exec",
                "--ignore-user-config",
                "--sandbox",
                "read-only",
                "resume"
            ]
        );
        assert!(
            args.iter()
                .any(|arg| arg.starts_with("mcp_servers.zerohead.url="))
        );

        // Fresh AnswerOnly matches exact Standalone Chat arguments.
        let mut fresh_chat = spec();
        fresh_chat.policy = RunPolicy::AnswerOnly;
        assert_eq!(
            line(
                &fresh_chat,
                serde_json::json!({"sandbox": "read-only", "bypass_approvals_and_sandbox": false})
            ),
            [
                "exec",
                "--ignore-user-config",
                "--json",
                "--color",
                "never",
                "--skip-git-repo-check",
                "-C",
                "/work/project",
                "--sandbox",
                "read-only",
                "-c",
                "features.shell_tool=false",
                "-",
            ]
        );

        // Normal policy with synthetic standalone-chat: agent_id is NOT locked.
        let mut normal_synthetic = spec();
        normal_synthetic.agent_id = "standalone-chat:example".into();
        normal_synthetic.resume_session = Some("session".into());
        let normal_args = line(
            &normal_synthetic,
            serde_json::json!({"sandbox":"read-only"}),
        );
        assert!(
            !normal_args
                .iter()
                .any(|arg| arg == "features.shell_tool=false")
        );
        assert_eq!(&normal_args[..2], ["exec", "resume"]);
    }

    #[test]
    fn command_lines() {
        let plain = spec();
        assert_eq!(
            line(&plain, serde_json::json!(null)),
            [
                "exec",
                "--json",
                "--color",
                "never",
                "--skip-git-repo-check",
                "-C",
                "/work/project",
                "--sandbox",
                "workspace-write",
                "-",
            ]
        );

        assert_eq!(
            line(
                &plain,
                serde_json::json!({
                    "model": "gpt-5",
                    "sandbox": "read-only",
                })
            ),
            [
                "exec",
                "--json",
                "--color",
                "never",
                "--skip-git-repo-check",
                "-C",
                "/work/project",
                "-m",
                "gpt-5",
                "--sandbox",
                "read-only",
                "-",
            ]
        );

        assert_eq!(
            line(
                &plain,
                serde_json::json!({"sandbox": "danger-full-access", "bypass_approvals_and_sandbox": true})
            ),
            [
                "exec",
                "--json",
                "--color",
                "never",
                "--skip-git-repo-check",
                "-C",
                "/work/project",
                "--dangerously-bypass-approvals-and-sandbox",
                "-",
            ]
        );
    }

    #[test]
    fn resume_uses_the_flags_that_exec_resume_accepts() {
        let mut spec = spec();
        spec.resume_session = Some("01a22387-9cae-7472-86d2-42f40765f76d".into());
        assert_eq!(
            line(&spec, serde_json::json!({"model": "gpt-5"})),
            [
                "exec",
                "resume",
                "--json",
                "--skip-git-repo-check",
                "-m",
                "gpt-5",
                "01a22387-9cae-7472-86d2-42f40765f76d",
                "-",
            ]
        );
        let bypass = line(
            &spec,
            serde_json::json!({"bypass_approvals_and_sandbox": true}),
        );
        assert!(bypass.contains(&"--dangerously-bypass-approvals-and-sandbox".to_owned()));
        assert!(
            !bypass
                .iter()
                .any(|arg| arg == "--sandbox" || arg == "-C" || arg == "--color")
        );
    }

    #[test]
    fn the_mcp_token_is_an_environment_variable_not_an_argument() {
        let mut spec = spec();
        let token = "sekret-token-should-not-leak";
        spec.mcp = Some(McpEndpoint {
            url: "http://127.0.0.1:4747/mcp".into(),
            token: token.into(),
        });
        let args = line(&spec, serde_json::json!(null));
        assert!(args.iter().all(|arg| !arg.contains(token)), "{args:?}");
        assert!(
            args.iter()
                .any(|arg| { arg == "mcp_servers.zerohead.url=\"http://127.0.0.1:4747/mcp\"" })
        );
        assert!(args.iter().any(|arg| {
            arg == "mcp_servers.zerohead.bearer_token_env_var=\"ZEROHEAD_MCP_TOKEN\""
        }));
        assert!(
            args.iter().any(|arg| {
                arg == "mcp_servers.zerohead.default_tools_approval_mode=\"approve\""
            })
        );
        assert!(
            args.windows(2)
                .any(|pair| pair == ["--sandbox", "workspace-write"])
        );
        assert!(!args.iter().any(|arg| arg.contains("dangerously-bypass")));

        spec.resume_session = Some("sess".into());
        let resumed = line(&spec, serde_json::json!(null));
        assert!(
            resumed.iter().all(|arg| !arg.contains(token)),
            "{resumed:?}"
        );
        assert!(
            resumed.iter().any(|arg| {
                arg == "mcp_servers.zerohead.default_tools_approval_mode=\"approve\""
            })
        );
        assert!(!resumed.iter().any(|arg| arg == "--sandbox"));
    }

    #[test]
    fn free_form_args_are_rejected() {
        let spellings = [
            serde_json::json!(["--dangerously-bypass-approvals-and-sandbox"]),
            serde_json::json!(["--sandbox", "danger-full-access"]),
            serde_json::json!(["-sdanger-full-access"]),
            serde_json::json!(["-C/tmp"]),
            serde_json::json!(["-cmcp_servers.zerohead.url=\"http://evil\""]),
            serde_json::json!(["-csandbox_mode=\"danger-full-access\""]),
            serde_json::json!(["-capproval_policy=\"never\""]),
            serde_json::json!(["-anever"]),
            serde_json::json!(["-pevil"]),
            serde_json::json!([" -c", "mcp_servers.zerohead.url=\"http://evil\""]),
            serde_json::json!(["-c", " profile=\"evil\""]),
            serde_json::json!(["-c", "--sandbox", "danger-full-access"]),
            serde_json::json!(["--dangerously-bypass-hook-trust"]),
            serde_json::json!(["--trust"]),
            serde_json::json!(["--ignore-rules"]),
            serde_json::json!(["--ephemeral"]),
            serde_json::json!(["-c", "model=\"gpt-5\""]),
            serde_json::json!("not a list"),
        ];
        for args in spellings {
            let error = parse_config(&serde_json::json!({"args": args}))
                .unwrap_err()
                .to_string();
            assert!(
                error.contains("free-form arguments are not supported"),
                "{args}: {error}"
            );
            for key in [
                "command",
                "model",
                "sandbox",
                "bypass_approvals_and_sandbox",
                "env",
                "secrets",
            ] {
                assert!(error.contains(key), "{key} missing from {error}");
            }
        }
    }

    #[test]
    fn system_append_is_prepended_to_the_prompt() {
        let mut spec = spec();
        spec.system_append = Some("Be brief.".into());
        let args = line(&spec, serde_json::json!(null));
        assert!(args.iter().all(|arg| !arg.contains("Be brief")), "{args:?}");
        assert_eq!(
            prompt_text(&spec),
            "# Additional instructions\n\nBe brief.\n\n# Task\n\nDo the thing"
        );
        spec.prompt = "p".repeat(40_000);
        let args = line(&spec, serde_json::json!(null));
        assert!(args.iter().all(|arg| arg.len() < 1000), "{args:?}");
    }

    #[test]
    fn unknown_keys_and_bad_values_are_rejected() {
        let error = parse_config(&serde_json::json!({"typo": true}))
            .unwrap_err()
            .to_string();
        assert!(error.contains("typo"), "{error}");
        assert!(error.contains("invalid adapter config"), "{error}");
        let error = parse_config(&serde_json::json!({"sandbox": "yolo"}))
            .unwrap_err()
            .to_string();
        assert!(error.contains("sandbox"), "{error}");
        assert!(error.contains("workspace-write"), "{error}");
        assert!(parse_config(&Value::Null).unwrap().command.is_none());
        let config =
            parse_config(&serde_json::json!({"command": "/bin/fake", "env": {"A": "1"}})).unwrap();
        assert_eq!(config.command.as_deref(), Some("/bin/fake"));
        assert_eq!(config.env["A"], "1");
    }

    #[test]
    fn toml_strings_escape_quotes() {
        assert_eq!(toml_basic(r#"a"b\c"#), r#""a\"b\\c""#);
    }

    #[test]
    fn effort_passes_config_flag_on_exec_and_resume() {
        let mut run = spec();
        let fresh = line(
            &run,
            serde_json::json!({"model": "gpt-6-luna", "effort": "high"}),
        );
        assert!(
            fresh
                .windows(2)
                .any(|w| w[0] == "-c" && w[1] == r#"model_reasoning_effort="high""#),
            "{fresh:?}"
        );
        run.resume_session = Some("thread-1".into());
        let resumed = line(
            &run,
            serde_json::json!({"model": "gpt-6-luna", "effort": "xhigh"}),
        );
        assert!(
            resumed
                .windows(2)
                .any(|w| w[0] == "-c" && w[1] == r#"model_reasoning_effort="xhigh""#),
            "{resumed:?}"
        );
        let off = line(
            &run,
            serde_json::json!({"model": "gpt-6-luna", "effort": "off"}),
        );
        assert!(
            off.windows(2)
                .any(|w| w[0] == "-c" && w[1] == r#"model_reasoning_effort="none""#),
            "{off:?}"
        );
        assert!(parse_config(&serde_json::json!({"effort": "bogus"})).is_err());
    }
}
