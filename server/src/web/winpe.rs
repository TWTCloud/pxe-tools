// SPDX-License-Identifier: LGPL-3.0-only

mod answer;
pub(super) mod script_signature;
mod stock;

pub(in crate::web) use answer::{Unattended, LOCALES};

use super::{
    admin::escape,
    bytes, plain,
    setup::redirect,
    ui::{page, ConsoleSection},
    ErrorBox, Reply,
};
use crate::{configured_database, connect, setting};
use hyper::{Response, StatusCode};
use rusqlite::{params, Connection, OpenFlags, TransactionBehavior};
use serde::Deserialize;
use std::{
    fmt::Write,
    fs::{self, OpenOptions},
    io::{self, Read},
    net::{IpAddr, Ipv4Addr},
    os::unix::fs::OpenOptionsExt,
    path::Path,
    thread,
    time::{Duration, Instant},
};

pub(super) const PREFIX: &str = "/pxe/windows/";
pub(super) const BOOT: &str = "/pxe/windows/boot.ipxe";
pub(super) const STOCK: &str = "/pxe/windows/media/";
pub(super) const SETTINGS: &str = "/settings/windows";
pub(super) const FILES: [&str; 4] = ["wimboot", "BCD", "boot.sdi", "boot.wim"];
const SELECTION: &str = "winpe_edition";
const MANIFEST_LIMIT: u64 = 32768;
// Au-delà de la pause du worker après une erreur (30 s), en deçà des 60 s que WinPE accorde à la réponse.
const LOADER_WITHDRAWAL: Duration = Duration::from_secs(45);

pub(super) struct Edition {
    id: String,
    label: String,
    image_index: u8,
    installation_image: Option<String>,
    server: bool,
    evaluation: bool,
}

#[derive(Deserialize)]
struct PreparedMedia {
    edition: String,
    edition_label: String,
    image_index: u8,
    install_image: Option<String>,
    install_sha256: Option<String>,
}

pub(super) enum BootEdition {
    Legacy,
    Imported(String),
    Stock { edition: String, key: String, interactive_answer: bool },
    Disk { label: String },
}

pub(super) enum Editions {
    Legacy,
    Imported(Vec<Edition>),
    Invalid,
}

pub(super) fn windows_iso_ready(root: &Path, digest: &str) -> bool {
    stock::Media::read(root, digest).is_some()
}

/// Ce qu’un média Windows contient, même quand il lui manque un fichier.
pub(super) struct Contents {
    pub(super) editions: Vec<String>,
    pub(super) install_sha256: Option<String>,
    pub(super) ready: bool,
}

#[derive(Deserialize)]
struct Installation {
    install_sha256: Option<String>,
    size: Option<u64>,
}

pub(super) fn iso_contents(root: &Path, digest: &str) -> Contents {
    if let Some(media) = stock::Media::read(root, digest) {
        return Contents {
            editions: media.editions.into_iter().map(|image| image.label).collect(),
            install_sha256: Some(media.install_sha256),
            ready: true,
        };
    }
    let manifest = root.join("media/windows").join(digest).join("media.json");
    Contents {
        editions: Vec::new(),
        install_sha256: read_manifest::<Installation>(&manifest).ok().and_then(|media| media.install_sha256),
        ready: false,
    }
}

pub(super) fn archive_contents(directory: &Path) -> Contents {
    let Ok(media) = prepared_media(directory) else {
        return Contents { editions: Vec::new(), install_sha256: None, ready: false };
    };
    let ready = FILES.into_iter().chain(media.install_image.as_deref()).all(|name| {
        fs::symlink_metadata(directory.join(name)).is_ok_and(|file| file.is_file() && file.len() > 0)
    });
    Contents { editions: vec![media.edition_label], install_sha256: media.install_sha256, ready }
}

/// La taille de chaque image du cache, d’après la fiche de l’ISO dont elle vient.
pub(super) fn cached_sizes(cache: &Path) -> std::collections::HashMap<String, u64> {
    fs::read_dir(cache)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|entry| {
            entry.file_name().to_str().is_some_and(|name| name.starts_with("iso-") && name.ends_with(".json"))
        })
        .filter_map(|entry| {
            let record = read_manifest::<Installation>(&entry.path()).ok()?;
            Some((record.install_sha256?, record.size?))
        })
        .collect()
}

pub(super) fn image_library(root: &Path) -> Vec<(&'static str, Vec<String>)> {
    let Ok(Editions::Imported(editions)) = Editions::load(root) else { return Vec::new() };
    let mut groups = std::collections::BTreeMap::new();
    for edition in editions {
        let (key, title) = if let Some((iso, _)) = crate::deployment_model::windows_iso_edition(&edition.id) {
            (iso.to_owned(), "ISO Windows x64")
        } else {
            (edition.id, "Archive WinPE")
        };
        groups.entry(key).or_insert_with(|| (title, Vec::new())).1.push(edition.label);
    }
    groups.into_values().collect()
}

impl Editions {
    pub(super) fn load(root: &Path) -> Result<Self, ErrorBox> {
        let legacy = root.join("winpe/amd64");
        let entries = match fs::read_dir(&legacy) {
            Ok(entries) => Some(entries),
            Err(error) if error.kind() == io::ErrorKind::NotFound => None,
            Err(error) => return Err(error.into()),
        };
        let mut editions = Vec::new();
        for entry in entries.into_iter().flatten() {
            let entry = entry?;
            let name = entry.file_name();
            let Some(id) = name
                .to_str()
                .filter(|name| crate::deployment_model::edition(name))
            else {
                continue;
            };
            if !entry.file_type()?.is_dir() {
                continue;
            }
            if editions.len() == 32 {
                return Err("Le serveur accepte au plus 32 éditions Windows".into());
            }
            let directory = entry.path();
            let media = prepared_media(&directory)?;
            if media.edition.is_empty()
                || media.edition.len() > 40
                || !media
                    .edition
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric())
                || media.edition_label.trim().is_empty()
                || media.edition_label.len() > 120
                || media.edition_label.chars().any(char::is_control)
                || !(1..=128).contains(&media.image_index)
            {
                return Err("Le manifeste d’une édition Windows est invalide".into());
            }
            for asset in FILES {
                let file = fs::symlink_metadata(directory.join(asset))?;
                if !file.is_file() || file.len() == 0 {
                    return Err(
                        "Une édition Windows nécessite quatre fichiers WinPE ordinaires".into(),
                    );
                }
            }
            match (&media.install_image, &media.install_sha256) {
                (Some(image), Some(sha256))
                    if matches!(image.as_str(), "install.wim" | "install.esd")
                        && sha256.len() == 64
                        && sha256.bytes().all(|byte| byte.is_ascii_hexdigit()) =>
                {
                    let image = fs::symlink_metadata(directory.join(image))?;
                    if !image.is_file() || image.len() == 0 {
                        return Err(
                            "L’image d’installation Windows est vide ou indisponible".into()
                        );
                    }
                }
                (None, None) => {}
                _ => {
                    return Err(
                        "Les métadonnées de l’image d’installation Windows sont invalides".into(),
                    )
                }
            }
            editions.push(Edition {
                id: id.to_owned(),
                label: media.edition_label,
                image_index: media.image_index,
                installation_image: media.install_image,
                server: false,
                evaluation: false,
            });
        }
        for media in stock::collection(root) {
            for image in media.editions {
                editions.push(Edition {
                    id: format!("iso:{}:{}", media.iso_sha256, image.index),
                    label: image.label,
                    image_index: image.index,
                    installation_image: Some(media.install_image.clone()),
                    // ServerRdsh is the multi-session edition of Windows 10/11 Enterprise.
                    server: image.id.starts_with("Server") && image.id != "ServerRdsh",
                    evaluation: image.id.ends_with("Eval"),
                });
            }
        }
        if editions.is_empty() {
            return Ok(Self::Legacy);
        }
        editions.sort_by(|left, right| left.label.cmp(&right.label));
        Ok(Self::Imported(editions))
    }

    pub(super) fn label(&self, id: &str) -> Option<&str> {
        let Self::Imported(editions) = self else { return None; };
        editions.iter().find(|edition| edition.id == id).map(|edition| edition.label.as_str())
    }

    pub(super) fn server(&self, id: &str) -> bool {
        matches!(self, Self::Imported(editions) if editions.iter().any(|edition| edition.id == id && edition.server))
    }

    pub(super) fn evaluation(&self, id: &str) -> bool {
        matches!(self, Self::Imported(editions) if editions.iter().any(|edition| edition.id == id && edition.evaluation))
    }

    pub(super) fn contains(&self, id: &str) -> bool {
        self.label(id).is_some()
    }

    pub(super) fn allows_asset(&self, id: &str, asset: &str) -> bool {
        matches!(self, Self::Imported(editions) if editions.iter().any(|edition| {
            edition.id == id && (FILES.contains(&asset) || edition.installation_image.as_deref() == Some(asset))
        }))
    }

    pub(super) fn allows_stock(&self, identifier: &str, asset: &str) -> bool {
        matches!(self, Self::Imported(editions) if editions.iter().any(|edition| {
            crate::deployment_model::windows_iso_edition(&edition.id).is_some_and(|(source, _)| source == identifier)
                && (matches!(asset, "wimboot" | "boot.wim") || edition.installation_image.as_deref() == Some(asset))
        }))
    }

    // A WinPE archive needs the client on the PXE network; an ISO carries its own.
    pub(super) fn installable(&self, client: bool) -> bool {
        matches!(self, Self::Imported(editions) if editions.iter().any(|edition| {
            client || crate::deployment_model::windows_iso_edition(&edition.id).is_some()
        }))
    }

    pub(super) fn is_imported(&self) -> bool {
        matches!(self, Self::Imported(_))
    }

    // Identifiant, libellé et édition Server ou non, pour la nouvelle console.
    pub(super) fn list(&self) -> impl Iterator<Item = (&str, &str, bool)> {
        let editions = match self {
            Self::Imported(editions) => editions.as_slice(),
            _ => &[],
        };
        editions.iter().map(|edition| (edition.id.as_str(), edition.label.as_str(), edition.server))
    }

    pub(super) fn write_options(
        &self,
        html: &mut String,
        selected: &str,
        legacy_only: bool,
    ) -> std::fmt::Result {
        if !selected.is_empty() && !self.contains(selected) {
            html.push_str(r#"<option value=""#);
            escape(html, selected);
            html.push_str(r#"" selected>"#);
            escape(html, selected);
            html.push_str(" · média indisponible</option>");
        }
        if let Self::Imported(editions) = self {
            for edition in editions {
                if legacy_only
                    && crate::deployment_model::windows_iso_edition(&edition.id).is_some()
                {
                    continue;
                }
                let checked = if edition.id == selected {
                    " selected"
                } else {
                    ""
                };
                write!(html, r#"<option value="{}"{checked}>"#, edition.id)?;
                escape(html, &edition.label);
                write!(html, " (index {})</option>", edition.image_index)?;
            }
        }
        Ok(())
    }

    pub(super) fn selected(
        &self,
        config: &Path,
        mac: Option<&str>,
        peer: IpAddr,
        head: bool,
    ) -> Result<Option<BootEdition>, ErrorBox> {
        self.select(config, mac, peer, head, None)
    }

    fn select(
        &self,
        config: &Path,
        mac: Option<&str>,
        peer: IpAddr,
        head: bool,
        nonce: Option<&str>,
    ) -> Result<Option<BootEdition>, ErrorBox> {
        let Some(database) = configured_database(config) else {
            return Ok(None);
        };
        let mut db = connect(
            &database,
            if head {
                OpenFlags::SQLITE_OPEN_READ_ONLY
            } else {
                OpenFlags::SQLITE_OPEN_READ_WRITE
            },
        )?;
        let tx = db.transaction_with_behavior(if head {
            TransactionBehavior::Deferred
        } else {
            TransactionBehavior::Immediate
        })?;
        let raw = super::devices::windows::binding(&tx)?;
        let selected = if !raw.is_empty() {
            super::devices::windows::selected(&tx, self, &raw, peer, mac, head)?
        } else if matches!(self, Self::Legacy) {
            Some(BootEdition::Legacy)
        } else {
            let edition = setting(&tx, SELECTION)?;
            self.contains(&edition)
                .then_some(BootEdition::Imported(edition))
        };
        if nonce.is_some_and(|nonce| {
            !matches!(&selected, Some(BootEdition::Stock { key, .. }) if script_signature::nonce(key) == nonce)
        }) {
            return Ok(None);
        }
        tx.commit()?;
        Ok(selected)
    }

    pub(super) fn settings(
        &self,
        db: &Connection,
        path: &Path,
        form: Option<&[u8]>,
    ) -> Result<Reply, ErrorBox> {
        let Self::Imported(_) = self else {
            if form.is_some() {
                return Ok(plain(
                    StatusCode::CONFLICT,
                    "Éditions Windows indisponibles\n",
                ));
            }
            let message = if matches!(self, Self::Invalid) {
                "<p>Le manifeste des éditions Windows est invalide.</p>"
            } else {
                "<p>Préparez un média WinPE et son manifeste pour chaque édition à proposer.</p>"
            };
            return Ok(page(
                ConsoleSection::Images,
                "Installation Windows",
                message,
            ));
        };
        if let Some(form) = form {
            let mut fields = form_urlencoded::parse(form);
            let id = match (fields.next(), fields.next()) {
                (Some((key, id)), None)
                    if key == "edition"
                        && self.contains(&id)
                        && crate::deployment_model::windows_iso_edition(&id).is_none() =>
                {
                    id
                }
                _ => return Ok(plain(StatusCode::BAD_REQUEST, "Édition Windows invalide\n")),
            };
            let mut db = connect(path, OpenFlags::SQLITE_OPEN_READ_WRITE)?;
            let tx = db.transaction()?;
            if super::devices::windows::provisioning_active(&tx)?.is_some() {
                return Ok(plain(
                    StatusCode::CONFLICT,
                    "Une installation Windows Server attend encore son provisionnement Ansible.\n",
                ));
            }
            tx.execute(
                "INSERT INTO settings(key,value) VALUES(?1,?2)
                 ON CONFLICT(key) DO UPDATE SET value=excluded.value,updated_at=CURRENT_TIMESTAMP",
                params![SELECTION, id.as_ref()],
            )?;
            super::devices::windows::clear(&tx)?;
            tx.commit()?;
            return Ok(redirect(StatusCode::SEE_OTHER, SETTINGS));
        }
        let selected = setting(db, SELECTION)?;
        let mut html = String::from(
            r#"<form method="post" action="/settings/windows"><label>Édition pour le client PXE Windows<select name="edition" required>"#,
        );
        if !self.contains(&selected) {
            html.push_str(r#"<option value="" selected disabled>Choisir une édition</option>"#);
        }
        self.write_options(&mut html, &selected, true)?;
        html.push_str(r#"</select></label><button>Enregistrer</button></form><p><a href="/settings/images">Images PXE</a></p>"#);
        Ok(page(ConsoleSection::Images, "Installation Windows", &html))
    }
}

pub(super) fn logs_request(path: &str) -> bool {
    if matches!(path, "/boot.ipxe" | BOOT) {
        return true;
    }
    match path.strip_prefix(PREFIX).map(|path| path.split_once('/')) {
        Some(Some((id, asset))) => {
            crate::deployment_model::edition(id)
                && (FILES.contains(&asset) || matches!(asset, "install.wim" | "install.esd"))
        }
        Some(None) => FILES.contains(&path.trim_start_matches(PREFIX)),
        None => false,
    }
}

fn prepared_media(directory: &Path) -> Result<PreparedMedia, ErrorBox> {
    read_manifest(&directory.join("case.json"))
}

fn read_manifest<T: serde::de::DeserializeOwned>(path: &Path) -> Result<T, ErrorBox> {
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)?;
    let metadata = file.metadata()?;
    if !metadata.is_file() || metadata.len() > MANIFEST_LIMIT {
        return Err("Le manifeste Windows est invalide ou trop volumineux".into());
    }
    let mut data = Vec::new();
    file.take(MANIFEST_LIMIT + 1).read_to_end(&mut data)?;
    if data.len() as u64 > MANIFEST_LIMIT {
        return Err("Le manifeste Windows est trop volumineux".into());
    }
    Ok(serde_json::from_slice(&data)?)
}

pub(super) fn configured_client() -> Result<Option<Ipv4Addr>, ErrorBox> {
    let Some(value) = std::env::var_os("PXE_WINPE_CLIENT_IP").filter(|value| !value.is_empty())
    else {
        return Ok(None);
    };
    let client: Ipv4Addr = value
        .to_str()
        .ok_or("Invalid WinPE client IPv4 address")?
        .parse()?;
    if client.is_unspecified()
        || client.is_loopback()
        || client.is_multicast()
        || client.is_broadcast()
    {
        return Err("Invalid WinPE client IPv4 address".into());
    }
    Ok(Some(client))
}

pub(super) fn allowed(client: Option<Ipv4Addr>, peer: IpAddr) -> bool {
    matches!(peer, IpAddr::V4(peer) if client == Some(peer))
}

pub(super) fn scheduled(config: &Path, peer: IpAddr, path: &str) -> Result<bool, ErrorBox> {
    let Some(database) = configured_database(config) else {
        return Ok(false);
    };
    let db = connect(&database, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    super::devices::windows::stock_access(&db, peer, path)
}

pub(super) fn menu(server: Ipv4Addr, port: u16) -> Reply {
    let origin = origin(server, port);
    response(format!(
        r#"#!ipxe
iseq ${{platform}} efi || goto debian
iseq ${{buildarch}} x86_64 || goto debian
chain --autofree --replace {origin}{BOOT}?mac=${{net0/mac}} || goto debian
exit 1
:debian
chain {origin}/boot.ipxe?menu=debian || exit 1
"#
    ))
}

pub(super) fn script(server: Ipv4Addr, port: u16, edition: Option<&str>) -> Reply {
    let origin = origin(server, port);
    let base = match edition {
        Some(id) => format!("{origin}{PREFIX}{id}/"),
        None => format!("{origin}{PREFIX}"),
    };
    response(format!(
        r#"#!ipxe
iseq ${{platform}} efi || goto refused
iseq ${{buildarch}} x86_64 || goto refused
set base {base}
kernel ${{base}}wimboot || goto refused
initrd --name BCD ${{base}}BCD || goto refused
initrd --name boot.sdi ${{base}}boot.sdi || goto refused
initrd --name boot.wim ${{base}}boot.wim || goto refused
boot || goto refused
:refused
echo WinPE requiert un amorcage UEFI x86-64 et les fichiers du banc.
exit 1
"#
    ))
}

pub(super) const LAUNCHER: &str = "/pxe/windows/start/";
/// Démarrage par le chargeur de Microsoft : WinPE demande lui-même son script.
pub(super) const NATIVE: &str = "/pxe/windows/native/";
const NATIVE_SCRIPT: &str = "pxe-install.cmd";
const NATIVE_SIGNED_SCRIPT: &str = "pxe-install.signed";
pub(super) const NATIVE_FAILURE: &str = "/bootstrap-failed/";
pub(super) const HELPER: &str = "pxe-winpe.exe";
pub(super) const ANSWER: &str = "pxe-unattend.xml";
pub(super) const SECURE_ANSWER: &str = "unattend-secure.xml";
pub(super) const SETUP_SCRIPT: &str = "pxe-tools-ssh.ps1";
pub(super) const READY: &str = "ready";
pub(super) const READY_LIMIT: usize = 1024;

pub(super) fn esp_label(key: &str) -> String {
    let suffix = key
        .get(..8)
        .filter(|value| value.bytes().all(|byte| byte.is_ascii_hexdigit()))
        .unwrap_or("00000000");
    format!("PXE{}", suffix.to_ascii_uppercase())
}

pub(super) fn disk_script(label: &str) -> Reply {
    response(format!(
        r#"#!ipxe
sanboot --drive 0 --no-describe --label {label} --filename \EFI\Microsoft\Boot\bootmgfw.efi || exit 1
"#
    ))
}

pub(super) struct LaunchFiles {
    pub commands: String,
    pub answer: Option<String>,
}

pub(super) fn stock_script(server: Ipv4Addr, port: u16, edition: &str, key: &str, interactive_answer: bool) -> Reply {
    let Some((media, index)) = crate::deployment_model::windows_iso_edition(edition) else {
        return plain(StatusCode::NOT_FOUND, "Page introuvable\n");
    };
    let origin = origin(server, port);
    let answer = interactive_answer.then_some("initrd --name pxe-unattend.xml ${launcher}pxe-unattend.xml || exit 1\n").unwrap_or("");
    response(format!(
        r#"#!ipxe
iseq ${{platform}} efi || exit 1
iseq ${{buildarch}} x86_64 || exit 1
set base {origin}{STOCK}{media}/
set launcher {origin}{LAUNCHER}{key}/
echo Windows edition {index}
kernel ${{base}}wimboot || exit 1
initrd --name boot.wim ${{base}}boot.wim || exit 1
initrd --name winpeshl.ini ${{launcher}}winpeshl.ini || exit 1
initrd --name pxe-start.cmd ${{launcher}}pxe-start.cmd || exit 1
initrd --name {HELPER} ${{launcher}}{HELPER} || exit 1
{answer}boot || exit 1
"#
    ))
}

/// Les fichiers ajoutés au `boot.wim` servi par TFTP, donc sans aucun secret.
pub(super) fn native_files(
    server: Ipv4Addr,
    port: u16,
    mac: &str,
    public_key: &str,
    nonce: &str,
) -> [(&'static str, String); 2] {
    let base = format!("{}{NATIVE}{}", origin(server, port), mac.replace(':', "-"));
    [
        ("winpeshl.ini", startup_settings()),
        (
            "pxe-start.cmd",
            include_str!("../../../tools/windows-pxe/bootstrap.cmd")
                .replace("@SCRIPT_URL@", &format!("{base}/{nonce}/{NATIVE_SIGNED_SCRIPT}"))
                .replace("@FAILURE_URL@", &format!("{base}{NATIVE_FAILURE}{nonce}"))
                .replace("@PUBLIC_KEY@", public_key)
                .replace("@NONCE@", nonce)
                .replace('\n', "\r\n"),
        ),
    ]
}

pub(super) fn native_target(path: &str) -> Option<(&str, Option<&str>)> {
    let (mac, file) = path.strip_prefix(NATIVE)?.split_once('/')?;
    if file == NATIVE_SCRIPT {
        return Some((mac, None));
    }
    let (nonce, name) = file.split_once('/')?;
    (name == NATIVE_SIGNED_SCRIPT
        && nonce.len() == 64
        && nonce.bytes().all(|byte| byte.is_ascii_hexdigit()))
    .then_some((mac, Some(nonce)))
}

pub(super) fn native_installer(
    config: &Path,
    root: &Path,
    target: (&str, Option<&str>),
    peer: IpAddr,
    server: Ipv4Addr,
    port: u16,
    tls: (u16, &str),
) -> Result<Option<Reply>, ErrorBox> {
    let (mac, nonce) = target;
    let signer = if nonce.is_some() {
        let Some(database) = configured_database(config) else {
            return Ok(None);
        };
        let db = connect(&database, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        Some(script_signature::load(&db)?)
    } else {
        None
    };
    let selected = Editions::load(root)?.select(config, Some(mac), peer, false, nonce)?;
    let Some(BootEdition::Stock { key, .. }) = selected else {
        return Ok(None);
    };
    let Some(files) = installer(config, root, &key, peer, server, port, tls)? else {
        return Ok(None);
    };
    let reply = if let Some(signer) = signer {
        let signed = script_signature::sign(&signer, &key, files.commands)?;
        Response::builder()
            .header("Content-Type", "application/octet-stream")
            .header("Cache-Control", "no-store")
            .body(bytes(signed))?
    } else {
        response(files.commands)
    };
    Ok(Some(reply))
}

pub(super) fn native_failure(
    config: &Path,
    mac: &str,
    nonce: &str,
    peer: IpAddr,
) -> Result<bool, ErrorBox> {
    let Some(database) = configured_database(config) else {
        return Ok(false);
    };
    let mut db = connect(&database, OpenFlags::SQLITE_OPEN_READ_WRITE)?;
    super::devices::windows::bootstrap_failed(&mut db, mac, nonce, peer)
}

pub(super) fn installer(
    config: &Path,
    root: &Path,
    key: &str,
    peer: IpAddr,
    server: Ipv4Addr,
    port: u16,
    tls: (u16, &str),
) -> Result<Option<LaunchFiles>, ErrorBox> {
    let Some(plan) = launch_plan(config, key, peer)? else {
        return Ok(None);
    };
    let (tls_port, pin) = tls;
    let endpoint = plan.unattended.as_ref().map(|_| {
        format!("https://{server}:{tls_port}{LAUNCHER}{key}/{SECURE_ANSWER}")
    });
    let setup = plan
        .provisioning
        .then(|| format!("https://{server}:{tls_port}{LAUNCHER}{key}/{SETUP_SCRIPT}"));
    Ok(stock::installer(
        root,
        &plan.edition,
        &plan.serial,
        &plan.identity,
        key,
        plan.first_boot_key.as_deref(),
        &origin(server, port),
        endpoint.as_deref().map(|url| (url, pin)),
        setup.as_deref(),
    ))
}

fn launch_plan(
    config: &Path,
    key: &str,
    peer: IpAddr,
) -> Result<Option<super::devices::windows::LaunchPlan>, ErrorBox> {
    if key.len() != 32 || !key.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return Ok(None);
    }
    let Some(database) = configured_database(config) else {
        return Ok(None);
    };
    let connection = connect(&database, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    super::devices::windows::launcher(&connection, key, peer)
}

pub(super) fn secure_answer(
    config: &Path,
    key: &str,
    peer: IpAddr,
    server: Ipv4Addr,
    http_port: u16,
) -> Result<Option<Reply>, ErrorBox> {
    let Some(plan) = launch_plan(config, key, peer)? else {
        return Ok(None);
    };
    let (Some(settings), Some(report_key)) = (plan.unattended, plan.first_boot_key) else {
        return Ok(None);
    };
    let report_url = format!("{}{LAUNCHER}{report_key}/first-boot", origin(server, http_port));
    let report_url = (!plan.provisioning).then_some(report_url.as_str());
    Ok(settings.xml(report_url)?.map(|answer| {
        let mut reply = response(answer);
        reply.headers_mut().insert(
            hyper::header::CONTENT_TYPE,
            hyper::header::HeaderValue::from_static("application/xml; charset=utf-8"),
        );
        reply
    }))
}

pub(super) fn setup_script(
    config: &Path,
    key: &str,
    peer: IpAddr,
    server: Ipv4Addr,
    tls: (u16, &str),
) -> Result<Option<Reply>, ErrorBox> {
    let Some(plan) = launch_plan(config, key, peer)? else {
        return Ok(None);
    };
    let (true, Some(report_key)) = (plan.provisioning, plan.first_boot_key) else {
        return Ok(None);
    };
    let Some(database) = configured_database(config) else {
        return Ok(None);
    };
    let connection = connect(&database, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    let Some((account, public_key)) = super::devices::windows::ansible_access(&connection)? else {
        return Ok(None);
    };
    let (tls_port, pin) = tls;
    let ready = format!("https://{server}:{tls_port}{LAUNCHER}{report_key}/{READY}");
    Ok(Some(response(stock::setup_script(&account, &public_key, server, &ready, pin))))
}

pub(super) fn ready(config: &Path, key: &str, peer: IpAddr, body: &[u8]) -> Result<bool, ErrorBox> {
    if key.len() != 32 || !key.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return Ok(false);
    }
    let Some(database) = configured_database(config) else {
        return Ok(false);
    };
    let mut connection = connect(&database, OpenFlags::SQLITE_OPEN_READ_WRITE)?;
    super::devices::windows::ready(&mut connection, key, peer, body)
}

pub(super) fn report(
    config: &Path,
    key: &str,
    peer: IpAddr,
    report: super::devices::windows::Report,
) -> Result<bool, ErrorBox> {
    if key.len() != 32 || !key.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return Ok(false);
    }
    let Some(database) = configured_database(config) else {
        return Ok(false);
    };
    let mut connection = connect(&database, OpenFlags::SQLITE_OPEN_READ_WRITE)?;
    let recorded = super::devices::windows::report(&mut connection, key, peer, report)?;
    if recorded && matches!(report, super::devices::windows::Report::Applied)
        && !loader_withdrawn(Path::new(crate::WINDOWS_HOSTS), LOADER_WITHDRAWAL)
    {
        eprintln!("[windows-pxe] Image appliquée, mais le DHCP annonce encore le chargeur réseau");
    }
    Ok(recorded)
}

// WinPE redémarre dès la réponse, alors que le worker ne relit la base que toutes les cinq
// secondes : répondre avant lui laisserait le DHCP annoncer encore le chargeur au firmware.
fn loader_withdrawn(hosts: &Path, limit: Duration) -> bool {
    let deadline = Instant::now() + limit;
    while fs::read_to_string(hosts).is_ok_and(|hosts| hosts.contains(",set:pxe-wds")) {
        if Instant::now() >= deadline {
            return false;
        }
        thread::sleep(Duration::from_millis(100));
    }
    true
}

pub(super) fn startup_settings() -> String {
    include_str!("../../../tools/windows-pxe/winpeshl.ini").replace('\n', "\r\n")
}

fn origin(server: Ipv4Addr, port: u16) -> String {
    if port == 80 {
        format!("http://{server}")
    } else {
        format!("http://{server}:{port}")
    }
}

pub(super) fn response(body: String) -> Reply {
    Response::builder()
        .status(StatusCode::OK)
        .header("Content-Type", "text/plain; charset=utf-8")
        .header("Cache-Control", "no-store")
        .body(bytes(body))
        .unwrap_or_else(|_| {
            plain(
                StatusCode::INTERNAL_SERVER_ERROR,
                "Unable to render WinPE boot\n",
            )
        })
}

#[cfg(test)]
mod tests {
    use super::{loader_withdrawn, windows_iso_ready, Editions};
    use crate::web::testing::WindowsMedia;
    use std::{fs, thread, time::Duration};

    #[test]
    fn stock_iso_readiness_requires_payload_files() {
        let media = WindowsMedia::new(&[(1, "ServerStandardEval", "Windows Server 2025")]);
        assert!(windows_iso_ready(&media.root, &media.digest));
        let boot = media
            .root
            .join(format!("media/windows/{}/boot.wim", media.digest));
        fs::remove_file(boot).unwrap();
        assert!(!windows_iso_ready(&media.root, &media.digest));
    }

    #[test]
    fn server_editions_are_recognised_from_the_iso_edition_id() {
        let root = std::env::temp_dir()
            .canonicalize()
            .unwrap()
            .join(format!("pxe-tools-winpe-{}", crate::random_hex::<16>().unwrap()));
        let digest = "5".repeat(64);
        let folder = root.join("media/windows").join(&digest);
        fs::create_dir_all(&folder).unwrap();
        for name in ["wimboot", "boot.wim", "install.wim"] {
            fs::write(folder.join(name), b"x").unwrap();
        }
        let manifest = serde_json::json!({
            "iso_sha256": digest, "arch": "amd64", "install_image": "install.wim",
            "install_sha256": "a".repeat(64), "install_size": 1,
            "boot_sha256": "b".repeat(64), "boot_size": 1, "wimboot_size": 1,
            "editions": [
                {"index": 1, "id": "ServerStandard", "label": "Windows Server 2025 Standard"},
                {"index": 2, "id": "Professional", "label": "Windows 11 Professionnel"},
                {"index": 3, "id": "ServerRdsh", "label": "Windows 11 Entreprise multisession"},
            ],
        });
        fs::write(folder.join("media.json"), manifest.to_string()).unwrap();

        let editions = Editions::load(&root).unwrap();
        fs::remove_dir_all(&root).unwrap();

        assert!(editions.server(&format!("iso:{digest}:1")));
        assert!(!editions.server(&format!("iso:{digest}:2")));
        assert!(!editions.server(&format!("iso:{digest}:3")));
        assert!(!editions.server("windows11-professional"));
    }

    #[test]
    fn winpe_restarts_only_once_dhcp_no_longer_names_the_loader() {
        let hosts = std::env::temp_dir()
            .join(format!("pxe-tools-hosts-{}", crate::random_hex::<16>().unwrap()));
        assert!(loader_withdrawn(&hosts, Duration::ZERO), "no DHCP selection");
        for other in ["", "02:00:00:00:00:07,set:pxe-windows\n", "02:00:00:00:00:07,set:pxe-disk\n"] {
            fs::write(&hosts, other).unwrap();
            assert!(loader_withdrawn(&hosts, Duration::ZERO), "{other}");
        }

        fs::write(&hosts, "02:00:00:00:00:07,set:pxe-wds\n").unwrap();
        assert!(!loader_withdrawn(&hosts, Duration::from_millis(150)));
        let path = hosts.clone();
        let worker = thread::spawn(move || {
            thread::sleep(Duration::from_millis(300));
            fs::write(path, "02:00:00:00:00:07,set:pxe-disk\n").unwrap();
        });
        assert!(loader_withdrawn(&hosts, Duration::from_secs(10)));
        worker.join().unwrap();
        fs::remove_file(&hosts).unwrap();
    }
}
