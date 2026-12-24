//! Small safe layer over the Core Audio HAL property API.

use std::fmt;
use std::mem::size_of;
use std::ptr::{self, NonNull};

use block2::RcBlock;
use dispatch2::DispatchQueue;
use objc2_core_audio::{
    AudioObjectAddPropertyListenerBlock, AudioObjectGetPropertyData, AudioObjectGetPropertyDataSize,
    AudioObjectID, AudioObjectPropertyAddress, AudioObjectPropertyScope, AudioObjectPropertySelector,
    AudioObjectRemovePropertyListenerBlock, AudioObjectSetPropertyData, CATapDescription,
    kAudioHardwarePropertyTranslatePIDToProcessObject, kAudioObjectPropertyElementMain,
    kAudioObjectPropertyScopeGlobal, kAudioObjectSystemObject, kAudioObjectUnknown, kAudioTapPropertyDescription,
};
use objc2_core_foundation::{CFRetained, CFString};

use crate::model::l10n::L10n;

pub type ObjectId = AudioObjectID;
pub const UNKNOWN: ObjectId = kAudioObjectUnknown;
pub const SYSTEM: ObjectId = kAudioObjectSystemObject as ObjectId;
pub const GLOBAL: AudioObjectPropertyScope = kAudioObjectPropertyScopeGlobal;

/// A failed Core Audio call. `action` is what NavTune was doing, in Vietnamese and English.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AudioError {
    pub action: (&'static str, &'static str),
    pub status: i32,
}

impl fmt::Display for AudioError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let code = status_text(self.status);
        if L10n::is_vietnamese() {
            write!(f, "{} thất bại (mã {code})", self.action.0)
        } else {
            write!(f, "{} failed (code {code})", self.action.1)
        }
    }
}

impl std::error::Error for AudioError {}

/// Most HAL errors are four-character codes ('!dev', 'nope'…), which are easier to look up than the number.
fn status_text(status: i32) -> String {
    let bytes = (status as u32).to_be_bytes();
    if bytes.iter().all(|b| (0x20..0x7f).contains(b)) {
        format!("'{}'", bytes.iter().map(|&b| b as char).collect::<String>())
    } else {
        status.to_string()
    }
}

pub fn check(status: i32, action: (&'static str, &'static str)) -> Result<(), AudioError> {
    if status == 0 { Ok(()) } else { Err(AudioError { action, status }) }
}

/// Plain values the HAL returns by copy.
pub trait PropertyValue: Copy + Default {}
impl PropertyValue for u32 {}
impl PropertyValue for i32 {}
impl PropertyValue for f64 {}

fn address(selector: AudioObjectPropertySelector, scope: AudioObjectPropertyScope) -> AudioObjectPropertyAddress {
    AudioObjectPropertyAddress { mSelector: selector, mScope: scope, mElement: kAudioObjectPropertyElementMain }
}

pub fn read<T: PropertyValue>(
    id: ObjectId,
    selector: AudioObjectPropertySelector,
    scope: AudioObjectPropertyScope,
) -> Option<T> {
    let addr = address(selector, scope);
    let mut size = size_of::<T>() as u32;
    let mut value = T::default();
    // SAFETY: `value` is a plain value with room for `size` bytes, and the HAL writes at most `size` bytes.
    let status = unsafe {
        AudioObjectGetPropertyData(
            id,
            NonNull::from(&addr),
            0,
            ptr::null(),
            NonNull::from(&mut size),
            NonNull::from(&mut value).cast(),
        )
    };
    (status == 0 && size as usize == size_of::<T>()).then_some(value)
}

pub fn write<T: PropertyValue>(
    id: ObjectId,
    selector: AudioObjectPropertySelector,
    scope: AudioObjectPropertyScope,
    value: T,
) -> i32 {
    let addr = address(selector, scope);
    // SAFETY: the HAL reads `size_of::<T>()` bytes from a live value.
    unsafe {
        AudioObjectSetPropertyData(
            id,
            NonNull::from(&addr),
            0,
            ptr::null(),
            size_of::<T>() as u32,
            NonNull::from(&value).cast(),
        )
    }
}

/// Reads a CFString property. The caller owns the returned reference, per the HAL's documentation.
pub fn read_string(id: ObjectId, selector: AudioObjectPropertySelector) -> Option<String> {
    let addr = address(selector, GLOBAL);
    let mut size = size_of::<*mut CFString>() as u32;
    let mut value: *mut CFString = ptr::null_mut();
    // SAFETY: string properties store one retained CFStringRef into `value`.
    let status = unsafe {
        AudioObjectGetPropertyData(
            id,
            NonNull::from(&addr),
            0,
            ptr::null(),
            NonNull::from(&mut size),
            NonNull::from(&mut value).cast(),
        )
    };
    if status != 0 {
        return None;
    }
    // SAFETY: ownership of a non-null result is transferred to us.
    NonNull::new(value).map(|p| unsafe { CFRetained::from_raw(p) }.to_string())
}

pub fn read_ids(id: ObjectId, selector: AudioObjectPropertySelector, scope: AudioObjectPropertyScope) -> Vec<ObjectId> {
    let addr = address(selector, scope);
    let mut size = 0u32;
    // SAFETY: only the size is written.
    let status = unsafe {
        AudioObjectGetPropertyDataSize(id, NonNull::from(&addr), 0, ptr::null(), NonNull::from(&mut size))
    };
    if status != 0 || size == 0 {
        return Vec::new();
    }
    let mut ids = vec![UNKNOWN; size as usize / size_of::<ObjectId>()];
    let Some(data) = NonNull::new(ids.as_mut_ptr()) else { return Vec::new() };
    // SAFETY: `ids` has room for `size` bytes; `size` is updated to what was actually written.
    let status = unsafe {
        AudioObjectGetPropertyData(id, NonNull::from(&addr), 0, ptr::null(), NonNull::from(&mut size), data.cast())
    };
    if status != 0 {
        return Vec::new();
    }
    ids.truncate(size as usize / size_of::<ObjectId>());
    ids
}

/// The audio object of a process.
pub fn process_object(pid: i32) -> Option<ObjectId> {
    let addr = address(kAudioHardwarePropertyTranslatePIDToProcessObject, GLOBAL);
    let mut size = size_of::<ObjectId>() as u32;
    let mut id = UNKNOWN;
    // SAFETY: the qualifier is the pid, the result one object id.
    let status = unsafe {
        AudioObjectGetPropertyData(
            SYSTEM,
            NonNull::from(&addr),
            size_of::<i32>() as u32,
            (&raw const pid).cast(),
            NonNull::from(&mut size),
            NonNull::from(&mut id).cast(),
        )
    };
    (status == 0 && id != UNKNOWN).then_some(id)
}

/// Changes a live tap. The property holds a reference to the description object.
pub fn set_tap_description(tap: ObjectId, description: &CATapDescription) -> i32 {
    let addr = address(kAudioTapPropertyDescription, GLOBAL);
    let reference: *const CATapDescription = description;
    // SAFETY: the HAL reads one object pointer and retains what it needs.
    unsafe {
        AudioObjectSetPropertyData(
            tap,
            NonNull::from(&addr),
            0,
            ptr::null(),
            size_of::<*const CATapDescription>() as u32,
            NonNull::from(&reference).cast(),
        )
    }
}

type ListenerBlock = dyn Fn(u32, NonNull<AudioObjectPropertyAddress>);

/// Calls a handler on the main thread whenever a property changes, until dropped.
pub struct PropertyListener {
    id: ObjectId,
    address: AudioObjectPropertyAddress,
    block: RcBlock<ListenerBlock>,
}

impl PropertyListener {
    pub fn new(
        id: ObjectId,
        selector: AudioObjectPropertySelector,
        scope: AudioObjectPropertyScope,
        handler: impl Fn() + 'static,
    ) -> Option<Self> {
        let address = address(selector, scope);
        let block: RcBlock<ListenerBlock> = RcBlock::new(move |_count: u32, _addresses| handler());
        // SAFETY: the block stays alive until it is removed in `drop`, and only runs on the main queue.
        let status = unsafe {
            AudioObjectAddPropertyListenerBlock(
                id,
                NonNull::from(&address),
                Some(DispatchQueue::main()),
                RcBlock::as_ptr(&block),
            )
        };
        (status == 0).then_some(Self { id, address, block })
    }
}

impl Drop for PropertyListener {
    fn drop(&mut self) {
        // SAFETY: same object, address, queue and block as when it was added.
        unsafe {
            AudioObjectRemovePropertyListenerBlock(
                self.id,
                NonNull::from(&self.address),
                Some(DispatchQueue::main()),
                RcBlock::as_ptr(&self.block),
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn four_character_codes_are_readable() {
        assert_eq!(status_text(i32::from_be_bytes(*b"nope")), "'nope'");
        assert_eq!(status_text(-50), "-50");
    }
}
