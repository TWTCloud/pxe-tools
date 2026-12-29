// SPDX-License-Identifier: AGPL-3.0-only

use super::{
    accept, admin::escape, console_api, jobs::json_reply, setup::redirect, ui::page, ui::ConsoleSection, ErrorBox, Reply, Site,
};
use hyper::{body::Bytes, StatusCode};
use rusqlite::Connection;
use serde_json::{json, Value};
use std::{
    collections::BTreeMap,
    fs::{self, File, OpenOptions},
    io::{self, Read, Write},
    net::{Ipv4Addr, SocketAddr},
    os::unix::fs::OpenOptionsExt,
    path::Path,
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::{
    net::{TcpListener, TcpSocket},
    sync::mpsc::UnboundedSender,
    task::JoinHandle,
    time::{sleep_until, Instant},
};

pub(super) const ROUTE: &str = "/settings/console";
/// The state and the confirmation of the trial, for the React console.
pub(super) const API: &str = "/settings/console/trial";
const TRIAL_DURATION: Duration = Duration::from_secs(120);
const FILE: &str = "console-https-port";

fn parse(value: &str) -> Option<u16> {
    value.parse().ok().filter(|port| *port != 0)
}

pub(crate) fn configured(config: &Path) -> Result<u16, ErrorBox> {
    let file = match OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(config.with_file_name(FILE))
    {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            return super::port("PXE_HTTPS_PORT", 443);
        }
        Err(error) => return Err(error.into()),
    };
    let metadata = file.metadata()?;
    if !metadata.is_file() || metadata.len() > 6 {
        return Err("Invalid HTTPS console port file".into());
    }
    let mut value = String::new();
    file.take(7).read_to_string(&mut value)?;
    parse(value.trim()).ok_or_else(|| "Invalid HTTPS console port".into())
}

pub(crate) fn set_configured(config: &Path, value: &str) -> Result<(), ErrorBox> {
    let port = parse(value).ok_or("Choisissez un port entre 1 et 65535.")?;
    if port == super::port("PXE_HTTP_PORT", 80)? {
        return Err("Ce port est utilisé pour le démarrage PXE en HTTP.".into());
    }
    persist(config, port)
}

fn persist(config: &Path, port: u16) -> Result<(), ErrorBox> {
    let temporary =
        config.with_file_name(format!(".console-https-port-{}", crate::random_token()?));
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&temporary)?;
    let result = (|| {
        writeln!(file, "{port}")?;
        file.sync_all()?;
        fs::rename(&temporary, config.with_file_name(FILE))
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temporary);
    } else if let Some(directory) = config.parent() {
        if let Err(error) = File::open(directory).and_then(|file| file.sync_all()) {
            eprintln!("Unable to flush the console port configuration directory: {error}");
        }
    }
    Ok(result?)
}

pub(super) struct ConsolePort(Mutex<State>, UnboundedSender<ErrorBox>);

pub(super) struct View {
    pub(super) port: u16,
    pub(super) trial: Option<TrialView>,
}

pub(super) struct TrialView {
    pub(super) port: u16,
    pub(super) mine: bool,
    pub(super) seconds_left: u64,
}

struct State {
    http: ListenerSet,
    active: ListenerSet,
    trial: Option<Trial>,
}

struct ListenerSet {
    port: u16,
    listeners: BTreeMap<Ipv4Addr, JoinHandle<()>>,
}

impl ListenerSet {
    fn new(port: u16) -> Self {
        Self {
            port,
            listeners: BTreeMap::new(),
        }
    }

    fn bind(&self, address: Ipv4Addr) -> io::Result<TcpListener> {
        let socket = TcpSocket::new_v4()?;
        socket.set_reuseaddr(true)?;
        socket.bind(SocketAddr::from((address, self.port)))?;
        socket.listen(128)
    }

    fn start(
        &mut self,
        site: &Arc<Site>,
        address: Ipv4Addr,
        socket: TcpListener,
        http_errors: Option<UnboundedSender<ErrorBox>>,
    ) {
        let weak = Arc::downgrade(site);
        let connections = site.connections.clone();
        let port = self.port;
        let task = tokio::spawn(async move {
            if let Err(error) = accept(socket, http_errors.is_none(), weak, connections).await {
                if let Some(sender) = http_errors {
                    let _ = sender.send(error);
                } else {
                    eprintln!("HTTPS listener on {address}:{port} stopped: {error}");
                }
            }
        });
        self.listeners.insert(address, task);
    }

    #[cfg(target_os = "linux")]
    fn remove_absent(&mut self, addresses: &[Ipv4Addr], stopped: &mut Vec<JoinHandle<()>>) {
        let removed: Vec<_> = self
            .listeners
            .keys()
            .copied()
            .filter(|address| !addresses.contains(address))
            .collect();
        for address in removed {
            let task = self.listeners.remove(&address).expect("known listener");
            task.abort();
            stopped.push(task);
        }
    }
}

impl Drop for ListenerSet {
    fn drop(&mut self) {
        for task in self.listeners.values() {
            task.abort();
        }
    }
}

struct Trial {
    listener: ListenerSet,
    owner: String,
    token: String,
    deadline: Instant,
}

impl State {
    fn add_address(
        &mut self,
        site: &Arc<Site>,
        address: Ipv4Addr,
        http_errors: &UnboundedSender<ErrorBox>,
    ) -> io::Result<()> {
        let http = self.http.bind(address)?;
        let https = self.active.bind(address)?;
        self.http
            .start(site, address, http, Some(http_errors.clone()));
        self.active.start(site, address, https, None);
        if let Some(trial) = &mut self.trial {
            match trial.listener.bind(address) {
                Ok(socket) => trial.listener.start(site, address, socket, None),
                Err(error) => {
                    eprintln!("HTTPS port trial cancelled after a LAN address change: {error}");
                    self.trial = None;
                }
            }
        }
        println!(
            "TWT Deploy Rust HTTP/HTTPS ready on {address}:{} and {address}:{}",
            self.http.port, self.active.port
        );
        Ok(())
    }

    /// Ouvre le port demandé à côté de l’actuel, pour deux minutes. Ne change rien si c’est
    /// déjà celui de la console.
    fn begin(
        &mut self,
        site: &Arc<Site>,
        user: &str,
        port: Option<u16>,
    ) -> Result<Result<(), (StatusCode, &'static str)>, ErrorBox> {
        let Some(port) = port.filter(|port| *port != 0 && *port != site.http_port) else {
            return Ok(Err((StatusCode::UNPROCESSABLE_ENTITY,
                "Choisissez un port entre 1 et 65535 différent du port HTTP de démarrage PXE.")));
        };
        if self.trial.is_some() {
            return Ok(Err((StatusCode::CONFLICT, "Un essai de port est déjà en cours.")));
        }
        if port == self.active.port {
            return Ok(Ok(()));
        }
        let token = crate::random_token()?;
        let mut listener = ListenerSet::new(port);
        let sockets = self
            .active
            .listeners
            .keys()
            .map(|&address| listener.bind(address).map(|socket| (address, socket)))
            .collect::<io::Result<Vec<_>>>();
        let sockets = match sockets {
            Ok(sockets) => sockets,
            Err(error) => {
                eprintln!("{error}");
                return Ok(Err((StatusCode::CONFLICT, "Ce port ne peut pas être ouvert. Vérifiez qu’il est disponible sur les adresses de TWT Deploy.")));
            }
        };
        for (address, socket) in sockets {
            listener.start(site, address, socket, None);
        }
        let deadline = Instant::now() + TRIAL_DURATION;
        self.trial = Some(Trial {
            listener,
            owner: user.to_owned(),
            token,
            deadline,
        });
        let site = Arc::downgrade(site);
        tokio::spawn(async move {
            sleep_until(deadline).await;
            if let Some(site) = site.upgrade() {
                site.console_port
                    .0
                    .lock()
                    .expect("console port state")
                    .discard_expired();
            }
        });
        Ok(Ok(()))
    }

    fn discard_expired(&mut self) {
        if self
            .trial
            .as_ref()
            .is_some_and(|trial| trial.deadline <= Instant::now())
        {
            self.trial = None;
        }
    }
}

impl ConsolePort {
    pub(super) fn new(http: u16, https: u16, http_errors: UnboundedSender<ErrorBox>) -> Self {
        Self(
            Mutex::new(State {
                http: ListenerSet::new(http),
                active: ListenerSet::new(https),
                trial: None,
            }),
            http_errors,
        )
    }

    pub(super) fn start(&self, site: &Arc<Site>, addresses: Vec<Ipv4Addr>) -> Result<(), ErrorBox> {
        let mut state = self.0.lock().expect("console port state");
        for address in addresses {
            if let Err(error) = state.add_address(site, address, &self.1) {
                if address == Ipv4Addr::LOCALHOST || error.kind() != io::ErrorKind::AddrNotAvailable
                {
                    return Err(format!("Unable to listen on {address}: {error}").into());
                }
                eprintln!("Waiting for TWT Deploy address {address}: {error}");
            }
        }
        Ok(())
    }

    #[cfg(target_os = "linux")]
    pub(super) fn reconcile(
        &self,
        site: &Arc<Site>,
        addresses: Vec<Ipv4Addr>,
    ) -> Vec<JoinHandle<()>> {
        let mut state = self.0.lock().expect("console port state");
        let mut stopped = Vec::new();
        state.discard_expired();
        state.http.remove_absent(&addresses, &mut stopped);
        state.active.remove_absent(&addresses, &mut stopped);
        if let Some(trial) = &mut state.trial {
            trial.listener.remove_absent(&addresses, &mut stopped);
        }
        for address in addresses {
            if !state.active.listeners.contains_key(&address) {
                if let Err(error) = state.add_address(site, address, &self.1) {
                    eprintln!("Unable to listen on {address}: {error}");
                }
            }
        }
        stopped
    }

    pub(super) fn contains_address(&self, address: Ipv4Addr) -> bool {
        self.0
            .lock()
            .expect("console port state")
            .active
            .listeners
            .contains_key(&address)
    }

    pub(super) fn active(&self) -> u16 {
        self.0.lock().expect("console port state").active.port
    }

    /// Le port actif et l’essai en cours, sans le jeton de confirmation.
    pub(super) fn view(&self, user: &str) -> View {
        let mut state = self.0.lock().expect("console port state");
        state.discard_expired();
        View {
            port: state.active.port,
            trial: state.trial.as_ref().map(|trial| TrialView {
                port: trial.listener.port,
                mine: trial.owner == user,
                seconds_left: trial.deadline.saturating_duration_since(Instant::now()).as_secs(),
            }),
        }
    }

    pub(super) fn try_port(
        &self,
        site: &Arc<Site>,
        user: &str,
        port: u16,
    ) -> Result<Result<(), (StatusCode, &'static str)>, ErrorBox> {
        let mut state = self.0.lock().expect("console port state");
        state.discard_expired();
        state.begin(site, user, Some(port))
    }

    /// Faux si le compte n’a pas d’essai en cours.
    pub(super) fn cancel_trial(&self, user: &str) -> bool {
        let mut state = self.0.lock().expect("console port state");
        state.discard_expired();
        let mine = state.trial.as_ref().is_some_and(|trial| trial.owner == user);
        if mine {
            state.trial = None;
        }
        mine
    }

    pub(super) fn access(&self, port: u16) -> (u16, bool) {
        let mut state = self.0.lock().expect("console port state");
        state.discard_expired();
        (
            state.active.port,
            state
                .trial
                .as_ref()
                .is_some_and(|trial| trial.listener.port == port),
        )
    }
}

pub(super) struct Visit {
    pub(super) site: Arc<Site>,
    pub(super) port: u16,
    pub(super) host: Option<String>,
    pub(super) form: Option<Bytes>,
    /// Set for the React console: the answer is JSON.
    pub(super) api: Option<Trying>,
}

pub(super) enum Trying {
    Read,
    Confirm(String),
}

struct Refusal(StatusCode, &'static str, &'static str);

impl Visit {
    pub(super) fn serve(self, db: &Connection, user: &str) -> Result<Reply, ErrorBox> {
        let mut state = self.site.console_port.0.lock().expect("console port state");
        state.discard_expired();
        if let Some(request) = &self.api {
            if let Trying::Confirm(token) = request {
                if let Err(Refusal(status, code, message)) = self.confirm(&mut state, db, user, token)? {
                    return Ok(console_api::error(status, code, message, None));
                }
            }
            return self.describe(&state, user);
        }
        let Some(form) = &self.form else {
            return Ok(self.render(&state, user, None));
        };
        let mut fields = form_urlencoded::parse(form);
        let (Some((field, value)), None) = (fields.next(), fields.next()) else {
            return Ok(self.render(
                &state,
                user,
                Some((StatusCode::BAD_REQUEST, "Demande de modification invalide.")),
            ));
        };
        if field == "port" && self.port == state.active.port {
            return Ok(match state.begin(&self.site, user, parse(&value))? {
                Ok(()) => redirect(StatusCode::SEE_OTHER, ROUTE),
                Err(refusal) => self.render(&state, user, Some(refusal)),
            });
        }
        let outcome = if field == "cancel" && self.port == state.active.port {
            self.own_trial(&state, user, &value).map(|_| ()).map(|()| state.trial = None)
        } else {
            let token = value.as_ref();
            match self.own_trial(&state, user, token) {
                Ok(_) if field != "confirm" => Err(ELSEWHERE),
                Ok(_) => self.confirm(&mut state, db, user, token)?,
                Err(refusal) => Err(refusal),
            }
        };
        Ok(match outcome {
            Ok(()) => redirect(StatusCode::SEE_OTHER, ROUTE),
            Err(Refusal(status, _, message)) => self.render(&state, user, Some((status, message))),
        })
    }

    fn own_trial<'a>(&self, state: &'a State, user: &str, token: &str) -> Result<&'a Trial, Refusal> {
        state
            .trial
            .as_ref()
            .filter(|trial| trial.owner == user && trial.token == token)
            .ok_or(Refusal(
                StatusCode::CONFLICT,
                "ended",
                "Cet essai de port a expiré ou a déjà été traité.",
            ))
    }

    fn confirm(
        &self,
        state: &mut State,
        db: &Connection,
        user: &str,
        token: &str,
    ) -> rusqlite::Result<Result<(), Refusal>> {
        match self.own_trial(state, user, token) {
            Ok(trial) if trial.listener.port == self.port => {}
            Ok(_) => return Ok(Err(ELSEWHERE)),
            Err(refusal) => return Ok(Err(refusal)),
        }
        if proxmox_busy(db)? {
            return Ok(Err(Refusal(
                StatusCode::CONFLICT,
                "proxmox",
                "Attendez la fin des déploiements et des préparations de média Proxmox avant de confirmer.",
            )));
        }
        if let Err(error) = persist(&self.site.database, self.port) {
            eprintln!("Unable to save HTTPS console port: {error}");
            return Ok(Err(Refusal(
                StatusCode::SERVICE_UNAVAILABLE,
                "not_saved",
                "L’enregistrement du port a échoué. Réessayez avant la fin de l’essai.",
            )));
        }
        state.active = state.trial.take().expect("validated trial").listener;
        Ok(Ok(()))
    }

    fn describe(&self, state: &State, user: &str) -> Result<Reply, ErrorBox> {
        let trial = state.trial.as_ref().map(|trial| {
            let mine = trial.owner == user;
            json!({
                "port": trial.listener.port,
                "mine": mine,
                "token": mine.then_some(&trial.token),
            })
        });
        json_reply(
            StatusCode::OK,
            json!({ "port": self.port, "active": state.active.port, "trial": trial }),
        )
    }

    fn render(&self, state: &State, user: &str, error: Option<(StatusCode, &str)>) -> Reply {
        let active = state.active.port;
        let mut html = format!(
            r#"<nav class="page-links"><a href="/settings">Paramètres PXE</a></nav>
<section class="panel panel--form"><p>Port HTTPS actuel <strong>{active}</strong></p>"#,
        );
        let status = error.map_or(StatusCode::OK, |(code, message)| {
            html.push_str(r#"<p role="alert">"#);
            escape(&mut html, message);
            html.push_str("</p>");
            code
        });
        match (&self.host, &state.trial) {
            (None, _) => html.push_str("<p>Accédez directement à cette instance pour modifier le port HTTPS.</p>"),
            (Some(host), Some(trial)) if trial.owner == user => {
                let proposed = trial.listener.port;
                let token = &trial.token;
                if self.port == proposed {
                    html.push_str(&format!(r#"<h2>Confirmer le port {proposed}</h2>
<p>Le nouveau port répond. Confirmez pour l’utiliser et fermer le port {active}.</p>
<form method="post" action="{ROUTE}"><button name="confirm" value="{token}">Confirmer le nouveau port</button></form>"#));
                } else {
                    let authority = if proposed == 443 { host.clone() } else { format!("{host}:{proposed}") };
                    let mut url = String::new();
                    escape(&mut url, &format!("https://{authority}{ROUTE}"));
                    html.push_str(&format!(r#"<h2>Essai du port {proposed}</h2>
<p>Ouvrez la console dans un nouvel onglet et confirmez le port dans les deux minutes qui suivent le début de l’essai. À l’expiration du délai, la console conserve le port {active}.</p>
<p><a href="{url}" target="_blank" rel="noopener">{url}</a></p>
<div class="form-actions"><a class="button" href="{url}" target="_blank" rel="noopener">Ouvrir le nouveau port</a>
<form method="post" action="{ROUTE}"><button class="button--quiet" name="cancel" value="{token}">Annuler l’essai</button></form></div>"#));
                }
            }
            (Some(_), Some(_)) => html.push_str("<p>Un autre administrateur teste actuellement un port HTTPS.</p>"),
            (Some(_), None) => html.push_str(&format!(r#"<form class="form-stack" method="post" action="{ROUTE}">
<div class="field"><label for="console-https-port">Port HTTPS de la console</label>
<input id="console-https-port" name="port" type="number" inputmode="numeric" min="1" max="65535" value="{active}" aria-describedby="console-https-help" required></div>
<p id="console-https-help">Autorisez d’abord le nouveau port dans votre pare-feu. Les médias Proxmox VE déjà préparés devront être préparés de nouveau après le changement.</p>
<div class="form-actions"><button>Tester le port</button></div></form>"#)),
        }
        html.push_str("</section>");
        let mut response = page(ConsoleSection::Console, "Accès à la console", &html);
        *response.status_mut() = status;
        response
    }
}

const ELSEWHERE: Refusal = Refusal(
    StatusCode::FORBIDDEN,
    "elsewhere",
    "Ouvrez la console sur le nouveau port pour confirmer.",
);

/// What the React console asks: nothing to read the trial, its token to confirm it.
pub(super) fn trying(data: Option<Value>) -> Trying {
    match data {
        None => Trying::Read,
        Some(data) => Trying::Confirm(data["confirm"].as_str().unwrap_or_default().to_owned()),
    }
}

fn proxmox_busy(db: &Connection) -> rusqlite::Result<bool> {
    db.query_row(
        "SELECT EXISTS(
           SELECT 1 FROM machines WHERE status IN ('configured', 'installing')
             AND CASE WHEN json_valid(install_config_json)
                 THEN json_type(install_config_json, '$.linux_deployment.source.Proxmox') = 'text'
                   OR json_type(install_config_json, '$.linux_deployment.source.ProxmoxBackup') = 'text'
                 ELSE 0 END
           UNION ALL
           SELECT 1 FROM init_jobs j JOIN settings s ON s.key = 'media_import_request_' || j.id
             WHERE j.job_type = ?1 AND j.status IN ('pending', 'running')
             AND CASE WHEN json_valid(s.value) THEN json_extract(s.value, '$.kind') IN ('proxmox', 'proxmox-backup') ELSE 0 END
         )",
        [crate::media::JOB],
        |row| row.get(0),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::web::{
        console::tests::{Bench, APP},
        testing::{html, DatabaseFile},
    };

    const TRIED: u16 = 9443;

    fn read(reply: Reply) -> Value {
        serde_json::from_str(&html(reply)).unwrap()
    }

    #[test]
    fn proxmox_backup_garde_le_port_pendant_la_preparation_et_l_installation() {
        let file = DatabaseFile::new("");
        let db = file.open();
        assert!(!proxmox_busy(&db).unwrap());
        db.execute_batch(
            r#"INSERT INTO machines(id,mac,status,install_config_json)
               VALUES(7,'02:00:00:00:00:07','configured',
                 '{"linux_deployment":{"source":{"ProxmoxBackup":"4.2-1"}}}');"#,
        )
        .unwrap();
        assert!(proxmox_busy(&db).unwrap());
        db.execute("UPDATE machines SET status='failed' WHERE id=7", [])
            .unwrap();
        assert!(!proxmox_busy(&db).unwrap());
        db.execute(
            "INSERT INTO init_jobs(id,job_type,status) VALUES(5,?1,'pending')",
            [crate::media::JOB],
        )
        .unwrap();
        db.execute_batch(
            r#"INSERT INTO settings(key,value) VALUES('media_import_request_5','{"kind":"proxmox-backup"}');"#,
        ).unwrap();
        assert!(proxmox_busy(&db).unwrap());
    }

    #[tokio::test]
    async fn only_its_author_keeps_the_port_and_only_from_there() {
        let bench = Bench::new(Some(&APP));
        let active = bench.site.console_port.active();
        let file = DatabaseFile::new("");
        let db = file.open();
        bench.site.console_port.0.lock().unwrap().trial = Some(Trial {
            listener: ListenerSet::new(TRIED),
            owner: "atelier".into(),
            token: "jeton".into(),
            deadline: Instant::now() + TRIAL_DURATION,
        });
        let ask = |port, user: &str, api| {
            let visit = Visit { site: bench.site.clone(), port, host: None, form: None, api: Some(api) };
            visit.serve(&db, user).unwrap()
        };
        let keep = |token: &str| Trying::Confirm(token.into());

        let seen = read(ask(TRIED, "atelier", Trying::Read));
        assert_eq!(seen, json!({"port": TRIED, "active": active, "trial": {"port": TRIED, "mine": true, "token": "jeton"}}));
        let seen = read(ask(TRIED, "autre", Trying::Read));
        assert_eq!(seen["trial"], json!({"port": TRIED, "mine": false, "token": null}));

        for (port, user, token, error) in [
            (TRIED, "autre", "jeton", "ended"),
            (TRIED, "atelier", "faux", "ended"),
            (active, "atelier", "jeton", "elsewhere"),
        ] {
            assert_eq!(read(ask(port, user, keep(token)))["error"], error);
        }
        assert_eq!(bench.site.console_port.active(), active);

        let kept = read(ask(TRIED, "atelier", keep("jeton")));
        assert_eq!(kept, json!({"port": TRIED, "active": TRIED, "trial": null}));
        assert_eq!(configured(&bench.site.database).unwrap(), TRIED);
    }
}
