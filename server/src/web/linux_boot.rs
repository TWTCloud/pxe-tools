// SPDX-License-Identifier: AGPL-3.0-only

use super::{bytes, plain, ErrorBox, Reply, Site};
use crate::{
    catalog::proxmox::Product,
    catalog::oracle,
    configured_database, connect,
    imported_media::{self, MediaKey},
    install,
    linux_install::{self, Plan, Source},
    media::RhelDvd,
    pxe::log_event,
    setting,
};
use hyper::{header, Response, StatusCode, Uri};
use rusqlite::{params, Connection, OpenFlags, OptionalExtension, TransactionBehavior};
use serde::Deserialize;
use std::{
    fmt::Write,
    fs,
    io::{self, Read, Seek, SeekFrom},
    net::{IpAddr, Ipv4Addr},
    os::unix::fs::OpenOptionsExt,
    path::Path,
};

pub(super) const PREFIX: &str = "/pxe/linux/";

#[derive(Clone, Copy)]
pub(super) enum Loader {
    Grub,
    Ipxe,
}

pub(super) fn route(path: &str) -> Option<(&'static str, Loader)> {
    let (architecture, format) = path.strip_prefix(PREFIX)?.split_once('/')?;
    let arch = match architecture {
        "amd64" => "amd64",
        "arm64" => "arm64",
        _ => return None,
    };
    let loader = match format {
        "grub.cfg" => Loader::Grub,
        "boot.ipxe" => Loader::Ipxe,
        _ => return None,
    };
    Some((arch, loader))
}

#[derive(Clone, Default)]
pub(super) struct RhelRepositories {
    pub(super) amd64: Option<Uri>,
    pub(super) arm64: Option<Uri>,
}

impl RhelRepositories {
    pub(super) fn from_environment() -> Self {
        fn read(name: &str) -> Option<Uri> {
            let value = std::env::var(name).ok()?;
            if value.is_empty() {
                return None;
            }
            let repo = repository(&value);
            if repo.is_none() {
                eprintln!("{name} must refer to an HTTP installation tree without credentials or query parameters");
            }
            repo
        }
        Self {
            amd64: read("PXE_RHEL9_AMD64_REPO"),
            arm64: read("PXE_RHEL9_ARM64_REPO"),
        }
    }

    fn for_arch(&self, arch: &str) -> Option<&Uri> {
        match arch {
            "amd64" => self.amd64.as_ref(),
            "arm64" => self.arm64.as_ref(),
            _ => None,
        }
    }
}

fn repository(value: &str) -> Option<Uri> {
    let uri: Uri = value.parse().ok()?;
    let authority = uri.authority()?;
    let host = authority.host();
    if value.contains('#')
        || uri.scheme_str() != Some("http")
        || uri.query().is_some()
        || authority.as_str().contains('@')
        || host.is_empty()
        || !host
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'-'))
        || (authority.as_str().contains(':') && authority.port_u16().is_none())
        || !uri.path().trim_matches('/').split('/').all(|part| {
            !matches!(part, "." | "..")
                && part
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-'))
        })
    {
        return None;
    }
    Some(uri)
}

pub(super) struct Entry {
    pub(super) title: String,
    pub(super) source: Source,
    pub(super) version: String,
    authority: String,
    kernel: String,
    initrd: String,
    arguments: String,
    /// Noyau sans la signature de ce serveur : Secure Boot le refuserait.
    pub(super) unsigned: bool,
}

struct Proxmox {
    version: String,
    base: String,
    external_answer: bool,
    managed: bool,
}

fn ready(root: &Path, folder: &Path, names: &[&str]) -> bool {
    names.iter().all(|name| {
        let file = folder.join(name);
        file.canonicalize().is_ok_and(|file| file.starts_with(root))
            && fs::symlink_metadata(file).is_ok_and(|file| file.is_file() && file.len() > 0)
    })
}

/// `sign-kernel.sh` ajoute en fin de noyau une signature qui contient le certificat du serveur.
fn signed(root: &Path, kernel: &Path) -> bool {
    const SIGNATURES: u64 = 64 * 1024;
    let tail = || -> io::Result<Vec<u8>> {
        let mut file = fs::File::open(kernel)?;
        let start = file.metadata()?.len().saturating_sub(SIGNATURES);
        file.seek(SeekFrom::Start(start))?;
        let mut tail = Vec::new();
        file.take(SIGNATURES).read_to_end(&mut tail)?;
        Ok(tail)
    };
    fs::read(root.join("MOK.der")).is_ok_and(|certificate| {
        !certificate.is_empty()
            && tail().is_ok_and(|tail| {
                tail.windows(certificate.len())
                    .any(|part| part == certificate)
            })
    })
}

fn iso_ready(root: &Path, netboot: &Path, folder: &Path) -> bool {
    match crate::iso_storage::open_retained(root, folder) {
        Ok(Some(_)) => true,
        Ok(None) => ready(netboot, folder, &["source.iso"]),
        Err(_) => false,
    }
}

fn ubuntu(
    db: &Connection,
    root: &Path,
    arch: &str,
    authority: &str,
) -> Result<Vec<Entry>, ErrorBox> {
    let netboot = root.join("netboot");
    let Ok(canonical) = netboot.canonicalize() else {
        return Ok(Vec::new());
    };
    if !canonical.starts_with(root) {
        return Ok(Vec::new());
    }
    let mut query = db.prepare(
        "SELECT version_full FROM os_images
         WHERE distro='ubuntu' AND arch=? AND extract_method='iso_extract'
         AND enabled=1 AND status='downloaded' AND version_full IS NOT NULL
         AND NOT EXISTS(SELECT 1 FROM init_jobs j WHERE j.job_type='image:delete:' || os_images.id
                        AND j.status IN ('pending','running'))
         ORDER BY major DESC,version_full DESC LIMIT 32",
    )?;
    let versions = query.query_map([arch], |row| row.get::<_, String>(0))?;
    let mut entries = Vec::new();
    for result in versions {
        let version = result?;
        let components: Vec<_> = version.split('.').collect();
        if !(2..=3).contains(&components.len())
            || !components.iter().all(|part| {
                !part.is_empty()
                    && part.len() <= 3
                    && part.bytes().all(|byte| byte.is_ascii_digit())
            })
        {
            continue;
        }
        let tag = format!("ubuntu/{version}/{arch}");
        let folder = netboot.join(&tag);
        if ready(&canonical, &folder, &["linux", "initrd.gz"])
            && iso_ready(root, &canonical, &folder)
        {
            let base = format!("/netboot/{tag}");
            entries.push(Entry {
                title: format!("Ubuntu Server {version}"),
                version: version.clone(),
                source: Source::Ubuntu(version),
                authority: authority.to_owned(),
                kernel: format!("{base}/linux"),
                initrd: format!("{base}/initrd.gz"),
                arguments: format!("root=/dev/ram0 ip=dhcp cloud-config-url=/dev/null url=http://{authority}{base}/source.iso"),
                unsigned: !signed(root, &folder.join("linux")),
            });
        }
    }
    Ok(entries)
}

fn rpm(db: &Connection, root: &Path, arch: &str, authority: &str) -> Result<Vec<Entry>, ErrorBox> {
    let Ok(netboot) = root.join("netboot").canonicalize() else {
        return Ok(Vec::new());
    };
    if !netboot.starts_with(root) {
        return Ok(Vec::new());
    }
    let mut query = db.prepare(
        "SELECT distro,version_full FROM os_images
         WHERE arch=? AND ((distro IN ('fedora','centos','almalinux','rocky') AND extract_method='direct')
                       OR (distro='oracle' AND extract_method='iso_extract'))
         AND enabled=1 AND status='downloaded' AND version_full IS NOT NULL
         AND NOT EXISTS(SELECT 1 FROM init_jobs j WHERE j.job_type='image:delete:' || os_images.id
                        AND j.status IN ('pending','running'))
         ORDER BY distro,major DESC,version_full DESC LIMIT 32",
    )?;
    let rows = query.query_map([arch], |row| {
        Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
    })?;
    let mut entries = Vec::new();
    for row in rows {
        let (distro, version) = row?;
        if distro == "oracle" {
            if let Some(media) = oracle::media(&version, arch) {
                let folder = netboot.join("oracle").join(&version).join(arch);
                if oracle::ready(&netboot, &folder) {
                    let base = media.path;
                    entries.push(Entry {
                        title: format!("Oracle Linux {version}"),
                        version: version.clone(),
                        source: Source::Rpm { distro, version },
                        authority: authority.to_owned(),
                        kernel: format!("{base}/linux"),
                        initrd: format!("{base}/initrd.gz"),
                        arguments: format!("ip=dhcp inst.stage2=http://{authority}{base}/boot/ inst.repo=http://{authority}{base}/repo/"),
                        unsigned: !signed(root, &folder.join(oracle::TREE).join("linux")),
                    });
                }
            }
            continue;
        }
        let Some(repo) = crate::catalog::rpm_repository(&distro, &version, arch) else {
            continue;
        };
        let tag = format!("{distro}/{version}/{arch}");
        let folder = netboot.join(&tag);
        if !crate::catalog::rpm_marker(&folder)
            .is_some_and(|marker| marker.lines().next() == Some(repo.as_str()))
            || !ready(&netboot, &folder, &["linux", "initrd.gz", ".rpm-verified"])
        {
            continue;
        }
        let label = crate::catalog::rpm_label(&distro).expect("known RPM distribution");
        let base = format!("/netboot/{tag}");
        entries.push(Entry {
            title: format!("{label} {version}"),
            version: version.clone(),
            source: Source::Rpm { distro, version },
            authority: authority.to_owned(),
            kernel: format!("{base}/linux"),
            initrd: format!("{base}/initrd.gz"),
            arguments: format!("ip=dhcp inst.repo={repo}"),
            unsigned: !signed(root, &folder.join("linux")),
        });
    }
    Ok(entries)
}

pub(super) fn menu(
    site: &Site,
    peer: IpAddr,
    server: Ipv4Addr,
    route: (&str, Loader),
    head: bool,
) -> Result<Reply, ErrorBox> {
    let Some(database) = configured_database(&site.database) else {
        return Ok(plain(StatusCode::SERVICE_UNAVAILABLE, "PXE indisponible\n"));
    };
    let db = connect(&database, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    if !site.pxe_peer(&db, server, peer)? {
        return Ok(plain(
            StatusCode::FORBIDDEN,
            "Client hors du sous-réseau PXE\n",
        ));
    }
    let (arch, loader) = route;
    let authority = linux_install::authority(server, site.http_port);
    let mut entries = available(
        &db,
        site.assets.http_root(),
        &site.rhel_repositories,
        arch,
        &authority,
    )?;
    entries.retain(|entry| entry.source.proxmox().is_none());
    let mut proxmox = proxmox(site.assets.http_root(), arch, Product::Ve)?;
    let removing = imported_media::removing(&db)?;
    proxmox.retain(|media| {
        !removing.contains(&MediaKey::Proxmox {
            product: Product::Ve,
            version: media.version.clone(),
            arch: arch.into(),
        })
    });
    linux_response(render(&entries, &proxmox, &authority, loader, server), head)
}

fn proxmox(root: &Path, arch: &str, product: Product) -> Result<Vec<Proxmox>, ErrorBox> {
    let family = product.family();
    let path = root.join("netboot").join(family);
    let Ok(canonical) = path.canonicalize() else {
        return Ok(Vec::new());
    };
    if !canonical.starts_with(root) {
        return Ok(Vec::new());
    }
    let mut entries = Vec::new();
    for item in fs::read_dir(&canonical)? {
        let item = item?;
        let version = item.file_name();
        let Some(version) = version.to_str().filter(|value| imported_media::proxmox_version(value)) else {
            continue;
        };
        if product == Product::Backup && !product.supports(version, arch) {
            continue;
        }
        let folder = path.join(version).join(arch);
        if !item.file_type()?.is_dir()
            || !ready(&canonical, &folder, &["linux", "initrd.gz"])
            || !iso_ready(root, &canonical, &folder)
        {
            continue;
        }
        entries.push(Proxmox {
            version: version.to_owned(),
            base: format!("/netboot/{family}/{version}/{arch}"),
            managed: ready(&canonical, &folder, &[".managed-answer"]),
            external_answer: ready(&canonical, &folder, &[".external-answer"])
                && fs::symlink_metadata(folder.join(".external-answer"))
                    .is_ok_and(|info| info.len() <= 16)
                && fs::read_to_string(folder.join(".external-answer"))
                    .is_ok_and(|content| content.trim_end() == "http"),
        });
    }
    entries.sort_by(|a, b| b.version.cmp(&a.version));
    Ok(entries)
}

pub(super) fn proxmox_ready(root: &Path, version: &str, arch: &str, product: Product) -> bool {
    proxmox(root, arch, product).is_ok_and(|media| {
        media
            .iter()
            .any(|media| media.version == version && (product == Product::Ve || media.managed))
    })
}

pub(super) fn proxmox_catalog_state(
    root: &Path,
    image: &crate::catalog::proxmox::Image,
    configuration: Option<&str>,
) -> Result<Option<&'static str>, ErrorBox> {
    if !image.product.supports(&image.version, &image.arch) {
        return Ok(None);
    }
    let root = match root.canonicalize() {
        Ok(root) => root,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error.into()),
    };
    let path = root.join("netboot").join(image.product.family());
    let Ok(canonical) = path.canonicalize() else {
        return Ok(None);
    };
    if !canonical.starts_with(&root) {
        return Ok(None);
    }
    let version = path.join(&image.version);
    let folder = version.join(&image.arch);
    if ![&version, &folder]
        .into_iter()
        .all(|path| fs::symlink_metadata(path).is_ok_and(|info| info.is_dir()))
    {
        return Ok(None);
    }
    let complete = ready(&canonical, &folder, &["linux", "initrd.gz"])
        && iso_ready(&root, &canonical, &folder);
    let marker = folder.join(".managed-answer");
    if !fs::symlink_metadata(&marker).is_ok_and(|info| info.is_file()) {
        return Ok((image.product == Product::Ve && complete).then_some("downloaded"));
    }
    let current = complete
        && signed(&root, &folder.join("linux"))
        && super::proxmox::catalog_media_matches(
            &marker,
            configuration,
            &image.sha256,
            image.product,
        );
    Ok(Some(if current { "downloaded" } else { "failed" }))
}

pub(super) fn available(
    db: &Connection,
    root: &Path,
    repositories: &RhelRepositories,
    arch: &str,
    authority: &str,
) -> Result<Vec<Entry>, ErrorBox> {
    let mut entries = ubuntu(db, root, arch, authority)?;
    entries.extend(rpm(db, root, arch, authority)?);
    if let Some(repo) = repositories.for_arch(arch) {
        let base = repo.path().trim_end_matches('/');
        let host = repo.authority().expect("validated HTTP repository");
        let url = format!("http://{host}{base}/");
        entries.push(rhel_entry("9", host.as_str(), base, url));
    }
    entries.extend(imported_rhel(root, arch, authority)?);
    for product in Product::ALL {
        for media in proxmox(root, arch, product)?
            .into_iter()
            .filter(|media| media.managed && product.supports(&media.version, arch))
        {
            if db.query_row(
                "SELECT EXISTS(SELECT 1 FROM os_images i JOIN init_jobs j ON j.job_type='image:delete:' || i.id
                 WHERE i.distro=?3 AND i.arch=?1 AND i.version_full=?2 AND j.status IN ('pending','running'))",
                rusqlite::params![arch, media.version, product.family()], |row| row.get::<_, bool>(0),
            )? {
                continue;
            }
            let kernel = format!("{}/linux", media.base);
            entries.push(Entry {
                title: format!("{} {}", product.title(), media.version),
                version: media.version.clone(),
                source: match product {
                    Product::Ve => Source::Proxmox(media.version),
                    Product::Backup => Source::ProxmoxBackup(media.version),
                },
                authority: authority.into(),
                unsigned: !signed(root, &root.join(kernel.trim_start_matches('/'))),
                kernel,
                initrd: format!("{}/initrd.gz", media.base),
                arguments:
                    "ramdisk_size=16777216 rw quiet splash=silent proxmox-start-auto-installer"
                        .into(),
            });
        }
    }
    let removing = imported_media::removing(db)?;
    entries.retain(|entry| {
        MediaKey::of_source(&entry.source, arch).is_none_or(|media| !removing.contains(&media))
    });
    Ok(entries)
}

fn rhel_entry(version: &str, authority: &str, base: &str, url: String) -> Entry {
    Entry {
        title: format!("Red Hat Enterprise Linux {version}"),
        arguments: format!("ip=dhcp inst.repo={url}"),
        version: version.to_owned(),
        source: Source::Rhel9(url),
        authority: authority.to_owned(),
        kernel: format!("{base}/{RHEL_KERNEL}"),
        initrd: format!("{base}/images/pxeboot/initrd.img"),
        unsigned: true,
    }
}

#[derive(Deserialize)]
struct RhelMedia {
    arch: String,
    version: String,
}

const RHEL_KERNEL: &str = "images/pxeboot/vmlinuz";
pub(super) const RHEL_DVD_FILES: &[&str] = &[
    ".treeinfo",
    "images/install.img",
    RHEL_KERNEL,
    "images/pxeboot/initrd.img",
    "BaseOS/repodata/repomd.xml",
    "AppStream/repodata/repomd.xml",
];

fn read_rhel_manifest(folder: &Path) -> io::Result<Option<RhelMedia>> {
    const LIMIT: u64 = 512;
    let marker = folder.join(".pxe-media.json");
    if !fs::symlink_metadata(&marker).is_ok_and(|info| info.is_file() && info.len() <= LIMIT) {
        return Ok(None);
    }
    let file = fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(marker)?;
    if !file.metadata()?.is_file() {
        return Ok(None);
    }
    let mut raw = Vec::new();
    file.take(LIMIT + 1).read_to_end(&mut raw)?;
    if raw.len() as u64 > LIMIT {
        return Ok(None);
    }
    Ok(serde_json::from_slice::<RhelMedia>(&raw)
        .ok()
        .filter(|media| {
            media
                .version
                .split_once('.')
                .is_some_and(|(major, _)| crate::media::RHEL_DVD_MAJORS.contains(&major))
                && media.version.split('.').all(|part| {
                    !part.is_empty() && part.len() <= 3 && part.bytes().all(|b| b.is_ascii_digit())
                })
        }))
}

pub(super) fn rhel_catalog_ready(root: &Path, dvd: &RhelDvd) -> bool {
    if !crate::media::digest(dvd.sha256) {
        return false;
    }
    let Ok(root) = root.canonicalize() else {
        return false;
    };
    let folder = root.join("media/rhel9").join(dvd.sha256);
    folder.canonicalize().is_ok_and(|path| path == folder)
        && read_rhel_manifest(&folder).is_ok_and(|media| {
            media.is_some_and(|media| media.version == dvd.version && media.arch == dvd.arch)
        })
        && ready(&folder, &folder, RHEL_DVD_FILES)
        && signed(&root, &folder.join(RHEL_KERNEL))
}

/// Version, architecture, et si tous les fichiers attendus sont là.
pub(super) fn rhel_media(folder: &Path) -> Option<(String, String, bool)> {
    let media = read_rhel_manifest(folder).ok()??;
    let complete = ready(folder, folder, RHEL_DVD_FILES);
    Some((media.version, media.arch, complete))
}

fn imported_rhel(root: &Path, arch: &str, authority: &str) -> Result<Vec<Entry>, ErrorBox> {
    let path = root.join("media/rhel9");
    let files = match fs::read_dir(&path) {
        Ok(files) if path.canonicalize()?.starts_with(root) => files,
        Ok(_) => return Ok(Vec::new()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(error.into()),
    };
    let mut entries = Vec::new();
    for item in files {
        let item = item?;
        let name = item.file_name();
        let Some(digest) = name.to_str().filter(|value| crate::media::digest(value)) else {
            continue;
        };
        if !item.file_type()?.is_dir() {
            continue;
        }
        let Some(media) = read_rhel_manifest(&item.path())? else {
            continue;
        };
        if media.arch != arch
            || (media.version.starts_with("10.") && !ready(root, &item.path(), RHEL_DVD_FILES))
        {
            continue;
        }
        let base = format!("{}{digest}", crate::media::RHEL_PREFIX);
        let mut entry = rhel_entry(
            &media.version,
            authority,
            &base,
            format!("http://{authority}{base}/"),
        );
        entry.source = Source::Rhel9(format!("{base}/"));
        entry.unsigned = !signed(root, &item.path().join(RHEL_KERNEL));
        entries.push(entry);
    }
    entries.sort_by(|a, b| a.title.cmp(&b.title).then(a.kernel.cmp(&b.kernel)));
    Ok(entries)
}

pub(super) fn automatic(
    site: &Site,
    peer: IpAddr,
    server: Ipv4Addr,
    path: &str,
    head: bool,
) -> Result<Reply, ErrorBox> {
    let missing = || plain(StatusCode::NOT_FOUND, "Installation Linux indisponible\n");
    let IpAddr::V4(peer) = peer else {
        return Ok(missing());
    };
    let mut segments = path.trim_start_matches(linux_install::PREFIX).split('/');
    let (Some(boot), Some(key), Some(file), None) = (
        segments.next(),
        segments.next(),
        segments.next(),
        segments.next(),
    ) else {
        return Ok(missing());
    };
    let Ok(boot) = boot.parse::<i64>() else {
        return Ok(missing());
    };
    if boot <= 0 || key.len() != 32 || !key.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return Ok(missing());
    }
    let Some(database) = configured_database(&site.database) else {
        return Ok(missing());
    };
    let mut db = connect(&database, OpenFlags::SQLITE_OPEN_READ_WRITE)?;
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    if setting(&tx, "pxe_enabled")? != "on" || !site.pxe_peer(&tx, server, IpAddr::V4(peer))? {
        return Ok(missing());
    }
    let session = tx.query_row(
        "SELECT a.id,a.token,b.mac,m.mac,m.boot_arch FROM boot_sessions b
         JOIN machines m ON m.id=b.machine_id JOIN actions a ON a.id=b.action_id AND a.machine_id=m.id
         WHERE b.id=?1 AND b.token=?2 AND b.client_ip=?3 AND b.default_menu='install'
         AND b.selected_menu='install' AND b.served_at>=datetime('now','-90 minutes')
         AND a.type='install_only' AND a.status IN ('pending','running') AND m.rescue_mode=0",
        params![boot, key, peer.to_string()],
        |row| Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?, row.get::<_, String>(2)?,
                  row.get::<_, String>(3)?, row.get::<_, Option<String>>(4)?)),
    ).optional()?;
    let Some((action, token, boot_mac, mac, arch)) = session else {
        return Ok(missing());
    };
    let Some(machine) = install::machine(&tx, &mac, false)? else {
        return Ok(missing());
    };
    let snapshot: serde_json::Value =
        serde_json::from_str(machine.config.as_deref().unwrap_or_default()).unwrap_or_default();
    let Ok(plan) = serde_json::from_value::<Plan>(snapshot["linux_deployment"].clone()) else {
        return Ok(missing());
    };
    if arch.as_deref() != Some(plan.arch.as_str())
        || plan.client != peer
        || plan.boot_mac != boot_mac
        || !plan.valid()
        || snapshot["_pending_action_id"].as_i64() != Some(action)
        || install::latest_action(&tx, machine.id)?.map(|(id, _)| id) != Some(action)
        || !install::eligible(&tx, &machine, Some(action))?
        || install::installation_closed(&tx, machine.id, Some(action))?
        || install::other_active_install(&tx, machine.id, Some(action))?
    {
        return Ok(missing());
    }
    let authority = linux_install::authority(server, site.http_port);
    if let Some((product, version)) = plan.source.proxmox() {
        if site.boot_networks.is_some()
            && !super::proxmox::media_matches(
                site.assets.http_root(),
                product,
                version,
                &plan.arch,
                &format!("{server}:{}", site.console_port.active()),
                &site.tls.pin(),
            )
        {
            return Ok(plain(
                StatusCode::CONFLICT,
                "Le média Proxmox automatique n’est pas préparé pour ce réseau PXE.\n",
            ));
        }
    }
    let Some(mut entry) = available(
        &tx,
        site.assets.http_root(),
        &site.rhel_repositories,
        &plan.arch,
        &authority,
    )?
    .into_iter()
    .find(|entry| entry.source == plan.source) else {
        return Ok(missing());
    };
    let seed = format!("http://{authority}{}{boot}/{key}/", linux_install::PREFIX);
    let body = match (&plan.source, file) {
        (Source::Ubuntu(_), "meta-data") => format!("instance-id: pxe-tools-{action}\n"),
        (Source::Ubuntu(_), "vendor-data") => String::new(),
        (source, "grub.cfg") => {
            match source {
                Source::Proxmox(_) | Source::ProxmoxBackup(_) => {
                    let (base, _) = entry.initrd.rsplit_once('/').expect("Proxmox initrd path");
                    let iso = format!(" newc:/proxmox.iso:(http,{authority}){base}/source.iso");
                    entry.initrd.push_str(&iso);
                }
                Source::Ubuntu(_) => write!(
                    entry.arguments,
                    " autoinstall 'ds=nocloud-net;s={seed}' ---"
                )?,
                Source::Rhel9(_) | Source::Rpm { .. } => write!(
                    entry.arguments,
                    " inst.cmdline inst.ks={seed}kickstart.cfg inst.nosave=all_ks"
                )?,
            }
            render_grub_entry(&entry)
        }
        (Source::Ubuntu(_), "user-data")
        | (Source::Rhel9(_) | Source::Rpm { .. }, "kickstart.cfg") => {
            let Some(configuration) =
                plan.configuration(&mac, &token, server, site.http_port, &entry.version)
            else {
                return Ok(missing());
            };
            if !head && machine.status == "configured" {
                let id = install::start_row(&tx, &machine, Some(action))?;
                log_event(
                    &tx,
                    machine.id,
                    "info",
                    "Configuration Linux servie à l’installateur",
                    Some("preseed_loaded_install"),
                    Some(action),
                )?;
                install::ping_phase(&tx, "install", id, "preseed-loaded", "success", None)?;
                install::recompute(&tx, action)?;
            }
            configuration
        }
        _ => return Ok(missing()),
    };
    tx.commit()?;
    linux_response(body, head)
}

fn linux_response(body: String, head: bool) -> Result<Reply, ErrorBox> {
    Ok(Response::builder()
        .header(header::CONTENT_TYPE, "text/plain; charset=utf-8")
        .header(header::CACHE_CONTROL, "no-store")
        .header(header::CONTENT_LENGTH, body.len())
        .body(if head { bytes("") } else { bytes(body) })?)
}

fn render_grub_entry(entry: &Entry) -> String {
    let address = &entry.authority;
    format!(
        "set timeout=0\nset default=0\nmenuentry 'Installer {}' {{\n    linux (http,{address}){} {}\n    initrd (http,{address}){}\n}}\n",
        entry.title, entry.kernel, entry.arguments, entry.initrd
    )
}

fn render(
    entries: &[Entry],
    proxmox: &[Proxmox],
    authority: &str,
    loader: Loader,
    server: Ipv4Addr,
) -> String {
    let mut script = String::new();
    let proxmox_entries = proxmox.iter().flat_map(|entry| {
        [
            (true, "terminal", "installation guidée", "proxmox-tui-mode"),
            (
                entry.external_answer,
                "auto",
                "réponse externe",
                "proxmox-start-auto-installer",
            ),
        ]
        .into_iter()
        .filter(|(enabled, _, _, _)| *enabled)
        .map(move |(_, id, label, argument)| (entry, id, label, argument))
    });
    match loader {
        Loader::Grub => {
            script.push_str("set timeout=-1\n");
            for entry in entries {
                let address = &entry.authority;
                writeln!(script,
                    "menuentry 'Installer {}' {{\n    linux (http,{address}){} {}\n    initrd (http,{address}){}\n}}",
                    entry.title, entry.kernel, entry.arguments, entry.initrd,
                ).expect("write to String");
            }
            for (entry, _, label, argument) in proxmox_entries {
                let (version, base) = (&entry.version, &entry.base);
                writeln!(script, "menuentry 'Proxmox VE {version} · {label}' {{\n    linux (http,{authority}){base}/linux ramdisk_size=16777216 rw quiet {argument}\n    initrd (http,{authority}){base}/initrd.gz newc:/proxmox.iso:(http,{authority}){base}/source.iso\n}}")
                    .expect("write to String");
            }
            writeln!(script, "menuentry 'Retour au menu PXE' {{\n    configfile (tftp,{server})/grub/grub.cfg\n}}")
                .expect("write to String");
        }
        Loader::Ipxe => {
            script.push_str("#!ipxe\n:menu\nmenu Installateurs Linux\n");
            for (id, entry) in entries.iter().enumerate() {
                writeln!(script, "item linux-{id} Installer {}", entry.title)
                    .expect("write to String");
            }
            for (entry, id, label, _) in proxmox_entries.clone() {
                let version = &entry.version;
                writeln!(
                    script,
                    "item proxmox-{version}-{id} Proxmox VE {version} · {label}"
                )
                .expect("write to String");
            }
            script.push_str("item return Retour au menu PXE\nchoose selected || goto return\ngoto \x24{selected}\n");
            for (id, entry) in entries.iter().enumerate() {
                let host = &entry.authority;
                writeln!(script,
                    ":linux-{id}\nkernel http://{host}{} initrd=initrd.img {} || goto menu\ninitrd --name initrd.img http://{host}{} || goto menu\nboot || goto menu",
                    entry.kernel, entry.arguments, entry.initrd,
                ).expect("write to String");
            }
            for (entry, id, _, argument) in proxmox_entries {
                let (version, base) = (&entry.version, &entry.base);
                writeln!(script, ":proxmox-{version}-{id}\nkernel http://{authority}{base}/linux initrd=initrd.img ramdisk_size=16777216 rw quiet {argument} || goto menu\ninitrd --name initrd.img http://{authority}{base}/initrd.gz || goto menu\ninitrd http://{authority}{base}/source.iso proxmox.iso || goto menu\nboot || goto menu")
                    .expect("write to String");
            }
            script.push_str(":return\nexit\n");
        }
    }
    script
}

#[cfg(test)]
mod tests {
    use super::*;

    const CERTIFICATE: &str = "certificat-du-serveur";

    struct TestRoot(std::path::PathBuf);

    impl TestRoot {
        fn new() -> Self {
            let root = std::env::temp_dir().join(format!(
                "pxe-linux-boot-test-{}",
                crate::random_hex::<16>().unwrap()
            ));
            fs::create_dir_all(&root).unwrap();
            fs::write(root.join("MOK.der"), CERTIFICATE).unwrap();
            Self(root)
        }
    }

    impl Drop for TestRoot {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[tokio::test]
    async fn oracle_serves_only_the_boot_images_and_installation_tree() {
        let root = TestRoot::new();
        let base = root.0.join("netboot/oracle/9.9/arm64/oracle-install");
        for path in [
            "boot/images/install.img",
            "repo/.treeinfo",
            "repo/AppStream/Packages/fixture.rpm",
            "repo/AppStream/.private",
            "repo/.private",
        ] {
            let file = base.join(path);
            fs::create_dir_all(file.parent().unwrap()).unwrap();
            fs::write(file, b"fixture").unwrap();
        }
        let assets = crate::web::assets::Assets::new(root.0.clone()).unwrap();
        for (path, allowed) in [
            ("boot/images/install.img", true),
            ("repo/.treeinfo", true),
            ("repo/AppStream/Packages/fixture.rpm", true),
            ("repo/AppStream/.private", false),
            ("repo/AppStream/%2e%2e/.private", false),
            ("repo/.private", false),
        ] {
            let response = assets
                .serve_oracle(
                    &format!("/pxe/oracle/9.9/arm64/{path}"),
                    &hyper::HeaderMap::new(),
                    true,
                )
                .await;
            assert_eq!(
                response.map(|reply| reply.status()),
                allowed.then_some(StatusCode::OK),
                "{path}"
            );
        }
    }

    #[test]
    fn oracle_boot_and_kickstart_use_the_verified_local_media() {
        let root = TestRoot::new();
        let db = Connection::open_in_memory().unwrap();
        db.execute_batch(include_str!("../../../app/db/schema.sqlite.sql"))
            .unwrap();
        for arch in ["amd64", "arm64"] {
            db.execute(
                "INSERT INTO os_images(distro,version,version_full,arch,extract_method,enabled,status)
                 VALUES('oracle','10.3','10.3',?1,'iso_extract',1,'downloaded')",
                [arch],
            ).unwrap();
            let tree = root
                .0
                .join(format!("netboot/oracle/10.3/{arch}/oracle-install"));
            for name in [
                "linux",
                "initrd.gz",
                "boot/.treeinfo",
                "boot/images/install.img",
                "repo/.treeinfo",
                "repo/BaseOS/repodata/repomd.xml",
                "repo/AppStream/repodata/repomd.xml",
            ] {
                let file = tree.join(name);
                fs::create_dir_all(file.parent().unwrap()).unwrap();
                fs::write(file, CERTIFICATE).unwrap();
            }
            let entries = rpm(&db, &root.0, arch, "192.0.2.1:8080").unwrap();
            let [entry] = entries.as_slice() else {
                panic!("Oracle media missing");
            };
            assert!(!entry.unsigned);
            let base = format!("/pxe/oracle/10.3/{arch}");
            let url = format!("http://192.0.2.1:8080{base}");
            let menu = render_grub_entry(entry);
            assert!(menu.contains(&format!("(http,192.0.2.1:8080){base}/linux")));
            assert!(menu.contains(&format!("inst.stage2={url}/boot/ inst.repo={url}/repo/")));

            let plan: Plan = serde_json::from_value(serde_json::json!({
                "source": entry.source, "arch": arch, "boot_mac": "02:00:00:00:00:07",
                "client": "192.0.2.50", "disk": "/dev/sda", "serial": "DEMO-01",
                "hostname": "srv-demo", "login": "exploitant", "password_hash": format!("$6$saltsalt${}", "a".repeat(86))
            })).unwrap();
            let kickstart = plan
                .configuration(
                    &plan.boot_mac,
                    &"a".repeat(64),
                    "192.0.2.1".parse().unwrap(),
                    8080,
                    &entry.version,
                )
                .unwrap();
            assert!(kickstart.contains(&format!("url --url={url}/repo/")));
            assert!(kickstart.contains("ignoredisk --only-use=sda"));
            assert!(kickstart.contains("clearpart --all --initlabel --drives=sda"));
            assert!(kickstart.contains("DEMO-01"));
            assert!(kickstart.contains("first_boot"));
            fs::remove_file(tree.join("boot/images/install.img")).unwrap();
            assert!(rpm(&db, &root.0, arch, "192.0.2.1").unwrap().is_empty());
        }
    }

    #[test]
    fn rhel_catalog_checks_the_exact_dvd_and_boot_files() {
        let root = TestRoot::new();
        let dvd = crate::media::rhel_dvd("9.9-arm64").unwrap();
        let folder = root.0.join("media/rhel9").join(dvd.sha256);
        for path in RHEL_DVD_FILES {
            let file = folder.join(path);
            fs::create_dir_all(file.parent().unwrap()).unwrap();
            fs::write(file, b"fixture").unwrap();
        }
        let marker = folder.join(".pxe-media.json");
        fs::write(&marker, br#"{"version":"9.9","arch":"amd64"}"#).unwrap();
        assert!(!rhel_catalog_ready(&root.0, dvd));
        fs::write(&marker, br#"{"version":"9.9","arch":"arm64"}"#).unwrap();
        assert!(!rhel_catalog_ready(&root.0, dvd));
        fs::write(folder.join(RHEL_KERNEL), format!("noyau {CERTIFICATE}")).unwrap();
        assert!(rhel_catalog_ready(&root.0, dvd));
        fs::remove_file(folder.join("images/install.img")).unwrap();
        assert!(!rhel_catalog_ready(&root.0, dvd));
    }

    #[test]
    fn proxmox_catalog_prepares_again_a_kernel_without_the_server_signature() {
        let root = TestRoot::new();
        let image = crate::catalog::proxmox::Image {
            product: Product::Ve,
            version: "9.2-1".into(),
            arch: "arm64".into(),
            sha256: "b".repeat(64),
        };
        let folder = root.0.join("netboot/proxmox/9.2-1/arm64");
        fs::create_dir_all(&folder).unwrap();
        for name in ["linux", "initrd.gz", "source.iso"] {
            fs::write(folder.join(name), b"fixture").unwrap();
        }
        let marker = r#"{"authority":"192.0.2.1:443","pin":"fixture"}"#;
        fs::write(folder.join(".managed-answer"), marker).unwrap();
        let state = || proxmox_catalog_state(&root.0, &image, None).unwrap();
        assert_eq!(state(), Some("failed"));
        fs::write(folder.join("linux"), format!("noyau {CERTIFICATE}")).unwrap();
        assert_eq!(state(), Some("downloaded"));
    }

    #[test]
    fn the_server_signature_is_read_at_the_end_of_the_kernel() {
        let root = TestRoot::new();
        let kernel = root.0.join("linux");
        assert!(!signed(&root.0, &kernel));
        let padding = "0".repeat(100_000);
        for (content, expected) in [
            (format!("{padding}{CERTIFICATE} fin"), true),
            (format!("{CERTIFICATE}{padding}"), false),
            (format!("{padding}autre-certificat"), false),
        ] {
            fs::write(&kernel, content).unwrap();
            assert_eq!(signed(&root.0, &kernel), expected);
        }
        fs::write(&kernel, CERTIFICATE).unwrap();
        assert!(signed(&root.0, &kernel));
        fs::write(root.0.join("MOK.der"), b"").unwrap();
        assert!(!signed(&root.0, &kernel));
    }
}
