// SPDX-License-Identifier: LGPL-3.0-only

use super::super::tests::{account, assert_error, assert_same_keys, get, Bench, JSON, ORIGIN, ROOT};
use crate::web::{access::Permission, testing::RoutingReply};

const READER: &str = "lecteur";

fn bench() -> Bench {
    let bench = Bench::new();
    bench
        .database
        .open()
        .execute_batch(
            "INSERT INTO presets(id,name,description,distro,version_full,admin_user_login,
                                 admin_user_pwhash,admin_user_password_cipher,admin_user_pubkeys)
               VALUES(1,'Poste','Bureau','debian','13.7.0','exploitant','empreinte-fictive',
                      'chiffre-fictif','ssh-ed25519 cle-fictive'),
                     (2,'Libre','','ubuntu','24.04.1','exploitant',NULL,NULL,NULL);
             INSERT INTO machines(id,mac,status,preset_id)
               VALUES(1,'02:00:00:00:00:01','discovered',1);",
        )
        .unwrap();
    account(&bench, READER, &[Permission::PresetsRead]);
    bench
}

async fn send(bench: &Bench, user: &str, method: &str, path: &str, body: &str) -> RoutingReply {
    let headers = format!("{}{JSON}{ORIGIN}", bench.cookie(user));
    bench.send(method, path, &headers, body).await
}

#[tokio::test]
async fn aucun_secret_dans_un_modele() {
    let bench = bench();
    let list = get(&bench, ROOT, "/admin/api/presets").await;
    assert_same_keys(&list, include_str!("../../../../../console/contract/presets.json"));
    let shown = list.to_string();
    for secret in ["empreinte-fictive", "chiffre-fictif", "cle-fictive", "exploitant"] {
        assert!(!shown.contains(secret), "{secret} : {shown}");
    }

    // Un compte qui ne peut que consulter ne se voit proposer aucune action.
    let read_only = get(&bench, READER, "/admin/api/presets").await;
    assert!(read_only["presets"]
        .as_array()
        .unwrap()
        .iter()
        .all(|preset| preset["actions"].is_null()));
    let refused = send(&bench, READER, "DELETE", "/admin/api/presets/2", "{}").await;
    assert_error(&refused, 403, "forbidden");
}

#[tokio::test]
async fn un_modele_utilise_ne_se_supprime_pas() {
    let bench = bench();
    let used = send(&bench, ROOT, "DELETE", "/admin/api/presets/1", "{}").await;
    assert_error(&used, 409, "in_use");
    let removed = send(&bench, ROOT, "DELETE", "/admin/api/presets/2", "{}").await;
    assert_eq!(removed.status, 200, "{}", removed.body);
    let unknown = send(&bench, ROOT, "DELETE", "/admin/api/presets/2", "{}").await;
    assert_error(&unknown, 404, "not_found");
}

#[tokio::test]
async fn la_copie_refuse_un_nom_pris() {
    let bench = bench();
    let path = "/admin/api/presets/1/duplicate";
    let copied = send(&bench, ROOT, "POST", path, r#"{"name":"Poste bis"}"#).await;
    assert_eq!(copied.status, 201, "{}", copied.body);
    let taken = send(&bench, ROOT, "POST", path, r#"{"name":"Poste bis"}"#).await;
    assert_error(&taken, 409, "name_taken");
    let empty = send(&bench, ROOT, "POST", path, r#"{"name":"  "}"#).await;
    assert_error(&empty, 422, "invalid_name");
}
