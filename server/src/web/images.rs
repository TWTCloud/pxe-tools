// SPDX-License-Identifier: AGPL-3.0-only

mod rhel;
mod windows_catalog;

use super::{
    access::{Account, Permission},
    admin::escape,
    plain,
    setup::redirect,
    ui::{
        components::{CatalogCell, CatalogSeries, CatalogState, CatalogTable, CatalogVersion},
        icon, page, status_badge, ConsoleSection,
    },
    ErrorBox, Reply,
};
use crate::{
    catalog::proxmox::{self, Product},
    connect,
    images::{BlockReason, Change, Changed},
    imported_media::{self, MediaKey},
    iso_storage,
    media::{self, WindowsSource, REDHAT_ROUTE},
    setting,
};
use hyper::{Method, StatusCode};
use rusqlite::{Connection, OpenFlags, OptionalExtension, Transaction, TransactionBehavior};
use std::{
    cmp::Reverse,
    collections::{BTreeMap, BTreeSet},
    fmt::Write,
    path::{Path, PathBuf},
};

pub(super) use super::ui::components::architecture;
pub(super) use rhel::download as download_redhat;
pub(super) use windows_catalog::download as download_evaluation;

pub(super) const ROUTE: &str = "/settings/images";
pub(super) const CATALOG: &str = "/settings/images/add";
const TRANSFERS: &str = "/settings/images?view=transfers";
const STORAGE: &str = "/settings/images/storage";
pub(super) const MAX_CATALOG_FORM: usize = 64 * 1024;
const PAGE_SIZE: u64 = 100;
const CATALOG_PER_DISTRIBUTION: usize = 50;
const MAX_CATALOG_CHOICES: usize = 2 * DISTRIBUTIONS.len() * CATALOG_PER_DISTRIBUTION + 1024;
const SELECTABLE_CATALOG_IMAGE: &str = "c.arch IN ('amd64','arm64')
    AND ((c.distro='debian' AND (c.extract_method='direct'
          OR (c.extract_method='iso_extract' AND NULLIF(c.iso_url,'') IS NOT NULL)))
      OR (c.distro='ubuntu' AND c.extract_method='iso_extract')
      OR (c.distro IN ('oracle','opensuse') AND c.extract_method='iso_extract' AND NULLIF(c.iso_url,'') IS NOT NULL)
      OR (c.distro='xcp-ng' AND c.version_full='8.3' AND c.arch='amd64' AND c.extract_method='iso_extract' AND NULLIF(c.iso_url,'') IS NOT NULL)
      OR (c.distro IN ('fedora','centos','almalinux','rocky') AND c.extract_method='direct'))";
const DISTRIBUTIONS: [(&str, &str); 6] = [
    ("debian", "Debian"),
    ("ubuntu", "Ubuntu Server"),
    ("centos", "CentOS Stream"),
    ("fedora", "Fedora Server"),
    ("almalinux", "AlmaLinux"),
    ("rocky", "Rocky Linux"),
];
const INSTALLATION_MEDIA: [(&str, &str); 3] = [
    ("windows", "Windows"),
    ("proxmox", "Proxmox VE"),
    ("rhel9", "Red Hat"),
];

#[derive(Clone, Copy)]
pub(super) enum Route {
    List(bool),
    Add,
    Media(Option<&'static str>, Option<WindowsSource>),
    RedHat,
    Proxmox,
    Refresh,
    RefreshStatus,
    AutoRefresh,
    PrepareService,
    Status(bool),
    Storage,
    StorageBrowser,
    StorageCreate,
    Toggle(i64),
    Download(i64),
    Delete(i64),
    ImageUsage(i64),
}

impl Route {
    pub(super) fn for_path(path: &str, query: &str) -> Option<Self> {
        let transfers = || form_urlencoded::parse(query.as_bytes())
            .any(|(name, value)| name == "view" && value == "transfers");
        Some(match path {
            ROUTE => Self::List(transfers()),
            STORAGE => Self::Storage,
            "/settings/images/storage/browse" => Self::StorageBrowser,
            "/settings/images/storage/create" => Self::StorageCreate,
            CATALOG => Self::Add,
            "/settings/images/media" => {
                let mut kind = None;
                let mut source = None;
                for (name, value) in form_urlencoded::parse(query.as_bytes()) {
                    match name.as_ref() {
                        "kind" => kind = match value.as_ref() {
                            "rhel9" => Some("rhel9"),
                            "windows-iso" => Some("windows-iso"),
                            "windows-wim" => Some("windows-wim"),
                            "windows-esd" => Some("windows-esd"),
                            "winpe" => Some("winpe"),
                            _ => None,
                        },
                        "source" => source = match value.as_ref() {
                            "computer" => Some(WindowsSource::Computer),
                            "microsoft" => Some(WindowsSource::Microsoft),
                            "evaluation" => Some(WindowsSource::Evaluation),
                            "server" => Some(WindowsSource::Server),
                            _ => None,
                        },
                        _ => (),
                    }
                }
                Self::Media(kind, source)
            }
            REDHAT_ROUTE => Self::RedHat,
            "/settings/images/proxmox" => Self::Proxmox,
            "/settings/images/refresh" => Self::Refresh,
            "/settings/images/refresh-button" => Self::RefreshStatus,
            "/settings/images/auto-refresh" => Self::AutoRefresh,
            "/settings/images/prepare-service" => Self::PrepareService,
            "/api/images-status" => Self::Status(transfers()),
            _ => {
                let route = path.strip_prefix("/settings/images/")?;
                let (id, operation) = route.split_once('/').unwrap_or((route, ""));
                let id = id.parse::<i64>().ok().filter(|id| *id > 0)?;
                match operation {
                    "toggle" => Self::Toggle(id),
                    "download" => Self::Download(id),
                    "usage" => Self::ImageUsage(id),
                    "" => Self::Delete(id),
                    _ => return None,
                }
            }
        })
    }

    pub(super) fn allows(self, method: &Method) -> bool {
        match *method {
            Method::GET | Method::HEAD => matches!(
                self,
                Self::List(_)
                    | Self::Add
                    | Self::Media(..)
                    | Self::RedHat
                    | Self::RefreshStatus
                    | Self::Status(_)
                    | Self::Storage
                    | Self::StorageBrowser
                    | Self::ImageUsage(_)
            ),
            Method::POST => !matches!(self, Self::RefreshStatus | Self::Status(_) | Self::StorageBrowser | Self::ImageUsage(_)),
            Method::DELETE => matches!(self, Self::Delete(_)),
            _ => false,
        }
    }
}

pub(super) fn serve(
    route: Route,
    method: &Method,
    db: &Connection,
    path: &Path,
    number: u32,
    form: Option<&[u8]>,
    account: &Account,
    proxmox: Option<&str>,
) -> Reply {
    let can_edit = account.allows(Permission::ImagesEdit);
    let result = match (route, form) {
        (Route::List(transfers), None) => list(db, number, account, transfers),
        (Route::Storage, None) => storage_page(db, None),
        (Route::Storage, Some(form)) => save_storage(path, form),
        (Route::StorageCreate, Some(form)) => create_storage(db, path, form),
        (Route::ImageUsage(id), None) => image_usage(db, id, account),
        (Route::Media(kind, source), None) => media_form(db, kind, source, None),
        (Route::Media(kind, source), Some(form)) => queue_media(db, path, kind, source, form),
        (Route::Proxmox, Some(form)) if can_edit => queue_proxmox(db, path, form, proxmox),
        (Route::RedHat, None) if can_edit => Ok(redirect(StatusCode::SEE_OTHER, rhel::PANEL)),
        (Route::RedHat, Some(form)) if can_edit => rhel::queue(path, form),
        (Route::RedHat, _) => Ok(plain(StatusCode::FORBIDDEN, "Accès refusé\n")),
        (Route::Add, None) => catalog_page(db, account, proxmox),
        (Route::Status(transfers), None) => managed_images(db, number, account, transfers)
            .map(|html| page(ConsoleSection::Images, "Images PXE", &html)),
        (Route::RefreshStatus, None) => {
            catalog_refresh_status(db).map(|html| page(ConsoleSection::Images, "Catalogue PXE", &html))
        }
        (_, Some(form)) => update(route, method, path, form, account, proxmox),
        _ => Ok(plain(
            StatusCode::METHOD_NOT_ALLOWED,
            "Méthode non autorisée\n",
        )),
    };
    result.unwrap_or_else(|error| {
        eprintln!("Rust images: {error}");
        plain(StatusCode::SERVICE_UNAVAILABLE, "Images indisponibles\n")
    })
}

fn media_form(
    db: &Connection, selected_kind: Option<&str>, source: Option<WindowsSource>,
    rejected_rhel: Option<(&media::Import, &str)>,
) -> Result<Reply, ErrorBox> {
    if let Some(kind) = selected_kind.filter(|kind| media::windows_kind(kind)) {
        return windows_media_form(db, kind, source, None);
    }
    let mut html = String::from(
        r#"<nav class="page-links" aria-label="Images PXE"><a href="/settings/images">Images PXE</a></nav>"#,
    );
    let rhel_dvd = selected_kind == Some("rhel9");
    if rhel_dvd {
        rhel::import_form(&mut html, rejected_rhel)?;
    } else {
        html.push_str(r#"<form class="panel panel--form form-stack" method="post" action="/settings/images/media">
<div class="field"><label for="media-kind">Type de média</label><select id="media-kind" name="kind" required>
<option value="windows-iso">ISO Windows</option>
<option value="windows-wim">Fichier install.wim</option>
<option value="windows-esd">Fichier install.esd</option>
<option value="winpe">Archive WinPE préparée</option></select></div>
<div class="field"><label for="media-source">Source du média</label>
<input id="media-source" name="source" maxlength="4096" aria-describedby="media-source-help" required>
<small id="media-source-help">Nom du fichier sur le serveur ou URL HTTPS autorisée.</small></div>
<div class="field"><label for="media-sha">Empreinte SHA-256</label>
<input id="media-sha" name="sha256" pattern="[A-Fa-f0-9]{64}" required></div>
<div class="field"><label for="media-profile">Identifiant de l’édition</label>
<input id="media-profile" name="profile" pattern="[a-z0-9-]{1,40}" aria-describedby="media-profile-help">
<small id="media-profile-help">Pour une archive WinPE uniquement.</small></div>
<div class="form-actions"><button>Préparer le média</button></div>
</form>"#);
    }
    html.push_str("<p>Placez les fichiers locaux dans le dossier privé <code>");
    escape(
        &mut html,
        &iso_storage::inbox(&iso_storage::configured(db)?).to_string_lossy(),
    );
    html.push_str(if rhel_dvd {
        "</code>.</p>"
    } else {
        "</code>. Importez le fichier Windows avant l’archive WinPE de l’édition.</p>"
    });
    let hosts = crate::media::download_hosts();
    if !hosts.is_empty() {
        html.push_str("<p>Hôtes de téléchargement autorisés&nbsp;: ");
        escape(&mut html, &hosts.join(", "));
        html.push_str("</p>");
    }
    let mut jobs = db.prepare(
        "SELECT id,status,message FROM init_jobs WHERE job_type IN (?1,?2) ORDER BY id DESC LIMIT 10",
    )?;
    let mut rows = jobs.query([media::JOB, media::REDHAT_JOB])?;
    html.push_str("<h2>Préparations récentes</h2>");
    let mut next = rows.next()?;
    if next.is_none() {
        html.push_str(r#"<p class="muted">Aucune préparation lancée.</p>"#);
        return Ok(page(ConsoleSection::Images, "Préparer un média PXE", &html));
    }
    html.push_str("<ul>");
    while let Some(row) = next {
        let id: i64 = row.get(0)?;
        write!(html, "<li><a href=\"/jobs/{id}\">Tâche {id}</a> · ")?;
        escape(&mut html, &row.get::<_, String>(1)?);
        html.push_str(" · ");
        escape(
            &mut html,
            &row.get::<_, Option<String>>(2)?.unwrap_or_default(),
        );
        html.push_str("</li>");
        next = rows.next()?;
    }
    html.push_str("</ul>");
    Ok(page(ConsoleSection::Images, "Préparer un média PXE", &html))
}

fn windows_media_form(
    db: &Connection, kind: &str, source: Option<WindowsSource>, error: Option<&str>,
) -> Result<Reply, ErrorBox> {
    if kind == "windows-iso" && source == Some(WindowsSource::Evaluation) {
        return Ok(redirect(StatusCode::SEE_OTHER, windows_catalog::PANEL));
    }
    let (title, accept) = match kind {
        "windows-iso" => ("Ajouter une ISO Windows", ".iso"),
        "windows-wim" => ("Importer un fichier install.wim", ".wim"),
        "windows-esd" => ("Importer un fichier install.esd", ".esd"),
        _ => ("Importer une archive WinPE", ".zip"),
    };
    let mut html = format!(
        r##"<div class="panel-stack windows-import"><nav class="page-links" aria-label="Retour">
<a class="back-link" href="{CATALOG}#catalog-panel-windows">{}Catalogue Windows</a></nav>"##,
        icon(super::ui::ARROW_LEFT),
    );
    let iso = kind == "windows-iso";
    if iso {
        html.push_str(r#"<section class="panel panel--form windows-source-panel" aria-labelledby="windows-source-title">
<h2 id="windows-source-title">Source de l’ISO</h2>
<nav class="windows-source-options" aria-label="Source de l’ISO">"#);
        for (choice, label, detail) in [
            (
                WindowsSource::Microsoft,
                "Télécharger depuis Microsoft",
                "Le serveur PXE télécharge l’ISO.",
            ),
            (
                WindowsSource::Evaluation,
                "Windows Server (évaluation)",
                "Choisissez les versions dans le catalogue.",
            ),
            (
                WindowsSource::Computer,
                "Importer depuis cet ordinateur",
                "Envoyez une ISO que vous avez déjà téléchargée.",
            ),
            (
                WindowsSource::Server,
                "Utiliser un fichier sur le serveur",
                "L’ISO est déjà dans le dossier d’import.",
            ),
        ] {
            let href = if choice == WindowsSource::Evaluation {
                windows_catalog::PANEL.to_owned()
            } else {
                format!(
                    "{ROUTE}/media?kind=windows-iso&amp;source={}",
                    choice.code()
                )
            };
            let current = if source == Some(choice) {
                r#" aria-current="true""#
            } else {
                ""
            };
            write!(
                html,
                r#"<a href="{href}"{current}><strong>{label}</strong><span>{detail}</span></a>"#
            )?;
        }
        html.push_str("</nav>");
    }
    if !iso || source == Some(WindowsSource::Computer) {
        let form_class = if iso { "windows-source-form" } else { "panel panel--form" };
        let profile = if kind == "winpe" {
            r#"<div class="field"><label for="upload-profile">Identifiant de l’édition</label>
<input id="upload-profile" name="profile" pattern="[a-z0-9-]{1,40}" maxlength="40" required aria-describedby="upload-profile-help">
<small id="upload-profile-help">Utilisez l’identifiant prévu par l’archive. Importez d’abord l’ISO ou le fichier install.wim ou install.esd associé.</small></div>"#
        } else { "" };
        write!(html, r#"<section class="{form_class}" aria-labelledby="windows-upload-title">
<h2 id="windows-upload-title">Envoyer un fichier</h2>
<form class="form-stack" data-media-upload method="post" action="{}">
<input name="kind" type="hidden" value="{kind}">
<div class="field"><label for="upload-file">Fichier depuis cet ordinateur</label>
<input id="upload-file" name="file" type="file" accept="{accept}" required></div>
{profile}
<details><summary>Vérifier une empreinte SHA-256</summary>
<div class="field"><label for="upload-sha256">Empreinte officielle (facultative)</label>
<input id="upload-sha256" name="sha256" pattern="[A-Fa-f0-9]{{64}}" maxlength="64" spellcheck="false"></div></details>
<progress class="media-upload-progress" max="100" value="0" aria-label="Envoi du fichier" hidden></progress>
<p data-media-upload-transfer class="record-meta" hidden></p>
<p data-media-upload-status role="status" class="muted"></p>
<div class="form-actions"><button type="submit" disabled>Envoyer et préparer</button></div>
<noscript><p>L’envoi depuis cet ordinateur nécessite JavaScript.</p></noscript>
</form></section>"#, super::media_upload::ROUTE)?;
    } else if let Some(mode) = source {
        let server_file = mode == WindowsSource::Server;
        let (heading, label, placeholder, action, field_type) = if server_file {
            ("Fichier sur le serveur PXE", "Nom du fichier ISO", "Windows11_x64.iso", "Préparer le fichier", "text")
        } else {
            ("Lien de téléchargement", "Lien direct de l’ISO Windows x64", "https://…/Windows11_x64.iso", "Télécharger et préparer", "url")
        };
        write!(html, r#"<section class="windows-source-form" aria-labelledby="windows-form-title">
<h2 id="windows-form-title">{heading}</h2><form class="form-stack" method="post" action="{ROUTE}/media?kind={kind}&amp;source={}">
<input type="hidden" name="kind" value="{kind}">"#, mode.code())?;
        if let Some(error) = error {
            html.push_str(r#"<p class="wizard-error" role="alert">"#);
            escape(&mut html, error);
            html.push_str("</p>");
        }
        write!(html, r#"<div class="field"><label for="windows-source">{label}</label>
<input id="windows-source" name="source" type="{field_type}" maxlength="4096" placeholder="{placeholder}"
aria-describedby="windows-source-help" autocomplete="off" spellcheck="false" required>"#)?;
        if server_file {
            html.push_str(r#"<small id="windows-source-help">Saisissez le nom exact du fichier placé dans <code>"#);
            escape(&mut html, &iso_storage::inbox(&iso_storage::configured(db)?).to_string_lossy());
            html.push_str("</code>.</small>");
        } else {
            html.push_str(r#"<small id="windows-source-help">Sur la page Microsoft de <a href="https://www.microsoft.com/fr-fr/software-download/windows11" target="_blank" rel="noopener noreferrer" aria-label="Windows 11 (nouvel onglet)">Windows 11</a>
ou de <a href="https://www.microsoft.com/fr-fr/software-download/windows10" target="_blank" rel="noopener noreferrer" aria-label="Windows 10 (nouvel onglet)">Windows 10</a>,
choisissez la langue puis copiez le lien du bouton x64. Ce lien est valable 24&nbsp;heures&nbsp;; s’il a expiré, générez-en un nouveau.
Pour une ISO d’évaluation de Windows Server, choisissez les versions dans le <a href="/settings/images/add#catalog-panel-windows">catalogue Windows</a>.</small>"#);
        }
        let (hint, required) = if server_file { ("Saisissez l’empreinte SHA-256 du fichier placé sur le serveur.", " required") } else {
            ("Copiez l’empreinte publiée par Microsoft pour la langue et la version de votre ISO. Pour un lien Evaluation Center, laissez vide : TWT Deploy la calcule après le téléchargement.", "")
        };
        write!(html, r#"</div><div class="field"><label for="windows-sha">Empreinte SHA-256</label>
<input id="windows-sha" name="sha256" pattern="[A-Fa-f0-9]{{64}}" maxlength="64" spellcheck="false"
aria-describedby="windows-sha-help"{required}><small id="windows-sha-help">{hint}</small></div>
<div class="form-actions"><button>{action}</button></div></form></section>"#)?;
    }
    if iso {
        html.push_str("</section>");
    }
    html.push_str(r#"<details class="windows-advanced"><summary>Importer un média avancé</summary>
<ul><li><a href="/settings/images/media?kind=windows-wim">Importer un fichier install.wim</a></li>
<li><a href="/settings/images/media?kind=windows-esd">Importer un fichier install.esd</a></li>
<li><a href="/settings/images/media?kind=winpe">Importer une archive WinPE</a></li></ul></details></div>"#);
    let mut reply = page(ConsoleSection::Images, title, &html);
    if error.is_some() {
        *reply.status_mut() = StatusCode::UNPROCESSABLE_ENTITY;
    }
    Ok(reply)
}

fn queue_media(
    db: &Connection, path: &Path, expected_kind: Option<&str>, selected: Option<WindowsSource>, form: &[u8],
) -> Result<Reply, ErrorBox> {
    if expected_kind == Some("windows-iso") && selected == Some(WindowsSource::Evaluation) {
        return windows_catalog::queue(path, form);
    }
    let mut fields = std::collections::HashMap::new();
    for (name, value) in form_urlencoded::parse(form) {
        if !matches!(name.as_ref(), "kind" | "source" | "sha256" | "profile" | "confirm")
            || fields.insert(name, value).is_some()
        {
            return Ok(invalid());
        }
    }
    let value = |name: &str| {
        fields
            .get(name)
            .map(|value| value.trim())
            .unwrap_or_default()
    };
    let source = value("source");
    let request = crate::media::Import {
        kind: value("kind").into(),
        source: source.into(),
        sha256: value("sha256").to_ascii_lowercase(),
        profile: value("profile").into(),
        remote: source.starts_with("https://"),
        redhat_token: None,
        uploaded: false,
        proxmox_version: None,
        confirmed: value("confirm") == "yes",
    };
    if expected_kind == Some("windows-iso") && request.kind == "windows-iso" {
        let source_mode = if request.remote { WindowsSource::Microsoft } else { WindowsSource::Server };
        let mode = selected.unwrap_or(source_mode);
        if mode == WindowsSource::Computer {
            return Ok(invalid());
        }
        let error = windows_source_error(mode, &request);
        if error.is_some() {
            return windows_media_form(db, "windows-iso", Some(mode), error);
        }
    }
    if request.kind == "rhel9" && expected_kind.is_none_or(|kind| kind == "rhel9") {
        if let Some(error) = rhel::import_error(&request) {
            let mut reply = media_form(db, Some("rhel9"), None, Some((&request, error)))?;
            *reply.status_mut() = StatusCode::UNPROCESSABLE_ENTITY;
            return Ok(reply);
        }
    }
    if Product::from_family(&request.kind).is_some()
        || expected_kind.is_some_and(|kind| kind != request.kind)
        || !request.valid()
    {
        return Ok(plain(
            StatusCode::UNPROCESSABLE_ENTITY,
            "Type de média, source ou empreinte invalide\n",
        ));
    }
    enqueue_media(path, request)
}

pub(super) fn windows_source_error(mode: WindowsSource, request: &media::Import) -> Option<&'static str> {
    const LINK: &str = "Le lien est invalide. Copiez le lien direct d’une ISO Windows x64 ou le lien ISO de l’Evaluation Center.";
    const SERVER_FILE: &str = "Saisissez le nom exact du fichier situé dans le dossier d’import du serveur.";
    let microsoft = mode == WindowsSource::Microsoft;
    let optional_digest = microsoft && request.sha256.is_empty() && media::evaluation_link(&request.source);
    if microsoft && !(request.remote && media::windows_link(&request.source)) {
        Some(LINK)
    } else if !microsoft && request.remote {
        Some(SERVER_FILE)
    } else if microsoft && request.sha256.is_empty() && !optional_digest {
        Some("Copiez l’empreinte SHA-256 publiée par Microsoft. Seul un lien Evaluation Center de Windows Server peut s’en passer.")
    } else if !optional_digest && !media::digest(&request.sha256) {
        Some("L’empreinte SHA-256 doit comporter 64 caractères hexadécimaux.")
    } else if !request.valid() {
        Some(if microsoft { LINK } else { SERVER_FILE })
    } else {
        None
    }
}

fn queue_proxmox(
    db: &Connection,
    path: &Path,
    form: &[u8],
    configuration: Option<&str>,
) -> Result<Reply, ErrorBox> {
    let mut fields = form_urlencoded::parse(form);
    let Some((name, value)) = fields.next().filter(|_| fields.next().is_none()) else {
        return Ok(invalid());
    };
    let choice = match name.as_ref() {
        "image" => value.split_once('/'),
        "arch" => Some((proxmox::LEGACY_VERSION, value.as_ref())),
        _ => None,
    };
    let Some((version, arch)) = choice else {
        return Ok(invalid());
    };
    let catalogue = proxmox::snapshot(db)?;
    let Some(image) = selectable_proxmox(&catalogue, Product::Ve, version, arch) else {
        return Ok(unavailable_proxmox());
    };
    let Some(configuration) = configuration else {
        return Ok(proxmox_needs_pxe());
    };
    enqueue_media(path, proxmox_request(image, configuration))
}

fn selectable_proxmox<'a>(
    catalogue: &'a proxmox::Snapshot,
    product: Product,
    version: &str,
    arch: &str,
) -> Option<&'a proxmox::Image> {
    if !product.supports(version, arch) {
        return None;
    }
    catalogue
        .images
        .iter()
        .find(|image| image.product == product && image.version == version && image.arch == arch)
}

fn unavailable_proxmox() -> Reply {
    plain(
        StatusCode::CONFLICT,
        "Une ISO Proxmox VE de la sélection est indisponible ou incompatible. Revenez au catalogue pour choisir une ISO disponible.\n",
    )
}

fn proxmox_needs_pxe() -> Reply {
    plain(
        StatusCode::CONFLICT,
        "Activez le service PXE avant de préparer le média Proxmox.\n",
    )
}

fn proxmox_request(image: &proxmox::Image, configuration: &str) -> media::Import {
    media::Import {
        kind: image.product.family().into(),
        source: image.arch.clone(),
        sha256: image.sha256.clone(),
        profile: configuration.into(),
        remote: false,
        redhat_token: None,
        uploaded: false,
        proxmox_version: Some(image.version.clone()),
        confirmed: false,
    }
}

pub(super) fn queue_catalog_proxmox(
    tx: &Transaction<'_>,
    choices: BTreeSet<(Product, String)>,
    configuration: Option<&str>,
) -> Result<Option<Reply>, ErrorBox> {
    if choices.is_empty() {
        return Ok(None);
    }
    let Some(configuration) = configuration else {
        return Ok(Some(proxmox_needs_pxe()));
    };
    let catalogue = proxmox::snapshot(tx)?;
    let ve = media::proxmox_job_states(tx, Product::Ve)?;
    let backup = media::proxmox_job_states(tx, Product::Backup)?;
    let root = iso_storage::http_root();
    for (product, choice) in choices {
        let Some(image) = choice
            .split_once('/')
            .and_then(|(version, arch)| selectable_proxmox(&catalogue, product, version, arch))
        else {
            return Ok(Some(unavailable_proxmox()));
        };
        let states = if product == Product::Ve { &ve } else { &backup };
        let state = states
            .get(&(image.version.clone(), image.arch.clone()))
            .map(String::as_str);
        if matches!(state, Some("pending" | "running"))
            || super::linux_boot::proxmox_catalog_state(&root, image, Some(configuration))?
                == Some("downloaded")
        {
            continue;
        }
        let request = proxmox_request(image, configuration);
        if !request.valid() {
            return Ok(Some(unavailable_proxmox()));
        }
        media::enqueue_in(tx, request)?;
    }
    Ok(None)
}

fn enqueue_media(path: &Path, request: media::Import) -> Result<Reply, ErrorBox> {
    let mut db = connect(
        path,
        OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NOFOLLOW,
    )?;
    let origin = if media::windows_kind(&request.kind) { "?from=images" } else { "" };
    let id = media::enqueue(&mut db, request)?;
    Ok(redirect(StatusCode::SEE_OTHER, format!("/jobs/{id}{origin}")))
}

fn update(
    route: Route,
    method: &Method,
    path: &Path,
    form: &[u8],
    account: &Account,
    proxmox: Option<&str>,
) -> Result<Reply, ErrorBox> {
    let model_links = account.allows(Permission::PresetsEdit);
    let mut db = connect(path, OpenFlags::SQLITE_OPEN_READ_WRITE)?;
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let mut input = form_urlencoded::parse(form);
    let operation = match route {
        Route::Toggle(id) => {
            let enabled = match (input.next(), input.next()) {
                (None, None) => None,
                (Some((key, value)), None)
                    if key == "enabled" && matches!(value.as_ref(), "0" | "1") =>
                {
                    Some(value == "1")
                }
                _ => return Ok(invalid()),
            };
            Some((id, Change::Enable(enabled)))
        }
        Route::Download(id) if form.is_empty() => Some((id, Change::Download)),
        Route::Delete(id)
            if *method == Method::DELETE && form.is_empty() || form == b"_method=DELETE" =>
        {
            Some((id, Change::Delete))
        }
        Route::Refresh if form.is_empty() => {
            refresh_catalog(&tx)?;
            None
        }
        Route::PrepareService if form.is_empty() => {
            crate::alpine::queue(&tx, true)?;
            None
        }
        Route::AutoRefresh => {
            if !auto_refresh(&tx, input)? {
                return Ok(invalid());
            }
            None
        }
        Route::List(_) | Route::Add => {
            if let Some(reply) = queue_form(&tx, input, account, proxmox)? {
                return Ok(reply);
            }
            None
        }
        _ => return Ok(invalid()),
    };
    if let Some((id, operation)) = operation {
        match crate::images::change(&tx, id, operation)? {
            Changed::Unavailable => return Ok(plain(StatusCode::NOT_FOUND, "Image introuvable\n")),
            Changed::Blocked(reason) => return image_blocked(reason, model_links, *method == Method::DELETE),
            Changed::Queued(job) => {
                tx.commit()?;
                return Ok(redirect(StatusCode::SEE_OTHER, format!("/jobs/{job}")));
            }
            Changed::Updated => {}
        }
    }
    tx.commit()?;
    let destination = match route {
        Route::Refresh | Route::AutoRefresh => CATALOG,
        Route::List(_) | Route::Add | Route::Download(_) => TRANSFERS,
        _ => ROUTE,
    };
    Ok(redirect(StatusCode::SEE_OTHER, destination))
}

fn invalid() -> Reply {
    plain(StatusCode::UNPROCESSABLE_ENTITY, "Formulaire invalide\n")
}

fn catalog_rejection(message: &str) -> Reply {
    let mut html = String::from(r#"<div class="panel panel--form"><p role="alert">"#);
    escape(&mut html, message);
    html.push_str("</p></div>");
    let mut reply = super::ui::page_with_back(
        ConsoleSection::Images,
        "Sélection à modifier",
        &html,
        (CATALOG, "Catalogue des systèmes"),
    );
    *reply.status_mut() = StatusCode::UNPROCESSABLE_ENTITY;
    reply
}

fn can_read_models(account: &Account) -> bool {
    account.allows(Permission::PresetsRead) || account.allows(Permission::PresetsEdit)
}

fn can_read_usages(account: &Account) -> bool {
    can_read_models(account) || account.allows(Permission::DevicesRead)
}

fn image_usage(db: &Connection, id: i64, account: &Account) -> Result<Reply, ErrorBox> {
    if !can_read_usages(account) {
        return Ok(super::access::denied());
    }
    let image = db.query_row(
        "SELECT distro, COALESCE(NULLIF(version_full,''),version), arch FROM os_images WHERE id=?1",
        [id],
        |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?, row.get::<_, String>(2)?)),
    ).optional()?;
    let Some((distro, version, arch)) = image else {
        return Ok(plain(StatusCode::NOT_FOUND, "Image introuvable\n"));
    };
    let mut html = String::from(r#"<div class="panel panel--form">"#);
    html.push_str("<p>");
    escape(
        &mut html,
        &format!("{} {version} · {}", crate::deployment_model::label(&distro), architecture(&arch)),
    );
    html.push_str("</p>");
    if can_read_models(account) {
        let model_links = account.allows(Permission::PresetsEdit);
        let references = crate::images::model_references(db, id)?;
        html.push_str("<h2>Modèles d’installation</h2>");
        if references.is_empty() {
            html.push_str("<p>Aucun modèle ne requiert cette image.</p>");
        } else {
            html.push_str("<ul>");
            for model in references {
                html.push_str("<li>");
                if model_links {
                    write!(html, r#"<a href="/presets/{}">"#, model.id)?;
                }
                escape(&mut html, &model.name);
                html.push_str(if model_links { "</a></li>" } else { "</li>" });
            }
            html.push_str("</ul>");
        }
    }
    if account.allows(Permission::DevicesRead) {
        let devices = crate::images::device_usages(db, id)?;
        html.push_str("<h2>Appareils de l’inventaire</h2>");
        if devices.is_empty() {
            html.push_str("<p>Aucun usage connu dans l’inventaire.</p>");
        } else {
            html.push_str("<ul>");
            for device in devices {
                write!(html, r#"<li><a href="/admin/inventaire/{}">"#, device.id)?;
                escape(&mut html, &device.label);
                write!(html, "</a> · {}</li>", device.reason)?;
            }
            html.push_str("</ul>");
        }
    }
    html.push_str("</div>");
    let back = format!("{ROUTE}#image-{id}");
    Ok(super::ui::page_with_back(ConsoleSection::Images, "Utilisation de l’image", &html, (&back, "Images PXE")))
}

fn usage_link(html: &mut String, id: i64) -> std::fmt::Result {
    write!(html, r#"<a class="button button--quiet" href="{ROUTE}/{id}/usage">Voir les usages</a>"#)
}

fn image_blocked(reason: BlockReason, model_links: bool, plain_response: bool) -> Result<Reply, ErrorBox> {
    let message = match &reason {
        BlockReason::Transfer => "Un téléchargement de cette image est en attente ou en cours. Attendez sa fin.",
        BlockReason::InUse => "Une opération PXE utilise cette image. Attendez la fin de l’opération.",
        BlockReason::Rescue => RESCUE_IMAGE_HINT,
        BlockReason::Deleting => "La suppression de cette image est déjà programmée.",
        BlockReason::Models(_) => "Cette image est requise par des modèles d’installation. Modifiez les modèles avant de la supprimer.",
    };
    if plain_response {
        return Ok(plain(StatusCode::CONFLICT, message));
    }
    let mut html = format!(r#"<div class="panel"><p>{message}</p>"#);
    if let BlockReason::Models(references) = reason {
        if model_links {
            html.push_str("<ul>");
            for model in references {
                write!(html, r#"<li><a href="/presets/{}">"#, model.id)?;
                escape(&mut html, &model.name);
                html.push_str("</a></li>");
            }
            html.push_str("</ul>");
        }
    }
    write!(html, r#"<a class="button button--quiet" href="{ROUTE}">Revenir aux images PXE</a></div>"#)?;
    let mut reply = page(ConsoleSection::Images, "Action indisponible", &html);
    *reply.status_mut() = StatusCode::CONFLICT;
    Ok(reply)
}

pub(super) fn request_catalog_image(db: &Connection, id: i64) -> Result<Result<bool, BlockReason>, ErrorBox> {
    let Some(image) = queue_image(db, id, true)? else { return Ok(Ok(false)) };
    let status: String = db.query_row("SELECT status FROM os_images WHERE id=?1", [image], |row| row.get(0))?;
    if status == "downloaded" && !crate::images::downloaded_assets_ready(db, image)? {
        return Ok(match crate::images::change(db, image, Change::Download)? {
            Changed::Blocked(reason) => Err(reason),
            Changed::Updated => Ok(true),
            _ => Ok(false),
        });
    }
    Ok(Ok(true))
}

fn selection_review(db: &Connection, images: &[i64], removals: &[i64], device_counts: bool) -> Result<Reply, ErrorBox> {
    let mut html = String::from(r#"<div class="panel panel--form"><p>Les fichiers locaux des images à supprimer seront retirés du serveur.</p>"#);
    for (ids, table, title) in [
        (images, "catalog_entries", "Images à télécharger"),
        (removals, "os_images", "Images à supprimer"),
    ] {
        if ids.is_empty() {
            continue;
        }
        let mut labels = db.prepare(&format!(
            "SELECT distro,version_full,arch FROM {table} WHERE id=?1"
        ))?;
        write!(html, "<h2>{title}</h2><ul>")?;
        for id in ids {
            let (distro, version, arch): (String, Option<String>, String) = labels
                .query_row([id], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?;
            html.push_str("<li>");
            escape(&mut html, &format!("{} {} · {}", crate::deployment_model::label(&distro),
                version.as_deref().unwrap_or_default(), architecture(&arch)));
            if table == "os_images" && device_counts {
                let configured = crate::images::saved_configurations(db, *id)?;
                if configured > 0 {
                    write!(html, " · {configured} configuration(s) enregistrée(s)")?;
                }
            }
            html.push_str("</li>");
        }
        html.push_str("</ul>");
    }
    write!(html, r#"<form method="post" action="{ROUTE}/add">"#)?;
    for (name, ids) in [("image", images), ("remove", removals)] {
        for id in ids {
            write!(html, r#"<input type="hidden" name="{name}" value="{id}">"#)?;
        }
    }
    write!(html, r#"<div class="form-actions"><a class="button button--quiet" href="{CATALOG}">Annuler</a>
<button class="button--danger" name="confirm_remove" value="yes">Confirmer la sélection</button></div></form></div>"#)?;
    Ok(page(ConsoleSection::Images, "Vérifier la sélection", &html))
}

fn queue_form(
    db: &Transaction<'_>,
    fields: form_urlencoded::Parse<'_>,
    account: &Account,
    configuration: Option<&str>,
) -> Result<Option<Reply>, ErrorBox> {
    let model_links = account.allows(Permission::PresetsEdit);
    let mut removals = Vec::new();
    let mut confirm_remove = false;
    let mut images = Vec::new();
    let mut proxmox_choices = BTreeSet::new();
    let mut rhel_choices = BTreeSet::new();
    let mut windows_choices = BTreeSet::new();
    let mut choice_count = 0;
    let mut refresh = false;
    let mut rows = Vec::new();
    for (name, value) in fields {
        match name.as_ref() {
            "image" if choice_count < MAX_CATALOG_CHOICES => {
                choice_count += 1;
                if let Some(choice) = value.strip_prefix("proxmox:") {
                    proxmox_choices.insert((Product::Ve, choice.to_owned()));
                } else if let Some(choice) = value.strip_prefix("rhel9:") {
                    rhel_choices.insert(choice.to_owned());
                } else if let Some(version) = value.strip_prefix("windows-evaluation:") {
                    windows_choices.insert(version.to_owned());
                } else {
                    match value.parse::<i64>() {
                        Ok(id) if id > 0 => images.push(id),
                        _ => return Ok(Some(invalid())),
                    }
                }
            }
            "remove" if removals.len() < 100 => match value.parse::<i64>() {
                Ok(id) if id > 0 => removals.push(id),
                _ => return Ok(Some(invalid())),
            },
            "confirm_remove" if !confirm_remove && value == "yes" => confirm_remove = true,
            "action" if !refresh && value == "refresh" => refresh = true,
            "rows[]" if rows.len() < 100 => rows.push(value),
            _ => {
                return Ok(Some(plain(
                    StatusCode::BAD_REQUEST,
                    "Formulaire invalide\n",
                )))
            }
        }
    }
    if !rhel_choices.is_empty() || !windows_choices.is_empty() {
        if refresh || !rows.is_empty() || !removals.is_empty() || confirm_remove {
            return Ok(Some(invalid()));
        }
        if !rhel_choices.is_empty() && !windows_choices.is_empty() {
            return Ok(Some(catalog_rejection(
                "Sélectionnez les DVD RHEL et les ISO d’évaluation de Windows Server séparément. Chaque sélection demande des renseignements différents.",
            )));
        }
        if !images.is_empty() || !proxmox_choices.is_empty() {
            let message = if rhel_choices.is_empty() {
                "Sélectionnez Windows Server séparément pour choisir une langue commune aux ISO d’évaluation."
            } else {
                "Sélectionnez les DVD RHEL séparément. Ils nécessitent un jeton Red Hat ou le choix d’un fichier à importer."
            };
            return Ok(Some(catalog_rejection(message)));
        }
        return if rhel_choices.is_empty() {
            windows_catalog::review(&windows_choices).map(Some)
        } else {
            rhel::review(db, &rhel_choices).map(Some)
        };
    }
    if !proxmox_choices.is_empty()
        && (refresh || !rows.is_empty() || !removals.is_empty() || confirm_remove)
    {
        return Ok(Some(invalid()));
    }
    if !removals.is_empty() {
        if refresh || !rows.is_empty() {
            return Ok(Some(invalid()));
        }
        removals.sort_unstable();
        removals.dedup();
        for &id in &removals {
            match crate::images::change(db, id, Change::Delete)? {
                Changed::Blocked(reason) => return Ok(Some(image_blocked(reason, model_links, false)?)),
                Changed::Unavailable => return Ok(Some(plain(StatusCode::NOT_FOUND, "Image à supprimer introuvable\n"))),
                Changed::Queued(_) => {}
                Changed::Updated => return Ok(Some(invalid())),
            }
        }
        for &id in &images {
            match request_catalog_image(db, id)? {
                Ok(true) => {}
                Ok(false) => return Ok(Some(invalid())),
                Err(reason) => return Ok(Some(image_blocked(reason, model_links, false)?)),
            }
        }
        return if confirm_remove {
            Ok(None)
        } else {
            Ok(Some(selection_review(db, &images, &removals, account.allows(Permission::DevicesRead))?))
        };
    }
    if confirm_remove {
        return Ok(Some(invalid()));
    }
    if refresh && images.is_empty() && rows.is_empty() {
        refresh_catalog(db)?;
    } else if !refresh && !rows.is_empty() && images.is_empty() {
        let mut matched = false;
        for display in rows {
            let mut fields = display.split(':');
            let (Some(distro), Some(version), Some(arch), None) =
                (fields.next(), fields.next(), fields.next(), fields.next())
            else {
                continue;
            };
            if let Some(id) = db.query_row(
                "SELECT id FROM catalog_entries WHERE distro=?1 AND version_full=?2 AND arch=?3",
                rusqlite::params![distro,version,arch], |row| row.get::<_,i64>(0),
            ).optional()? {
                matched |= queue_image(db,id,false)?.is_some();
            }
        }
        if !matched {
            return Ok(Some(plain(
                StatusCode::UNPROCESSABLE_ENTITY,
                "Images indisponibles\n",
            )));
        }
    } else if !refresh && rows.is_empty() && choice_count > 0 {
        for id in images {
            match request_catalog_image(db, id)? {
                Ok(true) => {}
                Ok(false) => return Ok(Some(plain(StatusCode::UNPROCESSABLE_ENTITY,
                    "Une image de la sélection est indisponible. Actualisez le catalogue.\n"))),
                Err(reason) => return Ok(Some(image_blocked(reason, model_links, false)?)),
            }
        }
        return queue_catalog_proxmox(db, proxmox_choices, configuration);
    } else {
        return Ok(Some(invalid()));
    }
    Ok(None)
}

pub(super) fn auto_refresh(db: &Connection, fields: form_urlencoded::Parse<'_>) -> rusqlite::Result<bool> {
    let mut enabled = false;
    let mut interval = None;
    for (name, value) in fields {
        match name.as_ref() {
            "catalog_auto_refresh_enabled" if !enabled && matches!(value.as_ref(), "on" | "1") => {
                enabled = true
            }
            "catalog_auto_refresh_interval_hours"
                if interval.is_none() && matches!(value.as_ref(), "24" | "168" | "720") =>
            {
                interval = Some(value);
            }
            _ => return Ok(false),
        }
    }
    super::onboarding::store(
        db,
        "catalog_auto_refresh_enabled",
        if enabled { "on" } else { "off" },
    )?;
    super::onboarding::store(
        db,
        "catalog_auto_refresh_interval_hours",
        interval.as_deref().unwrap_or("168"),
    )?;
    Ok(true)
}

pub(super) fn refresh_catalog(db: &Connection) -> rusqlite::Result<()> {
    let running = db.query_row(
        "SELECT EXISTS(SELECT 1 FROM init_jobs
         WHERE job_type IN ('bootstrap:refresh_catalog','bootstrap:refresh_catalog_v2','bootstrap:auto_refresh_catalog_v2')
         AND status IN ('pending','running'))",
        [],
        |row| row.get::<_, bool>(0),
    )?;
    if !running {
        let id = db.query_row(
            "INSERT INTO init_jobs(job_type,status,message)
             VALUES('bootstrap:refresh_catalog_v2','pending','Actualisation du catalogue demandée')
             RETURNING id",
            [],
            |row| row.get::<_, i64>(0),
        )?;
        db.execute(
            "INSERT INTO settings(key,value) VALUES('catalog_job_ids', ?1)
             ON CONFLICT(key) DO UPDATE SET value=excluded.value",
            [format!("[{id}]")],
        )?;
    }
    Ok(())
}

fn list(
    db: &Connection,
    number: u32,
    account: &Account,
    transfers: bool,
) -> Result<Reply, ErrorBox> {
    let mut html = String::from(r#"<div class="image-heading-actions">"#);
    if account.admin {
        write!(html, r#"<a class="button button--quiet" href="{STORAGE}">Stockage des ISO</a>"#)?;
    }
    write!(html, r#"<a class="button" href="{CATALOG}">Ajouter une image</a></div>"#)?;
    html.push_str(&managed_images(db, number, account, transfers)?);
    Ok(page(ConsoleSection::Images, "Images PXE", &html))
}

fn catalog_page(
    db: &Connection,
    account: &Account,
    configuration: Option<&str>,
) -> Result<Reply, ErrorBox> {
    let mut html = String::from(r#"<div class="panel-stack">"#);
    html.push_str(&catalog(db, account, configuration)?);
    if account.allows(Permission::ImagesEdit) {
        html.push_str(&refresh_settings(db)?);
    }
    html.push_str("</div>");
    Ok(super::ui::page_with_back(ConsoleSection::Images, "Ajouter des images", &html, (ROUTE, "Mes images")))
}

fn storage_page(db: &Connection, feedback: Option<(StatusCode, &str)>) -> Result<Reply, ErrorBox> {
    let configured = iso_storage::configured(db)?;
    let mut html = format!(
        r#"<nav class="page-links" aria-label="Retour"><a class="back-link" href="{ROUTE}">{}Images PXE</a></nav>
<section class="panel panel--form"><dl class="wizard-summary">
<dt>Fichiers de démarrage PXE</dt><dd><code>"#,
        icon(super::ui::ARROW_LEFT),
    );
    escape(&mut html, &iso_storage::http_root().to_string_lossy());
    html.push_str("</code></dd>");
    if !configured.is_empty() {
        html.push_str("<dt>Import de fichiers locaux</dt><dd><code>");
        escape(&mut html, &iso_storage::inbox(&configured).to_string_lossy());
        html.push_str("</code></dd><dt>Téléchargements temporaires des ISO</dt><dd><code>");
        escape(&mut html, &configured);
        html.push_str("</code> · disque local seulement</dd><dt>ISO conservées pour Ubuntu et Proxmox</dt><dd><code>");
        escape(&mut html, &Path::new(&configured).join("pxe-netboot-iso").to_string_lossy());
        html.push_str("</code> · nouvelles préparations</dd>");
    }
    html.push_str("</dl>");
    if let Some((_, message)) = feedback {
        html.push_str(r#"<p class="profile-feedback profile-feedback--error" role="alert">"#);
        escape(&mut html, message);
        html.push_str("</p>");
    }
    write!(html, r#"<form class="form-stack permission-form" method="post" action="{STORAGE}">"#)?;
    storage_field(&mut html, &configured)?;
    html.push_str(r#"<div class="form-actions"><button type="submit">Enregistrer le répertoire</button></div></form></section>"#);
    let mut reply = page(ConsoleSection::Images, "Stockage des ISO", &html);
    if let Some((status, _)) = feedback {
        *reply.status_mut() = status;
    }
    Ok(reply)
}

/// Le dossier demandé au sélecteur, seul paramètre admis ; vide pour la liste des emplacements.
pub(super) fn folder_path(query: &str) -> Option<String> {
    let mut fields = form_urlencoded::parse(query.as_bytes());
    match (fields.next(), fields.next()) {
        (None, _) => Some(String::new()),
        (Some((name, value)), None) if name == "path" => Some(value.into_owned()),
        _ => None,
    }
}

pub(super) fn browse_storage(db: &Connection, query: &str) -> Result<Reply, ErrorBox> {
    let Some(path) = folder_path(query) else {
        return Ok(invalid());
    };
    match iso_storage::browse(&iso_storage::configured(db)?, &path) {
        Ok(browser) => super::jobs::json_reply(StatusCode::OK, browser),
        Err(_) => Ok(plain(StatusCode::NOT_FOUND, "Dossier inaccessible\n")),
    }
}

fn create_storage(db: &Connection, db_path: &Path, form: &[u8]) -> Result<Reply, ErrorBox> {
    let mut fields = form_urlencoded::parse(form);
    let (Some((parent_key, parent)), Some((name_key, name)), None) =
        (fields.next(), fields.next(), fields.next())
    else {
        return Ok(invalid());
    };
    if parent_key != "parent" || name_key != "name" {
        return Ok(invalid());
    }
    let request = iso_storage::DirectoryRequest {
        parent: parent.into_owned(),
        name: name.into_owned(),
    };
    match request_folder(db, db_path, &request)? {
        Ok((id, destination)) => super::jobs::json_reply(
            StatusCode::ACCEPTED,
            serde_json::json!({"id": id, "path": destination}),
        ),
        Err(message) => super::jobs::json_reply(
            StatusCode::UNPROCESSABLE_ENTITY,
            serde_json::json!({ "error": message }),
        ),
    }
}

pub(super) const INVALID_FOLDER: &str = "Saisissez un nom de dossier valide, sans barre oblique.";

/// Confie la création au service de traitement, sous un parent que le sélecteur sait ouvrir et
/// écrire. Rend le numéro de la tâche et le chemin demandé, ou le refus.
pub(super) fn request_folder(
    db: &Connection,
    db_path: &Path,
    request: &iso_storage::DirectoryRequest,
) -> Result<Result<(i64, PathBuf), &'static str>, ErrorBox> {
    let Ok(destination) = request.destination() else {
        return Ok(Err(INVALID_FOLDER));
    };
    if !iso_storage::browse(&iso_storage::configured(db)?, &request.parent)
        .is_ok_and(|listing| listing.can_create)
    {
        return Ok(Err("La création est indisponible ici. Choisissez un autre emplacement."));
    }
    let mut db = connect(
        db_path,
        OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NOFOLLOW,
    )?;
    let id = iso_storage::queue_creation(&mut db, request)?;
    Ok(Ok((id, destination)))
}

pub(super) fn storage_field(html: &mut String, configured: &str) -> std::fmt::Result {
    html.push_str(r#"<div class="field"><label for="iso-storage-path">Dossier d’import des ISO</label>
<div class="iso-storage-chooser" data-iso-storage-chooser><input id="iso-storage-path" name="directory" value=""#);
    escape(html, configured);
    write!(
        html,
        r#"" placeholder="{default_inbox}" maxlength="1024" spellcheck="false" autocomplete="off" aria-describedby="iso-storage-help">
<button class="button--quiet" type="button" aria-haspopup="dialog" aria-controls="iso-storage-dialog" data-iso-storage-open hidden>{folder}Parcourir</button>
<dialog id="iso-storage-dialog" class="iso-storage-dialog" aria-labelledby="iso-storage-title">
<template data-iso-storage-folder-icon>{folder}</template><template data-iso-storage-parent-icon>{up}</template>
<header class="iso-browser-header"><div class="iso-browser-toolbar"><h2 id="iso-storage-title">Choisir un dossier</h2>
<div class="iso-browser-refresh" data-iso-storage-refresh hidden>
<button type="button" class="button--quiet" data-iso-storage-new hidden>{plus}Nouveau dossier</button>
<button type="button" class="button--quiet iso-browser-icon-button" data-iso-storage-reload aria-label="Actualiser les dossiers" title="Actualiser les dossiers">{refresh}</button>
</div></div>
<p class="iso-browser-location" data-iso-storage-location tabindex="-1">Emplacements de stockage</p></header>
<div class="iso-browser-body">
<div class="iso-browser-new" data-iso-storage-name-box hidden>
<div class="field"><label for="iso-storage-folder-name">Nom du dossier</label>
<input id="iso-storage-folder-name" maxlength="128" autocomplete="off"></div>
<button type="button" data-iso-storage-create>Créer le dossier</button></div>
<ul aria-label="Dossiers" data-iso-storage-list></ul>
<p class="muted iso-browser-status" role="status" data-iso-storage-status></p>
</div>
<footer class="iso-browser-actions"><button class="button--quiet" type="button" data-iso-storage-cancel>Annuler</button>
<button type="button" data-iso-storage-choose disabled>Choisir ce dossier</button></footer>
</dialog></div>
<small id="iso-storage-help" class="iso-storage-default-help">Dossier par défaut {default_inbox}.</small></div>"#,
        folder = icon("M3 7a2 2 0 0 1 2-2h5l2 2h7a2 2 0 0 1 2 2v8a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2z"),
        up = icon("m12 6-5 5m5-5 5 5m-5-5v12"),
        plus = icon("M12 5v14M5 12h14"),
        refresh = icon("M20 7v5h-5 M4 17v-5h5 M6 8a7 7 0 0 1 12-1l2 5 M4 12l2 5a7 7 0 0 0 12-1"),
        default_inbox = {
            let mut path = String::new();
            escape(&mut path, &iso_storage::inbox("").to_string_lossy());
            path
        },
    )
}

fn save_storage(path: &Path, form: &[u8]) -> Result<Reply, ErrorBox> {
    let mut fields = form_urlencoded::parse(form);
    let (Some((name, value)), None) = (fields.next(), fields.next()) else {
        return Ok(invalid());
    };
    if name != "directory" {
        return Ok(invalid());
    }
    match choose_storage(path, &value)? {
        Ok(()) => Ok(redirect(StatusCode::SEE_OTHER, STORAGE)),
        Err(refusal) => storage_page(
            &connect(path, OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NOFOLLOW)?,
            Some(refusal),
        ),
    }
}

/// Retient le dossier d’import, vide pour celui par défaut, ou dit pourquoi il est refusé.
pub(super) fn choose_storage(
    path: &Path,
    value: &str,
) -> Result<Result<(), (StatusCode, &'static str)>, ErrorBox> {
    let value = value.trim();
    let mut db = connect(
        path,
        OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NOFOLLOW,
    )?;
    if iso_storage::validate_choice(value).is_err() {
        return Ok(Err((
            StatusCode::UNPROCESSABLE_ENTITY,
            "Vérifiez le montage en lecture-écriture, les droits du dossier et son fichier d’autorisation.",
        )));
    }
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    if value != iso_storage::configured(&tx)? {
        if iso_storage::busy(&tx)? {
            return Ok(Err((
                StatusCode::CONFLICT,
                "Une préparation de média est en cours ou en attente. Réessayez après sa fin.",
            )));
        }
        super::onboarding::store(&tx, iso_storage::KEY, value)?;
    }
    tx.commit()?;
    Ok(Ok(()))
}

fn refresh_settings(db: &Connection) -> Result<String, ErrorBox> {
    let mut html = String::from(
        r#"<details class="panel catalog-settings"><summary>Actualisation automatique du catalogue</summary>"#,
    );
    let enabled = if setting(db, "catalog_auto_refresh_enabled")? == "on" {
        " checked"
    } else {
        ""
    };
    let interval = setting(db, "catalog_auto_refresh_interval_hours")?;
    let interval = if matches!(interval.as_str(), "24" | "168" | "720") {
        interval.as_str()
    } else {
        "168"
    };
    write!(
        html,
        r#"<form class="form-stack" method="post" action="{ROUTE}/auto-refresh"><label class="check-label">
<input type="checkbox" name="catalog_auto_refresh_enabled" value="on"{enabled}> Actualiser automatiquement le catalogue</label>
<div class="field"><label for="catalog-frequency">Fréquence</label><select id="catalog-frequency" name="catalog_auto_refresh_interval_hours">"#
    )?;
    for (hours, label) in [
        ("24", "Chaque jour"),
        ("168", "Chaque semaine"),
        ("720", "Tous les 30 jours"),
    ] {
        let selected = if interval == hours { " selected" } else { "" };
        write!(
            html,
            r#"<option value="{hours}"{selected}>{label}</option>"#
        )?;
    }
    html.push_str(r#"</select></div><div class="form-actions"><button>Enregistrer la fréquence</button></div></form></details>"#);
    Ok(html)
}

fn catalog_refresh_status(db: &Connection) -> Result<String, ErrorBox> {
    let (status, percent) = db
        .query_row(
            "SELECT status, progress_percent FROM init_jobs
         WHERE job_type IN ('bootstrap:refresh_catalog','bootstrap:refresh_catalog_v2','bootstrap:auto_refresh_catalog_v2')
         ORDER BY status IN ('pending','running') DESC,id DESC LIMIT 1",
            [],
            |row| Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?)),
        )
        .optional()?
        .unwrap_or_else(|| ("idle".into(), 0));
    let (state, label) = match status.as_str() {
        "idle" => ("idle", "Aucune actualisation lancée"),
        "pending" => ("pending", "Actualisation du catalogue en attente"),
        "running" => ("running", "Actualisation en cours"),
        "success" => ("success", "Catalogue à jour"),
        "failed" => ("failed", "Échec de l’actualisation"),
        _ => ("neutral", super::activity::status_label(&status)),
    };
    let hidden = if state == "running" { "" } else { " hidden" };
    let (value, percent_label) = if state == "running" {
        let percent = percent.clamp(0, 100);
        (format!(r#" value="{percent}""#), format!("{percent} %"))
    } else {
        (String::new(), String::new())
    };
    let mut html = format!(
        r#"<div class="catalog-refresh-status" data-catalog-refresh="{state}">
<span class="record-meta" data-catalog-refresh-label role="status">"#
    );
    escape(&mut html, label);
    write!(
        html,
        r#"</span><div class="update-progress" data-catalog-refresh-progress{hidden}><div class="update-progress-row">
<progress{value} max="100" aria-label="Actualisation du catalogue"></progress>
<span aria-hidden="true" class="update-percent">{percent_label}</span></div></div></div>"#
    )?;
    Ok(html)
}

pub(super) fn distro_icon(code: &str) -> String {
    match code {
        "almalinux" | "alpine" | "centos" | "debian" | "fedora" | "proxmox" | "rocky" | "ubuntu" => format!(
            r#"<img class="distro-icon" src="/console-assets/{code}.svg" width="28" height="28" alt="">"#
        ),
        "rhel9" => r#"<img class="distro-icon red-hat-mark" src="/console-assets/red-hat.svg" width="24" height="18" alt="">"#.into(),
        "windows" => r#"<span class="distro-icon windows-mark"><img src="/console-assets/windows-11.png" width="1000" height="404" alt=""></span>"#.into(),
        _ => icon("M4 4h16v16H4zM8 8h8m-8 4h8m-8 4h4"),
    }
}

pub(super) fn stall_message() -> String {
    format!(
        "Aucune progression depuis plus de {} minutes. Relancez le téléchargement ; s’il ne repart pas, redémarrez le service pxe-tools-worker sur le serveur.",
        crate::images::STALL_MINUTES
    )
}

pub(super) const RESCUE_IMAGE_HINT: &str = "Dernière image de découverte et de secours pour cette architecture. Conservez une image Debian de démarrage réseau active pour ces opérations.";

fn image_header(
    html: &mut String,
    distro: &str,
    label: &str,
    metadata: &str,
    tone: &str,
    status: &str,
) -> std::fmt::Result {
    write!(html, r#"<header><div class="image-identity">{}<div><h3 class="image-name">"#, distro_icon(distro))?;
    escape(html, label);
    html.push_str(r#"</h3><span class="record-meta">"#);
    escape(html, metadata);
    html.push_str(r#"</span></div></div><div class="image-card-status" data-download-status>"#);
    status_badge(html, tone, status);
    html.push_str("</div></header>");
    Ok(())
}

fn managed_images(
    db: &Connection,
    number: u32,
    account: &Account,
    transfers: bool,
) -> Result<String, ErrorBox> {
    let can_edit = account.allows(Permission::ImagesEdit);
    let show_usages = can_read_usages(account);
    let mut downloads = String::new();
    let mut library = String::new();
    let mut service = String::new();
    let active_transfers: i64 = db.query_row(
        "SELECT (SELECT COUNT(*) FROM os_images WHERE status IN ('downloading','finalizing','cancelling') OR (status='pending' AND enabled=1))
              + (SELECT COUNT(*) FROM init_jobs WHERE status IN ('pending','running')
                  AND (job_type IN (?1,?2) OR job_type LIKE 'image:delete:%'))",
        [media::JOB, media::REDHAT_JOB],
        |row| row.get(0),
    )?;
    if transfers && number == 1 {
        preparing_media(db, &mut downloads, account)?;
    }
    if !transfers && number == 1 {
        windows_library(&mut library, account)?;
    }
    if !transfers {
        let service_ready = crate::alpine::all_ready();
        if service_ready
            || setting(db, "pxe_enabled")? == "on"
            || !setting(db, super::onboarding::DEFERRED_NETWORK)?.is_empty()
        {
            service_image(&mut service, db, can_edit, service_ready)?;
        }
    }
    let mut query = db.prepare(
        "SELECT distro, COALESCE(NULLIF(version_full,''),version), arch, status, progress_percent,
                enabled, id, error_msg,
                EXISTS(SELECT 1 FROM init_jobs WHERE job_type='image:delete:' || os_images.id
                       AND status IN ('pending','running')), extract_method,
                downloaded_at, size_bytes, updated_at
         FROM os_images
         WHERE (status='downloaded' AND NOT EXISTS(
             SELECT 1 FROM init_jobs WHERE job_type='image:delete:' || os_images.id
                 AND status IN ('pending','running')
         ))=?1
         ORDER BY status IN ('pending','downloading','finalizing','cancelling','failed','error') DESC,
                  distro,major DESC,version_full DESC,arch,id LIMIT ?2 OFFSET ?3",
    )?;
    let mut rows = query.query(rusqlite::params![!transfers, PAGE_SIZE + 1, u64::from(number - 1) * PAGE_SIZE])?;
    for _ in 0..PAGE_SIZE {
        let Some(row) = rows.next()? else { break };
        let distro: String = row.get(0)?;
        let version: String = row.get(1)?;
        let arch: String = row.get(2)?;
        let status: String = row.get(3)?;
        let enabled: bool = row.get(5)?;
        let id: i64 = row.get(6)?;
        let deleting: bool = row.get(8)?;
        let rescue = distro == "debian"
            && enabled
            && status == "downloaded"
            && !deleting
            && row.get::<_, String>(9)? == "direct"
            && crate::images::is_last_rescue(db, id).unwrap_or(false);
        let assets_missing = status == "downloaded" && !deleting && !crate::images::downloaded_assets_ready(db, id)?;
        let stalled = !deleting && crate::images::transfer_stalled(db, id)?;
        let (state, tone, status_label) = match (status.as_str(), enabled, deleting) {
            (_, _, true) => ("deleting", "running", "Suppression en cours"),
            ("downloading", _, _) if stalled => ("stalled", "failed", "Transfert sans progression"),
            ("pending", true, _) => ("pending", "pending", "Téléchargement en attente"),
            ("downloading", _, _) => ("downloading", "downloading", "Téléchargement en cours"),
            ("finalizing", _, _) => ("finalizing", "downloading", "Préparation finale"),
            ("cancelling", _, _) => ("cancelling", "downloading", "Annulation en cours"),
            ("cancelled", _, _) => ("cancelled", "neutral", "Téléchargement annulé"),
            ("downloaded", _, _) if assets_missing => ("failed", "failed", "Fichiers manquants"),
            ("downloaded", true, _) => ("downloaded", "downloaded", "Prête"),
            ("downloaded", false, _) => ("disabled", "neutral", "Désactivée"),
            ("pending", false, _) => ("disabled", "neutral", "Téléchargement désactivé"),
            ("failed" | "error", _, _) => ("failed", "failed", "Échec du téléchargement"),
            _ => ("unavailable", "neutral", "Indisponible"),
        };
        let (group, html) = if transfers {
            ("downloads", &mut downloads)
        } else {
            ("library", &mut library)
        };
        let title = format!("{} {version}", crate::deployment_model::label(&distro));
        write!(
            html,
            r#"<article class="image-card" id="image-{id}" data-image-id="{id}" data-state="{state}" data-image-group="{group}">"#,
        )?;
        image_header(html, &distro, &title, architecture(&arch), tone, status_label)?;
        if !transfers {
            library_columns(html, architecture(&arch), row.get(11)?);
        }
        html.push_str(r#"<div data-image-details>"#);
        if matches!(state, "downloading" | "stalled") {
            let percent = row.get::<_, i64>(4)?.clamp(0, 100);
            write!(
                html,
                r#"<div class="image-progress"><progress value="{percent}" max="100" aria-label="Téléchargement"></progress><span class="record-meta">{percent} %</span></div>"#
            )?;
        }
        if status == "downloaded" && !deleting {
            let date: Option<String> = row.get(10)?;
            downloaded_image_date(html, date.as_deref());
            if matches!(distro.as_str(), "ubuntu" | "proxmox") {
                let label = if crate::images::retained_iso_available(db, id).unwrap_or(false) {
                    "ISO d’installation conservée et disponible"
                } else {
                    "ISO d’installation indisponible"
                };
                write!(html, r#"<p class="record-meta">{label}</p>"#)?;
            }
        }
        if matches!(state, "pending" | "downloading" | "stalled") {
            if let Some(updated) = row.get::<_, Option<String>>(12)?.filter(|s| !s.trim().is_empty()) {
                html.push_str(r#"<p class="record-meta">Dernière mise à jour enregistrée (UTC) · "#);
                escape(html, &updated);
                html.push_str("</p>");
            }
        }
        if state == "stalled" {
            write!(html, r#"<p class="image-error">{}</p>"#, stall_message())?;
        }
        if state == "failed" {
            if let Some(error) = row
                .get::<_, Option<String>>(7)?
                .filter(|text| !text.trim().is_empty())
            {
                html.push_str(r#"<p class="image-error">"#);
                escape(html, &error);
                html.push_str("</p>");
            }
        }
        html.push_str("</div>");
        let busy = matches!(
            state,
            "pending" | "downloading" | "stalled" | "finalizing" | "cancelling" | "deleting"
        );
        html.push_str(r#"<div data-image-actions>"#);
        if show_usages {
            usage_link(html, id)?;
        }
        if can_edit && state == "stalled" {
            write!(
                html,
                r#"<form method="post" action="{ROUTE}/{id}/download"><button class="button--quiet">Relancer le téléchargement</button></form>"#
            )?;
        }
        if can_edit && !busy {
            let options = icon("M5 12h.01M12 12h.01M19 12h.01");
            html.push_str(r#"<details class="image-row-options"><summary class="button button--quiet" aria-label="Plus d’actions pour "#);
            escape(html, &title);
            write!(html, r#"">{options}</summary><div class="image-actions">"#)?;
            let model_required = !crate::images::model_references(db, id)?.is_empty();
            let (next, label) = if enabled {
                (0, "Désactiver")
            } else {
                (1, "Activer")
            };
            let disabled = if rescue { " disabled" } else { "" };
            let download = if matches!(status.as_str(), "failed" | "error" | "downloaded") {
                "Relancer le téléchargement"
            } else {
                "Télécharger"
            };
            write!(
                html,
                r#"<div class="form-actions">
<form method="post" action="{ROUTE}/{id}/toggle"><button class="button--quiet" name="enabled" value="{next}"{disabled}>{label}</button></form>
<form method="post" action="{ROUTE}/{id}/download"><button class="button--quiet"{disabled}>{download}</button></form>
</div>"#
            )?;
            if rescue {
                write!(
                    html,
                    r#"<p class="record-meta image-protection">{RESCUE_IMAGE_HINT}</p>"#
                )?;
            } else if model_required {
                html.push_str(r#"<p class="record-meta image-protection">Suppression bloquée par un modèle d’installation.</p>"#);
            } else {
                write!(
                    html,
                    r##"<a class="button button--quiet image-delete-trigger" href="#delete-image-{id}" aria-haspopup="dialog" data-image-delete-open>Supprimer…</a>
<dialog class="image-delete-dialog" id="delete-image-{id}" aria-labelledby="delete-image-{id}-title" aria-describedby="delete-image-{id}-description">
<form method="post" action="{ROUTE}/{id}">
<div class="image-delete-content"><h2 id="delete-image-{id}-title">Supprimer l’image&nbsp;?</h2>
<p id="delete-image-{id}-description"><strong>"##
                )?;
                escape(html, &title);
                write!(
                    html,
                    r##"</strong> et ses fichiers locaux seront supprimés.</p></div>
<footer class="image-delete-actions">
<a class="button button--quiet" href="#image-{id}" data-image-delete-close autofocus>Annuler</a>
<button type="submit" class="button--danger" name="_method" value="DELETE">Supprimer l’image</button>
</footer></form></dialog>"##
                )?;
            }
            html.push_str("</div></details>");
        }
        html.push_str("</div></article>");
    }
    let current = r#" aria-current="page""#;
    let active = if active_transfers > 0 { " data-active-transfers" } else { "" };
    let mut html = format!(r#"<div class="panel-stack" data-image-progress{active}>
<nav class="image-tabs" aria-label="Vues des images">
<a href="{ROUTE}"{}>Mes images</a><a href="{TRANSFERS}"{}>Transferts et préparation<span data-image-transfer-count{}>{active_transfers}</span></a></nav>"#,
        if transfers { "" } else { current },
        if transfers { current } else { "" },
        if active_transfers > 0 { "" } else { " hidden" });
    if transfers {
        html.push_str(r#"<section class="image-collection" aria-labelledby="image-downloads"><h2 id="image-downloads">Transferts et préparations</h2>"#);
        if downloads.is_empty() {
            write!(html, r#"<div class="panel table-empty image-empty"><p>Aucun transfert ou média à préparer.</p><a href="{ROUTE}">Voir mes images</a></div>"#)?;
        } else {
            write!(html, r#"<div class="image-list">{downloads}</div>"#)?;
        }
        html.push_str("</section>");
    } else {
        html.push_str(r#"<section class="image-collection" aria-labelledby="managed-images"><h2 id="managed-images">Images d’installation</h2>"#);
        if library.is_empty() {
            html.push_str(r#"<div class="panel table-empty image-empty"><strong>Aucune image d’installation téléchargée</strong>
<p>Choisissez une version dans le catalogue pour l’ajouter à ce serveur.</p></div>"#);
        } else {
            write!(html, r#"<div class="image-list image-list--library"><div class="image-column-head" aria-hidden="true">
<span>Média</span><span>Architecture</span><span>Taille</span><span>État</span><span>Actions</span></div>{library}</div>"#)?;
        }
        html.push_str("</section>");
        if !service.is_empty() {
            write!(html, r#"<section class="image-collection" aria-labelledby="service-image"><h2 id="service-image">Image de service</h2>
<div class="image-list">{service}</div></section>"#)?;
        }
    }
    let has_next = rows.next()?.is_some() && number < u32::MAX;
    if number > 1 || has_next {
        let query = if transfers { "view=transfers&amp;" } else { "" };
        html.push_str(r#"<nav class="form-actions pagination" aria-label="Pages des images">"#);
        if number > 1 {
            write!(
                html,
                r#"<a class="button button--quiet" rel="prev" href="{ROUTE}?{query}page={}">Précédente</a>"#,
                number - 1
            )?;
        }
        if has_next {
            write!(
                html,
                r#"<a class="button button--quiet" rel="next" href="{ROUTE}?{query}page={}">Suivante</a>"#,
                number + 1
            )?;
        }
        html.push_str("</nav>");
    }
    html.push_str("</div>");
    Ok(html)
}

fn library_columns(html: &mut String, arch: &str, bytes: Option<i64>) {
    html.push_str(r#"<div class="image-arch">"#);
    escape(html, arch);
    html.push_str(r#"</div><div class="image-size">"#);
    if let Some(size) = bytes.filter(|&size| size > 0) {
        html.push_str(&format_bytes(size as u64, 1));
    } else {
        html.push_str("—");
    }
    html.push_str("</div>");
}

fn windows_library(html: &mut String, account: &Account) -> std::fmt::Result {
    for (index, (title, editions)) in super::winpe::image_library(&iso_storage::http_root()).into_iter().enumerate() {
        write!(html, r#"<article class="image-card" data-image-id="windows-{index}" data-state="downloaded" data-image-group="library">"#)?;
        image_header(html, "windows", title, "Intel / AMD 64 bits", "success", "Prête pour PXE")?;
        library_columns(html, "Intel / AMD 64 bits", None);
        html.push_str(r#"<div data-image-details><p class="record-meta">"#);
        escape(html, &editions.join(" · "));
        html.push_str("</p></div><div data-image-actions>");
        if account.allows(Permission::PresetsEdit) {
            html.push_str(r#"<a class="button button--quiet" href="/presets/new/windows">Créer un modèle Windows</a>"#);
        }
        html.push_str("</div></article>");
    }
    Ok(())
}

fn preparing_media(db: &Connection, html: &mut String, account: &Account) -> Result<(), ErrorBox> {
    let mut statement = db.prepare(
        "SELECT id, job_type, status, message, progress_percent FROM init_jobs
         WHERE job_type IN (?1,?2) AND (status IN ('pending','running')
            OR (status='failed' AND id=(SELECT MAX(id) FROM init_jobs WHERE job_type=?1)))
         ORDER BY id DESC",
    )?;
    let mut rows = statement.query([media::JOB, media::REDHAT_JOB])?;
    while let Some(row) = rows.next()? {
        let id: i64 = row.get(0)?;
        let windows = media::WindowsJob::load(db, id)?;
        let status: String = row.get(2)?;
        if status == "failed" && windows.is_none() {
            continue;
        }
        let (distribution, title) = if let Some(windows) = &windows {
            ("windows", windows.title())
        } else if row.get::<_, String>(1)? == media::REDHAT_JOB {
            ("rhel9", "Média Red Hat")
        } else {
            ("media", "Média d’installation")
        };
        let (state, tone, label) = match status.as_str() {
            "running" => ("preparing", "running", "Préparation en cours"),
            "failed" => ("failed", "failed", "Échec"),
            _ => ("pending", "pending", "En attente"),
        };
        write!(html, r#"<article class="image-card" data-image-id="media-{id}" data-state="{state}" data-image-group="downloads">"#)?;
        image_header(html, distribution, title, windows.as_ref().map_or("", |job| job.source.label()), tone, label)?;
        html.push_str(r#"<div data-image-details>"#);
        if let Some(message) = row.get::<_, Option<String>>(3)? {
            html.push_str(r#"<p class="record-meta">"#);
            escape(html, &message);
            html.push_str("</p>");
        }
        if let Some(windows) = &windows {
            let phase: i64 = row.get(4)?;
            if status == "running" && windows.source.remote() && (15..=80).contains(&phase) {
                super::jobs::transfer_progress(html, windows.transfer)?;
            }
        }
        html.push_str(r#"</div><div data-image-actions>"#);
        if account.allows(Permission::Logs)
            || (account.allows(Permission::ImagesEdit) && (windows.is_some() || distribution == "rhel9")) {
            let label = if status == "failed" { "Consulter l’échec" } else { "Voir la tâche" };
            write!(html, r#"<a class="button button--quiet" href="/jobs/{id}?from=images">{label}</a>"#)?;
        }
        html.push_str("</div></article>");
    }
    Ok(())
}

fn downloaded_image_date(html: &mut String, date: Option<&str>) {
    if let Some(date) = date.filter(|value| !value.trim().is_empty()) {
        html.push_str(r#"<p class="record-meta">Téléchargée le "#);
        escape(html, date);
        html.push_str(" UTC</p>");
    }
}

pub(super) fn format_bytes(bytes: u64, decimals: usize) -> String {
    let (divisor, unit) = match bytes {
        n if n >= 1 << 30 => (1 << 30, "Gio"),
        n if n >= 1 << 20 => (1 << 20, "Mio"),
        n if n >= 1 << 10 => (1 << 10, "Kio"),
        _ => return format!("{bytes} octets"),
    };
    let size = bytes as f64 / divisor as f64;
    let size = format!("{size:.decimals$}").replace('.', ",");
    format!("{size} {unit}")
}

fn service_image(html: &mut String, db: &Connection, can_edit: bool, ready: bool) -> Result<(), ErrorBox> {
    let job: Option<(i64, String)> = db
        .query_row(
            "SELECT id,status FROM init_jobs WHERE job_type=?1 ORDER BY id DESC LIMIT 1",
            [crate::alpine::JOB],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?;
    let (state, tone, status) = match (ready, job.as_ref().map(|(_, state)| state.as_str())) {
        (true, _) => ("downloaded", "success", "Prête"),
        (_, Some("running")) => ("preparing", "running", "Préparation en cours"),
        (_, Some("failed")) => ("failed", "failed", "Préparation échouée"),
        _ => ("pending", "pending", "En attente"),
    };
    write!(html, r#"<article class="image-card image-card--service" data-image-id="service" data-state="{state}" data-image-group="service">"#)?;
    image_header(
        html,
        "alpine",
        &format!("Alpine {}", crate::alpine::version()),
        "Découverte, secours et opérations disque · amd64 et ARM64",
        tone,
        status,
    )?;
    html.push_str(r#"<div data-image-actions>"#);
    if let Some((id, state)) = job.filter(|_| !ready) {
        write!(
            html,
            r#"<div class="image-actions"><div class="form-actions"><a class="button button--quiet" href="/jobs/{id}">Voir la préparation</a>"#
        )?;
        if can_edit && state == "failed" {
            write!(
                html,
                r#"<form method="post" action="{ROUTE}/prepare-service"><button>Relancer la préparation</button></form>"#
            )?;
        }
        html.push_str("</div></div>");
    }
    html.push_str("</div></article>");
    Ok(())
}

pub(super) fn queue_image(db: &Connection, id: i64, resume: bool) -> rusqlite::Result<Option<i64>> {
    db.execute(
        &format!(
            "INSERT INTO os_images(distro,version,version_full,arch,codename,major,channel,
                    kernel_url,initrd_url,firmware_url,iso_url,extract_method,enabled,status)
                SELECT distro,version_full,version_full,arch,codename,major,channel,
                    kernel_url,initrd_url,firmware_url,iso_url,extract_method,1,'pending'
                FROM catalog_entries c WHERE c.id=?1 AND {SELECTABLE_CATALOG_IMAGE}
                ON CONFLICT(distro,version_full,arch) WHERE version_full IS NOT NULL
                DO UPDATE SET enabled=1,
                    status=CASE WHEN os_images.status IN ('downloaded','downloading','finalizing','cancelling')
                                THEN os_images.status ELSE 'pending' END,
                    error_msg=CASE WHEN os_images.status IN ('downloaded','downloading','finalizing','cancelling')
                                   THEN os_images.error_msg ELSE NULL END
                WHERE os_images.extract_method=excluded.extract_method AND ?2
                  AND NOT EXISTS(SELECT 1 FROM init_jobs WHERE job_type='image:delete:' || os_images.id
                    AND status IN ('pending','running'))"
        ),
        rusqlite::params![id, resume],
    )?;
    db.query_row(
        &format!("SELECT i.id FROM os_images i JOIN catalog_entries c
                     ON i.distro=c.distro AND i.version_full=c.version_full AND i.arch=c.arch
                  WHERE c.id=?1 AND i.extract_method=c.extract_method AND {SELECTABLE_CATALOG_IMAGE}
                    AND NOT EXISTS(SELECT 1 FROM init_jobs WHERE job_type='image:delete:' || i.id
                      AND status IN ('pending','running'))"),
        [id],
        |row| row.get(0),
    )
    .optional()
}

/// Les images du système d’un modèle : rien quand il n’en a pas besoin, ou quand il ne manque rien.
pub(super) struct ModelMedia {
    pub(super) ready: bool,
    /// Entrée du catalogue, version et architecture à télécharger.
    pub(super) missing: Vec<(i64, String, &'static str)>,
    system: String,
}

pub(super) fn missing_media(db: &Connection, id: i64) -> Result<Option<ModelMedia>, ErrorBox> {
    let (system, series, version): (String, String, String) = db.query_row(
        "SELECT distro,COALESCE(codename,''),COALESCE(version_full,'') FROM presets WHERE id=?1",
        [id], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
    )?;
    if !DISTRIBUTIONS.iter().any(|(code, _)| *code == system) || (series.is_empty() && version.is_empty()) {
        return Ok(None);
    }
    let mut missing = Vec::new();
    let mut any_ready = false;
    for arch in ["amd64", "arm64"] {
        let mut rows = db.prepare(
            "SELECT id FROM os_images WHERE distro=?1 AND arch=?2 AND enabled=1 AND status='downloaded'
                AND (?3='' OR codename=?3) AND (?4='' OR version_full=?4)
                AND NOT EXISTS (SELECT 1 FROM init_jobs j WHERE j.job_type='image:delete:' || os_images.id
                                AND j.status IN ('pending','running'))",
        )?;
        let mut ready = false;
        for image in rows.query_map(rusqlite::params![system, arch, series, version], |row| row.get(0))? {
            if crate::images::downloaded_assets_ready(db, image?)? {
                ready = true;
                break;
            }
        }
        any_ready |= ready;
        if !ready {
            let candidate: Option<(i64, String)> = db.query_row(
                &format!("SELECT c.id,c.version_full FROM catalog_entries c
                    WHERE c.distro=?1 AND c.arch=?2 AND (?3='' OR c.codename=?3) AND (?4='' OR c.version_full=?4)
                      AND {SELECTABLE_CATALOG_IMAGE}
                    ORDER BY COALESCE(c.major,0) DESC, CAST(substr(c.version_full,instr(c.version_full,'.')+1) AS INTEGER) DESC,
                             c.version_full DESC,c.id DESC LIMIT 1"),
                rusqlite::params![system, arch, series, version], |row| Ok((row.get(0)?, row.get(1)?)),
            ).optional()?;
            if let Some((catalog_id, release)) = candidate {
                missing.push((catalog_id, release, arch));
            }
        }
    }
    if any_ready && missing.is_empty() {
        return Ok(None);
    }
    Ok(Some(ModelMedia { ready: any_ready, missing, system }))
}

pub(super) fn model_media(db: &Connection, html: &mut String, id: i64, can_edit: bool) -> Result<(), ErrorBox> {
    let Some(media) = missing_media(db, id)? else {
        return Ok(());
    };
    html.push_str(r#"<section class="panel panel--form"><h2>Image d’installation</h2><p>"#);
    if media.ready {
        html.push_str("L’image du modèle est indisponible pour les architectures ci-dessous.");
    } else {
        html.push_str("Aucune image du modèle n’est prête sur le serveur.");
    }
    write!(html, r##"</p><div class="form-actions"><a class="button button--quiet" href="{CATALOG}#catalog-panel-{}">Ouvrir le catalogue</a>"##, media.system)?;
    if can_edit {
        for (catalog_id, release, arch) in media.missing {
            write!(html, r#"<form method="post" action="{ROUTE}/add"><button name="image" value="{catalog_id}">Télécharger "#)?;
            escape(html, &format!("{release} · {arch}"));
            html.push_str("</button></form>");
        }
    }
    html.push_str("</div></section>");
    Ok(())
}

fn catalog(
    db: &Connection,
    account: &Account,
    configuration: Option<&str>,
) -> Result<String, ErrorBox> {
    let can_edit = account.allows(Permission::ImagesEdit);
    let mut html = String::from(
        r#"<section id="catalogue" aria-labelledby="catalog-title"><header class="section-heading images-section-heading">
<div><h2 id="catalog-title">Catalogue des systèmes</h2>"#,
    );
    if can_edit {
        html.push_str(r#"<p class="record-meta">Sélectionnez les versions et les architectures à ajouter à ce serveur.</p>"#);
    }
    html.push_str("</div>");
    if can_edit {
        write!(
            html,
            r#"<form class="image-heading-actions" method="post" action="{ROUTE}/refresh" data-catalog-refresh-form><button class="button--quiet">Actualiser le catalogue</button></form>"#
        )?;
    }
    html.push_str("</header>");
    html.push_str(&catalog_refresh_status(db)?);
    write!(
        html,
        r#"<div class="catalog-tabs" data-catalog-tabs hidden>
<button type="button" class="catalog-tab-arrow" data-tab-scroll="-1" aria-label="Afficher les onglets précédents" hidden>{}</button>
<div class="catalog-tab-list" role="tablist" aria-label="Distributions">"#,
        icon("M15 18l-6-6 6-6")
    )?;
    let tabs = DISTRIBUTIONS[..2]
        .iter()
        .chain(&INSTALLATION_MEDIA)
        .chain(&DISTRIBUTIONS[2..])
        .copied();
    for (code, title) in tabs.clone() {
        write!(
            html,
            r#"<button type="button" class="catalog-tab" role="tab" id="catalog-tab-{code}" aria-controls="catalog-panel-{code}" aria-selected="false" tabindex="-1">{}<span>{title}</span></button>"#,
            distro_icon(code)
        )?;
    }
    write!(
        html,
        r#"</div><button type="button" class="catalog-tab-arrow" data-tab-scroll="1" aria-label="Afficher les onglets suivants" hidden>{}</button></div>"#,
        icon("M9 18l6-6-6-6")
    )?;
    let mut query = db.prepare(&catalog_query())?;
    let mut available = false;
    for (code, title) in tabs {
        let title = match code {
            "rhel9" => "Red Hat Enterprise Linux",
            "windows" => "Windows Server",
            _ => title,
        };
        write!(
            html,
            r#"<section id="catalog-panel-{code}" class="catalog-panel" aria-labelledby="catalog-heading-{code}">
<h3 id="catalog-heading-{code}">{title}</h3>"#,
        )?;
        let series = match code {
            "proxmox" => {
                let snapshot = proxmox::snapshot(db)?;
                proxmox_catalog_notice(&mut html, &snapshot)?;
                proxmox_catalog_series(
                    db,
                    &iso_storage::http_root(),
                    configuration,
                    &snapshot.images,
                    Product::Ve,
                )?
            }
            "rhel9" => rhel::series(db)?,
            "windows" => {
                write!(
                    html,
                    r#"<div class="catalog-source">
<p class="record-meta" id="windows-catalogue-langue">Choisissez une langue commune aux ISO d’évaluation après la sélection des versions.</p>
<p class="record-meta">Windows 10 et 11 s’ajoutent depuis un fichier ou un lien direct Microsoft."#
                )?;
                if can_edit {
                    write!(
                        html,
                        r#" <a href="{ROUTE}/media?kind=windows-iso">Importer une ISO Windows</a>"#
                    )?;
                }
                html.push_str("</p></div>");
                windows_catalog::series(db, &iso_storage::http_root())?
            }
            _ => distribution_catalog_series(db, &mut query, code)?,
        };
        available |= CatalogTable {
            code,
            title,
            description_id: match code {
                "proxmox" => Some("proxmox-requirements"),
                "windows" => Some("windows-catalogue-langue"),
                _ => None,
            },
            series: &series,
            can_edit,
        }
        .render(&mut html);
        if code == "rhel9" && can_edit {
            write!(
                html,
                r#"<p class="record-meta"><a href="{ROUTE}/media?kind=rhel9">Importer un DVD RHEL 9 hors catalogue</a></p>"#
            )?;
        }
        if code == "windows"
            && can_edit
            && account.allows(Permission::PresetsEdit)
            && !super::winpe::image_library(&iso_storage::http_root()).is_empty()
        {
            html.push_str(r#"<p class="record-meta"><a href="/presets/new/windows">Créer un modèle Windows</a></p>"#);
        }
        html.push_str("</section>");
    }
    if can_edit {
        let disabled = if available { "" } else { " disabled" };
        write!(
            html,
            r#"<form id="catalog-selection" class="catalog-submit form-actions" method="post" action="{ROUTE}/add" data-catalog-selection>
<button type="submit"{disabled}>Télécharger la sélection</button></form>"#,
        )?;
    }
    html.push_str("</section>");
    Ok(html)
}

/// Les versions proposées par une famille du catalogue, pour la nouvelle console.
pub(super) fn catalog_series(
    db: &Connection,
    code: &str,
    configuration: Option<&str>,
) -> Result<Vec<CatalogSeries>, ErrorBox> {
    if let Some(product) = Product::from_family(code) {
        let images = proxmox::snapshot(db)?.images;
        return proxmox_catalog_series(
            db,
            &iso_storage::http_root(),
            configuration,
            &images,
            product,
        );
    }
    match code {
        "rhel9" => rhel::series(db),
        "windows" => windows_catalog::series(db, &iso_storage::http_root()),
        _ => distribution_catalog_series(db, &mut db.prepare(&catalog_query())?, code),
    }
}

fn catalog_query() -> String {
    format!(
        "WITH entries AS (
            SELECT c.id,c.version_full,c.arch,c.major,c.extract_method,c.codename,c.channel,c.iso_url,
                i.id AS managed,
                CASE WHEN EXISTS(SELECT 1 FROM init_jobs j WHERE j.job_type='image:delete:' || i.id
                    AND j.status IN ('pending','running')) THEN 'deleting'
                    WHEN i.status='pending' AND i.enabled=0 THEN 'failed' ELSE i.status END AS state
            FROM catalog_entries c LEFT JOIN os_images i ON i.id=(
                SELECT matched.id FROM os_images matched WHERE matched.distro=c.distro AND matched.arch=c.arch
                    AND COALESCE(NULLIF(matched.version_full,''),matched.version)=c.version_full
                ORDER BY matched.id DESC LIMIT 1
            )
            WHERE c.distro=?1 AND {SELECTABLE_CATALOG_IMAGE}
         ), versions AS (
         SELECT version_full,
                MAX(CASE WHEN arch='amd64' THEN id END),
                MAX(CASE WHEN arch='amd64' THEN managed END),
                MAX(CASE WHEN arch='arm64' THEN id END),
                MAX(CASE WHEN arch='arm64' THEN managed END),
                (?1='debian' AND MIN(extract_method='iso_extract' AND COALESCE(channel,'') NOT IN ('testing','unstable')))
                    OR (?1='ubuntu' AND MIN(COALESCE(iso_url,'') LIKE 'https://old-releases.ubuntu.com/%')) AS archived,
                COALESCE(MAX(major),0) AS major, COALESCE(MAX(codename),''),
                COALESCE(MAX(channel),''), substr(version_full,instr(version_full,'.')+1) AS tail,
                MAX(CASE WHEN arch='amd64' THEN state END), MAX(CASE WHEN arch='arm64' THEN state END)
         FROM entries GROUP BY version_full
         )
         SELECT * FROM versions
         ORDER BY major DESC, CAST(tail AS INTEGER) DESC,
                  CASE WHEN instr(tail,'.')>0 THEN CAST(substr(tail,instr(tail,'.')+1) AS INTEGER) ELSE 0 END DESC,
                  version_full DESC LIMIT ?2",
    )
}

pub(super) fn catalog_channel(channel: &str) -> Option<(&'static str, &'static str)> {
    match channel {
        "stable" => Some(("success", "Stable")),
        "oldstable" => Some(("neutral", "Oldstable")),
        "testing" => Some(("running", "Testing")),
        "unstable" => Some(("neutral", "Unstable")),
        _ => None,
    }
}

fn distribution_catalog_series(
    db: &Connection,
    query: &mut rusqlite::Statement<'_>,
    code: &str,
) -> Result<Vec<CatalogSeries>, ErrorBox> {
    let mut rows = query.query(rusqlite::params![code, CATALOG_PER_DISTRIBUTION as i64])?;
    let mut series = Vec::new();
    let mut current_major = None;
    let mut latest_shown = false;
    while let Some(row) = rows.next()? {
        let version: String = row.get(0)?;
        let major: i64 = row.get(6)?;
        let channel: String = row.get(8)?;
        if current_major != Some(major) {
            let mut name = if code == "ubuntu" {
                version
                    .rsplit_once('.')
                    .filter(|(base, _)| base.contains('.'))
                    .map_or(version.as_str(), |(base, _)| base)
                    .to_owned()
            } else {
                major.to_string()
            };
            let codename: String = row.get(7)?;
            if !codename.is_empty() {
                write!(name, " · {codename}")?;
            }
            series.push(CatalogSeries {
                name: (major > 0).then_some(name),
                badge: catalog_channel(&channel),
                versions: Vec::new(),
            });
            current_major = Some(major);
        }
        let archived: bool = row.get(5)?;
        let latest = channel == "stable" && !archived && !latest_shown;
        latest_shown |= latest;
        series
            .last_mut()
            .expect("series for each version")
            .versions
            .push(CatalogVersion {
                version,
                latest,
                archived,
                cells: [
                    distribution_cell(db, row, 1, 10)?,
                    distribution_cell(db, row, 3, 11)?,
                ],
            });
    }
    Ok(series)
}

fn distribution_cell(
    db: &Connection,
    row: &rusqlite::Row<'_>,
    column: usize,
    status_column: usize,
) -> Result<Option<CatalogCell>, ErrorBox> {
    let Some(id) = row.get::<_, Option<i64>>(column)? else {
        return Ok(None);
    };
    let state: Option<String> = row.get(status_column)?;
    let state = match state.as_deref() {
        Some("pending") => CatalogState::Pending,
        Some("downloading" | "finalizing" | "cancelling") => CatalogState::Downloading,
        Some("deleting") => CatalogState::Deleting,
        Some("downloaded") => {
            let managed = row.get::<_, i64>(column + 1)?;
            if crate::images::downloaded_assets_ready(db, managed)? {
                CatalogState::Downloaded
            } else {
                CatalogState::Failed
            }
        }
        Some("failed" | "error") => CatalogState::Failed,
        _ => CatalogState::Available,
    };
    Ok(Some(CatalogCell {
        value: id.to_string(),
        state,
        detail: None,
    }))
}

fn proxmox_catalog_notice(html: &mut String, snapshot: &proxmox::Snapshot) -> Result<(), ErrorBox> {
    let message = match (snapshot.unavailable, snapshot.images.is_empty(), snapshot.checked) {
        (true, true, _) => "Impossible de vérifier le catalogue officiel Proxmox VE. Réessayez avec « Actualiser le catalogue ».",
        (true, false, _) => "La source Proxmox VE est indisponible. Les dernières images vérifiées sont affichées.",
        (false, true, true) => "Aucune ISO Proxmox VE n’est actuellement proposée dans le catalogue officiel.",
        (false, true, false) => "Cliquez sur « Actualiser le catalogue » pour rechercher les ISO officielles de Proxmox VE.",
        _ => "",
    };
    write!(
        html,
        r#"<div class="catalog-source">
<p class="record-meta" id="proxmox-requirements">Prévoyez 8 Gio libres sur ce serveur et au moins 6 Gio de RAM sur l’appareil à installer. La préparation PXE est disponible à partir de la version 9.2-1. <a href="https://download.proxmox.com/iso/">ISO officielles Proxmox</a></p>
<span class="record-meta" data-catalog-source-status role="status">"#
    )?;
    escape(html, message);
    html.push_str("</span></div>");
    Ok(())
}

fn proxmox_catalog_series(
    db: &Connection,
    root: &Path,
    configuration: Option<&str>,
    images: &[proxmox::Image],
    product: Product,
) -> Result<Vec<CatalogSeries>, ErrorBox> {
    let jobs = media::proxmox_job_states(db, product)?;
    let removing = imported_media::removing(db)?;
    let mut versions = BTreeMap::new();
    for image in images.iter().filter(|image| image.product == product) {
        let Some(parts) = proxmox::release_parts(&image.version) else {
            continue;
        };
        let column = match image.arch.as_str() {
            "amd64" => 0,
            "arm64" => 1,
            _ => continue,
        };
        let supported = product.supports(&image.version, &image.arch);
        let state = if supported {
            let job = jobs
                .get(&(image.version.clone(), image.arch.clone()))
                .map(String::as_str);
            match job {
                Some("pending") => CatalogState::Pending,
                Some("running") => CatalogState::Preparing,
                _ if removing.contains(&MediaKey::Proxmox {
                    product,
                    version: image.version.clone(),
                    arch: image.arch.clone(),
                }) => CatalogState::Deleting,
                _ => match super::linux_boot::proxmox_catalog_state(root, image, configuration)?
                    .or(job)
                {
                    Some("downloaded") => CatalogState::Downloaded,
                    Some("failed") => CatalogState::Failed,
                    _ => CatalogState::Available,
                },
            }
        } else {
            CatalogState::Unsupported
        };
        let row = versions
            .entry(Reverse(parts))
            .or_insert_with(|| CatalogVersion {
                version: image.version.clone(),
                latest: false,
                archived: false,
                cells: [None, None],
            });
        row.cells[column] = Some(CatalogCell {
            value: format!("{}:{}/{}", product.family(), image.version, image.arch),
            state,
            detail: None,
        });
    }
    let mut series = Vec::new();
    let mut current_major = None;
    let mut latest_shown = false;
    for (Reverse((major, _, _)), mut row) in versions {
        if current_major != Some(major) {
            series.push(CatalogSeries {
                name: Some(major.to_string()),
                badge: None,
                versions: Vec::new(),
            });
            current_major = Some(major);
        }
        row.latest = !latest_shown
            && row
                .cells
                .iter()
                .flatten()
                .any(|cell| !matches!(cell.state, CatalogState::Unsupported));
        latest_shown |= row.latest;
        series
            .last_mut()
            .expect("series for each version")
            .versions
            .push(row);
    }
    Ok(series)
}


#[cfg(test)]
mod tests {
    use super::*;
    use crate::web::{access, testing};
    use http_body_util::BodyExt;

    const PROXMOX_PROFILE: &str =
        "192.0.2.1:8443:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";

    #[test]
    fn a_silent_transfer_is_reported_and_only_it_can_be_relaunched() {
        testing::debian_media();
        let db = testing::database();
        db.execute_batch(
            "INSERT INTO users(username,password_hash,is_admin) VALUES('admin','unused',1);
             INSERT INTO os_images(id,distro,version,version_full,arch,status,updated_at) VALUES
               (1,'debian','13.1','13.1','amd64','downloading',datetime('now','-10 minutes')),
               (2,'debian','12.1','12.1','amd64','downloading',datetime('now')),
               (3,'debian','13.2','13.2','amd64','finalizing',datetime('now')),
               (4,'debian','13.3','13.3','amd64','cancelling',datetime('now')),
               (5,'debian','13.4','13.4','amd64','cancelled',datetime('now'));",
        )
        .unwrap();
        let account = access::account(&db, "admin", false).unwrap().unwrap();

        let cards = managed_images(&db, 1, &account, true).unwrap();

        assert_eq!(cards.matches(r#"data-state="stalled""#).count(), 1);
        assert!(cards.contains("Aucune progression depuis plus de 5 minutes"));
        assert!(cards.contains(r#"action="/settings/images/1/download""#));
        assert!(!cards.contains(r#"action="/settings/images/2/download""#));
        assert!(cards.contains("Préparation finale"));
        assert!(cards.contains("Annulation en cours"));
        assert!(cards.contains("Téléchargement annulé"));
        assert!(!cards.contains(r#"action="/settings/images/3/download""#));
        assert!(!cards.contains(r#"action="/settings/images/4/download""#));
        assert!(cards.contains(r#"action="/settings/images/5/download""#));
        for (id, relaunched) in [(1, true), (2, false), (3, false), (4, false), (5, true)] {
            let changed = crate::images::change(&db, id, crate::images::Change::Download).unwrap();
            assert_eq!(matches!(changed, crate::images::Changed::Updated), relaunched, "{id}");
        }
    }

    fn store_proxmox_catalogue(db: &Connection, images: bool, unavailable: bool) {
        let releases = if images {
            [("9.3-1", "amd64"), ("9.3-1", "arm64"), ("8.4-1", "amd64")].as_slice()
        } else {
            &[]
        };
        let cache = proxmox::Snapshot {
            images: releases
                .iter()
                .map(|&(version, arch)| proxmox::Image {
                    product: Product::Ve,
                    version: version.into(),
                    arch: arch.into(),
                    sha256: "b".repeat(64),
                })
                .collect(),
            checked: images,
            unavailable,
        };
        db.execute(
            "INSERT INTO settings (key,value) VALUES ('proxmox_iso_catalog',?1)
             ON CONFLICT(key) DO UPDATE SET value=excluded.value",
            [serde_json::to_string(&cache).unwrap()],
        )
        .unwrap();
    }

    #[test]
    fn mixed_catalogue_submission_is_atomic_and_queues_each_proxmox_iso_once() {
        let database = testing::DatabaseFile::new(
            "INSERT INTO catalog_entries(id,distro,version_full,major,arch)
             VALUES(1,'debian','13.99',13,'amd64')",
        );
        let db = database.open();
        store_proxmox_catalogue(&db, true, true);
        let account = access::account(&db, "fixture", true).unwrap().unwrap();
        let submit = |form: &[u8], configuration| {
            serve(
                Route::for_path(CATALOG, "").unwrap(),
                &Method::POST,
                &db,
                &database.0,
                1,
                Some(form),
                &account,
                configuration,
            )
        };
        let valid = b"image=1&image=proxmox%3A9.3-1%2Famd64&image=proxmox%3A9.3-1%2Farm64&image=proxmox%3A9.3-1%2Famd64";
        let stale = [valid.as_slice(), b"&image=proxmox%3A9.99-1%2Famd64"].concat();
        for reply in [submit(&stale, Some(PROXMOX_PROFILE)), submit(valid, None)] {
            assert_eq!(reply.status(), StatusCode::CONFLICT);
            assert_eq!(
                db.query_row("SELECT COUNT(*) FROM os_images", [], |row| row
                    .get::<_, u64>(0))
                    .unwrap(),
                0
            );
            assert_eq!(
                db.query_row("SELECT COUNT(*) FROM init_jobs", [], |row| row
                    .get::<_, u64>(0))
                    .unwrap(),
                0
            );
        }
        for _ in 0..2 {
            let reply = submit(valid, Some(PROXMOX_PROFILE));
            assert_eq!(reply.status(), StatusCode::SEE_OTHER);
            assert_eq!(reply.headers()[hyper::header::LOCATION], TRANSFERS);
        }
        let debian: String = db
            .query_row(
                "SELECT status FROM os_images WHERE distro='debian' AND version_full='13.99'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(debian, "pending");
        let mut query = db.prepare(
            "SELECT s.value FROM init_jobs j JOIN settings s ON s.key='media_import_request_' || j.id
             WHERE j.job_type=?1 AND j.status='pending' ORDER BY j.id",
        ).unwrap();
        let imports = query
            .query_map([media::JOB], |row| row.get::<_, String>(0))
            .unwrap()
            .map(|raw| serde_json::from_str::<media::Import>(&raw.unwrap()).unwrap())
            .collect::<Vec<_>>();
        assert_eq!(imports.len(), 2);
        for (request, arch) in imports.into_iter().zip(["amd64", "arm64"]) {
            assert_eq!(request.kind, "proxmox");
            assert_eq!(request.proxmox_version.as_deref(), Some("9.3-1"));
            assert_eq!(request.source, arch);
            assert_eq!(request.sha256, "b".repeat(64));
            assert_eq!(request.profile, PROXMOX_PROFILE);
        }
    }

    #[test]
    fn proxmox_catalogue_keeps_source_messages_and_per_architecture_states() {
        let mut db = testing::database();
        let account = access::account(&db, "fixture", true).unwrap().unwrap();
        let html = catalog(&db, &account, None).unwrap();
        assert!(html.contains("pour rechercher les ISO officielles de Proxmox VE"));
        assert!(html.contains(r#"data-catalog-versions="proxmox""#));

        store_proxmox_catalogue(&db, false, true);
        let html = catalog(&db, &account, None).unwrap();
        assert!(html.contains("Impossible de vérifier le catalogue officiel Proxmox VE"));
        assert!(!html.contains(r#"value="proxmox:"#));

        store_proxmox_catalogue(&db, true, true);
        let snapshot = proxmox::snapshot(&db).unwrap();
        for (image, status) in snapshot.images.iter().zip(["running", "failed"]) {
            let id = media::enqueue(&mut db, proxmox_request(image, PROXMOX_PROFILE)).unwrap();
            db.execute(
                "UPDATE init_jobs SET status=?1 WHERE id=?2",
                rusqlite::params![status, id],
            )
            .unwrap();
        }
        let html = catalog(&db, &account, Some(PROXMOX_PROFILE)).unwrap();
        assert!(html.contains("Les dernières images vérifiées sont affichées"));
        assert!(html.contains("8 Gio libres") && html.contains("6 Gio de RAM"));
        assert!(html.contains(r#"scope="rowgroup" colspan="3">Proxmox VE 8"#));
        assert!(html.contains(
            r#"data-catalog-entry="proxmox:8.4-1/amd64" data-catalog-state="unsupported""#
        ));
        assert!(html.contains(
            r#"data-catalog-entry="proxmox:9.3-1/amd64" data-catalog-state="preparing""#
        ));
        assert!(html
            .contains(r#"data-catalog-entry="proxmox:9.3-1/arm64" data-catalog-state="failed""#));
        assert!(html.contains(
            r#"value="proxmox:9.3-1/arm64" aria-label="Proxmox VE 9.3-1 · ARM 64 bits""#
        ));
        assert!(!html.contains(r#"value="proxmox:8.4-1/amd64""#));
        assert!(!html.contains(r#"value="proxmox:9.3-1/amd64""#));
    }

    #[tokio::test]
    async fn usage_page_filters_each_dependency_before_rendering() {
        let db = Connection::open_in_memory().unwrap();
        db.execute_batch(include_str!("../../../app/db/schema.sqlite.sql")).unwrap();
        db.execute_batch(r#"
            INSERT INTO os_images(id,distro,version,version_full,arch) VALUES(1,'ubuntu','noble','24.04.1','amd64');
            INSERT INTO presets(id,name,distro,version_full,admin_user_login)
                VALUES(17,'Modèle <exemple>','ubuntu','24.04.1','compte-non-affiché');
            INSERT INTO machines(id,mac,hostname,status,boot_arch,install_config_json) VALUES
                (23,'02:00:00:00:00:23','appareil <enregistré>','installed','amd64','{"distro":"ubuntu","version_full":"24.04.1"}'),
                (24,'02:00:00:00:00:24','appareil-actif','installing','amd64','{"distro":"ubuntu","version_full":"24.04.1"}'),
                (25,'02:00:00:00:00:25','appareil-après-effacement','wiping','amd64','{}'),
                (26,'02:00:00:00:00:26','appareil-autre-arch','installed','arm64','{"distro":"ubuntu","version_full":"24.04.1"}'),
                (27,'02:00:00:00:00:27','appareil-ancien-effacement','wiped','amd64','invalide');
            INSERT INTO wipes(machine_id,disks_json,wipe_mode,wipe_status,chain_install_config_json) VALUES
                (25,'[]','partial','pending','{"install_config":{"distro":"ubuntu","version_full":"24.04.1"}}'),
                (25,'[]','partial','running','{"distro":"ubuntu","version_full":"24.04.1"}'),
                (27,'[]','partial','success','{"distro":"ubuntu","version_full":"24.04.1"}');
        "#).unwrap();
        for (name, permissions, model_names, model_links, device_details) in [
            ("images", vec![], false, false, false),
            ("model-list", vec![Permission::PresetsRead], true, false, false),
            ("model-edit", vec![Permission::PresetsEdit], true, true, false),
            ("inventory", vec![Permission::DevicesRead], false, false, true),
        ] {
            let mask = permissions.into_iter().chain([Permission::ImagesRead])
                .fold(0_i64, |mask, permission| mask | (1 << permission as u8));
            db.execute(
                "INSERT INTO users(username,password_hash,permissions) VALUES(?1,'fixture',?2)",
                rusqlite::params![name, mask],
            ).unwrap();
            let account = super::super::access::account(&db, name, false).unwrap().unwrap();
            let allowed = model_names || device_details;
            let cards = managed_images(&db, 1, &account, true).unwrap();
            assert_eq!(cards.contains("/settings/images/1/usage"), allowed, "{name}");
            let reply = image_usage(&db, 1, &account).unwrap();
            let status = if allowed { StatusCode::OK } else { StatusCode::FORBIDDEN };
            assert_eq!(reply.status(), status, "{name}");
            let body = reply.into_body().collect().await.unwrap().to_bytes();
            let html = std::str::from_utf8(&body).unwrap();
            assert_eq!(html.contains("Modèle &lt;exemple&gt;"), model_names, "{name}");
            assert_eq!(html.contains("/presets/17"), model_links, "{name}");
            assert!(!html.contains("Aucun usage connu"), "{name}");
            assert_eq!(html.contains("Appareils de l’inventaire"), device_details, "{name}");
            assert_eq!(html.contains("appareil &lt;enregistré&gt;"), device_details, "{name}");
            assert_eq!(html.contains("/admin/inventaire/23"), device_details, "{name}");
            assert_eq!(html.contains("Opération en attente ou en cours"), device_details, "{name}");
            assert_eq!(html.matches("Installation prévue après effacement").count(), usize::from(device_details), "{name}");
            for hidden in ["compte-non-affiché", "appareil-autre-arch", "appareil-ancien-effacement"] {
                assert!(!html.contains(hidden), "{name}");
            }
        }
    }

    #[tokio::test]
    async fn microsoft_source_links_both_download_pages_and_warns_about_expiry() {
        let db = Connection::open_in_memory().unwrap();
        let reply = windows_media_form(&db, "windows-iso", Some(WindowsSource::Microsoft), None).unwrap();
        assert_eq!(reply.status(), StatusCode::OK);
        let body = reply.into_body().collect().await.unwrap().to_bytes();
        let html = std::str::from_utf8(&body).unwrap();
        let start = html.find(r#"<small id="windows-source-help">"#).unwrap();
        let help = &html[start..start + html[start..].find("</small>").unwrap()];
        for version in ["11", "10"] {
            assert!(help.contains(&format!(
                r#"<a href="https://www.microsoft.com/fr-fr/software-download/windows{version}" target="_blank" rel="noopener noreferrer" aria-label="Windows {version} (nouvel onglet)">Windows {version}</a>"#
            )), "{version}");
        }
        assert!(help.contains("valable 24&nbsp;heures") && help.contains("générez-en un nouveau"));
        assert!(html.contains(r#"aria-describedby="windows-source-help" autocomplete="off" spellcheck="false""#));
    }

    async fn form_html(source: WindowsSource) -> String {
        let db = Connection::open_in_memory().unwrap();
        db.execute_batch(include_str!("../../../app/db/schema.sqlite.sql")).unwrap();
        let reply = windows_media_form(&db, "windows-iso", Some(source), None).unwrap();
        let body = reply.into_body().collect().await.unwrap().to_bytes();
        String::from_utf8(body.to_vec()).unwrap()
    }

    fn input<'a>(html: &'a str, id: &str) -> &'a str {
        let start = html.find(&format!(r#"id="{id}""#)).unwrap();
        &html[start..start + html[start..].find('>').unwrap()]
    }

    #[test]
    fn legacy_windows_evaluation_page_redirects_to_the_catalogue() {
        let db = testing::database();
        let reply =
            windows_media_form(&db, "windows-iso", Some(WindowsSource::Evaluation), None).unwrap();
        assert_eq!(reply.status(), StatusCode::SEE_OTHER);
        assert_eq!(
            reply.headers()[hyper::header::LOCATION],
            windows_catalog::PANEL
        );
    }

    #[tokio::test]
    async fn pasted_links_keep_a_digest_and_point_to_the_server_evaluation_source() {
        let html = form_html(WindowsSource::Microsoft).await;
        assert!(html.contains("Lien direct de l’ISO Windows x64"));
        assert!(html.contains(r#"href="/settings/images/add#catalog-panel-windows""#));
        assert!(!input(&html, "windows-sha").contains("required"));
        assert!(input(&html, "windows-sha").contains("windows-sha-help"));
        assert!(input(&form_html(WindowsSource::Server).await, "windows-sha").contains("required"));
    }

    #[test]
    fn only_evaluation_center_links_may_omit_the_digest() {
        let request = |source: &str, sha256: &str| media::Import {
            kind: "windows-iso".into(),
            source: source.into(),
            sha256: sha256.into(),
            profile: String::new(),
            remote: source.starts_with("https://"),
            uploaded: false,
            redhat_token: None,
            proxmox_version: None,
            confirmed: false,
        };
        let microsoft = WindowsSource::Microsoft;
        let windows11 = "https://software.download.prss.microsoft.com/dbazure/Win11_25H2_French_x64.iso";
        for link in [
            "https://go.microsoft.com/fwlink/?linkid=2345733&clcid=0x40c&culture=fr-fr&country=fr",
            "https://software-static.download.prss.microsoft.com/sg/download/888969d5-f34g-4e03-ac9d-1f9786c66749/SERVER_EVAL_x64FRE_en-us.iso",
        ] {
            assert_eq!(windows_source_error(microsoft, &request(link, "")), None, "{link}");
        }
        assert!(windows_source_error(microsoft, &request(windows11, "")).unwrap().contains("Evaluation Center"));
        assert_eq!(windows_source_error(microsoft, &request(windows11, &"a".repeat(64))), None);
        assert!(windows_source_error(microsoft, &request("https://aka.ms/WinServ2025iso-frfr", ""))
            .unwrap()
            .starts_with("Le lien est invalide"));
        assert!(windows_source_error(WindowsSource::Server, &request("Windows.iso", "")).is_some());
        assert_eq!(windows_source_error(WindowsSource::Server, &request("Windows.iso", &"a".repeat(64))), None);
    }

    #[test]
    fn downloaded_details_escape_values_and_use_binary_units() {
        let mut html = String::new();
        downloaded_image_date(&mut html, Some("2026-12-03 <UTC>"));
        library_columns(&mut html, "amd64", Some(1 << 30));
        assert!(html.contains("2026-12-03 &lt;UTC&gt; UTC"));
        assert!(html.contains(">1,0 Gio</div>"));
        assert!(!html.contains("<UTC>"));
    }

    #[test]
    fn downloaded_details_do_not_invent_unavailable_measurements() {
        let mut html = String::new();
        downloaded_image_date(&mut html, Some(" "));
        assert!(html.is_empty());
        library_columns(&mut html, "amd64", Some(-1));
        assert!(html.contains(r#"<div class="image-size">—</div>"#));
        assert_eq!(format_bytes(512, 1), "512 octets");
    }
}
