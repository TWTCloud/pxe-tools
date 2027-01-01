// SPDX-License-Identifier: AGPL-3.0-only

use super::{bytes, plain, single, ErrorBox, Reply};
use crate::iso_storage::{RetainedIso, BLOCK};
use futures_util::{Stream, StreamExt};
use http_body_util::{BodyExt, StreamBody};
use hyper::{
    body::{Bytes, Frame},
    header::{
        HeaderMap, ACCEPT_RANGES, CONTENT_LENGTH, CONTENT_RANGE, CONTENT_TYPE, IF_RANGE, RANGE,
    },
    Response, StatusCode,
};
use percent_encoding::percent_decode_str;
use std::{
    io::SeekFrom,
    path::{Path, PathBuf},
    sync::Arc,
};
use tokio::{
    fs::{self, File},
    io::{AsyncReadExt, AsyncSeekExt},
    sync::Semaphore,
    task::{spawn_blocking, JoinError},
};
use tokio_util::io::ReaderStream;

/// The blocking threads that ISO requests may hold while their volume has not answered. The
/// others stay free for menus, answer files and static files before it is known to be mute.
static ISO_THREADS: Semaphore = Semaphore::const_new(6);

async fn on_iso_thread<T: Send + 'static>(
    read: impl FnOnce() -> T + Send + 'static,
) -> Result<T, JoinError> {
    let permit = ISO_THREADS.acquire().await.expect("never closed");
    // The thread keeps the permit even if the request is given up meanwhile.
    spawn_blocking(move || {
        let _permit = permit;
        read()
    })
    .await
}

pub(super) struct Assets {
    root: PathBuf,
}

enum Content {
    File(File),
    Retained(RetainedIso),
}

fn script_mime(name: &str) -> Option<&'static str> {
    match name {
        "discovery-preseed.cfg" | "disktest-preseed.cfg" | "wipe-preseed.cfg" | "boot.ipxe" => {
            Some("text/plain; charset=utf-8")
        }
        "discover.sh" | "disktest.sh" => Some("text/x-shellscript"),
        _ => None,
    }
}

pub(super) fn is_boot_path(path: &str) -> bool {
    // Assets::serve recognizes percent-encoded names as well as literal ones.
    let Some(path) = path.strip_prefix('/') else {
        return false;
    };
    let mut segments = path.split('/');
    let first = segments.next().unwrap_or_default();
    match percent_decode_str(first).decode_utf8().as_deref() {
        Ok("netboot" | "static-bin") => true,
        Ok("pxe") => segments.next().is_some_and(|part| {
            matches!(
                percent_decode_str(part).decode_utf8().as_deref(),
                Ok("windows" | "sles")
            )
        }),
        Ok(name) => segments.next().is_none() && (name == "MOK.der" || script_mime(name).is_some()),
        Err(_) => false,
    }
}

impl Assets {
    pub(super) fn new(root: PathBuf) -> Result<Self, ErrorBox> {
        if !root.is_absolute() || !root.is_dir() {
            return Err("An absolute HTTP_ROOT directory is required".into());
        }
        Ok(Self {
            root: root.canonicalize()?,
        })
    }

    pub(super) fn winpe_root(&self) -> PathBuf {
        self.root.join("winpe/amd64")
    }

    pub(super) fn http_root(&self) -> &Path {
        &self.root
    }

    pub(super) async fn windows_helper(&self, headers: &HeaderMap, head: bool) -> Reply {
        self.serve_file(
            &self.root.join("static-bin"), Path::new(super::winpe::HELPER),
            "application/octet-stream", headers, head,
        ).await.unwrap_or_else(|| plain(StatusCode::NOT_FOUND, "Page introuvable\n"))
    }

    pub(super) async fn serve_rhel(
        &self,
        route: &str,
        headers: &HeaderMap,
        head: bool,
    ) -> Option<Reply> {
        let (digest, path) = route
            .strip_prefix(crate::media::RHEL_PREFIX)?
            .split_once('/')?;
        if !crate::media::digest(digest) {
            return None;
        }
        let path = percent_decode_str(path).decode_utf8().ok()?;
        let path = path.as_ref();
        let allowed = matches!(
            path,
            ".treeinfo"
                | ".discinfo"
                | "media.repo"
                | "RPM-GPG-KEY-redhat-release"
                | "RPM-GPG-KEY-redhat-beta"
                | "images/install.img"
                | "images/efiboot.img"
                | "images/pxeboot/vmlinuz"
                | "images/pxeboot/initrd.img"
        ) || rpm_packages(path, &["BaseOS", "AppStream"]);
        if !allowed {
            return None;
        }
        let base = self.root.join("media/rhel9").join(digest);
        if !fs::symlink_metadata(base.join(".pxe-media.json"))
            .await
            .ok()?
            .is_file()
        {
            return None;
        }
        self.serve_file(
            &base,
            Path::new(path),
            "application/octet-stream",
            headers,
            head,
        )
        .await
    }

    pub(super) async fn serve_oracle(
        &self,
        route: &str,
        headers: &HeaderMap,
        head: bool,
    ) -> Option<Reply> {
        let route = route.strip_prefix(crate::catalog::oracle::PREFIX)?;
        let (version, route) = route.split_once('/')?;
        let (arch, file) = route.split_once('/')?;
        crate::catalog::oracle::media(version, arch)?;
        let file = percent_decode_str(file).decode_utf8().ok()?;
        let file = file.as_ref();
        if !matches!(
            file,
            "linux"
                | "initrd.gz"
                | "boot/.treeinfo"
                | "boot/images/install.img"
                | "repo/.treeinfo"
                | "repo/.discinfo"
                | "repo/media.repo"
                | "repo/images/install.img"
                | "repo/RPM-GPG-KEY-oracle"
                | "repo/RPM-GPG-KEY-oracle-ol9"
                | "repo/RPM-GPG-KEY-oracle-ol10"
        ) && !file.strip_prefix("repo/").is_some_and(|path| {
            rpm_packages(path, &["BaseOS", "AppStream", "UEK", "UEKR7", "UEKR8"])
        }) {
            return None;
        }
        let base = self
            .root
            .join("netboot/oracle")
            .join(version)
            .join(arch)
            .join(crate::catalog::oracle::TREE);
        self.serve_file(
            &base,
            Path::new(file),
            "application/octet-stream",
            headers,
            head,
        )
        .await
    }

    pub(super) async fn serve_xcp_ng(
        &self,
        route: &str,
        headers: &HeaderMap,
        head: bool,
    ) -> Option<Reply> {
        use crate::catalog::xcp_ng;
        let file = percent_decode_str(route.strip_prefix(xcp_ng::PREFIX)?)
            .decode_utf8()
            .ok()?;
        let file = file.as_ref();
        if !xcp_ng::FILES.contains(&file)
            && (!(file.starts_with("repodata/")
                || file.starts_with("RPM-GPG-KEY-")
                || file.ends_with(".rpm"))
                || !file.split('/').all(|part| {
                    !part.is_empty()
                        && !part.starts_with('.')
                        && part
                            .bytes()
                            .all(|b| b.is_ascii_alphanumeric() || b"._+~^-".contains(&b))
                }))
        {
            return None;
        }
        let base = self.root.join(xcp_ng::DIRECTORY).join(xcp_ng::TREE);
        if fs::canonicalize(&base).await.ok()? != base {
            return None;
        }
        self.serve_file(
            &base,
            Path::new(file),
            "application/octet-stream",
            headers,
            head,
        )
        .await
    }

    pub(super) async fn serve(
        &self,
        path: &str,
        headers: &HeaderMap,
        head: bool,
        winpe: Option<&super::winpe::Editions>,
        network: Option<&crate::boot_networks::Network>,
    ) -> Option<Reply> {
        let segments = path
            .strip_prefix('/')?
            .split('/')
            .map(|part| {
                let value = percent_decode_str(part).decode_utf8().ok()?;
                if value.is_empty()
                    || value.starts_with('.')
                    || value.contains(['/', '\\'])
                    || value.bytes().any(|b| !b.is_ascii())
                    || value.bytes().any(|b| b.is_ascii_control())
                {
                    return None;
                }
                Some(value)
            })
            .collect::<Option<Vec<_>>>()?;
        let names: Vec<&str> = segments.iter().map(|value| value.as_ref()).collect();

        let script_root =
            || network.map_or_else(|| self.root.clone(), |link| link.directory(&self.root));
        let (base, path, mime) = match names.as_slice() {
            ["pxe", "windows", name]
                if matches!(winpe, Some(super::winpe::Editions::Legacy))
                    && super::winpe::FILES.contains(name) =>
            {
                (
                    self.winpe_root(),
                    PathBuf::from(name),
                    "application/octet-stream",
                )
            }
            ["pxe", "windows", "media", id, name]
                if winpe.is_some_and(|editions| editions.allows_stock(id, name)) =>
            {
                (self.root.join("media/windows").join(id), PathBuf::from(name), "application/octet-stream")
            }
            ["pxe", "windows", id, name]
                if winpe.is_some_and(|editions| editions.allows_asset(id, name)) =>
            {
                (
                    self.winpe_root().join(id),
                    PathBuf::from(name),
                    "application/octet-stream",
                )
            }
            ["pxe", "sles", digest, name]
                if path.starts_with(crate::catalog::suse::SLES_PREFIX)
                    && crate::media::digest(digest)
                    && crate::catalog::suse::FILES.contains(name) =>
            {
                (
                    self.root.join("media/sles").join(digest),
                    PathBuf::from(name),
                    if *name == "source.iso" {
                        "application/x-iso9660-image"
                    } else {
                        "application/octet-stream"
                    },
                )
            }
            ["netboot", "alpine-service", version, arch, name @ ("modloop" | "service.apkovl.tar.gz")]
                if crate::alpine::servable(version) && matches!(*arch, "amd64" | "arm64") =>
            {
                (
                    self.root.join("netboot/alpine-service"),
                    [version, arch, name].iter().collect::<PathBuf>(),
                    "application/octet-stream",
                )
            }
            ["netboot", dirs @ .., name] if !dirs.is_empty() => {
                let mime = match *name {
                    "linux" | "vmlinuz" | "initrd" | "initrd.gz" | "initrd.lz" | "initrd.img"
                    | "firmware.cpio.gz" => "application/octet-stream",
                    "source.iso" => "application/x-iso9660-image",
                    _ => return None,
                };
                let path = dirs.iter().chain([name]).collect::<PathBuf>();
                (self.root.join("netboot"), path, mime)
            }
            ["static-bin", name @ ("smartctl" | "dmidecode" | "badblocks" | "chvt")] => {
                let path = PathBuf::from(name);
                // Native installations publish the system package's trusted static-bin
                // directory as a symlink. It is the only HTTP tree root with that layout.
                (
                    self.root.join("static-bin"),
                    path,
                    "application/octet-stream",
                )
            }
            ["MOK.der"] => (
                self.root.clone(),
                PathBuf::from("MOK.der"),
                "application/octet-stream",
            ),
            [name] => {
                let mime = script_mime(name)?;
                (script_root(), PathBuf::from(name), mime)
            }
            _ => return None,
        };
        self.serve_file(&base, &path, mime, headers, head).await
    }

    async fn serve_file(
        &self,
        base: &Path,
        path: &Path,
        mime: &str,
        headers: &HeaderMap,
        head: bool,
    ) -> Option<Reply> {
        let result = if mime == "application/x-iso9660-image" && base == self.root.join("netboot") {
            let root = self.root.clone();
            let image = base.join(path).parent()?.to_owned();
            match on_iso_thread(move || crate::iso_storage::open_retained(&root, &image)).await {
                Ok(Ok(Some(iso))) => {
                    let size = iso.len();
                    Some((Content::Retained(iso), size))
                }
                Ok(Ok(None)) => open(&self.root, base, path).await.map(|(file, size)| (Content::File(file), size)),
                Ok(Err(error)) => {
                    eprintln!("Unable to serve a retained ISO: {error}");
                    None
                }
                Err(_) => None,
            }
        } else {
            open(&self.root, base, path).await.map(|(file, size)| (Content::File(file), size))
        };
        let Some((mut content, size)) = result else {
            return Some(plain(StatusCode::NOT_FOUND, "Page introuvable\n"));
        };
        let requested = single(headers, RANGE.as_str()).filter(|_| !headers.contains_key(IF_RANGE));
        let bounds = requested.map(|range| byte_range(range, size));
        let (status, start, length, content_range) = match bounds {
            Some(Some((start, end))) => (
                StatusCode::PARTIAL_CONTENT,
                start,
                end - start + 1,
                Some(format!("bytes {start}-{end}/{size}")),
            ),
            Some(None) => {
                return Some(
                    Response::builder()
                        .status(StatusCode::RANGE_NOT_SATISFIABLE)
                        .header(CONTENT_RANGE, format!("bytes */{size}"))
                        .body(bytes(""))
                        .expect("valid range response"),
                );
            }
            None => (StatusCode::OK, 0, size, None),
        };
        if let Content::File(file) = &mut content {
            if start != 0 && file.seek(SeekFrom::Start(start)).await.is_err() {
                return Some(plain(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "Failed to read asset\n",
                ));
            }
        }
        let mut reply = Response::builder()
            .status(status)
            .header(CONTENT_TYPE, mime)
            .header(CONTENT_LENGTH, length)
            .header(ACCEPT_RANGES, "bytes")
            .header("X-Content-Type-Options", "nosniff");
        if let Some(range) = content_range {
            reply = reply.header(CONTENT_RANGE, range);
        }
        let body = match content {
            _ if head => bytes(""),
            Content::File(file) => StreamBody::new(
                ReaderStream::with_capacity(file.take(length), 64 * 1024)
                    .map(|data| data.map(Frame::data)),
            )
            .boxed_unsync(),
            Content::Retained(iso) => {
                StreamBody::new(verified(iso, start, length).map(|data| data.map(Frame::data))).boxed_unsync()
            }
        };
        Some(reply.body(body).expect("valid asset response"))
    }
}

fn rpm_packages(path: &str, repos: &[&str]) -> bool {
    let Some((repo, _)) = path.split_once('/') else {
        return false;
    };
    repos.contains(&repo)
        && path.split('/').all(|part| {
            !part.is_empty()
                && !part.starts_with('.')
                && part
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || b"._+~^-".contains(&byte))
        })
}

/// A block that was changed on the volume ends the answer before any of it is sent.
fn verified(iso: RetainedIso, start: u64, length: u64) -> impl Stream<Item = std::io::Result<Bytes>> {
    let iso = Arc::new(iso);
    let end = start + length;
    futures_util::stream::iter(start / BLOCK..end.div_ceil(BLOCK)).then(move |index| {
        let iso = iso.clone();
        async move {
            let block = on_iso_thread(move || iso.block(index))
                .await
                .map_err(std::io::Error::other)?
                .inspect_err(|error| eprintln!("Unable to serve a retained ISO: {error}"))?;
            let offset = index * BLOCK;
            let mut data = Bytes::from(block);
            data.truncate((end - offset).min(BLOCK) as usize);
            Ok::<_, std::io::Error>(data.split_off(start.saturating_sub(offset) as usize))
        }
    })
}

async fn open(root: &Path, base: &Path, path: &Path) -> Option<(File, u64)> {
    let canonical_base = fs::canonicalize(base).await.ok()?;
    let packaged_helpers = base == root.join("static-bin")
        && canonical_base == Path::new("/usr/lib/pxe-tools/static-bin");
    if !(canonical_base.starts_with(root) || packaged_helpers) {
        return None;
    }
    let file = fs::canonicalize(canonical_base.join(path)).await.ok()?;
    if !file.starts_with(canonical_base) || !fs::metadata(&file).await.ok()?.is_file() {
        return None;
    }
    let file = File::open(file).await.ok()?;
    let metadata = file.metadata().await.ok()?;
    metadata.is_file().then_some((file, metadata.len()))
}

fn byte_range(value: &str, size: u64) -> Option<(u64, u64)> {
    let (first, last) = value.strip_prefix("bytes=")?.split_once('-')?;
    if size == 0 {
        return None;
    }
    if first.is_empty() {
        let suffix = last.parse::<u64>().ok()?;
        return (suffix != 0).then(|| (size.saturating_sub(suffix), size - 1));
    }
    let start = first.parse::<u64>().ok()?;
    let end = if last.is_empty() {
        size - 1
    } else {
        last.parse::<u64>().ok()?.min(size - 1)
    };
    (start <= end && start < size).then_some((start, end))
}
