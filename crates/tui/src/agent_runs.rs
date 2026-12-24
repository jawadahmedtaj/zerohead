//! What an agent with one or several runs does, and which of them a stop ends. The words and the
//! rules are the app's (`doingWords` in `web/src/lib/agentsState.ts`, `stopQuestion` and
//! `agentRunRows` in `web/src/lib/team.ts`).

use crossterm::event::{KeyCode, KeyEvent};
use jiff::tz::TimeZone;
use zerohead_core::{Agent, AgentId, CompanyId, Purpose, Run, RunId, RunStatus, Task, TaskKind};

use crate::browse::Call;
use crate::confirm::{Confirm, ConfirmKey};
use crate::state::{clock_time, count_word};

/// The runs that are running, the last to start first, whatever order they are given in. The IDs
/// settle a tie.
pub fn going_runs<'a>(runs: impl IntoIterator<Item = &'a Run>) -> Vec<&'a Run> {
    let mut going: Vec<&Run> = runs
        .into_iter()
        .filter(|run| run.status == RunStatus::Running)
        .collect();
    going.sort_by(|a, b| {
        let start = |run: &Run| run.started_at.unwrap_or(run.created_at);
        (start(b), b.id.as_str()).cmp(&(start(a), a.id.as_str()))
    });
    going
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RunIs {
    /// An answer in a chat.
    Talk,
    /// A task, or a run with no task.
    Work,
    /// A summary of older messages: neither an answer nor work.
    Summary,
}

/// What a run is, from its task and itself, never guessed. The list of tasks leaves chats out, so
/// a chat's task is usually not loaded and the run says it (`purpose`, API level 71).
pub fn run_is(run: &Run, task: Option<&Task>) -> RunIs {
    if run.purpose == Some(Purpose::Summary) {
        return RunIs::Summary;
    }
    let chat = match task {
        Some(task) => task.kind == TaskKind::Chat,
        None => run.purpose == Some(Purpose::Chat),
    };
    if chat { RunIs::Talk } else { RunIs::Work }
}

pub fn task_of<'a>(run: &Run, tasks: &'a [Task]) -> Option<&'a Task> {
    let id = run.task_id.as_ref()?;
    tasks.iter().find(|task| &task.id == id)
}

/// An agent's work in a line. `more` is its end, which stays where the line is cut to fit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Doing {
    pub main: String,
    pub more: String,
}

/// What this agent does: its work, named by the task that started last, how much more there is,
/// and that it also answers. `None` when nothing of it is going.
pub fn agent_doing(agent: &AgentId, runs: &[Run], tasks: &[Task]) -> Option<Doing> {
    let going = going_runs(runs.iter().filter(|run| &run.agent_id == agent));
    if going.is_empty() {
        return None;
    }
    let mut talks = false;
    let mut work: Vec<Option<&str>> = Vec::new();
    for run in going {
        let task = task_of(run, tasks);
        match run_is(run, task) {
            RunIs::Talk => talks = true,
            RunIs::Work => work.push(task.map(|task| task.title.as_str())),
            RunIs::Summary => {}
        }
    }
    let Some(title) = work.first() else {
        return Some(Doing {
            main: if talks { "Answering" } else { "Working" }.into(),
            more: String::new(),
        });
    };
    let also = if talks { " · also answering" } else { "" };
    let others = work.len() - 1;
    // The last one has no name to say, so the others are not made to look like the newest.
    if title.is_none() && others > 0 {
        return Some(Doing {
            main: format!("Working on {} things", count_word(work.len())),
            more: also.into(),
        });
    }
    let more = if others > 0 {
        format!(" and {others} more{also}")
    } else {
        also.to_owned()
    };
    let main = title.unwrap_or("Working");
    let main = if more.is_empty() {
        main
    } else {
        main.trim_end_matches(|c: char| ".,;:".contains(c) || c.is_whitespace())
    };
    Some(Doing {
        main: main.to_owned(),
        more,
    })
}

/// "Ada is answering", "Ada is working on Fix the login": Home's row, after the name.
pub fn working_words(run: &Run, task: Option<&Task>) -> String {
    match (run_is(run, task), task) {
        (RunIs::Talk, _) => "is answering".into(),
        (_, Some(task)) => format!("is working on {}", task.title),
        (_, None) => "is working".into(),
    }
}

/// Every running run of the agent, then its newest others, `max` rows in all.
pub fn agent_run_rows<'a>(agent: &AgentId, runs: &'a [Run], max: usize) -> Vec<&'a Run> {
    let mut rows = going_runs(runs.iter().filter(|run| &run.agent_id == agent));
    let mut rest: Vec<&Run> = runs
        .iter()
        .filter(|run| &run.agent_id == agent && run.status != RunStatus::Running)
        .collect();
    rest.sort_by_key(|run| std::cmp::Reverse(run.created_at));
    rest.truncate(max.saturating_sub(rows.len()));
    rows.append(&mut rest);
    rows
}

/// The question before one run is stopped.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StopQuestion {
    pub title: String,
    pub body: String,
    pub action: &'static str,
}

/// Which run ends, and that the agent's `others` go on.
pub fn stop_question(
    name: &str,
    run: &Run,
    task: Option<&Task>,
    others: usize,
    now_ms: i64,
    zone: &TimeZone,
) -> StopQuestion {
    let talk = run_is(run, task) == RunIs::Talk;
    let rest = match others {
        0 => String::new(),
        1 => format!(" {name}'s other run goes on."),
        n => format!(" {name}'s {} other runs go on.", count_word(n)),
    };
    StopQuestion {
        title: format!("Stop {name}'s {}?", if talk { "reply" } else { "run" }),
        body: format!(
            "Its {} ends now. What it changed so far stays.{rest}",
            which(run, task, now_ms, zone)
        ),
        action: if talk {
            "Stop the reply"
        } else {
            "Stop the run"
        },
    }
}

/// Several chats can answer at once and look alike, so a reply is told by when it started.
fn which(run: &Run, task: Option<&Task>, now_ms: i64, zone: &TimeZone) -> String {
    let since = clock_time(run.started_at.unwrap_or(run.created_at), now_ms, zone);
    match (run_is(run, task), task) {
        (RunIs::Talk, _) => format!("reply that started at {since}"),
        (_, Some(task)) => format!("run on {}", task.title),
        (_, None) => format!("run that started at {since}"),
    }
}

// ---- Stop on an agent's page ------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StopChoice {
    pub run_id: RunId,
    /// "The run on Fix the login", as the list names it.
    pub label: String,
    pub question: StopQuestion,
}

/// `x` on an agent's page. With one run going it is the question about that run; with several the
/// owner picks one first, so no run is ever picked for him.
#[derive(Debug, Clone)]
pub struct StopDialog {
    pub agent_name: String,
    pub choices: Vec<StopChoice>,
    pub index: usize,
    pub confirm: Option<Confirm<RunId>>,
}

pub enum StopKey {
    Stay,
    Close,
    Send(Box<Call>),
}

impl StopDialog {
    /// `None` when the agent has no run to stop. One that waits to start cannot be stopped.
    pub fn new(
        agent: &Agent,
        runs: &[Run],
        tasks: &[Task],
        now_ms: i64,
        zone: &TimeZone,
    ) -> Option<Self> {
        let going = going_runs(runs.iter().filter(|run| run.agent_id == agent.id));
        let others = going.len().checked_sub(1)?;
        let choices = going
            .into_iter()
            .map(|run| {
                let task = task_of(run, tasks);
                StopChoice {
                    run_id: run.id.clone(),
                    label: format!("The {}", which(run, task, now_ms, zone)),
                    question: stop_question(&agent.name, run, task, others, now_ms, zone),
                }
            })
            .collect();
        let mut dialog = Self {
            agent_name: agent.name.clone(),
            choices,
            index: 0,
            confirm: None,
        };
        if others == 0 {
            dialog.ask();
        }
        Some(dialog)
    }

    fn ask(&mut self) {
        let choice = &self.choices[self.index];
        self.confirm = Some(Confirm::new(
            choice.run_id.clone(),
            choice.question.title.clone(),
            choice.question.body.clone(),
            choice.question.action,
            "Stopping…",
        ));
    }

    pub fn key(&mut self, key: KeyEvent, company_id: &CompanyId, runs: &[Run]) -> StopKey {
        if let Some(confirm) = self.confirm.as_mut() {
            return match confirm.key(key) {
                ConfirmKey::Stay => StopKey::Stay,
                ConfirmKey::Close if self.choices.len() == 1 => StopKey::Close,
                ConfirmKey::Close => {
                    self.confirm = None;
                    StopKey::Stay
                }
                ConfirmKey::Send => {
                    let run_id = confirm.kind.clone();
                    let running = |run: &Run| run.id == run_id && run.status == RunStatus::Running;
                    if !runs.iter().any(running) {
                        confirm.fail("This run has ended already.");
                        return StopKey::Stay;
                    }
                    StopKey::Send(Box::new(Call::Cancel(
                        zerohead_core::rpc::RunsCancelParams {
                            company_id: company_id.clone(),
                            run_id,
                        },
                    )))
                }
            };
        }
        match key.code {
            KeyCode::Esc => return StopKey::Close,
            KeyCode::Char('j') | KeyCode::Down => {
                self.index = (self.index + 1).min(self.choices.len() - 1);
            }
            KeyCode::Char('k') | KeyCode::Up => self.index = self.index.saturating_sub(1),
            KeyCode::Enter => self.ask(),
            _ => {}
        }
        StopKey::Stay
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crossterm::event::KeyModifiers;
    use serde_json::json;

    const MIN: i64 = 60_000;
    const NOW: i64 = 100 * MIN;

    fn task(id: &str, title: &str, kind: &str) -> Task {
        serde_json::from_value(json!({
            "id": id, "number": 1, "title": title, "description": "", "status": "in_progress",
            "kind": kind, "priority": "medium", "project_id": null, "assignee_agent_id": "a",
            "parent_task_id": null, "created_by": "user", "checkout_run_id": null,
            "status_version": 1, "blocked_by": [], "created_at": 1, "updated_at": 1,
        }))
        .unwrap()
    }

    fn run(id: &str, task_id: Option<&str>, purpose: Option<&str>, started_ago: i64) -> Run {
        serde_json::from_value(json!({
            "id": id, "agent_id": "a", "task_id": task_id, "purpose": purpose, "status": "running",
            "started_at": NOW - started_ago, "finished_at": null, "exit_code": null, "error": null,
            "session_id": null, "result_text": null, "input_tokens": null, "output_tokens": null,
            "cost_e7": null, "created_at": NOW - started_ago, "updated_at": NOW,
        }))
        .unwrap()
    }

    fn tasks() -> Vec<Task> {
        vec![
            task("login", "Fix the login redirect", "work"),
            task("prices", "Check the prices.", "routine_run"),
            task("chat", "Main chat", "chat"),
        ]
    }

    fn agent() -> Agent {
        serde_json::from_value(json!({
            "id": "a", "name": "Ada", "title": "Engineer", "reports_to": null,
            "adapter": "claude_code", "adapter_config": {}, "status": "active", "trust": "trusted",
            "heartbeat_interval_s": null, "instructions": "", "created_at": 1, "updated_at": 1,
        }))
        .unwrap()
    }

    /// The words for these runs, the same whichever of them comes first.
    fn say(runs: &[Run]) -> String {
        let mut runs = runs.to_vec();
        let mut words: Vec<String> = Vec::new();
        for _ in 0..runs.len() {
            runs.rotate_left(1);
            for list in [runs.clone(), runs.iter().rev().cloned().collect()] {
                let doing = agent_doing(&AgentId::from("a"), &list, &tasks()).unwrap();
                words.push(format!("{}{}", doing.main, doing.more));
            }
        }
        words.dedup();
        assert_eq!(words.len(), 1, "{words:?}");
        words.remove(0)
    }

    #[test]
    fn an_agents_line_names_its_newest_work_and_says_what_else_it_does() {
        let login = run("r1", Some("login"), None, 5 * MIN);
        let prices = run("r2", Some("prices"), None, 4 * MIN);
        let talk = run("r3", Some("gone"), Some("chat"), MIN);
        let check_in = run("r0", None, None, 9 * MIN);
        let unknown = run("r7", Some("gone"), None, 1);
        let summary = run("r8", Some("chat"), Some("summary"), 1);
        let all = |runs: &[&Run]| say(&runs.iter().map(|run| (*run).clone()).collect::<Vec<_>>());

        assert_eq!(all(&[&login]), "Fix the login redirect");
        assert_eq!(all(&[&check_in]), "Working");
        assert_eq!(all(&[&unknown]), "Working");
        assert_eq!(all(&[&talk]), "Answering");
        assert_eq!(
            all(&[&run("r5", Some("chat"), None, 1), &talk]),
            "Answering"
        );
        assert_eq!(
            all(&[&login, &talk]),
            "Fix the login redirect · also answering"
        );
        assert_eq!(all(&[&login, &prices]), "Check the prices and 1 more");
        assert_eq!(
            all(&[&login, &prices, &talk, &check_in]),
            "Check the prices and 2 more · also answering"
        );
        assert_eq!(all(&[&login, &unknown]), "Working on two things");
        assert_eq!(all(&[&summary]), "Working");
        assert_eq!(all(&[&summary, &login]), "Fix the login redirect");
        assert_eq!(agent_doing(&AgentId::from("b"), &[login], &tasks()), None);
    }

    #[test]
    fn an_agents_page_lists_every_running_run_before_the_newest_others() {
        let ended = |id: &str, ago: i64| {
            let mut run = run(id, None, None, ago);
            run.status = RunStatus::Succeeded;
            run
        };
        let runs = [
            ended("r9", 1),
            ended("r8", 2),
            ended("r7", 3),
            run("r1", None, None, 50),
            run("r2", None, None, 40),
        ];
        let ids = |max: usize| {
            agent_run_rows(&AgentId::from("a"), &runs, max)
                .iter()
                .map(|run| run.id.to_string())
                .collect::<Vec<_>>()
        };
        assert_eq!(ids(4), ["r2", "r1", "r9", "r8"]);
        assert_eq!(ids(1), ["r2", "r1"]);
    }

    fn press(dialog: &mut StopDialog, code: KeyCode, runs: &[Run]) -> StopKey {
        let key = KeyEvent::new(code, KeyModifiers::NONE);
        dialog.key(key, &CompanyId::from("c1"), runs)
    }

    fn dialog(runs: &[Run]) -> Option<StopDialog> {
        StopDialog::new(&agent(), runs, &tasks(), NOW, &TimeZone::UTC)
    }

    #[test]
    fn with_several_runs_the_owner_picks_one_and_only_that_one_is_stopped() {
        let runs = [
            run("r1", Some("login"), None, 5 * MIN),
            run("r3", Some("gone"), Some("chat"), MIN),
        ];
        let mut d = dialog(&runs).unwrap();
        assert!(d.confirm.is_none(), "nothing is picked for the owner");
        let labels: Vec<&str> = d.choices.iter().map(|c| c.label.as_str()).collect();
        assert_eq!(
            labels,
            [
                "The reply that started at 01:39",
                "The run on Fix the login redirect"
            ]
        );

        press(&mut d, KeyCode::Down, &runs);
        press(&mut d, KeyCode::Down, &runs);
        press(&mut d, KeyCode::Enter, &runs);
        let confirm = d.confirm.as_ref().unwrap();
        assert_eq!(confirm.title, "Stop Ada's run?");
        assert_eq!(
            confirm.body,
            "Its run on Fix the login redirect ends now. What it changed so far stays. Ada's other run goes on."
        );
        // It starts on Go back, which returns to the list.
        assert!(matches!(
            press(&mut d, KeyCode::Enter, &runs),
            StopKey::Stay
        ));
        assert!(d.confirm.is_none());

        press(&mut d, KeyCode::Enter, &runs);
        press(&mut d, KeyCode::Tab, &runs);
        match press(&mut d, KeyCode::Enter, &runs) {
            StopKey::Send(call) => match *call {
                Call::Cancel(params) => assert_eq!(params.run_id, RunId::from("r1")),
                other => panic!("{other:?}"),
            },
            _ => panic!("the stop was not sent"),
        }
        // A held Enter sends nothing more.
        assert!(matches!(
            press(&mut d, KeyCode::Enter, &runs),
            StopKey::Stay
        ));
    }

    #[test]
    fn one_run_is_asked_about_at_once_and_none_opens_nothing() {
        let mut one = [run("r4", None, None, 5 * MIN)];
        let mut d = dialog(&one).unwrap();
        let confirm = d.confirm.as_ref().unwrap();
        assert_eq!(
            confirm.body,
            "Its run that started at 01:35 ends now. What it changed so far stays."
        );
        // It ended while the question was open: nothing else is stopped in its place.
        one[0].status = RunStatus::Succeeded;
        press(&mut d, KeyCode::Tab, &one);
        assert!(matches!(press(&mut d, KeyCode::Enter, &one), StopKey::Stay));
        assert_eq!(
            d.confirm.as_ref().unwrap().error.as_deref(),
            Some("This run has ended already.")
        );
        assert!(matches!(press(&mut d, KeyCode::Esc, &one), StopKey::Close));

        assert!(dialog(&one).is_none());
        one[0].status = RunStatus::Queued;
        assert!(dialog(&one).is_none());
    }
}
