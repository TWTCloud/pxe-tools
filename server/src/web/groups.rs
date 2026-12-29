// SPDX-License-Identifier: AGPL-3.0-only

//! Rights taken from the groups an identity provider passes on.
//!
//! An account is managed by groups while one of its identities comes from a provider whose
//! `AUTH_OIDC_<NOM>_GROUPS_CLAIM` is set. Its rights are then the union of the `group_rights`
//! that match the groups confirmed during sign-in, compared as exact strings. They are
//! recalculated at sign-in and whenever a mapping changes. A break-glass account has no
//! linked identity.

use super::{access, oidc::SignIn};
use one_auth::Identity;
use rusqlite::{params, Connection};

pub(super) struct Mapping {
    pub(super) id: i64,
    pub(super) issuer: String,
    pub(super) name: String,
    pub(super) admin: bool,
    pub(super) permissions: i64,
}

pub(super) fn mappings(db: &Connection) -> rusqlite::Result<Vec<Mapping>> {
    let mut statement = db.prepare(
        "SELECT id,issuer,name,is_admin,permissions FROM group_rights ORDER BY issuer,name",
    )?;
    let rows = statement.query_map([], |row| {
        Ok(Mapping {
            id: row.get(0)?,
            issuer: row.get(1)?,
            name: row.get(2)?,
            admin: row.get(3)?,
            permissions: row.get(4)?,
        })
    })?;
    rows.collect()
}

/// The groups last confirmed for the account, by identity.
pub(super) fn received(db: &Connection, identity_id: i64) -> rusqlite::Result<Vec<String>> {
    let mut statement =
        db.prepare("SELECT name FROM identity_groups WHERE identity_id=?1 ORDER BY rowid")?;
    let rows = statement.query_map([identity_id], |row| row.get(0))?;
    rows.collect()
}

/// The linked identities that must confirm their groups during sign-in.
pub(super) fn sources(
    db: &Connection,
    user_id: i64,
    sign_in: &SignIn,
) -> rusqlite::Result<Vec<(String, String)>> {
    let mut statement =
        db.prepare("SELECT issuer,subject FROM user_identities WHERE user_id=?1 ORDER BY id")?;
    let mut identities = statement
        .query_map([user_id], |row| Ok((row.get(0)?, row.get(1)?)))?
        .collect::<rusqlite::Result<Vec<(String, String)>>>()?;
    identities.retain(|(issuer, _)| sign_in.reads_groups(issuer));
    Ok(identities)
}

/// Replaces the stored groups of the identities just confirmed and recalculates the rights of
/// the account in the caller's transaction. A sign-in confirms every identity of the account.
pub(super) fn sync(
    db: &Connection,
    user_id: i64,
    username: &str,
    confirmed: &[(Identity, Vec<String>)],
    sign_in: &SignIn,
) -> rusqlite::Result<()> {
    let mut insert = db.prepare(
        "INSERT OR IGNORE INTO identity_groups(identity_id,name)
         SELECT id,?4 FROM user_identities WHERE user_id=?1 AND issuer=?2 AND subject=?3",
    )?;
    for (identity, groups) in confirmed {
        db.execute(
            "DELETE FROM identity_groups WHERE identity_id IN
               (SELECT id FROM user_identities WHERE user_id=?1 AND issuer=?2 AND subject=?3)",
            params![user_id, identity.issuer, identity.subject],
        )?;
        for group in groups {
            insert.execute(params![user_id, identity.issuer, identity.subject, group])?;
        }
    }
    if apply(db, user_id, sign_in)? == Some(true) {
        access::record_as(db, username, "account.group_rights", username)?;
    }
    Ok(())
}

/// Whether the account `username` takes its rights from its groups.
pub(super) fn manages(db: &Connection, username: &str, sign_in: &SignIn) -> rusqlite::Result<bool> {
    let mut statement = db.prepare(
        "SELECT i.issuer FROM user_identities i JOIN users u ON u.id=i.user_id WHERE u.username=?1",
    )?;
    let issuers = statement
        .query_map([username], |row| row.get::<_, String>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(issuers.iter().any(|issuer| sign_in.reads_groups(issuer)))
}

/// Sets the rights of `user_id` from its groups if the account is managed by groups. Returns
/// `None` when it is not, otherwise whether its rights changed.
pub(super) fn apply(
    db: &Connection,
    user_id: i64,
    sign_in: &SignIn,
) -> rusqlite::Result<Option<bool>> {
    let mut statement = db.prepare("SELECT id,issuer FROM user_identities WHERE user_id=?1")?;
    let (managed, unmanaged): (Vec<_>, Vec<_>) = statement
        .query_map([user_id], |row| {
            Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?
        .into_iter()
        .partition(|(_, issuer)| sign_in.reads_groups(issuer));
    // Groups kept from a provider that no longer passes them on would come back, stale, if the
    // setting returned: rights set by hand in the meantime would be overridden by them.
    for (identity_id, _) in &unmanaged {
        db.execute(
            "DELETE FROM identity_groups WHERE identity_id=?1",
            [identity_id],
        )?;
    }
    if managed.is_empty() {
        return Ok(None);
    }
    let (mut admin, mut permissions) = (false, 0_i64);
    let mut granted = db.prepare(
        "SELECT r.is_admin,r.permissions FROM group_rights r JOIN identity_groups g ON g.name=r.name
         WHERE g.identity_id=?1 AND r.issuer=?2",
    )?;
    for (identity_id, issuer) in &managed {
        let rows = granted
            .query_map(params![identity_id, issuer.trim_end_matches('/')], |row| {
                Ok((row.get::<_, bool>(0)?, row.get::<_, i64>(1)?))
            })?;
        for row in rows {
            let (is_admin, rights) = row?;
            admin |= is_admin;
            permissions |= rights;
        }
    }
    let changed = db.execute(
        "UPDATE users SET is_admin=?2,permissions=?3 WHERE id=?1 AND (is_admin<>?2 OR permissions<>?3)",
        params![user_id, admin, permissions],
    )? == 1;
    if changed {
        access::narrow_tokens(db, user_id)?;
    }
    Ok(Some(changed))
}

/// After a mapping changed: recalculates every account managed by groups at once, from the
/// groups last confirmed for that account.
pub(super) fn apply_all(db: &Connection, sign_in: &SignIn) -> rusqlite::Result<()> {
    let mut statement = db.prepare("SELECT DISTINCT user_id FROM user_identities")?;
    let users = statement
        .query_map([], |row| row.get::<_, i64>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    for user_id in users {
        apply(db, user_id, sign_in)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::web::testing::database;
    use one_auth::AuthSettings;
    use std::collections::HashMap;

    fn fixture() -> (Connection, SignIn) {
        let client_secret = crate::random_token().unwrap();
        let variables = HashMap::from([
            ("AUTH_OIDC_PROVIDERS", "alpha,beta,other"),
            ("AUTH_OIDC_ALPHA_ISSUER", "https://alpha.example.test/"),
            ("AUTH_OIDC_ALPHA_CLIENT_ID", "console"),
            ("AUTH_OIDC_ALPHA_CLIENT_SECRET", client_secret.as_str()),
            ("AUTH_OIDC_ALPHA_GROUPS_CLAIM", "groups"),
            ("AUTH_OIDC_BETA_ISSUER", "https://beta.example.test"),
            ("AUTH_OIDC_BETA_CLIENT_ID", "console"),
            ("AUTH_OIDC_BETA_CLIENT_SECRET", client_secret.as_str()),
            ("AUTH_OIDC_BETA_GROUPS_CLAIM", "groups"),
            ("AUTH_OIDC_OTHER_ISSUER", "https://other.example.test"),
            ("AUTH_OIDC_OTHER_CLIENT_ID", "console"),
            ("AUTH_OIDC_OTHER_CLIENT_SECRET", client_secret.as_str()),
        ]);
        let sign_in = SignIn::new(AuthSettings::from_vars(|name| {
            variables.get(name).map(ToString::to_string)
        }));
        assert!(sign_in.enabled());
        let db = database();
        db.execute_batch(
            "INSERT INTO users(id,username,password_hash,is_admin) VALUES
                (1,'operator','!',0),(2,'local-admin','$2-fixture',1);
             INSERT INTO user_identities(id,user_id,issuer,subject) VALUES
                (1,1,'https://alpha.example.test/','alpha-user'),
                (2,1,'https://beta.example.test','beta-user'),
                (3,1,'https://other.example.test','other-user');
             INSERT INTO group_rights(issuer,name,is_admin,permissions) VALUES
                ('https://alpha.example.test','admins',1,0),
                ('https://alpha.example.test','operators',0,8),
                ('https://beta.example.test','operators',0,1);",
        )
        .unwrap();
        (db, sign_in)
    }

    fn groups(issuer: &str, subject: &str, names: &[&str]) -> (Identity, Vec<String>) {
        (
            Identity {
                issuer: issuer.to_owned(),
                subject: subject.to_owned(),
                email: None,
                email_verified: false,
            },
            names.iter().map(|name| (*name).to_owned()).collect(),
        )
    }

    fn rights(db: &Connection) -> (bool, i64) {
        db.query_row(
            "SELECT is_admin,permissions FROM users WHERE id=1",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap()
    }

    #[test]
    fn confirmed_groups_combine_the_rights_of_linked_providers() {
        let (mut db, sign_in) = fixture();
        let alpha = groups("https://alpha.example.test/", "alpha-user", &["operators"]);
        let beta = groups("https://beta.example.test", "beta-user", &["operators"]);
        assert_eq!(
            sources(&db, 1, &sign_in).unwrap(),
            [
                (alpha.0.issuer.clone(), alpha.0.subject.clone()),
                (beta.0.issuer.clone(), beta.0.subject.clone()),
            ]
        );
        let tx = db.transaction().unwrap();
        sync(&tx, 1, "operator", &[alpha, beta], &sign_in).unwrap();
        tx.commit().unwrap();
        assert_eq!(rights(&db), (false, 9));
        assert!(access::last_break_glass(&db, 2).unwrap());
    }

    #[test]
    fn confirming_fewer_groups_reduces_the_accounts_rights_and_tokens() {
        let (mut db, sign_in) = fixture();
        db.execute_batch(
            "UPDATE users SET is_admin=1 WHERE id=1;
             INSERT INTO identity_groups(identity_id,name) VALUES (1,'admins'),(2,'operators');
             INSERT INTO api_tokens(user_id,name,secret_hash,scopes,expires_at)
                 VALUES (1,'fixture',zeroblob(32),9,unixepoch()+60);",
        )
        .unwrap();
        let alpha = groups("https://alpha.example.test/", "alpha-user", &[]);
        let beta = groups("https://beta.example.test", "beta-user", &["operators"]);
        let tx = db.transaction().unwrap();
        sync(&tx, 1, "operator", &[alpha, beta], &sign_in).unwrap();
        tx.commit().unwrap();
        assert_eq!(rights(&db), (false, 1));
        let scopes = db
            .query_row("SELECT scopes FROM api_tokens", [], |row| {
                row.get::<_, i64>(0)
            })
            .unwrap();
        assert_eq!(scopes, 1);
    }

    #[test]
    fn linking_an_identity_keeps_the_rights_and_tokens_already_confirmed() {
        let (mut db, sign_in) = fixture();
        db.execute_batch(
            "UPDATE users SET is_admin=1 WHERE id=1;
             INSERT INTO identity_groups(identity_id,name) VALUES (1,'admins'),(2,'former');
             INSERT INTO api_tokens(user_id,name,secret_hash,scopes,expires_at)
                 VALUES (1,'fixture',zeroblob(32),9,unixepoch()+60);",
        )
        .unwrap();
        let beta = groups("https://beta.example.test", "beta-user", &["operators"]);
        let tx = db.transaction().unwrap();
        sync(&tx, 1, "operator", &[beta], &sign_in).unwrap();
        apply_all(&tx, &sign_in).unwrap();
        tx.commit().unwrap();
        assert_eq!(received(&db, 1).unwrap(), ["admins"]);
        assert_eq!(received(&db, 2).unwrap(), ["operators"]);
        assert_eq!(rights(&db), (true, 1));
        let scopes: i64 = db
            .query_row("SELECT scopes FROM api_tokens", [], |row| row.get(0))
            .unwrap();
        assert_eq!(scopes, 9);
        assert!(access::last_break_glass(&db, 2).unwrap());
    }
}
