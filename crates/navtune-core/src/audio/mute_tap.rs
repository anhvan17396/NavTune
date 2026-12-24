//! Silences apps on the speakers and headphones without touching them otherwise.
//!
//! A tap with the "muted" behavior stops macOS from sending the apps' audio to any output device, while the apps
//! keep running and anything capturing them (OBS, screen recording) still gets their sound. The muting only takes
//! effect once the tap belongs to a device, so it sits in a private aggregate device that is never started:
//! nothing is read, so it costs no CPU and doesn't keep the output awake. Both are private to NavTune,
//! so macOS removes them, and the apps are heard again, if NavTune quits or crashes.

use objc2::AllocAnyThread;
use objc2::rc::Retained;
use objc2_core_audio::{
    AudioHardwareCreateProcessTap, AudioHardwareDestroyAggregateDevice, AudioHardwareDestroyProcessTap,
    CATapDescription, CATapMuteBehavior, kAudioAggregateDeviceIsPrivateKey, kAudioAggregateDeviceNameKey,
    kAudioAggregateDeviceTapListKey, kAudioAggregateDeviceUIDKey, kAudioSubTapUIDKey,
};
use objc2_foundation::{NSArray, NSNumber, NSString, NSUUID};

use crate::audio::hal::{AudioError, ObjectId, UNKNOWN, check, set_tap_description};
use crate::audio::tap_chain::{aggregate_uid, create_aggregate, dictionary, object_ids};

pub struct MuteTap {
    tap: ObjectId,
    aggregate: ObjectId,
    uuid: Retained<NSUUID>,
    processes: Vec<ObjectId>,
}

impl Default for MuteTap {
    fn default() -> Self {
        Self { tap: UNKNOWN, aggregate: UNKNOWN, uuid: NSUUID::new(), processes: Vec::new() }
    }
}

impl MuteTap {
    /// The processes currently silenced, sorted.
    pub fn processes(&self) -> &[ObjectId] {
        &self.processes
    }

    /// Silences exactly these processes. On failure nothing is silenced.
    pub fn mute(&mut self, ids: &[ObjectId]) -> Result<(), AudioError> {
        let mut ids = ids.to_vec();
        ids.sort_unstable();
        ids.dedup();
        if ids == self.processes {
            return Ok(());
        }
        if ids.is_empty() {
            self.unmute_all();
            return Ok(());
        }
        if self.aggregate != UNKNOWN && set_tap_description(self.tap, &self.describe(&ids)) == 0 {
            self.processes = ids;
            return Ok(());
        }
        self.unmute_all();
        match self.create(&ids) {
            Ok(()) => {
                self.processes = ids;
                Ok(())
            }
            Err(error) => {
                self.unmute_all();
                Err(error)
            }
        }
    }

    pub fn unmute_all(&mut self) {
        // SAFETY: each object is destroyed once.
        unsafe {
            if self.aggregate != UNKNOWN {
                AudioHardwareDestroyAggregateDevice(self.aggregate);
            }
            if self.tap != UNKNOWN {
                AudioHardwareDestroyProcessTap(self.tap);
            }
        }
        self.aggregate = UNKNOWN;
        self.tap = UNKNOWN;
        self.processes.clear();
    }

    fn create(&mut self, ids: &[ObjectId]) -> Result<(), AudioError> {
        self.uuid = NSUUID::new();
        let description = self.describe(ids);
        // SAFETY: valid description and out pointer.
        check(
            unsafe { AudioHardwareCreateProcessTap(Some(&description), &mut self.tap) },
            ("Tạo bộ tắt tiếng", "Creating the mute tap"),
        )?;
        let sub_tap = dictionary(&[(kAudioSubTapUIDKey, &self.uuid.UUIDString())]);
        let aggregate = dictionary(&[
            (kAudioAggregateDeviceNameKey, &NSString::from_str("NavTune Mute")),
            (kAudioAggregateDeviceUIDKey, &aggregate_uid(".mute")),
            (kAudioAggregateDeviceIsPrivateKey, &NSNumber::new_bool(true)),
            (kAudioAggregateDeviceTapListKey, &NSArray::from_retained_slice(&[sub_tap])),
        ]);
        create_aggregate(&aggregate, &mut self.aggregate, ("Kích hoạt bộ tắt tiếng", "Activating the mute tap"))
    }

    fn describe(&self, ids: &[ObjectId]) -> Retained<CATapDescription> {
        // SAFETY: plain initializer and setters.
        unsafe {
            let description =
                CATapDescription::initStereoMixdownOfProcesses(CATapDescription::alloc(), &object_ids(ids));
            description.setUUID(&self.uuid);
            description.setName(&NSString::from_str("NavTune Mute"));
            description.setPrivate(true);
            description.setMuteBehavior(CATapMuteBehavior::Muted);
            description
        }
    }
}

impl Drop for MuteTap {
    fn drop(&mut self) {
        self.unmute_all();
    }
}
