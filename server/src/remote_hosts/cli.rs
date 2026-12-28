// SPDX-License-Identifier: LGPL-3.0-only

//! `pxe-tools remote …` : commander un serveur distant sans la console.

use super::{
    add, find, history, list, prepare, provision, remove, renew_key, trust, verify, ErrorBox, Failure, Host,
    Identity, NewHost, Outcome,
};
use crate::{configured_database, connect, web};
use rusqlite::{Connection, OpenFlags, OptionalExtension, TransactionBehavior};
use serde_json::{json, Value};
use std::{collections::BTreeMap, ffi::OsString, io::Read, path::Path};
use zeroize::Zeroizing;

const USAGE: &str = "\
Usage : pxe-tools remote COMMANDE

  list                      les serveurs distants
  show NOM                  la fiche, l’identité et les derniers contrôles
  add NOM --address ADRESSE --playbook PLAYBOOK
      [--port PORT] [--account COMPTE] [--group GROUPE] [--variables-stdin]
      [--fingerprint EMPREINTE | --accept-first-contact]
  prepare NOM [--from ADRESSES] [--console https://… | --no-console]
                            la commande à coller sur le serveur
  trust NOM (--line LIGNE | --fingerprint EMPREINTE | --accept-first-contact)
                            retient l’identité du serveur, ou le débloque
  verify NOM                demande la vérification du serveur
  run NOM                   lance ou relance son playbook
  jobs NOM                  ses exécutions
  log NOM [TÂCHE]           le journal de la dernière, ou de celle indiquée
  remove NOM                retire la fiche et affiche la commande de nettoyage du serveur
  public-key                la clé publique de PXE Tools pour les serveurs distants
  renew-key                 remplace cette clé et affiche quoi lancer sur chaque serveur
  vault                     lit le mot de passe Vault sur l’entrée standard

Les variables et le mot de passe entrent par l’entrée standard, jamais en argument :
  pxe-tools remote add NOM … --variables-stdin < variables.json";

/// Les options sans valeur ; toutes les autres en prennent une.
const SWITCHES: &[&str] = &["--accept-first-contact", "--variables-stdin", "--no-console"];

struct Arguments {
    positional: Vec<String>,
    options: BTreeMap<String, String>,
}

impl Arguments {
    fn read(words: &[OsString], allowed: &[&str]) -> Outcome<Self> {
        let mut read = Self { positional: Vec::new(), options: BTreeMap::new() };
        let mut words = words.iter();
        while let Some(word) = words.next() {
            let word = word.to_str().ok_or("Argument illisible : UTF-8 attendu.")?;
            if !word.starts_with("--") {
                read.positional.push(word.to_owned());
                continue;
            }
            if !allowed.contains(&word) {
                return Err(format!("Option inconnue ici : {word}\n\n{USAGE}").into());
            }
            let value = if SWITCHES.contains(&word) {
                String::new()
            } else {
                words
                    .next()
                    .and_then(|value| value.to_str())
                    .ok_or_else(|| format!("Valeur attendue après {word}."))?
                    .to_owned()
            };
            if read.options.insert(word.to_owned(), value).is_some() {
                return Err(format!("Option donnée deux fois : {word}").into());
            }
        }
        Ok(read)
    }

    fn take(&mut self, option: &str) -> Option<String> {
        self.options.remove(option)
    }

    fn require(&mut self, option: &str) -> Outcome<String> {
        self.take(option).ok_or_else(|| format!("Option attendue : {option}").into())
    }

    fn identity(&mut self) -> Outcome<Option<Identity>> {
        let given: Vec<_> = [
            self.take("--line").map(Identity::Line),
            self.take("--fingerprint").map(Identity::Fingerprint),
            self.take("--accept-first-contact").map(|_| Identity::FirstContact),
        ]
        .into_iter()
        .flatten()
        .collect();
        if given.len() > 1 {
            return Err("Donnez une seule preuve d’identité.".into());
        }
        Ok(given.into_iter().next())
    }

    fn name(&self) -> Outcome<&str> {
        match self.positional.as_slice() {
            [name] => Ok(name),
            _ => Err("Donnez le nom d’un serveur distant.".into()),
        }
    }
}

fn standard_input(limit: u64, too_long: &str) -> Outcome<Zeroizing<String>> {
    let mut text = Zeroizing::new(String::with_capacity(limit as usize + 2));
    std::io::stdin().take(limit + 1).read_to_string(&mut text)?;
    if text.len() as u64 > limit {
        return Err(too_long.into());
    }
    Ok(text)
}

/// L’adresse de la console sur le réseau local. Un serveur qui ne la joint pas affiche sa ligne.
fn local_console(config: &Path) -> Result<String, ErrorBox> {
    let port = web::configured_console_port(config)?;
    let address = web::admin_addresses()?
        .into_iter()
        .find(|address| !address.is_loopback());
    Ok(match address {
        Some(address) if port == 443 => format!("https://{address}"),
        Some(address) => format!("https://{address}:{port}"),
        None => String::new(),
    })
}

fn pretty(value: &Value) -> String {
    format!("{value:#}\n")
}

fn log(db: &Connection, host: &Host, job: Option<&str>) -> Outcome<String> {
    let jobs = history(db, host)?;
    let id = match job {
        Some(job) => job.parse().ok().filter(|id: &i64| jobs.iter().any(|job| job["id"] == *id)),
        None => jobs.first().and_then(|job| job["id"].as_i64()),
    }
    .ok_or("Aucune tâche de ce serveur ne correspond.")?;
    let text: Option<String> = db
        .query_row("SELECT log FROM init_jobs WHERE id=?1", [id], |row| row.get(0))
        .optional()?
        .flatten();
    // Une machine distante écrit dans ce journal : pas de séquence de contrôle vers le terminal.
    Ok(text
        .unwrap_or_default()
        .chars()
        .filter(|character| !character.is_control() || matches!(character, '\n' | '\t'))
        .collect::<String>()
        + "\n")
}

/// Exécute une commande et renvoie ce qu’elle affiche.
pub(super) fn execute(
    db: &mut Connection,
    words: &[OsString],
    actor: &str,
    console: &str,
) -> Outcome<String> {
    let Some((verb, words)) = words.split_first() else {
        return Err(USAGE.into());
    };
    let verb = verb.to_str().unwrap_or_default();
    let allowed: &[&str] = match verb {
        "add" => &[
            "--address", "--playbook", "--port", "--account", "--group", "--variables-stdin",
            "--fingerprint", "--accept-first-contact",
        ],
        "prepare" => &["--from", "--console", "--no-console"],
        "trust" => &["--line", "--fingerprint", "--accept-first-contact"],
        _ => &[],
    };
    let mut arguments = Arguments::read(words, allowed)?;
    if verb == "vault" {
        let text = standard_input(1025, "Mot de passe Vault trop long.")?;
        let password = text.strip_suffix('\n').unwrap_or(&text);
        if password.is_empty() || password.len() > 1024 || password.contains(['\0', '\n']) {
            return Err("Mot de passe Vault invalide.".into());
        }
        web::save_vault(password.as_bytes())?;
        return Ok("Mot de passe Vault transmis pour la prochaine exécution.\n".into());
    }
    // Lues avant la transaction : une saisie lente ne doit pas bloquer la console et le worker.
    let variables = match arguments.take("--variables-stdin") {
        Some(_) => Some(standard_input(65536, "Les variables dépassent 64 Kio.")?.to_string()),
        None => None,
    };
    // Une seule transaction : un contrôle et l’écriture qu’il autorise voient la même base.
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let shown = match verb {
        "list" => pretty(&list(&tx)?.iter().map(Host::describe).collect()),
        "public-key" => match super::key::public(&tx)? {
            key if key.is_empty() => return Err("La clé est créée à l’ajout du premier serveur distant.".into()),
            key => format!("{key}\n"),
        },
        "renew-key" => {
            let hosts = list(&tx)?;
            let old = renew_key(&tx, actor)?;
            let mut shown = String::from(
                "# Clé remplacée. Gardez ce texte : l’ancienne clé reste autorisée sur chaque serveur\n\
                 # tant que sa commande n’y a pas été lancée.\n",
            );
            for host in &hosts {
                shown += &format!(
                    "\n# {name} : lancez ceci sur le serveur, puis « sudo pxe-tools remote prepare {name} » ici.\n{command}",
                    name = host.name,
                    command = prepare::revocation(host, &old),
                );
            }
            shown
        }
        "add" => {
            let identity = arguments.identity()?;
            let port = arguments.take("--port").unwrap_or_else(|| "22".into());
            let host = NewHost {
                name: arguments.name()?.to_owned(),
                address: arguments.require("--address")?,
                port: port.parse().map_err(|_| Failure::from("Port refusé : choisissez une valeur entre 1 et 65535."))?,
                account: arguments.take("--account"),
                playbook: arguments.require("--playbook")?,
                variables,
                group: arguments.take("--group"),
                identity,
            };
            add(&tx, &host, actor)?;
            pretty(&find(&tx, &host.name)?.describe())
        }
        "log" => {
            let (name, job) = match arguments.positional.as_slice() {
                [name] => (name, None),
                [name, job] => (name, Some(job.as_str())),
                _ => return Err("Donnez le nom d’un serveur distant.".into()),
            };
            log(&tx, &find(&tx, name)?, job)?
        }
        "show" | "prepare" | "trust" | "verify" | "run" | "jobs" | "remove" => {
            let host = find(&tx, arguments.name()?)?;
            match verb {
                "show" => pretty(&host.describe()),
                "jobs" => pretty(&history(&tx, &host)?.into()),
                "verify" => pretty(&json!({"job": verify(&tx, &host, actor)?})),
                "run" => pretty(&json!({"job": provision(&tx, &host, actor)?})),
                "prepare" => {
                    let from = arguments.take("--from");
                    let console = match (arguments.take("--console"), arguments.take("--no-console")) {
                        (Some(_), Some(_)) => return Err("--console et --no-console s’excluent.".into()),
                        (Some(url), None) => url.trim_end_matches('/').to_owned(),
                        (None, Some(_)) => String::new(),
                        (None, None) => console.to_owned(),
                    };
                    prepare::command(&tx, &host, &console, from.as_deref(), actor)?
                }
                "trust" => {
                    let identity = arguments.identity()?.ok_or(
                        "Donnez --line, --fingerprint ou, en dernier recours, --accept-first-contact.",
                    )?;
                    trust(&tx, &host, &identity, actor)?;
                    pretty(&find(&tx, &host.name)?.describe())
                }
                _ => {
                    let cleanup = prepare::revocation(&host, &super::key::public(&tx)?);
                    remove(&tx, &host, actor)?;
                    format!(
                        "# Fiche retirée. La clé reste autorisée sur le serveur tant que cette commande n’y a pas été lancée.\n{cleanup}"
                    )
                }
            }
        }
        _ => return Err(USAGE.into()),
    };
    tx.commit()?;
    Ok(shown)
}

pub(crate) fn run(config: &Path, words: &[OsString]) -> Result<(), ErrorBox> {
    // SQLite et Vault créent des fichiers que le service doit pouvoir relire.
    // SAFETY: geteuid ne prend pas d’argument et ne peut pas échouer.
    if unsafe { libc::geteuid() } == 0 {
        return Err("Lancez « sudo pxe-tools remote », qui utilise le compte du service.".into());
    }
    let path = configured_database(config).ok_or("Base de données introuvable")?;
    let mut db = connect(&path, OpenFlags::SQLITE_OPEN_READ_WRITE)?;
    let actor = std::env::var("SUDO_USER")
        .ok()
        .filter(|name| super::valid_name(name))
        .unwrap_or_else(|| "root".into());
    match execute(&mut db, words, &format!("local:{actor}"), &local_console(config)?) {
        Ok(shown) => {
            print!("{shown}");
            Ok(())
        }
        Err(Failure::Refused(message)) => {
            eprintln!("{message}");
            std::process::exit(1)
        }
        Err(Failure::Internal(error)) => Err(error),
    }
}
