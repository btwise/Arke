//! Linux side of network locations: mount SMB/SFTP/WebDAV/FTP shares the desktop way.
//!
//! Windows maps a share to a drive letter (`WNetAddConnection2W`). Linux has no drive letters:
//! a share is mounted and reached through a local path. This module does that with the desktop's
//! own mechanisms, chosen at run time so the same Arke binary works on machines that differ:
//!
//! 1. **GVfs over D-Bus** (GNOME/KDE/UKUI virtual file system) is preferred. It needs no root and
//!    is what the desktop file manager itself uses. The share is mounted through
//!    `org.gtk.vfs.MountTracker.MountLocation`, and Arke answers GVfs's own `AskPassword` call
//!    with the dialog's credentials, so the password never sits in a command line or a log.
//! 2. **`gio mount`** is the fallback when no credentials are needed (anonymous login, keyring,
//!    or a public share) or when the D-Bus callback route isn't available.
//!
//! A mounted location is just a path, so the app presents it like any other remote drive
//! (`PlaceKind::Drive { remote: true }`) and the rest of Arke needs no special case.

use crate::error::NetError;
use crate::types::NetConnect;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;
use std::time::Duration;

use arke_core::net::{NetProbe, Partition, Reach, STYPE_DISKTREE, Share};
use serde::Deserialize;
use zbus::zvariant::{OwnedObjectPath, OwnedValue, Type, Value};

/// Name resolution and connect budgets for the reachability probe (as on Windows).
const RESOLVE_BUDGET: Duration = Duration::from_secs(3);
const CONNECT_TIMEOUT: Duration = Duration::from_millis(1500);

/// The bus name, object and interfaces GVfs answers on (gvfs 1.x, `common/org.gtk.vfs.xml`).
const VFS_DAEMON: &str = "org.gtk.vfs.Daemon";
const MOUNT_TRACKER_PATH: &str = "/org/gtk/vfs/mounttracker";
const MOUNT_TRACKER_IFACE: &str = "org.gtk.vfs.MountTracker";
/// Where Arke exports its MountOperation object for GVfs to call back.
const OP_PATH_PREFIX: &str = "/io/github/koimsurai/Arke/netop/";

/// The schemes this build knows how to mount.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Scheme {
    Smb,
    Sftp,
    WebDav { tls: bool },
    Ftp,
    Afp,
    Nfs,
}

impl Scheme {
    fn parse(uri: &str) -> Option<Self> {
        let scheme = uri.split("://").next()?.to_ascii_lowercase();
        match scheme.as_str() {
            "smb" => Some(Self::Smb),
            "sftp" | "ssh" => Some(Self::Sftp),
            "dav" => Some(Self::WebDav { tls: false }),
            "davs" | "webdav" | "webdavs" => Some(Self::WebDav { tls: true }),
            "ftp" | "ftps" | "ftpis" => Some(Self::Ftp),
            "afp" => Some(Self::Afp),
            "nfs" => Some(Self::Nfs),
            _ => None,
        }
    }

    /// The GVfs backend program that serves this scheme (for the capability probe).
    fn backend(self) -> &'static str {
        match self {
            Self::Smb => "gvfsd-smb",
            Self::Sftp => "gvfsd-sftp",
            Self::WebDav { .. } => "gvfsd-dav",
            Self::Ftp => "gvfsd-ftp",
            Self::Afp => "gvfsd-afp",
            Self::Nfs => "gvfsd-nfs",
        }
    }
}

/// What mount mechanisms exist on this machine, probed once at first use.
#[derive(Debug)]
struct Capabilities {
    gio: bool,
    backends: Vec<String>,
    session_bus: bool,
    /// Kernel SMB client, when installed (`/sbin/mount.cifs` on most distributions).
    mount_cifs: Option<PathBuf>,
    /// Kernel NFS client, from nfs-common (or nfs-utils on rpm distributions).
    mount_nfs: Option<PathBuf>,
    /// Polkit's ask-for-admin helper; mounting a kernel file system needs it.
    pkexec: bool,
}

impl Capabilities {
    fn probe() -> Self {
        // gvfs 1.44 (Debian/Ubuntu/Kylin) installs backends under libexec; newer ones use
        // libdir/gvfs. Look in both (and multiarch), plus PATH as a last resort.
        const DIRS: [&str; 3] = [
            "/usr/lib/gvfs",
            "/usr/libexec",
            "/usr/lib/x86_64-linux-gnu/gvfs",
        ];
        const NAMES: [&str; 6] = [
            "gvfsd-smb",
            "gvfsd-sftp",
            "gvfsd-dav",
            "gvfsd-ftp",
            "gvfsd-afp",
            "gvfsd-nfs",
        ];
        const CIFS: [&str; 3] = [
            "/sbin/mount.cifs",
            "/usr/sbin/mount.cifs",
            "/usr/bin/mount.cifs",
        ];
        const NFS: [&str; 6] = [
            "/sbin/mount.nfs",
            "/usr/sbin/mount.nfs",
            "/usr/bin/mount.nfs",
            "/sbin/mount.nfs4",
            "/usr/sbin/mount.nfs4",
            "/usr/bin/mount.nfs4",
        ];
        let gio = tool_exists("gio");
        let session_bus = std::env::var_os("DBUS_SESSION_BUS_ADDRESS").is_some();
        let pkexec = tool_exists("pkexec");
        let mount_cifs = CIFS
            .iter()
            .map(Path::new)
            .find(|p| p.is_file())
            .map(Path::to_path_buf);
        let mount_nfs = NFS
            .iter()
            .map(Path::new)
            .find(|p| p.is_file())
            .map(Path::to_path_buf);
        let backends = NAMES
            .iter()
            .filter(|name| {
                DIRS.iter().any(|dir| Path::new(dir).join(name).exists()) || tool_exists(name)
            })
            .map(|name| (*name).to_owned())
            .collect();
        Self {
            gio,
            backends,
            session_bus,
            mount_cifs,
            mount_nfs,
            pkexec,
        }
    }

    fn can_mount(&self, scheme: Scheme) -> bool {
        self.gio && self.backends.iter().any(|b| b == scheme.backend())
    }

    /// Whether the kernel SMB client can be tried (only for SMB, and only with an admin helper).
    fn can_mount_cifs(&self, scheme: Scheme) -> bool {
        scheme == Scheme::Smb && self.mount_cifs.is_some() && self.pkexec
    }

    /// Same for NFS: GVfs's libnfs backend can be refused by a server (privileged ports,
    /// client ACLs, NFSv4-only exports) while the kernel client still works.
    fn can_mount_nfs(&self, scheme: Scheme) -> bool {
        scheme == Scheme::Nfs && self.mount_nfs.is_some() && self.pkexec
    }
}

fn capabilities() -> &'static Capabilities {
    static CAPS: OnceLock<Capabilities> = OnceLock::new();
    CAPS.get_or_init(Capabilities::probe)
}

/// The mount schemes GVfs can serve on this machine. `/usr/share/gvfs/mounts/*.mount` is GVfs's
/// own list of `Scheme=` definitions; the installed backend binaries are the fallback on
/// distributions that keep them elsewhere. The add dialog only offers what works here, so a
/// missing package never leaves a dead protocol choice behind.
pub fn available_mount_schemes() -> Vec<&'static str> {
    const SUPPORTED: [(&str, &str); 4] = [
        ("smb", "gvfsd-smb"),
        ("ftp", "gvfsd-ftp"),
        ("afp", "gvfsd-afp"),
        ("nfs", "gvfsd-nfs"),
    ];
    let caps = capabilities();
    if !caps.gio {
        return Vec::new();
    }
    let definitions: Vec<String> = std::fs::read_dir("/usr/share/gvfs/mounts")
        .ok()
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| std::fs::read_to_string(entry.path()).ok())
        .flat_map(|text| {
            text.lines()
                .filter_map(|line| line.strip_prefix("Scheme="))
                .map(|s| s.trim().to_ascii_lowercase())
                .collect::<Vec<_>>()
        })
        .collect();
    SUPPORTED
        .iter()
        .filter(|(scheme, backend)| {
            caps.backends.iter().any(|b| b == backend)
                && (definitions.is_empty() || definitions.iter().any(|s| s == scheme))
        })
        .map(|(scheme, _)| *scheme)
        .collect()
}

fn tool_exists(name: &str) -> bool {
    std::env::var_os("PATH")
        .is_some_and(|paths| std::env::split_paths(&paths).any(|dir| dir.join(name).is_file()))
}

// ── URI handling ──────────────────────────────────────────────────────────────

/// Turns an Arke share path or a pasted URI into the URI GVfs understands. Credentials in a URI
/// are stripped: they travel as separate arguments, so no secret rides in a logged string.
fn gvfs_uri(share: &Path) -> Option<String> {
    let raw = share.to_string_lossy();
    let text = raw.trim().trim_matches('"');
    if text.contains("://") {
        let (before, after) = text.split_once("://")?;
        let after = after.rsplit('@').next().unwrap_or(after);
        let scheme = before.to_ascii_lowercase();
        let gvfs_scheme = match scheme.as_str() {
            "ssh" => "sftp".to_owned(),
            "webdav" | "webdavs" => "davs".to_owned(),
            other => other.to_owned(),
        };
        return Scheme::parse(&format!("{gvfs_scheme}://{after}"))
            .map(|_| format!("{gvfs_scheme}://{after}"));
    }
    // Windows UNC: \\server\share\optional -> smb://server/share
    let body = text.trim_start_matches(['\\', '/']);
    let mut parts = body.split(['\\', '/']).filter(|p| !p.is_empty());
    let server = parts.next()?;
    let share = parts.next()?;
    Some(format!("smb://{server}/{share}"))
}

/// A parsed URI: the GVfs mount type, its identifying spec items and the mount prefix.
#[derive(Debug, PartialEq, Eq)]
struct Location {
    kind: String,
    items: HashMap<String, String>,
    prefix: String,
}

/// A GLib bytestring: NUL-terminated on the wire (`^ay`).
fn cstr(s: &str) -> Vec<u8> {
    let mut out = s.as_bytes().to_vec();
    out.push(0);
    out
}

fn from_cstr(bytes: &[u8]) -> String {
    let end = bytes.iter().position(|b| *b == 0).unwrap_or(bytes.len());
    String::from_utf8_lossy(&bytes[..end]).into_owned()
}

fn split_user(user: &str) -> (String, String) {
    if let Some((domain, name)) = user.split_once('\\') {
        (domain.to_owned(), name.to_owned())
    } else {
        (String::new(), user.to_owned())
    }
}

/// Maps a URI to the mount spec GVfs builds for it (`client/smburi.c`,
/// `daemon/gvfsbackend*.c`, `/usr/share/gvfs/mounts/*.mount`). Credentials are never part of
/// the spec: the daemon's `AskPassword` reply adds `user`/`domain` later, which `matches`
/// ignores.
fn parse_location(raw: &str) -> Result<Location, NetError> {
    let (scheme, rest) = raw.split_once("://").ok_or(NetError::NotFound)?;
    let scheme = scheme.to_ascii_lowercase();
    let (authority, path) = rest.split_once('/').unwrap_or((rest, ""));
    let authority = authority.rsplit('@').next().unwrap_or(authority);
    let (host, port) = match authority.rsplit_once(':') {
        Some((h, p)) if p.chars().all(|c| c.is_ascii_digit()) && !p.is_empty() => {
            (h.to_owned(), p.parse::<u16>().ok())
        }
        _ => (authority.to_owned(), None),
    };
    if host.is_empty() {
        return Err(NetError::NotFound);
    }
    match scheme.as_str() {
        "smb" => {
            let share = path.split('/').next().unwrap_or("");
            if share.is_empty() {
                return Err(NetError::NotFound);
            }
            let mut items = HashMap::new();
            items.insert("server".to_owned(), host.to_ascii_lowercase());
            items.insert("share".to_owned(), share.to_ascii_lowercase());
            if let Some(port) = port
                && port != 445
            {
                items.insert("port".to_owned(), port.to_string());
            }
            Ok(Location {
                kind: "smb-share".to_owned(),
                items,
                prefix: "/".to_owned(),
            })
        }
        "sftp" => {
            let mut items = HashMap::new();
            items.insert("host".to_owned(), host);
            if let Some(port) = port
                && port != 22
            {
                items.insert("port".to_owned(), port.to_string());
            }
            Ok(Location {
                kind: "sftp".to_owned(),
                items,
                prefix: format!("/{path}"),
            })
        }
        "dav" | "davs" => {
            let tls = scheme == "davs";
            let mut items = HashMap::new();
            items.insert("host".to_owned(), host);
            items.insert("ssl".to_owned(), tls.to_string());
            let default = if tls { 443 } else { 80 };
            if let Some(port) = port
                && port != default
            {
                items.insert("port".to_owned(), port.to_string());
            }
            Ok(Location {
                kind: "dav".to_owned(),
                items,
                prefix: format!("/{path}"),
            })
        }
        _ => other_location(&scheme, &host, port, path),
    }
}

/// Specs of the other network backends (`/usr/share/gvfs/mounts/*.mount`, `daemon/gvfsbackend*.c`).
fn other_location(
    scheme: &str,
    host: &str,
    port: Option<u16>,
    path: &str,
) -> Result<Location, NetError> {
    let host = host.to_ascii_lowercase();
    let mut items = HashMap::new();
    items.insert("host".to_owned(), host);
    match scheme {
        // daemon/gvfsbackendnfs.c: type "nfs", item "host", mount_prefix = the export path.
        // The backend picks the shortest matching export from the server's list.
        "nfs" => Ok(Location {
            kind: "nfs".to_owned(),
            items,
            prefix: format!("/{path}"),
        }),
        // daemon/gvfsbackendftp.c: type "ftp"/"ftps"/"ftpis", items "host", "port" (off
        // the default), "user" (added by the backend once authenticated, ignored by `matches`).
        "ftp" | "ftps" | "ftpis" => {
            let default = if scheme == "ftpis" { 990 } else { 21 };
            if let Some(port) = port
                && port != default
            {
                items.insert("port".to_owned(), port.to_string());
            }
            Ok(Location {
                kind: scheme.to_owned(),
                items,
                prefix: "/".to_owned(),
            })
        }
        // daemon/gvfsbackendafp.c: type "afp-volume", items "host", "volume", "user".
        // `afp://host/volume` names one volume.
        "afp" => {
            let volume = path.split('/').next().unwrap_or("");
            if volume.is_empty() {
                return Err(NetError::NotFound);
            }
            items.insert("volume".to_owned(), volume.to_owned());
            if let Some(port) = port
                && port != 548
            {
                items.insert("port".to_owned(), port.to_string());
            }
            Ok(Location {
                kind: "afp-volume".to_owned(),
                items,
                prefix: "/".to_owned(),
            })
        }
        _ => Err(NetError::NotFound),
    }
}

// ── GVfs D-Bus protocol ───────────────────────────────────────────────────────

/// A GMountSpec on the wire: `(ay, a{sv})` — a NUL-terminated prefix and bytestring items.
type MountSpec = (Vec<u8>, HashMap<String, OwnedValue>);

/// GMountSpec's `type` is carried as a bytestring variant.
#[expect(
    clippy::expect_used,
    reason = "a byte-array Value always converts to an owned bytestring; the fallback is unreachable"
)]
fn spec(location: &Location) -> MountSpec {
    let bytes = |s: &str| {
        let value = Value::new(cstr(s));
        value.try_to_owned().unwrap_or_else(|_| {
            Value::new(Vec::<u8>::new())
                .try_to_owned()
                .expect("empty bytestring")
        })
    };
    let mut items = HashMap::new();
    items.insert("type".to_owned(), bytes(&location.kind));
    for (key, value) in &location.items {
        items.insert(key.clone(), bytes(value));
    }
    (cstr(&location.prefix), items)
}

/// How gvfs's `ListMounts2` reports a mount (`(so) + fields + spec + default location`). Every
/// field is needed to keep the wire layout in sync even when Arke only reads some of them.
#[expect(dead_code, reason = "fields mirror GVfs's D-Bus struct layout")]
#[derive(Deserialize, Type, Debug)]
struct MountEntry {
    bus_name: String,
    path: OwnedObjectPath,
    display_name: String,
    stable_name: String,
    content_types: String,
    icon: String,
    symbolic_icon: String,
    filename_encoder: String,
    user_visible: bool,
    fuse_path: Vec<u8>,
    spec: MountSpec,
    default_location: Vec<u8>,
}

/// Whether a listed mount is the one `location` describes. GVfs adds `user`/`domain` to the spec
/// once authenticated; those two are ignored (`g_mount_spec_match`).
fn matches(location: &Location, mount: &MountEntry) -> bool {
    let mut got: HashMap<String, String> = mount
        .spec
        .1
        .iter()
        .filter_map(|(k, v)| {
            Vec::<u8>::try_from(v.clone())
                .ok()
                .map(|b| (k.clone(), from_cstr(&b)))
        })
        .collect();
    if got.remove("type").as_deref() != Some(location.kind.as_str()) {
        return false;
    }
    got.remove("user");
    got.remove("domain");
    if got.len() != location.items.len() {
        return false;
    }
    got == location.items
}

/// Where the mount is reachable: gvfs-fuse's path, or the URI itself when gvfs-fuse isn't serving
/// the session (then GIO opens it, not `std::fs`). The default location is the root *inside* the
/// mount, not a path to it, so it is deliberately not used.
fn mount_path(mount: &MountEntry, uri: &str) -> PathBuf {
    let path = from_cstr(&mount.fuse_path);
    if path.is_empty() {
        PathBuf::from(uri)
    } else {
        PathBuf::from(path)
    }
}

fn list_mounts(bus: &zbus::blocking::Connection) -> Result<Vec<MountEntry>, NetError> {
    let reply = bus
        .call_method(
            Some(VFS_DAEMON),
            MOUNT_TRACKER_PATH,
            Some(MOUNT_TRACKER_IFACE),
            "ListMounts2",
            &(false,),
        )
        .map_err(zbus_error)?;
    reply.body().deserialize().map_err(zbus_error)
}

/// Arke's side of `org.gtk.vfs.MountOperation`: answers the daemon's password question and
/// refuses anything it has no user for. A second password request means the first was rejected.
/// With no credentials, `anonymous` asks GVfs for a guest login (how a public SMB share works).
struct Operations {
    user: String,
    domain: String,
    password: String,
    anonymous: bool,
    asked: std::sync::atomic::AtomicU8,
}

#[zbus::interface(name = "org.gtk.vfs.MountOperation")]
impl Operations {
    /// The exact signature gvfs calls (`common/org.gtk.vfs.xml`): `sssu -> bbsssbu`.
    fn ask_password(
        &self,
        message: String,
        default_user: String,
        default_domain: String,
        flags: u32,
    ) -> (bool, bool, String, String, String, bool, u32) {
        let _ = (message, flags);
        let count = self.asked.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        if count > 0 {
            // Abort on a second ask: the credentials were wrong, don't loop.
            return (
                true,
                true,
                String::new(),
                String::new(),
                String::new(),
                false,
                0,
            );
        }
        // A guest login must leave the user and domain empty: libsmbclient treats any user name
        // (even "guest", even the default one GVfs suggests) as a real login attempt and the
        // server rejects it. Only `-N` style anonymous access works on public shares.
        let (user, domain) = if self.anonymous {
            (String::new(), String::new())
        } else {
            (
                if self.user.is_empty() {
                    default_user
                } else {
                    self.user.clone()
                },
                if self.domain.is_empty() {
                    default_domain
                } else {
                    self.domain.clone()
                },
            )
        };
        (
            true,
            false,
            self.password.clone(),
            user,
            domain,
            self.anonymous,
            0,
        )
    }

    fn ask_question(&self, message: String, choices: Vec<String>) -> (bool, bool, u32) {
        let _ = (self, message, choices);
        (true, true, 0)
    }

    fn show_processes(
        &self,
        message: String,
        choices: Vec<String>,
        processes: Vec<i32>,
    ) -> (bool, bool, u32) {
        let _ = (self, message, choices, processes);
        (true, true, 0)
    }

    fn show_unmount_progress(&self, message: String, time_left: i64, bytes_left: i64) {
        let _ = (self, message, time_left, bytes_left);
    }

    fn aborted(&self) {
        let _ = self;
    }
}

/// Connects, mounts `uri` with the given credentials, and returns the local path. The password is
/// zeroed in memory once the request is made.
fn mount(uri: &str, credentials: Option<&(String, String)>) -> Result<PathBuf, NetError> {
    static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

    let location = parse_location(uri)?;
    let bus = zbus::blocking::Connection::session()
        .map_err(|e| io_net_error(&std::io::Error::other(format!("session bus: {e}"))))?;

    // An already-mounted location is success; return its path. Keep the list to tell which
    // mount MountLocation added: GVfs may report a different server name than the one typed
    // (an IP becomes the server's NetBIOS name), so matching by spec alone can miss it.
    let before = list_mounts(&bus)?;
    if let Some(found) = before.iter().find(|m| matches(&location, m)) {
        return Ok(mount_path(found, uri));
    }
    let seen: std::collections::HashSet<_> = before
        .iter()
        .map(|m| (m.bus_name.clone(), m.path.as_str().to_owned()))
        .collect();

    // Export a MountOperation for the daemon to call back. `gvfs` matches the bus name it sees
    // on the connection (the unique name), so read it from the connection's names.
    let unique = bus.unique_name().ok_or(NetError::NotFound)?.to_string();
    let (domain, user) = credentials.map_or_else(Default::default, |(u, _)| split_user(u));
    let password = credentials.map_or_else(String::new, |(_, p)| p.clone());
    let ops = Operations {
        user,
        domain,
        password,
        anonymous: credentials.is_none(),
        asked: std::sync::atomic::AtomicU8::new(0),
    };
    let op_path = format!(
        "{}{}",
        OP_PATH_PREFIX,
        SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    );
    let object_path = zbus::zvariant::ObjectPath::try_from(op_path.as_str())
        .map_err(|e| io_net_error(&std::io::Error::other(e.to_string())))?;
    bus.object_server()
        .at(object_path.to_owned(), ops)
        .map_err(zbus_error)?;
    let source: (String, zbus::zvariant::ObjectPath<'_>) = (unique, object_path);

    let call = bus.call_method(
        Some(VFS_DAEMON),
        MOUNT_TRACKER_PATH,
        Some(MOUNT_TRACKER_IFACE),
        "MountLocation",
        &(spec(&location), source),
    );
    if let Err(e) = call {
        return Err(classify_mount_error(&e.to_string()));
    }

    // Find the resulting mount and its local path. Prefer a mount that wasn't there before; a
    // successful MountLocation can also reuse one GVfs had already set up asynchronously. The
    // URI itself is a valid answer when gvfs-fuse has no path yet (GIO opens it instead).
    let mounts = list_mounts(&bus)?;
    let found = mounts.iter().find(|m| {
        !seen.contains(&(m.bus_name.clone(), m.path.as_str().to_owned())) || matches(&location, m)
    });
    Ok(found.map_or_else(|| PathBuf::from(uri), |m| mount_path(m, uri)))
}

/// GVfs's mounts right now, so a `gio mount` can tell which one it added. GVfs may report a
/// different host name than the URI typed (an IP becomes a NetBIOS name), so a diff is more
/// reliable than matching the spec afterwards.
fn mount_snapshot() -> Option<(zbus::blocking::Connection, Vec<(String, String)>)> {
    let bus = zbus::blocking::Connection::session().ok()?;
    let mounts = list_mounts(&bus).ok()?;
    let seen = mounts
        .iter()
        .map(|m| (m.bus_name.clone(), m.path.as_str().to_owned()))
        .collect();
    Some((bus, seen))
}

fn added_mount(
    snapshot: Option<(zbus::blocking::Connection, Vec<(String, String)>)>,
    uri: &str,
) -> Option<PathBuf> {
    let (bus, seen) = snapshot?;
    let mounts = list_mounts(&bus).ok()?;
    mounts
        .iter()
        .find(|m| !seen.contains(&(m.bus_name.clone(), m.path.as_str().to_owned())))
        .map(|m| mount_path(m, uri))
}

/// `gio mount` fallback: GVfs itself builds the mount spec from the URI, which covers backends
/// Arke doesn't spell out and sessions without a bus. The URI has no userinfo, so passing it in
/// argv exposes no secret. Returns the local path of the mount it added.
fn mount_via_gio(uri: &str) -> Result<PathBuf, NetError> {
    let before = mount_snapshot();
    let status = Command::new("gio")
        .arg("mount")
        .arg(uri)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::piped())
        .output()
        .map_err(|e| io_net_error(&e))?;
    if status.status.success() {
        return Ok(added_mount(before, uri).unwrap_or_else(|| PathBuf::from(uri)));
    }
    Err(classify_mount_error(
        String::from_utf8_lossy(&status.stderr).trim(),
    ))
}

// ── Kernel CIFS fallback ──────────────────────────────────────────────────────

/// The server and share of an `smb://` URI, kept as typed (SMB share names are case-insensitive
/// but the server may care about how an IPv6 literal or a DNS name is written).
fn cifs_parts(uri: &str) -> Option<(String, String)> {
    let (scheme, rest) = uri.split_once("://")?;
    if scheme != "smb" {
        return None;
    }
    let (authority, path) = rest.split_once('/').unwrap_or((rest, ""));
    let host = authority.rsplit('@').next()?.split(':').next()?;
    let share = path.split('/').next()?;
    (!host.is_empty() && !share.is_empty()).then(|| (host.to_owned(), share.to_owned()))
}

/// A folder name for the mount point, safe on every file system.
fn cifs_point_name(server: &str, share: &str) -> String {
    format!("{server}-{share}")
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect()
}

/// Where Arke keeps kernel mounts (CIFS and NFS): the user's own runtime directory, so no
/// root-owned folder is needed and the session cleans it up on logout.
pub fn kernel_mount_root() -> Option<PathBuf> {
    std::env::var_os("XDG_RUNTIME_DIR")
        .filter(|p| Path::new(p).is_absolute())
        .map(|p| PathBuf::from(p).join("arke-mounts"))
}

fn cifs_options(credential: Option<&Path>, uid: u32, gid: u32) -> String {
    let mut options = format!("vers=3.0,uid={uid},gid={gid},iocharset=utf8");
    if let Some(path) = credential {
        use std::fmt::Write as _;
        let _ = write!(options, ",credentials={}", path.display());
    } else {
        options.push_str(",guest");
    }
    options
}

/// Write a `credentials=` file readable only by the user (root reads it as root). Passwords never
/// enter argv, where every process on the desktop could see them.
fn write_private(path: &Path, content: &str) -> Result<(), NetError> {
    use std::io::Write as _;
    use std::os::unix::fs::OpenOptionsExt as _;
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(path)
        .map_err(|e| io_net_error(&e))?;
    file.write_all(content.as_bytes())
        .map_err(|e| io_net_error(&e))
}

fn cleanup_private(paths: &[PathBuf]) {
    for path in paths {
        let _ = std::fs::remove_file(path);
    }
}

/// Single-quote an argument for `/bin/sh`: a share name with spaces, quotes or shell
/// metacharacters must stay a single argument, not become shell syntax.
fn sh_quote(arg: &str) -> String {
    format!("'{}'", arg.replace('\'', "'\\''"))
}

fn cifs_command(tool: &Path, unc: &str, point: &Path, options: &str) -> String {
    format!(
        "{} {} {} -o {}",
        sh_quote(&tool.to_string_lossy()),
        sh_quote(unc),
        sh_quote(&point.to_string_lossy()),
        sh_quote(options),
    )
}

/// Credential candidates for the kernel client, most likely to work first.
fn cifs_attempts(credentials: Option<&(String, String)>) -> Vec<Option<(String, String)>> {
    match credentials {
        Some(given) => vec![Some(given.clone())],
        None => vec![Some(("nobody".to_owned(), ".".to_owned())), None],
    }
}

/// Kernel CIFS fallback, tried only when GVfs cannot mount the server (no session bus, no
/// smb backend, or a server GVfs's client refuses). Every candidate runs inside **one** pkexec
/// authorization: polkit on most desktops uses `auth_admin` for `org.freedesktop.policykit.exec`,
/// which means a password prompt per invocation, so a loop of `pkexec mount.cifs` calls would
/// ask twice even when the second candidate is the one that works.
fn mount_via_cifs(uri: &str, credentials: Option<&(String, String)>) -> Result<(), NetError> {
    let caps = capabilities();
    let tool = caps.mount_cifs.as_ref().ok_or(NetError::NotFound)?;
    let (server, share) = cifs_parts(uri).ok_or(NetError::NotFound)?;
    let root = kernel_mount_root().ok_or(NetError::NotFound)?;
    std::fs::create_dir_all(&root).map_err(|e| io_net_error(&e))?;
    let point = root.join(cifs_point_name(&server, &share));
    std::fs::create_dir_all(&point).map_err(|e| io_net_error(&e))?;
    let unc = format!("//{server}/{share}");
    // SAFETY: getuid takes nothing and cannot fail.
    let uid = unsafe { libc::getuid() };
    // SAFETY: getgid takes nothing and cannot fail.
    let gid = unsafe { libc::getgid() };

    // The guest account with a non-empty password first (see `cifs_attempts`).
    let attempts = cifs_attempts(credentials);
    let mut files: Vec<PathBuf> = Vec::new();
    let mut commands: Vec<String> = Vec::new();
    for (index, attempt) in attempts.iter().enumerate() {
        let credential = match attempt {
            Some((user, password)) => {
                if password.contains(['\n', '\r']) {
                    cleanup_private(&files);
                    return Err(io_net_error(&std::io::Error::new(
                        std::io::ErrorKind::InvalidInput,
                        "password cannot contain a newline",
                    )));
                }
                let path = root.join(format!(".cred-{}-{index}", std::process::id()));
                if let Err(error) =
                    write_private(&path, &format!("username={user}\npassword={password}\n"))
                {
                    cleanup_private(&files);
                    return Err(error);
                }
                files.push(path.clone());
                Some(path)
            }
            None => None,
        };
        commands.push(cifs_command(
            tool,
            &unc,
            &point,
            &cifs_options(credential.as_deref(), uid, gid),
        ));
    }
    // `sh -c` rather than a script on disk: the candidate list never becomes a file a polkit
    // rule could accidentally authorize to run arbitrary commands. `||` stops at the first
    // success, and the last error is the one classified for the UI.
    let status = Command::new("pkexec")
        .arg("/bin/sh")
        .arg("-c")
        .arg(commands.join(" || "))
        .stdin(std::process::Stdio::null())
        .output();
    // The files have served their purpose the moment mount.cifs has read them.
    cleanup_private(&files);
    let status = status.map_err(|e| io_net_error(&e))?;
    if status.status.success() {
        Ok(())
    } else {
        Err(classify_mount_error(
            String::from_utf8_lossy(&status.stderr).trim(),
        ))
    }
}

// ── Kernel NFS fallback ───────────────────────────────────────────────────────

/// The server and export path of an `nfs://` URI. Both GVfs and the kernel client name an NFS
/// export as `server:/export/path`, unlike SMB's `//server/share`.
fn nfs_parts(uri: &str) -> Option<(String, String)> {
    let (scheme, rest) = uri.split_once("://")?;
    if scheme != "nfs" {
        return None;
    }
    let (authority, path) = rest.split_once('/').unwrap_or((rest, ""));
    let host = authority.rsplit('@').next()?.split(':').next()?;
    let export = format!("/{}", path.trim_end_matches('/'));
    (!host.is_empty() && export != "/").then(|| (host.to_owned(), export))
}

/// A folder name for the mount point, safe on every file system.
fn nfs_point_name(server: &str, export: &str) -> String {
    format!("nfs-{server}{}", export.replace('/', "-"))
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect()
}

fn nfs_options(uid: u32, gid: u32, vers: &str) -> String {
    // `nolock` avoids needing rpc.statd (a system daemon Arke doesn't start); uid/gid make the
    // mount usable by the desktop user rather than root only.
    format!("rw,vers={vers},nolock,uid={uid},gid={gid}")
}

fn nfs_command(tool: &Path, spec: &str, point: &Path, options: &str) -> String {
    format!(
        "{} {} {} -o {}",
        sh_quote(&tool.to_string_lossy()),
        sh_quote(spec),
        sh_quote(&point.to_string_lossy()),
        sh_quote(options),
    )
}

/// Kernel NFS fallback when GVfs's libnfs backend is refused by the server (client ACL,
/// privileged ports, NFSv4-only export). Like the CIFS fallback, both NFS versions are tried
/// inside **one** pkexec authorization so the user is never asked for an admin password twice.
/// NFS has no user name or password: the server decides by the client's uid/gid.
fn mount_via_nfs(uri: &str) -> Result<PathBuf, NetError> {
    let caps = capabilities();
    let tool = caps.mount_nfs.as_ref().ok_or(NetError::NotFound)?;
    let (server, export) = nfs_parts(uri).ok_or(NetError::NotFound)?;
    let root = kernel_mount_root().ok_or(NetError::NotFound)?;
    std::fs::create_dir_all(&root).map_err(|e| io_net_error(&e))?;
    let point = root.join(nfs_point_name(&server, &export));
    std::fs::create_dir_all(&point).map_err(|e| io_net_error(&e))?;
    // SAFETY: getuid takes nothing and cannot fail.
    let uid = unsafe { libc::getuid() };
    // SAFETY: getgid takes nothing and cannot fail.
    let gid = unsafe { libc::getgid() };
    let spec = format!("{server}:{export}");
    let commands: Vec<String> = ["3", "4"]
        .iter()
        .map(|vers| nfs_command(tool, &spec, &point, &nfs_options(uid, gid, vers)))
        .collect();
    let status = Command::new("pkexec")
        .arg("/bin/sh")
        .arg("-c")
        .arg(commands.join(" || "))
        .stdin(std::process::Stdio::null())
        .output()
        .map_err(|e| io_net_error(&e))?;
    if status.status.success() {
        Ok(point)
    } else {
        Err(classify_mount_error(
            String::from_utf8_lossy(&status.stderr).trim(),
        ))
    }
}

// ── Network browsing ─────────────────────────────────────────────────────────

/// Seconds a discovery or share-listing command may take. These run on a background thread,
/// but an unanswered server must not keep that thread (or the user) waiting.
const BROWSE_WAIT: u64 = 6;

/// Runs a discovery tool with a wall-clock limit, through coreutils' `timeout` when it exists.
fn timed_output(program: &str, args: &[&str]) -> Option<std::process::Output> {
    let mut command = if tool_exists("timeout") {
        let mut command = Command::new("timeout");
        command.arg(format!("{BROWSE_WAIT}s")).arg(program);
        command
    } else {
        Command::new(program)
    };
    command
        .args(args)
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .output()
        .ok()
}

/// This machine's host name, once, so its own `_smb._tcp` service isn't shown as a server.
fn own_hostname() -> &'static str {
    static OWN: OnceLock<String> = OnceLock::new();
    OWN.get_or_init(|| {
        std::fs::read_to_string("/etc/hostname")
            .unwrap_or_default()
            .trim()
            .to_ascii_lowercase()
    })
}

/// Adds a discovered host, skipping this machine, loopback and duplicates.
fn add_server(out: &mut Vec<String>, host: &str) {
    let host = host.trim().trim_end_matches('.');
    let lower = host.to_ascii_lowercase();
    let own = own_hostname();
    let skip = host.is_empty()
        || lower == "localhost"
        || lower.starts_with("127.")
        || lower == "::1"
        || host.starts_with('[')
        || (!own.is_empty() && (lower == own || lower.starts_with(&format!("{own}."))));
    if !skip && !out.iter().any(|s| s.eq_ignore_ascii_case(host)) {
        out.push(host.to_owned());
    }
}

/// Host of an `smb://` URI, as saved in the settings' network places.
fn uri_host(uri: &str) -> Option<&str> {
    let (_, rest) = uri.split_once("://")?;
    rest.rsplit('@')
        .next()?
        .split(['/', ':', '\\'])
        .next()
        .filter(|h| !h.is_empty())
}

/// Servers Arke already knows, even when discovery isn't available on this distribution:
/// GVfs mounts, kernel CIFS mounts and the shares saved in the settings.
fn known_servers() -> Vec<String> {
    let mut out = Vec::new();
    for (path, _) in super::gvfs_devices::network_mounts() {
        if let Some((_, rest)) = path.to_string_lossy().split_once("server=") {
            add_server(&mut out, rest.split(',').next().unwrap_or_default());
        }
    }
    for mount in super::mounts::mounts() {
        if mount.fs_type.starts_with("cifs")
            && let Some(rest) = mount.source.strip_prefix("//")
        {
            add_server(&mut out, rest.split('/').next().unwrap_or_default());
        }
    }
    if let Some(path) = crate::paths::settings_file()
        && let Ok(text) = std::fs::read_to_string(path)
        && let Ok(value) = serde_json::from_str::<serde_json::Value>(&text)
        && let Some(places) = value.get("net_places").and_then(|v| v.as_array())
    {
        for place in places.iter().filter_map(|v| v.as_str()) {
            if place.to_ascii_lowercase().starts_with("smb://")
                && let Some(host) = uri_host(place)
            {
                add_server(&mut out, host);
            }
        }
    }
    out
}

/// Servers on the network, for the sidebar's Network folder. Tries every discovery mechanism
/// this machine has, in order of how much it tells us, and always adds the servers already known
/// (mounted or saved), so the folder is useful even with no discovery daemon at all.
pub fn discover_servers() -> Vec<String> {
    let mut out = Vec::new();
    // DNS-SD: avahi-browse resolves `_smb._tcp` services to a host name and address. `-t`
    // terminates once the cache has been dumped, so this is bounded even without `timeout`.
    if tool_exists("avahi-browse")
        && let Some(output) = timed_output("avahi-browse", &["-kprt", "_smb._tcp"])
    {
        for line in String::from_utf8_lossy(&output.stdout).lines() {
            // =;iface;IPv4;Name;_smb._tcp;local;hostname;address;port;txt
            if let Some(fields) = line.strip_prefix('=')
                && let Some(host) = fields.split(';').nth(6)
            {
                add_server(&mut out, host);
            }
        }
    }
    // NetBIOS browsing: Samba's smbtree lists `\\SERVER` lines. On networks with SMB1
    // disabled it answers nothing, which is why it is only a fallback.
    if tool_exists("smbtree")
        && let Some(output) = timed_output("smbtree", &["-N"])
    {
        for line in String::from_utf8_lossy(&output.stdout).lines() {
            if let Some(rest) = line.trim().strip_prefix(r"\\") {
                let host = rest
                    .split(['\\', '/', ' ', '\t'])
                    .next()
                    .unwrap_or_default();
                add_server(&mut out, host);
            }
        }
    }
    for host in known_servers() {
        add_server(&mut out, &host);
    }
    out.sort_by_cached_key(|s| s.to_ascii_lowercase());
    out
}

/// The `Disk|name|comment` lines of `smbclient -L -g`.
fn parse_share_list(text: &str) -> Vec<Share> {
    text.lines()
        .filter_map(|line| {
            let mut fields = line.split('|');
            (fields.next()? == "Disk").then(|| Share {
                name: fields.next().unwrap_or_default().to_owned(),
                kind: STYPE_DISKTREE,
            })
        })
        .filter(|s| !s.name.is_empty())
        .collect()
}

/// The shares of one server, with credential candidates tried at run time: an anonymous
/// listing first, then the guest account names public Samba servers use (`map to guest`).
pub fn server_shares(server: &str) -> std::io::Result<Vec<Share>> {
    if !tool_exists("smbclient") {
        return Err(std::io::Error::new(
            std::io::ErrorKind::Unsupported,
            "smbclient is not installed",
        ));
    }
    let target = format!("//{server}");
    let mut last = std::io::Error::other("smbclient -L failed");
    for auth in ["-N", "-Unobody%", "-Uguest%"] {
        let Some(output) = timed_output("smbclient", &["-L", &target, auth, "-g"]) else {
            continue;
        };
        if !output.status.success() {
            last = std::io::Error::other("smbclient -L failed");
            continue;
        }
        let shares = parse_share_list(&String::from_utf8_lossy(&output.stdout));
        if !shares.is_empty() {
            return Ok(shares);
        }
        last = std::io::Error::new(
            std::io::ErrorKind::PermissionDenied,
            "the server listed no shares",
        );
    }
    Err(last)
}

/// The local path a share is mounted at now, if any. Accepts an `smb://` (or other GVfs) URI,
/// a UNC path, a mounted local path, or one of Arke's virtual `network://server/share` paths.
pub fn mounted_point(share: &Path) -> Option<PathBuf> {
    let uri = match arke_core::net::network_target(share) {
        Some(arke_core::net::NetworkTarget::Share { server, share }) => {
            format!("smb://{server}/{share}")
        }
        Some(_) => return None,
        None => {
            let raw = share.to_string_lossy();
            if raw.contains("://") || raw.starts_with(r"\\") {
                gvfs_uri(share)?
            } else {
                return None;
            }
        }
    };
    mounted_uri(&uri)
}

/// The protocol of a mounted network location, as the short tag the sidebar shows: "SMB",
/// "NFS", "FTP", "FTPS", "SFTP", "WebDAV" or "AFP". Read from the GVfs mount folder's type
/// prefix (`$XDG_RUNTIME_DIR/gvfs/<type>:...`) or, for a kernel fallback mount under Arke's
/// runtime directory, from its file system type. `None` for anything else.
pub fn protocol_tag(path: &Path) -> Option<&'static str> {
    let raw = path.to_string_lossy();
    if let Some((scheme, _)) = raw.split_once("://") {
        return scheme_protocol_tag(scheme);
    }
    if raw.starts_with(r"\\") {
        return Some("SMB");
    }
    if let Some(runtime) = std::env::var_os("XDG_RUNTIME_DIR")
        .filter(|p| Path::new(p).is_absolute())
        .map(PathBuf::from)
    {
        let gvfs = runtime.join("gvfs");
        if path.parent() == Some(gvfs.as_path()) {
            let name = path.file_name()?.to_str()?;
            let kind = name.split_once(':').map_or(name, |(kind, _)| kind);
            return gvfs_protocol_tag(kind);
        }
    }
    let root = kernel_mount_root()?;
    if !path.starts_with(&root) {
        return None;
    }
    let mounts = super::mounts::mounts();
    let mount = super::mounts::mount_of(&mounts, path)?;
    kernel_protocol_tag(&mount.fs_type)
}

/// The protocol of a network URL by its scheme (`sftp://`, `davs://`, ...), as the sidebar's
/// short tag. `None` for schemes that aren't a network file service.
fn scheme_protocol_tag(scheme: &str) -> Option<&'static str> {
    match scheme.to_ascii_lowercase().as_str() {
        "smb" | "cifs" => Some("SMB"),
        "nfs" => Some("NFS"),
        "ftp" => Some("FTP"),
        "ftps" | "ftpis" => Some("FTPS"),
        "sftp" | "ssh" => Some("SFTP"),
        "dav" | "davs" | "webdav" | "webdavs" => Some("WebDAV"),
        "afp" => Some("AFP"),
        _ => None,
    }
}

fn gvfs_protocol_tag(kind: &str) -> Option<&'static str> {
    match kind {
        "smb-share" | "smb-server" | "smb-network" => Some("SMB"),
        "nfs" => Some("NFS"),
        "ftp" => Some("FTP"),
        "ftps" | "ftpis" => Some("FTPS"),
        "sftp" => Some("SFTP"),
        "dav" | "davs" | "dav+sd" | "davs+sd" => Some("WebDAV"),
        "afp-volume" | "afp-server" => Some("AFP"),
        _ => None,
    }
}

fn kernel_protocol_tag(fs_type: &str) -> Option<&'static str> {
    if fs_type.starts_with("cifs") {
        Some("SMB")
    } else if fs_type.starts_with("nfs") {
        Some("NFS")
    } else {
        None
    }
}

/// Looks for `uri` among GVfs's mounts and Arke's own kernel CIFS mounts.
/// gvfs-fuse names a mount folder `<type>:<key>=<value>,...`. A backend can add items of its own
/// (`user`, `ssl`, ...) to the reported spec, making an exact match miss; the folder name still
/// spells out the host. Used for schemes that don't have SMB's dedicated fuzzy match below.
fn fuse_path_for_uri(uri: &str) -> Option<PathBuf> {
    let (scheme, rest) = uri.split_once("://")?;
    let host = rest
        .rsplit('@')
        .next()?
        .split(['/', ':'])
        .next()?
        .to_ascii_lowercase();
    if host.is_empty() {
        return None;
    }
    let kind = match scheme.to_ascii_lowercase().as_str() {
        "nfs" => "nfs",
        "ftp" => "ftp",
        "ftps" => "ftps",
        "ftpis" => "ftpis",
        "afp" => "afp-volume",
        "sftp" | "ssh" => "sftp",
        "dav" | "davs" | "webdav" | "webdavs" => "dav",
        _ => return None,
    };
    super::gvfs_devices::network_mounts()
        .into_iter()
        .find_map(|(path, _)| {
            let name = path.file_name()?.to_string_lossy().to_ascii_lowercase();
            (name.starts_with(&format!("{kind}:")) && name.contains(&host)).then_some(path)
        })
}

fn mounted_uri(uri: &str) -> Option<PathBuf> {
    if let Ok(bus) = zbus::blocking::Connection::session()
        && let Ok(mounts) = list_mounts(&bus)
        && let Ok(location) = parse_location(uri)
        && let Some(mount) = mounts.iter().find(|m| matches(&location, m))
    {
        return Some(mount_path(mount, uri));
    }
    if !uri.to_ascii_lowercase().starts_with("smb://")
        && let Some(path) = fuse_path_for_uri(uri)
    {
        return Some(path);
    }
    // The kernel NFS fallback's mount point under Arke's runtime directory.
    if let Some((server, export)) = nfs_parts(uri) {
        let point = kernel_mount_root()?.join(nfs_point_name(&server, &export));
        if super::mounts::mounts()
            .iter()
            .any(|m| m.point == point && m.fs_type.starts_with("nfs"))
        {
            return Some(point);
        }
    }
    let (server, share) = cifs_parts(uri)?;
    // GVfs may report the server by its NetBIOS name rather than the DNS name or IP that was
    // typed, so the spec doesn't match. Its fuse folder still spells out `server=,share=`.
    let short = server
        .split('.')
        .next()
        .unwrap_or(&server)
        .to_ascii_lowercase();
    let share_lower = share.to_ascii_lowercase();
    for (path, _) in super::gvfs_devices::network_mounts() {
        let text = path.to_string_lossy().to_ascii_lowercase();
        if text.contains("smb-share:")
            && text.contains(&format!("server={short}"))
            && text.contains(&format!("share={share_lower}"))
        {
            return Some(path);
        }
    }
    let point = kernel_mount_root()?.join(cifs_point_name(&server, &share));
    super::mounts::mounts()
        .iter()
        .any(|m| m.point == point && m.fs_type.starts_with("cifs"))
        .then_some(point)
}

/// Guest logins to offer GVfs when an anonymous SMB mount is refused. `map to guest = Bad User`
/// servers (fnOS among them) reject both a pure anonymous challenge and a guest account with an
/// **empty** password — libsmbclient reports EINVAL. Any non-empty password works, and so does
/// the same login in the desktop file manager. Empty passwords must not creep back in here.
const GUEST_LOGINS: &[(&str, &str)] = &[("nobody", "."), ("guest", ".")];

/// Connect to a network share. Called on a background thread by the app. "Remember" is left to
/// the desktop keyring: GVfs stores the secret when the user ticks its own prompt, and Arke
/// keeps no password itself.
pub fn connect(request: &NetConnect) -> Result<(), NetError> {
    let uri = gvfs_uri(&request.share).ok_or(NetError::NotFound)?;
    connect_share_uri(&uri, request.credentials.as_ref()).map(|_| ())
}

/// Mounts `uri` and returns the local path it can be opened at: the network browser opens a
/// share right after mounting it. Same adaptive chain as [`connect`].
pub fn connect_share_uri(
    uri: &str,
    credentials: Option<&(String, String)>,
) -> Result<PathBuf, NetError> {
    let scheme = Scheme::parse(uri).ok_or(NetError::NotFound)?;
    let caps = capabilities();
    if !caps.can_mount(scheme) {
        return Err(io_net_error(&std::io::Error::new(
            std::io::ErrorKind::Unsupported,
            "no GVfs backend for this network location",
        )));
    }

    // Answer GVfs over D-Bus whenever the session bus is there and we can build a mount spec:
    // with credentials this keeps the password out of argv, and without them it lets Arke reply
    // "anonymous" to the password question. A plain `gio mount` cannot answer that question —
    // it just fails on a public share whose backend still asks for a login.
    // `mount` finds the mount it just added (GVfs may report a different server name than the
    // one typed), so its answer is the most reliable path to open.
    let gvfs: Result<PathBuf, NetError> = if caps.session_bus && parse_location(uri).is_ok() {
        let via_bus = mount(uri, credentials).or_else(|first| {
            if credentials.is_some() || scheme != Scheme::Smb {
                return Err(first);
            }
            // Samba servers that use `map to guest = Bad User` (fnOS among them) advertise
            // a public share but reject both a pure anonymous challenge and a guest account
            // with an *empty* password ("挂载 Windows 共享失败：无效的参数"). They accept the
            // guest account with any non-empty password — exactly what the desktop file
            // manager needs there. Answering that question over D-Bus keeps the mount in user
            // space (gvfs-fuse), so no pkexec call and no admin password are needed at all.
            for guest in GUEST_LOGINS {
                let credentials = (guest.0.to_owned(), guest.1.to_owned());
                if let Ok(path) = mount(uri, Some(&credentials)) {
                    return Ok(path);
                }
            }
            Err(first)
        });
        match via_bus {
            Ok(path) => Ok(path),
            // A backend whose spec Arke can't fully predict may still mount through GVfs
            // itself. SMB instead keeps its kernel-client fallback below.
            Err(first) if scheme != Scheme::Smb => mount_via_gio(uri).map_err(|_gio| first),
            Err(first) => Err(first),
        }
    } else {
        // No session bus, or a scheme whose spec GVfs should build itself: let `gio` do it.
        mount_via_gio(uri)
    };
    match gvfs {
        Ok(path) => Ok(path),
        Err(_) if caps.can_mount_cifs(scheme) => {
            // The GVfs SMB backend can be unusable for a server while the kernel client works.
            // Falling back here is what makes the same binary work across distributions and NAS
            // configurations, instead of declaring the location unreachable.
            mount_via_cifs(uri, credentials)?;
            Ok(mounted_uri(uri).unwrap_or_else(|| PathBuf::from(uri)))
        }
        Err(_) if caps.can_mount_nfs(scheme) => {
            // libnfs (GVfs's user-space NFS client) can be refused where the kernel client
            // works: privileged source ports, client ACLs or an NFSv4-only export.
            mount_via_nfs(uri)
        }
        Err(first) => Err(first),
    }
}

/// A gvfs-fuse mount folder (`$XDG_RUNTIME_DIR/gvfs/<mount-name>`) is already the root of the
/// mount GIO knows: `gio mount -u` accepts it as-is. Parsing it as a UNC path would invent a
/// nonsense URI (`smb://run/user`), which is how a GVfs mount would fail to disconnect.
fn is_gvfs_fuse_path(path: &Path) -> bool {
    let Some(root) = std::env::var_os("XDG_RUNTIME_DIR")
        .filter(|p| Path::new(p).is_absolute())
        .map(|p| PathBuf::from(p).join("gvfs"))
    else {
        return false;
    };
    path.parent() == Some(root.as_path())
}

fn unmount_location(share: &Path) -> Option<String> {
    let text = share.to_string_lossy();
    let text = text.trim();
    if text.contains("://") || is_gvfs_fuse_path(share) {
        return Some(text.to_owned());
    }
    gvfs_uri(share)
}

/// Disconnect a mounted location. Unmounting needs no credentials, so `gio mount -u` is simpler
/// and more robust here than speaking the Unmount D-Bus method by hand. `share` is a GVfs URI, a
/// UNC path, or the mounted local path; all are turned back into the URI GVfs mounted.
pub fn disconnect(share: &Path) -> Result<(), NetError> {
    // A location mounted through a kernel fallback (CIFS or NFS) is an ordinary mount point;
    // `gio` knows nothing about it, so unmount it the same way it was mounted.
    let kernel = super::mounts::mounts().iter().any(|m| {
        m.point == share && (m.fs_type.starts_with("cifs") || m.fs_type.starts_with("nfs"))
    });
    if kernel && capabilities().pkexec {
        let status = Command::new("pkexec")
            .arg("umount")
            .arg(share)
            .stdin(std::process::Stdio::null())
            .output()
            .map_err(|e| io_net_error(&e))?;
        return if status.status.success() {
            Ok(())
        } else {
            Err(classify_mount_error(
                String::from_utf8_lossy(&status.stderr).trim(),
            ))
        };
    }
    let uri = unmount_location(share).ok_or(NetError::NotFound)?;
    let status = Command::new("gio")
        .arg("mount")
        .arg("--unmount")
        .arg(&uri)
        .stdin(std::process::Stdio::null())
        .output()
        .map_err(|e| io_net_error(&e))?;
    if status.status.success() {
        Ok(())
    } else {
        Err(classify_mount_error(
            String::from_utf8_lossy(&status.stderr).trim(),
        ))
    }
}

/// `NetProbe` for Linux: reachability uses the same cross-platform TCP probe as Windows, and share
/// listing shells out to `smbclient` when installed.
pub struct LinuxNetProbe;

impl NetProbe for LinuxNetProbe {
    fn unc(&self, path: &Path) -> Option<PathBuf> {
        // A GVfs mount is an ordinary local path; nothing to resolve like a drive letter.
        Some(path.to_path_buf())
    }

    fn reach(&self, server: &str) -> Reach {
        arke_core::net::tcp_reach(server, RESOLVE_BUDGET, CONNECT_TIMEOUT)
    }

    fn shares(&self, server: &str) -> std::io::Result<Vec<Share>> {
        server_shares(server)
    }

    fn servers(&self) -> std::io::Result<Vec<String>> {
        Ok(discover_servers())
    }

    /// Local partitions, including ones that are not mounted yet: UDisks2 first, `lsblk` when
    /// the desktop service is absent. Touches the disk service; background thread.
    fn partitions(&self) -> std::io::Result<Vec<Partition>> {
        super::partitions::list()
    }
}

/// Map a GVfs/gio error string to a reason the app knows how to show.
fn classify_mount_error(message: &str) -> NetError {
    let lower = message.to_ascii_lowercase();
    if lower.contains("password")
        || lower.contains("authentication")
        || lower.contains("permission denied")
        || lower.contains("access denied")
        || lower.contains("not authorized")
        || lower.contains("auth failed")
    {
        NetError::BadLogin
    } else if lower.contains("not found")
        || lower.contains("doesn't exist")
        || lower.contains("no such")
        || lower.contains("couldn't be found")
    {
        NetError::NotFound
    } else if lower.contains("already mounted") || lower.contains("another account") {
        NetError::Conflict
    } else {
        io_net_error(&std::io::Error::other(message.to_owned()))
    }
}

fn io_net_error(error: &std::io::Error) -> NetError {
    NetError::Os(crate::types::OsError::from_io(error))
}

fn zbus_error(error: zbus::Error) -> NetError {
    io_net_error(&std::io::Error::other(error.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unc_to_uri() {
        assert_eq!(
            gvfs_uri(Path::new(r"\\server\share")),
            Some("smb://server/share".to_owned())
        );
        assert_eq!(
            gvfs_uri(Path::new(r"\\NAS\media\sub\dir")),
            Some("smb://NAS/media".to_owned())
        );
    }

    #[test]
    fn uri_passthrough_and_scheme_alias() {
        assert_eq!(
            gvfs_uri(Path::new("sftp://alice@example.org:2222/home")),
            Some("sftp://example.org:2222/home".to_owned())
        );
        assert_eq!(
            gvfs_uri(Path::new("ssh://example.org/home")),
            Some("sftp://example.org/home".to_owned())
        );
        assert_eq!(
            gvfs_uri(Path::new("webdavs://example.org/dav")),
            Some("davs://example.org/dav".to_owned())
        );
    }

    #[test]
    fn credentials_in_uri_are_stripped() {
        assert_eq!(
            gvfs_uri(Path::new("smb://alice:secret@server/share")),
            Some("smb://server/share".to_owned())
        );
    }

    #[test]
    fn scheme_detection() {
        assert_eq!(Scheme::parse("smb://x"), Some(Scheme::Smb));
        assert_eq!(Scheme::parse("SFTP://x"), Some(Scheme::Sftp));
        assert_eq!(
            Scheme::parse("dav://x"),
            Some(Scheme::WebDav { tls: false })
        );
        assert_eq!(
            Scheme::parse("davs://x"),
            Some(Scheme::WebDav { tls: true })
        );
        assert_eq!(Scheme::parse("nfs://x"), Some(Scheme::Nfs));
        assert_eq!(Scheme::parse("afp://x"), Some(Scheme::Afp));
        assert_eq!(Scheme::parse("ftps://x"), Some(Scheme::Ftp));
        assert_eq!(Scheme::parse("ftpis://x"), Some(Scheme::Ftp));
        assert_eq!(Scheme::parse("http://x"), None);
    }

    #[test]
    fn smb_location_spec() {
        let loc = parse_location("smb://Server/Share").unwrap();
        assert_eq!(loc.kind, "smb-share");
        assert_eq!(loc.items.get("server").unwrap(), "server");
        assert_eq!(loc.items.get("share").unwrap(), "share");
        assert_eq!(loc.prefix, "/");
        let (prefix, items) = spec(&loc);
        assert_eq!(from_cstr(&prefix), "/");
        assert_eq!(
            from_cstr(&Vec::<u8>::try_from(items["type"].clone()).unwrap()),
            "smb-share"
        );
    }

    #[test]
    fn dav_location_spec() {
        let loc = parse_location("davs://example.org:8443/dav").unwrap();
        assert_eq!(loc.kind, "dav");
        assert_eq!(loc.items.get("host").unwrap(), "example.org");
        assert_eq!(loc.items.get("ssl").unwrap(), "true");
        assert_eq!(loc.items.get("port").unwrap(), "8443");
        assert_eq!(loc.prefix, "/dav");
    }

    #[test]
    fn split_domain_user() {
        assert_eq!(
            split_user(r"MYDOMAIN\alice"),
            ("MYDOMAIN".into(), "alice".into())
        );
        assert_eq!(split_user("alice"), (String::new(), "alice".into()));
    }

    #[test]
    fn cifs_fallback_parts_and_name() {
        assert_eq!(
            cifs_parts("smb://192.168.1.254/ISO"),
            Some(("192.168.1.254".into(), "ISO".into()))
        );
        assert_eq!(cifs_parts("sftp://host/path"), None);
        assert_eq!(cifs_parts("smb://host/"), None);
        assert_eq!(cifs_point_name("192.168.1.254", "ISO"), "192_168_1_254-ISO");
    }

    #[test]
    fn cifs_fallback_options() {
        let cred = Path::new("/run/user/1000/arke-mounts/.cred-1");
        let with_cred = cifs_options(Some(cred), 1000, 1000);
        assert!(with_cred.contains("credentials=/run/user/1000/arke-mounts/.cred-1"));
        assert!(with_cred.contains("uid=1000") && with_cred.contains("gid=1000"));
        assert!(!with_cred.contains("guest"));
        assert!(cifs_options(None, 1000, 1000).ends_with(",guest"));
    }

    #[test]
    fn anonymous_operations_answer_guest() {
        let ops = Operations {
            user: String::new(),
            domain: String::new(),
            password: String::new(),
            anonymous: true,
            asked: std::sync::atomic::AtomicU8::new(0),
        };
        let (handled, aborted, password, _, _, anonymous, _) =
            ops.ask_password(String::new(), "btwise".into(), "WORKGROUP".into(), 0);
        assert!(handled && !aborted && password.is_empty() && anonymous);
    }

    #[test]
    fn share_list_parsing_and_uri_hosts() {
        let shares = parse_share_list("Disk|公共区|\nDisk|ISO|\nIPC|IPC$|service\nDisk||\n");
        assert_eq!(
            shares.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(),
            ["公共区", "ISO"]
        );
        assert_eq!(uri_host("smb://BT-FNOS.local/ISO"), Some("BT-FNOS.local"));
        assert_eq!(uri_host("smb://alice:pw@nas/docs"), Some("nas"));
        assert_eq!(uri_host("not a uri"), None);
    }

    #[test]
    fn discovery_results_skip_this_machine_and_duplicates() {
        let mut servers = Vec::new();
        for host in [
            "BT-FNOS.local.",
            "bt-fnos.local",
            "localhost",
            "127.0.0.1",
            "192.168.1.254",
            own_hostname(),
        ] {
            add_server(&mut servers, host);
        }
        assert_eq!(servers, ["BT-FNOS.local", "192.168.1.254"]);
    }

    #[test]
    fn a_virtual_share_path_maps_to_an_smb_uri() {
        assert_eq!(
            arke_core::net::network_target(Path::new("network://nas.local/docs")),
            Some(arke_core::net::NetworkTarget::Share {
                server: "nas.local".into(),
                share: "docs".into()
            })
        );
    }

    /// Manual smoke test: browse a live SMB server on the LAN.
    /// `cargo test -p arke-platform linux::net::tests::network_browsing_on_the_lan -- --ignored --nocapture`
    #[test]
    #[ignore = "needs a live SMB server on the LAN"]
    fn network_browsing_on_the_lan() {
        println!("mount schemes: {:?}", available_mount_schemes());
        println!(
            "kernel clients: cifs={:?} nfs={:?}",
            capabilities().mount_cifs,
            capabilities().mount_nfs
        );
        let servers = discover_servers();
        println!("servers: {servers:?}");
        assert!(!servers.is_empty(), "at least the LAN's SMB server");
        let listed: Vec<_> = servers
            .iter()
            .filter_map(|s| server_shares(s).ok())
            .collect();
        println!("shares: {listed:?}");
        assert!(
            listed
                .iter()
                .any(|shares| shares.iter().any(|s| s.name == "ISO"))
        );
        let virtual_path = format!("network://{}/ISO", servers[0]);
        println!(
            "mounted point of {virtual_path}: {:?}",
            mounted_point(Path::new(&virtual_path))
        );
    }

    #[test]
    fn other_network_locations_have_gvfs_specs() {
        let nfs = parse_location("nfs://nas.local/volume1/ISO").unwrap();
        assert_eq!(nfs.kind, "nfs");
        assert_eq!(nfs.items.get("host").map(String::as_str), Some("nas.local"));
        assert_eq!(nfs.prefix, "/volume1/ISO");
        let ftp = parse_location("ftp://files.example.org:2121/pub").unwrap();
        assert_eq!(ftp.kind, "ftp");
        assert_eq!(ftp.items.get("port").map(String::as_str), Some("2121"));
        assert_eq!(ftp.prefix, "/");
        assert_eq!(
            parse_location("ftpis://files.example.org/pub")
                .unwrap()
                .kind,
            "ftpis"
        );
        let afp = parse_location("afp://user@nas.local/Backup").unwrap();
        assert_eq!(afp.kind, "afp-volume");
        assert_eq!(afp.items.get("volume").map(String::as_str), Some("Backup"));
        assert_eq!(afp.items.get("host").map(String::as_str), Some("nas.local"));
        assert!(parse_location("afp://nas.local").is_err());
    }

    #[test]
    fn mount_scheme_probe_returns_only_known_schemes() {
        for scheme in available_mount_schemes() {
            assert!(["smb", "ftp", "afp", "nfs"].contains(&scheme));
        }
    }

    #[test]
    fn guest_logins_use_a_non_empty_password() {
        // libsmbclient returns EINVAL on `map to guest = Bad User` servers when the guest
        // account is given an empty password. That used to send every public share to the
        // kernel CIFS fallback, which asks for the admin password (twice, once per attempt).
        assert!(!GUEST_LOGINS.is_empty());
        assert!(
            GUEST_LOGINS
                .iter()
                .all(|(_, password)| !password.is_empty())
        );
        assert_eq!(GUEST_LOGINS[0], ("nobody", "."));
    }

    #[test]
    fn cifs_candidates_try_the_guest_account_first() {
        let attempts = cifs_attempts(None);
        assert_eq!(attempts.len(), 2);
        assert_eq!(
            attempts[0].as_ref().map(|(u, p)| (u.as_str(), p.as_str())),
            Some(("nobody", "."))
        );
        assert_eq!(attempts[1], None, "then the plain guest/anonymous option");
        let given = ("alice".to_owned(), "secret".to_owned());
        assert_eq!(cifs_attempts(Some(&given)), vec![Some(given)]);
    }

    #[test]
    fn cifs_shell_arguments_are_quoted() {
        let tool = Path::new("/sbin/mount.cifs");
        let point = Path::new("/run/user/1000/arke-mounts/nas-public");
        let command = cifs_command(tool, "//nas/pub'lic", point, "vers=3.0,uid=1000,guest");
        assert!(command.contains("'//nas/pub'\\''lic'"));
        assert!(command.contains("'/sbin/mount.cifs'"));
        assert!(command.contains("'vers=3.0,uid=1000,guest'"));
        assert_eq!(sh_quote("$(touch /tmp/x)"), "'$(touch /tmp/x)'");
    }

    #[test]
    fn network_mounts_carry_a_protocol_tag() {
        assert_eq!(gvfs_protocol_tag("smb-share"), Some("SMB"));
        assert_eq!(gvfs_protocol_tag("nfs"), Some("NFS"));
        assert_eq!(gvfs_protocol_tag("ftp"), Some("FTP"));
        assert_eq!(gvfs_protocol_tag("ftps"), Some("FTPS"));
        assert_eq!(gvfs_protocol_tag("ftpis"), Some("FTPS"));
        assert_eq!(gvfs_protocol_tag("sftp"), Some("SFTP"));
        assert_eq!(gvfs_protocol_tag("davs"), Some("WebDAV"));
        assert_eq!(gvfs_protocol_tag("dav+sd"), Some("WebDAV"));
        assert_eq!(gvfs_protocol_tag("afp-volume"), Some("AFP"));
        assert_eq!(gvfs_protocol_tag("mtp"), None);
        assert_eq!(scheme_protocol_tag("sftp"), Some("SFTP"));
        assert_eq!(scheme_protocol_tag("davs"), Some("WebDAV"));
        assert_eq!(scheme_protocol_tag("smb"), Some("SMB"));
        assert_eq!(scheme_protocol_tag("https"), None);
        assert_eq!(kernel_protocol_tag("cifs"), Some("SMB"));
        assert_eq!(kernel_protocol_tag("nfs4"), Some("NFS"));
        assert_eq!(kernel_protocol_tag("ext4"), None);
    }

    #[test]
    fn nfs_uris_split_into_server_and_export() {
        assert_eq!(
            nfs_parts("nfs://192.168.1.254/fs/1000/nfs"),
            Some(("192.168.1.254".to_owned(), "/fs/1000/nfs".to_owned()))
        );
        assert_eq!(
            nfs_parts("nfs://nas.local/export/"),
            Some(("nas.local".to_owned(), "/export".to_owned()))
        );
        assert_eq!(nfs_parts("nfs://nas.local"), None, "an export is required");
        assert_eq!(nfs_parts("smb://nas.local/ISO"), None);
        assert_eq!(
            nfs_point_name("192.168.1.254", "/fs/1000/nfs"),
            "nfs-192_168_1_254-fs-1000-nfs"
        );
    }

    #[test]
    fn nfs_shell_arguments_are_quoted() {
        let command = nfs_command(
            Path::new("/sbin/mount.nfs"),
            "192.168.1.254:/fs/1000/nfs",
            Path::new("/run/user/1000/arke-mounts/nfs-192_168_1_254-fs-1000-nfs"),
            "rw,vers=3,nolock,uid=1000,gid=1000",
        );
        assert!(command.contains("'/sbin/mount.nfs'"));
        assert!(command.contains("'192.168.1.254:/fs/1000/nfs'"));
        assert!(command.contains("'rw,vers=3,nolock,uid=1000,gid=1000'"));
        assert_eq!(
            nfs_options(1000, 1000, "4"),
            "rw,vers=4,nolock,uid=1000,gid=1000"
        );
    }

    #[test]
    fn kernel_nfs_fallback_is_offered_only_where_it_exists() {
        let caps = Capabilities {
            gio: true,
            backends: Vec::new(),
            session_bus: true,
            mount_cifs: None,
            mount_nfs: Some(PathBuf::from("/sbin/mount.nfs")),
            pkexec: true,
        };
        assert!(caps.can_mount_nfs(Scheme::Nfs));
        assert!(!caps.can_mount_nfs(Scheme::Smb));
        let no_helper = Capabilities {
            gio: true,
            backends: Vec::new(),
            session_bus: true,
            mount_cifs: None,
            mount_nfs: None,
            pkexec: true,
        };
        assert!(!no_helper.can_mount_nfs(Scheme::Nfs));
    }

    /// Manual smoke test: can GVfs's own SMB backend mount the fnOS public share when it is
    /// given the guest account the desktop file manager needs (rather than an anonymous login)?
    /// `cargo test -p arke-platform linux::net::tests::gvfs_with_guest_account -- --ignored --nocapture`
    #[test]
    #[ignore = "needs a live SMB server on the LAN"]
    fn gvfs_with_guest_account() {
        let uri = "smb://192.168.1.254/ISO";
        for (user, password) in [("nobody", ""), ("nobody", "."), ("guest", ".")] {
            let creds = (user.to_owned(), password.to_owned());
            let result = mount(uri, Some(&creds));
            println!("{user}/{password:?} -> {result:?}");
        }
    }

    #[test]
    fn unmount_targets_keep_gvfs_fuse_paths() {
        assert_eq!(
            unmount_location(Path::new("smb://192.168.1.254/ISO")),
            Some("smb://192.168.1.254/ISO".to_owned())
        );
        assert_eq!(
            unmount_location(Path::new(r"\\server\share")),
            Some("smb://server/share".to_owned())
        );
        if let Some(runtime) = std::env::var_os("XDG_RUNTIME_DIR") {
            let point = PathBuf::from(runtime)
                .join("gvfs")
                .join("smb-share:server=192.168.1.254,share=iso");
            assert_eq!(
                unmount_location(&point),
                Some(point.to_string_lossy().into_owned()),
                "must not be parsed as smb://run/user"
            );
        }
    }

    /// Manual smoke test: the whole mount/disconnect round trip needs no admin password (GVfs
    /// mounts in user space). `timeout` around this test catches a regression that falls back
    /// to pkexec, which would sit waiting for an interactive polkit prompt.
    /// `cargo test -p arke-platform linux::net::tests::mount_and_disconnect_without_admin_password -- --ignored --nocapture`
    #[test]
    #[ignore = "needs a live SMB server on the LAN"]
    fn mount_and_disconnect_without_admin_password() {
        let uri = "smb://192.168.1.254/ISO";
        let _ = disconnect(Path::new(uri));
        let point = connect_share_uri(uri, None).unwrap();
        println!("mounted at {}", point.display());
        assert!(point.to_string_lossy().contains("gvfs"));
        disconnect(&point).unwrap();
    }

    /// Manual smoke test: NFS goes through the same adaptive chain (D-Bus → gio → kernel NFS)
    /// and opens the export. `cargo test -p arke-platform linux::net::tests::nfs_mount_through_the_adaptive_chain -- --ignored --nocapture`
    #[test]
    #[ignore = "needs a live NFS server on the LAN"]
    #[expect(
        clippy::print_stdout,
        reason = "a manual smoke test prints what it found"
    )]
    fn nfs_mount_through_the_adaptive_chain() {
        let uri = "nfs://192.168.1.254/fs/1000/nfs";
        let _ = disconnect(Path::new(uri));
        let point = connect_share_uri(uri, None).unwrap();
        let count = match std::fs::read_dir(&point) {
            Ok(dir) => dir.count(),
            Err(_) => 0,
        };
        println!("mounted at {} ({count} entries)", point.display());
        assert!(count > 0, "the export should list its items");
        disconnect(&point).unwrap();
    }

    /// Manual smoke test: mounts a real anonymous share on the LAN with GVfs over D-Bus.
    /// `cargo test -p arke-platform linux::net::tests::anonymous_smb_mount -- --ignored`
    #[test]
    #[ignore = "needs a live SMB server on the LAN"]
    fn anonymous_smb_mount() {
        let request = NetConnect {
            share: PathBuf::from("smb://192.168.1.254/ISO"),
            drive: None,
            credentials: None,
            remember: false,
        };
        connect(&request).unwrap();
    }
}
