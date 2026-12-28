// SPDX-License-Identifier: AGPL-3.0-only

//! Les serveurs que TWT Deploy n’a pas installés et qu’il configure par Ansible.
//!
//! Chaque opération reçoit son auteur et ne dépend d’aucune interface : la commande locale
//! (`cli`) et le point HTTPS qui reçoit une empreinte appellent les mêmes fonctions. Le worker
//! ouvre seul les connexions SSH (`app/remote_hosts.py`).

pub(crate) mod cli;
pub(crate) mod key;
mod prepare;

use crate::{ansible_hosts, instance_secrets, now, random_token, setting, web};
use rusqlite::{params, Connection, OptionalExtension, Row};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::net::IpAddr;
use subtle::ConstantTimeEq;

const PROVISION: &str = "remote:provision:";
const VERIFY: &str = "remote:verify:";
const CODE_VALIDITY: i64 = 3600;

#[derive(Debug)]
pub(crate) enum Failure {
    /// Un refus que l’appelant peut lire et corriger.
    Refused(String),
    Internal(ErrorBox),
}

impl From<&str> for Failure {
    fn from(message: &str) -> Self {
        Self::Refused(message.to_owned())
    }
}

impl From<String> for Failure {
    fn from(message: String) -> Self {
        Self::Refused(message)
    }
}

impl From<rusqlite::Error> for Failure {
    fn from(error: rusqlite::Error) -> Self {
        Self::Internal(error.into())
    }
}

impl From<std::io::Error> for Failure {
    fn from(error: std::io::Error) -> Self {
        Self::Internal(error.into())
    }
}

type ErrorBox = Box<dyn std::error::Error + Send + Sync>;
type Outcome<T> = Result<T, Failure>;

/// Ce que l’administrateur sait de l’identité du serveur.
pub(crate) enum Identity {
    /// La ligne affichée par la commande de préparation.
    Line(String),
    Fingerprint(String),
    /// Accepter la première empreinte présentée : jamais supposé, toujours demandé.
    FirstContact,
}

pub(crate) struct NewHost {
    pub(crate) name: String,
    pub(crate) address: String,
    pub(crate) port: u16,
    pub(crate) account: Option<String>,
    pub(crate) playbook: String,
    pub(crate) variables: Option<String>,
    pub(crate) group: Option<String>,
    pub(crate) identity: Option<Identity>,
}

pub(crate) struct Host {
    pub(crate) id: i64,
    pub(crate) name: String,
    address: String,
    port: u16,
    pub(crate) account: String,
    pub(crate) playbook: String,
    has_variables: bool,
    group: Option<String>,
    state: String,
    fingerprint: Option<String>,
    identity_source: Option<String>,
    identity_by: Option<String>,
    presented: Option<String>,
    checks: Option<String>,
    checked_at: Option<String>,
    created_by: String,
    created_at: String,
}

#[derive(Clone, Copy)]
pub(crate) enum Task {
    Verify,
    Provision,
}

const COLUMNS: &str = "SELECT id,name,address,port,account,playbook,variables IS NOT NULL,host_group,state,
    fingerprint,identity_source,identity_by,presented_fingerprint,checks_json,checked_at,created_by,created_at
    FROM remote_hosts";

impl Host {
    fn read(row: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            id: row.get(0)?,
            name: row.get(1)?,
            address: row.get(2)?,
            port: row.get(3)?,
            account: row.get(4)?,
            playbook: row.get(5)?,
            has_variables: row.get(6)?,
            group: row.get(7)?,
            state: row.get(8)?,
            fingerprint: row.get(9)?,
            identity_source: row.get(10)?,
            identity_by: row.get(11)?,
            presented: row.get(12)?,
            checks: row.get(13)?,
            checked_at: row.get(14)?,
            created_by: row.get(15)?,
            created_at: row.get(16)?,
        })
    }

    /// Sans la valeur des variables, qui peut contenir un secret.
    pub(crate) fn describe(&self) -> Value {
        json!({
            "id": self.id, "name": self.name, "address": self.address, "port": self.port,
            "account": self.account, "playbook": self.playbook, "variables": self.has_variables,
            "group": self.group, "state": self.state,
            "identity": {
                "fingerprint": self.fingerprint, "source": self.identity_source,
                "by": self.identity_by, "presented": self.presented,
            },
            "checks": self.checks.as_deref().and_then(|raw| serde_json::from_str::<Value>(raw).ok()),
            "checked_at": self.checked_at, "created_by": self.created_by, "created_at": self.created_at,
        })
    }

    /// Le texte que reçoit Ansible. Il peut contenir un secret : ne pas l’afficher.
    pub(crate) fn variables(&self, db: &Connection) -> rusqlite::Result<Option<String>> {
        db.query_row("SELECT variables FROM remote_hosts WHERE id=?1", [self.id], |row| row.get(0))
    }

    /// Ce qui empêche une tâche de partir : un code stable, puis la raison.
    pub(crate) fn obstacle(&self, db: &Connection, task: Task) -> rusqlite::Result<Option<(&'static str, String)>> {
        let found = |code, reason: &str| Ok(Some((code, reason.to_owned())));
        if setting(db, "ansible_enabled")? != "on" {
            return found("ansible_disabled", "Le module Ansible est désactivé.");
        }
        if self.state == "blocked" {
            return Ok(Some(("host_key_changed", format!(
                "L’empreinte du serveur a changé ({}). Vérifiez-la, puis validez-la pour débloquer le serveur.",
                self.presented.as_deref().unwrap_or("inconnue"),
            ))));
        }
        if self.busy(db)? {
            return found("server_busy", "Une tâche de ce serveur est déjà en attente ou en cours.");
        }
        match task {
            Task::Verify if self.identity_source.is_none() => {
                found("identity_unknown", "L’identité du serveur est inconnue : préparez-le, ou donnez son empreinte.")
            }
            Task::Provision if self.state != "ready" => {
                found("server_not_verified", "Le serveur n’est pas vérifié : lancez d’abord sa vérification.")
            }
            _ => Ok(None),
        }
    }

    fn require_no_obstacle(&self, db: &Connection, task: Task) -> Outcome<()> {
        match self.obstacle(db, task)? {
            Some((_, reason)) => Err(reason.into()),
            None => Ok(()),
        }
    }

    fn busy(&self, db: &Connection) -> rusqlite::Result<bool> {
        db.query_row(
            "SELECT EXISTS(SELECT 1 FROM init_jobs WHERE job_type IN (?1,?2) AND status IN ('pending','running'))",
            [format!("{PROVISION}{}", self.id), format!("{VERIFY}{}", self.id)],
            |row| row.get(0),
        )
    }
}

pub(crate) fn list(db: &Connection) -> rusqlite::Result<Vec<Host>> {
    db.prepare(&format!("{COLUMNS} ORDER BY name COLLATE NOCASE"))?
        .query_map([], Host::read)?
        .collect()
}

pub(crate) fn find(db: &Connection, name: &str) -> Outcome<Host> {
    db.query_row(&format!("{COLUMNS} WHERE name=?1"), [name], Host::read)
        .optional()?
        .ok_or_else(|| "Aucun serveur distant ne porte ce nom.".into())
}

pub(crate) fn get(db: &Connection, id: i64) -> rusqlite::Result<Option<Host>> {
    db.query_row(&format!("{COLUMNS} WHERE id=?1"), [id], Host::read).optional()
}

/// Vrai si un serveur distant ou un appareil porte déjà ce nom.
pub(crate) fn name_taken(db: &Connection, name: &str) -> rusqlite::Result<bool> {
    db.query_row(
        "SELECT EXISTS(SELECT 1 FROM remote_hosts WHERE name=?1)
             OR EXISTS(SELECT 1 FROM machines WHERE trim(hostname)=?1 COLLATE NOCASE)",
        [name],
        |row| row.get(0),
    )
}

fn record(db: &Connection, actor: &str, operation: &str, target: &str) -> rusqlite::Result<()> {
    db.execute(
        "INSERT INTO access_events(actor,operation,target) VALUES(?1,?2,?3)",
        [actor, operation, target],
    )?;
    Ok(())
}

fn valid_name(name: &str) -> bool {
    name.len() <= 63
        && name.as_bytes().first().is_some_and(u8::is_ascii_alphanumeric)
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"._-".contains(&byte))
}

/// L’adresse sous sa forme normale, ou `None`. Le serveur PXE lui-même n’est pas une cible.
fn normal_address(address: &str) -> Option<String> {
    if let Ok(ip) = address.parse::<IpAddr>() {
        let ip = ip.to_canonical();
        let usable = !ip.is_unspecified()
            && !ip.is_loopback()
            && !ip.is_multicast()
            && !matches!(ip, IpAddr::V4(ip) if ip.is_broadcast());
        return usable.then(|| ip.to_string());
    }
    let name = address.strip_suffix('.').unwrap_or(address).to_ascii_lowercase();
    let labels: Vec<_> = name.split('.').collect();
    let valid = name.len() <= 253
        && labels.iter().all(|label| {
            (1..=63).contains(&label.len())
                && !label.starts_with('-')
                && !label.ends_with('-')
                && label.bytes().all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
        })
        // « 127.1 » ou « 0x7f.1 » sont des adresses IPv4 pour la bibliothèque système, pas des noms.
        && labels.last().is_some_and(|label| !label.as_bytes()[0].is_ascii_digit())
        && labels.last() != Some(&"localhost");
    valid.then_some(name)
}

fn valid_account(account: &str) -> bool {
    account != "root"
        && account.len() <= 32
        && account
            .bytes()
            .next()
            .is_some_and(|byte| byte.is_ascii_lowercase() || byte == b'_')
        && account
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || b"_-".contains(&byte))
}

fn valid_group(group: &str) -> bool {
    group.len() <= 63
        && !matches!(group, "all" | "ungrouped")
        && group
            .bytes()
            .next()
            .is_some_and(|byte| byte.is_ascii_alphabetic() || byte == b'_')
        && group
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"_-".contains(&byte))
}

fn check_variables(text: &str) -> Outcome<()> {
    let Ok(Value::Object(fields)) = serde_json::from_str::<Value>(text) else {
        return Err("Les variables doivent former un objet JSON.".into());
    };
    if text.len() > 65536 {
        return Err("Les variables dépassent 64 Kio.".into());
    }
    if fields.keys().any(|name| name.starts_with("ansible_")) {
        return Err("Les variables ansible_… viennent de la fiche du serveur ou du dépôt : retirez-les.".into());
    }
    Ok(())
}

pub(crate) fn add(db: &Connection, host: &NewHost, actor: &str) -> Outcome<i64> {
    if !valid_name(&host.name) || ansible_hosts::names_other_hosts(db, &host.name)? {
        return Err("Nom refusé : lettres, chiffres, « . », « _ » et « - », et pas un nom que porte un groupe Ansible.".into());
    }
    let address = normal_address(&host.address)
        .ok_or("Adresse refusée : donnez une adresse IPv4, IPv6 ou un nom DNS, autre que ce serveur.")?;
    if host.port == 0 {
        return Err("Port refusé : choisissez une valeur entre 1 et 65535.".into());
    }
    let account = match &host.account {
        Some(account) => account.clone(),
        None => Some(setting(db, "ansible_target_user")?)
            .filter(|account| !account.is_empty())
            .unwrap_or_else(|| "ansible".into()),
    };
    if !valid_account(&account) {
        return Err("Compte refusé : minuscules, chiffres, « _ » et « - ». Le compte root n’est jamais utilisé.".into());
    }
    if !web::valid_playbook(&host.playbook) || host.playbook == "proxmox_ve" {
        return Err("Playbook refusé.".into());
    }
    if let Some(group) = &host.group {
        if !valid_group(group) || group.eq_ignore_ascii_case(&host.name) {
            return Err("Groupe refusé : lettres, chiffres, « _ » et « - », différent du nom du serveur.".into());
        }
    }
    let variables = host.variables.as_deref().map(str::trim).filter(|text| !text.is_empty());
    if let Some(text) = variables {
        check_variables(text)?;
    }
    if name_taken(db, &host.name)? {
        return Err("Ce nom est déjà celui d’un serveur distant ou d’un appareil.".into());
    }
    key::create_if_absent(db)?;
    db.execute(
        "INSERT INTO remote_hosts(name,address,port,account,playbook,variables,host_group,created_by)
         VALUES(?1,?2,?3,?4,?5,?6,?7,?8)",
        params![host.name, address, host.port, account, host.playbook, variables, host.group, actor],
    )?;
    let id = db.last_insert_rowid();
    record(db, actor, "remote.add", &host.name)?;
    if let Some(identity) = &host.identity {
        trust(db, &find(db, &host.name)?, identity, actor)?;
    }
    Ok(id)
}

/// Retient l’identité donnée par un administrateur. C’est aussi la seule sortie d’un blocage.
pub(crate) fn trust(db: &Connection, host: &Host, identity: &Identity, actor: &str) -> Outcome<()> {
    if host.busy(db)? {
        return Err("Une tâche de ce serveur est en attente ou en cours.".into());
    }
    let (fingerprint, source) = match identity {
        Identity::Line(line) => {
            let mut parts = line.trim().splitn(3, ' ');
            let (tag, id, key) = (parts.next(), parts.next(), parts.next());
            if tag != Some(prepare::LINE) {
                return Err("Ligne refusée : copiez entière celle qu’affiche la commande de préparation.".into());
            }
            if id != Some(host.id.to_string().as_str()) {
                return Err("Cette ligne vient de la préparation d’un autre serveur.".into());
            }
            let fingerprint = key
                .and_then(key::fingerprint)
                .ok_or("Ligne refusée : la clé d’hôte est incomplète ou illisible.")?;
            (Some(fingerprint), "pasted")
        }
        Identity::Fingerprint(value) => {
            if !key::valid_fingerprint(value) {
                return Err("Empreinte refusée : elle s’écrit « SHA256: » suivi de 43 caractères.".into());
            }
            (Some(value.clone()), "given")
        }
        Identity::FirstContact => (None, "first_contact"),
    };
    db.execute(
        "UPDATE remote_hosts SET state='unverified',fingerprint=?2,identity_source=?3,identity_by=?4,
           presented_fingerprint=NULL,code_cipher=NULL,code_expires_at=NULL,checks_json=NULL,checked_at=NULL
         WHERE id=?1",
        params![host.id, fingerprint, source, actor],
    )?;
    let target = match &fingerprint {
        Some(fingerprint) => format!("{} · {fingerprint}", host.name),
        None => format!("{} · première empreinte présentée", host.name),
    };
    record(db, actor, "remote.trust", &target)?;
    Ok(())
}

/// Un code neuf remplace le précédent : un seul est valable à la fois par serveur.
fn issue_code(db: &Connection, host: &Host, actor: &str) -> Outcome<String> {
    let code = random_token()?;
    db.execute(
        "UPDATE remote_hosts SET code_cipher=?2,code_expires_at=?3 WHERE id=?1",
        params![host.id, instance_secrets::seal(code.as_bytes())?, now() + CODE_VALIDITY],
    )?;
    record(db, actor, "remote.prepare", &host.name)?;
    Ok(code)
}

fn hex(data: &str) -> String {
    Sha256::digest(data.as_bytes())
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// Ce que le serveur calcule avec `sha256sum` : il prouve qu’il connaît le code sans l’envoyer,
/// et la preuve ne vaut que pour cette clé. Un intermédiaire ne peut ni la réutiliser pour une
/// autre clé, ni en tirer le code.
fn proof(code: &str, key: &str) -> String {
    hex(&format!("{code}:{}", hex(&format!("{code}:{key}"))))
}

#[derive(Debug, PartialEq)]
pub(crate) enum Declared {
    Accepted,
    /// Une autre empreinte était retenue, ou le serveur est bloqué : un administrateur tranche.
    Different,
    /// Serveur inconnu, code absent, expiré ou déjà utilisé, preuve fausse : même réponse.
    Refused,
}

/// L’empreinte déclarée par la commande de préparation. Le code est consommé dans la transaction.
pub(crate) fn declare(db: &Connection, id: i64, key: &str, given: &str) -> Outcome<Declared> {
    let Some(presented) = key::fingerprint(key) else {
        return Ok(Declared::Refused);
    };
    let code: Option<String> = db
        .query_row(
            "SELECT code_cipher FROM remote_hosts
             WHERE id=?1 AND code_cipher IS NOT NULL AND code_expires_at>?2",
            [id, now()],
            |row| row.get(0),
        )
        .optional()?;
    let Some(code) = code else {
        return Ok(Declared::Refused);
    };
    let code = instance_secrets::open(&code)?;
    let expected = proof(&String::from_utf8_lossy(&code), key);
    if !bool::from(expected.as_bytes().ct_eq(given.as_bytes())) {
        return Ok(Declared::Refused);
    }
    db.execute(
        "UPDATE remote_hosts SET code_cipher=NULL,code_expires_at=NULL WHERE id=?1",
        [id],
    )?;
    let host = db.query_row(&format!("{COLUMNS} WHERE id=?1"), [id], Host::read)?;
    let target = format!("{} · {presented}", host.name);
    if host.fingerprint.as_ref().is_some_and(|kept| *kept != presented) {
        db.execute(
            "UPDATE remote_hosts SET state='blocked',presented_fingerprint=?2 WHERE id=?1",
            params![id, presented],
        )?;
        record(db, "préparation du serveur", "remote.identity_changed", &target)?;
        return Ok(Declared::Different);
    }
    if host.state == "blocked" {
        return Ok(Declared::Different);
    }
    db.execute(
        "UPDATE remote_hosts SET fingerprint=?2,identity_source='declared',
           identity_by='préparation du serveur' WHERE id=?1",
        params![id, presented],
    )?;
    record(db, "préparation du serveur", "remote.identity_declared", &target)?;
    if setting(db, "ansible_enabled")? == "on" && !host.busy(db)? {
        insert_job(db, &format!("{VERIFY}{id}"), "Vérification demandée par la préparation du serveur")?;
    }
    Ok(Declared::Accepted)
}

fn insert_job(db: &Connection, kind: &str, message: &str) -> rusqlite::Result<i64> {
    db.execute(
        "INSERT INTO init_jobs(job_type,status,message) VALUES(?1,'pending',?2)",
        [kind, message],
    )?;
    Ok(db.last_insert_rowid())
}

/// Le serveur et sa tâche au journal des accès, d’où l’historique relit le demandeur.
fn job_target(host: &Host, job: impl std::fmt::Display) -> String {
    format!("{} · tâche {job}", host.name)
}

pub(crate) fn verify(db: &Connection, host: &Host, actor: &str) -> Outcome<i64> {
    host.require_no_obstacle(db, Task::Verify)?;
    let job = insert_job(
        db,
        &format!("{VERIFY}{}", host.id),
        &format!("Vérification demandée par {actor}"),
    )?;
    record(db, actor, "remote.verify", &job_target(host, job))?;
    Ok(job)
}

/// Lance ou relance : chaque demande crée sa tâche, l’historique garde les précédentes.
pub(crate) fn provision(db: &Connection, host: &Host, actor: &str) -> Outcome<i64> {
    host.require_no_obstacle(db, Task::Provision)?;
    let job = insert_job(
        db,
        &format!("{PROVISION}{}", host.id),
        &format!("Provisionnement demandé par {actor}"),
    )?;
    record(db, actor, "remote.run", &job_target(host, job))?;
    Ok(job)
}

pub(crate) fn history(db: &Connection, host: &Host) -> rusqlite::Result<Vec<Value>> {
    jobs(db, host, None)
}

/// Les cent dernières tâches du serveur, ou celle demandée.
pub(crate) fn jobs(db: &Connection, host: &Host, only: Option<i64>) -> rusqlite::Result<Vec<Value>> {
    db.prepare(
        "SELECT id,job_type,status,message,created_at,started_at,ended_at FROM init_jobs
         WHERE job_type IN (?1,?2) AND (?3 IS NULL OR id=?3) ORDER BY id DESC LIMIT 100",
    )?
    .query_map(
        params![format!("{PROVISION}{}", host.id), format!("{VERIFY}{}", host.id), only],
        |row| {
            let text = |index| row.get::<_, Option<String>>(index);
            Ok(json!({
                "id": row.get::<_, i64>(0)?, "type": text(1)?, "status": text(2)?, "message": text(3)?,
                "created_at": text(4)?, "started_at": text(5)?, "ended_at": text(6)?,
            }))
        },
    )?
    .collect()
}

/// Une tâche de l’historique qui vérifie le serveur, et ne lui applique rien.
pub(crate) fn is_verification(job: &Value) -> bool {
    job["type"].as_str().is_some_and(|kind| kind.starts_with(VERIFY))
}

/// Qui a demandé cette tâche, `None` si le journal ne le dit pas.
pub(crate) fn requester(db: &Connection, host: &Host, job: i64) -> rusqlite::Result<Option<String>> {
    db.query_row(
        "SELECT actor FROM access_events WHERE operation IN ('remote.run','remote.verify') AND target=?1",
        [job_target(host, job)],
        |row| row.get(0),
    )
    .optional()
}

/// Remplace la clé de tous les serveurs distants. Aucun ne reçoit de playbook avant d’être préparé
/// et vérifié de nouveau : la préparation pose la nouvelle clé et retire les anciennes.
pub(crate) fn renew_key(db: &Connection, actor: &str) -> Outcome<()> {
    let old = key::public(db)?;
    if old.is_empty() {
        return Err("La clé est créée à l’ajout du premier serveur distant.".into());
    }
    for host in list(db)? {
        if host.busy(db)? {
            return Err(format!("Une tâche de {} est en attente ou en cours. Recommencez quand elle est finie.", host.name).into());
        }
    }
    key::replace(db)?;
    db.execute(
        "UPDATE remote_hosts SET state=CASE state WHEN 'blocked' THEN state ELSE 'unverified' END,
           code_cipher=NULL,code_expires_at=NULL,checks_json=NULL,checked_at=NULL",
        [],
    )?;
    let fingerprint = old.rsplit_once(' ').and_then(|(key, _)| key::fingerprint(key)).unwrap_or_default();
    record(db, actor, "remote.renew_key", &format!("ancienne clé · {fingerprint}"))?;
    Ok(())
}

/// L’historique reste. La clé reste aussi sur le serveur : l’appelant donne la commande de retrait.
pub(crate) fn remove(db: &Connection, host: &Host, actor: &str) -> Outcome<()> {
    if host.busy(db)? {
        return Err("Une tâche de ce serveur est en attente ou en cours.".into());
    }
    db.execute("DELETE FROM remote_hosts WHERE id=?1", [host.id])?;
    record(db, actor, "remote.remove", &host.name)?;
    Ok(())
}

#[cfg(test)]
mod tests;
