//! Playbooks: plans that the user keeps as a note and starts again (build spec, section 17).

use std::collections::BTreeMap;
use std::path::PathBuf;

use crafter_memory::Note;
use serde::{Deserialize, Serialize};

use crate::plan::{Plan, Step};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Playbook {
    pub title: String,
    pub version: String,
    /// Name, and what it is for.
    pub params: Vec<(String, String)>,
    pub steps: Vec<Step>,
    pub rules: String,
}

/// A playbook with its parameters filled in.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Play {
    pub title: String,
    /// The path of its note, with the version.
    pub playbook: String,
    pub request: String,
    pub plan: Plan,
    /// Where to work. `None`: the folder that is open.
    #[serde(default)]
    pub folder: Option<PathBuf>,
    /// A session of another agent to go on with.
    #[serde(default)]
    pub session: Option<String>,
}

impl Play {
    /// One task for one role, without a playbook.
    pub fn task(role: &str, text: &str, folder: Option<PathBuf>) -> Self {
        let title: String = text
            .lines()
            .next()
            .unwrap_or_default()
            .chars()
            .take(70)
            .collect();
        let step = Step {
            title: title.clone(),
            role: role.into(),
            goal: text.trim().into(),
            done_when: vec!["What was asked for is done, and nothing else.".into()],
            depends_on: Vec::new(),
            paths: Vec::new(),
            review: false,
        };
        Self {
            title,
            playbook: String::new(),
            request: text.trim().into(),
            plan: Plan { steps: vec![step] },
            folder,
            session: None,
        }
    }
}

/// The names in `{braces}`.
fn holes(text: &str) -> Vec<&str> {
    let parts = text.split('{').skip(1);
    let names = parts.filter_map(|part| part.split_once('}').map(|(name, _)| name));
    names.filter(|name| is_name(name)).collect()
}

fn is_name(text: &str) -> bool {
    let is_letter = |c: char| c.is_alphanumeric() || matches!(c, '_' | '-');
    !text.is_empty() && text.chars().all(is_letter)
}

/// Splits "goal. Depends on: 1, 2. Done when: x." into its parts.
fn read_step(line: &str, n: usize) -> Result<Step, String> {
    let (role, rest) = line
        .split_once(':')
        .ok_or_else(|| format!("Step {n} has to begin with a role, like \"builder: \"."))?;
    let (rest, done) = match rest.split_once("Done when:") {
        Some((rest, done)) => (rest, done.trim()),
        None => (rest, ""),
    };
    let (goal, needs) = match rest.split_once("Depends on:") {
        Some((goal, needs)) => (goal, needs.trim().trim_end_matches('.')),
        None => (rest, ""),
    };
    let numbers = needs.split(',').map(str::trim).filter(|n| !n.is_empty());
    let depends_on = numbers
        .map(|on| on.parse::<usize>())
        .collect::<Result<_, _>>();
    let goal = goal.trim();
    let title: String = goal.trim_end_matches('.').chars().take(70).collect();
    Ok(Step {
        title,
        role: role.trim().to_lowercase(),
        goal: goal.into(),
        done_when: Some(done)
            .filter(|done| !done.is_empty())
            .map(str::to_owned)
            .into_iter()
            .collect(),
        depends_on: depends_on
            .map_err(|_| format!("Step {n}: write numbers after \"Depends on:\"."))?,
        paths: Vec::new(),
        review: false,
    })
}

impl Playbook {
    /// Strict: a playbook with a mistake cannot run. `roles` may do steps.
    pub fn read(note: &Note, roles: &[&str]) -> Result<Self, String> {
        let mut steps = Vec::new();
        for line in note.section("Steps").unwrap_or_default().lines() {
            let line = line.trim();
            if line.is_empty() {
                continue;
            }
            let n = steps.len() + 1;
            let step = line.strip_prefix(&format!("{n}. "));
            steps.push(read_step(
                step.ok_or_else(|| format!("Step {n} has to begin with \"{n}. \"."))?,
                n,
            )?);
        }
        // King asks for reviews itself. A reviewer in a playbook says that there has to be one.
        while steps.last().is_some_and(|step| step.role == "reviewer") {
            let asked = steps.pop().map(|step| step.depends_on).unwrap_or_default();
            for (step, n) in steps.iter_mut().zip(1..) {
                step.review |= asked.is_empty() || asked.contains(&n);
            }
        }
        if steps.iter().any(|step| step.role == "reviewer") {
            return Err("Steps of the reviewer have to be the last ones.".into());
        }
        let plan = Plan { steps };
        if let Some(problem) = plan.problem(roles) {
            return Err(problem);
        }

        let about = note.section("Parameters").unwrap_or_default();
        let about: BTreeMap<_, _> = about
            .lines()
            .filter_map(|line| line.trim().strip_prefix("- ")?.split_once(':'))
            .map(|(name, text)| (name.trim(), text.trim()))
            .collect();
        let params: Vec<_> = note
            .list("params")
            .iter()
            .map(|name| {
                (
                    name.clone(),
                    about
                        .get(name.as_str())
                        .copied()
                        .unwrap_or_default()
                        .to_owned(),
                )
            })
            .collect();
        let known = |name: &str| params.iter().any(|(param, _)| param == name);
        let texts = plan
            .steps
            .iter()
            .flat_map(|step| step.done_when.iter().chain([&step.goal]));
        if let Some(name) = texts.flat_map(|text| holes(text)).find(|name| !known(name)) {
            return Err(format!("{{{name}}} is not in the list of params."));
        }
        Ok(Self {
            title: note.text("title").into(),
            version: note.text("version").into(),
            params,
            steps: plan.steps,
            rules: note.section("Rules").unwrap_or_default().trim().into(),
        })
    }

    /// The parameters that `values` does not have.
    pub fn missing(&self, values: &BTreeMap<String, String>) -> Vec<&str> {
        let given = |name: &str| {
            values
                .get(name)
                .is_some_and(|value| !value.trim().is_empty())
        };
        let names = self.params.iter().map(|(name, _)| name.as_str());
        names.filter(|name| !given(name)).collect()
    }

    /// `path` is the note it came from.
    pub fn fill(&self, path: &str, values: &BTreeMap<String, String>) -> Play {
        // One pass, so that a value with braces in it stays as it is.
        let fill = |text: &str| {
            let mut parts = text.split('{');
            let mut filled = parts.next().unwrap_or_default().to_owned();
            for part in parts {
                let value = part
                    .split_once('}')
                    .and_then(|(name, rest)| Some((values.get(name)?, rest)));
                match value {
                    Some((value, rest)) => {
                        filled.push_str(value.trim());
                        filled.push_str(rest);
                    }
                    None => {
                        filled.push('{');
                        filled.push_str(part);
                    }
                }
            }
            filled
        };
        let steps = self.steps.iter().map(|step| {
            let mut goal = fill(&step.goal);
            if !self.rules.is_empty() {
                goal.push_str(&format!(
                    "\n\nRules of this playbook:\n{}",
                    fill(&self.rules)
                ));
            }
            Step {
                title: fill(&step.title),
                goal,
                done_when: step.done_when.iter().map(|done| fill(done)).collect(),
                ..step.clone()
            }
        });
        let given: Vec<_> = self
            .params
            .iter()
            .filter_map(|(name, _)| Some(format!("{name}: {}", values.get(name)?.trim())))
            .collect();
        Play {
            title: self.title.clone(),
            playbook: format!("{path} (version {})", self.version),
            request: format!("{}\n{}", self.title, given.join("\n"))
                .trim()
                .into(),
            plan: Plan {
                steps: steps.collect(),
            },
            folder: None,
            session: None,
        }
    }
}

/// A note with the plan of a run, ready to be used again.
pub fn playbook_note(title: &str, request: &str, area: &str, plan: &Plan) -> Note {
    let line = |text: &str| text.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut steps = String::new();
    for (step, n) in plan.steps.iter().zip(1..) {
        // The rules are in their own section, and a brace would ask for a parameter.
        let goal = step
            .goal
            .split("\n\nRules of this playbook:")
            .next()
            .unwrap_or_default();
        steps.push_str(&format!("{n}. {}: {}", step.role, line(goal)));
        if !goal.trim_end().ends_with(['.', '!', '?', '"']) {
            steps.push('.');
        }
        if !step.depends_on.is_empty() {
            let on: Vec<_> = step.depends_on.iter().map(ToString::to_string).collect();
            steps.push_str(&format!(" Depends on: {}.", on.join(", ")));
        }
        if !step.done_when.is_empty() {
            steps.push_str(&format!(" Done when: {}", line(&step.done_when.join("; "))));
        }
        steps.push('\n');
    }
    let steps = steps.replace(['{', '}'], "");
    Note::new(
        "playbook",
        title,
        &line(request).chars().take(200).collect::<String>(),
    )
    .with("area", area)
    .with("version", "1")
    .with("status", "active")
    .with_list("params", &[])
    .with_body(format!(
        "## When to use\n{}\n\n## Parameters\n\n## Steps\n{steps}\n## Rules\n",
        line(request)
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    const ROLES: [&str; 2] = ["scout", "builder"];
    const REPORT: &str = r#"---
type: playbook
title: Assignment report
area: university
version: 3
params: [course, topic]
---
## When to use
Course writing.

## Parameters
- course: course code, e.g. HUM121
- topic: the topic

## Steps
1. scout: Gather the brief for {course}. Done when: a brief exists.
2. builder: Write an outline for "{topic}" into outline.md. Done when: it has 5 sections.
3. builder: Draft the report. Depends on: 1, 2. Done when: draft.md exists.
4. reviewer: Review the draft. Depends on: 3.

## Rules
- Never submit anything.
"#;

    #[test]
    fn a_playbook_is_read_and_filled() {
        let playbook = Playbook::read(&Note::parse(REPORT), &ROLES).unwrap();
        assert_eq!(playbook.steps.len(), 3);
        assert_eq!(playbook.steps[2].depends_on, [1, 2]);
        let reviews: Vec<_> = playbook.steps.iter().map(|step| step.review).collect();
        assert_eq!(reviews, [false, false, true]);
        assert_eq!(playbook.params[0].1, "course code, e.g. HUM121");
        let mut values = BTreeMap::from([("topic".to_owned(), "The {course} of time".to_owned())]);
        assert_eq!(playbook.missing(&values), ["course"]);
        values.insert("course".into(), "HUM121".into());
        assert!(playbook.missing(&values).is_empty());
        let play = playbook.fill("Hive/08-Playbooks/x.md", &values);
        assert!(play.plan.steps[1].goal.contains("\"The {course} of time\""));
        assert!(play.plan.steps[0].goal.contains("HUM121"));
        assert!(play.plan.steps[0].goal.contains("Never submit"));
        assert!(play.playbook.ends_with("(version 3)"));
    }

    #[test]
    fn mistakes_are_named() {
        for (from, to, says) in [
            ("[course, topic]", "[topic]", "{course} is not"),
            ("2. builder", "3. builder", "\"2. \""),
            ("2. builder", "2. wizard", "wizard"),
            ("1, 2.", "1, 4.", "earlier"),
            ("1, 2.", "one.", "numbers"),
            ("2. builder: Write", "2. reviewer: Write", "last ones"),
            ("## Steps", "## Stairs", "1 to 20"),
        ] {
            let text = REPORT.replace(from, to);
            let error = Playbook::read(&Note::parse(&text), &ROLES).unwrap_err();
            assert!(error.contains(says), "{error}");
        }
    }

    #[test]
    fn a_plan_survives_being_kept() {
        let request = "Write the {weekly} report\nfor calculus";
        let plan = Plan::simple(crate::Shape::Ordinary, request).unwrap();
        let note = playbook_note("Weekly report", request, "uni", &plan);
        let kept = Playbook::read(&Note::parse(&note.render()), &ROLES).unwrap();
        assert_eq!(kept.steps.len(), 2);
        assert_eq!(kept.steps[1].depends_on, [1]);
        assert_eq!(kept.steps[1].goal, "Write the weekly report for calculus.");
        assert!(kept.params.is_empty());
    }
}
