//! Linux's network browser: `network://` lists the servers on the network, `network://server`
//! lists that server's shares, and opening `network://server/share` mounts it and opens the local
//! mount point. The listing itself is the directory service's virtual folder (`arke_core::net`);
//! this module only handles the one path that isn't a folder: the share to mount.

use std::path::{Path, PathBuf};

use arke_core::NavKind;
use arke_core::net::{NetworkTarget, network_target};
use gpui::Context;
use rust_i18n::t;

use crate::explorer::{Explorer, ExplorerEvent};

/// Takes over the navigation when `path` is a share of the network browser. Returns whether it
/// did, so the caller stops before asking the directory service to list a path that isn't a
/// folder. Mounting runs on a background thread; a server that needs credentials ends in the
/// usual sign-in dialog.
pub(crate) fn mount_if_share(
    path: &Path,
    explorer: &mut Explorer,
    cx: &mut Context<Explorer>,
) -> bool {
    let Some(NetworkTarget::Share { server, share }) = network_target(path) else {
        return false;
    };
    let uri = PathBuf::from(format!("smb://{server}/{share}"));
    // Already mounted (by this window, another file manager or a previous visit): open it.
    if let Some(point) = arke_platform::linux::net::mounted_point(&uri) {
        explorer.navigate(point, NavKind::New, cx);
        return true;
    }
    let name = format!("{server}/{share}");
    explorer.notice.text = Some(t!("net.mounting", name = name).into_owned());
    cx.notify();
    let (tx, rx) = flume::bounded(1);
    let target = uri.clone();
    // The Linux layer's own entry point returns the path the mount can be opened at, found with
    // the same adaptive chain (GVfs D-Bus → gio → kernel CIFS) the network dialog uses.
    crate::explorer::spawn_thread("net-browse-mount", move || {
        let text = target.to_string_lossy().into_owned();
        let result =
            arke_platform::linux::net::connect_share_uri(&text, None).map_err(|e| e.to_string());
        let _ = tx.send(result);
    });
    cx.spawn(async move |this, cx| {
        let result = rx.recv_async().await;
        let _ = this.update(cx, |explorer, cx| {
            explorer.notice.text = None;
            match result {
                Ok(Ok(point)) => explorer.navigate(point, NavKind::New, cx),
                // Needs a login (or no mechanism could mount it): the sign-in dialog asks and
                // reopens the pane on success.
                _ => cx.emit(ExplorerEvent::NetLogin(uri)),
            }
            cx.notify();
        });
    })
    .detach();
    true
}
