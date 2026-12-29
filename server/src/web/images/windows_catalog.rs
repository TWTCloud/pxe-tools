// SPDX-License-Identifier: AGPL-3.0-only

use super::{catalog_rejection, invalid, ROUTE, TRANSFERS};
use crate::{
    connect, imported_media::MediaKey, iso_storage, media,
    web::{
        admin::escape,
        setup::redirect,
        ui::{
            components::{CatalogCell, CatalogSeries, CatalogState, CatalogVersion},
            page_with_back, ConsoleSection,
        },
        winpe::windows_iso_ready,
        ErrorBox, Reply,
    },
};
use hyper::StatusCode;
use rusqlite::{Connection, OpenFlags, TransactionBehavior};
use std::{collections::BTreeSet, fmt::Write, path::Path};

pub(super) const PANEL: &str = "/settings/images/add#catalog-panel-windows";
const EVALUATION_FORM: &str = "/settings/images/media?kind=windows-iso&amp;source=evaluation";
const UNAVAILABLE: &str =
    "Une version de Windows Server ne figure plus dans le catalogue d’évaluation.";
const NO_COMMON_LANGUAGE: &str = "Choisissez une langue commune aux versions sélectionnées.";

fn offered_versions() -> BTreeSet<&'static str> {
    media::SERVER_EVALUATIONS
        .iter()
        .map(|(version, _, _)| *version)
        .collect()
}

fn versions(choices: &BTreeSet<String>) -> Option<Vec<&'static str>> {
    let offered = offered_versions();
    if choices.is_empty()
        || choices
            .iter()
            .any(|version| !offered.contains(version.as_str()))
    {
        return None;
    }
    Some(
        offered
            .into_iter()
            .rev()
            .filter(|version| choices.contains(*version))
            .collect(),
    )
}

pub(super) fn series(db: &Connection, root: &Path) -> Result<Vec<CatalogSeries>, ErrorBox> {
    let jobs = media::server_evaluation_jobs(db)?;
    let mut versions = Vec::new();
    for version in offered_versions().into_iter().rev() {
        let mut preparing = false;
        let mut pending = false;
        let mut failed = false;
        let mut ready = 0;
        let mut offered = 0;
        for (language, _) in media::SERVER_EVALUATION_LANGUAGES {
            if media::server_evaluation(version, language).is_none() {
                continue;
            }
            offered += 1;
            if let Some(job) = jobs.get(&(version.to_owned(), language.to_owned())) {
                let removed = match &job.iso_sha256 {
                    Some(sha) => MediaKey::WindowsIso(sha.clone()).removed_since(db, job.id)?,
                    None => false,
                };
                let ready_language = job
                    .iso_sha256
                    .as_deref()
                    .is_some_and(|sha| windows_iso_ready(root, sha));
                ready += usize::from(ready_language);
                preparing |= job.status == "running";
                pending |= job.status == "pending";
                failed |= !ready_language && !removed && matches!(job.status.as_str(), "failed" | "success");
            }
        }
        let state = match (preparing, pending, ready, failed) {
            (true, _, _, _) => CatalogState::Preparing,
            (_, true, _, _) => CatalogState::Pending,
            (_, _, ready, _) if ready == offered => CatalogState::Downloaded,
            (_, _, 0, true) => CatalogState::Failed,
            (_, _, 0, false) => CatalogState::Available,
            _ => CatalogState::OtherLanguages,
        };
        versions.push(CatalogVersion {
            version: version.into(),
            latest: versions.is_empty(),
            archived: false,
            cells: [
                Some(CatalogCell {
                    value: format!("windows-evaluation:{version}"),
                    state,
                    detail: None,
                }),
                None,
            ],
        });
    }
    Ok(vec![CatalogSeries {
        name: Some("(évaluation)".into()),
        badge: None,
        versions,
    }])
}

pub(super) fn review(choices: &BTreeSet<String>) -> Result<Reply, ErrorBox> {
    let Some(versions) = versions(choices) else {
        return Ok(catalog_rejection(UNAVAILABLE));
    };
    form(&versions, None)
}

fn form(versions: &[&str], error: Option<&str>) -> Result<Reply, ErrorBox> {
    let mut html = format!(
        r#"<form class="panel panel--form form-stack" method="post" action="{EVALUATION_FORM}">
<input type="hidden" name="kind" value="windows-iso">
<h2>Versions sélectionnées</h2><ul>"#
    );
    for version in versions {
        html.push_str("<li>Windows Server ");
        escape(&mut html, version);
        html.push_str("</li>");
    }
    html.push_str("</ul>");
    for version in versions {
        html.push_str(r#"<input type="hidden" name="version" value=""#);
        escape(&mut html, version);
        html.push_str(r#"">"#);
    }
    if let Some(error) = error {
        html.push_str(r#"<p class="wizard-error" role="alert">"#);
        escape(&mut html, error);
        html.push_str("</p>");
    }
    html.push_str(
        r#"<div class="field"><label for="evaluation-language">Langue</label>
<select id="evaluation-language" name="language" required aria-describedby="evaluation-help">"#,
    );
    for (code, label) in media::SERVER_EVALUATION_LANGUAGES {
        if versions
            .iter()
            .all(|version| media::server_evaluation(version, code).is_some())
        {
            let selected = if code == "fr-fr" { " selected" } else { "" };
            write!(html, r#"<option value="{code}"{selected}>{label}</option>"#)?;
        }
    }
    write!(
        html,
        r#"</select>
<small id="evaluation-help">La langue s’applique à toutes les versions sélectionnées. TWT Deploy télécharge les ISO officielles de l’Evaluation Center (environ 8&nbsp;Go pour 2025, 5&nbsp;Go pour 2022), calcule leurs empreintes SHA-256 et les affiche à la fin de chaque tâche. Chaque ISO contient les éditions Standard et Datacenter, en Server Core et avec Expérience de bureau.</small></div>
<p class="record-meta" id="evaluation-licence">L’évaluation est réservée aux essais pendant 180&nbsp;jours. Activez-la en ligne dans les 10&nbsp;jours. Pour la production, <a href="{ROUTE}/media?kind=windows-iso">importez votre propre ISO</a>.</p>
<div class="form-actions"><button aria-describedby="evaluation-licence">Télécharger et préparer</button></div></form>"#
    )?;
    let mut reply = page_with_back(
        ConsoleSection::Images,
        "Préparer Windows Server",
        &html,
        (PANEL, "Catalogue Windows"),
    );
    if error.is_some() {
        *reply.status_mut() = StatusCode::UNPROCESSABLE_ENTITY;
    }
    Ok(reply)
}

fn evaluation_import(link: &str) -> media::Import {
    media::Import {
        kind: "windows-iso".into(),
        source: link.into(),
        sha256: String::new(),
        profile: String::new(),
        remote: true,
        uploaded: false,
        redhat_token: None,
        proxmox_version: None,
        confirmed: false,
    }
}

pub(super) fn queue(path: &Path, fields: &[u8]) -> Result<Reply, ErrorBox> {
    let (mut kind, mut language) = (None, None);
    let mut choices = BTreeSet::new();
    let version_limit = offered_versions().len();
    for (name, value) in form_urlencoded::parse(fields) {
        match name.as_ref() {
            "kind" if kind.is_none() => kind = Some(value),
            "language" if language.is_none() => language = Some(value),
            "version" if choices.len() < version_limit => {
                if !choices.insert(value.into_owned()) {
                    return Ok(invalid());
                }
            }
            _ => return Ok(invalid()),
        }
    }
    if kind.as_deref() != Some("windows-iso") {
        return Ok(invalid());
    }
    let Some(versions) = versions(&choices) else {
        return Ok(catalog_rejection(UNAVAILABLE));
    };
    let Some(language) = language.as_deref() else {
        return form(&versions, Some(NO_COMMON_LANGUAGE));
    };
    let mut db = connect(
        path,
        OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NOFOLLOW,
    )?;
    let last_job = match enqueue(&mut db, &versions, language)? {
        Ok(last_job) => last_job,
        Err(message) => return form(&versions, Some(message)),
    };
    let destination = last_job.filter(|_| versions.len() == 1).map_or_else(
        || TRANSFERS.to_owned(),
        |id| format!("/jobs/{id}?from=images"),
    );
    Ok(redirect(StatusCode::SEE_OTHER, destination))
}

/// Le téléchargement d’évaluation demandé par la nouvelle console : mêmes choix, mêmes refus.
pub(in crate::web) fn download(
    path: &Path,
    choices: &[String],
    language: &str,
) -> Result<Result<(), &'static str>, ErrorBox> {
    let unique: BTreeSet<String> = choices.iter().cloned().collect();
    let Some(versions) = versions(&unique).filter(|_| unique.len() == choices.len()) else {
        return Ok(Err(UNAVAILABLE));
    };
    let mut db = connect(
        path,
        OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NOFOLLOW,
    )?;
    Ok(enqueue(&mut db, &versions, language)?.map(|_| ()))
}

/// Met en file les versions choisies sans doubler une préparation en cours ni reprendre une ISO
/// prête. Rend la dernière tâche, ou le refus à montrer.
fn enqueue(
    db: &mut Connection,
    versions: &[&str],
    language: &str,
) -> Result<Result<Option<i64>, &'static str>, ErrorBox> {
    let requests = versions
        .iter()
        .map(|version| {
            media::server_evaluation(version, language)
                .map(evaluation_import)
                .filter(media::Import::valid)
        })
        .collect::<Option<Vec<_>>>();
    let Some(requests) = requests else {
        return Ok(Err(NO_COMMON_LANGUAGE));
    };

    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let current = media::server_evaluation_jobs(&tx)?;
    let root = iso_storage::http_root();
    let mut last_job = None;
    for (&version, request) in versions.iter().zip(requests) {
        if let Some(job) = current.get(&(version.to_owned(), language.to_owned())) {
            if matches!(job.status.as_str(), "pending" | "running") {
                last_job = Some(job.id);
                continue;
            }
            if job
                .iso_sha256
                .as_deref()
                .is_some_and(|sha| windows_iso_ready(&root, sha))
            {
                continue;
            }
        }
        last_job = Some(media::enqueue_in(&tx, request)?);
    }
    tx.commit()?;
    Ok(Ok(last_job))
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
    fn windows_server_review_chooses_one_language_and_requires_its_own_selection() {
        let database = testing::DatabaseFile::new(
            "INSERT INTO catalog_entries(id,distro,version_full,major,arch)
             VALUES(1,'debian','13.99',13,'amd64')",
        );
        let db = database.open();
        let account = access::account(&db, "fixture", true).unwrap().unwrap();
        let submit = |form: &[u8]| {
            images::serve(
                Route::Add,
                &Method::POST,
                &db,
                &database.0,
                1,
                Some(form),
                &account,
                None,
            )
        };
        let initial = testing::html(images::serve(
            Route::Add,
            &Method::GET,
            &db,
            &database.0,
            1,
            None,
            &account,
            None,
        ));
        assert!(initial.contains(r#"data-catalog-versions="windows""#));
        assert!(initial.contains(r#"value="windows-evaluation:2025" aria-label="Windows Server 2025 · Intel / AMD 64 bits""#));
        assert!(initial.contains(
            "Windows 10 et 11 s’ajoutent depuis un fichier ou un lien direct Microsoft."
        ));
        assert!(!initial.contains(r#"name="language""#));

        let reply = submit(b"image=windows-evaluation%3A2025&image=windows-evaluation%3A2022");
        assert_eq!(reply.status(), StatusCode::OK);
        let html = testing::html(reply);
        assert_eq!(html.matches(r#"name="language""#).count(), 1);
        assert_eq!(html.matches(r#"type="hidden" name="version""#).count(), 2);
        assert!(html.contains(r#"<option value="fr-fr" selected>Français</option>"#));
        for form in [
            &b"image=1&image=windows-evaluation%3A2025"[..],
            b"image=rhel9%3A9.9-arm64&image=windows-evaluation%3A2025",
        ] {
            let reply = submit(form);
            assert_eq!(reply.status(), StatusCode::UNPROCESSABLE_ENTITY);
            assert!(testing::html(reply).contains("séparément"));
        }
        assert!(media::server_evaluation_jobs(&db).unwrap().is_empty());
        assert_eq!(
            db.query_row("SELECT COUNT(*) FROM os_images", [], |row| row
                .get::<_, u64>(0))
                .unwrap(),
            0
        );
    }

    #[test]
    fn windows_server_batch_enqueues_the_same_language_for_every_version_once() {
        testing::master_key();
        let database = testing::DatabaseFile::new("");
        let db = database.open();
        for fields in [
            &b"kind=windows-iso&version=2025&version=2019&language=de-de"[..],
            b"kind=windows-iso&version=2025&language=pt-br",
            b"kind=windows-iso&version=2025&language=fr-fr&language=de-de",
            b"kind=windows-iso&version=2025&language=fr-fr&source=https://example.invalid/x.iso",
            b"kind=windows-wim&version=2025&language=fr-fr",
        ] {
            assert_eq!(
                queue(&database.0, fields).unwrap().status(),
                StatusCode::UNPROCESSABLE_ENTITY
            );
        }
        assert!(media::server_evaluation_jobs(&db).unwrap().is_empty());
        let fields = b"kind=windows-iso&version=2025&version=2022&language=de-de";
        let response = queue(&database.0, fields).unwrap();
        assert_eq!(response.status(), StatusCode::SEE_OTHER);
        assert_eq!(response.headers()[hyper::header::LOCATION], TRANSFERS);
        // Jobs queued by an older server still have the sealed request, but no
        // catalogue identity on the display record.
        db.execute(
            "UPDATE settings SET value=json_remove(value,'$.evaluation')
             WHERE key GLOB 'windows_media_job_*'",
            [],
        )
        .unwrap();
        let response = queue(&database.0, fields).unwrap();
        assert_eq!(response.status(), StatusCode::SEE_OTHER);
        assert_eq!(response.headers()[hyper::header::LOCATION], TRANSFERS);
        let jobs = media::server_evaluation_jobs(&db).unwrap();
        assert_eq!(jobs.len(), 2);
        for version in ["2025", "2022"] {
            let job = &jobs[&(version.to_owned(), "de-de".to_owned())];
            assert_eq!(job.status, "pending");
            let stored = crate::setting(&db, &format!("media_import_request_{}", job.id)).unwrap();
            assert!(!stored.contains("microsoft.com"));
            let request: media::Import = serde_json::from_str(&stored).unwrap();
            let source = crate::instance_secrets::open(&request.source).unwrap();
            assert_eq!(
                source.as_slice(),
                media::server_evaluation(version, "de-de")
                    .unwrap()
                    .as_bytes()
            );
        }
        let count: u32 = db
            .query_row("SELECT COUNT(*) FROM init_jobs", [], |row| row.get(0))
            .unwrap();
        assert_eq!(count, 2);
    }

    #[test]
    fn windows_server_cell_stays_selectable_for_other_languages_when_an_iso_is_ready() {
        let db = testing::database();
        let media =
            testing::WindowsMedia::new(&[(1, "ServerStandard", "Windows Server 2025 Standard")]);
        db.execute(
            "INSERT INTO init_jobs (id,job_type,status) VALUES (1,?1,'success')",
            [crate::media::JOB],
        )
        .unwrap();
        let metadata = serde_json::json!({
            "kind": "windows-iso",
            "source": "Evaluation",
            "evaluation": { "version": "2025", "language": "fr-fr", "iso_sha256": media.digest },
        });
        db.execute(
            "INSERT INTO settings (key,value) VALUES ('windows_media_job_1',?1)",
            [metadata.to_string()],
        )
        .unwrap();
        let rows = series(&db, &media.root).unwrap();
        let row = &rows[0].versions[0];
        assert!(row.cells[1].is_none());
        assert!(matches!(
            row.cells[0].as_ref().unwrap().state,
            CatalogState::OtherLanguages
        ));

        std::fs::remove_file(
            media
                .root
                .join("media/windows")
                .join(&media.digest)
                .join("boot.wim"),
        )
        .unwrap();
        let versions = series(&db, &media.root).unwrap();
        assert!(matches!(
            versions[0].versions[0].cells[0].as_ref().unwrap().state,
            CatalogState::Failed
        ));
    }
}
