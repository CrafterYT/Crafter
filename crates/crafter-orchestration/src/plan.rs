//! What is to be done, in which order (build spec, sections 6.4 and 8.1).

use serde::{Deserialize, Serialize};

/// How much of a team a request needs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Shape {
    /// Answered from the notes, without an agent.
    Question,
    /// One Builder, no plan of a model.
    Small,
    /// Scout, then Builder, then Reviewer.
    Ordinary,
    /// King plans with a model, and asks before it starts.
    Large,
}

/// One task, as King or the planner writes it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Step {
    pub title: String,
    pub role: String,
    pub goal: String,
    #[serde(default)]
    pub done_when: Vec<String>,
    /// Numbers of earlier steps, counted from 1.
    #[serde(default)]
    pub depends_on: Vec<usize>,
    /// Folders or files it may change, below the project. Empty: the whole project.
    #[serde(default)]
    pub paths: Vec<String>,
    /// Gets a Reviewer however small the change is.
    #[serde(default)]
    pub review: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Plan {
    pub steps: Vec<Step>,
}

const MAX_STEPS: usize = 20;

pub fn classify(request: &str) -> Shape {
    let text = request.trim().to_lowercase();
    let words: Vec<_> = text
        .split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .collect();
    let has = |any: &[&str]| words.iter().any(|word| any.contains(word));
    let asks = [
        "what", "why", "when", "where", "who", "which", "how", "did", "is", "are",
    ];
    if words.first().is_some_and(|word| asks.contains(word)) {
        return Shape::Question;
    }
    let large = [
        "refactor",
        "rewrite",
        "redesign",
        "migrate",
        "restructure",
        "port",
        "convert",
    ];
    let lists = request
        .lines()
        .filter(|line| line.trim_start().starts_with(['-', '*']))
        .count();
    if has(&large) || words.len() > 120 || lists > 3 {
        return Shape::Large;
    }
    if words.len() <= 14 && has(&["typo", "rename", "comment", "spelling", "wording"]) {
        return Shape::Small;
    }
    Shape::Ordinary
}

impl Plan {
    /// Without a model. `None` if one is needed.
    pub fn simple(shape: Shape, request: &str) -> Option<Self> {
        let title: String = request
            .lines()
            .next()
            .unwrap_or_default()
            .chars()
            .take(70)
            .collect();
        let build = |depends_on| Step {
            title,
            role: "builder".into(),
            goal: request.trim().into(),
            done_when: vec!["What was asked for is done, and nothing else.".into()],
            depends_on,
            paths: Vec::new(),
            review: false,
        };
        match shape {
            Shape::Small => Some(Self {
                steps: vec![build(Vec::new())],
            }),
            Shape::Ordinary => {
                let look = Step {
                    title: "Find the places that matter".into(),
                    role: "scout".into(),
                    goal: format!(
                        "Another agent will do this: \"{}\"\nFind out what it has to know: which \
                         files and functions matter, how tests are run here, and what to be \
                         careful with.",
                        request.trim()
                    ),
                    done_when: vec!["The summary names files and lines.".into()],
                    depends_on: Vec::new(),
                    paths: Vec::new(),
                    review: false,
                };
                Some(Self {
                    steps: vec![look, build(vec![1])],
                })
            }
            Shape::Question | Shape::Large => None,
        }
    }

    /// What is wrong with a plan, for whoever wrote it.
    pub fn problem(&self, roles: &[&str]) -> Option<String> {
        if self.steps.is_empty() || self.steps.len() > MAX_STEPS {
            return Some(format!("A plan has 1 to {MAX_STEPS} steps."));
        }
        for (step, n) in self.steps.iter().zip(1..) {
            if step.title.trim().is_empty() || step.goal.trim().is_empty() {
                return Some(format!("Step {n} needs a title and a goal."));
            }
            if !roles.contains(&step.role.as_str()) {
                let roles = roles.join(", ");
                return Some(format!(
                    "Step {n} has the role {}. Roles: {roles}.",
                    step.role
                ));
            }
            let leaves = |path: &String| {
                let path = std::path::Path::new(path);
                path.is_absolute()
                    || path
                        .components()
                        .any(|part| !matches!(part, std::path::Component::Normal(_)))
            };
            if step.paths.iter().any(leaves) {
                return Some(format!(
                    "The paths of step {n} have to be inside the project, like src\\a."
                ));
            }
            // Only earlier ones, so there is never a circle.
            if step.depends_on.iter().any(|&on| on == 0 || on >= n) {
                return Some(format!("Step {n} may only depend on earlier steps."));
            }
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn requests_get_a_team_that_fits() {
        for (request, shape) in [
            ("What did we decide about the index?", Shape::Question),
            ("Fix the typo in README", Shape::Small),
            ("Add a search function and a test", Shape::Ordinary),
            ("Refactor the indexer", Shape::Large),
            ("Do this:\n- a\n- b\n- c\n- d", Shape::Large),
        ] {
            assert_eq!(classify(request), shape, "{request}");
        }
    }

    #[test]
    fn plans_are_checked() {
        let plan = Plan::simple(Shape::Ordinary, "Add a search").unwrap();
        let roles = ["scout", "builder"];
        assert_eq!(plan.problem(&roles), None);
        assert!(plan.problem(&["scout"]).unwrap().contains("Step 2"));
        let mut outside = plan.clone();
        outside.steps[1].paths = vec![r"..\other".into()];
        assert!(
            outside
                .problem(&roles)
                .unwrap()
                .contains("inside the project")
        );
        let mut circle = plan.clone();
        circle.steps[0].depends_on = vec![2];
        assert!(circle.problem(&roles).unwrap().contains("earlier"));
        assert!(Plan::default().problem(&roles).is_some());
    }
}
