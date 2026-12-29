// SPDX-License-Identifier: AGPL-3.0-only

use crate::{
    web::{ACTIVATE_PXE, DEFERRED_NETWORK},
    worker::bootstrap::{APPLY_NETWORK, RESTART_NETWORK},
};
use rusqlite::{params, Connection, OptionalExtension};
use serde::Deserialize;
use std::{
    env, fs,
    io::{self, Read, Seek, SeekFrom},
    net::Ipv4Addr,
    path::{Path, PathBuf},
    sync::LazyLock,
};

pub(crate) const JOB: &str = "bootstrap:prepare_alpine_service";
pub(crate) const REMOVE: &str = "bootstrap:remove_alpine_service";
const STAGED: &str = ".pxe-delete-";
/// Written before the reason by prepare-alpine-service.py.
const FAILURE: &str = "Échec de la préparation d’Alpine · ";
const ARCHES: [&str; 2] = ["amd64", "arm64"];
const MARKER: &str = ".alpine-ready";
const FILES: [&str; 4] = ["linux", "initrd.gz", "modloop", "service.apkovl.tar.gz"];

#[derive(Deserialize)]
struct Release {
    version: String,
}

static RELEASE: LazyLock<Release> = LazyLock::new(|| {
    serde_json::from_str(include_str!("../assets/pxe/alpine-release.json"))
        .expect("bundled Alpine release metadata must be valid")
});

pub(crate) fn version() -> &'static str {
    &RELEASE.version
}

fn repository(version: &str) -> String {
    if let Ok(value) = env::var("PXE_ALPINE_REPOSITORY") {
        if let Ok(uri) = value.parse::<http::Uri>() {
            if matches!(uri.scheme_str(), Some("http" | "https"))
                && uri
                    .authority()
                    .is_some_and(|authority| !authority.as_str().contains('@'))
                && uri.query().is_none()
                && value
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || b":/._-".contains(&c))
            {
                return value;
            }
        }
    }
    let branch = version
        .rsplit_once('.')
        .map_or(version, |(branch, _)| branch);
    format!("https://dl-cdn.alpinelinux.org/alpine/v{branch}/main")
}

pub(crate) fn all_ready() -> bool {
    all_ready_at(&http_root())
}

/// The current version was published with the digests of its verified files and signed with
/// the current key. Only starting the boot network recalculates the digests (alpine_service.py).
pub(crate) fn all_ready_at(root: &Path) -> bool {
    ARCHES.iter().all(|arch| {
        let dir = versions(root).join(version()).join(arch);
        complete(&dir) && recorded(&dir) && !outdated(root, &dir)
    })
}

/// Secure Boot refuses a kernel signed before the key was renewed. The signature that
/// `sbsign` appends contains the certificate of its key.
fn outdated(root: &Path, dir: &Path) -> bool {
    const SIGNATURES: u64 = 64 * 1024;
    let Ok(certificate) = fs::read(root.join("MOK.der")) else {
        return false;
    };
    let tail = || -> io::Result<Vec<u8>> {
        let mut file = fs::File::open(dir.join("linux"))?;
        let start = file.metadata()?.len().saturating_sub(SIGNATURES);
        file.seek(SeekFrom::Start(start))?;
        let mut tail = Vec::new();
        file.take(SIGNATURES).read_to_end(&mut tail)?;
        Ok(tail)
    };
    !certificate.is_empty()
        && !tail().is_ok_and(|tail| {
            tail.windows(certificate.len())
                .any(|part| part == certificate)
        })
}

/// True once an image has been downloaded, whatever its state.
pub(crate) fn downloaded(root: &Path) -> bool {
    ARCHES.iter().any(|arch| in_service(root, arch).is_some())
}

pub(crate) fn menus_ready(db: &Connection, root: &Path) -> rusqlite::Result<bool> {
    Ok(all_ready_at(root) && crate::setting(db, "alpine_boot_menus_version")? == version())
}

/// What the worker needs to resume an activation refused for lack of a verified image.
pub(crate) struct Service {
    pub(crate) root: PathBuf,
    /// Written by render-dnsmasq-conf.sh when it keeps the boot network off.
    pub(crate) required: PathBuf,
    pub(crate) config: PathBuf,
}

impl Service {
    pub(crate) fn from_environment() -> Self {
        let config = configured_path("PXE_DNSMASQ_CONFIG", "/etc/dnsmasq.d/pxe.conf");
        Self {
            root: http_root(),
            required: config.with_file_name(".alpine-required"),
            config,
        }
    }

    pub(crate) fn waiting(&self) -> bool {
        self.required.exists()
    }

    /// A refused image can look ready: preparing it again checks its digests.
    pub(crate) fn needed(&self) -> bool {
        !all_ready_at(&self.root) || self.waiting()
    }

    /// Turning PXE off replaces this configuration only once dnsmasq has stopped.
    pub(crate) fn serving(&self) -> io::Result<bool> {
        match fs::read_to_string(&self.config) {
            Ok(config) => Ok(config.lines().any(|line| line == "enable-tftp")),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
            Err(error) => Err(error),
        }
    }
}

fn configured_path(key: &str, default: &str) -> PathBuf {
    env::var_os(key)
        .filter(|value| !value.is_empty())
        .map_or_else(|| default.into(), PathBuf::from)
}

fn http_root() -> PathBuf {
    configured_path("HTTP_ROOT", "/srv/http")
}

pub(crate) fn versions(root: &Path) -> PathBuf {
    root.join("netboot/alpine-service")
}

fn complete(dir: &Path) -> bool {
    fs::symlink_metadata(dir.join(MARKER)).is_ok_and(|m| m.is_file() && m.len() > 0)
        && FILES.iter().all(|name| {
            fs::symlink_metadata(dir.join(name)).is_ok_and(|m| m.is_file() && m.len() > 0)
        })
}

fn recorded(dir: &Path) -> bool {
    let Ok(marker) = fs::read_to_string(dir.join(MARKER)) else {
        return false;
    };
    FILES.iter().all(|name| {
        marker.lines().any(|line| {
            line.split_once("  ").is_some_and(|(digest, file)| {
                file == *name && digest.len() == 64 && digest.bytes().all(|c| c.is_ascii_hexdigit())
            })
        })
    })
}

fn release_number(version: &str) -> Option<[u32; 3]> {
    let parts = version
        .split('.')
        .map(|part| {
            part.bytes()
                .all(|c| c.is_ascii_digit())
                .then(|| part.parse().ok())?
        })
        .collect::<Option<Vec<_>>>()?;
    parts.try_into().ok()
}

/// A machine may still be booting the previous version while the new one is published.
pub(crate) fn servable(version: &str) -> bool {
    release_number(version).is_some()
}

/// The name given to a version while it is being removed.
pub(crate) fn staged_name(version: &str, job: i64) -> String {
    format!("{version}{STAGED}{job}")
}

pub(crate) fn staged(name: &str) -> bool {
    name.split_once(STAGED).is_some_and(|(version, job)| {
        servable(version) && !job.is_empty() && job.bytes().all(|c| c.is_ascii_digit())
    })
}

/// Keep the previous version until the new one is complete for both architectures.
/// alpine_service.py applies the same rule to the static menus.
fn in_service(root: &Path, arch: &str) -> Option<String> {
    let versions = versions(root);
    let usable = |version: &str| {
        ARCHES
            .iter()
            .all(|arch| complete(&versions.join(version).join(arch)))
    };
    if usable(version()) {
        return Some(version().into());
    }
    fs::read_dir(&versions)
        .into_iter()
        .flatten()
        .filter_map(|entry| entry.ok()?.file_name().into_string().ok())
        .filter(|name| usable(name))
        .filter_map(|name| Some((release_number(&name)?, name)))
        .max()
        .map(|(_, name)| name)
        .or_else(|| complete(&versions.join(version()).join(arch)).then(|| version().into()))
}

/// The job that explains the present state: the one still to finish, or else the last one.
pub(crate) struct Job {
    pub(crate) id: i64,
    pub(crate) removal: bool,
    pub(crate) status: String,
    pub(crate) progress: i64,
    pub(crate) message: Option<String>,
}

impl Job {
    pub(crate) fn active(&self) -> bool {
        matches!(self.status.as_str(), "pending" | "running")
    }
}

// A job run again keeps its number, so the end date orders finished jobs.
const LATEST: &str = "ORDER BY status IN ('pending','running') DESC,
    COALESCE(ended_at,updated_at,created_at) DESC,id DESC LIMIT 1";

pub(crate) fn latest(db: &Connection) -> rusqlite::Result<Option<Job>> {
    db.query_row(
        &format!(
            "SELECT id,job_type=?2,status,progress_percent,message FROM init_jobs
             WHERE job_type IN (?1,?2) {LATEST}"
        ),
        [JOB, REMOVE],
        |row| {
            Ok(Job {
                id: row.get(0)?,
                removal: row.get(1)?,
                status: row.get(2)?,
                progress: row.get(3)?,
                message: row.get(4)?,
            })
        },
    )
    .optional()
}

/// Why a preparation failed, as its script reported it.
pub(crate) fn failure(log: &str) -> &str {
    log.lines()
        .rev()
        .find_map(|line| line.strip_prefix(FAILURE))
        .unwrap_or("La préparation d’Alpine s’est interrompue. Relancez-la, ou consultez son journal.")
}

/// Why Alpine must stay. The worker asks again in the transaction that removes it.
pub(crate) fn retained(db: &Connection) -> rusqlite::Result<Option<&'static str>> {
    let active = |kinds: [&str; 3]| {
        db.query_row(
            "SELECT EXISTS(SELECT 1 FROM init_jobs
             WHERE job_type IN (?1,?2,?3) AND status IN ('pending','running'))",
            kinds,
            |row| row.get::<_, bool>(0),
        )
    };
    // An instance older than this setting serves the boot network without it.
    Ok(if crate::setting(db, "pxe_enabled")? != "off" {
        Some("Le serveur PXE a besoin d’Alpine. Désactivez-le dans les paramètres réseau, puis recommencez.")
    } else if active([APPLY_NETWORK, RESTART_NETWORK, ACTIVATE_PXE])? {
        Some("La configuration du réseau PXE est en cours d’application. Attendez sa fin, puis recommencez.")
    } else if !crate::setting(db, DEFERRED_NETWORK)?.is_empty() {
        Some("Une activation du serveur PXE attend Alpine. Annulez-la en désactivant PXE dans les paramètres réseau, puis recommencez.")
    } else if active([JOB; 3])? {
        Some("Alpine est en cours de téléchargement. Attendez sa fin, puis recommencez.")
    } else {
        None
    })
}

pub(crate) fn queue_removal(db: &Connection) -> rusqlite::Result<i64> {
    db.execute(
        "INSERT INTO init_jobs(job_type,status,message) SELECT ?1,'pending','Retrait d’Alpine en attente'
         WHERE NOT EXISTS(SELECT 1 FROM init_jobs WHERE job_type=?1 AND status IN ('pending','running'))",
        [REMOVE],
    )?;
    db.query_row(
        "SELECT id FROM init_jobs WHERE job_type=?1 AND status IN ('pending','running')",
        [REMOVE],
        |row| row.get(0),
    )
}

/// Bytes used under a directory, without following any link. The web account cannot read the
/// files being published: they count for nothing.
pub(crate) fn size(path: &Path) -> u64 {
    match fs::symlink_metadata(path) {
        Ok(info) if info.is_dir() => fs::read_dir(path)
            .into_iter()
            .flatten()
            .flatten()
            .map(|entry| size(&entry.path()))
            .sum(),
        Ok(info) => info.len(),
        Err(_) => 0,
    }
}

/// Without a retry, a failure waits for the operator; a removal since then lifts that wait.
pub(crate) fn queue(db: &Connection, retry: bool) -> rusqlite::Result<()> {
    if !Service::from_environment().needed() {
        return Ok(());
    }
    db.execute(
        &format!(
            "INSERT INTO init_jobs(job_type,status,message) SELECT ?1,'pending',?2
             WHERE NOT EXISTS (SELECT 1 FROM init_jobs WHERE job_type=?1 AND status IN ('pending','running'))
               AND (?3 OR COALESCE((SELECT status FROM init_jobs
                   WHERE job_type=?1 OR (job_type=?4 AND status='success') {LATEST}),'') <> 'failed')"
        ),
        params![JOB, "Préparation du système de service Alpine", retry, REMOVE],
    )?;
    Ok(())
}

pub(crate) fn grub(
    server: Ipv4Addr,
    arch: &str,
    mode: &str,
    protocol: &str,
    signal: &str,
    kernel_opts: &str,
) -> Option<String> {
    let label = match mode {
        "discovery" => "Identification du matériel",
        "rescue" => "Mode de récupération",
        "disktest" => "Tests de disque",
        "wipe" => "Effacement des disques",
        _ => return None,
    };
    if !ARCHES.contains(&arch) {
        return None;
    }
    let version = in_service(&http_root(), arch)?;
    let media = format!("/netboot/alpine-service/{version}/{arch}");
    let address = format!("http://{server}{media}");
    let repository = repository(&version);
    let console = kernel_opts
        .split_ascii_whitespace()
        .filter(|option| option.starts_with("console="))
        .collect::<Vec<_>>()
        .join(" ");
    Some(format!(
        "menuentry '{label} · Alpine' {{\n\
         \x20   insmod efinet\n\
         \x20   insmod tftp\n\
         \x20   insmod http\n\
         \x20   {signal}\n\
         \x20   linux ({protocol},{server}){media}/linux ip=dhcp modules=loop,squashfs,sd_mod,usb-storage,nvme,virtio_blk,ahci,vmbus,hv_storvsc \
         alpine_repo={repository} modloop={address}/modloop apkovl={address}/service.apkovl.tar.gz \
         pxe_server={server} pxe_service={mode} BOOTIF=01-${{net_default_mac}} {console}\n\
         \x20   initrd ({protocol},{server}){media}/initrd.gz\n}}\n"
    ))
}

#[cfg(test)]
pub(crate) mod testing {
    use super::*;

    pub(crate) fn image(root: &Path, version: &str, digests: bool) {
        for arch in ARCHES {
            partial(root, version, arch, digests);
        }
    }

    pub(super) fn partial(root: &Path, version: &str, arch: &str, digests: bool) {
        let dir = versions(root).join(version).join(arch);
        fs::create_dir_all(&dir).unwrap();
        let mut marker = format!("{version}\n");
        for name in FILES {
            fs::write(dir.join(name), "fixture").unwrap();
            if digests {
                marker.push_str(&format!("{}  {name}\n", "0".repeat(64)));
            }
        }
        fs::write(dir.join(MARKER), marker).unwrap();
    }
}

#[cfg(test)]
mod tests {
    use super::{testing::*, *};

    #[test]
    fn an_image_signed_with_a_renewed_key_is_no_longer_ready() {
        let root = Root::new();
        image(&root.0, version(), true);
        for arch in ARCHES {
            let kernel = versions(&root.0).join(version()).join(arch).join("linux");
            fs::write(kernel, "noyau signe par premier-certificat").unwrap();
        }
        fs::write(root.0.join("MOK.der"), "premier-certificat").unwrap();
        assert!(all_ready_at(&root.0));
        fs::write(root.0.join("MOK.der"), "certificat-renouvele").unwrap();
        assert!(!all_ready_at(&root.0));
        assert!(downloaded(&root.0));
    }

    struct Root(PathBuf);

    impl Root {
        fn new() -> Self {
            let name = crate::random_hex::<16>().unwrap();
            let root = env::temp_dir().join(format!("pxe-tools-test-{name}"));
            fs::create_dir_all(&root).unwrap();
            Self(root)
        }
    }

    impl Drop for Root {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn an_image_without_digests_is_served_but_not_ready() {
        let root = Root::new();
        image(&root.0, version(), false);
        assert!(!all_ready_at(&root.0));
        assert_eq!(in_service(&root.0, "amd64").as_deref(), Some(version()));
        image(&root.0, version(), true);
        assert!(all_ready_at(&root.0));
    }

    #[test]
    fn the_previous_version_serves_until_the_new_one_is_complete() {
        let root = Root::new();
        assert_eq!(in_service(&root.0, "amd64"), None);
        image(&root.0, "3.9.6", true);
        image(&root.0, "3.19.7", true);
        partial(&root.0, version(), "amd64", true);
        assert_eq!(in_service(&root.0, "amd64").as_deref(), Some("3.19.7"));
        partial(&root.0, version(), "arm64", true);
        assert_eq!(in_service(&root.0, "amd64").as_deref(), Some(version()));
    }

    #[test]
    fn packages_follow_the_version_in_service() {
        assert!(repository("3.19.7").ends_with("/alpine/v3.19/main"));
    }

    #[test]
    fn only_version_directories_are_served() {
        assert!(servable("3.19.7") && servable(version()));
        for name in ["", "3.19", "3.19.7.1", "..", "3.19.x", "3.+1.7"] {
            assert!(!servable(name), "{name}");
        }
    }
}
