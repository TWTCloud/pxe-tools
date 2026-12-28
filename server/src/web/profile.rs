// SPDX-License-Identifier: AGPL-3.0-only

use super::{
    access::{self, Account},
    admin::escape,
    oidc::{self, SignIn},
    sessions::{self, Sessions},
    ui::{self, ConsoleSection},
    ErrorBox, Reply,
};
use crate::connect;
use hyper::StatusCode;
use rusqlite::{params, Connection, OpenFlags, TransactionBehavior};
use std::{fmt::Write, path::Path};

pub(super) const ROUTE: &str = "/admin/profile";
const UPDATED: &str = "/admin/profile?password=updated";
const LAST_BREAK_GLASS: &str = "Votre compte est le dernier compte de secours : il doit garder son mot de passe et aucune identité liée. Créez d’abord un autre administrateur avec mot de passe, puis liez votre fournisseur d’identité à un compte personnel.";

enum Notice<'a> {
    Status(&'a str),
    Error(&'a str),
}

/// How a local account signs in.
pub(super) struct Methods {
    pub(super) password: bool,
    pub(super) break_glass: bool,
    pub(super) last_break_glass: bool,
    pub(super) issuers: Vec<String>,
}

impl Methods {
    pub(super) fn password_usable(&self, sign_in: &SignIn) -> bool {
        self.password && (sign_in.local_enabled() || self.break_glass)
    }
}

pub(super) fn methods(db: &Connection, id: i64) -> rusqlite::Result<Methods> {
    let (password, break_glass) = db.query_row(
        &format!(
            "SELECT COALESCE(u.managed_password_hash,u.password_hash) LIKE '$2%',{} FROM users u WHERE u.id=?1",
            access::BREAK_GLASS
        ),
        [id],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    let mut statement = db.prepare("SELECT issuer FROM user_identities WHERE user_id=?1 ORDER BY id")?;
    let issuers = statement
        .query_map([id], |row| row.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    Ok(Methods {
        password,
        break_glass,
        last_break_glass: access::last_break_glass(db, id)?,
        issuers,
    })
}

pub(super) fn page(
    db: &Connection,
    account: &Account,
    query: &str,
    sign_in: &SignIn,
) -> Result<Reply, ErrorBox> {
    let notice = form_urlencoded::parse(query.as_bytes()).find_map(|(key, value)| {
        match (key.as_ref(), value.as_ref()) {
            ("password", "updated") if !account.is_external() => Some(Notice::Status(
                "Mot de passe modifié. Vos autres sessions ont été fermées.",
            )),
            ("identity", "linked") => Some(Notice::Status(
                "Identité liée. Vous pouvez désormais vous connecter avec ce fournisseur.",
            )),
            ("identity", "linked-elsewhere") => Some(Notice::Error(
                "Cette identité est déjà liée à un autre compte TWT Deploy.",
            )),
            ("identity", "last-break-glass") => Some(Notice::Error(LAST_BREAK_GLASS)),
            ("identity", "wrong-password") => Some(Notice::Error(
                "Mot de passe incorrect : aucune identité n’a été liée.",
            )),
            _ => None,
        }
    });
    render(db, account, notice, sign_in)
}

fn render(
    db: &Connection,
    account: &Account,
    notice: Option<Notice>,
    sign_in: &SignIn,
) -> Result<Reply, ErrorBox> {
    let local = match account.id.filter(|_| !account.is_external()) {
        Some(id) => Some(methods(db, id)?),
        None => None,
    };
    let mut html = String::from(
        r#"<div class="panel-stack profile-settings"><section class="panel"><h2>Identité</h2>
<dl class="wizard-summary"><dt>Identifiant</dt><dd>"#,
    );
    escape(&mut html, &account.username);
    html.push_str("</dd><dt>Connexion</dt><dd>");
    match &local {
        None if account.is_external() => html.push_str("Authentik"),
        None => html.push_str("Compte local"),
        Some(methods) => {
            let mut names: Vec<&str> = methods.issuers.iter().map(|issuer| sign_in.label_for(issuer)).collect();
            if methods.password {
                names.insert(0, "Mot de passe");
            }
            escape(&mut html, &names.join(", "));
            if methods.break_glass {
                html.push_str(" (compte de secours)");
            }
        }
    }
    html.push_str("</dd></dl></section>");
    if account.id.is_some() {
        write!(html, r#"<section class="panel"><h2>Jetons d’API</h2><p>Gérez les accès à l’API créés avec votre compte.</p>
<a class="button button--quiet" href="{}">Mes jetons d’API</a></section>"#, access::PERSONAL_TOKENS)?;
    }
    match notice {
        Some(Notice::Error(message)) => {
            html.push_str(r#"<p class="profile-feedback profile-feedback--error" role="alert">"#);
            escape(&mut html, message);
            html.push_str("</p>");
        }
        Some(Notice::Status(message)) => {
            html.push_str(r#"<p class="profile-feedback" role="status">"#);
            escape(&mut html, message);
            html.push_str("</p>");
        }
        None => {}
    }
    match &local {
        None if account.is_external() => html.push_str(r#"<section class="panel"><h2>Mot de passe</h2><p>Votre mot de passe et votre session sont gérés par Authentik.</p></section>"#),
        Some(methods) if !methods.password => html.push_str(r#"<section class="panel"><h2>Mot de passe</h2><p>Votre compte se connecte par un fournisseur d’identité et n’a pas de mot de passe TWT Deploy.</p></section>"#),
        Some(methods) if !sign_in.local_enabled() && !methods.break_glass => html.push_str(r#"<section class="panel"><h2>Mot de passe</h2><p>La connexion par mot de passe est réservée aux comptes de secours. Connectez-vous avec votre fournisseur d’identité.</p></section>"#),
        _ => write!(html, r#"<section class="panel"><h2>Mot de passe</h2>
<form class="form-stack" method="post" action="{ROUTE}">
<div class="field"><label for="current-password">Mot de passe actuel</label><input id="current-password" name="current" type="password" autocomplete="current-password" required></div>
<div class="field"><label for="new-password">Nouveau mot de passe</label><input id="new-password" name="password" type="password" autocomplete="new-password" minlength="12" maxlength="72" required aria-describedby="password-help"><small id="password-help">Au moins 12 caractères. Les autres sessions seront fermées après l’enregistrement.</small></div>
<div class="field"><label for="confirm-password">Confirmer le nouveau mot de passe</label><input id="confirm-password" name="confirm" type="password" autocomplete="new-password" minlength="12" maxlength="72" required></div>
<div class="form-actions"><button>Modifier le mot de passe</button></div>
</form></section>"#)?,
    }
    if let Some(methods) = local.as_ref().filter(|_| sign_in.enabled()) {
        html.push_str(r#"<section class="panel"><h2>Fournisseurs d’identité</h2>"#);
        if methods.issuers.is_empty() {
            html.push_str("<p>Aucune identité n’est liée à votre compte.</p>");
        } else {
            html.push_str("<p>Vous pouvez vous connecter avec : ");
            let labels: Vec<&str> = methods.issuers.iter().map(|issuer| sign_in.label_for(issuer)).collect();
            escape(&mut html, &labels.join(", "));
            html.push_str(".</p>");
        }
        if methods.last_break_glass {
            html.push_str("<p>");
            escape(&mut html, LAST_BREAK_GLASS);
            html.push_str("</p>");
        } else {
            let unlinked: Vec<_> = sign_in
                .providers()
                .iter()
                .filter(|provider| !methods.issuers.iter().any(|issuer| provider.issued(issuer)))
                .collect();
            if let Some(first) = unlinked.first().filter(|_| methods.password_usable(sign_in)) {
                write!(
                    html,
                    r#"<form class="form-stack" method="post" action="{}{}"><p>Confirmez votre mot de passe : la liaison vous renvoie vers le fournisseur, puis ici.</p>
<div class="field"><label for="link-password">Mot de passe actuel</label><input id="link-password" name="current" type="password" autocomplete="current-password" required></div><div class="form-actions">"#,
                    oidc::LINK_PREFIX,
                    first.name
                )?;
                for provider in &unlinked {
                    write!(html, r#"<button class="button--quiet" formaction="{}{}">Lier mon compte "#, oidc::LINK_PREFIX, provider.name)?;
                    escape(&mut html, &provider.label);
                    html.push_str("</button>");
                }
                html.push_str("</div></form>");
                let with_groups: Vec<&str> = unlinked
                    .iter()
                    .filter(|provider| provider.groups)
                    .map(|provider| provider.label.as_str())
                    .collect();
                if !with_groups.is_empty() {
                    html.push_str("<p>");
                    escape(&mut html, &with_groups.join(", "));
                    html.push_str(" transmet vos groupes : une fois votre compte lié, vos droits seront ceux de vos groupes, recalculés à chaque connexion, et remplaceront vos droits actuels. Vous vous connecterez alors par ce fournisseur, plus par mot de passe.</p>");
                }
            } else if !unlinked.is_empty() {
                html.push_str("<p>Pour ajouter un fournisseur, connectez-vous avec lui depuis la page de connexion : TWT Deploy vous donnera un code à transmettre à un administrateur, qui le liera à votre compte.</p>");
            }
        }
        html.push_str("</section>");
    }
    html.push_str("</div>");
    Ok(ui::page(ConsoleSection::Profile, "Mon profil", &html))
}

fn password_error(
    db: &Connection,
    account: &Account,
    sign_in: &SignIn,
    status: StatusCode,
    message: &str,
) -> Result<Reply, ErrorBox> {
    let mut response = render(db, account, Some(Notice::Error(message)), sign_in)?;
    *response.status_mut() = status;
    Ok(response)
}

pub(super) fn change_password(
    db: &Connection,
    path: &Path,
    account: &Account,
    body: &[u8],
    sessions: &Sessions,
    token: Option<&str>,
    sign_in: &SignIn,
) -> Result<Reply, ErrorBox> {
    if account.id.is_none() || account.is_external() {
        return Ok(access::denied());
    }
    let invalid = |message| password_error(db, account, sign_in, StatusCode::UNPROCESSABLE_ENTITY, message);
    let (mut current, mut password, mut confirm) = (None, None, None);
    for (name, value) in form_urlencoded::parse(body) {
        let field = match name.as_ref() {
            "current" => &mut current,
            "password" => &mut password,
            "confirm" => &mut confirm,
            _ => return invalid("Formulaire invalide."),
        };
        if field.replace(value).is_some() {
            return invalid("Formulaire invalide.");
        }
    }
    let (Some(current), Some(password), Some(confirm)) = (current, password, confirm) else {
        return invalid("Renseignez les trois champs du formulaire.");
    };
    Ok(match update_password(db, path, account, &current, &password, &confirm, sessions, token)? {
        PasswordChange::Denied => access::denied(),
        PasswordChange::Refused(status, _, message) => {
            return password_error(db, account, sign_in, status, message)
        }
        PasswordChange::Changed(Some(token)) => sessions::cookie(&token, UPDATED),
        PasswordChange::Changed(None) => sessions::cookie("", "/login"),
    })
}

pub(super) enum PasswordChange {
    Denied,
    /// Statut, champ en cause et message.
    Refused(StatusCode, &'static str, &'static str),
    /// Le jeton de la session rouverte ; absent si elle n’a pas pu l’être.
    Changed(Option<String>),
}

/// Les règles du changement de mot de passe, communes à la page et à l’API.
#[allow(clippy::too_many_arguments)]
pub(super) fn update_password(
    db: &Connection,
    path: &Path,
    account: &Account,
    current: &str,
    password: &str,
    confirm: &str,
    sessions: &Sessions,
    token: Option<&str>,
) -> Result<PasswordChange, ErrorBox> {
    let Some(id) = account.id.filter(|_| !account.is_external()) else {
        return Ok(PasswordChange::Denied);
    };
    let invalid = |field, message| {
        Ok(PasswordChange::Refused(StatusCode::UNPROCESSABLE_ENTITY, field, message))
    };
    if password != confirm {
        return invalid("confirm", "Les deux saisies du nouveau mot de passe diffèrent.");
    }
    if password.chars().count() < 12
        || password.len() > 72
        || password.contains('\0')
        || password == current
    {
        return invalid("password", "Choisissez un mot de passe différent, d’au moins 12 caractères et de 72 octets maximum.");
    }
    let Some((old_hash, epoch)) = sessions::credential(db, &account.username)? else {
        return Ok(PasswordChange::Denied);
    };
    if !bcrypt::verify(current.as_bytes(), &old_hash).unwrap_or(false) {
        return invalid("current", "Le mot de passe actuel est incorrect.");
    }
    let idle_minutes = sessions::idle_minutes(db)?;
    let hash = bcrypt::hash(password.as_bytes(), bcrypt::DEFAULT_COST)?;
    let mut write = connect(path, OpenFlags::SQLITE_OPEN_READ_WRITE)?;
    let tx = write.transaction_with_behavior(TransactionBehavior::Immediate)?;
    if tx.execute(
        "UPDATE users SET managed_password_hash=?2,password_hash='!',session_epoch=session_epoch+1
         WHERE id=?1 AND enabled=1 AND external=0 AND session_epoch=?3
           AND COALESCE(managed_password_hash,password_hash)=?4",
        params![id, hash, epoch, old_hash],
    )? != 1
    {
        return Ok(PasswordChange::Refused(
            StatusCode::CONFLICT,
            "",
            "Le compte a changé. Rechargez la page et réessayez.",
        ));
    }
    access::record(&tx, account, "account.password_change", &account.username)?;
    tx.commit()?;
    Ok(PasswordChange::Changed(
        sessions
            .issue(account.username.clone(), &hash, epoch + 1, idle_minutes, token)
            .ok(),
    ))
}
