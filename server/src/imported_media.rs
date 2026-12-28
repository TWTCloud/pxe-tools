// SPDX-License-Identifier: AGPL-3.0-only

//! Les médias importés de Proxmox VE, Red Hat et Windows. Ils n’ont pas de fiche dans `os_images` :
//! leur dossier sur le disque suffit à les proposer. Leur retrait passe par la même tâche que celui
//! des images, avec une clé à la place de l’identifiant.

use crate::{
    catalog::proxmox::Product, deployment_model, images::safe_netboot_component,
    linux_install::Source, media, web,
};
use rusqlite::{Connection, OptionalExtension};
use serde_json::Value;
use std::{
    collections::BTreeSet,
    fs, io,
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
};

const JOB: &str = "image:delete:";

/// Seule façon de désigner un média : aucun chemin n’est jamais repris d’une requête.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum MediaKey {
    Proxmox {
        product: Product,
        version: String,
        arch: String,
    },
    Rhel(String),
    Sles(String),
    WindowsIso(String),
    WinPe(String),
    /// Une image `install.wim` ou `install.esd` qu’aucun autre média n’utilise.
    WindowsImage(String),
}

impl MediaKey {
    pub(crate) fn parse(value: &str) -> Option<Self> {
        let parts: Vec<_> = value.split('/').collect();
        match parts[..] {
            ["proxmox", version, arch @ ("amd64" | "arm64")] if proxmox_version(version) => {
                Some(Self::Proxmox {
                    product: Product::Ve,
                    version: version.into(),
                    arch: arch.into(),
                })
            }
            ["proxmox-backup", version, arch] if Product::Backup.supports(version, arch) => {
                Some(Self::Proxmox {
                    product: Product::Backup,
                    version: version.into(),
                    arch: arch.into(),
                })
            }
            ["sles", sha256] if media::digest(sha256) => Some(Self::Sles(sha256.into())),
            ["rhel9", sha256] if media::digest(sha256) => Some(Self::Rhel(sha256.into())),
            ["windows", sha256] if media::digest(sha256) => Some(Self::WindowsIso(sha256.into())),
            ["winpe", id] if deployment_model::edition(id) => Some(Self::WinPe(id.into())),
            ["windows-image", sha256] if media::digest(sha256) => {
                Some(Self::WindowsImage(sha256.into()))
            }
            _ => None,
        }
    }

    pub(crate) fn of_edition(edition: &str) -> Option<Self> {
        match deployment_model::windows_iso_edition(edition) {
            Some((sha256, _)) => Some(Self::WindowsIso(sha256.into())),
            None => deployment_model::edition(edition).then(|| Self::WinPe(edition.into())),
        }
    }

    pub(crate) fn of_source(source: &Source, arch: &str) -> Option<Self> {
        match source {
            Source::Proxmox(_) | Source::ProxmoxBackup(_) => {
                let (product, version) = source.proxmox()?;
                Self::parse(&format!("{}/{version}/{arch}", product.family()))
            }
            Source::Agama { distro, image } if distro == "sles" && media::digest(image) => {
                Some(Self::Sles(image.clone()))
            }
            Source::Rhel9(path) => {
                let sha256 = path.strip_prefix(media::RHEL_PREFIX)?.trim_end_matches('/');
                media::digest(sha256).then(|| Self::Rhel(sha256.into()))
            }
            _ => None,
        }
    }

    pub(crate) fn job(&self) -> String {
        format!("{JOB}{self}")
    }

    /// Le dossier qui contient le média, et son nom dans ce dossier.
    pub(crate) fn location(&self, root: &Path) -> (PathBuf, &str) {
        match self {
            Self::Proxmox {
                product,
                version,
                arch,
            } => (
                root.join("netboot").join(product.family()).join(version),
                arch,
            ),
            Self::Rhel(sha256) => (root.join("media/rhel9"), sha256),
            Self::Sles(sha256) => (root.join("media/sles"), sha256),
            Self::WindowsIso(sha256) => (root.join("media/windows"), sha256),
            Self::WinPe(id) => (root.join("winpe/amd64"), id),
            Self::WindowsImage(sha256) => (root.join("media/windows-cache"), sha256),
        }
    }

    /// Fichier que seule la préparation du média écrit : sans lui, le dossier n’est pas le nôtre.
    pub(crate) fn marks(&self) -> &'static [&'static str] {
        match self {
            Self::Proxmox { .. } => &[".managed-answer"],
            Self::Rhel(_) | Self::Sles(_) => &[".pxe-media.json"],
            Self::WindowsIso(_) => &["media.json"],
            Self::WinPe(_) => &[".pxe-bundle-sha256"],
            Self::WindowsImage(_) => &["install.wim", "install.esd"],
        }
    }

    fn windows(&self) -> bool {
        matches!(self, Self::WindowsIso(_) | Self::WinPe(_) | Self::WindowsImage(_))
    }

    /// Les appareils dont une installation en cours ou prévue a besoin de ce média.
    pub(crate) fn users(&self, db: &Connection) -> rusqlite::Result<Vec<(i64, String)>> {
        let mut users = Vec::new();
        if self.windows() {
            if let Some((device, edition)) = web::awaited_edition(db)? {
                if Self::of_edition(&edition).as_ref() == Some(self) {
                    users.extend(
                        db.query_row(
                            "SELECT id,COALESCE(NULLIF(hostname,''),mac) FROM machines WHERE id=?1",
                            [device],
                            |row| Ok((row.get(0)?, row.get(1)?)),
                        )
                        .optional()?,
                    );
                }
            }
            return Ok(users);
        }
        let mut query = db.prepare(
            "WITH active AS (
               SELECT machine_id FROM actions WHERE status IN ('pending','running')
               UNION
               SELECT machine_id FROM installations
                 WHERE install_status IN ('pending','running','installing','in_progress')
                    OR ansible_status IN ('pending','running','in_progress')
             )
             SELECT m.id AS device, COALESCE(NULLIF(m.hostname,''),m.mac) AS label, m.install_config_json
             FROM machines m WHERE m.status='installing' OR m.id IN (SELECT machine_id FROM active)
             UNION ALL
             SELECT m.id, COALESCE(NULLIF(m.hostname,''),m.mac), w.chain_install_config_json
             FROM wipes w JOIN machines m ON m.id=w.machine_id
             WHERE w.wipe_status IN ('pending','running') AND w.chain_install_config_json IS NOT NULL
             ORDER BY label, device",
        )?;
        let mut rows = query.query([])?;
        while let Some(row) = rows.next()? {
            let config: Value = row
                .get::<_, Option<String>>(2)?
                .and_then(|raw| serde_json::from_str(&raw).ok())
                .unwrap_or_default();
            let nested = &config["install_config"];
            let plan = &if nested.is_object() { nested } else { &config }["linux_deployment"];
            let source = serde_json::from_value::<Source>(plan["source"].clone()).ok();
            let used = source.and_then(|source| Self::of_source(&source, plan["arch"].as_str()?));
            if used.as_ref() == Some(self) {
                users.push((row.get(0)?, row.get(1)?));
            }
        }
        users.dedup();
        Ok(users)
    }

    /// Une préparation en attente ou en cours remettrait aussitôt le média, ou l’écrit déjà.
    pub(crate) fn preparing(&self, db: &Connection) -> rusqlite::Result<bool> {
        let active = |status: &str| matches!(status, "pending" | "running");
        match self {
            Self::Proxmox {
                product,
                version,
                arch,
            } => Ok(media::proxmox_job_states(db, *product)?
                .get(&(version.clone(), arch.clone()))
                .is_some_and(|status| active(status))),
            Self::Rhel(sha256) => Ok(media::rhel_job_states(db)?
                .get(sha256)
                .is_some_and(|(_, status)| active(status))),
            Self::Sles(sha256) => db.query_row(
                "SELECT EXISTS(SELECT 1 FROM init_jobs j JOIN settings s
                 ON s.key='media_import_request_' || j.id
                 WHERE j.job_type=?1 AND j.status IN ('pending','running')
                 AND json_extract(s.value, '$.kind')='sles'
                 AND json_extract(s.value, '$.sha256')=?2)",
                rusqlite::params![media::JOB, sha256],
                |row| row.get(0),
            ),
            _ => {
                let mut jobs = db.prepare(
                    "SELECT id FROM init_jobs WHERE job_type=?1 AND status IN ('pending','running')",
                )?;
                for job in jobs.query_map([media::JOB], |row| row.get(0))? {
                    if media::WindowsJob::load(db, job?)?.is_some() {
                        return Ok(true);
                    }
                }
                Ok(false)
            }
        }
    }

    /// Vrai si le média a été retiré après cette préparation : son absence n’est pas un échec.
    pub(crate) fn removed_since(&self, db: &Connection, job: i64) -> rusqlite::Result<bool> {
        db.query_row(
            "SELECT EXISTS(SELECT 1 FROM init_jobs WHERE job_type=?1 AND status='success' AND id>?2)",
            rusqlite::params![self.job(), job],
            |row| row.get(0),
        )
    }

    pub(crate) fn queue_removal(&self, db: &Connection) -> rusqlite::Result<i64> {
        let job = self.job();
        let existing = db
            .query_row(
                "SELECT id FROM init_jobs WHERE job_type=?1 AND status IN ('pending','running') LIMIT 1",
                [&job],
                |row| row.get(0),
            )
            .optional()?;
        if let Some(existing) = existing {
            return Ok(existing);
        }
        db.execute(
            "INSERT INTO init_jobs(job_type,status,message) VALUES(?1,'pending','Retrait du média en attente')",
            [&job],
        )?;
        Ok(db.last_insert_rowid())
    }
}

impl std::fmt::Display for MediaKey {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Proxmox {
                product,
                version,
                arch,
            } => write!(formatter, "{}/{version}/{arch}", product.family()),
            Self::Rhel(sha256) => write!(formatter, "rhel9/{sha256}"),
            Self::Sles(sha256) => write!(formatter, "sles/{sha256}"),
            Self::WindowsIso(sha256) => write!(formatter, "windows/{sha256}"),
            Self::WinPe(id) => write!(formatter, "winpe/{id}"),
            Self::WindowsImage(sha256) => write!(formatter, "windows-image/{sha256}"),
        }
    }
}

pub(crate) fn proxmox_version(value: &str) -> bool {
    value.len() <= 40
        && safe_netboot_component(value)
        && value.bytes().all(|byte| byte.is_ascii_digit() || matches!(byte, b'.' | b'-'))
}

/// Les médias dont le retrait est demandé : ils ne sont déjà plus proposés.
pub(crate) fn removing(db: &Connection) -> rusqlite::Result<BTreeSet<MediaKey>> {
    let mut jobs = db.prepare(
        "SELECT job_type FROM init_jobs WHERE job_type GLOB 'image:delete:*/*' AND status IN ('pending','running')",
    )?;
    let keys = jobs.query_map([], |row| row.get::<_, String>(0))?;
    let mut removing = BTreeSet::new();
    for key in keys {
        removing.extend(key?.strip_prefix(JOB).and_then(MediaKey::parse));
    }
    Ok(removing)
}

pub(crate) fn in_use(users: &[(i64, String)], named: bool) -> String {
    let names = if named {
        let shown: Vec<_> = users.iter().take(3).map(|(_, name)| name.as_str()).collect();
        let more = if users.len() > shown.len() { "…" } else { "" };
        format!(" ({}{more})", shown.join(", "))
    } else {
        String::new()
    };
    format!("Une installation en cours ou prévue utilise ce média{names}. Attendez sa fin ou annulez-la.")
}

/// Place qu’occupent les fichiers d’un dossier. Un fichier partagé par plus de `links` noms reste
/// sur le disque après le retrait : il ne compte pas.
pub(crate) fn size(folder: &Path, links: u64) -> io::Result<u64> {
    let mut total = 0;
    for entry in fs::read_dir(folder)? {
        let entry = entry?;
        let info = entry.metadata()?;
        if info.is_dir() {
            total += size(&entry.path(), links)?;
        } else if info.nlink() <= links {
            total += info.len();
        }
    }
    Ok(total)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn une_cle_ne_designe_jamais_un_autre_chemin() {
        let sha256 = "a".repeat(64);
        for key in [
            "proxmox/9.2-1/amd64".to_owned(),
            format!("rhel9/{sha256}"),
            format!("windows/{sha256}"),
            "winpe/win11-pro".to_owned(),
            format!("windows-image/{sha256}"),
        ] {
            assert_eq!(MediaKey::parse(&key).unwrap().to_string(), key);
        }
        for refused in [
            "",
            "proxmox",
            "proxmox/../amd64",
            "proxmox/./amd64",
            "proxmox/9..2/amd64",
            "proxmox/9.2-1/..",
            "proxmox/9.2-1/amd64/..",
            "proxmox/9.2-1/amd64.pxe-delete-4",
            "proxmox//amd64",
            "proxmox/9.2%2F1/amd64",
            "winpe/..",
            "winpe/../rhel9",
            "winpe/.import",
            "rhel9/../../netboot",
            "windows/loader",
            "windows-image/iso",
            "/proxmox/9.2-1/amd64",
        ] {
            assert_eq!(MediaKey::parse(refused), None, "{refused}");
        }
        assert_eq!(MediaKey::parse(&format!("rhel9/{}", sha256.to_uppercase())), None);
    }
}
