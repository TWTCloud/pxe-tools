// SPDX-License-Identifier: LGPL-3.0-only

//! Rights taken from the groups an identity provider passes on.
//!
//! An account is managed by groups while one of its identities comes from a provider whose
//! `AUTH_OIDC_<NOM>_GROUPS_CLAIM` is set. Its rights are then the union of the `group_rights`
//! that match the groups received at its last sign-in, compared as exact strings. They are
//! recalculated at each sign-in through that provider and whenever a mapping changes, so such
//! an account signs in only through its provider, never with a password. A break-glass account
//! has no identity, so groups never touch it.

use super::{access, oidc::SignIn};
use one_auth::Identity;
use rusqlite::{params, Connection, OptionalExtension, TransactionBehavior};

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

/// The groups received at the last sign-in, by identity.
pub(super) fn received(db: &Connection, identity_id: i64) -> rusqlite::Result<Vec<String>> {
    let mut statement =
        db.prepare("SELECT name FROM identity_groups WHERE identity_id=?1 ORDER BY rowid")?;
    let rows = statement.query_map([identity_id], |row| row.get(0))?;
    rows.collect()
}

/// After a sign-in through a provider that passes on groups: keeps `groups` for `identity` and
/// recalculates the rights of its account. An empty list takes away every right that came from
/// groups.
pub(super) fn sync(
    db: &mut Connection,
    identity: &Identity,
    groups: &[String],
    sign_in: &SignIn,
) -> rusqlite::Result<()> {
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let Some((identity_id, user_id, username)) = tx
        .query_row(
            "SELECT i.id,i.user_id,u.username FROM user_identities i JOIN users u ON u.id=i.user_id
             WHERE i.issuer=?1 AND i.subject=?2",
            params![identity.issuer, identity.subject],
            |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, i64>(1)?,
                    row.get::<_, String>(2)?,
                ))
            },
        )
        .optional()?
    else {
        return Ok(());
    };
    tx.execute(
        "DELETE FROM identity_groups WHERE identity_id=?1",
        [identity_id],
    )?;
    let mut insert =
        tx.prepare("INSERT OR IGNORE INTO identity_groups(identity_id,name) VALUES(?1,?2)")?;
    for group in groups {
        insert.execute(params![identity_id, group])?;
    }
    drop(insert);
    if apply(&tx, user_id, sign_in)? == Some(true) {
        access::record_as(&tx, &username, "account.group_rights", &username)?;
    }
    tx.commit()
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
/// groups of its last sign-in.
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
