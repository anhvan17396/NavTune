//! Knows which processes are producing audio right now, driven by Core Audio notifications instead of polling.

use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use objc2_core_audio::kAudioProcessPropertyIsRunningOutput;

use crate::audio::hal::{self, GLOBAL, ObjectId, PropertyListener};

pub struct ActivityMonitor {
    on_change: Rc<dyn Fn()>,
    listeners: HashMap<ObjectId, Option<PropertyListener>>,
    playing: HashSet<ObjectId>,
}

impl ActivityMonitor {
    /// `on_change` runs on the main thread when any tracked process starts or stops playing; call `resync` then.
    pub fn new(on_change: impl Fn() + 'static) -> Self {
        Self { on_change: Rc::new(on_change), listeners: HashMap::new(), playing: HashSet::new() }
    }

    pub fn playing(&self) -> &HashSet<ObjectId> {
        &self.playing
    }

    pub fn track(&mut self, ids: impl IntoIterator<Item = ObjectId>) {
        let wanted: HashSet<ObjectId> = ids.into_iter().collect();
        self.listeners.retain(|id, _| wanted.contains(id));
        for id in wanted {
            self.listeners.entry(id).or_insert_with(|| {
                let on_change = self.on_change.clone();
                PropertyListener::new(id, kAudioProcessPropertyIsRunningOutput, GLOBAL, move || on_change())
            });
        }
        self.resync();
    }

    /// Re-reads every tracked process. Returns true if anything changed.
    pub fn resync(&mut self) -> bool {
        let next: HashSet<ObjectId> = self
            .listeners
            .keys()
            .copied()
            .filter(|&id| hal::read::<u32>(id, kAudioProcessPropertyIsRunningOutput, GLOBAL).unwrap_or(0) != 0)
            .collect();
        let changed = next != self.playing;
        self.playing = next;
        changed
    }
}
