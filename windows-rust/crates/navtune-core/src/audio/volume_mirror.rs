use std::sync::Arc;
use windows::core::{implement, GUID, PCWSTR};
use windows::Win32::Media::Audio::Endpoints::{
    IAudioEndpointVolume, IAudioEndpointVolumeCallback, IAudioEndpointVolumeCallback_Impl,
};
use windows::Win32::Media::Audio::AUDIO_VOLUME_NOTIFICATION_DATA;
use windows::Win32::System::Com::CLSCTX_ALL;

use crate::audio::com_audio::to_wide;
use crate::audio::devices::AudioDevices;

const MIRROR_CONTEXT: GUID = GUID::from_u128(0x6e0b7c43_2f7b_4f0e_9a51_6e61766e7475);

#[implement(IAudioEndpointVolumeCallback)]
struct VolumeCallback {
    on_changed: Arc<dyn Fn() + Send + Sync>,
}

impl IAudioEndpointVolumeCallback_Impl for VolumeCallback_Impl {
    fn OnNotify(&self, pnotify: *mut AUDIO_VOLUME_NOTIFICATION_DATA) -> windows::core::Result<()> {
        if !pnotify.is_null() {
            let ctx = unsafe { (*pnotify).guidEventContext };
            if ctx == MIRROR_CONTEXT {
                return Ok(());
            }
        }
        (self.on_changed)();
        Ok(())
    }
}

/// Synchronizes volume and mute bidirectionally between virtual device and real output device.
pub struct VolumeMirror {
    virtual_vol: Option<IAudioEndpointVolume>,
    output_vol: Option<IAudioEndpointVolume>,
    virtual_cb: Option<IAudioEndpointVolumeCallback>,
    output_cb: Option<IAudioEndpointVolumeCallback>,
    is_mirroring: bool,
}

impl VolumeMirror {
    pub fn new(
        virtual_device_id: &str,
        output_device_id: &str,
        post: Arc<dyn Fn(Box<dyn FnOnce() + Send>) + Send + Sync>,
    ) -> Self {
        let v_vol = open_volume(virtual_device_id);
        let o_vol = open_volume(output_device_id);
        let (Some(v), Some(o)) = (v_vol, o_vol) else {
            return Self {
                virtual_vol: None,
                output_vol: None,
                virtual_cb: None,
                output_cb: None,
                is_mirroring: false,
            };
        };

        let support = unsafe { v.QueryHardwareSupport() }.unwrap_or(0);
        let is_mirroring = (support & 1) != 0;
        if !is_mirroring {
            return Self {
                virtual_vol: Some(v),
                output_vol: Some(o),
                virtual_cb: None,
                output_cb: None,
                is_mirroring: false,
            };
        }

        copy_volume(&o, &v);

        let v_id = virtual_device_id.to_string();
        let o_id = output_device_id.to_string();
        let post1 = post.clone();
        let v_id1 = v_id.clone();
        let o_id1 = o_id.clone();
        let v_cb: IAudioEndpointVolumeCallback = VolumeCallback {
            on_changed: Arc::new(move || {
                let vid = v_id1.clone();
                let oid = o_id1.clone();
                post1(Box::new(move || {
                    if let (Some(vv), Some(oo)) = (open_volume(&vid), open_volume(&oid)) {
                        copy_volume(&vv, &oo);
                    }
                }));
            }),
        }
        .into();

        let post2 = post;
        let o_cb: IAudioEndpointVolumeCallback = VolumeCallback {
            on_changed: Arc::new(move || {
                let vid = v_id.clone();
                let oid = o_id.clone();
                post2(Box::new(move || {
                    if let (Some(vv), Some(oo)) = (open_volume(&vid), open_volume(&oid)) {
                        copy_volume(&oo, &vv);
                    }
                }));
            }),
        }
        .into();

        unsafe {
            let _ = v.RegisterControlChangeNotify(&v_cb);
            let _ = o.RegisterControlChangeNotify(&o_cb);
        }

        Self {
            virtual_vol: Some(v),
            output_vol: Some(o),
            virtual_cb: Some(v_cb),
            output_cb: Some(o_cb),
            is_mirroring: true,
        }
    }

    pub fn is_mirroring(&self) -> bool {
        self.is_mirroring
    }
}

impl Drop for VolumeMirror {
    fn drop(&mut self) {
        if let (Some(v), Some(cb)) = (&self.virtual_vol, &self.virtual_cb) {
            unsafe {
                let _ = v.UnregisterControlChangeNotify(cb);
            }
        }
        if let (Some(o), Some(cb)) = (&self.output_vol, &self.output_cb) {
            unsafe {
                let _ = o.UnregisterControlChangeNotify(cb);
            }
        }
    }
}

fn open_volume(device_id: &str) -> Option<IAudioEndpointVolume> {
    let enumerator = AudioDevices::create_enumerator().ok()?;
    let wide = to_wide(device_id);
    let device = unsafe { enumerator.GetDevice(PCWSTR(wide.as_ptr())) }.ok()?;
    unsafe { device.Activate::<IAudioEndpointVolume>(CLSCTX_ALL, None) }.ok()
}

fn copy_volume(from: &IAudioEndpointVolume, to: &IAudioEndpointVolume) {
    unsafe {
        if let (Ok(level), Ok(current)) = (
            from.GetMasterVolumeLevelScalar(),
            to.GetMasterVolumeLevelScalar(),
        ) {
            if (current - level).abs() > 0.001 {
                let _ = to.SetMasterVolumeLevelScalar(level, &MIRROR_CONTEXT);
            }
        }
        if let (Ok(muted), Ok(current_mute)) = (from.GetMute(), to.GetMute()) {
            if muted != current_mute {
                let _ = to.SetMute(muted.as_bool(), &MIRROR_CONTEXT);
            }
        }
    }
}
