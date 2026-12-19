use std::sync::Arc;
use windows::core::{implement, PCWSTR};
use windows::Win32::Foundation::PROPERTYKEY;
use windows::Win32::Media::Audio::{
    eConsole, eCommunications, eMultimedia, eRender, EDataFlow, ERole, IMMDevice,
    IMMDeviceEnumerator, IMMNotificationClient, IMMNotificationClient_Impl, MMDeviceEnumerator,
    DEVICE_STATE, DEVICE_STATE_ACTIVE, DEVICE_STATE_DISABLED, DEVICE_STATE_UNPLUGGED,
};
use windows::Win32::System::Com::{CoCreateInstance, CoTaskMemFree, CLSCTX_ALL, STGM_READ};
use windows::Win32::System::Variant::{VT_BLOB, VT_LPWSTR, VT_UI4};
use windows::Win32::UI::Shell::PropertiesSystem::IPropertyStore;

use crate::audio::com_audio::{
    create_policy_config, ensure_com, to_wide, AudioError, AudioFormat,
    PKEY_AUDIO_ENDPOINT_FORM_FACTOR, PKEY_AUDIO_ENGINE_DEVICE_FORMAT, PKEY_DEVICE_ENUMERATOR_NAME,
    PKEY_DEVICE_FRIENDLY_NAME, PKEY_DEVICE_INTERFACE_FRIENDLY_NAME,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeviceTransport {
    Other,
    BuiltIn,
    Bluetooth,
    Usb,
    Hdmi,
    Spdif,
    Virtual,
}

#[derive(Debug, Clone)]
pub struct AudioDevice {
    pub id: String,
    pub name: String,
    pub adapter_name: String,
    pub state: u32,
    pub transport: DeviceTransport,
    pub form_factor: u32,
    pub format: Option<AudioFormat>,
}

impl AudioDevice {
    pub fn is_active(&self) -> bool {
        self.state == DEVICE_STATE_ACTIVE.0
    }

    pub fn is_virtual(&self) -> bool {
        self.transport == DeviceTransport::Virtual
    }

    pub fn is_bluetooth(&self) -> bool {
        self.transport == DeviceTransport::Bluetooth
    }

    /// Headphones or headset form factor.
    pub fn is_headphones(&self) -> bool {
        matches!(self.form_factor, 3 | 5)
    }
}

const KNOWN_VIRTUAL_DEVICES: &[&str] = &[
    "CABLE Input",
    "CABLE In 16",
    "FxSound",
    "Virtual Audio",
    "VB-Audio",
];

pub struct AudioDevices;

impl AudioDevices {
    pub fn create_enumerator() -> Result<IMMDeviceEnumerator, AudioError> {
        ensure_com();
        unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) }
            .map_err(|e| AudioError::from_win("CoCreateInstance(MMDeviceEnumerator)", e))
    }

    pub fn render_devices(include_inactive: bool) -> Result<Vec<AudioDevice>, AudioError> {
        let enumerator = Self::create_enumerator()?;
        let mask = if include_inactive {
            DEVICE_STATE(DEVICE_STATE_ACTIVE.0 | DEVICE_STATE_UNPLUGGED.0 | DEVICE_STATE_DISABLED.0)
        } else {
            DEVICE_STATE_ACTIVE
        };
        let collection = unsafe { enumerator.EnumAudioEndpoints(eRender, mask) }
            .map_err(|e| AudioError::from_win("EnumAudioEndpoints", e))?;
        let count = unsafe { collection.GetCount() }
            .map_err(|e| AudioError::from_win("IMMDeviceCollection.GetCount", e))?;
        let mut result = Vec::with_capacity(count as usize);
        for i in 0..count {
            if let Ok(device) = unsafe { collection.Item(i) } {
                if let Some(info) = Self::describe(&device) {
                    result.push(info);
                }
            }
        }
        result.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
        Ok(result)
    }

    pub fn default_render_device_id(role: ERole) -> Option<String> {
        let enumerator = Self::create_enumerator().ok()?;
        let device = unsafe { enumerator.GetDefaultAudioEndpoint(eRender, role) }.ok()?;
        device_id(&device)
    }

    pub fn find(id: &str) -> Option<AudioDevice> {
        let enumerator = Self::create_enumerator().ok()?;
        let wide = to_wide(id);
        let device = unsafe { enumerator.GetDevice(PCWSTR(wide.as_ptr())) }.ok()?;
        Self::describe(&device)
    }

    pub fn pick_virtual_device<'a>(
        devices: &'a [AudioDevice],
        preferred_id: Option<&str>,
    ) -> Option<&'a AudioDevice> {
        if let Some(pref) = preferred_id {
            if let Some(d) = devices.iter().find(|d| d.id == pref && d.is_active()) {
                return Some(d);
            }
        }
        for known in KNOWN_VIRTUAL_DEVICES {
            let k_lower = known.to_ascii_lowercase();
            if let Some(d) = devices.iter().find(|d| {
                d.is_active()
                    && d.is_virtual()
                    && (d.name.to_ascii_lowercase().contains(&k_lower)
                        || d.adapter_name.to_ascii_lowercase().contains(&k_lower))
            }) {
                return Some(d);
            }
        }
        devices.iter().find(|d| d.is_active() && d.is_virtual())
    }

    pub fn describe(device: &IMMDevice) -> Option<AudioDevice> {
        let id = device_id(device)?;
        if id.is_empty() {
            return None;
        }
        let state = unsafe { device.GetState() }.map(|s| s.0).unwrap_or(0);
        let mut name = id.clone();
        let mut adapter = String::new();
        let mut enumerator_name = String::new();
        let mut form_factor = 10u32;
        let mut format = None;

        if let Ok(store) = unsafe { device.OpenPropertyStore(STGM_READ) } {
            if let Some(v) = read_string(&store, &PKEY_DEVICE_FRIENDLY_NAME) {
                name = v;
            }
            if let Some(v) = read_string(&store, &PKEY_DEVICE_INTERFACE_FRIENDLY_NAME) {
                adapter = v;
            }
            if let Some(v) = read_string(&store, &PKEY_DEVICE_ENUMERATOR_NAME) {
                enumerator_name = v;
            }
            if let Some(v) = read_u32(&store, &PKEY_AUDIO_ENDPOINT_FORM_FACTOR) {
                form_factor = v;
            }
            if let Some(blob) = read_blob(&store, &PKEY_AUDIO_ENGINE_DEVICE_FORMAT) {
                format = AudioFormat::from_blob(&blob);
            }
        }

        let transport = classify(&enumerator_name, form_factor, &name, &adapter);
        Some(AudioDevice {
            id,
            name,
            adapter_name: adapter,
            state,
            transport,
            form_factor,
            format,
        })
    }
}

pub fn classify(enumerator_name: &str, form_factor: u32, name: &str, adapter: &str) -> DeviceTransport {
    let e = enumerator_name.to_ascii_uppercase();
    if e.starts_with("BTH") || e.contains("BLUETOOTH") {
        return DeviceTransport::Bluetooth;
    }
    if e.starts_with("USB") {
        return DeviceTransport::Usb;
    }
    let name_l = name.to_ascii_lowercase();
    let adapter_l = adapter.to_ascii_lowercase();
    if e == "ROOT"
        || e == "SWD"
        || e.starts_with("VIRTUAL")
        || KNOWN_VIRTUAL_DEVICES.iter().any(|k| {
            let kl = k.to_ascii_lowercase();
            name_l.contains(&kl) || adapter_l.contains(&kl)
        })
    {
        return DeviceTransport::Virtual;
    }
    if form_factor == 9 {
        return DeviceTransport::Hdmi;
    }
    if form_factor == 8 {
        return DeviceTransport::Spdif;
    }
    if e.starts_with("HDAUDIO") || e.starts_with("INTELAUDIO") || e.starts_with("ACPI") {
        return DeviceTransport::BuiltIn;
    }
    DeviceTransport::Other
}

fn device_id(device: &IMMDevice) -> Option<String> {
    let pwstr = unsafe { device.GetId() }.ok()?;
    let s = unsafe { pwstr.to_string() }.ok();
    unsafe { CoTaskMemFree(Some(pwstr.0 as *const _)) };
    s
}

fn read_string(store: &IPropertyStore, key: &PROPERTYKEY) -> Option<String> {
    let prop = unsafe { store.GetValue(key) }.ok()?;
    unsafe {
        let inner = &prop.Anonymous.Anonymous;
        if inner.vt == VT_LPWSTR {
            let ptr = inner.Anonymous.pwszVal;
            if !ptr.is_null() {
                return ptr.to_string().ok();
            }
        }
    }
    None
}

fn read_u32(store: &IPropertyStore, key: &PROPERTYKEY) -> Option<u32> {
    let prop = unsafe { store.GetValue(key) }.ok()?;
    unsafe {
        let inner = &prop.Anonymous.Anonymous;
        if inner.vt == VT_UI4 {
            return Some(inner.Anonymous.ulVal);
        }
    }
    None
}

fn read_blob(store: &IPropertyStore, key: &PROPERTYKEY) -> Option<Vec<u8>> {
    let prop = unsafe { store.GetValue(key) }.ok()?;
    unsafe {
        let inner = &prop.Anonymous.Anonymous;
        if inner.vt == VT_BLOB {
            let blob = inner.Anonymous.blob;
            if !blob.pBlobData.is_null() && blob.cbSize > 0 {
                let slice = std::slice::from_raw_parts(blob.pBlobData, blob.cbSize as usize);
                return Some(slice.to_vec());
            }
        }
    }
    None
}

pub struct DefaultDevice;

impl DefaultDevice {
    pub fn set(device_id: &str, include_communications: bool) -> Result<(), AudioError> {
        let policy = create_policy_config()?;
        let wide = to_wide(device_id);
        let p = PCWSTR(wide.as_ptr());
        let hr1 = unsafe { policy.set_default_endpoint(p, eConsole) };
        if hr1.is_err() {
            return Err(AudioError::new("SetDefaultEndpoint(Console)", hr1.0));
        }
        let hr2 = unsafe { policy.set_default_endpoint(p, eMultimedia) };
        if hr2.is_err() {
            return Err(AudioError::new("SetDefaultEndpoint(Multimedia)", hr2.0));
        }
        if include_communications {
            let hr3 = unsafe { policy.set_default_endpoint(p, eCommunications) };
            if hr3.is_err() {
                return Err(AudioError::new("SetDefaultEndpoint(Communications)", hr3.0));
            }
        }
        Ok(())
    }
}

#[implement(IMMNotificationClient)]
struct NotificationClient {
    on_devices_changed: Arc<dyn Fn() + Send + Sync>,
    on_default_changed: Arc<dyn Fn(ERole, Option<String>) + Send + Sync>,
}

impl IMMNotificationClient_Impl for NotificationClient_Impl {
    fn OnDeviceStateChanged(&self, _pwstrdeviceid: &PCWSTR, _dwnewstate: DEVICE_STATE) -> windows::core::Result<()> {
        (self.on_devices_changed)();
        Ok(())
    }

    fn OnDeviceAdded(&self, _pwstrdeviceid: &PCWSTR) -> windows::core::Result<()> {
        (self.on_devices_changed)();
        Ok(())
    }

    fn OnDeviceRemoved(&self, _pwstrdeviceid: &PCWSTR) -> windows::core::Result<()> {
        (self.on_devices_changed)();
        Ok(())
    }

    fn OnDefaultDeviceChanged(
        &self,
        flow: EDataFlow,
        role: ERole,
        pwstrdefaultdeviceid: &PCWSTR,
    ) -> windows::core::Result<()> {
        if flow == eRender {
            let id = if pwstrdefaultdeviceid.is_null() {
                None
            } else {
                unsafe { pwstrdefaultdeviceid.to_string().ok() }
            };
            (self.on_default_changed)(role, id);
        }
        Ok(())
    }

    fn OnPropertyValueChanged(&self, _pwstrdeviceid: &PCWSTR, key: &PROPERTYKEY) -> windows::core::Result<()> {
        if (key.fmtid == PKEY_DEVICE_FRIENDLY_NAME.fmtid && key.pid == PKEY_DEVICE_FRIENDLY_NAME.pid)
            || key.fmtid == PKEY_AUDIO_ENGINE_DEVICE_FORMAT.fmtid
        {
            (self.on_devices_changed)();
        }
        Ok(())
    }
}

pub struct DeviceMonitor {
    enumerator: IMMDeviceEnumerator,
    client: IMMNotificationClient,
}

impl DeviceMonitor {
    pub fn new(
        on_devices_changed: Arc<dyn Fn() + Send + Sync>,
        on_default_changed: Arc<dyn Fn(ERole, Option<String>) + Send + Sync>,
    ) -> Result<Self, AudioError> {
        let enumerator = AudioDevices::create_enumerator()?;
        let client: IMMNotificationClient = NotificationClient {
            on_devices_changed,
            on_default_changed,
        }
        .into();
        unsafe { enumerator.RegisterEndpointNotificationCallback(&client) }
            .map_err(|e| AudioError::from_win("Watching audio devices", e))?;
        Ok(Self { enumerator, client })
    }
}

impl Drop for DeviceMonitor {
    fn drop(&mut self) {
        unsafe {
            let _ = self.enumerator.UnregisterEndpointNotificationCallback(&self.client);
        }
    }
}
