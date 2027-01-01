// SPDX-License-Identifier: AGPL-3.0-only

use crate::{connect, php_string};
use rusqlite::{params, Connection, OpenFlags, OptionalExtension, TransactionBehavior};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    error::Error,
    fs::OpenOptions,
    io::{self, BufRead, Read, Write},
    os::unix::fs::OpenOptionsExt,
    path::{Path, PathBuf},
};

type ErrorBox = Box<dyn Error + Send + Sync>;

#[derive(Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub(crate) struct ImageKey {
    id: i64,
    distro: String,
    version: String,
    version_full: Option<String>,
    arch: String,
}

struct Image {
    key: ImageKey,
    codename: Option<String>,
    extract_method: String,
    status: String,
    enabled: bool,
}

impl Image {
    fn get(db: &Connection, id: i64) -> rusqlite::Result<Option<Self>> {
        db.query_row(
            "SELECT id,distro,version,version_full,arch,codename,extract_method,status,enabled
             FROM os_images WHERE id=?1",
            [id],
            |row| {
                Ok(Self {
                    key: ImageKey {
                        id: row.get(0)?,
                        distro: row.get(1)?,
                        version: row.get(2)?,
                        version_full: row.get(3)?,
                        arch: row.get(4)?,
                    },
                    codename: row.get(5)?,
                    extract_method: row.get(6)?,
                    status: row.get(7)?,
                    enabled: row.get::<_, i64>(8)? == 1,
                })
            },
        )
        .optional()
    }
}

#[derive(Clone, Copy)]
pub(crate) enum Change {
    Enable(Option<bool>),
    Download,
    Delete,
}

pub(crate) enum Changed {
    Updated,
    Unavailable,
    Blocked(BlockReason),
    Queued(i64),
}

pub(crate) enum BlockReason {
    Transfer,
    InUse,
    Rescue,
    Deleting,
    Models(Vec<ModelReference>),
}

pub(crate) struct ModelReference {
    pub(crate) id: i64,
    pub(crate) name: String,
}

pub(crate) fn model_references(db: &Connection, id: i64) -> rusqlite::Result<Vec<ModelReference>> {
    let mut models = db.prepare(
        "SELECT p.id,p.name,NULLIF(p.version_full,'') IS NOT NULL FROM presets p JOIN os_images i ON i.id=?1
         WHERE (p.distro=i.distro OR (i.distro='debian' AND p.distro=i.codename))
           AND (p.version_full=COALESCE(NULLIF(i.version_full,''),i.version)
             OR (NULLIF(p.version_full,'') IS NULL AND COALESCE(NULLIF(p.codename,''),p.distro)=i.codename))
         ORDER BY p.name,p.id",
    )?;
    let rows = models.query_map([id], |row| {
        Ok((ModelReference { id: row.get(0)?, name: row.get(1)? }, row.get::<_, bool>(2)?))
    })?;
    let mut references = Vec::new();
    let mut other_ready = None;
    for model in rows {
        let (model, exact) = model?;
        if !exact {
            if other_ready.is_none() {
                other_ready = Some(replacement_in_series(db, id)?);
            }
            if other_ready == Some(true) {
                continue;
            }
        }
        references.push(model);
    }
    Ok(references)
}

fn replacement_in_series(db: &Connection, id: i64) -> rusqlite::Result<bool> {
    let mut query = db.prepare(
        "SELECT other.id FROM os_images i JOIN os_images other
           ON other.id<>i.id AND other.distro=i.distro AND other.codename=i.codename AND other.arch=i.arch
         WHERE i.id=?1 AND other.enabled=1 AND other.status='downloaded'
           AND NOT EXISTS(SELECT 1 FROM init_jobs j WHERE j.job_type='image:delete:' || other.id
                          AND j.status IN ('pending','running'))",
    )?;
    let candidates = query.query_map([id], |row| row.get(0))?;
    for candidate in candidates {
        if downloaded_assets_ready(db, candidate?).unwrap_or(false) {
            return Ok(true);
        }
    }
    Ok(false)
}

pub(crate) fn saved_configurations(db: &Connection, id: i64) -> rusqlite::Result<i64> {
    db.query_row(
        "SELECT COUNT(*) FROM machines m JOIN os_images i ON i.id=?1
         WHERE (NULLIF(m.boot_arch,'') IS NULL OR m.boot_arch=i.arch)
         AND CASE WHEN json_valid(m.install_config_json) THEN
             json_extract(m.install_config_json,'$.version_full')=COALESCE(NULLIF(i.version_full,''),i.version)
             AND json_extract(m.install_config_json,'$.distro') IN (i.distro,i.codename,i.version)
         ELSE 0 END",
        [id], |row| row.get(0),
    )
}

pub(crate) struct DeviceUsage {
    pub(crate) id: i64,
    pub(crate) label: String,
    pub(crate) reason: &'static str,
}

pub(crate) fn device_usages(db: &Connection, id: i64) -> rusqlite::Result<Vec<DeviceUsage>> {
    let Some(image) = Image::get(db, id)? else {
        return Ok(Vec::new());
    };
    let base = image.key.distro == "debian" && image.extract_method == "direct";
    let mut query = db.prepare(
        "WITH active AS (
           SELECT machine_id FROM actions WHERE status IN ('pending','running')
           UNION
           SELECT machine_id FROM installations
             WHERE install_status IN ('pending','running','installing','in_progress')
                OR ansible_status IN ('pending','running','in_progress')
         )
         SELECT m.id AS device_id, COALESCE(NULLIF(m.hostname,''),m.mac) AS label, m.boot_arch,
                m.install_config_json, m.rescue_mode, m.status, a.machine_id IS NOT NULL, 0 AS chained
         FROM machines m LEFT JOIN active a ON a.machine_id=m.id
         UNION ALL
         SELECT m.id, COALESCE(NULLIF(m.hostname,''),m.mac), m.boot_arch,
                w.chain_install_config_json, 0, m.status, 1, 1
         FROM wipes w JOIN machines m ON m.id=w.machine_id
         WHERE w.wipe_status IN ('pending','running') AND w.chain_install_config_json IS NOT NULL
         ORDER BY label, device_id, chained",
    )?;
    let mut rows = query.query([])?;
    let mut usages = Vec::new();
    while let Some(row) = rows.next()? {
        let arch: Option<String> = row.get(2)?;
        let arch = arch.as_deref().filter(|arch| !arch.is_empty());
        let raw: Option<String> = row.get(3)?;
        let config = parse_config(raw.as_deref());
        let status: String = row.get(5)?;
        let chained: bool = row.get(7)?;
        let base_operation = matches!(status.as_str(), "inventorying" | "wiping" | "testing");
        let reason = if chained {
            let install = config
                .get("install_config")
                .filter(|value| value.is_object());
            if !image.matches(install.unwrap_or(&config), arch) {
                continue;
            }
            "Installation prévue après effacement"
        } else if base
            && arch.unwrap_or("amd64") == image.key.arch
            && (row.get::<_, bool>(4)? || base_operation)
        {
            "Secours ou opération PXE"
        } else if image.matches(&config, arch) {
            if row.get::<_, bool>(6)? || base_operation || status == "installing" {
                "Opération en attente ou en cours"
            } else {
                "Configuration enregistrée compatible"
            }
        } else {
            continue;
        };
        usages.push(DeviceUsage {
            id: row.get(0)?,
            label: row.get(1)?,
            reason,
        });
    }
    usages.dedup_by(|a, b| a.id == b.id && a.reason == b.reason);
    Ok(usages)
}

pub(crate) fn change(db: &Connection, id: i64, requested: Change) -> Result<Changed, ErrorBox> {
    let Some(image) = Image::get(db, id)? else {
        return Ok(Changed::Unavailable);
    };
    let name = format!("image:delete:{id}");
    let existing = db.query_row(
        "SELECT id FROM init_jobs WHERE job_type=?1 AND status IN ('pending','running') LIMIT 1",
        [&name], |row| row.get::<_,i64>(0),
    ).optional()?;
    if let Some(job) = existing {
        return Ok(if matches!(requested, Change::Delete) {
            Changed::Queued(job)
        } else {
            Changed::Blocked(BlockReason::Deleting)
        });
    }
    let http = http_root()?;
    image.key.path(&http)?;
    // Un transfert muet n’interdit plus que de le relancer.
    let transfer_active = transferring(&image)
        && !(matches!(requested, Change::Download) && transfer_stalled(db, id)?);
    let active = active_operations(db, &image)?;
    let last_rescue = last_rescue_image(db, &image, &http)?;
    let reason = if transfer_active {
        Some(BlockReason::Transfer)
    } else if active {
        Some(BlockReason::InUse)
    } else if last_rescue {
        Some(BlockReason::Rescue)
    } else {
        None
    };
    match requested {
        Change::Enable(enabled) => {
            let enabled = enabled.unwrap_or(!image.enabled);
            let requeue = enabled && matches!(image.status.as_str(), "pending" | "failed");
            if !enabled {
                if let Some(reason) = reason {
                    return Ok(Changed::Blocked(reason));
                }
            } else if requeue && active {
                return Ok(Changed::Blocked(BlockReason::InUse));
            }
            db.execute(
                "UPDATE os_images SET enabled=?2,
                        status=CASE WHEN ?3 THEN 'pending' ELSE status END,
                        error_msg=CASE WHEN ?3 THEN NULL ELSE error_msg END WHERE id=?1",
                params![id, enabled, requeue],
            )?;
        }
        Change::Download => {
            if let Some(reason) = reason {
                return Ok(Changed::Blocked(reason));
            }
            db.execute(
                "UPDATE os_images SET enabled=1,status='pending',error_msg=NULL,updated_at=CURRENT_TIMESTAMP
                 WHERE id=?1",
                [id],
            )?;
        }
        Change::Delete => {
            if let Some(reason) = reason {
                return Ok(Changed::Blocked(reason));
            }
            let references = model_references(db, id)?;
            if !references.is_empty() {
                return Ok(Changed::Blocked(BlockReason::Models(references)));
            }
            db.execute(
                "INSERT INTO init_jobs(job_type,status,message,log)
                        VALUES(?1,'pending','Suppression de l’image en attente',?2)",
                params![name, serde_json::to_string(&image.key)?],
            )?;
            return Ok(Changed::Queued(db.last_insert_rowid()));
        }
    }
    Ok(Changed::Updated)
}

pub(crate) struct BootImage {
    pub(crate) distro: String,
    pub(crate) version: String,
    pub(crate) arch: String,
    pub(crate) status: String,
    pub(crate) enabled: bool,
    pub(crate) available: bool,
    pub(crate) deleting: bool,
}

pub(crate) fn boot_summary(
    db: &Connection,
    root: &Path,
) -> rusqlite::Result<(usize, Vec<BootImage>)> {
    let mut stmt = db.prepare(
        "SELECT id,distro,version,version_full,arch,status,enabled,
                EXISTS(SELECT 1 FROM init_jobs WHERE job_type='image:delete:' || os_images.id
                       AND status IN ('pending','running'))
         FROM os_images ORDER BY enabled DESC,COALESCE(updated_at,created_at) DESC,id DESC",
    )?;
    let mut rows = stmt.query([])?;
    let mut ready = 0;
    let mut preview = Vec::new();
    while let Some(row) = rows.next()? {
        let status: String = row.get(5)?;
        let enabled: bool = row.get(6)?;
        if !(enabled && status == "downloaded") && preview.len() >= 5 {
            continue;
        }
        let key = ImageKey {
            id: row.get(0)?,
            distro: row.get(1)?,
            version: row.get(2)?,
            version_full: row.get(3)?,
            arch: row.get(4)?,
        };
        let deleting: bool = row.get(7)?;
        let available = status == "downloaded" && !deleting && key.available(root).unwrap_or(false);
        ready += usize::from(enabled && available);
        if preview.len() < 5 {
            preview.push(BootImage {
                distro: key.distro,
                version: key.version_full.filter(|value| !value.is_empty()).unwrap_or(key.version),
                arch: key.arch,
                status,
                enabled,
                available,
                deleting,
            });
        }
    }
    Ok((ready, preview))
}

pub(crate) fn is_last_rescue(db: &Connection, id: i64) -> Result<bool, ErrorBox> {
    match Image::get(db, id)? {
        Some(image) => last_rescue_image(db, &image, &http_root()?),
        None => Ok(false),
    }
}

pub(crate) fn downloaded_assets_ready(db: &Connection, id: i64) -> Result<bool, ErrorBox> {
    let Some(image) = Image::get(db, id)?.filter(|image| image.status == "downloaded") else {
        return Ok(false);
    };
    let root = http_root()?;
    if !image.key.available(&root).unwrap_or(false) {
        return Ok(false);
    }
    if matches!(image.key.distro.as_str(), "ubuntu" | "proxmox") {
        let path = image.key.path(&root)?;
        return Ok(retained_iso_at(&root, &path));
    }
    Ok(true)
}

pub(crate) fn retained_iso_available(db: &Connection, id: i64) -> Result<bool, ErrorBox> {
    let Some(image) = Image::get(db, id)? else {
        return Ok(false);
    };
    let root = http_root()?;
    Ok(retained_iso_at(&root, &image.key.path(&root)?))
}

fn retained_iso_at(root: &Path, image: &Path) -> bool {
    match crate::iso_storage::open_retained(root, image) {
        Ok(Some(_)) => true,
        Ok(None) => image
            .join("source.iso")
            .metadata()
            .is_ok_and(|file| file.is_file() && file.len() > 0),
        Err(_) => false,
    }
}

fn http_root() -> Result<PathBuf, ErrorBox> {
    let http = std::env::var_os("PXE_HTTP_ROOT")
        .filter(|root| !root.is_empty())
        .or_else(|| std::env::var_os("HTTP_ROOT").filter(|root| !root.is_empty()))
        .map(PathBuf::from)
        .ok_or("Missing HTTP root")?;
    if !http.is_absolute() {
        return Err("Invalid HTTP root".into());
    }
    Ok(http)
}

pub(super) fn reserve_deletion(path: &Path, image_id: i64, job_id: i64) -> Result<(), ErrorBox> {
    // These calls read the identity of this process.
    if unsafe { libc::geteuid() == 0 || libc::getegid() == 0 }
        || image_id <= 0
        || job_id <= 0
        || !path.is_absolute()
    {
        return Err("Invalid image deletion request".into());
    }
    let http = http_root()?;
    let mut db = connect(
        path,
        OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NOFOLLOW,
    )?;
    // BEGIN IMMEDIATE reserves writes before the first snapshot read, including
    // changes to replacements and assignments while the parent stages files.
    let transaction = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let image = Image::get(&transaction, image_id)?.ok_or("Image unavailable")?;
    let snapshot: String = transaction.query_row(
        "SELECT log FROM init_jobs WHERE id=? AND job_type=? AND status='running'",
        params![job_id, format!("image:delete:{image_id}")],
        |row| row.get(0),
    )?;
    if serde_json::from_str::<ImageKey>(&snapshot)? != image.key
        || !can_delete(&transaction, &image, &http)?
    {
        return Err("Image deletion refused".into());
    }

    let mut output = io::stdout().lock();
    output.write_all(b"READY\n")?;
    output.flush()?;
    let mut signal = String::new();
    io::stdin().lock().take(8).read_line(&mut signal)?;
    if signal != "COMMIT\n" {
        return Err("Worker did not confirm staging".into());
    }
    if transaction.execute("DELETE FROM os_images WHERE id=?", [image_id])? != 1
        || transaction.query_row(
            "SELECT EXISTS(SELECT 1 FROM os_images WHERE id=?)",
            [image_id],
            |row| row.get::<_, bool>(0),
        )?
    {
        return Err("SQLite did not confirm image deletion".into());
    }
    transaction.commit()?;
    output.write_all(b"COMMITTED\n")?;
    output.flush()?;
    Ok(())
}

fn can_delete(db: &Connection, image: &Image, http: &Path) -> Result<bool, ErrorBox> {
    image.key.path(http)?;
    Ok(!transferring(image)
        && !last_rescue_image(db, image, http)?
        && !active_operations(db, image)?
        && model_references(db, image.key.id)?.is_empty())
}

// Un transfert publie son avancement à quelques secondes d’intervalle ; les contrôles d’intégrité
// d’une grosse image, eux, se taisent pendant qu’ils travaillent.
pub(crate) const STALL_MINUTES: u32 = 5;

pub(crate) fn transfer_stalled(db: &Connection, id: i64) -> rusqlite::Result<bool> {
    db.query_row(
        "SELECT EXISTS(SELECT 1 FROM os_images WHERE id=?1 AND status='downloading'
             AND julianday(updated_at)<julianday('now',?2))",
        params![id, format!("-{STALL_MINUTES} minutes")],
        |row| row.get(0),
    )
}

fn transferring(image: &Image) -> bool {
    matches!(
        image.status.as_str(),
        "downloading" | "finalizing" | "cancelling"
    ) || (image.status == "pending" && image.enabled)
}

fn last_rescue_image(db: &Connection, image: &Image, http: &Path) -> Result<bool, ErrorBox> {
    let base = image.key.distro == "debian" && image.extract_method == "direct";
    if base
        && image.enabled
        && image.status == "downloaded"
        && !crate::alpine::menus_ready(db, http)?
        && image.key.available(http)?
    {
        let mut replacements = db.prepare(
            "SELECT id,distro,version,version_full,arch FROM os_images
             WHERE distro='debian' AND arch=? AND extract_method='direct'
             AND id<>? AND enabled=1 AND status='downloaded'",
        )?;
        let mut rows = replacements.query(params![image.key.arch, image.key.id])?;
        while let Some(row) = rows.next()? {
            let candidate = ImageKey {
                id: row.get(0)?,
                distro: row.get(1)?,
                version: row.get(2)?,
                version_full: row.get(3)?,
                arch: row.get(4)?,
            };
            if candidate.available(http)? {
                return Ok(false);
            }
        }
        return Ok(true);
    }
    Ok(false)
}

fn active_operations(db: &Connection, image: &Image) -> Result<bool, ErrorBox> {
    let base = image.key.distro == "debian" && image.extract_method == "direct";
    let mut assigned = db.prepare(
        "WITH active AS (
           SELECT machine_id FROM actions WHERE status IN ('pending','running')
           UNION
           SELECT machine_id FROM installations
             WHERE install_status IN ('pending','running','installing','in_progress')
                OR ansible_status IN ('pending','running','in_progress')
         )
         SELECT m.status, m.boot_arch, m.rescue_mode, m.install_config_json, a.machine_id IS NOT NULL
         FROM machines m LEFT JOIN active a ON a.machine_id=m.id",
    )?;
    let mut rows = assigned.query([])?;
    while let Some(row) = rows.next()? {
        let status: String = row.get(0)?;
        let arch: Option<String> = row.get(1)?;
        let in_rescue: bool = row.get(2)?;
        let raw: Option<String> = row.get(3)?;
        let active: bool = row.get(4)?;
        let config = parse_config(raw.as_deref());
        let base_operation = matches!(status.as_str(), "inventorying" | "wiping" | "testing");
        let uses_base = base
            && arch
                .as_deref()
                .filter(|arch| !arch.is_empty())
                .unwrap_or("amd64")
                == image.key.arch
            && (in_rescue || base_operation);
        if uses_base
            || (image.matches(&config, arch.as_deref())
                && (active || base_operation || status == "installing"))
        {
            return Ok(true);
        }
    }
    let mut chains = db.prepare(
        "SELECT w.chain_install_config_json, m.boot_arch
         FROM wipes w JOIN machines m ON m.id=w.machine_id
         WHERE w.wipe_status IN ('pending','running') AND w.chain_install_config_json IS NOT NULL",
    )?;
    let mut rows = chains.query([])?;
    while let Some(row) = rows.next()? {
        let raw: String = row.get(0)?;
        let arch: Option<String> = row.get(1)?;
        let config = parse_config(Some(&raw));
        let inner = config
            .get("install_config")
            .filter(|value| value.is_object());
        if image.matches(inner.unwrap_or(&config), arch.as_deref()) {
            return Ok(true);
        }
    }
    Ok(false)
}

fn parse_config(raw: Option<&str>) -> Value {
    raw.and_then(|json| serde_json::from_str(json).ok())
        .unwrap_or_default()
}

impl Image {
    fn matches(&self, config: &Value, arch: Option<&str>) -> bool {
        if arch.is_some_and(|arch| !arch.is_empty() && arch != self.key.arch) {
            return false;
        }
        let distro = php_string(&config["distro"]);
        let version = php_string(&config["version_full"]);
        !distro.is_empty()
            && (distro == self.key.distro
                || self.codename.as_deref() == Some(distro.as_str())
                || distro == self.key.version)
            && (version.is_empty()
                || self.key.version_full.as_deref() == Some(version.as_str())
                || version == self.key.version)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, time::SystemTime};

    #[test]
    fn retained_iso_reports_legacy_file_and_unavailable_volume() {
        let nonce = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!("pxe-iso-{}-{nonce}", std::process::id()));
        let image = root.join("netboot/ubuntu/24.04.1/amd64");
        fs::create_dir_all(&image).unwrap();
        let iso = image.join("source.iso");
        let missing = retained_iso_at(&root, &image);
        fs::write(&iso, []).unwrap();
        let zero_bytes = retained_iso_at(&root, &image);
        fs::write(&iso, b"fixture").unwrap();
        let legacy = retained_iso_at(&root, &image);
        fs::write(
            image.join(crate::iso_storage::RETAINED),
            b"/fixture-missing-volume\n",
        )
        .unwrap();
        let invalid_record = retained_iso_at(&root, &image);
        fs::remove_dir_all(&root).unwrap();
        assert_eq!(
            [missing, zero_bytes, legacy, invalid_record],
            [false, false, true, false]
        );
    }
}

impl ImageKey {
    pub(crate) fn from_deletion(raw: &str, id: i64) -> Result<Self, ErrorBox> {
        let key: Self = serde_json::from_str(raw)?;
        if id <= 0 || key.id != id {
            return Err("Identifiant d’image invalide".into());
        }
        Ok(key)
    }

    pub(crate) fn current(&self, db: &Connection) -> rusqlite::Result<Option<bool>> {
        Ok(Image::get(db, self.id)?.map(|image| image.key == *self))
    }

    pub(crate) fn path(&self, root: &Path) -> Result<PathBuf, ErrorBox> {
        let mut path = root.join("netboot");
        let mut push = |component: &str| -> Result<(), ErrorBox> {
            if !safe_netboot_component(component) {
                return Err("Invalid netboot image path".into());
            }
            path.push(component);
            Ok(())
        };
        if let Some(version) = self
            .version_full
            .as_deref()
            .filter(|version| !version.is_empty())
        {
            push(&self.distro)?;
            push(version)?;
        } else {
            push(&self.version)?;
        }
        push(&self.arch)?;
        Ok(path)
    }

    fn available(&self, root: &Path) -> Result<bool, ErrorBox> {
        let path = self.path(root)?;
        if self.distro == crate::catalog::xcp_ng::FAMILY {
            return Ok(path == root.join(crate::catalog::xcp_ng::DIRECTORY)
                && root
                    .canonicalize()
                    .is_ok_and(|root| crate::catalog::xcp_ng::ready(&root)));
        }
        if self.distro == "oracle" {
            return Ok(self.version_full.as_deref().is_some_and(|version| {
                crate::catalog::oracle::media(version, &self.arch).is_some()
                    && root
                        .canonicalize()
                        .is_ok_and(|root| crate::catalog::oracle::ready(&root, &path))
            }));
        }
        let required = if self.distro == "opensuse" {
            crate::catalog::suse::FILES
        } else {
            &["linux", "initrd.gz"]
        };
        Ok(required.iter().all(|name| {
            OpenOptions::new()
                .read(true)
                .custom_flags(libc::O_NONBLOCK)
                .open(path.join(name))
                .and_then(|file| file.metadata())
                .is_ok_and(|info| info.is_file() && info.len() > 0)
        }))
    }
}

pub(crate) fn safe_netboot_component(component: &str) -> bool {
    component
        .as_bytes()
        .first()
        .is_some_and(u8::is_ascii_alphanumeric)
        && !component.contains("..")
        && component
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"._-".contains(&byte))
}
