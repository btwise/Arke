//! The details card shown when the pointer rests on a file or folder.
//!
//! The card is a GPUI tooltip: it lays out at its minimum size, flips at the window edge and needs
//! no hover state of its own. Only the fields the user picked are built, so the card grows with
//! its content.

use std::borrow::Cow;

use arke_core::format as fmt;
use gpui::{AnyView, App, Context, SharedString, Window, div, prelude::*};
use rust_i18n::t;

use super::Explorer;
use super::sizes::FolderSize;
use crate::settings::Settings;
use crate::theme::{self, UiFont as _};

/// An extra field of the hover card. The name, type, size and modification time are always there;
/// these are the details the user can switch on in Settings.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Field {
    /// Creation and access times.
    Times,
    /// Bytes actually taken on disk.
    Disk,
    /// The item's full path.
    Path,
    /// Windows attributes or Unix permissions.
    Platform,
    /// A program's version resource, where the platform has one.
    Version,
}

impl Field {
    /// All the optional fields, in settings and card order.
    pub(crate) const ALL: [Field; 5] = [
        Field::Times,
        Field::Disk,
        Field::Path,
        Field::Platform,
        Field::Version,
    ];

    /// The chip text in Settings, also used as the card's row label.
    pub(crate) fn label(self) -> Cow<'static, str> {
        match self {
            Self::Times => t!("settings.hover_field_times"),
            Self::Disk => t!("settings.hover_field_disk"),
            Self::Path => t!("settings.hover_field_path"),
            Self::Platform => t!("settings.hover_field_platform"),
            Self::Version => t!("settings.hover_field_version"),
        }
    }

    /// Whether this field is currently switched on.
    pub(crate) fn enabled(self, s: &Settings) -> bool {
        match self {
            Self::Times => s.hover_info_times,
            Self::Disk => s.hover_info_disk,
            Self::Path => s.hover_info_path,
            Self::Platform => s.hover_info_platform,
            Self::Version => s.hover_info_version,
        }
    }

    /// Flip this field's switch.
    pub(crate) fn toggle(self, s: &mut Settings) {
        let on = match self {
            Self::Times => &mut s.hover_info_times,
            Self::Disk => &mut s.hover_info_disk,
            Self::Path => &mut s.hover_info_path,
            Self::Platform => &mut s.hover_info_platform,
            Self::Version => &mut s.hover_info_version,
        };
        *on = !*on;
    }

    /// Labels the field holds, for the settings search and its reset button.
    pub(crate) fn words(s: &Settings) -> Cow<'static, str> {
        let mut names: Vec<String> = Self::ALL
            .into_iter()
            .filter(|f| f.enabled(s))
            .map(|f| f.label().into_owned())
            .collect();
        names.sort();
        Cow::Owned(names.join(", "))
    }
}

/// The card itself: a strong name line, the type, and one row per chosen detail.
pub(crate) struct HoverInfoCard {
    name: SharedString,
    kind: SharedString,
    rows: Vec<(Cow<'static, str>, SharedString, bool)>,
    /// Background opacity, 0.6 to 1: the list behind shows through a lighter card.
    opacity: f32,
}

/// Builds the tooltip for item `ix`. The closure reads the list when the pointer actually rests,
/// so a folder that finished loading or had its size worked out meanwhile is up to date.
pub(crate) fn tooltip(
    ix: usize,
    cx: &mut Context<Explorer>,
) -> impl Fn(&mut Window, &mut App) -> AnyView + use<> {
    let source = cx.entity().downgrade();
    move |_, cx| {
        let Some(explorer) = source.upgrade() else {
            return cx.new(|_| HoverInfoCard::empty()).into();
        };
        let explorer = explorer.read(cx);
        let Some(entry) = explorer.view().and_then(|v| v.get(ix).cloned()) else {
            return cx.new(|_| HoverInfoCard::empty()).into();
        };
        let settings = cx
            .try_global::<crate::settings::GlobalSettings>()
            .map(|g| g.0.read(cx).settings.clone())
            .unwrap_or_default();
        let shell = explorer.services.shell.as_ref();
        let path = explorer
            .model
            .as_ref()
            .map(|m| m.path.join(entry.name.as_ref()));
        let details = path.as_ref().map(|p| shell.file_details_ui(p));

        let mut rows: Vec<(Cow<'static, str>, SharedString, bool)> = Vec::new();
        let time = |at: Option<std::time::SystemTime>| {
            at.map_or_else(|| "—".to_owned(), |t| shell.format_time_long(t))
        };

        let size = if entry.is_dir_like() {
            match explorer.folder_size(&entry.name) {
                FolderSize::Known { bytes, .. } => fmt::format_size(bytes),
                FolderSize::Computing => "…".to_owned(),
                FolderSize::Unknown => "—".to_owned(),
            }
        } else {
            fmt::format_size(entry.size)
        };
        rows.push((t!("col.size"), size.into(), false));
        rows.push((t!("col.modified"), time(entry.modified).into(), false));

        if Field::Times.enabled(&settings) {
            rows.push((t!("col.created"), time(entry.created).into(), false));
            if let Some(accessed) = details.as_ref().and_then(|d| d.accessed) {
                rows.push((t!("props.accessed"), time(Some(accessed)).into(), false));
            }
        }
        if Field::Disk.enabled(&settings)
            && let Some(bytes) = details.as_ref().and_then(|d| d.size_on_disk)
        {
            rows.push((
                t!("props.size_on_disk"),
                fmt::format_size(bytes).into(),
                false,
            ));
        }
        if Field::Path.enabled(&settings)
            && let Some(path) = &path
        {
            rows.push((
                t!("col.location"),
                path.to_string_lossy().into_owned().into(),
                false,
            ));
        }
        if Field::Platform.enabled(&settings) {
            let shown = entry.attributes_shown();
            if !shown.is_empty() {
                rows.push((
                    Field::Platform.label(),
                    shown.to_owned().into(),
                    cfg!(not(windows)),
                ));
            }
        }
        #[cfg(windows)]
        if Field::Version.enabled(&settings)
            && !entry.is_dir_like()
            && let Some(path) = &path
            && let Some(version) = arke_indexd::client::product_version(path)
        {
            rows.push((Field::Version.label(), version.into(), false));
        }

        cx.new(|_| HoverInfoCard {
            name: SharedString::from(entry.name.to_string()),
            kind: SharedString::from(fmt::type_label(&entry)),
            rows,
            opacity: f32::from(settings.hover_info_opacity.clamp(60, 100)) / 100.,
        })
        .into()
    }
}

impl HoverInfoCard {
    /// An empty card for the moment a tooltip is asked for but the list has already moved on.
    fn empty() -> Self {
        Self {
            name: SharedString::default(),
            kind: SharedString::default(),
            rows: Vec::new(),
            opacity: 1.,
        }
    }
}

impl Render for HoverInfoCard {
    fn render(&mut self, window: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        if crate::workspace::tooltips_hidden(window) {
            return div().into_any_element();
        }
        let card = div()
            .debug_selector(|| "hover-info-card".to_owned())
            .w(theme::tooltip_max_w())
            .p(theme::s_8())
            .rounded(theme::r_12())
            .bg(gpui::Rgba {
                a: self.opacity,
                ..theme::overlay()
            })
            .border_1()
            .border_color(theme::line())
            .shadow(theme::elev_float())
            .ui_font()
            .text_size(theme::fs_12())
            .text_color(theme::text())
            .child(
                div()
                    .text_size(theme::fs_14())
                    .font_weight(theme::FW_STRONG)
                    .child(self.name.clone()),
            )
            .child(
                div()
                    .mt(theme::s_4())
                    .text_color(theme::text_subtle_raised())
                    .child(self.kind.clone()),
            )
            .child(
                div()
                    .mt(theme::s_6())
                    .pt(theme::s_6())
                    .border_t_1()
                    .border_color(theme::line())
                    .children(self.rows.iter().map(|(label, value, mono)| {
                        div()
                            .flex()
                            .gap(theme::s_6())
                            .mb(theme::s_4())
                            .child(
                                div()
                                    .w(theme::scaled_px(90.))
                                    .flex_shrink(0.)
                                    .text_color(theme::text_subtle_raised())
                                    .child(label.clone()),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .when(*mono, |d| d.font_family(theme::mono_font()))
                                    .child(value.clone()),
                            )
                    })),
            );
        if !crate::motion::enabled() {
            return card.into_any_element();
        }
        gpui::AnimationExt::with_animation(
            card,
            "hover-card-in",
            crate::motion::menu_enter(),
            crate::motion::fade_in,
        )
        .into_any_element()
    }
}
