//! Local partitions for Linux's `computer://` view: mounted ones and those the desktop can mount
//! but hasn't. UDisks2 is the first choice (it also mounts with polkit); on a system without it
//! `lsblk` supplies the listing and `udisksctl` or `mount` the mount. Everything here touches the
//! disk service or runs a privileged command, so call it from a background thread.

use std::collections::HashMap;
use std::io;
use std::path::{Path, PathBuf};
use std::process::Command;

use arke_core::net::Partition;

use super::mounts;
use super::udisks;

const SKIP_FS: &[&str] = &[
    "swap",
    "crypto_LUKS",
    "LVM2_member",
    "LVM2_group",
    "linux_raid_member",
    "zfs_member",
];
const UNMOUNTABLE_FS: &[&str] = &["apfs"];

/// A `computer://<id>` token names a device's file name, never a path of its own.
fn safe_id(id: &str) -> io::Result<&str> {
    let safe = !id.is_empty()
        && id != "."
        && id != ".."
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == '.');
    if safe {
        Ok(id)
    } else {
        Err(io::Error::other(format!("not a partition name: {id}")))
    }
}

/// `lsblk -P` escapes quotes, backslashes and non-UTF-8 bytes as `\xNN`.
fn unescape(value: &str) -> String {
    let bytes = value.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'\\' && i + 1 < bytes.len() {
            match bytes[i + 1] {
                b'x' if i + 3 < bytes.len() => {
                    let hex = &value[i + 2..i + 4];
                    if let Ok(n) = u8::from_str_radix(hex, 16) {
                        out.push(n);
                        i += 4;
                        continue;
                    }
                }
                b'n' => out.push(b'\n'),
                b't' => out.push(b'\t'),
                other => out.push(other),
            }
            i += 2;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// One `NAME="sda2" LABEL="Boot" ...` line of `lsblk -P`.
fn fields(line: &str) -> HashMap<&str, String> {
    let mut out = HashMap::new();
    let bytes = line.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        let start = i;
        while i < bytes.len() && bytes[i] != b'=' {
            i += 1;
        }
        if i >= bytes.len() {
            break;
        }
        let key = &line[start..i];
        i += 1;
        if i >= bytes.len() || bytes[i] != b'"' {
            continue;
        }
        i += 1;
        let mut raw = Vec::new();
        while i < bytes.len() && bytes[i] != b'"' {
            if bytes[i] == b'\\' && i + 1 < bytes.len() {
                raw.push(bytes[i]);
                raw.push(bytes[i + 1]);
                i += 2;
            } else {
                raw.push(bytes[i]);
                i += 1;
            }
        }
        i += 1;
        out.insert(key, unescape(&String::from_utf8_lossy(&raw)));
    }
    out
}

/// The stand-in for systems where UDisks2 is not running: util-linux is on almost every Linux
/// install. It sees unmounted partitions too, and gives their sizes and labels.
fn from_lsblk() -> io::Result<Vec<Partition>> {
    let output = Command::new("lsblk")
        .args(["-P", "-b", "-o", "NAME,LABEL,FSTYPE,SIZE,TYPE,MOUNTPOINT"])
        .output()?;
    if !output.status.success() {
        return Err(io::Error::other(format!(
            "lsblk failed: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        )));
    }
    let mut out = Vec::new();
    for line in String::from_utf8_lossy(&output.stdout).lines() {
        let row = fields(line);
        let kind = row.get("TYPE").map_or("", String::as_str);
        let fs = row.get("FSTYPE").map_or("", String::as_str);
        let Some(name) = row.get("NAME") else {
            continue;
        };
        if !(kind == "part" || (kind == "disk" && !fs.is_empty()))
            || fs.is_empty()
            || SKIP_FS.contains(&fs)
            || name.starts_with("loop")
            || name.starts_with("ram")
        {
            continue;
        }
        let total: u64 = row.get("SIZE").and_then(|s| s.parse().ok()).unwrap_or(0);
        if total == 0 {
            continue;
        }
        let point = row
            .get("MOUNTPOINT")
            .filter(|p| !p.is_empty() && *p != "[SWAP]")
            .map(PathBuf::from);
        let free = point
            .as_deref()
            .and_then(mounts::space)
            .map(|(free, _)| free);
        let label = row.get("LABEL").cloned().unwrap_or_default();
        // Without UDisks' hints, these are the helper volumes the desktop hides.
        if matches!(label.as_str(), "EFI" | "ESP" | "SWAP")
            || fs == "vfat"
            || (fs == "ntfs" && label.is_empty() && total < 10 * 1024 * 1024 * 1024)
        {
            continue;
        }
        out.push(Partition {
            id: name.clone(),
            device: format!("/dev/{name}"),
            label,
            fs_type: fs.to_owned(),
            total,
            free,
            mount_point: point,
            mountable: !UNMOUNTABLE_FS.contains(&fs),
        });
    }
    Ok(out)
}

/// Whether a mount point is a user volume, as the desktop's computer view treats it. System
/// mounts such as `/boot`, `/boot/efi` and `/backup` are left out; `sdb5` mounted at `/data` is
/// the data disk, not a system mount.
fn user_volume_mount(point: &Path) -> bool {
    point == Path::new("/")
        || point == Path::new("/data")
        || point.starts_with("/media")
        || point.starts_with("/run/media")
        || point.starts_with("/mnt")
        || point.starts_with("/home")
}

/// The same filter Kylin and other desktops apply: user volumes with a mountable file system,
/// mounted where a user browses or not mounted at all.
pub fn is_user_volume(part: &Partition) -> bool {
    if part.fs_type.is_empty()
        || SKIP_FS.contains(&part.fs_type.as_str())
        || part.device.starts_with("/dev/loop")
        || part.device.starts_with("/dev/ram")
    {
        return false;
    }
    part.mount_point.as_deref().is_none_or(user_volume_mount)
}

/// All partitions, using UDisks when the desktop service answers, then `lsblk`.
pub fn list() -> io::Result<Vec<Partition>> {
    let parts = match udisks::partitions() {
        Ok(parts) if !parts.is_empty() => parts,
        _ => from_lsblk()?,
    };
    Ok(parts.into_iter().filter(is_user_volume).collect())
}

/// Opens a partition: reuse its mount point, ask UDisks to mount it, or fall back to
/// `udisksctl` / `pkexec mount` on a system without the service.
pub fn mount(id: &str) -> io::Result<PathBuf> {
    let id = safe_id(id)?;
    if let Ok(point) = udisks::mount_by_id(id) {
        return Ok(point);
    }
    let device = format!("/dev/{id}");
    if let Some(point) = mount_with_udisksctl(&device) {
        return Ok(point);
    }
    mount_with_pkexec(id, &device)
}

fn mount_with_udisksctl(device: &str) -> Option<PathBuf> {
    let output = Command::new("udisksctl")
        .args(["mount", "-b", device])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&output.stdout);
    // udisksctl says: Mounted /dev/sda2 at /media/user/Volume.
    let at = text.rfind(" at ")? + 4;
    let point = text[at..].trim().trim_end_matches('.');
    (!point.is_empty()).then(|| PathBuf::from(point))
}

fn mount_with_pkexec(id: &str, device: &str) -> io::Result<PathBuf> {
    // SAFETY: `geteuid` takes no arguments and has no preconditions.
    let uid = unsafe { libc::geteuid() };
    let point = PathBuf::from(format!("/run/media/uid-{uid}/{id}"));
    std::fs::create_dir_all(&point)?;
    let status = Command::new("pkexec")
        .args(["/bin/mount", "-t", "auto", device])
        .arg(&point)
        .status()?;
    if status.success() {
        Ok(point)
    } else {
        Err(io::Error::other(format!(
            "could not mount {device} (polkit prompt cancelled or no mount helper)"
        )))
    }
}

#[cfg(test)]
mod tests {
    use super::{fields, safe_id, unescape};

    #[test]
    fn lsblk_lines_keep_labels_and_non_ascii() {
        let row = fields(
            r#"NAME="nvme1n1p2" LABEL="\xe7\xb3\xbb\xe7\xbb\x9f" FSTYPE="ntfs" SIZE="209004164096" TYPE="part" MOUNTPOINT="""#,
        );
        assert_eq!(row.get("LABEL").unwrap(), "系统");
        assert_eq!(row.get("FSTYPE").unwrap(), "ntfs");
        assert_eq!(row.get("MOUNTPOINT").unwrap(), "");
    }

    #[test]
    fn only_user_volumes_are_listed() {
        let volume = |mount: Option<&str>| arke_core::net::Partition {
            id: "sda9".into(),
            device: "/dev/sda9".into(),
            label: String::new(),
            fs_type: "ext4".into(),
            total: 1,
            free: None,
            mount_point: mount.map(std::path::PathBuf::from),
            mountable: true,
        };
        assert!(super::is_user_volume(&volume(None)));
        assert!(super::is_user_volume(&volume(Some("/media/btwise/Data"))));
        assert!(super::is_user_volume(&volume(Some("/data"))));
        assert!(super::is_user_volume(&volume(Some("/"))));
        assert!(!super::is_user_volume(&volume(Some("/boot"))));
        assert!(!super::is_user_volume(&volume(Some("/backup"))));
    }

    #[test]
    fn a_partition_id_stays_one_device_name() {
        assert_eq!(safe_id("nvme0n1p2").unwrap(), "nvme0n1p2");
        assert!(safe_id("..").is_err());
        assert!(safe_id("sda2/other").is_err());
    }

    #[test]
    fn lsblk_backslash_escapes_are_decoded() {
        assert_eq!(unescape(r#"a\"b\\c"#), "a\"b\\c");
    }

    /// Manual smoke test: lists this machine's partitions, mounted or not.
    /// `cargo test -p arke-platform --lib linux::partitions::tests::list_real_partitions -- --ignored --nocapture`
    #[test]
    #[ignore = "needs a local disk service"]
    fn list_real_partitions() {
        let parts = super::list().unwrap();
        assert!(!parts.is_empty());
        for part in parts {
            println!(
                "{} {} {} {} mounted={:?}",
                part.id, part.device, part.label, part.total, part.mount_point
            );
        }
    }
}
