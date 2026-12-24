//! Output devices.

use objc2_core_audio::{
    kAudioDevicePropertyDeviceUID, kAudioDevicePropertyNominalSampleRate, kAudioDevicePropertyStreams,
    kAudioDevicePropertyTransportType, kAudioDeviceTransportTypeAggregate, kAudioDeviceTransportTypeAirPlay,
    kAudioDeviceTransportTypeBluetooth, kAudioDeviceTransportTypeBluetoothLE, kAudioDeviceTransportTypeBuiltIn,
    kAudioDeviceTransportTypeDisplayPort, kAudioDeviceTransportTypeHDMI, kAudioDeviceTransportTypeThunderbolt,
    kAudioDeviceTransportTypeUSB, kAudioDeviceTransportTypeVirtual, kAudioHardwarePropertyDefaultOutputDevice,
    kAudioHardwarePropertyDevices, kAudioObjectPropertyName, kAudioObjectPropertyScopeOutput,
};

use crate::audio::hal::{self, GLOBAL, ObjectId, SYSTEM, UNKNOWN};
use crate::audio::tap_chain::AGGREGATE_PREFIX;
use crate::model::l10n::tr;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeviceTransport {
    BuiltIn,
    Bluetooth,
    Usb,
    Hdmi,
    DisplayPort,
    AirPlay,
    Thunderbolt,
    Virtual,
    Aggregate,
    Other,
}

impl DeviceTransport {
    #[allow(non_upper_case_globals)]
    fn from_raw(raw: u32) -> Self {
        match raw {
            kAudioDeviceTransportTypeBuiltIn => Self::BuiltIn,
            kAudioDeviceTransportTypeBluetooth | kAudioDeviceTransportTypeBluetoothLE => Self::Bluetooth,
            kAudioDeviceTransportTypeUSB => Self::Usb,
            kAudioDeviceTransportTypeHDMI => Self::Hdmi,
            kAudioDeviceTransportTypeDisplayPort => Self::DisplayPort,
            kAudioDeviceTransportTypeAirPlay => Self::AirPlay,
            kAudioDeviceTransportTypeThunderbolt => Self::Thunderbolt,
            kAudioDeviceTransportTypeVirtual => Self::Virtual,
            kAudioDeviceTransportTypeAggregate => Self::Aggregate,
            _ => Self::Other,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct AudioDevice {
    /// Core Audio object, valid until the device disconnects.
    pub object: ObjectId,
    /// Persistent unique id (UID), used for saved settings.
    pub id: String,
    pub name: String,
    pub transport: DeviceTransport,
}

impl AudioDevice {
    pub fn from_object(object: ObjectId) -> Option<Self> {
        let id = hal::read_string(object, kAudioDevicePropertyDeviceUID).filter(|id| !id.is_empty())?;
        Some(Self {
            object,
            id,
            name: hal::read_string(object, kAudioObjectPropertyName)
                .unwrap_or_else(|| tr("Thiết bị không rõ tên", "Unknown device").to_string()),
            transport: DeviceTransport::from_raw(
                hal::read(object, kAudioDevicePropertyTransportType, GLOBAL).unwrap_or(0),
            ),
        })
    }

    pub fn is_bluetooth(&self) -> bool {
        self.transport == DeviceTransport::Bluetooth
    }

    pub fn is_airpods(&self) -> bool {
        self.is_bluetooth() && self.name.to_lowercase().contains("airpods")
    }

    pub fn nominal_sample_rate(&self) -> f64 {
        nominal_sample_rate(self.object)
    }
}

pub fn nominal_sample_rate(object: ObjectId) -> f64 {
    hal::read(object, kAudioDevicePropertyNominalSampleRate, GLOBAL).unwrap_or(0.0)
}

fn has_output(object: ObjectId) -> bool {
    !hal::read_ids(object, kAudioDevicePropertyStreams, kAudioObjectPropertyScopeOutput).is_empty()
}

/// Every device that can play sound, by name, without NavTune's own aggregate devices.
pub fn output_devices() -> Vec<AudioDevice> {
    let mut devices: Vec<AudioDevice> = hal::read_ids(SYSTEM, kAudioHardwarePropertyDevices, GLOBAL)
        .into_iter()
        .filter(|&id| has_output(id))
        .filter_map(AudioDevice::from_object)
        .filter(|d| !d.id.starts_with(AGGREGATE_PREFIX))
        .collect();
    devices.sort_by_cached_key(|d| d.name.to_lowercase());
    devices
}

pub fn default_output_device() -> Option<ObjectId> {
    hal::read(SYSTEM, kAudioHardwarePropertyDefaultOutputDevice, GLOBAL).filter(|&id| id != UNKNOWN)
}
