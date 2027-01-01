// SPDX-License-Identifier: AGPL-3.0-only

use super::*;
use crate::{
    install,
    monitoring::Catalog,
    web::{access, activity::View, testing::DatabaseFile},
};
use hyper::Method;

const MAC: &str = "02:00:00:00:00:07";
const SEED: &str = r#"INSERT INTO settings(key,value) VALUES('ansible_enabled','on');
    INSERT INTO users(username,password_hash,is_admin) VALUES('admin','unused',1);
    INSERT INTO machines(id,mac,hostname,status,boot_arch) VALUES(7,'02:00:00:00:00:07','srv-demo','discovered','amd64');"#;

fn catalog() -> Catalog {
    serde_json::from_str(include_str!("../../checkpoints.json")).unwrap()
}

fn schedule(file: &DatabaseFile) -> (i64, String) {
    let mut db = file.open();
    let tx = db.transaction().unwrap();
    let plan = json!({"hostname": "srv-demo", "distro": "debian", "codename": "trixie"});
    let action = record_plan(&tx, 7, "admin", None, plan, None, false).unwrap();
    tx.commit().unwrap();
    let token = db
        .query_row("SELECT token FROM actions WHERE id=?1", [action], |row| row.get(0))
        .unwrap();
    (action, token)
}

fn start(file: &DatabaseFile) -> (i64, String, i64) {
    let (action, token) = schedule(file);
    let db = file.open();
    let machine = install::machine(&db, MAC, false).unwrap().unwrap();
    let installation = install::start_row(&db, &machine, Some(action)).unwrap();
    install::recompute(&db, action).unwrap();
    (action, token, installation)
}

fn close(file: &DatabaseFile, path: &str) {
    let db = file.open();
    let admin = access::account(&db, "admin", false).unwrap().unwrap();
    let reply = View::for_route(path)
        .unwrap()
        .serve(&db, &file.0, (path, ""), 1, &catalog(), &admin)
        .unwrap();
    assert_eq!(reply.status(), StatusCode::SEE_OTHER);
}

fn correct(file: &DatabaseFile, status: &str) {
    let db = file.open();
    let admin = access::account(&db, "admin", false).unwrap().unwrap();
    let body = format!("status={status}");
    let reply = route("/admin/inventaire/7/status")
        .unwrap()
        .serve(&db, &file.0, &Method::POST, Some(body.as_bytes()), &admin, None)
        .unwrap();
    assert_eq!(reply.status(), StatusCode::SEE_OTHER);
}

fn end(file: &DatabaseFile, token: &str, status: &str) -> u16 {
    install::end(
        &mut file.open(),
        true,
        MAC,
        token,
        install::EndReport {
            status,
            expect_first_boot: true,
            ..Default::default()
        },
    )
    .unwrap()
    .0
}

type States = (String, String, bool, String, Option<String>);

// Appareil, action et sa date de fin, puis dernière installation.
fn states(file: &DatabaseFile, action: i64) -> States {
    file.open()
        .query_row(
            "SELECT m.status,a.status,a.ended_at IS NOT NULL,i.install_status,i.ansible_status
             FROM actions a JOIN machines m ON m.id=a.machine_id JOIN installations i ON i.action_id=a.id
             WHERE a.id=?1 ORDER BY i.id DESC LIMIT 1",
            [action],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?, row.get(4)?)),
        )
        .unwrap()
}

fn expected(machine: &str, action: &str, ended: bool, install: &str, ansible: Option<&str>) -> States {
    (machine.into(), action.into(), ended, install.into(), ansible.map(Into::into))
}

fn closing_routes(action: i64, installation: i64) -> [String; 2] {
    [
        format!("/actions/{action}/force-complete"),
        format!("/installations/{installation}/cancel"),
    ]
}

#[test]
fn fin_acceptee_apres_cloture() {
    for route in 0..2 {
        let file = DatabaseFile::new(SEED);
        let (action, token, installation) = start(&file);
        close(&file, &closing_routes(action, installation)[route]);
        assert_eq!(states(&file, action), expected("installing", "cancelled", true, "aborted", None));

        assert_eq!(end(&file, &token, "success"), 200);
        assert_eq!(states(&file, action), expected("installed", "running", false, "success", Some("pending")));
        assert_eq!(end(&file, &token, "success"), 200);

        let receipt = install::checkpoint(
            &mut file.open(),
            &catalog(),
            install::Checkpoint {
                token: &token,
                mac: MAC,
                code: "os_first_boot",
                level: "",
                acknowledge: true,
                request_id: None,
                ip: Ipv4Addr::new(192, 0, 2, 10).into(),
                proxy_headers_seen: false,
                body: b"",
            },
        )
        .unwrap();
        assert_eq!(receipt, "accepted\n");
        assert!(crate::worker::ansible::dispatch_installation(&file.open(), &file.0, true, true, |_| {
            panic!("aucun rôle à exécuter")
        })
        .unwrap());
        assert_eq!(states(&file, action), expected("installed", "success", true, "success", Some("no_role")));

        for status in ["failed", "aborted"] {
            let file = DatabaseFile::new(SEED);
            let (action, token, installation) = start(&file);
            close(&file, &closing_routes(action, installation)[route]);
            assert_eq!(end(&file, &token, status), 200);
            assert_eq!(states(&file, action), expected("failed", "failed", true, status, None));
            assert_eq!(end(&file, &token, "success"), 409);
        }
    }
}

#[test]
fn fin_refusee_apres_correction_d_etat() {
    for closed_first in [false, true] {
        for target in ["installing", "installed", "discovered"] {
            let file = DatabaseFile::new(SEED);
            let (action, token, installation) = start(&file);
            if closed_first {
                close(&file, &closing_routes(action, installation)[0]);
            }
            correct(&file, target);
            for status in ["success", "failed"] {
                assert_eq!(end(&file, &token, status), 409, "{target}, clôture={closed_first}");
            }
            assert_eq!(states(&file, action), expected(target, "cancelled", true, "aborted", None));
        }
    }
}

#[test]
fn fin_refusee_apres_annulation() {
    for path in ["cancel", "force-complete"] {
        let file = DatabaseFile::new(SEED);
        let (action, token) = schedule(&file);
        close(&file, &format!("/actions/{action}/{path}"));
        assert_eq!(end(&file, &token, "success"), 409);
        // Même si l’appareil est ensuite déclaré en cours d’installation.
        correct(&file, "installing");
        assert_eq!(end(&file, &token, "success"), 409);
    }
}

#[test]
fn fin_refusee_apres_une_operation_plus_recente() {
    let file = DatabaseFile::new(SEED);
    let (old, old_token, installation) = start(&file);
    close(&file, &closing_routes(old, installation)[0]);
    correct(&file, "discovered");
    let (new, new_token, _) = start(&file);
    assert_eq!(end(&file, &old_token, "success"), 409);
    assert_eq!(states(&file, new), expected("installing", "running", false, "in_progress", None));
    assert_eq!(end(&file, &new_token, "success"), 200);

    // Sans correction d’état : l’action plus récente suffit à refuser la fin.
    let file = DatabaseFile::new(SEED);
    let (old, token, installation) = start(&file);
    close(&file, &closing_routes(old, installation)[1]);
    file.open()
        .execute("INSERT INTO actions(machine_id,type,status,token) VALUES(7,'disktest','cancelled','autre')", [])
        .unwrap();
    assert_eq!(end(&file, &token, "success"), 409);
    assert_eq!(states(&file, old), expected("installing", "cancelled", true, "aborted", None));
}
