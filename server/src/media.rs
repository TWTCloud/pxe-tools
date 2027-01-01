// SPDX-License-Identifier: AGPL-3.0-only

use crate::{
    catalog::proxmox::{self, Product},
    connect, instance_secrets, setting,
};
use hyper::Uri;
use rusqlite::{
    params, Connection, OpenFlags, OptionalExtension, Transaction, TransactionBehavior,
};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    error::Error,
    io::{BufRead, BufReader, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

pub const JOB: &str = "media:prepare";
pub const REDHAT_JOB: &str = "media:prepare:rhel";
pub const REDHAT_ROUTE: &str = "/settings/images/rhel";
pub const REDHAT_TOKEN_LIMIT: usize = 4096;

pub(crate) struct RhelDvd {
    pub version: &'static str,
    pub arch: &'static str,
    pub size: &'static str,
    pub sha256: &'static str,
}

impl RhelDvd {
    pub(crate) fn key(&self) -> String {
        format!("{}-{}", self.version, self.arch)
    }
}

pub(crate) const RHEL_DVD_MAJORS: [&str; 2] = ["9", "10"];

// DVD checksums and advertised sizes from Red Hat. Only DVDs with a known
// checksum are offered for download by token.
pub(crate) static RHEL_DVDS: [RhelDvd; 4] = [
    RhelDvd {
        version: "9.9",
        arch: "amd64",
        size: "15,1 Go",
        sha256: "9833bfb1888a307228cc2487912c0529d5253ffe96c79ef1a5219011e4ab067e",
    },
    RhelDvd {
        version: "9.9",
        arch: "arm64",
        size: "12,98 Go",
        sha256: "54ee36b11b18e0b419856af603cff66880e500b4b804645c74cee62ac7cf66ed",
    },
    RhelDvd {
        version: "9.8",
        arch: "amd64",
        size: "14,47 Go",
        sha256: "c0dd53b73406b85b40d6168d1748e605d71361b2992d282c408b7d7d2e1d2c80",
    },
    RhelDvd {
        version: "9.8",
        arch: "arm64",
        size: "12,39 Go",
        sha256: "1da7c7f9b30f2587d44f8ef6b34b2a27f2f0571bf09da6046195a74df275fa92",
    },
];

pub(crate) fn rhel_dvd(key: &str) -> Option<&'static RhelDvd> {
    let (version, arch) = key.split_once('-')?;
    RHEL_DVDS
        .iter()
        .find(|dvd| dvd.version == version && dvd.arch == arch)
}

// Shared by imported RHEL DVDs of both majors to preserve existing media URLs.
pub const RHEL_PREFIX: &str = "/pxe/rhel9/";
const WINDOWS_ISO_HOSTS: &[&str] = &[
    "software.download.prss.microsoft.com",
    "software-static.download.prss.microsoft.com",
];
type ErrorBox = Box<dyn Error + Send + Sync>;

#[derive(Serialize, Deserialize)]
pub struct Import {
    pub kind: String,
    pub source: String,
    pub sha256: String,
    pub profile: String,
    pub remote: bool,
    #[serde(default)]
    pub uploaded: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub redhat_token: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub proxmox_version: Option<String>,
    /// The person vouched for a typed RHEL digest. Requests saved by earlier versions did not ask.
    #[serde(default)]
    pub confirmed: bool,
}

pub fn windows_kind(value: &str) -> bool {
    matches!(
        value,
        "windows-iso" | "windows-wim" | "windows-esd" | "winpe"
    )
}

#[derive(Serialize, Deserialize)]
pub(crate) struct WindowsJob {
    pub(crate) kind: String,
    pub(crate) source: WindowsSource,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) transfer: Option<TransferProgress>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    evaluation: Option<ServerEvaluation>,
}

#[derive(Serialize, Deserialize)]
struct ServerEvaluation {
    version: String,
    language: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    iso_sha256: Option<String>,
}

pub(crate) struct ServerEvaluationJob {
    pub(crate) id: i64,
    pub(crate) status: String,
    pub(crate) iso_sha256: Option<String>,
}

const LEGACY_EVALUATION_REQUEST_LIMIT: usize = 4096;

#[derive(Clone, Copy, Deserialize, Serialize)]
pub(crate) struct TransferProgress {
    pub(crate) received: u64,
    pub(crate) total: Option<u64>,
}

impl TransferProgress {
    fn parse(value: &str) -> Option<Self> {
        let (received, total) = value.split_once(':')?;
        let received = received.parse::<u64>().ok()?;
        let total = if total.is_empty() { None } else { Some(total.parse::<u64>().ok()?) };
        (received <= 64 * 1024_u64.pow(3) && total.is_none_or(|size| {
            size > 0 && received <= size && size <= 64 * 1024_u64.pow(3)
        })).then_some(Self { received, total })
    }

    pub(crate) fn percent(self) -> Option<u64> {
        self.total.filter(|&total| total > 0 && self.received <= total)
            .map(|total| ((u128::from(self.received) * 100) / u128::from(total)) as u64)
    }
}

enum PreparationUpdate<'a> {
    Phase(u8, &'a str),
    Transfer(TransferProgress),
}

#[derive(Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
pub(crate) enum WindowsSource {
    Computer,
    Microsoft,
    Evaluation,
    Server,
}

impl WindowsSource {
    pub(crate) fn code(self) -> &'static str {
        match self {
            Self::Computer => "computer",
            Self::Microsoft => "microsoft",
            Self::Evaluation => "evaluation",
            Self::Server => "server",
        }
    }

    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Computer => "Depuis cet ordinateur",
            Self::Microsoft => "Depuis un lien HTTPS",
            Self::Evaluation => "Windows Server (évaluation)",
            Self::Server => "Fichier sur le serveur PXE",
        }
    }

    pub(crate) fn remote(self) -> bool {
        matches!(self, Self::Microsoft | Self::Evaluation)
    }
}

pub(crate) const SERVER_EVALUATION_LANGUAGES: [(&str, &str); 8] = [
    ("fr-fr", "Français"),
    ("en-us", "Anglais (États-Unis)"),
    ("de-de", "Allemand"),
    ("es-es", "Espagnol"),
    ("it-it", "Italien"),
    ("ja-jp", "Japonais"),
    ("ru-ru", "Russe"),
    ("zh-cn", "Chinois (simplifié)"),
];

// ISO links of the Microsoft Evaluation Center pages, checked on 2026-12-18:
// each one redirects to …SERVER_EVAL_x64FRE_<language>.iso. 2025 has one link
// per language; 2022 one link whose query names the language.
pub(crate) const SERVER_EVALUATIONS: [(&str, &str, &str); 16] = [
    ("2025", "fr-fr", "https://go.microsoft.com/fwlink/?linkid=2345733&clcid=0x409&culture=en-us&country=us"),
    ("2025", "en-us", "https://go.microsoft.com/fwlink/?linkid=2345730&clcid=0x409&culture=en-us&country=us"),
    ("2025", "de-de", "https://go.microsoft.com/fwlink/?linkid=2345827&clcid=0x409&culture=en-us&country=us"),
    ("2025", "es-es", "https://go.microsoft.com/fwlink/?linkid=2345734&clcid=0x409&culture=en-us&country=us"),
    ("2025", "it-it", "https://go.microsoft.com/fwlink/?linkid=2345927&clcid=0x409&culture=en-us&country=us"),
    ("2025", "ja-jp", "https://go.microsoft.com/fwlink/?linkid=2345828&clcid=0x409&culture=en-us&country=us"),
    ("2025", "ru-ru", "https://go.microsoft.com/fwlink/?linkid=2345829&clcid=0x409&culture=en-us&country=us"),
    ("2025", "zh-cn", "https://go.microsoft.com/fwlink/?linkid=2345732&clcid=0x409&culture=en-us&country=us"),
    ("2022", "fr-fr", "https://go.microsoft.com/fwlink/p/?LinkID=2195280&clcid=0x40c&culture=fr-fr&country=FR"),
    ("2022", "en-us", "https://go.microsoft.com/fwlink/p/?LinkID=2195280&clcid=0x409&culture=en-us&country=US"),
    ("2022", "de-de", "https://go.microsoft.com/fwlink/p/?LinkID=2195280&clcid=0x407&culture=de-de&country=DE"),
    ("2022", "es-es", "https://go.microsoft.com/fwlink/p/?LinkID=2195280&clcid=0x40a&culture=es-es&country=ES"),
    ("2022", "it-it", "https://go.microsoft.com/fwlink/p/?LinkID=2195280&clcid=0x410&culture=it-it&country=IT"),
    ("2022", "ja-jp", "https://go.microsoft.com/fwlink/p/?LinkID=2195280&clcid=0x411&culture=ja-jp&country=JP"),
    ("2022", "ru-ru", "https://go.microsoft.com/fwlink/p/?LinkID=2195280&clcid=0x419&culture=ru-ru&country=RU"),
    ("2022", "zh-cn", "https://go.microsoft.com/fwlink/p/?LinkID=2195280&clcid=0x804&culture=zh-cn&country=CN"),
];

pub(crate) fn server_evaluation(version: &str, language: &str) -> Option<&'static str> {
    SERVER_EVALUATIONS
        .iter()
        .find(|(entry_version, entry_language, _)| *entry_version == version && *entry_language == language)
        .map(|(_, _, link)| *link)
}

impl ServerEvaluation {
    fn from_request(request: &Import) -> Option<Self> {
        if request.kind != "windows-iso" || !request.remote || !request.sha256.is_empty() {
            return None;
        }
        Self::from_link(&request.source)
    }

    fn from_saved_request(raw: &str) -> Option<Self> {
        if raw.len() > LEGACY_EVALUATION_REQUEST_LIMIT {
            return None;
        }
        let request: Import = serde_json::from_str(raw).ok()?;
        if request.kind != "windows-iso" || !request.remote || !request.sha256.is_empty() {
            return None;
        }
        let source = instance_secrets::open(&request.source).ok()?;
        Self::from_link(std::str::from_utf8(&source).ok()?)
    }

    fn from_link(source: &str) -> Option<Self> {
        let (version, language, _) = SERVER_EVALUATIONS
            .into_iter()
            .find(|(_, _, link)| *link == source)?;
        Some(Self {
            version: version.into(),
            language: language.into(),
            iso_sha256: None,
        })
    }
}

impl WindowsJob {
    fn from_request(request: &Import) -> Option<Self> {
        windows_kind(&request.kind).then(|| Self {
            kind: request.kind.clone(),
            source: if request.uploaded {
                WindowsSource::Computer
            } else if request.remote && request.sha256.is_empty() {
                WindowsSource::Evaluation
            } else if request.remote {
                WindowsSource::Microsoft
            } else {
                WindowsSource::Server
            },
            transfer: None,
            evaluation: ServerEvaluation::from_request(request),
        })
    }

    fn needs_evaluation_identity(&self) -> bool {
        self.kind == "windows-iso"
            && self.source == WindowsSource::Evaluation
            && self.evaluation.is_none()
    }

    pub(crate) fn load(db: &Connection, id: i64) -> rusqlite::Result<Option<Self>> {
        let display = setting(db, &format!("windows_media_job_{id}"))?;
        if let Ok(job) = serde_json::from_str::<Self>(&display) {
            return Ok(windows_kind(&job.kind).then_some(job));
        }
        let old_request = setting(db, &request_key(id))?;
        Ok(serde_json::from_str::<Import>(&old_request).ok().as_ref().and_then(Self::from_request))
    }

    fn store(&self, db: &Connection, id: i64) -> Result<(), ErrorBox> {
        db.execute(
            "INSERT INTO settings(key,value) VALUES(?1,?2)
             ON CONFLICT(key) DO UPDATE SET value=excluded.value",
            params![format!("windows_media_job_{id}"), serde_json::to_string(self)?],
        )?;
        Ok(())
    }

    pub(crate) fn title(&self) -> &'static str {
        match self.kind.as_str() {
            "winpe" => "Archive WinPE",
            "windows-wim" => "Image Windows install.wim",
            "windows-esd" => "Image Windows install.esd",
            _ => "ISO Windows",
        }
    }
}

pub fn upload_dir(database: &Path) -> PathBuf {
    database.with_file_name("media-uploads")
}

pub fn digest(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
}

pub fn profile_id(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 40
        && value
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

pub fn download_hosts() -> Vec<String> {
    std::env::var("PXE_MEDIA_DOWNLOAD_HOSTS")
        .unwrap_or_default()
        .split(',')
        .map(|host| host.trim().to_ascii_lowercase())
        .filter(|host| !host.is_empty())
        .collect()
}

fn allowed_url(kind: &str, value: &str) -> bool {
    if value.len() > 4096 || value.contains(['#', '\\']) {
        return false;
    }
    let Ok(uri) = value.parse::<Uri>() else {
        return false;
    };
    let Some(authority) = uri.authority() else {
        return false;
    };
    let hostname = authority.host().to_ascii_lowercase();
    let official_windows = kind == "windows-iso"
        && (WINDOWS_ISO_HOSTS.contains(&hostname.as_str())
            && uri.path().strip_prefix("/dbazure/").is_some_and(iso_file_name)
            || evaluation_center(&hostname, &uri));
    uri.scheme_str() == Some("https")
        && !authority.as_str().contains('@')
        && authority.port_u16().is_none_or(|port| port == 443)
        && (official_windows || download_hosts().contains(&hostname))
}

fn iso_file_name(name: &str) -> bool {
    name.to_ascii_lowercase().ends_with(".iso")
        && name.bytes().all(|byte| byte.is_ascii_alphanumeric() || b"._-".contains(&byte))
}

// Evaluation Center links: the go.microsoft.com redirect copied from the page, or
// the file it leads to. The worker checks each redirect again.
fn evaluation_center(hostname: &str, uri: &Uri) -> bool {
    if hostname == "go.microsoft.com" {
        return matches!(uri.path(), "/fwlink" | "/fwlink/" | "/fwlink/p" | "/fwlink/p/")
            && fwlink_query(uri.query().unwrap_or_default());
    }
    WINDOWS_ISO_HOSTS.contains(&hostname)
        && ["/dbazure/", "/sg/download/"].iter().any(|prefix| {
            uri.path()
                .strip_prefix(prefix)
                .and_then(|rest| rest.split_once('/'))
                .is_some_and(|(id, name)| {
                    (1..=64).contains(&id.len())
                        && id.bytes().all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
                        && iso_file_name(name)
                })
        })
}

fn fwlink_query(query: &str) -> bool {
    let mut seen = Vec::new();
    for pair in query.split('&') {
        let Some((key, value)) = pair.split_once('=') else {
            return false;
        };
        let key = key.to_ascii_lowercase();
        let letters = |length: usize, value: &str| value.len() == length && value.bytes().all(|byte| byte.is_ascii_alphabetic());
        let valid = match key.as_str() {
            "linkid" => (1..=10).contains(&value.len()) && value.bytes().all(|byte| byte.is_ascii_digit()),
            "clcid" => value.get(..2).is_some_and(|prefix| prefix.eq_ignore_ascii_case("0x"))
                && (3..=6).contains(&value.len())
                && value.bytes().skip(2).all(|byte| byte.is_ascii_hexdigit()),
            "culture" => value.split_once('-').is_some_and(|(language, region)| letters(2, language) && letters(2, region)),
            "country" => letters(2, value),
            _ => false,
        };
        if !valid || seen.contains(&key) {
            return false;
        }
        seen.push(key);
    }
    seen.iter().any(|key| key == "linkid")
}

pub(crate) fn windows_link(value: &str) -> bool {
    allowed_url("windows-iso", value)
}

pub(crate) fn evaluation_link(value: &str) -> bool {
    windows_link(value)
        && value.parse::<Uri>().is_ok_and(|uri| {
            uri.authority()
                .is_some_and(|authority| evaluation_center(&authority.host().to_ascii_lowercase(), &uri))
        })
}

impl Import {
    pub fn valid(&self) -> bool {
        if self.uploaded
            && (self.remote
                || self.redhat_token.is_some()
                || !windows_kind(&self.kind)
                || !self.source.strip_prefix("upload-").is_some_and(|suffix| {
                    suffix.len() == 32
                        && suffix
                            .bytes()
                            .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
                }))
        {
            return false;
        }
        if let Some(product) = Product::from_family(&self.kind) {
            let mut parts = self.profile.split(':');
            let version = self.proxmox_version.as_deref().unwrap_or(proxmox::LEGACY_VERSION);
            return !self.remote
                && self.redhat_token.is_none()
                && product.supports(version, &self.source)
                && digest(&self.sha256)
                && parts
                    .next()
                    .is_some_and(|ip| ip.parse::<std::net::Ipv4Addr>().is_ok())
                && parts
                    .next()
                    .is_some_and(|port| port.parse::<u16>().is_ok_and(|port| port > 0))
                && parts.next().is_some_and(digest)
                && parts.next().is_none();
        }
        if self.proxmox_version.is_some() {
            return false;
        }
        if let Some(token) = &self.redhat_token {
            return self.kind == "rhel9"
                && !self.remote
                && self.source.is_empty()
                && self.profile.is_empty()
                && digest(&self.sha256)
                && (1..=REDHAT_TOKEN_LIMIT).contains(&token.len())
                && token
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"._~-".contains(&b));
        }
        // Microsoft publishes no digest for Evaluation Center ISOs; the worker computes it.
        // For RHEL, the worker compares it with those published by Red Hat.
        let computed_digest = self.sha256.is_empty()
            && (self.kind == "rhel9"
                || self.kind == "windows-iso" && self.remote && evaluation_link(&self.source));
        if self.kind == "sles" && (self.remote || !self.confirmed) {
            return false;
        }
        let vouched = self.kind != "rhel9"
            || self.confirmed
            || computed_digest
            || RHEL_DVDS.iter().any(|dvd| dvd.sha256 == self.sha256);
        matches!(
            self.kind.as_str(),
            "sles" | "rhel9" | "windows-iso" | "windows-wim" | "windows-esd" | "winpe"
        ) && (digest(&self.sha256) || computed_digest)
            && vouched
            && (if self.kind == "winpe" {
                profile_id(&self.profile)
            } else {
                self.profile.is_empty()
            })
            && (if self.remote {
                allowed_url(&self.kind, &self.source)
            } else {
                self.source.len() <= 200
                    && self
                        .source
                        .as_bytes()
                        .first()
                        .is_some_and(u8::is_ascii_alphanumeric)
                    && self
                        .source
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
            })
    }
}

fn request_key(id: i64) -> String {
    format!("media_import_request_{id}")
}

fn rhel_dvd_job_key(id: i64) -> String {
    format!("rhel_dvd_job_{id}")
}

fn store_rhel_dvd_job(db: &Connection, id: i64, request: &Import) -> rusqlite::Result<()> {
    if request.kind == "rhel9" && RHEL_DVDS.iter().any(|dvd| dvd.sha256 == request.sha256) {
        db.execute(
            "INSERT INTO settings(key,value) VALUES(?1,?2) ON CONFLICT(key) DO NOTHING",
            params![rhel_dvd_job_key(id), request.sha256],
        )?;
    }
    Ok(())
}

pub fn enqueue(db: &mut Connection, request: Import) -> Result<i64, ErrorBox> {
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let id = enqueue_in(&tx, request)?;
    tx.commit()?;
    Ok(id)
}

pub(crate) fn enqueue_in(tx: &Transaction<'_>, mut request: Import) -> Result<i64, ErrorBox> {
    let display = WindowsJob::from_request(&request);
    let job = if let Some(token) = &mut request.redhat_token {
        *token = instance_secrets::seal(token.as_bytes())?;
        REDHAT_JOB
    } else {
        if request.remote {
            request.source = instance_secrets::seal(request.source.as_bytes())?;
        }
        JOB
    };
    tx.execute(
        "INSERT INTO init_jobs(job_type,status,message,log)
         VALUES(?1,'pending','Préparation du média PXE demandée',
                strftime('%H:%M:%S','now') || ' UTC · Tâche ajoutée à la file' || char(10))",
        [job],
    )?;
    let id = tx.last_insert_rowid();
    tx.execute(
        "INSERT INTO settings(key,value) VALUES(?1,?2)",
        params![request_key(id), serde_json::to_string(&request)?],
    )?;
    store_rhel_dvd_job(tx, id, &request)?;
    if let Some(display) = display {
        display.store(tx, id)?;
    }
    Ok(id)
}

pub(crate) fn proxmox_job_states(
    db: &Connection,
    product: Product,
) -> rusqlite::Result<HashMap<(String, String), String>> {
    let mut statement = db.prepare(
        "WITH media_jobs AS (
            SELECT j.id, j.status, CASE WHEN json_valid(s.value) THEN s.value END AS request
            FROM init_jobs j JOIN settings s ON s.key = 'media_import_request_' || j.id
            WHERE j.job_type = ?1 AND j.status IN ('pending', 'running', 'failed')
         )
         SELECT COALESCE(json_extract(request, '$.proxmox_version'), ?2),
                json_extract(request, '$.source'), status
         FROM media_jobs
         WHERE json_extract(request, '$.kind') = ?3
           AND json_extract(request, '$.source') IN ('amd64', 'arm64')
           AND COALESCE(json_type(request, '$.proxmox_version'), 'null') IN ('text', 'null')
         ORDER BY status IN ('pending', 'running') DESC, id DESC",
    )?;
    let mut jobs = statement.query(params![JOB, proxmox::LEGACY_VERSION, product.family()])?;
    let mut states = HashMap::new();
    while let Some(job) = jobs.next()? {
        let version: String = job.get(0)?;
        let arch: String = job.get(1)?;
        if product.supports(&version, &arch) {
            states.entry((version, arch)).or_insert(job.get(2)?);
        }
    }
    Ok(states)
}

pub(crate) fn rhel_job_states(db: &Connection) -> rusqlite::Result<HashMap<String, (i64, String)>> {
    let mut statement = db.prepare(
        "WITH media_jobs AS (
            SELECT j.id, j.status, dvd.value AS sha256,
                   CASE WHEN json_valid(r.value) THEN r.value END AS request
            FROM init_jobs j
            LEFT JOIN settings dvd ON dvd.key = 'rhel_dvd_job_' || j.id
            LEFT JOIN settings r ON r.key = 'media_import_request_' || j.id
            WHERE j.job_type IN (?1, ?2) AND j.status IN ('pending', 'running', 'failed', 'success')
         )
         SELECT id, status, COALESCE(sha256, CASE WHEN json_extract(request, '$.kind') = 'rhel9'
           AND json_type(request, '$.sha256') = 'text' THEN json_extract(request, '$.sha256') END)
         FROM media_jobs
         ORDER BY status IN ('pending', 'running') DESC, id DESC",
    )?;
    let mut rows = statement.query(params![REDHAT_JOB, JOB])?;
    let mut states = HashMap::new();
    while let Some(row) = rows.next()? {
        let sha256: Option<String> = row.get(2)?;
        if let Some(sha256) = sha256.filter(|sha| RHEL_DVDS.iter().any(|dvd| dvd.sha256 == *sha)) {
            states.entry(sha256).or_insert((row.get(0)?, row.get(1)?));
        }
    }
    Ok(states)
}

pub(crate) fn server_evaluation_jobs(
    db: &Connection,
) -> rusqlite::Result<HashMap<(String, String), ServerEvaluationJob>> {
    let mut statement = db.prepare(
        "SELECT j.id, j.status, s.value
         FROM init_jobs j JOIN settings s ON s.key = 'windows_media_job_' || j.id
         WHERE j.job_type = ?1 AND j.status IN ('pending', 'running', 'failed', 'success')
         ORDER BY j.status IN ('pending', 'running') DESC, j.id DESC",
    )?;
    let mut rows = statement.query([JOB])?;
    let mut jobs = HashMap::new();
    while let Some(row) = rows.next()? {
        let id = row.get(0)?;
        let status: String = row.get(1)?;
        let display: String = row.get(2)?;
        let Ok(mut display) = serde_json::from_str::<WindowsJob>(&display) else {
            continue;
        };
        if matches!(status.as_str(), "pending" | "running") && display.needs_evaluation_identity() {
            // Before catalogue metadata, only the sealed request identified the selected ISO.
            let raw: Option<String> = db
                .query_row(
                    "SELECT value FROM settings WHERE key=?1 AND length(CAST(value AS BLOB))<=?2",
                    params![request_key(id), LEGACY_EVALUATION_REQUEST_LIMIT as i64],
                    |row| row.get(0),
                )
                .optional()?;
            display.evaluation = raw
                .as_deref()
                .and_then(ServerEvaluation::from_saved_request);
        }
        let Some(evaluation) = display.evaluation.filter(|evaluation| {
            display.kind == "windows-iso"
                && server_evaluation(&evaluation.version, &evaluation.language).is_some()
        }) else {
            continue;
        };
        let iso_sha256 = evaluation
            .iso_sha256
            .filter(|value| status == "success" && digest(value));
        let job = jobs
            .entry((evaluation.version, evaluation.language))
            .or_insert(ServerEvaluationJob {
                id,
                status,
                iso_sha256: None,
            });
        if job.iso_sha256.is_none() {
            job.iso_sha256 = iso_sha256;
        }
    }
    Ok(jobs)
}

struct PreparationOutput {
    summary: String,
    evaluation: Option<ServerEvaluation>,
}

pub fn run(database: &Path, id: i64, scripts: &Path) -> Result<(), ErrorBox> {
    if id <= 0 || !database.is_absolute() || !scripts.is_absolute() {
        return Err("Invalid media worker paths".into());
    }
    let mut db = connect(
        database,
        OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NOFOLLOW,
    )?;
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let key = request_key(id);
    let job = tx
        .query_row(
            "UPDATE init_jobs SET status='running',progress_percent=5,started_at=CURRENT_TIMESTAMP,
         updated_at=CURRENT_TIMESTAMP,message='Vérification de la source du média',
         log=COALESCE(log,'') || strftime('%H:%M:%S','now') || ' UTC · Vérification de la source du média' || char(10)
         WHERE id=?1 AND job_type IN (?2,?3) AND status='pending' RETURNING job_type",
            params![id, JOB, REDHAT_JOB],
            |row| row.get::<_, String>(0),
        )
        .optional()?;
    let Some(job) = job else {
        return Ok(());
    };
    let redhat = job == REDHAT_JOB;
    let request = setting(&tx, &key)?;
    let configured = crate::iso_storage::configured(&tx)?;
    let mut display = if redhat { None } else { WindowsJob::load(&tx, id)? };
    if let Some(display) = display.as_mut() {
        let recovered = if display.needs_evaluation_identity() {
            display.evaluation = ServerEvaluation::from_saved_request(&request);
            display.evaluation.is_some()
        } else {
            false
        };
        if display.transfer.take().is_some() || recovered {
            display.store(&tx, id)?;
        }
    }
    if redhat {
        // Older pending jobs may have no catalogue metadata until the worker claims them.
        if let Ok(saved_request) = serde_json::from_str::<Import>(&request) {
            store_rhel_dvd_job(&tx, id, &saved_request)?;
        }
        // A new request is required if the job fails or the worker is interrupted.
        tx.execute("DELETE FROM settings WHERE key=?1", [&key])?;
    }
    tx.commit()?;
    let result = match crate::iso_storage::validate(&configured) {
        Ok(storage) => prepare(
            scripts,
            &request,
            redhat,
            storage,
            &upload_dir(database),
            |update| match update {
                PreparationUpdate::Phase(percent, message) => {
                    let _ = db.execute(
                        "UPDATE init_jobs SET progress_percent=?2,message=?3,updated_at=CURRENT_TIMESTAMP,
                         log=COALESCE(log,'') || CASE WHEN message IS NOT ?3 THEN
                             strftime('%H:%M:%S','now') || ' UTC · ' || ?3 || char(10) ELSE '' END
                         WHERE id=?1 AND status='running' AND progress_percent<?2",
                        params![id, percent, message],
                    );
                }
                PreparationUpdate::Transfer(transfer) => {
                    if let Some(display) = display.as_mut() {
                        display.transfer = Some(transfer);
                        let _ = display.store(&db, id);
                        let _ = db.execute(
                            "UPDATE init_jobs SET updated_at=CURRENT_TIMESTAMP WHERE id=?1 AND status='running'",
                            [id],
                        );
                    }
                }
            },
        ),
        Err(_) => Err("Le répertoire de stockage des ISO est indisponible.".to_owned()),
    };
    let (state, message, evaluation) = match result {
        Ok(output) => ("success", output.summary, output.evaluation),
        Err(message) => ("failed", message, None),
    };
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let completed = tx.execute(
        "UPDATE init_jobs SET status=?2,message=?3,
         progress_percent=CASE WHEN ?2='failed' THEN progress_percent ELSE 100 END,
         ended_at=CURRENT_TIMESTAMP,updated_at=CURRENT_TIMESTAMP,
         log=COALESCE(log,'') || strftime('%H:%M:%S','now') || ' UTC · ' ||
             CASE WHEN ?2='failed' THEN 'Échec · ' ELSE 'Terminé · ' END || ?3 || char(10)
         WHERE id=?1 AND status='running'",
        params![id, state, message],
    )?;
    if completed == 1 && state == "success" && !redhat {
        if let (Some(display), Some(evaluation)) = (display.as_mut(), evaluation) {
            display.evaluation = Some(evaluation);
            display.store(&tx, id)?;
        }
        tx.execute("DELETE FROM settings WHERE key=?1", [&key])?;
    }
    tx.commit()?;
    Ok(())
}

fn prepare(
    scripts: &Path,
    raw: &str,
    redhat: bool,
    storage: Option<&Path>,
    uploads: &Path,
    progress: impl FnMut(PreparationUpdate<'_>),
) -> Result<PreparationOutput, String> {
    let invalid = || "Source média indisponible ou non autorisée.".to_owned();
    let mut request: Import = serde_json::from_str(raw).map_err(|_| invalid())?;
    if redhat != request.redhat_token.is_some() {
        return Err(invalid());
    }
    if let Some(token) = &mut request.redhat_token {
        let plaintext = instance_secrets::open(token).map_err(|_| invalid())?;
        *token = std::str::from_utf8(&plaintext)
            .map_err(|_| invalid())?
            .to_owned();
    }
    if request.remote {
        let source = instance_secrets::open(&request.source).map_err(|_| invalid())?;
        request.source = std::str::from_utf8(&source)
            .map_err(|_| invalid())?
            .to_owned();
    }
    if !request.valid() {
        return Err(invalid());
    }
    let failure = || "Impossible de préparer le média PXE.".to_owned();
    let encoded = zeroize::Zeroizing::new(serde_json::to_vec(&request).map_err(|_| failure())?);
    let mut command = Command::new("/usr/bin/python3");
    command
        .arg(scripts.join("prepare-pxe-media.py"))
        .env_remove(crate::iso_storage::ENV)
        .env_remove("PXE_MEDIA_UPLOAD_DIR");
    if request.uploaded {
        command.env("PXE_MEDIA_UPLOAD_DIR", uploads);
    }
    if let Some(storage) = storage {
        command.env(crate::iso_storage::ENV, storage);
    }
    let mut child = command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| failure())?;
    // The worker never passes signed URLs or credentials through argv or the job log.
    let accepted = child
        .stdin
        .take()
        .is_some_and(|mut pipe| pipe.write_all(&encoded).is_ok());
    let reader = BufReader::new(child.stdout.take().expect("piped media output"));
    let output = preparation_output(reader, &request, redhat, progress);
    let status = child.wait().map_err(|_| failure())?;
    let summary = output.summary.trim();
    if !accepted
        || summary.is_empty()
        || summary.len() > 512
        || summary.chars().any(char::is_control)
    {
        return Err(failure());
    }
    if status.success() {
        Ok(PreparationOutput {
            summary: summary.into(),
            evaluation: output.evaluation,
        })
    } else {
        Err(summary.into())
    }
}

fn preparation_output(
    reader: impl BufRead,
    request: &Import,
    redhat: bool,
    mut progress: impl FnMut(PreparationUpdate<'_>),
) -> PreparationOutput {
    let mut summary = String::new();
    let mut evaluation = ServerEvaluation::from_request(request);
    let mut prepared_iso = Ok(None);
    for line in reader.lines() {
        let Ok(line) = line else { break };
        if let Some(value) = line.strip_prefix("windows-iso:") {
            prepared_iso = match prepared_iso {
                Ok(None) if evaluation.is_some() && digest(value) => Ok(Some(value.to_owned())),
                _ => Err(()),
            };
            continue;
        }
        if let Some(transfer) = line.strip_prefix("transfer:") {
            if request.kind == "windows-iso" && request.remote {
                if let Some(transfer) = TransferProgress::parse(transfer) {
                    progress(PreparationUpdate::Transfer(transfer));
                }
            }
            continue;
        }
        if let Some(pct) = line
            .strip_prefix("progress:")
            .and_then(|value| value.parse().ok())
        {
            let message = match request.kind.as_str() {
                "proxmox" => proxmox_progress(pct, Product::Ve),
                "proxmox-backup" => proxmox_progress(pct, Product::Backup),
                kind if windows_kind(kind) => windows_progress(kind, pct),
                "rhel9" if redhat => redhat_progress(pct),
                "sles" => Some("Vérification et préparation de l’ISO Agama"),
                _ => None,
            };
            if let Some(message) = message {
                progress(PreparationUpdate::Phase(pct, message));
                continue;
            }
        }
        summary = line;
    }
    if let Some(evaluation) = evaluation.as_mut() {
        evaluation.iso_sha256 = prepared_iso.ok().flatten();
    }
    PreparationOutput {
        summary,
        evaluation,
    }
}

fn redhat_progress(percent: u8) -> Option<&'static str> {
    Some(match percent {
        10 => "Connexion à Red Hat",
        15..=80 => "Téléchargement du DVD depuis Red Hat",
        85 => "Vérification de l’empreinte SHA-256 du DVD",
        95 => "Extraction des fichiers de démarrage et des dépôts RHEL",
        _ => return None,
    })
}

fn proxmox_progress(percent: u8, product: Product) -> Option<&'static str> {
    Some(match percent {
        15..=80 if product == Product::Backup => "Téléchargement de l’ISO Proxmox Backup Server",
        15..=80 => "Téléchargement de l’ISO Proxmox VE",
        85 => "Vérification de l’empreinte SHA-256 de l’ISO",
        88 if product == Product::Backup => "Téléchargement et vérification de l’assistant Proxmox",
        88 => "Téléchargement et vérification de l’assistant Proxmox VE",
        90 => "Préparation de l’ISO et des fichiers de démarrage PXE",
        95 => "Enregistrement du média dans le stockage PXE",
        _ => return None,
    })
}

fn windows_progress(kind: &str, percent: u8) -> Option<&'static str> {
    Some(match percent {
        15..=80 => "Téléchargement de l’ISO Windows",
        85 => "Vérification de l’empreinte SHA-256",
        90 if kind == "windows-iso" => "Extraction de l’image d’installation",
        90 => "Préparation du média Windows",
        95 => "Préparation de WinPE et lecture des éditions Windows",
        98 => "Vérification des fichiers de démarrage réseau",
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn evaluation_worker_output_associates_only_one_valid_identifier() {
        let link = server_evaluation("2025", "fr-fr").unwrap();
        let request = import("windows-iso", link, "");
        let sha256 = "a".repeat(64);
        let marker = format!("windows-iso:{sha256}\n");
        for (identifiers, expected) in [
            (marker.clone(), Some(sha256.as_str())),
            (format!("{marker}{marker}"), None),
            (format!("windows-iso:bad\n{marker}"), None),
            (String::new(), None),
        ] {
            let stdout = format!("progress:98\n{identifiers}Média prêt\n");
            let output = preparation_output(stdout.as_bytes(), &request, false, |_| {});
            let evaluation = output.evaluation.unwrap();
            assert_eq!(output.summary, "Média prêt");
            assert_eq!(evaluation.version, "2025");
            assert_eq!(evaluation.language, "fr-fr");
            assert_eq!(evaluation.iso_sha256.as_deref(), expected);
        }
        let arbitrary = import("windows-iso", EVALUATION_LINKS[0], "");
        let stdout = format!("{marker}Média prêt\n");
        let output = preparation_output(stdout.as_bytes(), &arbitrary, false, |_| {});
        assert!(output.evaluation.is_none());
    }

    #[test]
    fn evaluation_jobs_keep_active_state_and_ready_digest_per_language() {
        let db = Connection::open_in_memory().unwrap();
        db.execute_batch(include_str!("../../app/db/schema.sqlite.sql"))
            .unwrap();
        let sha256 = "b".repeat(64);
        for (status, language, iso_sha256) in [
            ("success", "fr-fr", Some(sha256.clone())),
            ("running", "fr-fr", None),
            ("failed", "fr-fr", Some("c".repeat(64))),
            ("failed", "de-de", None),
        ] {
            let link = server_evaluation("2025", language).unwrap();
            let mut display = WindowsJob::from_request(&import("windows-iso", link, "")).unwrap();
            display.evaluation.as_mut().unwrap().iso_sha256 = iso_sha256;
            let id = db
                .query_row(
                    "INSERT INTO init_jobs(job_type,status) VALUES(?1,?2) RETURNING id",
                    params![JOB, status],
                    |row| row.get(0),
                )
                .unwrap();
            display.store(&db, id).unwrap();
        }
        let jobs = server_evaluation_jobs(&db).unwrap();
        assert_eq!(jobs.len(), 2);
        let french = &jobs[&("2025".into(), "fr-fr".into())];
        assert_eq!(french.id, 2);
        assert_eq!(french.status, "running");
        assert_eq!(french.iso_sha256.as_deref(), Some(sha256.as_str()));
        let german = &jobs[&("2025".into(), "de-de".into())];
        assert_eq!(german.status, "failed");
        assert!(german.iso_sha256.is_none());
    }

    #[test]
    fn rhel_jobs_keep_the_dvd_after_request_removal_and_find_older_jobs() {
        let mut db = Connection::open_in_memory().unwrap();
        db.execute_batch(include_str!("../../app/db/schema.sqlite.sql"))
            .unwrap();
        let dvd = rhel_dvd("9.9-amd64").unwrap();
        let mut request = import("rhel9", "rhel-dvd.iso", dvd.sha256);
        request.remote = false;
        let active = enqueue(&mut db, request).unwrap();
        assert_eq!(setting(&db, &rhel_dvd_job_key(active)).unwrap(), dvd.sha256);
        db.execute("DELETE FROM settings WHERE key=?1", [request_key(active)])
            .unwrap();
        db.execute(
            "UPDATE init_jobs SET status='running' WHERE id=?1",
            [active],
        )
        .unwrap();

        let other = rhel_dvd("9.9-arm64").unwrap();
        let legacy_job = |status, request: String| {
            db.execute(
                "INSERT INTO init_jobs(job_type,status) VALUES(?1,?2)",
                params![REDHAT_JOB, status],
            )
            .unwrap();
            let id = db.last_insert_rowid();
            db.execute(
                "INSERT INTO settings(key,value) VALUES(?1,?2)",
                params![request_key(id), request],
            )
            .unwrap();
            id
        };
        let legacy_request =
            |sha256| serde_json::json!({"kind":"rhel9", "sha256":sha256}).to_string();
        legacy_job("failed", legacy_request(dvd.sha256));
        let queued = legacy_job("pending", legacy_request(other.sha256));
        legacy_job("failed", "{invalid JSON".into());
        assert_eq!(
            rhel_job_states(&db).unwrap(),
            HashMap::from([
                (dvd.sha256.into(), (active, "running".into())),
                (other.sha256.into(), (queued, "pending".into())),
            ]),
        );
    }

    #[test]
    fn proxmox_jobs_prefer_active_requests_and_decode_legacy_versions() {
        let db = Connection::open_in_memory().unwrap();
        db.execute_batch(include_str!("../../app/db/schema.sqlite.sql"))
            .unwrap();
        for (status, request) in [
            (
                "running",
                r#"{"kind":"proxmox","source":"amd64","proxmox_version":"9.3-1"}"#,
            ),
            (
                "failed",
                r#"{"kind":"proxmox","source":"amd64","proxmox_version":"9.3-1"}"#,
            ),
            ("failed", r#"{"kind":"proxmox","source":"arm64"}"#),
            (
                "pending",
                r#"{"kind":"proxmox","source":"arm64","proxmox_version":42}"#,
            ),
            ("pending", "{invalid JSON"),
        ] {
            let id: i64 = db
                .query_row(
                    "INSERT INTO init_jobs(job_type,status) VALUES(?1,?2) RETURNING id",
                    params![JOB, status],
                    |row| row.get(0),
                )
                .unwrap();
            db.execute(
                "INSERT INTO settings(key,value) VALUES(?1,?2)",
                params![request_key(id), request],
            )
            .unwrap();
        }
        assert_eq!(
            proxmox_job_states(&db, Product::Ve).unwrap(),
            HashMap::from([
                (("9.3-1".into(), "amd64".into()), "running".into()),
                (
                    (proxmox::LEGACY_VERSION.into(), "arm64".into()),
                    "failed".into()
                ),
            ]),
        );
    }

    const EVALUATION_LINKS: [&str; 4] = [
        "https://go.microsoft.com/fwlink/?linkid=2345733&clcid=0x40c&culture=fr-fr&country=fr",
        "https://go.microsoft.com/fwlink/p/?LinkID=2195280&clcid=0x409&culture=en-us&country=US",
        "https://software-static.download.prss.microsoft.com/dbazure/998969d5-f34g-4e03-ac9d-1f9786c66749/26100.32230.260111-0550.lt_release_svc_refresh_SERVER_EVAL_x64FRE_fr-fr.iso",
        "https://software-static.download.prss.microsoft.com/sg/download/888969d5-f34g-4e03-ac9d-1f9786c66749/SERVER_EVAL_x64FRE_en-us.iso",
    ];
    const WINDOWS11_LINK: &str = "https://software.download.prss.microsoft.com/dbazure/Win11_25H2_French_x64.iso?t=fixture";

    fn import(kind: &str, source: &str, sha256: &str) -> Import {
        Import {
            kind: kind.into(),
            source: source.into(),
            sha256: sha256.into(),
            profile: String::new(),
            remote: true,
            uploaded: false,
            redhat_token: None,
            proxmox_version: None,
            confirmed: false,
        }
    }

    #[test]
    fn evaluation_center_links_need_no_published_digest() {
        for link in EVALUATION_LINKS {
            assert!(evaluation_link(link), "{link}");
            assert!(import("windows-iso", link, "").valid(), "{link}");
            assert!(import("windows-iso", link, &"a".repeat(64)).valid(), "{link}");
            assert!(!import("windows-wim", link, "").valid(), "{link}");
        }
        assert!(!evaluation_link(WINDOWS11_LINK));
        assert!(!import("windows-iso", WINDOWS11_LINK, "").valid());
        assert!(import("windows-iso", WINDOWS11_LINK, &"a".repeat(64)).valid());
    }

    #[test]
    fn only_an_imported_rhel_dvd_may_omit_its_checksum() {
        let request = |kind: &str, token: Option<&str>| Import {
            remote: false,
            redhat_token: token.map(Into::into),
            ..import(kind, if token.is_some() { "" } else { "rhel.iso" }, "")
        };
        assert!(request("rhel9", None).valid());
        assert!(!request("rhel9", Some("token-fictif")).valid());
        assert!(!request("windows-wim", None).valid());
    }

    #[test]
    fn a_typed_rhel_checksum_saved_without_confirmation_is_refused_by_the_worker() {
        let saved = |sha256: &str, confirmed: &str| {
            let request = format!(
                r#"{{"kind":"rhel9","source":"rhel.iso","sha256":"{sha256}","profile":"","remote":false{confirmed}}}"#
            );
            serde_json::from_str::<Import>(&request).unwrap().valid()
        };
        let typed = "a".repeat(64);
        assert!(!saved(&typed, ""));
        assert!(!saved(&typed, r#","confirmed":false"#));
        assert!(saved(&typed, r#","confirmed":true"#));
        assert!(saved(RHEL_DVDS[0].sha256, ""));
    }

    #[test]
    fn server_evaluation_catalogue_offers_each_version_in_each_language() {
        let mut links = std::collections::HashSet::new();
        for version in ["2025", "2022"] {
            for (language, _) in SERVER_EVALUATION_LANGUAGES {
                let link = server_evaluation(version, language).unwrap_or_else(|| panic!("{version} {language}"));
                assert!(link.starts_with("https://go.microsoft.com/fwlink/") && evaluation_link(link), "{link}");
                assert!(import("windows-iso", link, "").valid(), "{link}");
                if version == "2022" {
                    assert!(link.contains(&format!("culture={language}&")), "{link}");
                }
                assert!(links.insert(link), "{link}");
            }
        }
        assert_eq!(SERVER_EVALUATIONS.len(), links.len());
        assert_eq!(server_evaluation("2019", "fr-fr"), None);
        assert_eq!(server_evaluation("2025", "pt-br"), None);
    }

    #[test]
    fn evaluation_downloads_are_shown_as_such_in_the_job() {
        let job = |sha256: &str| WindowsJob::from_request(&import("windows-iso", EVALUATION_LINKS[0], sha256)).unwrap();
        assert!(job("").source == WindowsSource::Evaluation && job("").source.remote());
        assert!(job(&"a".repeat(64)).source == WindowsSource::Microsoft);
    }

    #[test]
    fn unknown_evaluation_center_shapes_are_refused() {
        for link in [
            "https://go.microsoft.com/fwlink/?linkid=2345733&next=https://example.invalid/",
            "https://go.microsoft.com/fwlink/?linkid=2345733&linkid=1",
            "https://go.microsoft.com/fwlink/?clcid=0x40c",
            "https://go.microsoft.com/fwlink/?linkid=abc",
            "https://go.microsoft.com/other/?linkid=2345733",
            "https://aka.ms/WinServ2025iso-frfr",
            "https://software-static.download.prss.microsoft.com/sg/download/id/sub/Windows.iso",
            "https://software-static.download.prss.microsoft.com/dbazure/id/Windows.iso.exe",
            "https://example.invalid/fwlink/?linkid=2345733",
            "http://go.microsoft.com/fwlink/?linkid=2345733",
        ] {
            assert!(!evaluation_link(link), "{link}");
            assert!(!import("windows-iso", link, &"a".repeat(64)).valid(), "{link}");
        }
    }
}
