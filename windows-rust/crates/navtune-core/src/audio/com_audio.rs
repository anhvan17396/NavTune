use std::fmt;
use windows::core::{GUID, HRESULT, IUnknown, IUnknown_Vtbl, PCWSTR, interface};
use windows::Win32::Media::Audio::{
    ERole, WAVEFORMATEX, WAVEFORMATEXTENSIBLE, WAVEFORMATEXTENSIBLE_0,
};
use windows::Win32::Media::KernelStreaming::WAVE_FORMAT_EXTENSIBLE;
use windows::Win32::Media::Multimedia::WAVE_FORMAT_IEEE_FLOAT;

const KSDATAFORMAT_SUBTYPE_IEEE_FLOAT: GUID =
    GUID::from_u128(0x00000003_0000_0010_8000_00aa00389b71);
use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, CLSCTX_ALL, COINIT_MULTITHREADED};
use windows::Win32::Foundation::PROPERTYKEY;

pub const AUDCLNT_E_DEVICE_INVALIDATED: i32 = 0x88890004u32 as i32;
pub const AUDCLNT_E_UNSUPPORTED_FORMAT: i32 = 0x88890008u32 as i32;
pub const AUDCLNT_E_DEVICE_IN_USE: i32 = 0x8889000Au32 as i32;
pub const AUDCLNT_E_SERVICE_NOT_RUNNING: i32 = 0x88890010u32 as i32;
pub const AUDCLNT_E_RESOURCES_INVALIDATED: i32 = 0x88890026u32 as i32;
pub const AUDCLNT_S_BUFFER_EMPTY: i32 = 0x08890001u32 as i32;
pub const E_NOTFOUND: i32 = 0x80070490u32 as i32;

pub const PKEY_DEVICE_FRIENDLY_NAME: PROPERTYKEY = PROPERTYKEY {
    fmtid: GUID::from_u128(0xa45c254e_df1c_4efd_8020_67d146a850e0),
    pid: 14,
};
pub const PKEY_DEVICE_ENUMERATOR_NAME: PROPERTYKEY = PROPERTYKEY {
    fmtid: GUID::from_u128(0xa45c254e_df1c_4efd_8020_67d146a850e0),
    pid: 24,
};
pub const PKEY_DEVICE_INTERFACE_FRIENDLY_NAME: PROPERTYKEY = PROPERTYKEY {
    fmtid: GUID::from_u128(0x026e516e_b814_414b_83cd_856d6fef4822),
    pid: 2,
};
pub const PKEY_AUDIO_ENDPOINT_FORM_FACTOR: PROPERTYKEY = PROPERTYKEY {
    fmtid: GUID::from_u128(0x1da5d803_d492_4edd_8c23_e0c0ffee7f0e),
    pid: 0,
};
pub const PKEY_AUDIO_ENGINE_DEVICE_FORMAT: PROPERTYKEY = PROPERTYKEY {
    fmtid: GUID::from_u128(0xf19f064d_082c_4e27_bc73_6882a1bb8e4c),
    pid: 0,
};

#[derive(Debug, Clone)]
pub struct AudioError {
    pub action: String,
    pub hresult: i32,
}

impl AudioError {
    pub fn new(action: impl Into<String>, hresult: i32) -> Self {
        Self {
            action: action.into(),
            hresult,
        }
    }

    pub fn from_win(action: impl Into<String>, err: windows::core::Error) -> Self {
        Self {
            action: action.into(),
            hresult: err.code().0,
        }
    }

    pub fn is_device_lost(&self) -> bool {
        matches!(
            self.hresult,
            AUDCLNT_E_DEVICE_INVALIDATED
                | AUDCLNT_E_RESOURCES_INVALIDATED
                | AUDCLNT_E_SERVICE_NOT_RUNNING
                | E_NOTFOUND
        )
    }
}

impl fmt::Display for AudioError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} (0x{:08X})", self.action, self.hresult as u32)
    }
}

impl std::error::Error for AudioError {}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AudioFormat {
    pub sample_rate: u32,
    pub channels: u16,
    pub bits_per_sample: u16,
    pub block_align: u16,
    pub is_float: bool,
    pub channel_mask: u32,
}

impl AudioFormat {
    pub fn default_channel_mask(channels: usize) -> u32 {
        match channels {
            1 => 0x4,
            2 => 0x3,
            4 => 0x33,
            6 => 0x3F,
            8 => 0x63F,
            _ => 0,
        }
    }

    pub fn make_float_extensible(sample_rate: u32, channels: u16, channel_mask: u32) -> WAVEFORMATEXTENSIBLE {
        let block_align = 4 * channels;
        WAVEFORMATEXTENSIBLE {
            Format: WAVEFORMATEX {
                wFormatTag: WAVE_FORMAT_EXTENSIBLE as u16,
                nChannels: channels,
                nSamplesPerSec: sample_rate,
                nAvgBytesPerSec: (block_align as u32) * sample_rate,
                nBlockAlign: block_align,
                wBitsPerSample: 32,
                cbSize: 22,
            },
            Samples: WAVEFORMATEXTENSIBLE_0 {
                wValidBitsPerSample: 32,
            },
            dwChannelMask: channel_mask,
            SubFormat: KSDATAFORMAT_SUBTYPE_IEEE_FLOAT,
        }
    }

    /// # Safety
    /// `ptr` must point to a valid `WAVEFORMATEX` (and `WAVEFORMATEXTENSIBLE` if `wFormatTag == 0xFFFE && cbSize >= 22`).
    pub unsafe fn from_ptr(ptr: *const WAVEFORMATEX) -> Self {
        let ex = unsafe { std::ptr::read_unaligned(ptr) };
        let mut is_float = ex.wFormatTag == WAVE_FORMAT_IEEE_FLOAT as u16;
        let mut mask = Self::default_channel_mask(ex.nChannels as usize);
        if ex.wFormatTag == WAVE_FORMAT_EXTENSIBLE as u16 && ex.cbSize >= 22 {
            let ext = unsafe { std::ptr::read_unaligned(ptr as *const WAVEFORMATEXTENSIBLE) };
            let sub_fmt = ext.SubFormat;
            is_float = sub_fmt == KSDATAFORMAT_SUBTYPE_IEEE_FLOAT;
            mask = ext.dwChannelMask;
        }
        Self {
            sample_rate: ex.nSamplesPerSec,
            channels: ex.nChannels,
            bits_per_sample: ex.wBitsPerSample,
            block_align: ex.nBlockAlign,
            is_float,
            channel_mask: mask,
        }
    }

    pub fn from_blob(blob: &[u8]) -> Option<Self> {
        if blob.len() < std::mem::size_of::<WAVEFORMATEX>() {
            return None;
        }
        let ex = unsafe { std::ptr::read_unaligned(blob.as_ptr() as *const WAVEFORMATEX) };
        if ex.wFormatTag == WAVE_FORMAT_EXTENSIBLE as u16
            && ex.cbSize >= 22
            && blob.len() < std::mem::size_of::<WAVEFORMATEXTENSIBLE>()
        {
            return None;
        }
        Some(unsafe { Self::from_ptr(blob.as_ptr() as *const WAVEFORMATEX) })
    }
}

impl fmt::Display for AudioFormat {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{} Hz, {} ch, {}-bit {}",
            self.sample_rate,
            self.channels,
            self.bits_per_sample,
            if self.is_float { "float" } else { "PCM" }
        )
    }
}

/// Undocumented Windows 7-11 PolicyConfig interface for switching the system default endpoint.
#[interface("f8679f50-850a-41cf-9c72-430f290290c8")]
pub unsafe trait IPolicyConfig: IUnknown {
    fn get_mix_format(&self, device_id: PCWSTR, format: *mut *mut std::ffi::c_void) -> HRESULT;
    fn get_device_format(&self, device_id: PCWSTR, default: i32, format: *mut *mut std::ffi::c_void) -> HRESULT;
    fn reset_device_format(&self, device_id: PCWSTR) -> HRESULT;
    fn set_device_format(&self, device_id: PCWSTR, endpoint_fmt: *const std::ffi::c_void, mix_fmt: *const std::ffi::c_void) -> HRESULT;
    fn get_processing_period(&self, device_id: PCWSTR, default: i32, def_period: *mut i64, min_period: *mut i64) -> HRESULT;
    fn set_processing_period(&self, device_id: PCWSTR, period: *const i64) -> HRESULT;
    fn get_share_mode(&self, device_id: PCWSTR, mode: *mut std::ffi::c_void) -> HRESULT;
    fn set_share_mode(&self, device_id: PCWSTR, mode: *const std::ffi::c_void) -> HRESULT;
    fn get_property_value(&self, device_id: PCWSTR, fx_store: i32, key: *const PROPERTYKEY, value: *mut std::ffi::c_void) -> HRESULT;
    fn set_property_value(&self, device_id: PCWSTR, fx_store: i32, key: *const PROPERTYKEY, value: *const std::ffi::c_void) -> HRESULT;
    pub fn set_default_endpoint(&self, device_id: PCWSTR, role: ERole) -> HRESULT;
    fn set_endpoint_visibility(&self, device_id: PCWSTR, visible: i32) -> HRESULT;
}

pub const CLSID_POLICY_CONFIG_CLIENT: GUID = GUID::from_u128(0x870af99c_171d_4f9e_af0d_e63df40c2bc9);

pub fn create_policy_config() -> Result<IPolicyConfig, AudioError> {
    ensure_com();
    unsafe { CoCreateInstance(&CLSID_POLICY_CONFIG_CLIENT, None, CLSCTX_ALL) }
        .map_err(|e| AudioError::from_win("CoCreateInstance(PolicyConfig)", e))
}

pub fn ensure_com() {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
    }
}

pub fn to_wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}
