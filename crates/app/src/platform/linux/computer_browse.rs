//! Linux's computer browser: `computer://` lists local partitions, and opening one mounts it
//! (or reuses its current mount point) before going to that directory. The listing itself is the
//! directory service's virtual folder; this module only handles the partition path, which isn't
//! a folder to list until it is mounted.

use std::path::Path;

use arke_core::NavKind;
use arke_core::net::{ComputerTarget, computer_target};
use gpui::Context;
use rust_i18n::t;

use crate::explorer::Explorer;

/// Takes over navigation when `path` is a partition of the computer browser. Returns whether it
/// did, so the caller stops before asking the directory service to list a path that isn't a
/// folder. Mounting runs on a background thread; polkit shows its own prompt when needed.
pub(crate) fn mount_if_partition(
    path: &Path,
    explorer: &mut Explorer,
    cx: &mut Context<Explorer>,
) -> bool {
    let Some(ComputerTarget::Partition(id)) = computer_target(path) else {
        return false;
    };
    let name = id.clone();
    explorer.notice.text = Some(t!("computer.mounting", name = name.as_str()).into_owned());
    cx.notify();

    let (tx, rx) = flume::bounded(1);
    crate::explorer::spawn_thread("partition-mount", move || {
        let result = arke_platform::linux::partitions::mount(&id).map_err(|e| e.to_string());
        let _ = tx.send(result);
    });
    cx.spawn(async move |this, cx| {
        if let Ok(result) = rx.recv_async().await {
            let _ = this.update(cx, |explorer, cx| {
                explorer.notice.text = None;
                match result {
                    Ok(point) => explorer.navigate(point, NavKind::New, cx),
                    Err(error) => {
                        explorer.notice.text = Some(
                            t!(
                                "computer.mount_failed",
                                name = name.as_str(),
                                error = error.as_str()
                            )
                            .into_owned(),
                        );
                    }
                }
                cx.notify();
            });
        }
    })
    .detach();
    true
}
