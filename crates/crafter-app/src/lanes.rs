//! Which model Herald and the hive use, and whether talks are private (build spec,
//! sections 7.5 and 10.4). All of it is kept in the settings.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use crafter_config::{Model, ModelRoute, Settings, Speed, set_setting};
use crafter_core::board::fields;
use crafter_core::bus::EventBus;
use crafter_core::event::{Event, Fields, Target};
use crafter_core::model::{EffortLevel, EffortStatus};
use crafter_core::{CrafterError, Result};
use crafter_runtime::claude_code::Route;
use serde_json::{Map, Value, json};

use crate::claude;

/// How long a route that gave no answer is left alone. It is short, because the free models are
/// often only busy, and there are few others.
const REST: Duration = Duration::from_secs(15);

struct State {
    herald: (String, EffortLevel),
    hive: (String, EffortLevel),
    private: bool,
    agents: BTreeMap<String, String>,
    gateway: bool,
    /// The one that the gateway is asked for.
    free: String,
    /// Models of the gateway that gave no answer, and until when they are left alone.
    resting: BTreeMap<String, Instant>,
}

/// What an agent of the hive works with.
pub(crate) struct Pick {
    pub(crate) model: Option<String>,
    pub(crate) effort: EffortStatus,
    pub(crate) king_pick: bool,
    pub(crate) by_user: bool,
}

pub(crate) struct Lanes {
    bus: Arc<EventBus>,
    settings: PathBuf,
    models: Vec<Model>,
    /// The models that may take over, in this order. What the user wrote into the settings is
    /// not one of them, because it may cost money.
    backups: Vec<String>,
    fast_roles: Vec<String>,
    /// The variables for OmniRoute.
    omniroute: Vec<(String, String)>,
    route: Route,
    state: Mutex<State>,
}

fn section(target: Target) -> &'static str {
    match target {
        Target::Herald => "herald",
        Target::Hive => "king",
    }
}

impl Lanes {
    pub(crate) fn new(
        bus: Arc<EventBus>,
        settings: &Settings,
        path: PathBuf,
        mut models: Vec<Model>,
        route: Route,
    ) -> Self {
        let backups: Vec<_> = models
            .iter()
            .filter(|model| model.route == ModelRoute::Omniroute)
            .map(|model| model.id.clone())
            .collect();
        // OmniRoute chooses. Only a name that the user wrote is asked for itself; 0.1.2 wrote
        // its own ones here too.
        let written = settings.route.omniroute.model.clone();
        let free = match backups.first() {
            Some(first) if backups.contains(&written) => first.clone(),
            _ => written,
        };
        if !models.iter().any(|model| model.id == free) {
            models.push(Model {
                id: free.clone(),
                label: free.clone(),
                speed: Speed::Balanced,
                route: ModelRoute::Omniroute,
                efforts: Vec::new(),
            });
        }
        let first = |speed| {
            let model = models.iter().find(|model| model.speed == speed);
            model.map(|model| model.id.clone()).unwrap_or_default()
        };
        let choose = |set: &str, speed| match set {
            "" => first(speed),
            set => set.to_owned(),
        };
        let (herald, king) = (&settings.herald, &settings.king);
        let state = State {
            herald: (choose(&herald.model, Speed::Fast), herald.effort),
            hive: (choose(&king.model, Speed::Balanced), king.effort),
            private: herald.private,
            agents: settings.agents.clone(),
            gateway: settings.route.active == ModelRoute::Omniroute,
            free,
            resting: BTreeMap::new(),
        };
        Self {
            bus,
            settings: path,
            models,
            backups,
            fast_roles: settings.routing.fast_roles.clone(),
            omniroute: claude::omniroute(settings),
            route,
            state: Mutex::new(state),
        }
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// A session goes on only on the route it began on.
    pub(crate) fn route(&self) -> &'static str {
        if self.is_gateway() {
            "omniroute"
        } else {
            "claude"
        }
    }

    /// What a new session is started with.
    pub(crate) fn choice(&self, target: Target) -> (Option<String>, Option<EffortLevel>) {
        let (model, effort) = self.picked(target);
        let applied = self.status(&model, effort).applied;
        (Some(model).filter(|model| !model.is_empty()), applied)
    }

    fn picked(&self, target: Target) -> (String, EffortLevel) {
        let state = self.state();
        let (model, effort) = match target {
            Target::Herald => state.herald.clone(),
            Target::Hive => state.hive.clone(),
        };
        let model = if state.gateway {
            state.free.clone()
        } else {
            model
        };
        (model, effort)
    }

    /// What there is to choose on the route in use. OmniRoute chooses itself.
    fn offered(&self) -> impl Iterator<Item = &Model> {
        let (gateway, free) = (self.is_gateway(), self.state().free.clone());
        self.models.iter().filter(move |model| match gateway {
            true => model.id == free,
            false => model.route == ModelRoute::Claude,
        })
    }

    /// The model itself, or the first other free one if it gave no answer a moment ago.
    pub(crate) fn awake(&self, model: String) -> String {
        if !self.is_gateway() || !self.is_resting(&model) {
            return model;
        }
        self.backup().unwrap_or(model)
    }

    fn backup(&self) -> Option<String> {
        let mut all = self.backups.iter();
        all.find(|model| !self.is_resting(model)).cloned()
    }

    fn is_resting(&self, model: &str) -> bool {
        let until = self.state().resting.get(model).copied();
        until.is_some_and(|until| until > Instant::now())
    }

    /// The address where the user finds the gateway.
    pub(crate) fn gateway(&self) -> &str {
        let mut all = self.omniroute.iter();
        let found = all.find(|(name, _)| name == "ANTHROPIC_BASE_URL");
        found.map_or("", |(_, address)| address)
    }

    /// This model gave no answer. Which one is next? `None` if there is no other.
    pub(crate) fn after(&self, model: &str) -> Option<String> {
        if !self.is_gateway() {
            return None;
        }
        let until = Instant::now() + REST;
        self.state().resting.insert(model.to_owned(), until);
        self.backup()
    }

    pub(crate) fn status(&self, model: &str, requested: EffortLevel) -> EffortStatus {
        let unknown = |note: &str| EffortStatus {
            requested,
            applied: None,
            note: Some(note.into()),
        };
        if self.is_gateway() {
            return unknown("OmniRoute chooses the model and how hard it thinks.");
        }
        match self.models.iter().find(|known| known.id == model) {
            Some(model) => model.effort(requested),
            None => unknown("Crafter does not know this model."),
        }
    }

    pub(crate) fn is_gateway(&self) -> bool {
        self.state().gateway
    }

    pub(crate) fn set_gateway(&self, on: bool) -> Result<()> {
        let name = if on { "omniroute" } else { "claude" };
        set_setting(&self.settings, ["route", "active"], name)?;
        self.state().gateway = on;
        self.set_route();
        let mut all = Fields::new();
        self.load(&mut all);
        self.bus.publish(None, Event::StateLoad(all));
        self.publish_all();
        Ok(())
    }

    /// For the sessions that start from now on, and for Claude Code in a terminal tab.
    pub(crate) fn set_route(&self) {
        let state = self.state();
        let mut variables = Vec::new();
        if state.gateway {
            variables.clone_from(&self.omniroute);
        }
        for (name, value) in &mut variables {
            if name.ends_with("_MODEL") {
                value.clone_from(&state.free);
            }
        }
        self.route.set(variables);
    }

    /// First what the user chose for this agent, then King's pick, then the default
    /// (build spec, section 10.4).
    pub(crate) fn pick(&self, agent: &str) -> Pick {
        let (default, level) = self.picked(Target::Hive);
        let role = agent.rsplit_once('-').map_or(agent, |(role, _)| role);
        let chosen = self.state().agents.get(agent).cloned();
        let chosen = chosen.filter(|model| self.knows(model));
        let gateway = self.is_gateway();
        // The free ones differ too much for a guess about which is fast.
        let is_fast = !gateway && self.fast_roles.iter().any(|fast| fast == role);
        let fast = self.offered().find(|model| model.speed == Speed::Fast);
        let fast = fast.filter(|_| is_fast).map(|model| model.id.clone());
        let by_user = chosen.is_some();
        let king_pick = !by_user && fast.as_ref().is_some_and(|fast| *fast != default);
        let model = chosen.or(fast).unwrap_or(default);
        let effort = self.status(&model, level);
        Pick {
            model: Some(model).filter(|model| !model.is_empty()),
            effort,
            king_pick,
            by_user,
        }
    }

    fn knows(&self, model: &str) -> bool {
        self.offered().any(|known| known.id == model)
    }

    /// From its next task on. `None` lets King choose again.
    pub(crate) fn set_agent(&self, agent: &str, model: Option<String>) -> Result<()> {
        let model = model.unwrap_or_default();
        if !model.is_empty() && !self.knows(&model) {
            return Err(CrafterError::app("Crafter does not know this model."));
        }
        set_setting(&self.settings, ["agents", agent], model.as_str())?;
        self.state().agents.insert(agent.to_owned(), model);
        Ok(())
    }

    pub(crate) fn set_model(&self, target: Target, model: String) -> Result<()> {
        if !self.knows(&model) {
            return Err(CrafterError::app("Crafter does not know this model."));
        }
        if self.is_gateway() {
            // The user wants it now, so it is asked again.
            self.state().resting.clear();
            return Ok(());
        }
        set_setting(&self.settings, [section(target), "model"], model.as_str())?;
        let mut state = self.state();
        match target {
            Target::Herald => state.herald.0 = model,
            Target::Hive => state.hive.0 = model,
        }
        drop(state);
        self.publish(target);
        Ok(())
    }

    pub(crate) fn set_effort(&self, target: Target, effort: EffortLevel) -> Result<()> {
        set_setting(&self.settings, [section(target), "effort"], effort.label())?;
        let mut state = self.state();
        match target {
            Target::Herald => state.herald.1 = effort,
            Target::Hive => state.hive.1 = effort,
        }
        drop(state);
        self.publish(target);
        Ok(())
    }

    pub(crate) fn assistant(&self) -> String {
        crate::sheet::assistant(&self.settings)
    }

    pub(crate) fn is_private(&self) -> bool {
        self.state().private
    }

    pub(crate) fn set_private(&self, on: bool) -> Result<()> {
        set_setting(&self.settings, ["herald", "private"], on)?;
        self.state().private = on;
        self.bus.publish(None, Event::PrivateMode { on });
        Ok(())
    }

    fn publish(&self, target: Target) {
        let (model, effort) = self.picked(target);
        let effort = self.status(&model, effort);
        let event = Event::ModelChanged {
            target,
            model,
            effort,
        };
        self.bus.publish(None, event);
    }

    /// The models as the window wants them, for `state.load`.
    pub(crate) fn load(&self, all: &mut Fields) {
        let models: Vec<_> = self.offered().map(describe).collect();
        all.extend(fields(json!({"models": models})));
    }

    pub(crate) fn publish_all(&self) {
        self.publish(Target::Herald);
        self.publish(Target::Hive);
        let on = self.is_private();
        self.bus.publish(None, Event::PrivateMode { on });
    }
}

fn describe(model: &Model) -> Value {
    let effort: Map<_, _> = EffortLevel::ALL
        .into_iter()
        .map(|level| {
            let state = match model.applied(level) {
                Some(applied) if applied == level => "native",
                Some(applied) => applied.label(),
                None => "unavailable",
            };
            (level.label().to_owned(), state.into())
        })
        .collect();
    json!({"id": model.id, "label": model.label, "effort": effort})
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use crafter_config::{load_models, load_settings};
    use crafter_core::clock::SystemClock;

    use super::*;

    #[test]
    fn what_may_cost_money_never_takes_over() {
        let mut settings = load_settings(Path::new("")).unwrap();
        settings.route.active = ModelRoute::Omniroute;
        settings.route.omniroute.model = "vendor/paid".into();
        let models = load_models(Path::new("")).unwrap();
        let bus = Arc::new(EventBus::new(Arc::new(SystemClock), 16));
        let lanes = Lanes::new(bus, &settings, PathBuf::new(), models, Route::default());
        let mut tried = Vec::new();
        let mut model = "vendor/paid".to_owned();
        while let Some(next) = lanes.after(&model) {
            tried.push(next.clone());
            model = next;
        }
        assert_eq!(tried, lanes.backups);
        assert!(!tried.contains(&"vendor/paid".to_owned()));
    }

    #[test]
    fn the_user_comes_first_then_king_then_the_default() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.toml");
        let lanes = || {
            let settings = load_settings(&path).unwrap();
            let models = load_models(&dir.path().join("models.toml")).unwrap();
            let bus = Arc::new(EventBus::new(Arc::new(SystemClock), 16));
            Lanes::new(bus, &settings, path.clone(), models, Route::default())
        };
        let one = lanes();
        let (scout, builder) = (one.pick("scout-1"), one.pick("builder-1"));
        assert_ne!(scout.model, builder.model);
        assert_eq!((scout.king_pick, builder.king_pick), (true, false));
        assert!(one.set_agent("scout-1", Some("nothing".into())).is_err());
        one.set_agent("scout-1", builder.model.clone()).unwrap();
        // It is still so after a restart.
        let two = lanes();
        let scout = two.pick("scout-1");
        assert_eq!(
            (&scout.model, scout.by_user, scout.king_pick),
            (&builder.model, true, false)
        );
        assert!(two.pick("scout-2").king_pick);
        two.set_agent("scout-1", None).unwrap();
        assert!(two.pick("scout-1").king_pick);

        two.set_gateway(true).unwrap();
        assert!(!two.route.get().is_empty());
        let free = "crafter".to_owned();
        let scout = lanes().pick("scout-1");
        assert_eq!(
            (scout.model, scout.effort.applied, scout.king_pick),
            (Some(free.clone()), None, false)
        );
        // One of Claude's own models would cost something there.
        assert!(two.set_model(Target::Hive, "opus".into()).is_err());
        let next = two.after(&free).unwrap();
        assert_ne!(next, free);
        assert_eq!(two.awake(free.clone()), next);
        two.set_model(Target::Herald, free.clone()).unwrap();
        assert_eq!(two.awake(free.clone()), free);
        // OmniRoute chooses, whatever an older Crafter has written down.
        assert!(two.set_model(Target::Herald, next.clone()).is_err());
        set_setting(&path, ["route.omniroute", "model"], next.as_str()).unwrap();
        let three = lanes();
        three.set_route();
        assert!(
            three
                .route
                .get()
                .contains(&("ANTHROPIC_MODEL".into(), free))
        );
        two.set_gateway(false).unwrap();
        assert!(two.route.get().is_empty());
    }
}
