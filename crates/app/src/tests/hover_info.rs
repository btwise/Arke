//! The hover details card's settings: the master switch and the optional fields.

use crate::explorer::hover_info::Field;
use crate::settings::Settings;

/// The card is off until asked for; once on, the usual details are all present.
#[test]
fn hover_info_defaults() {
    let s = Settings::default();
    assert!(
        !s.hover_info,
        "the card must not surprise anyone by default"
    );
    for field in Field::ALL {
        assert!(
            field.enabled(&s),
            "{field:?} is on when the card is enabled"
        );
    }
    assert_eq!(s.hover_info_opacity, 90, "a slightly see-through card");
}

/// All the switches survive a save, and an old file without them gets the defaults.
#[test]
fn hover_fields_persist() {
    let mut s = Settings {
        hover_info: true,
        hover_info_opacity: 75,
        ..Settings::default()
    };
    Field::Disk.toggle(&mut s);
    Field::Version.toggle(&mut s);
    let json = serde_json::to_string(&s).unwrap();
    let back: Settings = serde_json::from_str(&json).unwrap();
    assert!(back.hover_info);
    assert_eq!(back.hover_info_opacity, 75);
    assert!(!Field::Disk.enabled(&back));
    assert!(!Field::Version.enabled(&back));
    assert!(Field::Times.enabled(&back));

    let old: Settings = serde_json::from_str(r#"{"show_hidden":true}"#).unwrap();
    assert!(!old.hover_info);
    assert_eq!(old.hover_info_opacity, 90);
    for field in Field::ALL {
        assert!(field.enabled(&old));
    }
}
