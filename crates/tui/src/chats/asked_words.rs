//! The words of bots that ask each other, as the web app says them
//! (`web/src/components/bots/handoffs/handoffWords.ts`). No state and nothing drawn.

use zerohead_core::{
    AgentId, BotAsk, BotWait, BudgetScope, HandoffAbove, HandoffFrom, HandoffReply, HandoffState,
    HandoffView, InboxItemKind,
};

use super::words::{self, Clock, Fix, Hold, Tone};
use crate::memory_ui::clean;
use crate::team::adapter_label;

/// The names of agents, also of archived ones.
pub(super) type Names<'a> = &'a dyn Fn(&AgentId) -> String;

/// "3 min", "1 h 20 min".
fn span(ms: i64) -> String {
    let seconds = ((ms.max(0) + 500) / 1000).max(1);
    let minutes = seconds / 60;
    match (minutes, minutes % 60) {
        (0, _) => format!("{seconds} s"),
        (..60, _) => format!("{minutes} min"),
        (_, 0) => format!("{} h", minutes / 60),
        (_, rest) => format!("{} h {rest} min", minutes / 60),
    }
}

/// Why the work does not go on, and what to press.
fn wait_hold(wait: &BotWait, bot: &str, clock: Clock<'_>) -> Option<Hold> {
    let needs = |words: String, fix| Hold {
        words,
        needs_you: true,
        closed: false,
        fix,
    };
    let still = |words: String, fix| Hold {
        words,
        needs_you: false,
        closed: false,
        fix,
    };
    Some(match wait {
        // It starts in a moment, which the line says without a reason.
        BotWait::NextPass => return None,
        BotWait::LaneBusy { .. } | BotWait::ThreadsBusy { .. } => still(
            format!("Waiting: {bot} does other work first. It starts by itself."),
            None,
        ),
        BotWait::ComputerFull { .. } => still(
            "Waiting: this computer already does as much at once as you allow. It starts by itself."
                .into(),
            None,
        ),
        BotWait::UsageFull { adapter, until } => still(
            format!(
                "{} has no usage left until {}. It goes on by itself then.",
                adapter_label(*adapter),
                clock.point(*until)
            ),
            None,
        ),
        BotWait::BudgetReached {
            budget_id: Some(budget),
            scope,
        } => {
            let scope = scope.unwrap_or(BudgetScope::Agent);
            let whose = match scope {
                BudgetScope::Company => "The company’s monthly budget".to_owned(),
                BudgetScope::Team => "The team’s monthly budget".to_owned(),
                BudgetScope::Agent => format!("{bot}’s monthly budget"),
            };
            needs(
                format!("{whose} is used up. The work is kept and goes on when there is room."),
                Some(Fix::Budget(scope, Some(budget.clone()))),
            )
        }
        BotWait::RunLimit { root } => needs(
            format!(
                "The bots worked {} times on your message, which is the limit. Continue allows {} more.",
                root.used,
                words::CONTINUE_ALLOWS
            ),
            Some(Fix::Continue),
        ),
        BotWait::NotConnected { adapter } => needs(
            format!("{} is not connected, so {bot} can’t work.", adapter_label(*adapter)),
            Some(Fix::AgentTools),
        ),
        BotWait::KeyMissing => needs(
            format!("OpenRouter is not set up on this computer, so {bot} can’t work."),
            Some(Fix::OpenRouter),
        ),
        BotWait::Paused => still(
            format!("{bot} is paused. It goes on once you resume {bot}."),
            Some(Fix::Resume),
        ),
        BotWait::SandboxRequired => needs(
            format!("{bot} may only work in a sandbox, and this work has none."),
            None,
        ),
        other => words::wait_hold(other, bot, clock),
    })
}

/// The line under "Ada asked Bo: …", in every state it can have.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct AskedLine {
    /// "asked", "wants to ask" or "wanted to ask", between the two names.
    pub verb: &'static str,
    pub words: String,
    pub tone: Tone,
    /// It has not ended yet.
    pub live: bool,
    /// A second sentence under it.
    pub more: Option<String>,
    /// What gets it going again.
    pub fix: Option<Fix>,
    pub stop: bool,
}

/// `price`: with what it cost, once it is over.
pub(super) fn asked_line(
    ask: &BotAsk,
    names: Names<'_>,
    clock: Clock<'_>,
    price: bool,
) -> AskedLine {
    let (asker, bot) = (names(&ask.asked_by), names(&ask.bot));
    if ask.state.is_over() {
        return ended_line(ask, &asker, &bot, names, price);
    }
    let live = |words: String, tone| AskedLine {
        verb: "asked",
        words,
        tone,
        live: true,
        more: ask
            .late
            .then(|| "This takes more than 24 hours already. You can leave it or stop it.".into()),
        fix: None,
        stop: true,
    };
    let need = ask.needs.as_ref().map(|need| {
        let what = clean(need.title.trim().trim_end_matches(['.', '!']));
        let with = |lead: String, bare: String| {
            if what.is_empty() {
                bare
            } else {
                format!("{lead}: {what}")
            }
        };
        match need.kind {
            InboxItemKind::Approval => {
                with("Waiting on you".into(), "Waiting for your approval".into())
            }
            InboxItemKind::Question | InboxItemKind::Decision => with(
                format!("{bot} asks you"),
                format!("{bot} asks you something"),
            ),
            _ => with(format!("{bot} needs you"), format!("{bot} needs you")),
        }
    });
    let mut line = match ask.state {
        HandoffState::Asking => {
            return AskedLine {
                verb: "wants to ask",
                // Nothing was started, so there is nothing to stop: No in the question ends it.
                stop: false,
                ..live("Waiting for your yes".into(), Tone::Needs)
            };
        }
        HandoffState::Working => {
            let mut words = format!("Working, {}", span(clock.now - ask.sent_at));
            if let Some(step) = ask.step {
                words.push_str(&format!(": {}", super::work::step_words(step)));
            }
            live(words, Tone::Working)
        }
        HandoffState::Needs => live("Waiting on you".into(), Tone::Needs),
        HandoffState::Held => live("Held".into(), Tone::Needs),
        HandoffState::Review => live("In review, waiting on you".into(), Tone::Needs),
        _ => live(
            "Waiting for its turn. It starts by itself.".into(),
            Tone::Still,
        ),
    };
    if let Some(need) = need {
        line.words = need;
        line.tone = Tone::Needs;
    } else if ask.state != HandoffState::Working
        && let Some(hold) = ask
            .wait
            .as_ref()
            .and_then(|wait| wait_hold(wait, &bot, clock))
    {
        line.words = hold.words;
        line.tone = if hold.needs_you {
            Tone::Needs
        } else {
            Tone::Still
        };
        line.fix = hold.fix;
    }
    line
}

fn ended_line(ask: &BotAsk, asker: &str, bot: &str, names: Names<'_>, price: bool) -> AskedLine {
    let time = ask.ended_at.map(|at| span(at - ask.sent_at));
    let timed = |bare: &str, lead: &str| {
        time.as_ref()
            .map_or_else(|| bare.to_owned(), |time| format!("{lead} {time}"))
    };
    let mut verb = "asked";
    let mut words = match ask.state {
        HandoffState::Done if ask.reply == HandoffReply::Advice => {
            timed("Gave advice", "Gave advice in")
        }
        HandoffState::Done => {
            let words = timed("Finished", "Finished in");
            if ask.reply == HandoffReply::None {
                format!("{words}. {asker} wanted no answer.")
            } else {
                words
            }
        }
        HandoffState::Failed => {
            let words = timed("Failed", "Failed after");
            match &ask.failed {
                Some(run) => format!("{words}: {}", clean(&words::failure_words(run))),
                None => words,
            }
        }
        HandoffState::Stopped => {
            let who = ask.stopped_by.as_ref().map_or_else(|| "You".into(), names);
            timed(
                &format!("{who} stopped this"),
                &format!("{who} stopped this after"),
            )
        }
        HandoffState::Refused => {
            verb = "wanted to ask";
            format!("You said no, so {bot} was not asked")
        }
        HandoffState::Archived => {
            format!("{bot} was archived, so this ended without a result")
        }
        _ => format!("{bot} was deleted, so this ended without a result"),
    };
    if price && let Some(cost) = words::cost_words(Some(ask.cost_e7), ask.unpriced, ask.estimated) {
        words = format!("{} · {cost}", words.trim_end_matches('.'));
    }
    let more = if ask.result_held {
        Some(format!(
            "You paused bots that ask each other, so {asker} gets this when you turn it on again."
        ))
    } else if ask.reopened {
        Some(format!(
            "Its task was opened again later. {asker} is not told."
        ))
    } else {
        None
    };
    AskedLine {
        verb,
        words,
        tone: Tone::Still,
        live: false,
        more,
        fix: ask.result_held.then_some(Fix::Handoffs),
        stop: false,
    }
}

/// "Ada asked 3 bots · 1 waits on you · 2 working", over what was asked in one reply.
pub(super) fn group_words(asks: &[&BotAsk], names: Names<'_>, clock: Clock<'_>) -> String {
    let lines: Vec<AskedLine> = asks
        .iter()
        .map(|ask| asked_line(ask, names, clock, false))
        .collect();
    let count = |is: &dyn Fn(&AskedLine) -> bool| lines.iter().filter(|line| is(line)).count();
    let needs = count(&|line| line.live && line.tone == Tone::Needs);
    let working = count(&|line| line.tone == Tone::Working);
    let waiting = count(&|line| line.live && line.tone == Tone::Still);
    let finished = asks
        .iter()
        .filter(|ask| ask.state == HandoffState::Done)
        .count();
    let without = asks.len() - needs - working - waiting - finished;
    let mut parts = Vec::new();
    if let Some(first) = asks.first() {
        parts.push(format!(
            "{} asked {} bots",
            names(&first.asked_by),
            asks.len()
        ));
    }
    if needs > 0 {
        let wait = if needs == 1 { "waits" } else { "wait" };
        parts.push(format!("{needs} {wait} on you"));
    }
    for (count, words) in [
        (working, "working"),
        (waiting, "waiting"),
        (finished, "finished"),
        (without, "without a result"),
    ] {
        if count > 0 {
            parts.push(format!("{count} {words}"));
        }
    }
    parts.join(" · ")
}

/// What the asking bot does with the results of a group. `None`: nothing is left to say.
pub(super) fn group_note(asks: &[&BotAsk], names: Names<'_>) -> Option<String> {
    let wanted: Vec<_> = asks
        .iter()
        .filter(|ask| ask.reply != HandoffReply::None && ask.state != HandoffState::Refused)
        .collect();
    (wanted.len() > 1 && wanted.iter().any(|ask| !ask.state.is_over())).then(|| {
        format!(
            "{} gets the results together and answers once.",
            names(&wanted[0].asked_by)
        )
    })
}

/// "Bo finished", over what came back.
pub(super) fn returned_words(ask: &BotAsk, who: &str) -> String {
    let how = match ask.state {
        HandoffState::Failed => "failed",
        HandoffState::Stopped => "was stopped",
        HandoffState::Archived => "was archived",
        HandoffState::Deleted => "was deleted",
        _ if ask.reply == HandoffReply::Advice => "gave advice",
        _ => "finished",
    };
    format!("{who} {how}")
}

pub(super) fn above_words(step: &HandoffAbove, names: Names<'_>) -> String {
    let bot = names(&step.bot);
    match &step.by {
        HandoffFrom::Owner => format!("You asked {bot}"),
        HandoffFrom::Bot { agent_id } => format!("{} asked {bot}", names(agent_id)),
        HandoffFrom::Routine { title } => {
            format!("The routine “{}” gave {bot} the work", clean(title))
        }
        HandoffFrom::Trigger { title } => {
            format!("The trigger “{}” gave {bot} the work", clean(title))
        }
        HandoffFrom::Other => format!("{bot} worked by itself"),
    }
}

/// "Ada", "Ada and Bo", "Ada, Bo and Cy".
fn list_words(names: &[String]) -> String {
    match names {
        [] => String::new(),
        [one] => one.clone(),
        [first @ .., last] => format!("{} and {last}", first.join(", ")),
    }
}

/// What stops together with it. Without the whole of it, only what the line knows.
pub(super) fn stop_words(ask: &BotAsk, view: Option<&HandoffView>, names: Names<'_>) -> String {
    let (asker, bot) = (names(&ask.asked_by), names(&ask.bot));
    let open: Vec<&BotAsk> = view
        .iter()
        .flat_map(|view| &view.asked)
        .filter(|one| !one.state.is_over())
        .collect();
    let mut below: Vec<String> = Vec::new();
    for one in &open {
        let name = names(&one.bot);
        if one.state != HandoffState::Asking && !below.contains(&name) {
            below.push(name);
        }
    }
    let requests = open
        .iter()
        .copied()
        .chain([ask])
        .filter(|one| one.needs.is_some() || one.state == HandoffState::Asking)
        .count();
    let mut parts = Vec::new();
    if !below.is_empty() {
        parts.push(format!(
            "{bot} asked {} for help, and {} stops too.",
            list_words(&below),
            if below.len() > 1 {
                "their work"
            } else {
                "that work"
            }
        ));
    }
    match requests {
        0 => {}
        1 => parts.push("What waits for your answer is closed, and nothing is sent.".into()),
        more => parts.push(format!(
            "The {more} things that wait for your answer are closed, and nothing is sent."
        )),
    }
    parts.push(format!(
        "What {} so far is kept. {asker} is told that it was stopped.",
        if below.is_empty() {
            format!("{bot} has")
        } else {
            "they have".into()
        }
    ));
    parts.join(" ")
}
