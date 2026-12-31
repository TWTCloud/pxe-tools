// SPDX-License-Identifier: AGPL-3.0-only

mod media;

use super::storage;
use crate::{connect, images::ImageKey, imported_media::MediaKey, iso_storage};
use rusqlite::{params, Connection, OpenFlags, OptionalExtension, TransactionBehavior};
use std::{
    env,
    error::Error,
    fs::{self, File},
    io::{self, Read, Write},
    net::Shutdown,
    os::{
        fd::OwnedFd,
        unix::{fs::MetadataExt, net::UnixStream},
    },
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    thread,
    time::{Duration, Instant},
};

type ErrorBox = Box<dyn Error + Send + Sync>;
const FILES: [&str; 3] = ["linux", "initrd.gz", "firmware.cpio.gz"];

pub(super) fn run(database: &Path, job: i64, kind: &str, http: &Path) -> Result<(), ErrorBox> {
    let target = kind
        .strip_prefix("image:delete:")
        .ok_or("Type de tâche de suppression invalide")?;
    let mut db = connect(
        database,
        OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NOFOLLOW,
    )?;
    if let Some(media) = MediaKey::parse(target) {
        if claim(&mut db, job, kind)?.is_none() {
            return Ok(());
        }
        trusted_http_root(http)?;
        let (status, message) = match media::remove(&mut db, job, http, &media)? {
            media::Outcome::Removed(freed) => ("success", media::report(freed)),
            media::Outcome::Refused(reason) => ("failed", format!("Retrait refusé. {reason}")),
        };
        return finish(&db, job, status, &message);
    }
    let id: i64 = target.parse()?;
    if id <= 0 || kind != format!("image:delete:{id}") {
        return Err("Identifiant d’image invalide".into());
    }
    let Some(snapshot) = claim(&mut db, job, kind)? else {
        return Ok(());
    };
    let key = ImageKey::from_deletion(&snapshot, id)?;

    trusted_http_root(http)?;
    let image = key.path(http)?;
    if image
        .strip_prefix(http)?
        .components()
        .any(|part| part.as_os_str().len() > 128)
    {
        return Err("Chemin de l’image trop long".into());
    }
    let directory = storage::directory(&image, false)?;
    let ubuntu = image.strip_prefix(http)?.starts_with("netboot/ubuntu");
    let tree = if image.strip_prefix(http)?.starts_with("netboot/oracle") {
        Some(crate::catalog::oracle::TREE)
    } else if image.strip_prefix(http)? == Path::new(crate::catalog::xcp_ng::DIRECTORY) {
        Some(crate::catalog::xcp_ng::TREE)
    } else {
        None
    };
    let opensuse = image.strip_prefix(http)?.starts_with("netboot/opensuse");
    let retained = if ubuntu {
        match iso_storage::retained_directory(http, &image)? {
            Some(directory) => Some(directory),
            None => iso_storage::retained_directory_for(http, &image, &staged_name(iso_storage::RETAINED, job))?,
        }
    } else {
        None
    };
    let files = directory.as_ref().map(|directory| {
        ImageFiles::new(directory, job, ubuntu, tree, opensuse, retained.as_ref())
    });
    if let Err(error) = remove_image(&db, database, id, job, http, &key, files.as_ref()) {
        Err(error)
    } else {
        finish(&db, job, "success", "Image et fichiers locaux supprimés.")
    }
}

fn claim(db: &mut Connection, job: i64, kind: &str) -> Result<Option<String>, ErrorBox> {
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let snapshot = tx
        .query_row(
            "SELECT COALESCE(log,'') FROM init_jobs WHERE id=?1 AND job_type=?2 AND status='pending'",
            params![job, kind],
            |row| row.get(0),
        )
        .optional()?;
    if snapshot.is_some() {
        tx.execute(
            "UPDATE init_jobs SET status='running',started_at=CURRENT_TIMESTAMP,
             updated_at=CURRENT_TIMESTAMP WHERE id=?1",
            [job],
        )?;
        tx.commit()?;
    }
    Ok(snapshot)
}

fn finish(db: &Connection, job: i64, status: &str, message: &str) -> Result<(), ErrorBox> {
    db.execute(
        "UPDATE init_jobs SET status=?2, message=?3,
         progress_percent=CASE WHEN ?2='success' THEN 100 ELSE progress_percent END,
         ended_at=CURRENT_TIMESTAMP,updated_at=CURRENT_TIMESTAMP WHERE id=?1",
        params![job, status, message],
    )?;
    Ok(())
}

pub(super) fn trusted_http_root(http: &Path) -> Result<(), ErrorBox> {
    // The installed worker owns the on-disk assets. The SQLite reservation
    // runs with the web account, which cannot write these directories.
    if unsafe { libc::geteuid() } != 0 {
        return Err("Suppression réservée au worker de l’instance".into());
    }
    match env::var("PXE_SERVICE_MANAGER").as_deref() {
        Ok("systemd") => {
            let base = storage::directory(Path::new("/var/lib/pxe-tools-native"), false)?
                .ok_or("Configuration native protégée introuvable")?;
            let marker = storage::marker(&base, "runtime.env")?;
            let mut values = marker
                .split(|byte| *byte == b'\n')
                .filter_map(|line| line.strip_prefix(b"HTTP_ROOT="));
            if values.next() != Some(http.as_os_str().as_encoded_bytes()) || values.next().is_some()
            {
                return Err("La racine HTTP diffère de la configuration native".into());
            }
        }
        Ok("s6") if http == Path::new("/srv/http") && Path::new("/.dockerenv").is_file() => {
            let root = storage::directory(http, false)?.ok_or("Racine HTTP Docker absente")?;
            if storage::marker(&root, ".pxe-netboot-root-v1")? != b"pxe-netboot-root-v1\n" {
                return Err("Marqueur HTTP Docker invalide".into());
            }
            for name in ["netboot", "static-bin"] {
                storage::directory(&http.join(name), false)?
                    .ok_or("Répertoire de démarrage Docker absent")?;
            }
        }
        _ => return Err("Superviseur ou racine HTTP non pris en charge".into()),
    }
    Ok(())
}

fn remove_image(
    db: &Connection,
    database: &Path,
    id: i64,
    job: i64,
    http: &Path,
    key: &ImageKey,
    files: Option<&ImageFiles<'_>>,
) -> Result<(), ErrorBox> {
    let debian_files = if key.path(http)?.starts_with(http.join("netboot/debian")) {
        files.cloned().map(|files| files.with_debian_iso(job))
    } else {
        None
    };
    let files = debian_files.as_ref().or(files);
    let result = remove_image_files(db, database, id, job, http, key, files);
    if result.is_err() && key.current(db).is_ok_and(|matched| matched.is_some()) {
        if let Some(files) = files {
            if let Err(error) = files.restore() {
                eprintln!("Rust image deletion #{job} restoration: {error}");
            }
        }
    }
    result
}

fn remove_image_files(
    db: &Connection,
    database: &Path,
    id: i64,
    job: i64,
    http: &Path,
    key: &ImageKey,
    files: Option<&ImageFiles<'_>>,
) -> Result<(), ErrorBox> {
    match key.current(db)? {
        Some(false) => return Err("L’image a changé depuis la demande".into()),
        None => {}
        Some(true) => {
            if let Some(files) = files {
                files.restore()?;
            }
            reserve(database, id, job, http, files)?;
            if key.current(db)?.is_some() {
                return Err("La base n’a pas confirmé la suppression de l’image".into());
            }
        }
    }
    if let Some(files) = files {
        files.cleanup()?;
    }
    Ok(())
}

fn reserve(
    database: &Path,
    id: i64,
    job: i64,
    http: &Path,
    files: Option<&ImageFiles<'_>>,
) -> Result<(), ErrorBox> {
    let (mut control, peer) = UnixStream::pair()?;
    let reader = peer.try_clone()?;
    control.set_read_timeout(Some(Duration::from_secs(15)))?;
    control.set_write_timeout(Some(Duration::from_secs(15)))?;
    let mut invocation = Command::new("/usr/bin/setpriv");
    invocation
        .args([
            "--reuid=www-data",
            "--regid=www-data",
            "--clear-groups",
            "--no-new-privs",
            "--",
        ])
        .arg(env::current_exe()?)
        .arg("--reserve-image-deletion")
        .arg(id.to_string())
        .arg(job.to_string())
        .arg(database)
        .env_clear()
        .env("LANG", "C.UTF-8")
        .env("PXE_HTTP_ROOT", http)
        .stdin(Stdio::from(OwnedFd::from(reader)))
        .stdout(Stdio::from(OwnedFd::from(peer)))
        .stderr(Stdio::null());
    let mut child = invocation.spawn()?;
    drop(invocation);
    let result = (|| {
        signal(&mut control, b"READY\n")?;
        if let Some(files) = files {
            files.stage()?;
        }
        control.write_all(b"COMMIT\n")?;
        control.shutdown(Shutdown::Write)?;
        signal(&mut control, b"COMMITTED\n")?;
        wait(&mut child)
    })();
    if result.is_err() {
        let _ = child.kill();
        let _ = child.wait();
    }
    result
}

fn signal<const N: usize>(control: &mut UnixStream, expected: &[u8; N]) -> Result<(), ErrorBox> {
    let mut reply = [0u8; N];
    control.read_exact(&mut reply)?;
    if &reply != expected {
        return Err("Réponse de réservation invalide".into());
    }
    Ok(())
}

fn wait(child: &mut Child) -> Result<(), ErrorBox> {
    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline {
        if let Some(status) = child.try_wait()? {
            return if status.success() {
                Ok(())
            } else {
                Err("Réservation interrompue".into())
            };
        }
        thread::sleep(Duration::from_millis(50));
    }
    Err("La réservation ne s’est pas terminée".into())
}

#[derive(Clone)]
struct ImageFiles<'a> {
    directory: &'a File,
    /// Kept on the server's own disk: renamed while the reservation holds SQLite's write lock.
    files: Vec<(PathBuf, PathBuf)>,
    /// The ISO on its volume, and its name while staged. A share may stop answering at any
    /// time: it is never touched while SQLite is locked.
    iso: Option<(&'a File, (PathBuf, PathBuf))>,
}

fn staged_name(name: &str, job: i64) -> String {
    format!("{name}.pxe-delete-{job}")
}

impl<'a> ImageFiles<'a> {
    fn new(
        directory: &'a File,
        job: i64,
        ubuntu: bool,
        tree: Option<&str>,
        opensuse: bool,
        retained: Option<&'a File>,
    ) -> Self {
        let root = storage::descriptor_path(directory);
        let pair = |root: &Path, name| (root.join(name), root.join(staged_name(name, job)));
        let mut files: Vec<_> = FILES.into_iter().map(|name| pair(&root, name)).collect();
        if ubuntu || opensuse {
            files.push(pair(&root, "source.iso"));
        }
        if opensuse {
            files.push(pair(&root, ".pxe-media.json"));
        }
        if let Some(tree) = tree {
            files.push(pair(&root, tree));
        }
        let iso = retained.map(|retained| {
            // The record is what makes the ISO reachable: staging it is enough.
            files.push(pair(&root, iso_storage::RETAINED));
            (retained, pair(&storage::descriptor_path(retained), "source.iso"))
        });
        Self { directory, files, iso }
    }

    fn with_debian_iso(mut self, job: i64) -> Self {
        let root = storage::descriptor_path(self.directory);
        self.files.push((
            root.join("source.iso"),
            root.join(staged_name("source.iso", job)),
        ));
        self
    }

    fn restore(&self) -> io::Result<()> {
        restore(&self.files)?;
        self.directory.sync_all()?;
        // A deletion interrupted before this version may have renamed the ISO too.
        if let Some((volume, iso)) = &self.iso {
            restore(std::slice::from_ref(iso))?;
            volume.sync_all()?;
        }
        Ok(())
    }

    fn stage(&self) -> io::Result<()> {
        let entries = entries(&self.files)?;
        if entries.iter().any(|(_, staged)| *staged) {
            return Err(storage::invalid("Une réserve existe déjà pour cette image"));
        }
        for ((target, staged), (present, _)) in self.files.iter().zip(entries) {
            if present {
                fs::rename(target, staged)?;
            }
        }
        self.directory.sync_all()
    }

    /// Only once SQLite has confirmed the deletion.
    fn cleanup(&self) -> io::Result<()> {
        let local = entries(&self.files)?;
        // The volume first: the staged record is what lets a retry find it again.
        if let Some((volume, (iso, staged))) = &self.iso {
            // The same version may have been prepared again since: its record is then back,
            // and the ISO belongs to it.
            if local.last() == Some(&(false, true)) && exists(iso, false)? {
                fs::remove_file(iso)?;
            }
            if exists(staged, false)? {
                fs::remove_file(staged)?;
            }
            volume.sync_all()?;
        }
        for ((original, staged), (_, reserved)) in self.files.iter().zip(local) {
            if reserved {
                if iso_tree(original) {
                    fs::remove_dir_all(staged)?;
                } else {
                    fs::remove_file(staged)?;
                }
            }
        }
        self.directory.sync_all()
    }
}

fn iso_tree(path: &Path) -> bool {
    path.ends_with(crate::catalog::oracle::TREE) || path.ends_with(crate::catalog::xcp_ng::TREE)
}

fn entries(files: &[(PathBuf, PathBuf)]) -> io::Result<Vec<(bool, bool)>> {
    files
        .iter()
        .map(|(original, staged)| {
            let directory = iso_tree(original);
            Ok((exists(original, directory)?, exists(staged, directory)?))
        })
        .collect()
}

fn restore(files: &[(PathBuf, PathBuf)]) -> io::Result<()> {
    let entries = entries(files)?;
    if entries.contains(&(true, true)) {
        return Err(storage::invalid("Fichier et réserve présents ensemble"));
    }
    for ((target, staged), (_, reserved)) in files.iter().zip(entries) {
        if reserved {
            fs::rename(staged, target)?;
        }
    }
    Ok(())
}

fn exists(path: &Path, directory: bool) -> io::Result<bool> {
    let info = match fs::symlink_metadata(path) {
        Ok(info) => info,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(false),
        Err(error) => return Err(error),
    };
    let protected = if directory {
        info.is_dir() && info.uid() == 0 && info.mode() & 0o022 == 0
    } else {
        storage::protected_file(&info)
    };
    if !protected {
        return Err(storage::invalid("Artefact d’image non protégé"));
    }
    Ok(true)
}
