//! A partition's own Properties window, for volumes in Linux's computer browser that have no
//! mounted folder to read: the partition's name, device, file system, mount point, capacity,
//! used and free space, and a usage bar, like the desktop's Computer Properties.

use arke_core::format::format_size;
use arke_core::net::Partition;
use gpui::{
    AnyElement, App, Bounds, ClickEvent, Context, FocusHandle, Focusable, KeyBinding, Render,
    SharedString, TitlebarOptions, Window, WindowBounds, WindowControlArea, WindowOptions, actions,
    div, prelude::*, px, relative, size, svg,
};
use rust_i18n::t;

use crate::a11y::A11yExt as _;
use crate::assets::Icon;
use crate::chrome::ChromeExt as _;
use crate::explorer::caption_buttons;
use crate::theme::{self, UiFont as _};

actions!(partition_props, [ClosePartitionProps]);

const CONTEXT: &str = "PartitionProps";
/// Window size; the content is one short card, so it does not need resizing to fit.
const WIDTH: f32 = 420.;
const HEIGHT: f32 = 408.;
/// Width of the labels in the rows.
const LABEL_W: gpui::Pixels = px(96.);

pub(crate) fn bind_keys(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("escape", ClosePartitionProps, Some(CONTEXT)),
        KeyBinding::new("ctrl-w", ClosePartitionProps, Some(CONTEXT)),
    ]);
}

/// Opens the window showing `partition`'s facts.
pub(crate) fn open(partition: Partition, cx: &mut App) {
    let label = arke_core::net::partition_display_label(&partition);
    let title = format!("{label} - {}", t!("menu.properties"));
    let display = cx
        .active_window()
        .and_then(|handle| {
            handle
                .update(cx, |_, window, cx| window.display(cx).map(|d| d.id()))
                .ok()
        })
        .flatten();
    let bounds = Bounds::centered(display, size(px(WIDTH), px(HEIGHT)), cx);
    let opened = cx.open_window(
        WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            display_id: display,
            titlebar: Some(TitlebarOptions {
                title: Some(title.into()),
                appears_transparent: true,
                ..Default::default()
            }),
            window_decorations: Some(crate::chrome::DECORATIONS),
            focus: true,
            app_id: crate::app_windows::window_app_id(),
            window_background: if theme::mica() {
                gpui::WindowBackgroundAppearance::MicaBackdrop
            } else {
                gpui::WindowBackgroundAppearance::Opaque
            },
            ..Default::default()
        },
        move |window, cx| {
            if let Some(hwnd) = crate::shell::window_ref(window) {
                crate::platform::sys::label_app_window(hwnd);
            }
            cx.new(|cx| PartitionProps::new(partition, window, cx))
        },
    );
    if let Err(err) = opened {
        log::error!("cannot open the partition properties window: {err:#}");
    }
}

struct PartitionProps {
    label: String,
    device: String,
    file_system: String,
    mount: Option<String>,
    total: u64,
    used: Option<u64>,
    free: Option<u64>,
    focus: FocusHandle,
}

impl PartitionProps {
    fn new(partition: Partition, window: &mut Window, cx: &mut Context<Self>) -> Self {
        crate::workspace::apply_theme(window, cx);
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        Self {
            label: arke_core::net::partition_display_label(&partition),
            device: partition.device,
            file_system: partition.fs_type,
            mount: partition.mount_point.map(|p| p.display().to_string()),
            total: partition.total,
            used: partition
                .free
                .map(|free| partition.total.saturating_sub(free)),
            free: partition.free,
            focus,
        }
    }

    fn title(&self) -> String {
        format!("{} - {}", self.label, t!("menu.properties"))
    }

    /// One row of the facts card: label on the left, its value after it.
    fn row(id: &'static str, label: SharedString, value: SharedString) -> AnyElement {
        let a11y = crate::a11y::active();
        let a11y_label = label.clone();
        div()
            .min_h(px(40.))
            .px(theme::s_16())
            .py(theme::s_8())
            .flex()
            .items_center()
            .gap(theme::s_16())
            .when(a11y, |d| {
                d.child(crate::a11y::label_scope(a11y_label.clone()))
            })
            .child(
                div()
                    .w(LABEL_W)
                    .flex_none()
                    .text_size(theme::fs_13())
                    .text_color(theme::text_muted())
                    .child(label),
            )
            .child(
                div()
                    .id(id)
                    .debug_selector(move || id.to_owned())
                    .a11y_row_text(value.clone())
                    .flex_1()
                    .min_w_0()
                    .text_size(theme::fs_13())
                    .text_color(theme::text())
                    .child(value),
            )
            .when(a11y, |d| d.child(crate::a11y::end_label_scope()))
            .into_any_element()
    }

    fn title_bar(&self, window: &Window) -> AnyElement {
        div()
            .flex_none()
            .h(px(44.))
            .flex()
            .items_center()
            .child(
                div()
                    .id("partition-props-titlebar")
                    .caption_area(WindowControlArea::Drag)
                    .flex_1()
                    .h_full()
                    .px(theme::s_16())
                    .flex()
                    .items_center()
                    .gap(theme::s_8())
                    .child(
                        svg()
                            .path(Icon::Info.path())
                            .size(theme::icon())
                            .flex_none()
                            .text_color(theme::text_muted()),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_size(theme::fs_13())
                            .text_color(theme::text_muted())
                            .child(self.title()),
                    ),
            )
            .child(div().pr(theme::s_8()).child(caption_buttons(window)))
            .into_any_element()
    }

    /// The capacity line: a rounded track with the used part filled, like the desktop's
    /// Computer Properties, or a note when the volume isn't mounted and its space is unknown.
    fn capacity_bar(&self) -> AnyElement {
        let (Some(used), Some(_)) = (self.used, self.free) else {
            return div()
                .id("partition-props-unknown")
                .debug_selector(|| "partition-props-unknown".to_owned())
                .text_size(theme::fs_12())
                .text_color(theme::text_muted())
                .child(t!("partition.not_mounted").into_owned())
                .into_any_element();
        };
        let fraction = if self.total > 0 {
            (used as f32 / self.total as f32).clamp(0., 1.)
        } else {
            0.
        };
        let percent = format!("{:.0}%", fraction * 100.);
        div()
            .id("partition-props-capacity")
            .debug_selector(|| "partition-props-capacity".to_owned())
            .w_full()
            .flex()
            .flex_col()
            .gap(theme::s_8())
            .child(
                div()
                    .h(px(14.))
                    .w_full()
                    .rounded(theme::R_FULL)
                    .bg(theme::wash_strong())
                    .overflow_hidden()
                    .child(
                        div()
                            .id("partition-props-used")
                            .debug_selector(|| "partition-props-used".to_owned())
                            .h_full()
                            .w(relative(fraction))
                            .rounded(theme::R_FULL)
                            .bg(theme::signal()),
                    ),
            )
            .child(
                div()
                    .flex()
                    .justify_between()
                    .text_size(theme::fs_12())
                    .text_color(theme::text_muted())
                    .child(format!(
                        "{} / {}",
                        format_size(used),
                        format_size(self.total)
                    ))
                    .child(percent),
            )
            .into_any_element()
    }
}

impl Focusable for PartitionProps {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for PartitionProps {
    #[expect(
        clippy::too_many_lines,
        reason = "one short page: the facts card, the capacity bar and the footer"
    )]
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let unknown = SharedString::from("—");
        let mount = self.mount.clone().map_or_else(
            || t!("partition.not_mounted").into_owned().into(),
            SharedString::from,
        );
        let used = self.used.map_or_else(
            || unknown.clone(),
            |used| SharedString::from(format_size(used)),
        );
        let free = self.free.map_or_else(
            || unknown.clone(),
            |free| SharedString::from(format_size(free)),
        );
        let rows: [(&'static str, SharedString, SharedString); 7] = [
            (
                "partition-props-name",
                t!("partition.name").into_owned().into(),
                SharedString::from(self.label.clone()),
            ),
            (
                "partition-props-device",
                t!("partition.device").into_owned().into(),
                SharedString::from(self.device.clone()),
            ),
            (
                "partition-props-fs",
                t!("props.file_system").into_owned().into(),
                if self.file_system.is_empty() {
                    unknown
                } else {
                    SharedString::from(self.file_system.clone())
                },
            ),
            (
                "partition-props-mount",
                t!("partition.mount_point").into_owned().into(),
                mount,
            ),
            (
                "partition-props-total",
                t!("props.capacity").into_owned().into(),
                SharedString::from(format_size(self.total)),
            ),
            (
                "partition-props-used-row",
                t!("partition.used_space").into_owned().into(),
                used,
            ),
            (
                "partition-props-free",
                t!("partition.remaining").into_owned().into(),
                free,
            ),
        ];
        let card = div()
            .flex()
            .flex_col()
            .rounded(theme::r_8())
            .bg(theme::card())
            .border_1()
            .border_color(theme::line())
            .overflow_hidden()
            .children(
                rows.into_iter()
                    .enumerate()
                    .map(|(ix, (id, label, value))| {
                        div()
                            .when(ix > 0, |d| d.border_t_1().border_color(theme::line()))
                            .child(Self::row(id, label, value))
                    }),
            );
        let content = div()
            .flex()
            .flex_col()
            .gap(theme::s_12())
            .child(card)
            .child(self.capacity_bar());
        let body = div()
            .id("partition-props-scroll")
            .size_full()
            .overflow_y_scroll()
            .p(theme::s_16())
            .child(content);
        let footer = div()
            .flex_none()
            .px(theme::s_16())
            .py(theme::s_12())
            .flex()
            .justify_end()
            .child(
                crate::components::Button::new(
                    "partition-props-close",
                    t!("props.close").into_owned(),
                )
                .in_row()
                .key_stop()
                .on_click(cx.listener(
                    |_, _: &ClickEvent, window, _: &mut Context<Self>| window.remove_window(),
                )),
            );
        div()
            .id("partition-props")
            .a11y_lazy(gpui::Role::Dialog, || self.title())
            .key_context(CONTEXT)
            .track_focus(&self.focus)
            .on_action(cx.listener(
                |_, _: &ClosePartitionProps, window, _: &mut Context<Self>| {
                    window.remove_window();
                },
            ))
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .bg(theme::frame())
            .ui_font()
            .text_size(theme::fs_13())
            .text_color(theme::text())
            .child(self.title_bar(window))
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .mx(theme::s_8())
                    .rounded(theme::r_12())
                    .bg(theme::paper())
                    .overflow_hidden()
                    .child(body),
            )
            .child(footer)
            .children(crate::chrome::resize_frame(window))
    }
}
