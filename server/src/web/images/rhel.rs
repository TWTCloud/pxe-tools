// SPDX-License-Identifier: AGPL-3.0-only

use super::{catalog_rejection, invalid, REDHAT_ROUTE, TRANSFERS};
use crate::{
    connect,
    imported_media::{self, MediaKey},
    iso_storage,
    media::{self, RhelDvd},
    web::{
        admin::escape,
        linux_boot::rhel_catalog_ready,
        setup::redirect,
        ui::{
            components::{architecture, CatalogCell, CatalogSeries, CatalogState, CatalogVersion},
            page_with_back, ConsoleSection,
        },
        ErrorBox, Reply,
    },
};
use hyper::StatusCode;
use rusqlite::{Connection, OpenFlags, TransactionBehavior};
use std::{collections::BTreeSet, fmt::Write, path::Path};

pub(super) const PANEL: &str = "/settings/images/add#catalog-panel-rhel9";
const UNAVAILABLE: &str = "Choisissez un DVD de la liste du catalogue RHEL.";

pub(super) fn series(db: &Connection) -> Result<Vec<CatalogSeries>, ErrorBox> {
    let root = iso_storage::http_root();
    let jobs = media::rhel_job_states(db)?;
    let removing = imported_media::removing(db)?;
    let mut versions = Vec::<CatalogVersion>::new();
    for dvd in &media::RHEL_DVDS {
        if versions.last().is_none_or(|row| row.version != dvd.version) {
            versions.push(CatalogVersion {
                version: dvd.version.into(),
                latest: versions.is_empty(),
                archived: false,
                cells: [None, None],
            });
        }
        let key = MediaKey::Rhel(dvd.sha256.into());
        let job = match jobs.get(dvd.sha256) {
            Some((job, status)) if !key.removed_since(db, *job)? => Some(status.as_str()),
            _ => None,
        };
        let state = match job {
            Some("pending") => CatalogState::Pending,
            Some("running") => CatalogState::Preparing,
            _ if removing.contains(&key) => CatalogState::Deleting,
            _ if rhel_catalog_ready(&root, dvd) => CatalogState::Downloaded,
            Some("failed" | "success") => CatalogState::Failed,
            _ => CatalogState::Available,
        };
        let column = usize::from(dvd.arch == "arm64");
        versions.last_mut().expect("DVD version").cells[column] = Some(CatalogCell {
            value: format!("rhel9:{}", dvd.key()),
            state,
            detail: Some(dvd.size),
        });
    }
    Ok(vec![CatalogSeries {
        name: Some("9".into()),
        badge: None,
        versions,
    }])
}

fn dvd_label(dvd: &RhelDvd) -> String {
    format!("RHEL {} · {}", dvd.version, architecture(dvd.arch))
}

pub(super) fn review(db: &Connection, choices: &BTreeSet<String>) -> Result<Reply, ErrorBox> {
    let Some(dvds) = selection(choices) else {
        return Ok(catalog_rejection(
            "Un DVD RHEL de la sélection ne figure plus dans le catalogue.",
        ));
    };
    form(db, &dvds, None)
}

fn selection(keys: &BTreeSet<String>) -> Option<Vec<&'static RhelDvd>> {
    if keys.is_empty() || keys.iter().any(|key| media::rhel_dvd(key).is_none()) {
        return None;
    }
    Some(
        media::RHEL_DVDS
            .iter()
            .filter(|dvd| keys.contains(&dvd.key()))
            .collect(),
    )
}

fn form(db: &Connection, dvds: &[&RhelDvd], error: Option<&str>) -> Result<Reply, ErrorBox> {
    let mut html = String::from(
        r#"<div class="panel-stack"><section class="panel panel--form">
<h2>DVD sélectionnés</h2><ul>"#,
    );
    for dvd in dvds {
        html.push_str("<li>");
        escape(&mut html, &format!("{} · {}", dvd_label(dvd), dvd.size));
        html.push_str("</li>");
    }
    html.push_str("</ul>");
    if let Some(error) = error {
        html.push_str(r#"<p class="wizard-error" role="alert">"#);
        escape(&mut html, error);
        html.push_str("</p>");
    }
    write!(
        html,
        r#"</section><section class="panel panel--form">
<h2>Télécharger depuis Red Hat</h2>
<form class="form-stack" method="post" action="{REDHAT_ROUTE}">
<p>TWT Deploy vérifie le DVD et prépare les fichiers de démarrage réseau. Prévoyez de l’espace pour le DVD et les fichiers extraits.</p>
<details><summary>Où obtenir le jeton Red Hat&nbsp;?</summary>
<ol>
<li>Connectez-vous au <a href="https://access.redhat.com/downloads/content/rhel/">portail Red Hat</a> avec un compte autorisé à télécharger RHEL.</li>
<li>Ouvrez la <a href="https://access.redhat.com/management/api">page des jetons API Red Hat</a> et sélectionnez <strong>Generate Token</strong>.</li>
<li>Copiez le jeton généré dans le champ ci-dessous. Le jeton reste chiffré sur le serveur jusqu’au démarrage de la tâche.</li>
</ol>
<p>Si le portail ne permet pas de générer le jeton, demandez à votre administrateur Red Hat l’autorisation de consulter et renouveler les abonnements.</p>
</details>"#
    )?;
    for dvd in dvds {
        write!(
            html,
            r#"<input type="hidden" name="image" value="{}">"#,
            dvd.key()
        )?;
    }
    write!(
        html,
        r#"<div class="field"><label for="rhel-token">Jeton API Red Hat</label>
<input type="password" id="rhel-token" name="token" maxlength="{}" autocomplete="off" spellcheck="false" required></div>
<div class="form-actions"><button>Télécharger et préparer</button></div>
</form></section><section class="panel panel--form">
<h2>Importer un DVD déjà téléchargé</h2>
<p id="rhel-import-help">Indiquez un lien HTTPS autorisé ou placez le DVD dans le dossier privé <code>"#,
        media::REDHAT_TOKEN_LIMIT,
    )?;
    escape(
        &mut html,
        &iso_storage::inbox(&iso_storage::configured(db)?).to_string_lossy(),
    );
    html.push_str(
        "</code> et saisissez son nom. TWT Deploy vérifie l’empreinte officielle du DVD.</p>",
    );
    for dvd in dvds {
        let key = dvd.key();
        write!(
            html,
            r#"<details data-rhel-import="{key}"><summary>Importer "#
        )?;
        escape(&mut html, &dvd_label(dvd));
        write!(
            html,
            r#"</summary>
<form method="post" action="{REDHAT_ROUTE}" class="form-stack">
<input type="hidden" name="image" value="{key}">
<div class="field"><label for="rhel-source-{key}">Source du DVD</label>
<input id="rhel-source-{key}" name="source" maxlength="4096" aria-describedby="rhel-import-help" required></div>
<div class="form-actions"><button>Importer et préparer le DVD</button></div></form></details>"#
        )?;
    }
    html.push_str("</section></div>");
    let mut reply = page_with_back(
        ConsoleSection::Images,
        "Préparer les DVD RHEL",
        &html,
        (PANEL, "Catalogue RHEL"),
    );
    if error.is_some() {
        *reply.status_mut() = StatusCode::UNPROCESSABLE_ENTITY;
    }
    Ok(reply)
}

pub(super) fn queue(path: &Path, fields: &[u8]) -> Result<Reply, ErrorBox> {
    let mut choices = BTreeSet::new();
    let mut token = None;
    let mut source = None;
    for (name, value) in form_urlencoded::parse(fields) {
        match name.as_ref() {
            "image" if choices.len() < media::RHEL_DVDS.len() => {
                if !choices.insert(value.into_owned()) {
                    return Ok(invalid());
                }
            }
            "token" if token.is_none() => token = Some(value.trim().to_owned()),
            "source" if source.is_none() => source = Some(value.trim().to_owned()),
            _ => return Ok(invalid()),
        }
    }
    let Some(dvds) = selection(&choices) else {
        return Ok(catalog_rejection(UNAVAILABLE));
    };
    let mut db = connect(
        path,
        OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NOFOLLOW,
    )?;
    let last_job = match enqueue(&mut db, &dvds, token, source)? {
        Ok(last_job) => last_job,
        Err(message) => return form(&db, &dvds, Some(message)),
    };
    let destination = last_job
        .filter(|_| dvds.len() == 1)
        .map_or_else(|| TRANSFERS.to_owned(), |id| format!("/jobs/{id}"));
    Ok(redirect(StatusCode::SEE_OTHER, destination))
}

/// Le téléchargement avec un jeton, demandé par la nouvelle console : mêmes choix, mêmes refus.
pub(in crate::web) fn download(
    path: &Path,
    images: &[String],
    token: &str,
) -> Result<Result<(), &'static str>, ErrorBox> {
    let choices: BTreeSet<String> = images.iter().cloned().collect();
    let Some(dvds) = selection(&choices).filter(|_| choices.len() == images.len()) else {
        return Ok(Err(UNAVAILABLE));
    };
    let mut db = connect(
        path,
        OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NOFOLLOW,
    )?;
    Ok(enqueue(&mut db, &dvds, Some(token.trim().to_owned()), None)?.map(|_| ()))
}

/// Met en file les DVD choisis sans doubler une préparation en cours. Rend la dernière tâche, ou
/// le refus à montrer.
fn enqueue(
    db: &mut Connection,
    dvds: &[&RhelDvd],
    token: Option<String>,
    source: Option<String>,
) -> Result<Result<Option<i64>, &'static str>, ErrorBox> {
    if !matches!((&token, &source), (Some(_), None) | (None, Some(_))) {
        return Ok(Err("Choisissez le téléchargement Red Hat ou l’import d’un DVD."));
    }
    if source.is_some() && dvds.len() != 1 {
        return Ok(Err("Indiquez une source pour un seul DVD à la fois."));
    }
    let source = source.unwrap_or_default();
    let requests = dvds
        .iter()
        .map(|dvd| media::Import {
            kind: "rhel9".into(),
            source: source.clone(),
            sha256: dvd.sha256.into(),
            profile: String::new(),
            remote: source.starts_with("https://"),
            redhat_token: token.clone(),
            uploaded: false,
            proxmox_version: None,
            confirmed: false,
        })
        .collect::<Vec<_>>();
    if requests.iter().any(|request| !request.valid()) {
        return Ok(Err(if token.is_some() {
            "Collez le jeton complet généré dans le portail Red Hat."
        } else {
            "Saisissez le nom du DVD dans le dossier d’import ou un lien HTTPS autorisé."
        }));
    }
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let jobs = media::rhel_job_states(&tx)?;
    let root = iso_storage::http_root();
    let mut last_job = None;
    for (dvd, request) in dvds.iter().zip(requests) {
        if let Some((id, _)) = jobs
            .get(dvd.sha256)
            .filter(|(_, status)| matches!(status.as_str(), "pending" | "running"))
        {
            last_job = Some(*id);
        } else if !rhel_catalog_ready(&root, dvd) {
            last_job = Some(media::enqueue_in(&tx, request)?);
        }
    }
    tx.commit()?;
    Ok(Ok(last_job))
}

pub(super) fn import_form(
    html: &mut String,
    rejected: Option<(&media::Import, &str)>,
) -> std::fmt::Result {
    html.push_str(
        r#"<form class="panel panel--form form-stack" method="post" action="/settings/images/media?kind=rhel9">
<h2>DVD RHEL 9 hors catalogue</h2>"#,
    );
    let (source, sha256) = rejected.map_or(("", ""), |(request, _)| {
        (request.source.as_str(), request.sha256.as_str())
    });
    if let Some((_, error)) = rejected {
        html.push_str(r#"<p class="wizard-error" role="alert">"#);
        escape(html, error);
        html.push_str("</p>");
    }
    html.push_str(
        r#"<input type="hidden" name="kind" value="rhel9">
<div class="field"><label for="media-source">Source du DVD</label>
<input id="media-source" name="source" maxlength="4096" aria-describedby="media-source-help" required value=""#,
    );
    escape(html, source);
    let open = if sha256.is_empty() { "" } else { " open" };
    write!(
        html,
        r#""><small id="media-source-help">Nom du fichier sur le serveur ou URL HTTPS autorisée. TWT Deploy compare le DVD aux empreintes publiées par Red Hat avant de signer son noyau.</small></div>
<details{open}><summary>Saisir l’empreinte d’une version que Red Hat ne publie plus</summary>
<div class="field"><label for="media-sha">Empreinte SHA-256</label>
<input id="media-sha" name="sha256" pattern="[A-Fa-f0-9]{{64}}" maxlength="64" spellcheck="false" aria-describedby="media-sha-help" value=""#
    )?;
    escape(html, sha256);
    html.push_str(
        r#""><small id="media-sha-help">Copiez-la depuis le <a href="https://access.redhat.com/downloads/content/rhel/">portail Red Hat</a>, jamais depuis le site qui a fourni le fichier.</small></div>
<label class="check-label"><input type="checkbox" name="confirm" value="yes"> <span>Cette empreinte vient du site de Red Hat. TWT Deploy signera ce DVD avec la clé Secure Boot du serveur.</span></label></details>
<div class="form-actions"><button>Préparer le DVD</button></div></form>"#,
    );
    Ok(())
}

pub(super) fn import_error(request: &media::Import) -> Option<&'static str> {
    if !request.sha256.is_empty() && !media::digest(&request.sha256) {
        Some("L’empreinte SHA-256 doit comporter 64 caractères hexadécimaux.")
    } else if !request.sha256.is_empty() && !request.confirmed {
        Some("Confirmez que l’empreinte saisie vient du site de Red Hat, ou videz ce champ.")
    } else if !request.valid() {
        Some("Saisissez le nom du DVD dans le dossier d’import ou un lien HTTPS autorisé.")
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::web::{
        access,
        images::{self, Route},
        testing,
    };
    use hyper::Method;

    #[test]
    fn rhel_catalogue_requests_credentials_only_after_a_valid_selection() {
        let database = testing::DatabaseFile::new(
            "INSERT INTO catalog_entries(id,distro,version_full,major,arch)
             VALUES(1,'debian','13.99',13,'amd64')",
        );
        let db = database.open();
        let account = access::account(&db, "fixture", true).unwrap().unwrap();
        let catalog = |method: &Method, form| {
            images::serve(
                Route::Add,
                method,
                &db,
                &database.0,
                1,
                form,
                &account,
                None,
            )
        };
        let initial = testing::html(catalog(&Method::GET, None));
        assert!(initial.contains(r#"data-catalog-versions="rhel9""#));
        assert!(initial.contains(r#"value="rhel9:9.9-arm64" aria-label="Red Hat Enterprise Linux 9.9 · ARM 64 bits · 12,98 Go""#));
        assert!(!initial.contains(r#"name="token""#));

        let review = catalog(
            &Method::POST,
            Some(b"image=rhel9%3A9.9-amd64&image=rhel9%3A9.9-arm64"),
        );
        assert_eq!(review.status(), StatusCode::OK);
        let review = testing::html(review);
        assert!(review.contains(r#"name="token""#));
        for key in ["9.9-amd64", "9.9-arm64"] {
            assert!(review.contains(&format!(
                r#"<input type="hidden" name="image" value="{key}">"#
            )));
            assert!(review.contains(&format!(r#"<details data-rhel-import="{key}">"#)));
        }

        let mixed = catalog(&Method::POST, Some(b"image=1&image=rhel9%3A9.9-amd64"));
        assert_eq!(mixed.status(), StatusCode::UNPROCESSABLE_ENTITY);
        assert!(testing::html(mixed).contains("Sélectionnez les DVD RHEL séparément"));
        let pending: u32 = db
            .query_row(
                "SELECT (SELECT COUNT(*) FROM init_jobs) + (SELECT COUNT(*) FROM os_images)",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(pending, 0);
    }

    #[test]
    fn a_typed_checksum_needs_a_confirmation_before_the_dvd_is_signed() {
        let database = testing::DatabaseFile::new("");
        let db = database.open();
        let account = access::account(&db, "fixture", true).unwrap().unwrap();
        let import = |method: &Method, form: Option<&[u8]>| {
            images::serve(
                Route::Media(Some("rhel9"), None),
                method,
                &db,
                &database.0,
                1,
                form,
                &account,
                None,
            )
        };
        let page = testing::html(import(&Method::GET, None));
        assert!(page.contains(r#"<input type="checkbox" name="confirm" value="yes">"#));
        assert!(page.contains("<details><summary>Saisir l’empreinte"));

        let digest = "a".repeat(64);
        for (fields, refusal) in [
            (format!("&sha256={digest}"), "Confirmez que l’empreinte"),
            (
                format!("&sha256={digest}&confirm=no"),
                "Confirmez que l’empreinte",
            ),
            (
                "&sha256=abc&confirm=yes".into(),
                "64 caractères hexadécimaux",
            ),
        ] {
            let form = format!("kind=rhel9&source=rhel-9.5.iso{fields}");
            let reply = import(&Method::POST, Some(form.as_bytes()));
            assert_eq!(reply.status(), StatusCode::UNPROCESSABLE_ENTITY, "{fields}");
            let page = testing::html(reply);
            assert!(page.contains(refusal), "{fields}: {page}");
            assert!(page.contains(r#"value="rhel-9.5.iso""#) && page.contains("<details open>"));
        }
        let reply = import(&Method::POST, Some(b"kind=rhel9&source=../rhel.iso"));
        assert_eq!(reply.status(), StatusCode::UNPROCESSABLE_ENTITY);

        for (id, sha256) in [(1, ""), (2, digest.as_str())] {
            let form = format!("kind=rhel9&source=rhel-9.5.iso&sha256={sha256}&confirm=yes");
            let reply = import(&Method::POST, Some(form.as_bytes()));
            assert_eq!(reply.status(), StatusCode::SEE_OTHER);
            assert_eq!(
                reply.headers()[hyper::header::LOCATION],
                format!("/jobs/{id}")
            );
            let stored = crate::setting(&db, &format!("media_import_request_{id}")).unwrap();
            let request: media::Import = serde_json::from_str(&stored).unwrap();
            assert_eq!(request.sha256, sha256);
        }
    }

    #[test]
    fn redhat_batch_uses_sealed_tokens_and_does_not_duplicate_active_jobs() {
        testing::master_key();
        let database = testing::DatabaseFile::new("");
        let db = database.open();
        let response = queue(
            &database.0,
            b"image=9.9-amd64&image=9.9-ppc64&token=token-fictif",
        )
        .unwrap();
        assert_eq!(response.status(), StatusCode::UNPROCESSABLE_ENTITY);
        assert!(media::rhel_job_states(&db).unwrap().is_empty());
        for _ in 0..2 {
            let response = queue(
                &database.0,
                b"image=9.9-amd64&image=9.9-arm64&token=token-fictif",
            )
            .unwrap();
            assert_eq!(response.status(), StatusCode::SEE_OTHER);
            assert_eq!(response.headers()[hyper::header::LOCATION], TRANSFERS);
        }
        let jobs = media::rhel_job_states(&db).unwrap();
        assert_eq!(jobs.len(), 2);
        for dvd in &media::RHEL_DVDS[..2] {
            let (id, status) = jobs.get(dvd.sha256).unwrap();
            assert_eq!(status, "pending");
            let stored = crate::setting(&db, &format!("media_import_request_{id}")).unwrap();
            assert!(!stored.contains("token-fictif"));
            let request: media::Import = serde_json::from_str(&stored).unwrap();
            assert_eq!(request.sha256, dvd.sha256);
            assert!(request.redhat_token.is_some());
        }
        let count: u32 = db
            .query_row("SELECT COUNT(*) FROM init_jobs", [], |row| row.get(0))
            .unwrap();
        assert_eq!(count, 2);
    }

    #[test]
    fn selected_rhel_import_uses_the_dvd_checksum_from_the_catalogue() {
        let database = testing::DatabaseFile::new("");
        let reply = queue(&database.0, b"image=9.8-arm64&source=rhel-fixture.iso").unwrap();
        assert_eq!(reply.status(), StatusCode::SEE_OTHER);
        let db = database.open();
        let dvd = media::rhel_dvd("9.8-arm64").unwrap();
        let states = media::rhel_job_states(&db).unwrap();
        let (id, status) = &states[dvd.sha256];
        assert_eq!(status, "pending");
        let request: media::Import = serde_json::from_str(
            &crate::setting(&db, &format!("media_import_request_{id}")).unwrap(),
        )
        .unwrap();
        assert_eq!(request.source, "rhel-fixture.iso");
        assert_eq!(request.sha256, dvd.sha256);
        assert!(request.redhat_token.is_none());
    }
}
