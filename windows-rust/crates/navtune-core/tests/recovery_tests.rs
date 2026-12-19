use std::collections::HashMap;

use navtune_core::audio::AppVolume;
use navtune_core::model::{Recovery, SystemChanges};

#[test]
fn system_changes_round_trip_with_original_app_volumes() {
    let mut originals = HashMap::new();
    originals.insert(
        "chrome.exe".to_string(),
        AppVolume {
            muted: false,
            volume: 0.6,
        },
    );
    let changes = SystemChanges {
        owns_default: true,
        virtual_device_id: Some("{virtual}".to_string()),
        restore_device_id: Some("{speakers}".to_string()),
        touched_apps: vec!["chrome.exe".to_string(), "zalo.exe".to_string()],
        original_apps: originals,
    };
    let json = serde_json::to_string(&changes).unwrap();
    assert!(!json.contains("isEmpty"));
    let back: SystemChanges = serde_json::from_str(&json).unwrap();
    assert!(back.owns_default);
    assert_eq!(vec!["chrome.exe", "zalo.exe"], back.touched_apps);
    assert_eq!(
        AppVolume {
            muted: false,
            volume: 0.6
        },
        back.original_apps["chrome.exe"]
    );
}

#[test]
fn apps_go_back_to_how_they_were_found() {
    let mut originals = HashMap::new();
    originals.insert(
        "obs64.exe".to_string(),
        AppVolume {
            muted: true,
            volume: 0.4,
        },
    );
    let changes = SystemChanges {
        original_apps: originals,
        ..Default::default()
    };
    assert_eq!((true, 0.4), changes.original_of("obs64.exe"));
    assert_eq!((false, 1.0), changes.original_of("spotify.exe"));
}

#[test]
fn nothing_recorded_means_nothing_to_undo() {
    assert!(SystemChanges::default().is_empty());
    assert!(!SystemChanges {
        owns_default: true,
        ..Default::default()
    }
    .is_empty());
    assert!(!SystemChanges {
        touched_apps: vec!["chrome.exe".to_string()],
        ..Default::default()
    }
    .is_empty());
}

#[test]
fn releasing_without_recorded_device_clears_record() {
    let mut changes = SystemChanges {
        owns_default: true,
        virtual_device_id: None,
        ..Default::default()
    };
    assert!(Recovery::release_default(&mut changes, None));
    assert!(!changes.owns_default);
}
