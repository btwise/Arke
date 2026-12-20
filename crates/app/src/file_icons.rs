//! File type icons on screen: pictures drawn once for each look and size and kept.
//!
//! On Windows and macOS they are the pictures of [`crate::file_art`], drawn at exactly the pixels
//! they take on the display (GPUI's own SVG images are drawn bigger and shrunk), so the small
//! form's edges stay on whole pixels at 100%. Drawing one takes a fraction of a millisecond and a
//! screen of files needs only a few, so it is done when first shown, as GPUI does for every other
//! icon.
//!
//! On Linux the file manager uses the distribution's icon theme instead: every type's MIME icon,
//! as the desktop's own file manager draws it ([`theme_icon`]), so the files look the way the
//! distribution's desktop looks.

use std::collections::HashMap;
use std::sync::Arc;

use gpui::{AnyElement, App, Global, Pixels, RenderImage, Window, img, prelude::*};

#[cfg(not(target_os = "linux"))]
use crate::theme;
use arke_core::file_look::Look;
#[cfg(not(target_os = "linux"))]
use gpui::{SvgSize, size};

/// Drawn icons kept; past it (sizing the icons view with the slider makes many) they are drawn
/// again as needed.
const KEPT: usize = 256;

/// Icons drawn up to this size (at 100% interface scale) take the small form.
#[cfg(not(target_os = "linux"))]
const SMALL_UP_TO: f32 = 24.;

// --- Windows and macOS: Arke's own drawings ---

/// A look, small or large, and the side in pixels it was drawn at.
#[cfg(not(target_os = "linux"))]
type Key = (Look, bool, i32);

#[cfg(not(target_os = "linux"))]
#[derive(Default)]
struct Drawn(HashMap<Key, Arc<RenderImage>>);

#[cfg(not(target_os = "linux"))]
impl Global for Drawn {}

/// The icon of `look`, `side` wide.
#[cfg(not(target_os = "linux"))]
pub(crate) fn icon(look: Look, side: Pixels) -> AnyElement {
    let small = side <= theme::scaled_px(SMALL_UP_TO);
    img(move |window: &mut Window, cx: &mut App| {
        let px = (f32::from(side) * window.scale_factor()).round().max(1.) as i32;
        drawn((look, small, px), window, cx).map(Ok)
    })
    .size(side)
    .flex_none()
    .into_any_element()
}

#[cfg(not(target_os = "linux"))]
fn drawn(key: Key, window: &mut Window, cx: &mut App) -> Option<Arc<RenderImage>> {
    if let Some(image) = cx.default_global::<Drawn>().0.get(&key) {
        return Some(Arc::clone(image));
    }
    let (look, small, px) = key;
    let renderer = cx.svg_renderer();
    let side = gpui::DevicePixels(px);
    let image = renderer
        .parse_svg(crate::file_art::svg(&look, small).as_bytes())
        .and_then(|svg| renderer.render_parsed(&svg, SvgSize::ExactSize(size(side, side))))
        .inspect_err(|err| log::warn!("file icon {look:?}: {err}"))
        .ok()?;
    let kept = &mut cx.default_global::<Drawn>().0;
    let old = if kept.len() >= KEPT {
        std::mem::take(kept)
    } else {
        HashMap::new()
    };
    kept.insert(key, Arc::clone(&image));
    for (_, image) in old {
        // Also out of GPU memory; what is on screen is drawn again.
        cx.drop_image(image, Some(window));
    }
    Some(image)
}

// --- Linux: the desktop's icon theme ---

#[cfg(target_os = "linux")]
use arke_core::filetype::FileKind;

/// A type (and extension, when known) and the side in pixels its icon is drawn at.
#[cfg(target_os = "linux")]
type ThemeKey = (FileKind, String, i32);

#[cfg(target_os = "linux")]
#[derive(Default)]
struct Themed(HashMap<ThemeKey, Arc<RenderImage>>);

#[cfg(target_os = "linux")]
impl Global for Themed {}

/// The desktop icon theme's icon for a type known only by its `Look` (an archive opened as a
/// folder, drawn with its file's icon): the generic theme icon of the kind the look stands for.
#[cfg(target_os = "linux")]
pub(crate) fn icon(look: Look, side: Pixels) -> AnyElement {
    use arke_core::file_look::Art;
    let kind = match look.art {
        Art::Doc => FileKind::Document,
        Art::Sheet | Art::Csv => FileKind::Spreadsheet,
        Art::Slides => FileKind::Presentation,
        Art::Pdf => FileKind::Pdf,
        Art::Text
        | Art::Log
        | Art::Markdown
        | Art::Ebook
        | Art::Subtitle
        | Art::Mail
        | Art::Calendar
        | Art::Contact => FileKind::Text,
        Art::Photo | Art::Raw | Art::Vector | Art::Layers => FileKind::Image,
        Art::Video => FileKind::Video,
        Art::Audio | Art::Playlist => FileKind::Audio,
        Art::Archive | Art::Disk | Art::Installer | Art::Android => FileKind::Archive,
        Art::Code | Art::Data | Art::Config | Art::Script | Art::Registry => FileKind::Code,
        Art::App | Art::Library => FileKind::Executable,
        Art::Font => FileKind::Font,
        Art::Link => FileKind::Shortcut,
        _ => FileKind::Other,
    };
    theme_icon(kind, "", side)
}

/// The desktop icon theme's icon for files of `kind` with extension `ext` (lowercase, no dot),
/// `side` wide: the distribution's own file type picture, kept per type and size.
#[cfg(target_os = "linux")]
pub(crate) fn theme_icon(kind: FileKind, ext: &str, side: Pixels) -> AnyElement {
    let ext = ext.to_ascii_lowercase();
    img(move |window: &mut Window, cx: &mut App| {
        let px = (f32::from(side) * window.scale_factor()).round().max(1.) as i32;
        themed((kind, ext.clone(), px), window, cx).map(Ok)
    })
    .size(side)
    .flex_none()
    .into_any_element()
}

#[cfg(target_os = "linux")]
fn themed(key: ThemeKey, window: &mut Window, cx: &mut App) -> Option<Arc<RenderImage>> {
    if let Some(image) = cx.default_global::<Themed>().0.get(&key) {
        return Some(Arc::clone(image));
    }
    let (kind, ext, px) = key;
    let image = theme_thumbnail(kind, &ext, px as u32).and_then(crate::media::to_render_image)?;
    let kept = &mut cx.default_global::<Themed>().0;
    let old = if kept.len() >= KEPT {
        std::mem::take(kept)
    } else {
        HashMap::new()
    };
    kept.insert((kind, ext, px), Arc::clone(&image));
    for (_, image) in old {
        // Also out of GPU memory; what is on screen is drawn again.
        cx.drop_image(image, Some(window));
    }
    Some(image)
}

/// The theme's icon for `kind` and `ext` at `px` physical pixels: the MIME type's icon from
/// shared-mime-info, else the kind's generic icon, else the theme's blank page.
#[cfg(target_os = "linux")]
fn theme_thumbnail(kind: FileKind, ext: &str, px: u32) -> Option<arke_core::thumbs::Thumbnail> {
    use arke_platform::linux::icons::{self, Icons};
    use arke_platform::linux::mime::MimeDb;

    let db = MimeDb::system();
    let names = match type_mime(db, ext) {
        Some(mime) => db.icon_names(&mime),
        None => kind_icon_names(kind),
    };
    let theme = Icons::system();
    let (_, path) = theme
        .find(&names, px)
        .or_else(|| theme.find(&["application-x-generic", "empty", "unknown"], px))?;
    crate::media::fit_icon(icons::render(&path, px)?, px)
}

/// The MIME type shared-mime-info gives the file name `x.<ext>`.
#[cfg(target_os = "linux")]
fn type_mime(db: &arke_platform::linux::mime::MimeDb, ext: &str) -> Option<String> {
    if ext.is_empty() {
        return None;
    }
    let mime = db.type_of_name(&format!("x.{ext}"))?;
    Some(db.canonical(mime).to_owned())
}

/// The generic icon names of a kind, for files whose extension shared-mime-info doesn't know.
#[cfg(target_os = "linux")]
fn kind_icon_names(kind: FileKind) -> Vec<String> {
    let names: &[&str] = match kind {
        FileKind::Image => &["image-x-generic"],
        FileKind::Video => &["video-x-generic"],
        FileKind::Audio => &["audio-x-generic"],
        FileKind::Archive => &["package-x-generic"],
        FileKind::Code => &["text-x-script", "text-x-generic"],
        FileKind::Pdf => &["application-pdf"],
        FileKind::Document => &["x-office-document", "application-msword"],
        FileKind::Spreadsheet => &["x-office-spreadsheet"],
        FileKind::Presentation => &["x-office-presentation"],
        FileKind::Executable => &["application-x-executable"],
        FileKind::Text | FileKind::Shortcut => &["text-x-generic"],
        FileKind::Font => &["font-x-generic"],
        FileKind::DiskImage => &["application-x-cd-image", "media-optical"],
        FileKind::Folder | FileKind::Other => &["application-x-generic", "empty", "unknown"],
    };
    names.iter().map(|name| (*name).to_owned()).collect()
}

/// Reads the icon theme and the MIME database on a background thread so the first file icon
/// doesn't stall the window: both list folders and may ask the session bus.
#[cfg(target_os = "linux")]
pub(crate) fn warm() {
    let _ = std::thread::Builder::new()
        .name("theme-icons-warm".into())
        .spawn(|| {
            let _ = arke_platform::linux::mime::MimeDb::system();
            let _ = arke_platform::linux::icons::Icons::system();
        });
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;

    #[test]
    #[ignore = "reads the desktop's icon theme"]
    fn real_types_resolve_to_theme_icons() {
        let types = [
            (FileKind::Archive, "zip"),
            (FileKind::Pdf, "pdf"),
            (FileKind::Audio, "mp3"),
            (FileKind::Other, "deb"),
            (FileKind::Spreadsheet, "csv"),
            (FileKind::Image, "png"),
            (FileKind::Code, "sh"),
            (FileKind::Other, "fpk"),
        ];
        for (kind, ext) in types {
            let t = theme_thumbnail(kind, ext, 64);
            println!(
                "{ext}: {}",
                t.as_ref().map_or_else(
                    || "none".to_owned(),
                    |t| format!("{}x{}", t.width, t.height)
                )
            );
        }
    }
}
