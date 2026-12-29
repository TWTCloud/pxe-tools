// SPDX-License-Identifier: AGPL-3.0-only

use super::{bytes, plain, ErrorBox, Reply, Site};
use crate::{
    catalog::proxmox::Product,
    configured_database, connect, install,
    linux_install::{authority, Plan},
    pxe, setting,
};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use http_body_util::{BodyExt, Limited};
use hyper::{body::Incoming, header, Method, Response, StatusCode};
use ring::hmac;
use rusqlite::{params, OpenFlags, OptionalExtension, TransactionBehavior};
use serde::Deserialize;
use serde_json::Value;
use std::{
    fs,
    net::{IpAddr, Ipv4Addr},
    path::Path,
    time::Duration,
};
use tokio::time::timeout;

pub(super) const PREFIX: &str = "/pxe/proxmox/";

#[derive(Deserialize)]
struct MediaBinding {
    authority: String,
    pin: String,
    source_sha256: Option<Value>,
}

fn media_binding(marker: &Path) -> Option<MediaBinding> {
    let metadata = fs::symlink_metadata(marker).ok()?;
    if !metadata.is_file() || metadata.len() >= 512 {
        return None;
    }
    let data = fs::read(marker).ok()?;
    serde_json::from_slice(&data).ok()
}

pub(super) fn media_matches(
    root: &Path,
    product: Product,
    version: &str,
    arch: &str,
    authority: &str,
    pin: &str,
) -> bool {
    let marker = root.join(format!(
        "netboot/{}/{version}/{arch}/.managed-answer",
        product.family()
    ));
    media_binding(&marker)
        .is_some_and(|binding| binding.authority == authority && binding.pin == pin)
}

pub(super) fn catalog_media_matches(
    marker: &Path,
    configuration: Option<&str>,
    sha256: &str,
    product: Product,
) -> bool {
    media_binding(marker).is_some_and(|binding| {
        binding
            .source_sha256
            .as_ref()
            .map_or(product == Product::Ve, |digest| {
                digest.as_str() == Some(sha256)
            })
            && configuration.is_none_or(|configuration| {
                configuration
                    .rsplit_once(':')
                    .is_some_and(|(authority, pin)| {
                        binding.authority == authority && binding.pin == pin
                    })
            })
    })
}

fn missing() -> Reply {
    plain(StatusCode::NOT_FOUND, "Installation Proxmox indisponible\n")
}

fn backup_completion_message(action: i64) -> String {
    format!("twt-deploy/proxmox-backup/complete/{action}")
}

pub(super) async fn serve(
    site: &Site,
    path: &str,
    method: &Method,
    body: Incoming,
    peer: IpAddr,
    server: Ipv4Addr,
    secure: bool,
) -> Reply {
    let IpAddr::V4(peer) = peer else {
        return missing();
    };
    if !secure || !site.is_pxe_address(server) {
        return missing();
    }
    let Some(route) = path.strip_prefix(PREFIX) else {
        return missing();
    };
    let (product, route) = route
        .strip_prefix("backup/")
        .map_or((Product::Ve, route), |route| (Product::Backup, route));
    let Ok(_permit) = site.requests.try_acquire() else {
        return plain(StatusCode::SERVICE_UNAVAILABLE, "Le serveur est occupé. Réessayez dans un instant.\n");
    };
    let payload = match (*method == Method::POST, route) {
        (true, "answer") => {
            let Ok(Ok(body)) = timeout(
                Duration::from_secs(5),
                Limited::new(body, 256 * 1024).collect(),
            )
            .await
            else {
                return missing();
            };
            let Ok(payload) = serde_json::from_slice(&body.to_bytes()) else {
                return missing();
            };
            Some(payload)
        }
        (true, route) if route.starts_with("complete/") => {
            let Ok(Ok(body)) = timeout(
                Duration::from_secs(5),
                Limited::new(body, 256 * 1024).collect(),
            )
            .await
            else {
                return missing();
            };
            let Ok(payload) = serde_json::from_slice(&body.to_bytes()) else {
                return missing();
            };
            Some(payload)
        }
        (false, route) if *method == Method::GET && route.starts_with("hook/") => None,
        _ => return missing(),
    };
    // The handlers execute short SQLite operations and read only media metadata.
    tokio::task::block_in_place(|| {
        handle(site, product, route, peer, server, payload.as_ref()).unwrap_or_else(|_| {
            // Le chemin, le JSON et les erreurs sous-jacentes peuvent contenir des jetons.
            eprintln!("Proxmox PXE : échec du traitement de la requête");
            plain(
                StatusCode::SERVICE_UNAVAILABLE,
                "Installation Proxmox indisponible\n",
            )
        })
    })
}

fn handle(
    site: &Site,
    product: Product,
    route: &str,
    peer: Ipv4Addr,
    server: Ipv4Addr,
    payload: Option<&Value>,
) -> Result<Reply, ErrorBox> {
    let Some(database) = configured_database(&site.database) else {
        return Ok(missing());
    };
    let mut db = connect(
        &database,
        OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NOFOLLOW,
    )?;
    if setting(&db, "pxe_enabled")? != "on" || !site.pxe_peer(&db, server, IpAddr::V4(peer))? {
        return Ok(missing());
    }
    if let (Some(completion), Some(payload)) = (route.strip_prefix("complete/"), payload) {
        let (action_path, ve_token, signature) = match product {
            Product::Ve => {
                let Some(token) = payload["token"]
                    .as_str()
                    .filter(|token| install::valid_token(token))
                else {
                    return Ok(missing());
                };
                (completion, Some(token), None)
            }
            Product::Backup if payload.is_object() => {
                let Some((action, tag)) = completion.split_once('/') else {
                    return Ok(missing());
                };
                // Une signature HMAC-SHA256 occupe 43 caractères en base64url sans remplissage.
                if tag.len() != 43 {
                    return Ok(missing());
                }
                let Ok(signature) = URL_SAFE_NO_PAD.decode(tag) else {
                    return Ok(missing());
                };
                (action, None, Some(signature))
            }
            Product::Backup => return Ok(missing()),
        };
        let Some(action) = action_path.parse::<i64>().ok().filter(|id| *id > 0) else {
            return Ok(missing());
        };
        let target = db.query_row(
            "SELECT m.mac,m.install_config_json,a.token FROM actions a JOIN machines m ON m.id=a.machine_id
             WHERE a.id=?1 AND (?2 IS NULL OR a.token=?2) AND a.type='install_only'",
            params![action, ve_token],
            |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                ))
            },
        ).optional()?;
        let Some((mac, config, token)) = target else {
            return Ok(missing());
        };
        if let Some(signature) = signature {
            if action.to_string() != action_path || !install::valid_token(&token) {
                return Ok(missing());
            }
            let key = hmac::Key::new(hmac::HMAC_SHA256, token.as_bytes());
            if hmac::verify(&key, backup_completion_message(action).as_bytes(), &signature).is_err() {
                return Ok(missing());
            }
        }
        let snapshot: Value = serde_json::from_str(&config)?;
        let Ok(plan) = serde_json::from_value::<Plan>(snapshot["linux_deployment"].clone()) else {
            return Ok(missing());
        };
        if plan
            .source
            .proxmox()
            .is_none_or(|(source, _)| source != product)
            || plan.client != peer
            || snapshot["_pending_action_id"].as_i64() != Some(action)
        {
            return Ok(missing());
        }
        let (status, _) = install::end(
            &mut db,
            true,
            &mac,
            &token,
            install::EndReport {
                status: "success",
                source: Some(IpAddr::V4(peer)),
                expect_first_boot: true,
                ..Default::default()
            },
        )?;
        return Ok(plain(StatusCode::from_u16(status as u16)?, "Proxmox\n"));
    }

    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let mut query = tx.prepare(
        "SELECT b.id,b.token,b.mac,a.id,a.token,m.mac,m.boot_arch,m.install_config_json
         FROM boot_sessions b JOIN machines m ON m.id=b.machine_id
         JOIN actions a ON a.id=b.action_id AND a.machine_id=m.id
         WHERE b.client_ip=?1 AND b.default_menu='install' AND b.selected_menu='install'
           AND b.served_at>=datetime('now','-90 minutes') AND a.type='install_only'
           AND a.status IN ('pending','running') AND m.rescue_mode=0
         ORDER BY b.id DESC LIMIT 1",
    )?;
    let mut rows = query.query([peer.to_string()])?;
    let Some(row) = rows.next()? else {
        return Ok(missing());
    };
    let (boot, key, boot_mac, action, token, mac, arch, config): (
        i64,
        String,
        String,
        i64,
        String,
        String,
        String,
        String,
    ) = (
        row.get(0)?,
        row.get(1)?,
        row.get(2)?,
        row.get(3)?,
        row.get(4)?,
        row.get(5)?,
        row.get(6)?,
        row.get(7)?,
    );
    drop(rows);
    drop(query);
    let snapshot: Value = serde_json::from_str(&config)?;
    let Ok(plan) = serde_json::from_value::<Plan>(snapshot["linux_deployment"].clone()) else {
        return Ok(missing());
    };
    let Some((source, version)) = plan.source.proxmox() else {
        return Ok(missing());
    };
    let Some(machine) = install::machine(&tx, &mac, false)? else {
        return Ok(missing());
    };
    if pxe::neighbor::foreign(&tx, Some(IpAddr::V4(peer)), machine.id)? {
        tx.commit()?;
        return Ok(missing());
    }
    if source != product
        || !plan.valid()
        || plan.client != peer
        || plan.arch != arch
        || plan.boot_mac != boot_mac
        || !install::valid_token(&token)
        || snapshot["_pending_action_id"].as_i64() != Some(action)
        || install::latest_action(&tx, machine.id)?.map(|(id, _)| id) != Some(action)
        || !install::eligible(&tx, &machine, Some(action))?
        || install::installation_closed(&tx, machine.id, Some(action))?
        || install::other_active_install(&tx, machine.id, Some(action))?
    {
        return Ok(missing());
    }
    let authority = format!("{server}:{}", site.console_port.active());
    let pin = site.tls.pin();
    if !media_matches(
        site.assets.http_root(),
        product,
        version,
        &arch,
        &authority,
        &pin,
    ) {
        return Ok(missing());
    }
    if route == "answer" {
        let Some(payload) = payload else {
            return Ok(missing());
        };
        let hardware = payload.get("sysinfo").unwrap_or(payload);
        let interfaces = hardware
            .get("network_interfaces")
            .or_else(|| hardware.get("network-interfaces"));
        if !interfaces
            .and_then(Value::as_array)
            .is_some_and(|interfaces| {
                interfaces.iter().any(|nic| {
                    nic["mac"].as_str().and_then(pxe::normalize_mac).as_deref()
                        == Some(boot_mac.as_str())
                })
            })
        {
            return Ok(missing());
        }
        let prefix = if product == Product::Backup {
            "backup/"
        } else {
            ""
        };
        let hook = format!("https://{authority}{PREFIX}{prefix}hook/{boot}/{key}");
        let complete = format!("https://{authority}{PREFIX}{prefix}complete/{action}");
        let (complete, auth_token) = match product {
            Product::Ve => (complete, Some(token.as_str())),
            Product::Backup => {
                // Le webhook PBS 4.2 ne reconnaît que l’URL et l’empreinte TLS.
                let key = hmac::Key::new(hmac::HMAC_SHA256, token.as_bytes());
                let signature = hmac::sign(&key, backup_completion_message(action).as_bytes());
                let tag = URL_SAFE_NO_PAD.encode(signature.as_ref());
                (format!("{complete}/{tag}"), None)
            }
        };
        let answer = answer(&plan, &hook, &complete, &pin, auth_token);
        if machine.status == "configured" {
            let id = install::start_row(&tx, &machine, Some(action))?;
            pxe::log_event(
                &tx,
                machine.id,
                "info",
                &format!("Réponse {} servie à l’installateur", product.title()),
                Some("preseed_loaded_install"),
                Some(action),
            )?;
            install::ping_phase(&tx, "install", id, "preseed-loaded", "success", None)?;
            install::recompute(&tx, action)?;
        }
        tx.commit()?;
        return text("application/toml", answer);
    }
    if route != format!("hook/{boot}/{key}") || machine.status == "configured" {
        return Ok(missing());
    }
    text(
        "text/plain; charset=utf-8",
        hook(product, server, site.http_port, &machine.mac, &token),
    )
}

fn text(content_type: &'static str, body: String) -> Result<Reply, ErrorBox> {
    Ok(Response::builder()
        .header(header::CONTENT_TYPE, content_type)
        .header(header::CACHE_CONTROL, "no-store")
        .body(bytes(body))?)
}

fn answer(plan: &Plan, hook: &str, complete: &str, pin: &str, auth_token: Option<&str>) -> String {
    let auth = auth_token.map_or_else(String::new, |token| format!("auth-token = {token:?}\n"));
    format!(
        r#"[global]
keyboard = "fr"
country = "fr"
fqdn = {host:?}
mailto = {mail:?}
timezone = "Europe/Paris"
root-password-hashed = {hash:?}
reboot-mode = "reboot"

[network]
source = "from-dhcp"

[disk-setup]
filesystem = "ext4"
filter-match = "any"
{disks}

[post-installation-webhook]
url = {complete:?}
cert-fingerprint = {pin:?}
{auth}
[first-boot]
source = "from-url"
ordering = "network-online"
url = {hook:?}
cert-fingerprint = {pin:?}
"#,
        host = plan.hostname,
        mail = plan.proxmox_email,
        hash = plan.password_hash,
        disks = disk_filters(plan)
    )
}

/// Les filtres qui désignent le disque cible, et lui seul. En ext4, l’installateur de Proxmox VE
/// ignore `filter-match` et prend le premier disque qui satisfait un filtre : chacun doit donc
/// suffire à le reconnaître. `DEVNAME` n’en est pas un, il désignerait le disque qui porte ce nom
/// quel que soit son numéro.
fn disk_filters(plan: &Plan) -> String {
    // Les filtres distinguent la casse, que l’inventaire ne conserve pas.
    let glob = |value: &str| -> String {
        value
            .chars()
            .map(|character| match character {
                letter if letter.is_ascii_alphabetic() => format!(
                    "[{}{}]",
                    letter.to_ascii_uppercase(),
                    letter.to_ascii_lowercase()
                ),
                other => other.to_string(),
            })
            .collect()
    };
    let filters = match plan.serial.strip_prefix("NAA.") {
        Some(hex) if plan.identity == "wwid" => vec![
            ("ID_SERIAL_SHORT", glob(hex)),
            ("ID_WWN_WITH_EXTENSION", glob(&format!("0x{hex}"))),
        ],
        // udev range le numéro sous l’une de ces propriétés selon le bus (virtio : ID_SERIAL).
        _ => ["ID_SERIAL_SHORT", "ID_SCSI_SERIAL", "ID_SERIAL"]
            .map(|key| (key, glob(&plan.serial)))
            .to_vec(),
    };
    filters
        .iter()
        .map(|(key, value)| format!("filter.{key} = {value:?}"))
        .collect::<Vec<_>>()
        .join("\n")
}

fn hook(product: Product, server: Ipv4Addr, port: u16, mac: &str, token: &str) -> String {
    let base = format!("http://{}", authority(server, port));
    let (command, ready) = match product {
        Product::Ve => ("pveversion", "systemctl is-active --quiet pveproxy.service"),
        Product::Backup => (
            "proxmox-backup-manager",
            "systemctl is-active --quiet proxmox-backup-proxy.service && \
        curl -kfsS --noproxy '*' --max-time 5 -o /dev/null https://127.0.0.1:8007/",
        ),
    };
    format!(
        r#"#!/bin/sh
set -eu
command -v {command} >/dev/null
for attempt in $(seq 1 60); do
    if {ready}; then
        curl -fsS --connect-timeout 5 --max-time 15 --retry 3 -o /dev/null \
            -H 'Authorization: Bearer {token}' -d 'first_boot=1' \
            '{base}/api/install-end?mac={mac}&status=success'
        receipt=$(curl -fsS --connect-timeout 5 --max-time 15 --retry 3 \
            -H 'Authorization: Bearer {token}' -d '' \
            '{base}/api/internal/checkpoint?mac={mac}&code=os_first_boot&ack=1')
        case "$receipt" in
            accepted|closed)
                rm -f -- /var/lib/proxmox-first-boot/proxmox-first-boot
                exit 0
                ;;
        esac
    fi
    sleep 2
done
exit 1
"#
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        linux_install::Source,
        web::testing::{send_request, RoutingFixture},
    };
    use serde_json::json;

    #[test]
    fn every_disk_filter_names_the_disk_by_itself() {
        let plan = |identity: &str, serial: &str| Plan {
            source: Source::Proxmox("9.3-1".into()),
            arch: "amd64".into(),
            boot_mac: "02:00:00:00:00:07".into(),
            client: Ipv4Addr::new(192, 0, 2, 10),
            disk: "/dev/sda".into(),
            serial: serial.into(),
            identity: identity.into(),
            storage: None,
            hostname: "pve01.example.test".into(),
            login: "root".into(),
            password_hash: "empreinte".into(),
            proxmox_email: "admin@example.test".into(),
            regional: Default::default(),
            admin_user_pubkeys: String::new(),
            ansible: None,
        };
        let serial = "[Dd][Ee][Mm][Oo]-01";
        assert_eq!(
            disk_filters(&plan("", "DEMO-01")),
            format!(
                "filter.ID_SERIAL_SHORT = \"{serial}\"\nfilter.ID_SCSI_SERIAL = \"{serial}\"\n\
                 filter.ID_SERIAL = \"{serial}\""
            )
        );
        let hex = "60022480112233445566778899[Aa][Aa][Bb][Bb][Cc][Cc]";
        assert_eq!(
            disk_filters(&plan("wwid", "NAA.60022480112233445566778899AABBCC")),
            format!(
                "filter.ID_SERIAL_SHORT = \"{hex}\"\nfilter.ID_WWN_WITH_EXTENSION = \"0[Xx]{hex}\""
            )
        );
        let answer = answer(&plan("", "DEMO-01"), "hook", "complete", "pin", Some("jeton"));
        assert!(!answer.contains("DEVNAME") && !answer.contains("/dev/sda"), "{answer}");
        assert!(answer.contains("cert-fingerprint = \"pin\"\nauth-token = \"jeton\"\n\n[first-boot]"));
    }

    #[test]
    fn the_first_boot_hook_stops_when_the_tracking_is_closed() {
        let script = hook(
            Product::Ve,
            Ipv4Addr::new(192, 0, 2, 1),
            80,
            "02:00:00:00:00:07",
            "jeton",
        );
        assert!(script.contains("case \"$receipt\" in\n            accepted|closed)\n"));
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn proxmox_backup_repond_et_suit_les_deux_etapes_jusqu_au_premier_demarrage() {
        let fixture = RoutingFixture::new();
        let server = Ipv4Addr::new(192, 0, 2, 1);
        let client = Ipv4Addr::new(192, 0, 2, 50);
        let site = fixture.site_with(Some(server), super::super::admin::Console::new());
        let database = RoutingFixture::finish_setup(&site.database);
        let db = database.open();
        let mac = "02:00:00:00:00:07";
        let key = "a".repeat(32);
        let token = "b".repeat(64);
        db.execute_batch(&format!(r#"
            INSERT INTO settings(key,value) VALUES('pxe_enabled','on'),('pxe_subnet','192.0.2.0/24');
            INSERT INTO machines(id,mac,status,boot_arch,install_config_json)
            VALUES(7,'{mac}','configured','amd64','{{"distro":"proxmox-backup","_pending_action_id":1,
              "linux_deployment":{{"source":{{"ProxmoxBackup":"4.2-1"}},"arch":"amd64","boot_mac":"{mac}",
              "client":"{client}","disk":"/dev/sda","serial":"DEMO-01","hostname":"pbs01.example.test",
              "login":"root","password_hash":"$6$essai","proxmox_email":"admin@example.test"}}}}');
            INSERT INTO actions(id,machine_id,type,status,token) VALUES(1,7,'install_only','pending','{token}');
            INSERT INTO boot_sessions(id,machine_id,action_id,mac,client_ip,token,default_menu,selected_menu)
            VALUES(1,7,1,'{mac}','{client}','{key}','install','install');
        "#)).unwrap();
        let media = fixture.0.join("netboot/proxmox-backup/4.2-1/amd64");
        fs::create_dir_all(&media).unwrap();
        for name in ["linux", "initrd.gz", "source.iso"] {
            fs::write(media.join(name), b"x").unwrap();
        }
        fs::write(media.join(".managed-answer"), json!({
            "authority": format!("{server}:8443"), "pin": site.tls.pin(), "source_sha256": "c".repeat(64),
        }).to_string()).unwrap();

        let request_from = async |peer, method: &str, path: &str, body: &str, secure, headers: &str| {
            let port = if secure { 8443 } else { 8080 };
            let length = body.len();
            send_request(&site, secure, (server, peer), &format!(
                "{method} {path} HTTP/1.1\r\nHost: {server}:{port}\r\nConnection: close\r\nContent-Length: {length}\r\n{headers}\r\n{body}"
            )).await
        };
        let request = async |method: &str, path: &str, body: &str, secure, headers: &str| {
            request_from(client, method, path, body, secure, headers).await
        };
        let grub = format!("/pxe/linux/auto/1/{key}/grub.cfg");
        let boot = request("GET", &grub, "", false, "").await;
        assert_eq!(boot.status, 200, "{}", boot.body);
        assert!(boot
            .body
            .contains("/netboot/proxmox-backup/4.2-1/amd64/source.iso"));
        let payload = json!({"network_interfaces": [{"mac": mac}]}).to_string();
        let json_headers = "Content-Type: application/json\r\n";
        let post =
            async |path: &str, body: &str| request("POST", path, body, true, json_headers).await;
        let callback = "/pxe/proxmox/backup/complete/1";
        let webhook = r#"{"product":{"product":"pbs"}}"#;
        let secret = hmac::Key::new(hmac::HMAC_SHA256, token.as_bytes());
        let early_tag = URL_SAFE_NO_PAD.encode(
            hmac::sign(&secret, backup_completion_message(1).as_bytes()).as_ref(),
        );
        assert_eq!(
            post(&format!("{callback}/{early_tag}"), webhook).await.status,
            409
        );
        assert_eq!(post("/pxe/proxmox/answer", &payload).await.status, 404);
        let answer = post("/pxe/proxmox/backup/answer", &payload).await;
        assert_eq!(answer.status, 200, "{}", answer.body);
        assert!(answer.headers.contains("cache-control: no-store"));
        assert!(answer
            .body
            .contains("filter.ID_SERIAL_SHORT = \"[Dd][Ee][Mm][Oo]-01\""));
        assert!(!answer.body.contains("/dev/sda"));
        assert!(!answer.body.contains("auth-token"));
        assert!(!answer.body.contains(&token));
        let hook = format!("/pxe/proxmox/backup/hook/1/{key}");
        assert!(answer.body.contains(&hook));
        let url_prefix = format!("url = \"https://{server}:8443{callback}/");
        let tag = answer
            .body
            .lines()
            .find_map(|line| line.strip_prefix(&url_prefix)?.strip_suffix('"'))
            .unwrap();
        let completion = format!("{callback}/{tag}");
        let script = request("GET", &hook, "", true, "").await;
        assert_eq!(script.status, 200, "{}", script.body);
        assert!(script.body.contains("proxmox-backup-proxy.service"));
        assert!(script.body.contains("https://127.0.0.1:8007/"));
        assert!(
            !script.body.contains("pveproxy")
                && !script.body.contains("pveversion")
                && !script.body.contains("8006")
        );

        let query = "SELECT EXISTS(SELECT 1 FROM machine_events WHERE action_id=1 AND checkpoint=?1)";
        let seen = |checkpoint| {
            db.query_row(query, [checkpoint], |row| row.get::<_, bool>(0))
                .unwrap()
        };
        let ve_body = json!({"token": token}).to_string();
        for (path, body) in [
            ("/pxe/proxmox/complete/1".to_owned(), ve_body.as_str()),
            (callback.to_owned(), ve_body.as_str()),
            (format!("{callback}/{token}"), webhook),
            (format!("{callback}/{}", "A".repeat(43)), webhook),
            (format!("/pxe/proxmox/backup/complete/2/{tag}"), webhook),
            (format!("/pxe/proxmox/backup/complete/01/{tag}"), webhook),
            (completion.clone(), "[]"),
        ] {
            assert_eq!(post(&path, body).await.status, 404);
        }
        let foreign_peer = Ipv4Addr::new(192, 0, 2, 51);
        assert_eq!(
            request_from(foreign_peer, "POST", &completion, webhook, true, json_headers)
                .await
                .status,
            404
        );
        assert_eq!(
            request("POST", &completion, webhook, false, json_headers).await.status,
            404
        );
        assert!(!seen("os_first_boot_expected"));
        assert_eq!(post(&completion, webhook).await.status, 200);
        assert_eq!(post(&completion, webhook).await.status, 200);
        assert!(seen("os_first_boot_expected"));
        assert!(!seen("os_first_boot"));
        let headers = format!("Authorization: Bearer {token}\r\n");
        let signal = format!("/api/internal/checkpoint?mac={mac}&code=os_first_boot&ack=1");
        let first = request("POST", &signal, "", false, &headers).await;
        assert_eq!(first.body, "accepted\n");
        assert!(seen("os_first_boot"));
    }
}
