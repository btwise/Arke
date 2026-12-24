#!/usr/bin/env bash
# One command from a fresh clone to Linux packages: checks the system, installs what is
# missing (build libraries, rustup, cargo-about, nFPM), then compiles and packages Arke
# through `cargo xtask build`, which runs bundle.sh and writes the .sha256 files.
#
#   packaging/linux/build-from-source.sh [options]
#
# Options:
#   --channel <rc|stable|nightly>  release channel to build (default: rc)
#   --number <N>                   RC number (default: one past the local v*-rc.* tags)
#   --arch <x86_64|aarch64>        target architecture (default: this machine's)
#   --jobs <N>                     parallel build jobs (CARGO_BUILD_JOBS)
#   --fast                         release-fast profile (no fat LTO; not for releasing)
#   --skip-deps                    don't check/install the system libraries
#   --skip-tools                   don't install cargo-about/nFPM (only check that they exist)
#   --keep-changesets              stable only: stop if changesets are pending instead of
#                                  running `cargo xtask version` automatically
#   --check                        only check the environment and exit
#   -h, --help                     show this help
#
# Environment:
#   ARKE_GH_PROXY                  prefix for GitHub downloads, e.g. https://gh-proxy.com/
#   ARKE_CARGO_ABOUT_VERSION       cargo-about release to fetch (default: 0.9.3)
#   ARKE_NFPM_VERSION              nFPM release to fetch (default: 2.49.1)
#
# Packages land in dist/ (dist-fast/ with --fast). Works on Debian/Ubuntu/Kylin (apt), Fedora/
# RHEL/AlmaLinux/Rocky (dnf), Arch (pacman) and openSUSE (zypper); a missing package manager
# or library stops with the list of what to install. For release builds that must run on the
# oldest supported systems build on glibc 2.30+ (our release workflow uses Ubuntu 20.04).
set -euo pipefail

ROOT=$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)
cd "$ROOT"

channel=rc
number=
arch=
jobs=
fast=0
skip_deps=0
skip_tools=0
keep_changesets=0
check_only=0

say() { printf '\033[1;34m==>\033[0m %s\n' "$*"; }
warn() { printf '\033[1;33mwarning:\033[0m %s\n' "$*" >&2; }
die() { printf '\033[1;31merror:\033[0m %s\n' "$*" >&2; exit 1; }

usage() {
    sed -n '2,/^set -euo pipefail/p' "$0" | sed 's/^# \{0,1\}//; /^set -euo pipefail/d'
}

while [ "$#" -gt 0 ]; do
    case "$1" in
        --channel)
            [ "$#" -ge 2 ] || die "--channel needs a value (rc, stable, nightly)"
            channel=$2
            shift 2
            ;;
        --number)
            [ "$#" -ge 2 ] || die "--number needs an RC number"
            number=$2
            shift 2
            ;;
        --arch)
            [ "$#" -ge 2 ] || die "--arch needs a value (x86_64, aarch64)"
            arch=$2
            shift 2
            ;;
        --jobs)
            [ "$#" -ge 2 ] || die "--jobs needs a number"
            jobs=$2
            shift 2
            ;;
        --fast) fast=1; shift ;;
        --skip-deps) skip_deps=1; shift ;;
        --skip-tools) skip_tools=1; shift ;;
        --keep-changesets) keep_changesets=1; shift ;;
        --check) check_only=1; shift ;;
        -h | --help)
            usage
            exit 0
            ;;
        *) die "unknown option $1 (try --help)" ;;
    esac
done

case "$channel" in
    rc | stable | nightly) ;;
    *) die "unknown channel $channel (rc, stable or nightly)" ;;
esac
if [ -n "$number" ] && ! [[ "$number" =~ ^[0-9]+$ ]]; then
    die "--number must be a number, got $number"
fi
if [ -n "$jobs" ] && ! [[ "$jobs" =~ ^[0-9]+$ ]]; then
    die "--jobs must be a number, got $jobs"
fi

if [ -z "$arch" ]; then
    case "$(uname -m)" in
        x86_64 | amd64) arch=x86_64 ;;
        aarch64 | arm64) arch=aarch64 ;;
        *) die "unsupported machine $(uname -m); pass --arch x86_64 or aarch64" ;;
    esac
fi
case "$arch" in
    x86_64 | aarch64) ;;
    *) die "unknown --arch $arch (x86_64 or aarch64)" ;;
esac

export PATH="$HOME/.cargo/bin:$HOME/.local/bin:/usr/local/bin:$PATH"

work=$(mktemp -d "${TMPDIR:-/tmp}/arke-build.XXXXXX")
trap 'rm -rf "$work"' EXIT INT TERM

# ---------------------------------------------------------------- environment

os_name=$( ( . /etc/os-release 2>/dev/null && printf '%s' "${PRETTY_NAME:-${NAME:-Linux}}" ) || uname -s)
glibc=$(getconf GNU_LIBC_VERSION 2>/dev/null | awk '{print $2}' || true)
if [ -z "$glibc" ]; then
    glibc=$(ldd --version 2>/dev/null | head -n 1 | awk '{print $NF}' || true)
fi
glibc=${glibc:-unknown}

pkg_manager=none
for candidate in apt-get dnf yum pacman zypper; do
    if command -v "$candidate" >/dev/null 2>&1; then
        pkg_manager=$candidate
        break
    fi
done

say "system: $os_name ($(uname -m)), glibc $glibc, package manager: $pkg_manager"
say "target: Arke $channel${number:+ #$number}, $arch; toolchain pinned: $(sed -n 's/^channel *= *"\(.*\)"/\1/p' rust-toolchain.toml 2>/dev/null || true)"
if [ -n "$(git status --porcelain 2>/dev/null || true)" ]; then
    warn "the working tree has uncommitted changes; they will be included in the build"
fi

# The build libraries GPUI links (mirrors packaging/linux/build-deps.sh).
required_commands="git gcc g++ make pkg-config tar gzip zstd curl objdump"
required_pkgs="xcb xkbcommon xkbcommon-x11 x11-xcb fontconfig freetype2 wayland-client vulkan openssl zlib alsa gstreamer-1.0 gstreamer-video-1.0"

deps_missing=()
check_deps() {
    deps_missing=()
    local c m
    for c in $required_commands; do
        command -v "$c" >/dev/null 2>&1 || deps_missing+=("command:$c")
    done
    if command -v pkg-config >/dev/null 2>&1; then
        for m in $required_pkgs; do
            pkg-config --exists "$m" 2>/dev/null || deps_missing+=("pkg-config:$m")
        done
    fi
}

run_root() {
    if [ "$(id -u)" -eq 0 ]; then
        "$@"
    elif command -v sudo >/dev/null 2>&1; then
        sudo "$@"
    else
        die "root is needed to install packages; run as root or install them by hand"
    fi
}

install_deps() {
    case "$pkg_manager" in
        apt-get)
            run_root env DEBIAN_FRONTEND=noninteractive sh "$ROOT/packaging/linux/build-deps.sh"
            ;;
        dnf | yum)
            run_root sh "$ROOT/packaging/linux/build-deps.sh"
            ;;
        pacman)
            run_root pacman -Sy --needed --noconfirm base-devel git pkgconf tar gzip zstd curl \
                alsa-lib fontconfig freetype2 wayland libxkbcommon libxkbcommon-x11 libxcb \
                vulkan-headers vulkan-icd-loader openssl gstreamer gst-plugins-base-libs
            ;;
        zypper)
            run_root zypper --non-interactive install --no-recommends gcc gcc-c++ make pkg-config \
                git tar gzip zstd curl alsa-lib-devel fontconfig-devel freetype2-devel \
                wayland-devel libxkbcommon-devel libxkbcommon-x11-devel libxcb-devel vulkan-devel \
                libopenssl-devel libzstd-devel gstreamer-devel gstreamer-plugins-base-devel
            ;;
        *)
            die "missing build dependencies (${deps_missing[*]}); install what packaging/linux/build-deps.sh lists for your system"
            ;;
    esac
}

ensure_deps() {
    check_deps
    if [ "${#deps_missing[@]}" -eq 0 ]; then
        say "build libraries: ok"
        return
    fi
    if [ "$skip_deps" -eq 1 ]; then
        die "missing build dependencies: ${deps_missing[*]} (remove --skip-deps or install them)"
    fi
    if [ "$pkg_manager" = "none" ]; then
        die "missing build dependencies (${deps_missing[*]}) and no known package manager to install them"
    fi
    say "installing build libraries (${#deps_missing[@]} missing) with $pkg_manager..."
    install_deps
    check_deps
    [ "${#deps_missing[@]}" -eq 0 ] || die "build libraries still missing: ${deps_missing[*]}"
    say "build libraries: ok"
}

ensure_rust() {
    if [ -f "$HOME/.cargo/env" ]; then
        # shellcheck disable=SC1091
        . "$HOME/.cargo/env"
    fi
    if ! command -v rustup >/dev/null 2>&1 && ! command -v cargo >/dev/null 2>&1; then
        [ "$skip_tools" -eq 0 ] || die "Rust toolchain not found and --skip-tools was given"
        command -v curl >/dev/null 2>&1 || die "curl is needed to install rustup"
        say "installing rustup (minimal profile)..."
        curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs |
            sh -s -- -y --profile minimal --default-toolchain none
        # shellcheck disable=SC1091
        . "$HOME/.cargo/env"
    fi
    if command -v rustup >/dev/null 2>&1; then
        say "installing the toolchain from rust-toolchain.toml..."
        rustup toolchain install
    fi
    command -v cargo >/dev/null 2>&1 || die "cargo not found after installing Rust"
    local have
    have=$(rustc --version | awk '{print $2}')
    say "rustc $have, cargo $(cargo --version | awk '{print $2}')"
}

# ---------------------------------------------------------------- helper tools

fetch() {
    local url=$1 out=$2
    rm -f "$out"
    if [ -n "${ARKE_GH_PROXY:-}" ]; then
        say "downloading ${url##*/} through ARKE_GH_PROXY..."
        if curl -fsSL --retry 2 --retry-delay 2 --connect-timeout 15 -o "$out" "${ARKE_GH_PROXY%/}/$url"; then
            return 0
        fi
        warn "download through ARKE_GH_PROXY failed, trying GitHub directly"
    else
        say "downloading ${url##*/}..."
    fi
    curl -fsSL --retry 3 --retry-delay 2 --connect-timeout 15 -o "$out" "$url"
}

have_cargo_about() {
    command -v cargo-about >/dev/null 2>&1 || [ -x "$HOME/.cargo/bin/cargo-about" ]
}

ensure_cargo_about() {
    local ver=${ARKE_CARGO_ABOUT_VERSION:-0.9.3}
    if have_cargo_about; then
        say "cargo-about: $(cargo-about --version | head -n 1)"
        return
    fi
    [ "$skip_tools" -eq 0 ] || die "cargo-about not found and --skip-tools was given (cargo install cargo-about --locked)"
    say "cargo-about not found, installing $ver..."
    if [ "$arch" = "x86_64" ]; then
        local name="cargo-about-${ver}-x86_64-unknown-linux-musl"
        local url="https://github.com/EmbarkStudios/cargo-about/releases/download/${ver}/${name}.tar.gz"
        if fetch "$url" "$work/$name.tar.gz"; then
            if [ "$ver" = "0.9.3" ]; then
                echo "3ad1e94ea1e63d69d1961f4fb15ccbbe9575d906111f96d2cb4dce6df48f71b4  $work/$name.tar.gz" |
                    sha256sum -c - >/dev/null
            fi
            tar -xzf "$work/$name.tar.gz" -C "$work"
            [ -f "$work/$name/cargo-about" ] || die "cargo-about binary not found in $name.tar.gz"
            mkdir -p "$HOME/.cargo/bin"
            install -m755 "$work/$name/cargo-about" "$HOME/.cargo/bin/cargo-about"
            say "cargo-about $ver installed in $HOME/.cargo/bin"
            return
        fi
        warn "prebuilt cargo-about unavailable; building it with cargo install (this takes a while)"
    else
        say "no prebuilt cargo-about for $arch; building it with cargo install (this takes a while)"
    fi
    cargo install --locked --version "$ver" --root "$HOME/.cargo" cargo-about
}

have_nfpm() {
    if [ -n "${NFPM:-}" ] && [ -x "${NFPM}" ]; then
        return 0
    fi
    command -v nfpm >/dev/null 2>&1
}

ensure_nfpm() {
    local ver=${ARKE_NFPM_VERSION:-2.49.1}
    if have_nfpm; then
        local bin="${NFPM:-nfpm}"
        say "nfpm: $("$bin" --version | awk '/GitVersion/ {print $2; exit}')"
        return
    fi
    [ "$skip_tools" -eq 0 ] || die "nfpm not found and --skip-tools was given (download it from goreleaser/nfpm releases)"
    local nfpm_arch nfpm_sha
    case "$arch" in
        x86_64)
            nfpm_arch=x86_64
            nfpm_sha=381db5efc5b65219f14b91aae0493577191ac399d1108abd5d1387a6ff900dd6
            ;;
        aarch64)
            nfpm_arch=arm64
            nfpm_sha=c28f963b7fca909f4cd26d2b3b0103bd091dcf528850e82bda9beb6ffd610a6d
            ;;
    esac
    local file="nfpm_${ver}_Linux_${nfpm_arch}.tar.gz"
    local url="https://github.com/goreleaser/nfpm/releases/download/v${ver}/${file}"
    say "nfpm not found, installing $ver..."
    fetch "$url" "$work/$file"
    if [ "$ver" = "2.49.1" ]; then
        echo "$nfpm_sha  $work/$file" | sha256sum -c - >/dev/null
    fi
    tar -xzf "$work/$file" -C "$work" nfpm
    mkdir -p "$HOME/.cargo/bin"
    install -m755 "$work/nfpm" "$HOME/.cargo/bin/nfpm"
    say "nfpm $ver installed in $HOME/.cargo/bin"
}

# ---------------------------------------------------------------- check mode

if [ "$check_only" -eq 1 ]; then
    check_deps
    if [ "${#deps_missing[@]}" -eq 0 ]; then
        say "build libraries: ok"
    else
        say "build libraries missing: ${deps_missing[*]}"
    fi
    for c in rustc cargo cargo-about nfpm; do
        if command -v "$c" >/dev/null 2>&1; then
            say "$c: $(command -v "$c")"
        else
            say "$c: not found (the build would install it)"
        fi
    done
    exit 0
fi

# ---------------------------------------------------------------- build

ensure_deps
ensure_rust

# A stable release's version is the one in Cargo.toml and it must have no pending changesets.
# Consume them here, like `cargo xtask version` before a release; the release-linux workflow
# commits the resulting files after both architectures built.
pending_changesets() {
    find "$ROOT/.changeset" -maxdepth 1 -type f -name '*.md' ! -name 'README.md' \
        -print -quit 2>/dev/null | grep -q .
}

if [ "$channel" = stable ] && pending_changesets; then
    if [ "$keep_changesets" -eq 1 ]; then
        die "stable has pending changesets: run 'cargo xtask version' first, or drop --keep-changesets"
    fi
    say "stable: consuming pending changesets with cargo xtask version"
    ARKE_UNPORTED=1 cargo xtask version
    say "version bumped; remember to commit Cargo.toml, the changelogs and .changeset"
fi

ensure_cargo_about
ensure_nfpm

cargo_args=(xtask build "$channel" --arch "$arch")
if [ -n "$number" ]; then
    cargo_args+=(--number "$number")
fi
if [ "$fast" -eq 1 ]; then
    cargo_args+=(--fast)
fi

export ARKE_UNPORTED=1
export ARKE_REQUIRE_PACKAGES=1
if [ -n "$jobs" ]; then
    export CARGO_BUILD_JOBS="$jobs"
fi

say "building: cargo ${cargo_args[*]}"
cargo "${cargo_args[@]}"

out=dist
profile=release
if [ "$fast" -eq 1 ]; then
    out=dist-fast
    profile=release-fast
fi

say "packages in $ROOT/$out/:"
for f in "$out"/arke-*; do
    [ -f "$f" ] || continue
    printf '  %-52s %s\n' "$(basename "$f")" "$(du -h "$f" | cut -f1)"
done

shas=("$out"/*.sha256)
if [ -e "${shas[0]}" ]; then
    (cd "$out" && for f in *.sha256; do [ -f "$f" ] && sha256sum -c "$f" --quiet; done)
    say "SHA-256 checks passed"
fi

bin="$ROOT/target/dist/${arch}-unknown-linux-gnu/$profile/arke"
if [ -f "$bin" ] && command -v objdump >/dev/null 2>&1; then
    need=$(objdump -T "$bin" | grep -o 'GLIBC_[0-9][0-9.]*' | LC_ALL=C sort -uV | tail -n 1 || true)
    say "highest GLIBC symbol required by arke: ${need:-unknown} (this host has glibc $glibc)"
fi

deb=
for f in "$out"/arke-*-linux-"$arch".deb; do
    [ -f "$f" ] && deb=$f && break
done
if [ -n "$deb" ]; then
    say "install with: sudo apt install ./$deb"
fi
for f in "$out"/arke-*-linux-"$arch".tar.gz; do
    if [ -f "$f" ]; then
        say "or per user:   ARKE_BUNDLE_PATH=./$f sh ./$out/install.sh"
        break
    fi
done
if [ "$fast" -eq 1 ]; then
    warn "--fast output is for testing only; release packages come from the default release profile"
fi
