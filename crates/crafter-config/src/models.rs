//! `models.toml`: the models as data (build spec, section 10.2).

use std::path::Path;

use crafter_core::model::{EffortLevel, EffortStatus};
use crafter_core::{CrafterError, Result};
use serde::Deserialize;

use crate::{ModelRoute, read_document};

const OWN: &str = include_str!("../defaults/models.toml");

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Speed {
    Fast,
    Balanced,
    Deep,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Model {
    /// As `claude --model` takes it.
    pub id: String,
    pub label: String,
    pub speed: Speed,
    /// Which route offers it.
    #[serde(default = "claude")]
    pub route: ModelRoute,
    /// The levels it knows. Empty if it has none.
    #[serde(default)]
    pub efforts: Vec<EffortLevel>,
}

fn claude() -> ModelRoute {
    ModelRoute::Claude
}

impl Model {
    /// What Claude Code makes of a level: the highest it knows that is not above it.
    pub fn applied(&self, asked: EffortLevel) -> Option<EffortLevel> {
        let levels = EffortLevel::ALL.into_iter();
        let known = levels
            .take_while(|level| *level != asked)
            .chain([asked])
            .filter(|level| self.efforts.contains(level));
        known.last()
    }

    pub fn effort(&self, requested: EffortLevel) -> EffortStatus {
        let applied = self.applied(requested);
        let note = match applied {
            Some(level) if level == requested => None,
            Some(level) => Some(format!(
                "{} works with {} instead.",
                self.label,
                level.label()
            )),
            None => Some(format!("{} has no thinking levels.", self.label)),
        };
        EffortStatus {
            requested,
            applied,
            note,
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct File {
    #[serde(default)]
    model: Vec<Model>,
}

/// Crafter's models with those of the user.
pub fn load_models(path: &Path) -> Result<Vec<Model>> {
    let read = |text: &str| {
        toml_edit::de::from_str::<File>(text).map_err(|e| {
            CrafterError::app(format!("{} is not right: {}", path.display(), e.message()))
        })
    };
    let mut models = read(OWN)?.model;
    for model in read(&read_document(path)?.to_string())?.model {
        match models.iter_mut().find(|known| known.id == model.id) {
            Some(known) => *known = model,
            None => models.push(model),
        }
    }
    Ok(models)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_user_adds_and_replaces_models() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("models.toml");
        let own = load_models(&path).unwrap();
        assert_eq!(own[0].speed, Speed::Fast);
        let text = "[[model]]\nid = \"haiku\"\nlabel = \"Mine\"\nspeed = \"fast\"\n\
            [[model]]\nid = \"claude-opus-4-6\"\nlabel = \"Old\"\nspeed = \"deep\"\n\
            efforts = [\"Low\", \"High\", \"Max\"]\n";
        std::fs::write(&path, text).unwrap();
        let models = load_models(&path).unwrap();
        assert_eq!(models.len(), own.len() + 1);
        let none = models[0].effort(EffortLevel::Low);
        assert_eq!((models[0].label.as_str(), none.applied), ("Mine", None));
        let old = models.last().unwrap();
        assert_eq!(old.applied(EffortLevel::ExtraHigh), Some(EffortLevel::High));
        assert_eq!(old.applied(EffortLevel::Max), Some(EffortLevel::Max));
        assert!(old.effort(EffortLevel::Mid).note.unwrap().contains("Low"));
        std::fs::write(&path, "[[model]]\nid = 1\n").unwrap();
        assert!(load_models(&path).is_err());
    }
}
