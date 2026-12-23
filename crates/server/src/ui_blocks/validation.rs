use super::*;
use std::collections::HashSet;

fn bounded(len: usize, max: usize) -> Outcome<()> {
    if !(1..=max).contains(&len) {
        return Err(RpcError::invalid(format!("Expected 1 to {max} entries.")).into());
    }
    Ok(())
}

fn clean(s: &mut String, max: usize, multi: bool) -> Outcome<()> {
    s.retain(|c| (multi && c == '\n') || (!c.is_control() && !crate::mcp::is_format_char(c)));
    if s.chars().count() > max {
        return Err(RpcError::invalid(format!("Text exceeds {max} characters.")).into());
    }
    Ok(())
}

fn required(s: &mut String, max: usize) -> Outcome<()> {
    clean(s, max, false)?;
    if s.trim().is_empty() {
        return Err(RpcError::invalid("Expected non-empty text.").into());
    }
    Ok(())
}

fn optional(s: &mut Option<String>, max: usize, multi: bool) -> Outcome<()> {
    if let Some(s) = s {
        clean(s, max, multi)?
    }
    Ok(())
}

fn choices(options: &mut [ChoiceOption]) -> Outcome<()> {
    bounded(options.len(), 8)?;
    let mut values = HashSet::new();
    for opt in options {
        required(&mut opt.label, 80)?;
        required(&mut opt.value, 80)?;
        optional(&mut opt.hint, 600, true)?;
        if !values.insert(&opt.value) {
            return Err(RpcError::invalid("Duplicate choice value.").into());
        }
    }
    Ok(())
}

fn operation(op: &mut ProposedAction) -> Outcome<()> {
    use ProposedAction::*;
    match op {
        SaveLens {
            title,
            description,
            sections,
        } => validate_lens(title, description.as_deref(), sections).map_err(RpcError::invalid)?,
        CreateTeam { name, .. } => required(name, 80)?,
        CreateAgent {
            name,
            role,
            adapter,
            model,
            instructions,
            ..
        } => {
            if matches!(adapter, AdapterKind::Http | AdapterKind::Process) {
                return Err(RpcError::invalid("Use a supported hiring adapter.").into());
            }
            required(name, 80)?;
            required(role, 80)?;
            optional(model, 80, false)?;
            clean(instructions, 600, true)?;
        }
        UpdateAgent { patch, .. } => {
            optional(&mut patch.name, 80, false)?;
            optional(&mut patch.role, 80, false)?;
            optional(&mut patch.model, 80, false)?;
            optional(&mut patch.instructions, 600, true)?;
            if serde_json::json!(patch)
                .as_object()
                .is_none_or(|p| p.values().all(Value::is_null))
            {
                return Err(RpcError::invalid("Empty agent patch.").into());
            }
        }
        CreateTask {
            title, description, ..
        } => {
            required(title, 140)?;
            optional(description, 600, true)?;
        }
        UpdateTask {
            status: None,
            assignee_agent_id: None,
            assignee_team_id: None,
            ..
        } => return Err(RpcError::invalid("Empty task update.").into()),
        CreateRoutine {
            name,
            prompt,
            schedule,
            ..
        } => {
            required(name, 80)?;
            clean(prompt, 600, true)?;
            match schedule {
                RoutineSchedule::Weekdays { days, at } => {
                    bounded(days.len(), 7)?;
                    required(at, 5)?;
                }
                RoutineSchedule::Daily { at } => required(at, 5)?,
                RoutineSchedule::EveryHours { .. } => {}
            }
        }
        SetBudget {
            monthly_limit_cents,
            ..
        } if !(0..=i64::MAX / 100_000).contains(monthly_limit_cents) => {
            return Err(RpcError::invalid("Invalid budget amount.").into());
        }
        ToggleConnectorTool { tool_name, .. } => required(tool_name, 80)?,
        _ => {}
    }
    Ok(())
}

pub(super) fn size(payload: &UiBlockPayload) -> Outcome<()> {
    if serde_json::to_vec(payload)
        .map_err(|_| RpcError::invalid("Invalid card."))?
        .len()
        > UI_BLOCK_BYTES
    {
        return Err(RpcError::invalid("Card exceeds 32 KiB.").into());
    }
    Ok(())
}

pub(crate) fn validate(payload: &mut UiBlockPayload) -> Outcome<()> {
    size(payload)?;
    match payload {
        UiBlockPayload::DecisionCard {
            title,
            summary,
            fields,
            submit_label,
        } => {
            required(title, 140)?;
            optional(summary, 600, true)?;
            optional(submit_label, 80, false)?;
            bounded(fields.len(), 6)?;
            let mut keys = HashSet::new();
            for field in fields {
                let (key, label) = match field {
                    DecisionField::SingleChoice {
                        key,
                        label,
                        options,
                        default_value,
                        ..
                    } => {
                        choices(options)?;
                        optional(default_value, 80, false)?;
                        if let Some(value) = default_value
                            && !options.iter().any(|o| o.value == *value)
                        {
                            return Err(RpcError::invalid("Unknown default choice.").into());
                        }
                        (key, label)
                    }
                    DecisionField::MultiChoice {
                        key,
                        label,
                        options,
                        ..
                    } => {
                        choices(options)?;
                        (key, label)
                    }
                    DecisionField::Text {
                        key,
                        label,
                        placeholder,
                        max_len,
                        ..
                    } => {
                        optional(placeholder, 600, false)?;
                        bounded(max_len.unwrap_or(2000) as usize, 2000)?;
                        (key, label)
                    }
                    DecisionField::Toggle { key, label, .. } => (key, label),
                };
                required(key, 80)?;
                required(label, 80)?;
                if !keys.insert(key.as_str()) {
                    return Err(RpcError::invalid("Duplicate decision key.").into());
                }
            }
        }
        UiBlockPayload::ActionProposal {
            title,
            rationale,
            operations,
            impact_notes,
        } => {
            required(title, 140)?;
            optional(rationale, 600, true)?;
            impact_notes.clear();
            bounded(operations.len(), 10)?;
            for op in operations {
                operation(op)?;
            }
        }
        UiBlockPayload::EntitySnapshot { title, refs } => {
            optional(title, 140, false)?;
            bounded(refs.len(), 8)?;
        }
        UiBlockPayload::MetricTable {
            title,
            columns,
            rows,
            footnote,
        } => {
            required(title, 140)?;
            optional(footnote, 600, true)?;
            bounded(columns.len(), 5)?;
            for c in columns.iter_mut() {
                required(c, 80)?;
            }
            if rows.len() > 20 || rows.iter().any(|r| r.len() != columns.len()) {
                return Err(
                    RpcError::invalid("Expected up to 20 rows matching the columns.").into(),
                );
            }
            for c in rows.iter_mut().flatten() {
                clean(c, 200, false)?;
            }
        }
        UiBlockPayload::ChecklistCard { title, items, .. } => {
            required(title, 140)?;
            bounded(items.len(), 12)?;
            for i in items {
                required(&mut i.label, 80)?;
                optional(&mut i.note, 600, true)?;
            }
        }
    }
    Ok(())
}

fn option_label(options: &[ChoiceOption], value: &str) -> Outcome<String> {
    Ok(options
        .iter()
        .find(|o| o.value == value)
        .ok_or_else(|| RpcError::invalid("Unknown choice."))?
        .label
        .clone())
}

pub(super) fn answer(
    payload: &UiBlockPayload,
    answers: Option<DecisionAnswers>,
) -> Outcome<(UiBlockResolution, String)> {
    let UiBlockPayload::DecisionCard { title, fields, .. } = payload else {
        return Err(RpcError::invalid("Expected a decision card.").into());
    };
    let mut answers = answers.ok_or_else(|| RpcError::invalid("Missing answers."))?;
    let mut lines = vec![format!("My answers for “{title}”")];
    for f in fields {
        let (key, label, required) = match f {
            DecisionField::SingleChoice {
                key,
                label,
                required,
                ..
            }
            | DecisionField::MultiChoice {
                key,
                label,
                required,
                ..
            }
            | DecisionField::Text {
                key,
                label,
                required,
                ..
            } => (key, label, *required),
            DecisionField::Toggle { key, label, .. } => (key, label, false),
        };
        let Some(value) = answers.0.get_mut(key) else {
            if required {
                return Err(RpcError::invalid("Missing required answer.").into());
            }
            continue;
        };
        let text = match (f, value) {
            (DecisionField::SingleChoice { options, .. }, DecisionAnswer::Text(s)) => {
                clean(s, 80, false)?;
                option_label(options, s)?
            }
            (DecisionField::MultiChoice { options, .. }, DecisionAnswer::Choices(v)) => {
                if v.len() > options.len() {
                    return Err(RpcError::invalid("Too many choices.").into());
                }
                let mut seen = HashSet::new();
                let mut labels = Vec::new();
                for s in v {
                    clean(s, 80, false)?;
                    if !seen.insert(s.as_str()) {
                        return Err(RpcError::invalid("Duplicate choice.").into());
                    }
                    labels.push(option_label(options, s)?);
                }
                labels.join(", ")
            }
            (
                DecisionField::Text {
                    max_len, multiline, ..
                },
                DecisionAnswer::Text(s),
            ) => {
                clean(s, max_len.unwrap_or(2000) as usize, *multiline)?;
                s.clone()
            }
            (DecisionField::Toggle { .. }, DecisionAnswer::Toggle(v)) => {
                if *v { "Yes" } else { "No" }.to_string()
            }
            _ => return Err(RpcError::invalid("Wrong answer type.").into()),
        };
        if required && text.trim().is_empty() {
            return Err(RpcError::invalid("Missing required answer.").into());
        }
        lines.push(format!("- {label}: {text}"));
    }
    if lines.len() != answers.0.len() + 1 {
        return Err(RpcError::invalid("Unknown answer key.").into());
    }
    Ok((UiBlockResolution::Submit { answers }, lines.join("\n")))
}

#[cfg(test)]
mod tests {
    use super::*;
    fn valid(v: Value) -> bool {
        serde_json::from_value::<UiBlockPayload>(v).is_ok_and(|mut p| validate(&mut p).is_ok())
    }

    #[test]
    fn collection_bounds_and_rectangular_tables() {
        let field =
            |i| json!({"key":format!("k{i}"),"label":"Entry","input":"text","max_len":2000});
        let choice = |i| json!({"label":"Entry","value":format!("v{i}")});
        for extra in [0, 1] {
            let expected = extra == 0;
            for v in [
                json!({"kind":"decision_card","title":"Ask","fields":(0..6+extra).map(field).collect::<Vec<_>>()}),
                json!({"kind":"decision_card","title":"Ask","fields":[{"input":"multi_choice","label":"Entry","key":"key","options":(0..8+extra).map(choice).collect::<Vec<_>>()}]}),
                json!({"kind":"action_proposal","title":"Change","operations":vec![json!({"op":"create_team","name":"Test"});10+extra]}),
                json!({"kind":"entity_snapshot","refs":vec![json!({"kind":"agent","id":"abc"});8+extra]}),
                json!({"kind":"metric_table","title":"Report","columns":vec!["X";5+extra],"rows":[]}),
                json!({"kind":"metric_table","title":"Report","columns":["X"],"rows":vec![vec!["X"];20+extra]}),
                json!({"kind":"checklist_card","title":"Steps","items":vec![json!({"label":"Review"});12+extra]}),
            ] {
                assert_eq!(valid(v.clone()), expected, "{v}");
            }
        }
        let mut too_long = field(0);
        too_long["max_len"] = json!(2001);
        assert!(!valid(
            json!({"kind":"decision_card","title":"Ask","fields":[too_long]})
        ));
        for (columns, rows) in [
            (json!([]), json!([])),
            (json!([" "]), json!([])),
            (json!(["A"]), json!([["a", "b"]])),
        ] {
            assert!(!valid(
                json!({"kind":"metric_table","title":"Report","columns":columns,"rows":rows})
            ));
        }
    }

    #[test]
    fn text_limits_count_characters_and_payload_counts_bytes() {
        for extra in [0, 1] {
            for (field, n) in [
                ("title", 140),
                ("footnote", 600),
                ("columns", 80),
                ("rows", 200),
            ] {
                let mut v =
                    json!({"kind":"metric_table","title":"Table","columns":["X"],"rows":[["v"]]});
                let s = "語".repeat(n + extra);
                v[field] = match field {
                    "columns" => json!([s]),
                    "rows" => json!([[s]]),
                    _ => json!(s),
                };
                assert_eq!(valid(v), extra == 0, "{field}");
            }
        }
        let mut p: UiBlockPayload = serde_json::from_value(json!({
            "kind":"metric_table","title":"A\nB\u{0080}C","footnote":"Line\nTwo\u{202e}",
            "columns":["X"],"rows":[]
        }))
        .unwrap();
        assert!(validate(&mut p).is_ok());
        assert_eq!(json!(p)["title"], "ABC");
        assert_eq!(json!(p)["footnote"], "Line\nTwo");
        let mut table = json!({"kind":"metric_table","title":"Report","columns":["A","B","C","D","E"],"rows":vec![vec!["語".repeat(200);5];20]});
        assert!(!valid(table.clone()));
        table["rows"] = json!(vec![vec!["x".repeat(200); 5]; 20]);
        assert!(valid(table));
    }

    #[test]
    fn answer_types_and_default_bound() {
        let p: UiBlockPayload = serde_json::from_value(json!({
            "kind":"decision_card","title":"Plan","fields":[
                {"key":"a","label":"Options","input":"multi_choice","required":true,
                 "options":[{"value":"x","label":"First"}]},
                {"key":"b","input":"toggle","label":"Go"},
                {"key":"c","input":"text","label":"Details"}
            ]
        }))
        .unwrap();
        let submit = |v| answer(&p, Some(serde_json::from_value(v).unwrap())).is_ok();
        assert!(submit(json!({"a":["x"],"b":false,"c":"語".repeat(2000)})));
        for v in [
            json!({"a":[]}),
            json!({"a":["x","x"]}),
            json!({"a":["z"]}),
            json!({"a":["x"],"b":"yes"}),
            json!({"a":["x"],"c":"a".repeat(2001)}),
        ] {
            assert!(!submit(v));
        }
    }

    #[test]
    fn closed_policy_and_action_allowlist() {
        for field in [
            "outside_calls_need_approval",
            "agents_hire_without_approval",
            "agents_delete_without_approval",
            "low_trust_requires_sandbox",
            "company_skills_need_approval",
            "agents_full_subagent_control",
            "remote_access",
            "secrets",
        ] {
            assert!(
                serde_json::from_value::<ProposedAction>(
                    json!({"op":"update_company_policy","field":field,"enabled":true})
                )
                .is_err()
            );
        }
        assert!(
            serde_json::from_value::<ProposedAction>(
                json!({"op":"create_team","name":"x","method":"agents.delete"})
            )
            .is_err()
        );
    }
}
