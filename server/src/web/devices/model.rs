// SPDX-License-Identifier: LGPL-3.0-only

//! « Enregistrer comme modèle » : les réglages de la dernière installation, sans aucun secret.

use super::{escape, inventory, page, plain, redirect, Device, Draft, ErrorBox, Refusal, Reply};
use crate::web::{preset_ansible::Choices, presets, ui::ConsoleSection};
use crate::{connect, migrations, preset_import, pxe};
use hyper::StatusCode;
use rusqlite::{params, Connection, OpenFlags, OptionalExtension, Transaction, TransactionBehavior};
use serde_json::{json, Map, Value};
use std::{collections::HashMap, fmt::Write, path::Path};

const TITLE: &str = "Enregistrer comme modèle";
pub(super) const NOTHING: &str = "Aucune installation Debian de cet appareil à enregistrer.";
const NAME: &str = "name";
const KEYS: &str = "admin_user_pubkeys";

// Seul un plan de l’installateur Debian se rejoue depuis un modèle.
pub(super) fn reusable(config: &Value) -> bool {
    let filled = |key: &str| config[key].as_str().is_some_and(|value| !value.is_empty());
    config["distro"] == "debian"
        && matches!(config["variant"].as_str(), None | Some("debian"))
        && config["linux_deployment"].is_null()
        && matches!(config["partition_mode"].as_str(), Some("default" | "custom"))
        && filled("codename")
        && filled("admin_user_login")
}

// Ce que le modèle reprendra de la dernière installation.
pub(super) struct Proposal {
    pub(super) series: String,
    pub(super) layout: String,
    pub(super) account: String,
    pub(super) network: String,
    pub(super) playbook: Option<String>,
    // L’installation en avait un, qui n’est plus dans le profil validé.
    pub(super) playbook_dropped: bool,
    pub(super) settings: bool,
    pub(super) keys: String,
}

// `None` : aucune installation Debian à enregistrer.
pub(super) fn proposal(
    db: &Connection,
    id: i64,
    device: &Device,
) -> Result<Option<Proposal>, ErrorBox> {
    let config = inventory::planned(db, id)?;
    if !reusable(&config) {
        return Ok(None);
    }
    let text = |key: &str| config[key].as_str().unwrap_or_default().to_owned();
    let (role, _) = ansible(db, id, &config)?;
    let playbook_dropped = role.is_empty() && !text("ansible_role").trim().is_empty();
    Ok(Some(Proposal {
        series: text("codename"),
        layout: layout(&config),
        account: text("admin_user_login"),
        network: network(&config, &boot_mac(device)).label(),
        playbook: Some(role).filter(|role| !role.is_empty()),
        playbook_dropped,
        settings: !sections(&config).is_empty(),
        keys: text(KEYS),
    }))
}

pub(super) fn form(
    db: &Connection,
    id: i64,
    device: &Device,
    draft: &Draft,
) -> Result<Reply, ErrorBox> {
    let Some(proposal) = proposal(db, id, device)? else {
        return Ok(plain(
            StatusCode::CONFLICT,
            "Aucune installation Debian de cet appareil à enregistrer\n",
        ));
    };
    let mut html = String::new();
    draft.unsaved_notice(&mut html);
    write!(
        html,
        r#"<form class="panel form-stack panel--form" method="post" action="/admin/inventaire/{id}/install/model">
<p>Le modèle reprend le partitionnement et les réglages de la dernière installation demandée pour "#
    )?;
    escape(&mut html, if device.hostname.is_empty() { &device.mac } else { &device.hostname });
    html.push_str(". Il ne contient aucun mot de passe, et ni les effacements ni les numéros de série des disques.</p><dl>");
    entry(&mut html, "Système", &format!("Debian · {}", proposal.series))?;
    entry(&mut html, "Partitionnement", &proposal.layout)?;
    entry(&mut html, "Compte", &proposal.account)?;
    entry(&mut html, "Réseau", &proposal.network)?;
    if let Some(role) = &proposal.playbook {
        entry(&mut html, "Playbook", role)?;
    } else if proposal.playbook_dropped {
        entry(&mut html, "Playbook", "non repris : il n’est plus dans le profil validé")?;
    }
    if proposal.settings {
        entry(&mut html, "Réglages Debian", "ceux qui s’écartent des valeurs par défaut")?;
    }
    html.push_str("</dl>");
    write!(
        html,
        r#"<div class="field"><label for="model-{NAME}">Nom du modèle</label><input id="model-{NAME}" name="{NAME}" maxlength="100" required value=""#
    )?;
    escape(&mut html, draft.value(NAME, ""));
    write!(html, r#""{}>"#, draft.attributes(NAME, ""))?;
    draft.problem(&mut html, NAME);
    write!(
        html,
        r#"</div>
<div class="field"><label for="model-{KEYS}">Clés SSH publiques (facultatif)</label><textarea id="model-{KEYS}" name="{KEYS}" rows="3" spellcheck="false"{}>"#,
        draft.attributes(KEYS, "model-keys-help")
    )?;
    escape(&mut html, draft.value(KEYS, &proposal.keys));
    html.push_str(r#"</textarea><small id="model-keys-help">Une clé par ligne. Sans clé, le mot de passe du compte est demandé à chaque installation, et le modèle n’est pas proposé en réinstallation groupée.</small>"#);
    draft.problem(&mut html, KEYS);
    write!(
        html,
        r#"</div>
<div class="form-actions"><button>Enregistrer le modèle</button><a class="button button--quiet" href="/admin/inventaire/{id}">Annuler</a></div></form>"#
    )?;
    let mut reply = page(ConsoleSection::Devices, TITLE, &html);
    *reply.status_mut() = draft.status();
    Ok(reply)
}

fn entry(html: &mut String, label: &str, value: &str) -> std::fmt::Result {
    write!(html, "<dt>{label}</dt><dd>")?;
    escape(html, value);
    html.push_str("</dd>");
    Ok(())
}

pub(super) fn save(path: &Path, id: i64, data: &[u8]) -> Result<Reply, ErrorBox> {
    let mut fields = HashMap::new();
    for (key, value) in form_urlencoded::parse(data) {
        if !matches!(key.as_ref(), NAME | KEYS)
            || fields.insert(key.into_owned(), value.into_owned()).is_some()
        {
            return Ok(plain(StatusCode::BAD_REQUEST, "Formulaire illisible\n"));
        }
    }
    let field = |name| fields.get(name).map(String::as_str).unwrap_or_default();
    let mut db = connect(
        path,
        OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NOFOLLOW,
    )?;
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let Some(device) = Device::get(&tx, id)? else {
        return Ok(plain(StatusCode::NOT_FOUND, "Appareil introuvable\n"));
    };
    match record(&tx, id, &device, field(NAME), field(KEYS))? {
        Ok(model_id) => {
            tx.commit()?;
            Ok(redirect(StatusCode::SEE_OTHER, format!("/presets/{model_id}")))
        }
        Err(refusal) => form(&tx, id, &device, &Draft::new(data, refusal)),
    }
}

// Rien n’est gardé sans `commit`.
pub(super) fn record(
    tx: &Transaction<'_>,
    id: i64,
    device: &Device,
    name: &str,
    keys: &str,
) -> Result<Result<i64, Refusal>, ErrorBox> {
    let config = inventory::planned(tx, id)?;
    if !reusable(&config) {
        return Ok(Err(Refusal::conflict("", NOTHING)));
    }
    let name = name.trim();
    if !presets::valid_profile_name(name) {
        return Ok(Err(Refusal::invalid(NAME, "Indiquez un nom de modèle de 100 caractères au plus.")));
    }
    // Seules des clés publiques passent : une clé privée collée ici serait un secret.
    let keys = keys
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .collect::<Vec<_>>()
        .join("\n");
    if !presets::valid_model_field(KEYS, &keys) {
        return Ok(Err(Refusal::invalid(KEYS, "Indiquez une clé SSH publique par ligne.")));
    }
    let taken: bool = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM presets WHERE name=?1)",
        [name],
        |row| row.get(0),
    )?;
    if taken {
        return Ok(Err(Refusal::conflict(NAME, "Ce nom de modèle est déjà utilisé. Choisissez un autre nom.")));
    }
    let (role, vars) = ansible(tx, id, &config)?;
    let roles = [role.clone()];
    let model = model(id, &config, &boot_mac(device), name, &keys, &role, &vars);
    let model_id = match preset_import::ingest(tx, &model, Some(&roles)) {
        Ok((model_id, _, _)) => model_id,
        // Les disques ou les cartes relevés depuis l’installation ont changé.
        Err(reason) => return Ok(Err(Refusal::conflict("", reason.to_string()))),
    };
    if presets::repository_configured(tx)? {
        presets::enqueue(
            tx,
            &format!("preset:push_github:{model_id}"),
            "Synchronisation du modèle demandée",
        )?;
    }
    Ok(Ok(model_id))
}

// Liste blanche : ni mot de passe, ni empreinte, ni identité de disque n’y entre.
fn boot_mac(device: &Device) -> String {
    device.inventory["boot_mac"]
        .as_str()
        .and_then(pxe::normalize_mac)
        .unwrap_or_else(|| device.mac.clone())
}

fn model(
    id: i64,
    config: &Value,
    boot: &str,
    name: &str,
    keys: &str,
    role: &str,
    vars: &str,
) -> Value {
    let mut model = json!({
        "name": name,
        "description": "Enregistré depuis une installation.",
        "distro": "debian",
        "variant": "debian",
        "pre_wipe_mode": "aucun",
        "based_on_machine_id": id,
        "admin_user_pubkeys": keys,
        "ansible_role": role,
        "ansible_extra_vars": vars,
    });
    for key in [
        "codename",
        "version_full",
        "domain",
        "hostname_pattern",
        "hostname_random",
        "admin_user_login",
        "admin_user_fullname",
        "admin_user_groups",
        "root_login_mode",
        "partition_mode",
    ] {
        model[key] = config[key].clone();
    }
    if config["partition_mode"] == "custom" {
        // La normalisation laisse de côté les identités des disques de cette installation.
        model["partition_custom_json"] = migrations::partition_plan(&recipe(config));
    }
    let mut advanced = sections(config);
    match network(config, boot) {
        Network::Dhcp => model["network_mode"] = json!("dhcp"),
        Network::Static(settings) => {
            model["network_mode"] = json!("static");
            for (column, key) in [
                ("static_ip", "ip"),
                ("static_cidr", "cidr"),
                ("static_gateway", "gateway"),
                ("static_dns", "dns"),
            ] {
                model[column] = settings[key].clone();
            }
        }
        Network::Plan(plan) => {
            model["network_mode"] = json!("dhcp");
            advanced.insert("network".into(), plan);
        }
    }
    if !advanced.is_empty() {
        model["advanced_config_json"] = Value::Object(advanced);
    }
    model
}

fn recipe(config: &Value) -> Value {
    config["partition_custom_json"]
        .as_str()
        .and_then(|raw| serde_json::from_str(raw).ok())
        .unwrap_or_default()
}

fn layout(config: &Value) -> String {
    if config["partition_mode"] != "custom" {
        return "LVM guidé, sur un disque choisi à chaque installation".into();
    }
    let disks: Vec<_> = migrations::partition_plan(&recipe(config))["target_disks"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|disk| disk.as_str().map(str::to_owned))
        .collect();
    format!("Personnalisé sur {}", disks.join(", "))
}

enum Network {
    Dhcp,
    Static(Value),
    // Plusieurs cartes, un VLAN ou une agrégation.
    Plan(Value),
}

impl Network {
    fn label(&self) -> String {
        match self {
            Self::Dhcp => "DHCP".into(),
            Self::Static(settings) => format!(
                "adresse fixe {}, reprise telle quelle",
                settings["ip"].as_str().unwrap_or_default()
            ),
            Self::Plan(_) => "le plan réseau de cette installation".into(),
        }
    }
}

// La carte principale redevient « la carte de démarrage » : son adresse MAC n’a pas sa place dans
// un modèle. Une principale sur une autre carte reste désignée par la sienne.
fn network(config: &Value, boot: &str) -> Network {
    let plan = &config["network"];
    // Une réservation tient à cet appareil : sans autres cartes à retenir, le modèle reste en DHCP.
    if !config["dhcp_reserved_ip"].is_null()
        && plan["interfaces"].as_array().is_none_or(|list| list.len() <= 1)
    {
        return Network::Dhcp;
    }
    let Some(interfaces) = plan["interfaces"].as_array().filter(|list| !list.is_empty()) else {
        return if config["network_mode"] == "static" {
            Network::Static(json!({
                "ip": config["static_ip"], "cidr": config["static_cidr"],
                "gateway": config["static_gateway"], "dns": config["static_dns"],
            }))
        } else {
            Network::Dhcp
        };
    };
    let primary = migrations::integer(&plan["primary"])
        .and_then(|index| usize::try_from(index).ok())
        .unwrap_or_default();
    let mut interfaces = interfaces.clone();
    let elsewhere = |nic: &Value| {
        nic["match"]["mac"]
            .as_str()
            .and_then(pxe::normalize_mac)
            .is_some_and(|mac| mac != boot)
    };
    if let Some(nic) = interfaces
        .get_mut(primary)
        .filter(|nic| nic["bond"].is_null() && !elsewhere(nic))
    {
        nic["match_by"] = json!("primary");
        nic["match"] = Value::Null;
    }
    match interfaces.as_slice() {
        [nic] if nic["vlan"].is_null() && nic["bond"].is_null() && !elsewhere(nic) => {
            if nic["mode"] == "static" {
                Network::Static(nic["static"].clone())
            } else {
                Network::Dhcp
            }
        }
        _ => Network::Plan(json!({"interfaces": interfaces, "primary": primary})),
    }
}

// Un modèle ne retient que ce qui s’écarte des valeurs par défaut.
fn sections(config: &Value) -> Map<String, Value> {
    let defaults = migrations::advanced_defaults();
    let mut sections = Map::new();
    for (section, options) in config["advanced"].as_object().into_iter().flatten() {
        let mut kept = Map::new();
        for (key, value) in options.as_object().into_iter().flatten() {
            if value.is_null() || *value == defaults[section.as_str()][key.as_str()] {
                continue;
            }
            let value = match (section.as_str(), key.as_str()) {
                ("mirror", "proxy") if value.as_str().is_some_and(secret_address) => continue,
                ("post_install", "remote_pubkey_urls") => Value::Array(
                    value
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter(|url| !url.as_str().is_some_and(secret_address))
                        .cloned()
                        .collect(),
                ),
                _ => value.clone(),
            };
            kept.insert(key.clone(), value);
        }
        if !kept.is_empty() {
            sections.insert(section.clone(), Value::Object(kept));
        }
    }
    sections
}

// Une adresse avec identifiants ou paramètres peut porter un secret.
fn secret_address(address: &str) -> bool {
    address.contains(['@', '?'])
}

// Le playbook de l’installation. Les variables viennent du modèle d’origine, jamais de l’installation :
// ce texte libre peut contenir un secret.
fn ansible(db: &Connection, id: i64, config: &Value) -> Result<(String, String), ErrorBox> {
    let role = config["ansible_role"].as_str().unwrap_or_default().trim();
    if role.is_empty() || !Choices::read(db)?.allows(role) {
        return Ok((String::new(), String::new()));
    }
    let vars: Option<Option<String>> = db
        .query_row(
            "SELECT p.ansible_extra_vars FROM machines m JOIN presets p ON p.id=m.preset_id
             WHERE m.id=?1 AND TRIM(COALESCE(p.ansible_role,''))=?2",
            params![id, role],
            |row| row.get(0),
        )
        .optional()?;
    Ok((role.to_owned(), vars.flatten().unwrap_or_default()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::web::devices::{advanced, schedule};
    use crate::web::testing::{debian_media, html, DatabaseFile, INSTALLABLE};

    // L’appareil de `INSTALLABLE`, avec un firmware et un second disque.
    const DISKS: &str = r#"UPDATE machines SET inventory_json='{"inventory":{"boot_mode":"BIOS"},"disks":[
        {"name":"sda","serial":"DEMO-01","size_bytes":64000000000,"identity":{"kind":"serial","value":"DEMO-01","status":"valid"}},
        {"name":"sdb","serial":"DEMO-02","size_bytes":32000000000,"identity":{"kind":"serial","value":"DEMO-02","status":"valid"}}]}' WHERE id=7;"#;
    const RECIPE: &str = r#"{"target_disks":["/dev/sda"],"disks":[{"path":"/dev/sda","partitions":[
        {"id":"bios","fs":"biosgrub","size_mb":1},
        {"id":"boot","fs":"ext4","mount":"/boot","size_mb":768},
        {"id":"root","fs":"ext4","mount":"/","fill":true}]}]}"#;
    const PASSWORD: &str = "phrase-de-compte-demo";
    const KEY: &str = "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIDemo demo@example";

    fn database(seed: &str) -> DatabaseFile {
        debian_media();
        DatabaseFile::new(&format!("{INSTALLABLE}{DISKS}{seed}"))
    }

    fn encoded(fields: &[(&str, &str)]) -> String {
        form_urlencoded::Serializer::new(String::new()).extend_pairs(fields).finish()
    }

    fn submit(file: &DatabaseFile, route: advanced::Route, fields: &[(&str, &str)]) -> (StatusCode, String) {
        let reply = advanced::submit(&route, &file.0, 7, encoded(fields).as_bytes(), "operator", false).unwrap();
        (reply.status(), html(reply))
    }

    // Vérifie puis confirme ; renvoie la réponse de la confirmation.
    fn install(file: &DatabaseFile, plan: &[(&str, &str)], extra: &[(&str, &str)]) -> (StatusCode, String) {
        let (status, review) = submit(file, advanced::Route::Review, plan);
        assert_eq!(status, StatusCode::OK, "{review}");
        let fingerprint = review
            .split(r#"name="review" value=""#)
            .nth(1)
            .and_then(|rest| rest.split('"').next())
            .expect("review fingerprint");
        let mut fields = plan.to_vec();
        fields.extend([("review", fingerprint), ("confirm", "yes")]);
        fields.extend_from_slice(extra);
        submit(file, advanced::Route::Form, &fields)
    }

    fn manual_install(file: &DatabaseFile) {
        let (status, page) = install(
            file,
            &[
                ("manual", "yes"),
                ("hostname", "srv-demo"),
                ("image", "1"),
                ("preset", ""),
                ("partition_recipe", RECIPE),
                ("admin_user_login", "exploitant"),
            ],
            &[("admin_user_password", PASSWORD), ("admin_user_password_confirm", PASSWORD)],
        );
        assert_eq!(status, StatusCode::SEE_OTHER, "{page}");
    }

    fn save_as(file: &DatabaseFile, name: &str, keys: &str) -> (StatusCode, String) {
        let body = encoded(&[(NAME, name), (KEYS, keys)]);
        let reply = save(&file.0, 7, body.as_bytes()).unwrap();
        (reply.status(), html(reply))
    }

    // Toutes les colonnes du modèle, pour vérifier qu’aucun secret ne s’y trouve.
    fn stored(file: &DatabaseFile, name: &str) -> HashMap<String, String> {
        let db = file.open();
        let mut query = db.prepare("SELECT * FROM presets WHERE name=?1").unwrap();
        let columns: Vec<String> = query.column_names().into_iter().map(str::to_owned).collect();
        query
            .query_row([name], |row| {
                columns
                    .iter()
                    .enumerate()
                    .map(|(index, column)| {
                        let value = match row.get::<_, rusqlite::types::Value>(index)? {
                            rusqlite::types::Value::Null => String::new(),
                            rusqlite::types::Value::Integer(number) => number.to_string(),
                            rusqlite::types::Value::Text(text) => text,
                            other => format!("{other:?}"),
                        };
                        Ok((column.clone(), value))
                    })
                    .collect::<rusqlite::Result<HashMap<_, _>>>()
            })
            .unwrap()
    }

    fn id_of(file: &DatabaseFile, name: &str) -> String {
        stored(file, name)["id"].clone()
    }

    fn plan_of(file: &DatabaseFile) -> Value {
        inventory::planned(&file.open(), 7).unwrap()
    }

    // L’installation précédente est terminée : l’appareil peut en recevoir une autre.
    fn finish(file: &DatabaseFile) {
        file.open()
            .execute_batch(
                "UPDATE actions SET status='done';
                 UPDATE installations SET install_status='success',ansible_status=NULL;
                 UPDATE machines SET status='installed',next_action=NULL;",
            )
            .unwrap();
    }

    #[test]
    fn a_manual_install_becomes_a_model_without_any_secret_and_installs_again_identically() {
        let file = database("");
        manual_install(&file);
        let first = plan_of(&file);

        let (status, page) = save_as(&file, "Atelier", "");
        assert_eq!(status, StatusCode::SEE_OTHER, "{page}");
        let model = stored(&file, "Atelier");
        assert_eq!(model["admin_user_pwhash"], "");
        assert_eq!(model["admin_user_password_cipher"], "");
        assert_eq!(model["admin_user_login"], "exploitant");
        assert_eq!(model["partition_mode"], "custom");
        assert_eq!(model["pre_wipe_mode"], "aucun");
        assert_eq!(model["pre_wipe_mode_json"], "");
        assert_eq!(model["based_on_machine_id"], "7");
        assert!(model["partition_custom_json"].contains("sda"));
        for (column, value) in &model {
            for secret in ["$6$", PASSWORD, "DEMO-01", "identit"] {
                assert!(!value.contains(secret), "{column} : {value}");
            }
        }

        finish(&file);
        let id = id_of(&file, "Atelier");
        let again = [("hostname", "srv-demo"), ("image", "1"), ("preset", id.as_str())];
        let (status, page) = install(&file, &again, &[]);
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
        assert!(page.contains("saisissez le mot de passe du compte"), "{page}");

        let password = [("admin_user_password", PASSWORD), ("admin_user_password_confirm", PASSWORD)];
        let (status, page) = install(&file, &again, &password);
        assert_eq!(status, StatusCode::SEE_OTHER, "{page}");
        let second = plan_of(&file);
        assert_eq!(second["partition_custom_json"], first["partition_custom_json"]);
        assert_eq!(second["admin_user_login"], "exploitant");
        assert!(second["admin_user_pwhash"].as_str().unwrap().starts_with("$6$"));
    }

    #[test]
    fn a_public_key_given_when_saving_replaces_the_password() {
        let file = database("");
        manual_install(&file);
        let (status, page) = save_as(&file, "Avec clé", &format!("{KEY}\r\n\r\n"));
        assert_eq!(status, StatusCode::SEE_OTHER, "{page}");
        assert_eq!(stored(&file, "Avec clé")["admin_user_pubkeys"], KEY);

        finish(&file);
        let id = id_of(&file, "Avec clé");
        let (status, page) = install(&file, &[("hostname", "srv-demo"), ("image", "1"), ("preset", id.as_str())], &[]);
        assert_eq!(status, StatusCode::SEE_OTHER, "{page}");
        assert_eq!(plan_of(&file)["admin_user_pubkeys"], KEY);
    }

    // Ce qui appartient à l’appareil, ou peut être secret, reste hors du modèle.
    #[test]
    fn a_model_keeps_neither_the_addresses_of_the_device_nor_credentials() {
        let file = database(
            r#"UPDATE presets SET ansible_role='web',ansible_extra_vars='{"origine":"modele"}' WHERE id=1;
               UPDATE machines SET preset_id=1,install_config_json='{
                 "distro":"debian","variant":"debian","codename":"trixie","version_full":"13.7.0",
                 "hostname":"srv-demo","partition_mode":"default","system_disk_path":"/dev/sda",
                 "system_disk_identity":{"kind":"serial","value":"DEMO-01"},
                 "admin_user_login":"technique","admin_user_pwhash":"$6$demo","admin_user_password_cipher":"chiffre",
                 "root_password_hash":"$6$root","root_login_mode":"enabled","ansible_role":"web",
                 "ansible_extra_vars":"{\"jeton\":\"secret-demo\"}",
                 "network":{"primary":0,"interfaces":[{"match_by":"mac","index":0,"match":{"mac":"02:00:00:00:00:07"},
                   "mode":"static","static":{"ip":"192.0.2.30","cidr":24,"gateway":"192.0.2.1","dns":["192.0.2.1"]},
                   "vlan":null,"bond":null}]},
                 "advanced":{"mirror":{"hostname":"deb.debian.org","proxy":"http://compte:secret-proxy@proxy.example:3128"},
                             "localization":{"locale":"en_US.UTF-8","language":null}}
               }' WHERE id=7;"#,
        );

        let (status, page) = save_as(&file, "Sans secret", "");
        assert_eq!(status, StatusCode::SEE_OTHER, "{page}");
        let model = stored(&file, "Sans secret");
        assert_eq!(model["partition_mode"], "default");
        assert_eq!(model["root_login_mode"], "enabled");
        assert_eq!(model["ansible_role"], "web");
        assert_eq!(model["ansible_extra_vars"], r#"{"origine":"modele"}"#);
        assert_eq!(model["network_mode"], "static");
        assert_eq!(model["static_ip"], "192.0.2.30");
        assert_eq!(model["static_gateway"], "192.0.2.1");
        let advanced: Value = serde_json::from_str(&model["advanced_config_json"]).unwrap();
        assert_eq!(advanced, json!({"localization": {"locale": "en_US.UTF-8"}}));
        for (column, value) in &model {
            for leaked in ["$6$", "chiffre", "secret-", "DEMO-01", "02:00:00:00:00:07", "srv-demo"] {
                assert!(!value.contains(leaked), "{column} : {value}");
            }
        }
    }

    #[test]
    fn a_primary_card_other_than_the_boot_one_stays_named_in_the_model() {
        let config = json!({"dhcp_reserved_ip":"192.0.2.60","network":{"primary":1,"interfaces":[
            {"match_by":"mac","match":{"mac":"02:00:00:00:00:07"},"mode":"dhcp","vlan":null,"bond":null},
            {"match_by":"mac","match":{"mac":"02:00:00:00:00:08"},"mode":"dhcp","vlan":{"id":20},"bond":null}]}});

        let Network::Plan(plan) = network(&config, "02:00:00:00:00:07") else {
            panic!("le plan des cartes devait être gardé");
        };

        assert_eq!(plan["primary"], 1);
        assert_eq!(plan["interfaces"][1]["match_by"], "mac");
        assert_eq!(plan["interfaces"][1]["match"]["mac"], "02:00:00:00:00:08");
    }

    #[test]
    fn a_refused_save_creates_nothing() {
        let file = database("");
        let (status, _) = save_as(&file, "Trop tôt", "");
        assert_eq!(status, StatusCode::CONFLICT);

        manual_install(&file);
        for (name, keys, expected, message) in [
            ("", "", StatusCode::UNPROCESSABLE_ENTITY, "nom de modèle"),
            ("Debian 13", "", StatusCode::CONFLICT, "déjà utilisé"),
            ("Privée", "-----BEGIN OPENSSH PRIVATE KEY-----", StatusCode::UNPROCESSABLE_ENTITY, "clé SSH publique"),
        ] {
            let (status, page) = save_as(&file, name, keys);
            assert_eq!(status, expected, "{name}");
            assert!(page.contains(message), "{name} : {page}");
        }
        let extra = encoded(&[(NAME, "Atelier"), ("admin_user_pwhash", "$6$glisse")]);
        assert_eq!(save(&file.0, 7, extra.as_bytes()).unwrap().status(), StatusCode::BAD_REQUEST);

        // Le disque de l’installation a disparu de l’inventaire : le modèle ne serait pas applicable.
        file.open()
            .execute_batch(
                r#"UPDATE machines SET inventory_json='{"disks":[{"name":"sdb","size_bytes":32000000000}]}' WHERE id=7;"#,
            )
            .unwrap();
        let (status, _) = save_as(&file, "Disque absent", "");
        assert_eq!(status, StatusCode::CONFLICT);

        let count: i64 = file
            .open()
            .query_row("SELECT COUNT(*) FROM presets", [], |row| row.get(0))
            .unwrap();
        assert_eq!(count, 1);
    }

    #[test]
    fn the_guided_install_asks_the_password_a_model_does_not_carry() {
        let file = database("UPDATE presets SET admin_user_pwhash=NULL WHERE id=1;");
        let form = "hostname=srv-demo&disk=%2Fdev%2Fsda%3ADEMO-01&image=1&preset=1&confirm=yes";
        let reply = schedule(&file.0, 7, form.as_bytes(), "operator", false).unwrap();
        assert_eq!(reply.status(), StatusCode::UNPROCESSABLE_ENTITY);
        assert!(html(reply).contains("saisissez le mot de passe du compte"));

        let typed = encoded(&[("admin_user_password", PASSWORD), ("admin_user_password_confirm", PASSWORD)]);
        let reply = schedule(&file.0, 7, format!("{form}&{typed}").as_bytes(), "operator", false).unwrap();
        assert_eq!(reply.status(), StatusCode::SEE_OTHER);
    }
}
