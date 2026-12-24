//! Numbers and names as the interface shows them.

use navtune_core::audio::{AudioDevice, DeviceTransport};
use navtune_core::model::tr;

/// The nearest multiple of `step` within the range.
pub fn snap(value: f32, step: f32, min: f32, max: f32) -> f32 {
    let value = ((value / step).round() * step).clamp(min, max);
    if value == 0.0 { 0.0 } else { value } // no "-0"
}

fn without_negative_zero(value: f32) -> f32 {
    if value.abs() < 0.05 { 0.0 } else { value }
}

pub fn decibels(value: f32) -> String {
    format!("{:+.1} dB", without_negative_zero(value))
}

pub fn signed(value: f32) -> String {
    format!("{:+.1}", without_negative_zero(value))
}

pub fn percent(value: f32) -> String {
    format!("{:.0}%", value * 100.0)
}

/// "250" or "4k", for places too narrow for a unit.
pub fn short_frequency(hertz: f64) -> String {
    if hertz < 1000.0 {
        format!("{hertz:.0}")
    } else if hertz >= 10000.0 || (hertz / 1000.0).fract() < 0.05 {
        format!("{:.0}k", (hertz / 1000.0).floor())
    } else {
        format!("{:.1}k", hertz / 1000.0)
    }
}

pub fn frequency(hertz: f64) -> String {
    if hertz >= 10000.0 {
        format!("{:.1} kHz", hertz / 1000.0)
    } else if hertz >= 1000.0 {
        format!("{:.2} kHz", hertz / 1000.0)
    } else {
        format!("{hertz:.0} Hz")
    }
}

pub fn connection(device: Option<&AudioDevice>) -> &'static str {
    match device.map(|d| d.transport) {
        None => "—",
        Some(DeviceTransport::BuiltIn) => tr("Loa / jack của máy", "Built-in"),
        Some(DeviceTransport::Bluetooth) => "Bluetooth",
        Some(DeviceTransport::Usb) => "USB",
        Some(DeviceTransport::Hdmi) => "HDMI",
        Some(DeviceTransport::DisplayPort) => "DisplayPort",
        Some(DeviceTransport::AirPlay) => "AirPlay",
        Some(DeviceTransport::Thunderbolt) => "Thunderbolt",
        Some(DeviceTransport::Virtual) => tr("Thiết bị ảo", "Virtual"),
        Some(DeviceTransport::Aggregate) => tr("Thiết bị gộp", "Aggregate"),
        Some(DeviceTransport::Other) => tr("Khác", "Other"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_read_well() {
        assert_eq!(decibels(-0.01), "+0.0 dB");
        assert_eq!(decibels(2.5), "+2.5 dB");
        assert_eq!(signed(-12.0), "-12.0");
        assert_eq!(percent(0.35), "35%");
        assert_eq!(snap(2.74, 0.5, -12.0, 12.0), 2.5);
        assert_eq!(snap(99.0, 0.5, -12.0, 12.0), 12.0);
        assert!(snap(-0.1, 0.5, -12.0, 12.0).is_sign_positive());
    }

    #[test]
    fn frequencies_read_well() {
        let short: Vec<String> =
            [32.0, 250.0, 1000.0, 2500.0, 16000.0].iter().map(|f| short_frequency(*f)).collect();
        assert_eq!(short, ["32", "250", "1k", "2.5k", "16k"]);
        assert_eq!(frequency(440.0), "440 Hz");
        assert_eq!(frequency(2500.0), "2.50 kHz");
        assert_eq!(frequency(12345.0), "12.3 kHz");
    }
}
