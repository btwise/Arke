//! The hover details card's settings: the master switch and the optional fields.

use super::*;
use crate::explorer::hover_info::{self, Field};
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

/// The card is built on the UI thread (its tooltip builder runs in prepaint/mouse move). It must
/// read the item's extra details through the UI-thread-safe path, not the background-thread-only
/// `Shell::file_details`, which asserts on the UI thread on Windows and in the test shell.
#[gpui::test]
fn card_builds_on_the_ui_thread(cx: &mut TestAppContext) {
    let fs = FakeFs::new();
    let dir = Path::new(r"C:\h");
    fs.insert_dir(dir, vec![file("a.txt", 12)]);
    let shell = Arc::new(FakeShell::default());
    apply_to_fake_fs(&fs, &shell);
    let (view, cx) = setup(cx, fs, shell, r"C:\h");
    wait_until(cx, &view, "load", loaded(r"C:\h"));

    // Build the tooltip on the UI thread; `FakeShell::file_details_ui` supplies accessed and
    // size on disk without the background-thread assertion.
    let build = view.update(cx, |_, cx| hover_info::tooltip(0, cx));
    cx.update(|window, cx| {
        let _ = build(window, cx);
    });
}
