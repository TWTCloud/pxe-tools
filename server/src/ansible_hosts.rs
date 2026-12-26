// SPDX-License-Identifier: LGPL-3.0-only
//! Le worker donne le nom d’un appareil à `ansible-playbook --limit`, qui attend un motif :
//! certains noms y désignent d’autres machines. app/worker.py les refuse aussi au lancement.

use rusqlite::Connection;

pub(crate) const RULE: &str =
    "Ansible lirait ce nom comme un groupe, un motif ou le serveur lui-même : choisissez-en un autre.";

/// Vrai pour un nom réservé par Ansible ou, Ansible activé, porté par un groupe de l’inventaire.
pub(crate) fn taken(db: &Connection, name: &str) -> rusqlite::Result<bool> {
    if matches!(name, "all" | "ungrouped" | "localhost" | "127.0.0.1") {
        return Ok(true);
    }
    // Ansible désactivé, un groupe noté à un ancien lancement n’a plus rien à protéger.
    if crate::setting(db, "ansible_enabled")? != "on" {
        return Ok(false);
    }
    // La console ne lit pas l’inventaire : le worker y note les groupes à chaque lancement.
    let groups: Vec<String> =
        serde_json::from_str(&crate::setting(db, "ansible_inventory_groups")?).unwrap_or_default();
    Ok(groups.iter().any(|group| group == name))
}

/// Vrai quand `--limit` désignerait autre chose que la seule machine nommée `name`.
pub(crate) fn names_other_hosts(db: &Connection, name: &str) -> rusqlite::Result<bool> {
    // Le worker retire les espaces autour du nom avant de le lancer.
    let name = name.trim();
    if name.is_empty() {
        return Ok(false);
    }
    // Une lettre d’un autre alphabet n’a pas de sens dans un motif.
    let literal = name
        .chars()
        .all(|character| character.is_alphanumeric() || "_.-".contains(character));
    Ok(!literal || taken(db, name)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_ansible_reads_as_something_else_is_recognised() {
        let db = Connection::open_in_memory().unwrap();
        db.execute_batch("CREATE TABLE settings(key TEXT PRIMARY KEY,value TEXT);")
            .unwrap();
        for name in [
            "all",
            " all ",
            "ungrouped",
            "localhost",
            "127.0.0.1",
            "web*",
            "a,b",
            "a:b",
            "web 01",
            "~web",
            "!x",
            "@x",
        ] {
            assert!(names_other_hosts(&db, name).unwrap(), "{name}");
        }
        for name in [
            "",
            "srv-01",
            "SRV-01",
            "pve_01.example.test",
            "All",
            "web",
            "café",
        ] {
            assert!(!names_other_hosts(&db, name).unwrap(), "{name}");
        }
    }

    #[test]
    fn an_inventory_group_is_reserved_only_while_ansible_is_enabled() {
        let db = Connection::open_in_memory().unwrap();
        db.execute_batch(
            "CREATE TABLE settings(key TEXT PRIMARY KEY,value TEXT);
             INSERT INTO settings VALUES('ansible_inventory_groups','[\"all\",\"web\"]');
             INSERT INTO settings VALUES('ansible_enabled','on');",
        )
        .unwrap();
        assert!(names_other_hosts(&db, "web").unwrap());
        assert!(!names_other_hosts(&db, "web-01").unwrap());

        db.execute(
            "UPDATE settings SET value='off' WHERE key='ansible_enabled'",
            [],
        )
        .unwrap();
        assert!(!names_other_hosts(&db, "web").unwrap());
        assert!(names_other_hosts(&db, "all").unwrap());
    }
}
