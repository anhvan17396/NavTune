//! Splits system audio into the main chain and one chain per app that needs its own sound.

use std::collections::{BTreeMap, HashSet};
use std::sync::Arc;

use crate::audio::devices::AudioDevice;
use crate::audio::hal::{AudioError, ObjectId};
use crate::audio::mute_tap::MuteTap;
use crate::audio::processes::{AudioProcess, live_process_ids};
use crate::audio::processor::AudioProcessor;
use crate::audio::tap_chain::{TapChain, TapSource};
use crate::model::app_rule::{AppRoute, AppRule};
use crate::model::sound::SoundSettings;

/// Where each app's audio goes. Pure, so it can be tested without Core Audio.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RoutingPlan {
    /// Every process that doesn't belong in the main chain, sorted.
    pub excluded: Vec<ObjectId>,
    /// One chain per app with its own sound, by app id.
    pub chains: BTreeMap<String, Vec<ObjectId>>,
    /// Silenced on the speakers, sorted.
    pub muted: Vec<ObjectId>,
}

impl RoutingPlan {
    pub fn new<'a>(rules: &[AppRule], processes: impl Iterator<Item = &'a AudioProcess> + Clone) -> Self {
        let mut plan = Self::default();
        for rule in rules {
            let route = rule.route();
            if route == AppRoute::Main {
                continue;
            }
            let mut ids: Vec<ObjectId> = processes
                .clone()
                .filter(|p| p.owner.as_ref().is_some_and(|o| o.bundle_id == rule.app_id))
                .map(|p| p.id)
                .collect();
            if ids.is_empty() {
                continue;
            }
            ids.sort_unstable();
            plan.excluded.extend(&ids);
            match route {
                AppRoute::Own => {
                    plan.chains.insert(rule.app_id.clone(), ids);
                }
                AppRoute::Muted => plan.muted.extend(ids),
                AppRoute::Untouched | AppRoute::Main => {}
            }
        }
        plan.excluded.sort_unstable();
        plan.muted.sort_unstable();
        plan
    }
}

/// What a chain should sound like: the settings, and whether to bypass the processing entirely.
pub type ChainSound = (SoundSettings, bool);

/// Problems worth logging; the audio keeps playing in every case.
#[derive(Debug)]
pub enum RouteProblem {
    Mute(AudioError),
    AppChain { app_id: String, error: AudioError },
    MainRestarted(Option<AudioError>),
}

#[derive(Default)]
pub struct AudioRouter {
    main: TapChain,
    app_chains: BTreeMap<String, TapChain>,
    mute_tap: MuteTap,
    output: Option<(AudioDevice, Option<u32>)>,
    suspended: bool,
}

impl AudioRouter {
    pub fn main(&self) -> &TapChain {
        &self.main
    }

    pub fn is_running(&self) -> bool {
        self.main.is_running()
    }

    pub fn processors(&self) -> impl Iterator<Item = &Arc<AudioProcessor>> {
        std::iter::once(&self.main).chain(self.app_chains.values()).map(TapChain::processor)
    }

    pub fn muted_count(&self) -> usize {
        self.mute_tap.processes().len()
    }

    pub fn start(
        &mut self,
        device: &AudioDevice,
        buffer_frames: Option<u32>,
        rules: &[AppRule],
        processes: &[AudioProcess],
    ) -> Result<(), AudioError> {
        self.stop();
        // Apps with their own route stay out of the main chain from the first sample.
        let excluded = Self::plan(rules, processes).excluded;
        self.main.start(TapSource::AllExcept(excluded), device, buffer_frames, true)?;
        self.output = Some((device.clone(), buffer_frames));
        Ok(())
    }

    /// Stops processing. Muted apps stay muted, so restarting the engine doesn't let them through for a moment.
    pub fn stop(&mut self) {
        self.app_chains.clear();
        self.main.stop();
        self.output = None;
        self.suspended = false;
    }

    pub fn unmute_all(&mut self) {
        self.mute_tap.unmute_all();
    }

    pub fn suspend(&mut self) {
        self.main.pause();
        self.app_chains.values_mut().for_each(TapChain::pause);
        self.suspended = true;
    }

    pub fn resume(&mut self) -> Result<(), AudioError> {
        self.main.resume()?;
        for chain in self.app_chains.values_mut() {
            chain.resume()?;
        }
        self.suspended = false;
        Ok(())
    }

    fn plan(rules: &[AppRule], processes: &[AudioProcess]) -> RoutingPlan {
        if rules.is_empty() {
            return RoutingPlan::default();
        }
        // Core Audio rejects a tap description that names a process which has exited since the list was read.
        let alive: HashSet<ObjectId> = live_process_ids().into_iter().collect();
        RoutingPlan::new(rules, processes.iter().filter(|p| alive.contains(&p.id)))
    }

    /// Applies the rules. Muting works even when the engine isn't running; the chains only when it is.
    pub fn route(
        &mut self,
        rules: &[AppRule],
        processes: &[AudioProcess],
        sound: impl Fn(&AppRule) -> ChainSound,
    ) -> Vec<RouteProblem> {
        let mut problems = Vec::new();
        let plan = Self::plan(rules, processes);
        if let Err(error) = self.mute_tap.mute(&plan.muted) {
            problems.push(RouteProblem::Mute(error));
        }
        let Some((device, buffer_frames)) = self.output.clone() else { return problems };

        self.app_chains.retain(|app_id, _| plan.chains.contains_key(app_id));
        for (app_id, ids) in plan.chains {
            let source = TapSource::Only(ids);
            let mut chain = self.app_chains.remove(&app_id).unwrap_or_default();
            if let Some(rule) = rules.iter().find(|r| r.app_id == app_id) {
                let (settings, bypass) = sound(rule);
                chain.processor().update(&settings, bypass);
            }
            if chain.source() != Some(&source)
                && !chain.update_source(source.clone())
                && let Err(error) = chain.start(source, &device, buffer_frames, !self.suspended)
            {
                // The app stays out of the main chain and plays untouched.
                problems.push(RouteProblem::AppChain { app_id, error });
                continue;
            }
            self.app_chains.insert(app_id, chain);
        }

        let source = TapSource::AllExcept(plan.excluded);
        if self.main.source() != Some(&source) && !self.main.update_source(source.clone()) {
            let result = self.main.start(source, &device, buffer_frames, !self.suspended);
            problems.push(RouteProblem::MainRestarted(result.err()));
        }
        problems
    }

    /// Hands new settings to the app chains that are already running.
    pub fn update_sounds(&self, rules: &[AppRule], sound: impl Fn(&AppRule) -> ChainSound) {
        for (app_id, chain) in &self.app_chains {
            if let Some(rule) = rules.iter().find(|r| &r.app_id == app_id) {
                let (settings, bypass) = sound(rule);
                chain.processor().update(&settings, bypass);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio::processes::OwnerApp;
    use crate::model::app_rule::AppMode;

    const OBS: &str = "com.obsproject.obs-studio";

    fn process(id: ObjectId, owner: Option<&str>) -> AudioProcess {
        AudioProcess {
            id,
            pid: id as i32,
            bundle_id: owner.map_or("com.apple.coreaudiod".into(), |o| format!("{o}.helper")),
            owner: owner.map(|o| OwnerApp { bundle_id: o.into(), name: o.into(), path: None }),
        }
    }

    fn rule(app_id: &str, change: impl FnOnce(&mut AppRule)) -> AppRule {
        let mut rule = AppRule::new(app_id, app_id);
        change(&mut rule);
        rule
    }

    #[test]
    fn muted_apps_leave_every_chain_and_are_silenced() {
        let processes = [
            process(10, Some("com.google.Chrome")),
            process(11, Some("com.google.Chrome")),
            process(20, Some(OBS)),
            process(21, Some(OBS)),
            process(30, Some("us.zoom.xos")),
            process(40, Some("com.spotify.client")),
            process(50, None),
        ];
        let rules = [
            rule(OBS, |r| r.muted = true),
            rule("us.zoom.xos", |r| r.mode = AppMode::Original),
            rule("com.spotify.client", |r| r.mode = AppMode::Preset),
        ];
        let plan = RoutingPlan::new(&rules, processes.iter());
        assert_eq!(plan.muted, [20, 21]);
        // Chrome (10, 11) and the system process (50) stay on the main EQ.
        assert_eq!(plan.excluded, [20, 21, 30, 40]);
        assert_eq!(plan.chains, BTreeMap::from([("com.spotify.client".to_string(), vec![40])]));
    }

    #[test]
    fn rules_for_closed_apps_change_nothing() {
        let processes = [process(10, Some("com.google.Chrome"))];
        let plan = RoutingPlan::new(&[rule(OBS, |r| r.muted = true)], processes.iter());
        assert_eq!(plan, RoutingPlan::default());
    }

    #[test]
    fn an_app_gets_its_own_chain_only_when_its_volume_needs_one() {
        let processes = [process(10, Some("com.google.Chrome"))];
        let chains = |volume: f32| {
            let plan = RoutingPlan::new(&[rule("com.google.Chrome", |r| r.volume = volume)], processes.iter());
            (plan.chains.len(), plan.muted.len())
        };
        assert_eq!(chains(1.0), (0, 0));
        assert_eq!(chains(0.5), (1, 0));
        assert_eq!(chains(1.5), (1, 0));
        // Dragged all the way down is the same as muted, without the cost of a chain.
        assert_eq!(chains(0.0), (0, 1));
    }
}
