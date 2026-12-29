// SPDX-License-Identifier: AGPL-3.0-only

pub(super) mod components;

use super::{
    access::{Account, Permission},
    admin::escape,
    bytes, Reply,
};
use base64::{
    engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD},
    Engine,
};
use hyper::{body::Bytes, header, Response, StatusCode};
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::{cell::RefCell, cmp::Ordering, fmt::Write, sync::LazyLock};

const MARK: &str = "/console-assets/mark.svg?v=2";
const STYLE: &[u8] = include_bytes!("ui/style.css");
static STYLE_VERSION: LazyLock<String> =
    LazyLock::new(|| URL_SAFE_NO_PAD.encode(&Sha256::digest(STYLE)[..9]));
const NAVIGATION_SCRIPT: &str = include_str!("ui/navigation.js");
const CONSOLE_REQUEST: &str = include_str!("ui/console-request.js");
const ISO_STORAGE_BROWSER: &str = include_str!("ui/iso-storage-browser.js");
const WIZARD_GIT: &str = include_str!("ui/wizard-git.js");
const TOKEN_EXPIRY_SCRIPT: &str = include_str!("ui/token-expiry.js");
const NETWORK_FORM_SCRIPT: &str = include_str!("ui/network-form.js");
const SETUP_COMMAND_SCRIPT: &str = include_str!("ui/setup-command.js");
const SETUP_ACCOUNT_SCRIPT: &str = include_str!("ui/setup-account.js");
const STARTUP_UPDATES_SCRIPT: &str = include_str!("ui/startup-updates.js");
const RESET_PROGRESS_SCRIPT: &str = include_str!("ui/reset-progress.js");
const DEBIAN_CONFIGURATOR: &str = include_str!("ui/debian-configurator.js");
const COPY_WORD_SCRIPT: &str = include_str!("ui/copy-word.js");
const THEME_SCRIPT: &str = include_str!("ui/theme.js");
const POLICY: &str = "default-src 'none'; style-src 'self'; img-src 'self'; font-src 'self'; base-uri 'none'; frame-ancestors 'none'; form-action 'self'";
static GUEST_SCRIPT: LazyLock<PageScript> = LazyLock::new(|| PageScript::new(None, false));
static CONSOLE_SCRIPT: LazyLock<PageScript> = LazyLock::new(|| {
    PageScript::with_source(
        format!(
            "{THEME_SCRIPT}\n{CONSOLE_REQUEST}\n{NAVIGATION_SCRIPT}\n{ISO_STORAGE_BROWSER}\n{TOKEN_EXPIRY_SCRIPT}\n{NETWORK_FORM_SCRIPT}\n{RESET_PROGRESS_SCRIPT}\n{COPY_WORD_SCRIPT}"
        ),
        true,
    )
});
static OPTIONS_SCRIPT: LazyLock<PageScript> = LazyLock::new(|| {
    PageScript::with_source(
        format!("{THEME_SCRIPT}\n{CONSOLE_REQUEST}\n{ISO_STORAGE_BROWSER}\n{WIZARD_GIT}"),
        true,
    )
});
static DEBIAN_SCRIPT: LazyLock<PageScript> = LazyLock::new(|| {
    PageScript::with_source(format!(
        "{THEME_SCRIPT}\n{CONSOLE_REQUEST}\n{NAVIGATION_SCRIPT}\n{COPY_WORD_SCRIPT}\ndocument.addEventListener('DOMContentLoaded', () => {{\n{DEBIAN_CONFIGURATOR}\n}}, {{once: true}});"
    ), true)
});
static SETUP_SCRIPT: LazyLock<PageScript> = LazyLock::new(|| {
    PageScript::new(Some(SETUP_COMMAND_SCRIPT), false)
});
static WELCOME_SCRIPT: LazyLock<PageScript> = LazyLock::new(|| {
    PageScript::new(Some(&format!("{SETUP_COMMAND_SCRIPT}\n{STARTUP_UPDATES_SCRIPT}")), true)
});
static ACCOUNT_SCRIPT: LazyLock<PageScript> =
    LazyLock::new(|| PageScript::new(Some(SETUP_ACCOUNT_SCRIPT), false));
static RESET_SCRIPT: LazyLock<PageScript> = LazyLock::new(|| {
    PageScript::with_source(format!("{THEME_SCRIPT}\n{RESET_PROGRESS_SCRIPT}"), true)
});
static NETWORK_SCRIPT: LazyLock<PageScript> = LazyLock::new(|| {
    PageScript::with_source(
        format!("{THEME_SCRIPT}\n{CONSOLE_REQUEST}\n{NETWORK_FORM_SCRIPT}"),
        true,
    )
});
static CONFIRMATION_SCRIPT: LazyLock<PageScript> =
    LazyLock::new(|| PageScript::with_source(format!("{THEME_SCRIPT}\n{CONSOLE_REQUEST}"), true));

struct PageScript {
    source: String,
    policy: String,
}

impl PageScript {
    fn new(behavior: Option<&str>, connect: bool) -> Self {
        let mut source = THEME_SCRIPT.to_owned();
        if let Some(behavior) = behavior {
            write!(
                source,
                "\ndocument.addEventListener('DOMContentLoaded', () => {{\n{behavior}\n}}, {{ once: true }});"
            )
            .expect("write to String");
        }
        Self::with_source(source, connect)
    }

    fn with_source(source: String, connect: bool) -> Self {
        let digest = STANDARD.encode(Sha256::digest(source.as_bytes()));
        let network = if connect { "; connect-src 'self'" } else { "" };
        let policy = format!("{POLICY}; script-src 'sha256-{digest}'{network}");
        Self { source, policy }
    }
}

const MENU: &str = "M4 6h16M4 12h16M4 18h16";
const CLOSE: &str = "m6 6 12 12M18 6 6 18";
const PERSON: &str = "M16 21v-2a4 4 0 0 0-4-4H8a4 4 0 0 0-4 4v2M14 7a4 4 0 1 1-8 0 4 4 0 0 1 8 0z";
const KEY: &str = "M21 7a5 5 0 0 1-6.4 4.8L7 19H3v-4l7.2-7.6A5 5 0 1 1 21 7zm-5 0h.01";
const LOGOUT: &str = "M10 4H4v16h6m-1-8h11m-4-4 4 4-4 4";
const CHEVRON: &str = "m6 9 6 6 6-6";
const COPY: &str = "M10 8h10a2 2 0 0 1 2 2v10a2 2 0 0 1-2 2H10a2 2 0 0 1-2-2V10a2 2 0 0 1 2-2zM4 16a2 2 0 0 1-2-2V4a2 2 0 0 1 2-2h10a2 2 0 0 1 2 2";
pub(super) const ARROW_LEFT: &str = "M19 12H5m7-7-7 7 7 7";
const BELL: &str = "M18 8a6 6 0 0 0-12 0c0 7-3 7-3 9h18c0-2-3-2-3-9m-8 12a2 2 0 0 0 4 0";
const SIDEBAR: &str =
    "M6 4h12a3 3 0 0 1 3 3v10a3 3 0 0 1-3 3H6a3 3 0 0 1-3-3V7a3 3 0 0 1 3-3zm3.5 0v16";
const SETTINGS_ICON: &str = "M4 6h5m4 0h7M4 12h11m4 0h1M4 18h2m4 0h10M9 4v4m6 2v4m-9 2v4";
const SEARCH: &str = "M19 11a8 8 0 1 1-16 0 8 8 0 0 1 16 0zm-2.5 5.5 4.5 4.5";
const CHECK: &str = "m5 12 4 4L19 6";
const ENVELOPE: &str = "M4 5h16a1 1 0 0 1 1 1v12a1 1 0 0 1-1 1H4a1 1 0 0 1-1-1V6a1 1 0 0 1 1-1zm-1 2 9 6 9-6";

fn brand() -> String {
    format!(
        r#"<span class="brand"><img src="{MARK}" width="32" height="32" alt=""><span class="brand-name">TWT Deploy</span></span>"#
    )
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum WizardStep {
    Code,
    Account,
    Network,
    Options,
    Confirmation,
}

impl WizardStep {
    const ALL: [Self; 5] = [
        Self::Code,
        Self::Account,
        Self::Network,
        Self::Options,
        Self::Confirmation,
    ];

    fn title(self) -> &'static str {
        match self {
            Self::Code => "Code",
            Self::Account => "Compte",
            Self::Network => "Réseau PXE",
            Self::Options => "Options",
            Self::Confirmation => "Vérification",
        }
    }

    fn revisit(self, current: Self) -> Option<&'static str> {
        match (self, current) {
            (Self::Code, Self::Account) => Some("/init/code"),
            (Self::Network, Self::Options) => Some("/init/network"),
            _ => None,
        }
    }
}

pub(super) fn wizard(
    step: Option<WizardStep>,
    title: &str,
    content: &str,
    status: StatusCode,
) -> Reply {
    let script = match step {
        Some(WizardStep::Network) => Some(&*NETWORK_SCRIPT),
        Some(WizardStep::Account) => Some(&*ACCOUNT_SCRIPT),
        Some(WizardStep::Options) => Some(&*OPTIONS_SCRIPT),
        Some(WizardStep::Confirmation) => Some(&*CONFIRMATION_SCRIPT),
        _ => None,
    };
    wizard_document(step, title, content, status, script)
}

#[derive(Clone, Copy)]
pub(super) enum SetupCodeHelp {
    Host,
    Container,
}

pub(super) fn wizard_welcome(update: &str) -> Reply {
    wizard_document(
        None,
        "Bienvenue dans TWT Deploy",
        &format!(
            r#"<p class="wizard-intro">Après le code de configuration, créez votre compte, choisissez le mode de démarrage réseau et réglez les options de stockage et d’intégration. Vous vérifierez l’ensemble avant de l’appliquer.</p>{update}"#,
        ),
        StatusCode::OK,
        Some(&WELCOME_SCRIPT),
    )
}

pub(super) fn wizard_with_setup_code(
    help: SetupCodeHelp,
    fields: &str,
    status: StatusCode,
) -> Reply {
    let (command, terminal) = match help {
        SetupCodeHelp::Host => ("sudo pxe-tools setup", "sur le serveur TWT Deploy"),
        SetupCodeHelp::Container => (
            "cat /run/pxe-tools-guided/setup-code",
            "dans le conteneur TWT Deploy",
        ),
    };
    let content = format!(
        r#"<p class="wizard-intro">Saisissez le code à huit chiffres affiché dans le terminal à la fin de l’installation.</p>
<form class="form-stack" method="post" action="/init/code">
{fields}
<details class="setup-help"><summary>Retrouver mon code</summary>
<div class="form-stack">
<p id="setup-command-help">Exécutez cette commande dans un terminal {terminal}, puis saisissez le code affiché.</p>
<div class="setup-command-row">
<div class="setup-command-text">
<span class="setup-command-prompt" aria-hidden="true">$</span><code id="setup-command">{command}</code>
</div>
<button id="copy-setup-command" class="button--quiet setup-copy" type="button" aria-label="Copier la commande" aria-describedby="setup-command-feedback" hidden>
<span class="setup-copy-label" aria-hidden="true"><svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><rect x="8.5" y="8.5" width="12" height="12" rx="2.5"/><path d="M15.5 5.5A2.5 2.5 0 0 0 13 3.5H6A2.5 2.5 0 0 0 3.5 6v7A2.5 2.5 0 0 0 5.5 15.5"/></svg>Copier</span>
<span class="setup-copy-done" aria-hidden="true"><svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.4" stroke-linecap="round" stroke-linejoin="round"><path d="m5 12.5 4.5 4.5L19 7" pathLength="1"/></svg>Copié</span>
</button>
</div>
<p id="setup-command-feedback" class="setup-command-feedback" role="status"></p>
</div></details>
<div class="form-actions wizard-footer"><a class="button button--quiet" href="/init/welcome">Retour à l’accueil</a><button type="submit">Valider le code</button></div></form>"#,
    );
    wizard_document(
        Some(WizardStep::Code),
        "Code de configuration",
        &content,
        status,
        Some(&SETUP_SCRIPT),
    )
}

pub(super) fn wizard_reset_waiting() -> Reply {
    wizard_document(
        None,
        "Réinitialisation",
        r#"<p class="wizard-intro">Le serveur désactive le démarrage réseau et efface les fichiers de démarrage.</p>
<div class="reset-progress" data-reset-progress>
<p class="wizard-catalog-loading" role="status"><span aria-hidden="true"></span><strong data-reset-message>Réinitialisation en cours…</strong></p>
<p class="record-meta">Vous pourrez reprendre la configuration dès que le serveur sera prêt.</p>
</div>
<noscript><div class="form-actions wizard-footer"><a class="button button--quiet" href="/init">Vérifier l’avancement</a></div></noscript>"#,
        StatusCode::OK,
        Some(&RESET_SCRIPT),
    )
}

pub(super) fn wizard_reset_failed(setup_available: bool) -> Reply {
    let (path, label) = if setup_available {
        ("/init/welcome", "Reprendre la configuration")
    } else {
        ("/init", "Vérifier de nouveau")
    };
    wizard(
        None,
        "Réinitialisation interrompue",
        &format!(
            r#"<p class="wizard-error" role="alert">Le nettoyage des fichiers de démarrage n’a pas abouti. Consultez le journal du worker sur le serveur avant de reprendre la configuration.</p>
<div class="form-actions"><a class="button button--quiet" href="{path}">{label}</a></div>"#,
        ),
        StatusCode::OK,
    )
}

// LICENSE_ADDITIONAL_TERMS asks to keep this line.
const CREDIT: &str = r#"<a href="https://www.twtcloud.com" target="_blank" rel="noopener noreferrer">Propulsé par TWT Cloud</a>"#;

fn wizard_document(
    step: Option<WizardStep>,
    title: &str,
    content: &str,
    status: StatusCode,
    script: Option<&PageScript>,
) -> Reply {
    let mut layout = format!(
        r#"<main class="wizard-main"><header class="wizard-header">{}"#,
        brand()
    );
    if let Some(step) = step {
        let current = WizardStep::ALL
            .iter()
            .position(|phase| *phase == step)
            .expect("known wizard step");
        let number = current + 1;
        let total = WizardStep::ALL.len();
        write!(layout, r#"<ol class="wizard-steps" role="list" aria-label="Étapes de configuration · Étape {number} sur {total}">"#)
            .expect("write to String");
        for (index, phase) in WizardStep::ALL.into_iter().enumerate() {
            // aria-current annonce déjà l'étape en cours aux lecteurs d'écran.
            let (attributes, state) = match index.cmp(&current) {
                Ordering::Less => (
                    r#" data-stage="done""#,
                    format!(
                        r#"<span class="wizard-step-state">{}Terminée</span>"#,
                        icon(CHECK)
                    ),
                ),
                Ordering::Equal => (
                    r#" aria-current="step""#,
                    r#"<span class="wizard-step-state" aria-hidden="true">En cours</span>"#
                        .to_owned(),
                ),
                Ordering::Greater => (
                    "",
                    r#"<span class="wizard-step-state">À venir</span>"#.to_owned(),
                ),
            };
            let label = phase.title();
            write!(layout, "<li{attributes}>").expect("write to String");
            if let Some(path) = phase.revisit(step) {
                write!(layout, r#"<a href="{path}">{label}</a>"#).expect("write to String");
            } else {
                write!(layout, "<div>{label}</div>").expect("write to String");
            }
            layout.push_str(&state);
            layout.push_str("</li>");
        }
        layout.push_str("</ol>");
    }
    layout.push_str(r#"</header><section class="panel wizard-panel" aria-labelledby="wizard-title"><h1 id="wizard-title">"#);
    escape(&mut layout, title);
    layout.push_str("</h1>");
    layout.push_str(content);
    write!(layout, "</section></main><footer class=\"credit\">{CREDIT}</footer>").expect("write to String");
    document("wizard", title, &layout, status, script, "")
}

pub(super) fn wizard_error(
    step: WizardStep,
    status: StatusCode,
    message: &str,
    back: &'static str,
) -> Reply {
    let mut html = String::from(r#"<p class="wizard-error" role="alert">"#);
    escape(&mut html, message.trim());
    write!(
        html,
        r#"</p><div class="form-actions"><a class="button button--quiet" href="{back}">Revenir au formulaire</a></div>"#
    )
    .expect("write to String");
    wizard(Some(step), step.title(), &html, status)
}

pub(super) fn icon(path: &str) -> String {
    format!(
        r#"<svg class="nav-icon" width="20" height="20" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="{path}"/></svg>"#
    )
}

// Toute confirmation par saisie affiche son mot avec ceci, dans le `<label for>` du champ :
// un clic le copie et rend la main au champ (ui/copy-word.js).
pub(super) fn copy_word(word: &'static str) -> String {
    format!(
        r#"<span class="copy-word"><button type="button" class="copy-word-button" title="Copier" data-copy-word="{word}"><span class="copy-word-text">{word}</span>{}</button><span class="copy-word-status" role="status"></span></span>"#,
        icon(COPY)
    )
}

pub(super) fn status_badge(output: &mut String, status: &str, label: &str) {
    components::legacy_badge(output, status, label);
}

#[derive(Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
#[repr(u8)]
pub(super) enum ConsoleSection {
    Devices,
    Activity,
    Jobs,
    Presets,
    Images,
    Settings,
    Certificates,
    Accounts,
    Tokens,
    Profile,
    Overview,
    Updates,
    Network,
    Ipxe,
    Ansible,
    Console,
}

impl ConsoleSection {
    fn visible_to(self, account: &Account) -> bool {
        use Permission::*;
        match self {
            Self::Devices => account.allows(DevicesRead),
            Self::Activity => account.allows(ActivityRead),
            Self::Jobs => account.allows(JobsRead),
            Self::Presets => account.allows(PresetsRead),
            Self::Images => account.allows(ImagesRead),
            Self::Settings | Self::Ipxe | Self::Overview => account.allows(SettingsRead),
            Self::Certificates | Self::Accounts | Self::Network | Self::Ansible | Self::Console => {
                account.admin
            }
            Self::Updates => account.admin
                && (crate::apt_updates::enabled() || super::startup_updates::docker_enabled()),
            Self::Tokens | Self::Profile => true,
        }
    }

    fn bit(self) -> u16 {
        1 << self as u8
    }
}

type NavLink = (&'static str, &'static str, ConsoleSection, &'static str);

const NAVIGATION: [(&str, &[NavLink]); 2] = [
    (
        "Opérations",
        &[
            (
                super::overview::ROUTE,
                "Vue d’ensemble",
                ConsoleSection::Overview,
                "M3 3h7v7H3zm11 0h7v7h-7zM3 14h7v7H3zm11 0h7v7h-7z",
            ),
            (
                "/admin/inventaire",
                "Inventaire",
                ConsoleSection::Devices,
                "M3 4h18v12H3zM8 20h8m-4-4v4",
            ),
            (
                "/activity",
                "Activité",
                ConsoleSection::Activity,
                "M3 12h4l3-6 4 12 3-6h4",
            ),
            (
                "/jobs",
                "Tâches",
                ConsoleSection::Jobs,
                "M9 5h11M9 12h11M9 19h11m-17-14h1m-1 7h1m-1 7h1",
            ),
        ],
    ),
    (
        "Configuration",
        &[
            (
                super::images::ROUTE,
                "Images PXE",
                ConsoleSection::Images,
                "M12 3a9 9 0 1 0 0 18 9 9 0 0 0 0-18zm0 7a2 2 0 1 0 0 4 2 2 0 0 0 0-4z",
            ),
            (
                "/presets",
                "Modèles d’installation",
                ConsoleSection::Presets,
                "M5 3h10l4 4v14H5zM14 3v5h5M8 12h8m-8 4h8",
            ),
        ],
    ),
];

const SETTINGS_LINKS: &[(&str, &str, ConsoleSection)] = &[
    ("/settings", "Général", ConsoleSection::Settings),
    (
        super::settings::NETWORK,
        "Réseau PXE",
        ConsoleSection::Network,
    ),
    (
        super::settings::IPXE,
        "Démarrage iPXE",
        ConsoleSection::Ipxe,
    ),
    (
        super::ansible_settings::ROUTE,
        "Module Ansible",
        ConsoleSection::Ansible,
    ),
    (
        super::console_port::ROUTE,
        "Accès à la console",
        ConsoleSection::Console,
    ),
    (
        "/admin/certificates",
        "Certificats TLS",
        ConsoleSection::Certificates,
    ),
    (
        super::updates::ROUTE,
        "Mises à jour",
        ConsoleSection::Updates,
    ),
    (
        super::access::USERS,
        "Comptes et droits",
        ConsoleSection::Accounts,
    ),
    (super::profile::ROUTE, "Mon compte", ConsoleSection::Profile),
];

fn navigation_destinations() -> impl Iterator<Item = (&'static str, ConsoleSection)> {
    NAVIGATION
        .iter()
        .flat_map(|(_, links)| links.iter().map(|&(path, _, section, _)| (path, section)))
        .chain(
            SETTINGS_LINKS
                .iter()
                .map(|&(path, _, section)| (path, section)),
        )
}

struct Navigation {
    mask: u16,
    account: Account,
    session_remaining: Option<i64>,
}

thread_local! {
    // Rendering runs synchronously on the blocking worker. This state only
    // controls presentation and never authorizes an operation.
    static NAVIGATION_CONTEXT: RefCell<Option<Navigation>> = const { RefCell::new(None) };
}

pub(super) struct NavigationGuard(Option<Navigation>);

impl Drop for NavigationGuard {
    fn drop(&mut self) {
        NAVIGATION_CONTEXT.replace(self.0.take());
    }
}

pub(super) fn visible_sections(account: &Account) -> impl Iterator<Item = ConsoleSection> + '_ {
    navigation_destinations()
        .map(|(_, section)| section)
        .filter(|section| section.visible_to(account))
}

pub(super) fn navigation_for(account: &Account, session_remaining: Option<i64>) -> NavigationGuard {
    let mask = visible_sections(account).fold(0, |mask, section| mask | section.bit());
    NavigationGuard(NAVIGATION_CONTEXT.replace(Some(Navigation {
        mask,
        account: account.clone(),
        session_remaining,
    })))
}

pub(super) fn home(account: &Account) -> &'static str {
    visible_home(|section| section.visible_to(account))
}

fn visible_home(show: impl Fn(ConsoleSection) -> bool) -> &'static str {
    navigation_destinations()
        .find(|(_, section)| show(*section))
        .map_or(super::profile::ROUTE, |(path, _)| path)
}

fn profile_menu(account: &Account, links: &str, drawer: bool) -> String {
    let (menu, options) = if drawer {
        ("drawer-account", "drawer-profile-options")
    } else {
        ("profile-menu", "profile-options")
    };
    let initials: String = account
        .username
        .split(|character: char| !character.is_alphanumeric())
        .filter_map(|part| part.chars().next())
        .take(2)
        .flat_map(char::to_uppercase)
        .take(2)
        .collect();
    let mut html = format!(
        r#"<details class="{menu}"><summary class="button button--quiet" aria-label="Menu du compte « "#
    );
    escape(&mut html, &account.username);
    html.push_str(r#" »"><span class="profile-avatar" aria-hidden="true">"#);
    if initials.is_empty() {
        html.push_str(&icon(PERSON));
    } else {
        escape(&mut html, &initials);
    }
    html.push_str(r#"</span><span class="profile-identity"><span class="profile-name" title=""#);
    escape(&mut html, &account.username);
    html.push_str(r#"">"#);
    escape(&mut html, &account.username);
    html.push_str(if account.admin {
        r#"</span><small class="profile-role">Administrateur</small></span>"#
    } else {
        r#"</span><small class="profile-role">Accès personnalisé</small></span>"#
    });
    html.push_str(&icon(CHEVRON));
    write!(html, r#"</summary><div class="{options}">"#).expect("write to String");
    html.push_str(links);
    html.push_str(&appearance(drawer));
    if !account.is_external() {
        write!(html, r#"<form method="post" action="/logout"><button type="submit" class="profile-option">{}<span>Se déconnecter</span></button></form>"#, icon(LOGOUT))
            .expect("write to String");
    }
    html.push_str("</div></details>");
    html
}

fn appearance(drawer: bool) -> String {
    let group = if drawer {
        "theme-drawer"
    } else {
        "theme-header"
    };
    let mut html = format!(
        r#"<details class="profile-appearance"><summary class="profile-option"><span>Apparence</span><span class="theme-label" data-theme-label>Système</span>{}</summary><fieldset class="theme-options" aria-label="Apparence">"#,
        icon(CHEVRON)
    );
    for (value, label, selected) in [
        ("light", "Mode clair", ""),
        ("dark", "Mode sombre", ""),
        ("auto", "Système", " checked"),
    ] {
        write!(
            html,
            r#"<label><input type="radio" name="{group}" value="{value}" data-theme-choice{selected}><span>{label}</span>{}</label>"#,
            icon(CHECK),
        )
        .expect("write to String");
    }
    html.push_str("</fieldset></details>");
    html
}

fn profile_links(account: &Account, section: ConsoleSection) -> String {
    let mut html = String::new();
    let mut link = |path, label, item, glyph| {
        let current = if section == item {
            r#" aria-current="page""#
        } else {
            ""
        };
        write!(
            html,
            r#"<a class="profile-option" href="{path}"{current}>{}<span>{label}</span></a>"#,
            icon(glyph)
        )
        .expect("write to String");
    };
    link(
        super::profile::ROUTE,
        "Mon profil",
        ConsoleSection::Profile,
        PERSON,
    );
    if account.id.is_some() {
        link(
            super::access::PERSONAL_TOKENS,
            "Mes jetons d’API",
            ConsoleSection::Tokens,
            KEY,
        );
    }
    html
}

fn notification_menu(account: &Account) -> String {
    let identity = format!(
        "{:?}:{}:{}",
        account.id,
        account.is_external(),
        account.username
    );
    let key = URL_SAFE_NO_PAD.encode(&Sha256::digest(identity)[..12]);
    let check = if super::notifications::updates_for(account) {
        " data-check-updates"
    } else {
        ""
    };
    let route = super::notifications::ROUTE;
    let activity = if account.allows(Permission::ActivityRead) {
        r#"<a class="notification-all" href="/activity">Voir toute l’activité</a>"#
    } else {
        ""
    };
    format!(
        r#"<div class="notification-menu" data-notifications="{route}" data-account="{key}"{check}>
<button type="button" class="button button--quiet" data-notification-bell aria-label="Notifications" aria-haspopup="dialog" aria-controls="notification-panel" aria-expanded="false" disabled>{}<span data-notification-count aria-hidden="true" hidden></span></button>
<dialog class="notification-panel" id="notification-panel" aria-labelledby="notifications-heading">
<header class="notification-heading"><h2 id="notifications-heading">Notifications</h2>
<button type="button" class="notification-text-action" data-notification-read disabled>Tout marquer comme lu</button></header>
<div class="notification-filters" role="group" aria-label="Filtrer les notifications">
<button type="button" class="button button--quiet" data-notification-filter="all" aria-pressed="true">Toutes</button>
<button type="button" class="button button--quiet" data-notification-filter="unread" aria-pressed="false">Non lues</button></div>
<p class="notification-status" data-notification-status role="status">Chargement des notifications…</p>
<ul class="notification-list" data-notification-list></ul>
<div class="notification-browser" data-notification-browser hidden><p><strong>Alertes du navigateur</strong> · <span data-notification-browser-state></span></p>
<button type="button" class="button button--quiet" data-notification-browser-toggle hidden></button></div>
{activity}
<template data-notification-mark-icons>{}{}</template>
<template data-toast-close-icon>{}</template>
</dialog></div><span class="notification-announcement" data-notification-announcement role="status"></span>
<div class="toast-region" data-toast-region role="status" aria-label="Messages récents"></div>"#,
        icon(BELL),
        icon(CHECK),
        icon(ENVELOPE),
        icon(CLOSE),
    )
}

pub(super) fn page(section: ConsoleSection, title: &str, content: &str) -> Reply {
    page_with_action(section, title, content, None)
}

pub(super) fn page_with_action(
    section: ConsoleSection,
    title: &str,
    content: &str,
    action: Option<(&str, &str)>,
) -> Reply {
    console(
        section,
        title,
        content,
        &CONSOLE_SCRIPT,
        Heading::Legacy { action, back: None },
    )
}

pub(super) fn page_with_back(
    section: ConsoleSection,
    title: &str,
    content: &str,
    back: (&str, &str),
) -> Reply {
    console(
        section,
        title,
        content,
        &CONSOLE_SCRIPT,
        Heading::Legacy {
            action: None,
            back: Some(back),
        },
    )
}

pub(super) fn page_with_header(
    section: ConsoleSection,
    header: components::PageHeader<'_>,
    content: &str,
) -> Reply {
    console(
        section,
        header.title,
        content,
        &CONSOLE_SCRIPT,
        Heading::Shared(header),
    )
}

pub(super) fn debian_configurator(title: &str, content: &str) -> Reply {
    configurator(ConsoleSection::Presets, title, content)
}

// Le même éditeur, sur la fiche d’un appareil.
pub(super) fn device_configurator(title: &str, content: &str) -> Reply {
    configurator(ConsoleSection::Devices, title, content)
}

fn configurator(section: ConsoleSection, title: &str, content: &str) -> Reply {
    console(
        section,
        title,
        content,
        &DEBIAN_SCRIPT,
        Heading::Legacy {
            action: None,
            back: None,
        },
    )
}

fn quick_search(show: impl Fn(ConsoleSection) -> bool) -> (String, String) {
    let trigger = format!(
        r#"<button type="button" class="button--quiet quick-search-trigger" data-search-open hidden aria-label="Recherche rapide" aria-haspopup="dialog" aria-controls="quick-search" aria-keyshortcuts="Control+k Meta+k">{}<span>Recherche rapide</span></button>"#,
        icon(SEARCH)
    );
    let mut dialog = format!(r#"<dialog id="quick-search" class="quick-search" aria-labelledby="quick-search-title">
<header><h2 id="quick-search-title">Recherche rapide</h2><form method="dialog"><button type="submit" class="button--quiet" aria-label="Fermer la recherche">{}</button></form></header>"#, icon(CLOSE));
    if show(ConsoleSection::Devices) {
        dialog.push_str(r#"<form action="/admin/inventaire" method="get" role="search" class="quick-search-form"><div class="field"><label for="quick-search-query">Rubrique, nom d’hôte, adresse IP ou MAC</label><input type="search" id="quick-search-query" name="q" autocomplete="off" maxlength="120" autofocus></div><button class="button--quiet">Rechercher dans l’inventaire</button></form>"#);
    } else {
        dialog.push_str(r#"<div class="field"><label for="quick-search-query">Rubrique</label><input type="search" id="quick-search-query" autocomplete="off" maxlength="120" autofocus></div>"#);
    }
    dialog.push_str(r#"<nav aria-label="Rubriques" class="quick-search-links">"#);
    for &(_, links) in &NAVIGATION {
        for &(path, name, section, _) in links {
            if show(section) {
                write!(dialog, r#"<a href="{path}" data-search-entry>{name}</a>"#).expect("write to String");
            }
        }
    }
    for &(path, name, section) in SETTINGS_LINKS {
        if show(section) {
            write!(dialog, r#"<a href="{path}" data-search-entry data-search-group="Paramètres">{name}</a>"#)
                .expect("write to String");
        }
    }
    dialog.push_str(r#"</nav><p class="record-meta" data-search-empty role="status" hidden></p></dialog>"#);
    (trigger, dialog)
}

enum Heading<'a> {
    Legacy {
        action: Option<(&'a str, &'a str)>,
        back: Option<(&'a str, &'a str)>,
    },
    Shared(components::PageHeader<'a>),
}

fn legacy_heading(
    layout: &mut String,
    title: &str,
    action: Option<(&str, &str)>,
    back: Option<(&str, &str)>,
) {
    if let Some((path, label)) = back {
        layout.push_str(r#"<nav class="page-links" aria-label="Retour"><a class="back-link" href=""#);
        escape(layout, path);
        layout.push_str(r#"">"#);
        layout.push_str(&icon(ARROW_LEFT));
        escape(layout, label);
        layout.push_str("</a></nav>");
    }
    if action.is_some() {
        layout.push_str(r#"<header class="console-page-heading">"#);
    }
    layout.push_str("<h1>");
    escape(layout, title);
    layout.push_str("</h1>");
    if let Some((path, label)) = action {
        write!(
            layout,
            r#"<a class="button button--quiet" href="{path}">{label}</a></header>"#
        )
        .expect("write to String");
    }
}

fn console(
    section: ConsoleSection,
    title: &str,
    content: &str,
    script: &PageScript,
    heading: Heading<'_>,
) -> Reply {
    let brand = brand();
    let (mask, notices, profile, drawer_profile) = NAVIGATION_CONTEXT.with_borrow(|context| {
        context.as_ref().map_or_else(
            || (u16::MAX, String::new(), String::new(), String::new()),
            |nav| {
                let notices = super::notifications::available_to(&nav.account)
                    .then(|| notification_menu(&nav.account))
                    .unwrap_or_default();
                let links = profile_links(&nav.account, section);
                let profile = profile_menu(&nav.account, &links, false);
                let drawer = profile_menu(&nav.account, &links, true);
                (nav.mask, notices, profile, drawer)
            },
        )
    });
    let show = |section: ConsoleSection| section.bit() & mask != 0;
    let home = if show(ConsoleSection::Overview) {
        "/overview"
    } else {
        visible_home(show)
    };
    let (mut navigation, search) = quick_search(show);
    for (group, links) in NAVIGATION {
        if !links.iter().any(|(_, _, item, _)| show(*item)) {
            continue;
        }
        write!(navigation, r#"<div class="rail-group" role="group" aria-label="{group}"><p class="rail-group-title" aria-hidden="true"><span>{group}</span></p>"#).expect("write to String");
        for &(path, name, item, glyph) in links {
            if !show(item) {
                continue;
            }
            let current = if item == section {
                r#" aria-current="page""#
            } else {
                ""
            };
            write!(
                navigation,
                r#"<a href="{path}" aria-label="{name}"{current}>{}<span>{name}</span></a>"#,
                icon(glyph)
            )
            .expect("write to String");
        }
        navigation.push_str("</div>");
    }
    // The account menu already links to the personal page.
    let listed = |item: ConsoleSection| item != ConsoleSection::Profile && show(item);
    let mut settings = SETTINGS_LINKS
        .iter()
        .filter(|(_, _, item)| listed(*item))
        .peekable();
    if settings.peek().is_some() {
        let current = SETTINGS_LINKS
            .iter()
            .any(|(_, _, item)| *item == section && listed(*item));
        let active = if current { " open data-active" } else { "" };
        write!(
            navigation,
            r#"<details class="rail-settings"{active}><summary class="rail-settings-toggle" aria-label="Paramètres">{}<span>Paramètres</span>{}</summary><div class="rail-submenu">"#,
            icon(SETTINGS_ICON), icon(CHEVRON),
        )
        .expect("write to String");
        for &(path, name, item) in settings {
            let current = if item == section {
                r#" aria-current="page""#
            } else {
                ""
            };
            write!(navigation, r#"<a href="{path}"{current}>{name}</a>"#).expect("write to String");
        }
        navigation.push_str("</div></details>");
    }
    let section_title = NAVIGATION
        .iter()
        .flat_map(|(_, links)| links.iter())
        .map(|&(_, name, item, _)| (name, item))
        .chain(SETTINGS_LINKS.iter().map(|&(_, name, item)| (name, item)))
        .find_map(|(name, item)| (item == section).then_some(name))
        .unwrap_or("TWT Deploy");
    let mut layout = format!(
        r##"<a class="skip-link" href="#main">Aller au contenu</a>
<div class="workspace"><aside class="sidebar" data-sidebar>
<a class="brand-link" href="{home}" aria-label="TWT Deploy">{brand}</a>
<nav class="rail" id="desktop-navigation" aria-label="Navigation principale">{navigation}</nav>
<footer class="sidebar-footer">{profile}<button type="button" class="button button--quiet sidebar-toggle" data-sidebar-toggle aria-label="Replier le panneau" title="Replier le panneau" aria-controls="desktop-navigation" aria-expanded="true">{}<span>Replier le panneau</span></button></footer>
</aside><div class="console-body">
<header class="masthead"><button type="button" class="button button--quiet mobile-toggle" aria-label="Ouvrir le menu de navigation" aria-haspopup="dialog" aria-controls="mobile-navigation" aria-expanded="false">{}</button>
<span class="masthead-label">{section_title}</span><div class="masthead-actions">{notices}</div></header>
<dialog id="mobile-navigation" class="mobile-drawer" aria-label="Navigation TWT Deploy">
<div class="drawer-body"><div class="drawer-header"><a class="brand-link" href="{home}">{brand}</a><form method="dialog"><button type="submit" class="button button--quiet drawer-close" aria-label="Fermer le menu" autofocus>{}</button></form></div>
<nav class="rail" aria-label="Navigation principale">{navigation}</nav>{drawer_profile}</div></dialog>
<main id="main" class="console-main" tabindex="-1">"##,
        icon(SIDEBAR),
        icon(MENU),
        icon(CLOSE),
    );
    match heading {
        Heading::Legacy { action, back } => legacy_heading(&mut layout, title, action, back),
        Heading::Shared(header) => header.render(&mut layout),
    }
    layout.push_str(content);
    write!(
        layout,
        r#"</main><footer class="credit">{CREDIT} · <a href="{}" target="_blank" rel="noopener noreferrer">Code source</a></footer></div></div>"#,
        super::updates::source()
    )
    .expect("write to String");
    layout.push_str(&search);
    document(
        "console",
        title,
        &layout,
        StatusCode::OK,
        Some(script),
        "",
    )
}

pub(super) fn guest(title: &str, content: &str, status: StatusCode) -> Reply {
    document("guest", title, &guest_layout(title, content), status, None, "")
}

/// A guest page that moves on to `target` by itself. A redirection would not do after a
/// provider's callback: the browser would treat the redirected request as cross-site and withhold
/// the `SameSite=Strict` session cookie, while a navigation started by this page is same-site.
pub(super) fn guest_continue(title: &str, content: &str, target: &str) -> Reply {
    let mut link = String::new();
    escape(&mut link, target);
    let content = format!(r#"{content}<p><a class="button" href="{link}">Continuer</a></p>"#);
    let refresh = format!(r#"<meta http-equiv="refresh" content="0;url={link}">"#);
    document("guest", title, &guest_layout(title, &content), StatusCode::OK, None, &refresh)
}

fn guest_layout(title: &str, content: &str) -> String {
    let mut layout = format!(
        r#"<div class="auth-layout">
<header class="auth-brand">{}</header>
<div class="auth-image"><p>Inventaire et<br>déploiement réseau</p></div>
<main class="auth-main"><div class="auth-content"><h1>"#,
        brand()
    );
    escape(&mut layout, title);
    layout.push_str("</h1>");
    layout.push_str(content);
    write!(layout, "</div></main><footer class=\"credit\">{CREDIT}</footer></div>").expect("write to String");
    layout
}

fn document(
    class: &str,
    title: &str,
    layout: &str,
    status: StatusCode,
    script: Option<&PageScript>,
    head: &str,
) -> Reply {
    let mut html = String::from(
        r#"<!doctype html><html lang="fr"><head><meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1, viewport-fit=cover"><title>"#,
    );
    escape(&mut html, title);
    let style_version = STYLE_VERSION.as_str();
    let script = script.unwrap_or(&GUEST_SCRIPT);
    let source = &script.source;
    let remaining = NAVIGATION_CONTEXT.with_borrow(|context| {
        context.as_ref().and_then(|nav| nav.session_remaining)
    });
    let session = remaining
        .map(|seconds| format!(r#" data-session-remaining="{seconds}""#))
        .unwrap_or_default();
    write!(
        html,
        r#" · TWT Deploy</title>{head}<meta name="color-scheme" content="light dark"><script>{source}</script>
<link rel="icon" type="image/svg+xml" href="{MARK}">
<link rel="stylesheet" href="/console-assets/style.css?v={style_version}"></head><body class="{class}"{session}>{layout}"#
    )
    .expect("write to String");
    html.push_str("</body></html>");
    html_reply(status, &script.policy, html)
}

/// The page of the React console, whose scripts are all separate files.
pub(super) fn app(page: &'static [u8]) -> Reply {
    let policy = format!("{POLICY}; script-src 'self'; connect-src 'self'");
    html_reply(StatusCode::OK, &policy, page)
}

fn html_reply(status: StatusCode, policy: &str, html: impl Into<Bytes>) -> Reply {
    Response::builder()
        .status(status)
        .header(header::CONTENT_TYPE, "text/html; charset=utf-8")
        .header(header::CACHE_CONTROL, "no-store")
        // A restrictive no-referrer policy also suppresses the Origin of
        // browser form submissions checked by the console.
        .header(header::REFERRER_POLICY, "same-origin")
        .header(header::X_CONTENT_TYPE_OPTIONS, "nosniff")
        .header("Content-Security-Policy", policy)
        .body(bytes(html))
        .expect("valid console page")
}

pub(super) fn asset(path: &str, head: bool) -> Option<Reply> {
    let (kind, data): (&str, &'static [u8]) = match path {
        "/console-assets/style.css" => ("text/css; charset=utf-8", STYLE),
        "/console-assets/mark.svg" => (
            "image/svg+xml",
            include_bytes!("../../../app/public/favicon.svg"),
        ),
        "/console-assets/mona.woff2" => (
            "font/woff2",
            include_bytes!("../../../app/public/fonts/mona-sans-latin-wght-normal.woff2"),
        ),
        "/console-assets/chevron.svg" => ("image/svg+xml", include_bytes!("ui/chevron.svg")),
        "/console-assets/almalinux.svg" => (
            "image/svg+xml",
            include_bytes!("../../../app/public/img/distros/almalinux.svg"),
        ),
        "/console-assets/alpine.svg" => ("image/svg+xml", include_bytes!("ui/alpine-brandmark.svg")),
        "/console-assets/centos.svg" => (
            "image/svg+xml",
            include_bytes!("../../../app/public/img/distros/centos.svg"),
        ),
        "/console-assets/fedora.svg" => (
            "image/svg+xml",
            include_bytes!("../../../app/public/img/distros/fedora.svg"),
        ),
        "/console-assets/proxmox.svg" => {
            ("image/svg+xml", include_bytes!("ui/proxmox-brandmark.svg"))
        }
        "/console-assets/rocky.svg" => (
            "image/svg+xml",
            include_bytes!("../../../app/public/img/distros/rocky.svg"),
        ),
        "/console-assets/debian.svg" => (
            "image/svg+xml",
            include_bytes!("../../../app/public/img/distros/debian.svg"),
        ),
        "/console-assets/ubuntu.svg" => (
            "image/svg+xml",
            include_bytes!("../../../app/public/img/distros/ubuntu.svg"),
        ),
        "/console-assets/red-hat.svg" => ("image/svg+xml", include_bytes!("ui/red-hat.svg")),
        "/console-assets/windows-11.png" => ("image/png", include_bytes!("ui/windows-11.png")),
        "/console-assets/server-room.webp" => ("image/webp", include_bytes!("ui/server-room.webp")),
        _ => return None,
    };
    Some(
        Response::builder()
            .header(header::CONTENT_TYPE, kind)
            .header(header::CONTENT_LENGTH, data.len())
            .header(
                header::CACHE_CONTROL,
                "public, max-age=3600, must-revalidate",
            )
            .header(header::X_CONTENT_TYPE_OPTIONS, "nosniff")
            .body(bytes(if head { &[] } else { data }))
            .expect("valid console asset"),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use http_body_util::BodyExt;

    #[tokio::test]
    async fn every_layout_names_twt_cloud_once() {
        let pages = [
            guest("Connexion", "", StatusCode::OK),
            wizard_document(None, "Bienvenue", "", StatusCode::OK, None),
            page(ConsoleSection::Overview, "Vue d’ensemble", ""),
        ];
        for page in pages {
            let html = page.into_body().collect().await.unwrap().to_bytes();
            let html = std::str::from_utf8(&html).unwrap();
            assert!(html.contains(" · TWT Deploy</title>"));
            assert_eq!(html.matches("Propulsé par TWT Cloud").count(), 1);
            assert!(html.contains(r#"<a href="https://www.twtcloud.com" target="_blank""#));
        }
    }

    #[tokio::test]
    async fn the_console_links_to_its_source() {
        let page = page(ConsoleSection::Overview, "Vue d’ensemble", "");
        let html = page.into_body().collect().await.unwrap().to_bytes();
        let html = std::str::from_utf8(&html).unwrap();
        assert_eq!(html.matches(">Code source</a>").count(), 1);
        assert!(html.contains(r#"<a href="https://github.com/TWTCloud/twt-deploy" target="_blank""#));
    }

    #[test]
    fn navigation_looks_up_page_elements_only_after_the_document_is_parsed() {
        // The script is inlined in <head>: a lookup that runs earlier finds no
        // form in the body and silently installs no listener.
        let opening = "document.addEventListener('DOMContentLoaded', () => {\n";
        let closing = "\n}, { once: true });\n";
        let start = NAVIGATION_SCRIPT
            .find(opening)
            .expect("navigation waits for the document")
            + opening.len();
        let end = NAVIGATION_SCRIPT
            .rfind(closing)
            .expect("navigation closes its handler");
        for early in [&NAVIGATION_SCRIPT[..start], &NAVIGATION_SCRIPT[end..]] {
            for lookup in [
                "querySelector",
                "getElementById",
                "getElementsBy",
                "document.body",
            ] {
                assert!(
                    !early.contains(lookup),
                    "{lookup} runs before DOMContentLoaded"
                );
            }
        }
    }

    #[test]
    fn account_menu_names_its_purpose_and_account_in_both_layouts() {
        let db = rusqlite::Connection::open_in_memory().unwrap();
        db.execute_batch(include_str!("../../../app/db/schema.sqlite.sql"))
            .unwrap();
        let username = r#"Équipe "PXE" & <ops>"#;
        let account = super::super::access::account(&db, username, true)
            .unwrap()
            .unwrap();

        for drawer in [false, true] {
            let menu = profile_menu(&account, "", drawer);
            assert!(menu.contains(
                r#"<summary class="button button--quiet" aria-label="Menu du compte « Équipe &quot;PXE&quot; &amp; &lt;ops&gt; »">"#,
            ));
            assert!(menu.contains(
                r#"<span class="profile-name" title="Équipe &quot;PXE&quot; &amp; &lt;ops&gt;">Équipe &quot;PXE&quot; &amp; &lt;ops&gt;</span>"#,
            ));
        }
    }

    #[test]
    fn the_notification_menu_links_to_the_activity_only_for_accounts_allowed_to_read_it() {
        let db = crate::web::testing::database();
        for (name, permissions, activity) in [
            ("inventory", vec![Permission::DevicesRead], false),
            (
                "activity",
                vec![Permission::DevicesRead, Permission::ActivityRead],
                true,
            ),
        ] {
            let mask = permissions
                .into_iter()
                .fold(0_i64, |mask, permission| mask | (1 << permission as u8));
            db.execute(
                "INSERT INTO users(username,password_hash,permissions) VALUES(?1,'fixture',?2)",
                rusqlite::params![name, mask],
            )
            .unwrap();
            let account = super::super::access::account(&db, name, false)
                .unwrap()
                .unwrap();
            let menu = notification_menu(&account);
            assert_eq!(menu.contains(r#"href="/activity""#), activity, "{name}");
            assert!(menu.contains("data-toast-region"), "{name}");
        }
    }

    #[test]
    fn the_personal_page_is_listed_in_the_account_menu_not_in_the_settings() {
        let db = crate::web::testing::database();
        let account = super::super::access::account(&db, "demo", true).unwrap().unwrap();
        let _navigation = navigation_for(&account, None);
        for section in [ConsoleSection::Settings, ConsoleSection::Profile] {
            let html = crate::web::testing::html(page(section, "Essai", ""));
            for settings in html.split(r#"<div class="rail-submenu">"#).skip(1) {
                let settings = settings.split("</details>").next().unwrap();
                assert!(settings.contains(">Comptes et droits</a>"));
                assert!(!settings.contains(super::super::profile::ROUTE));
            }
            assert!(html.contains(r#"class="rail-submenu""#) && html.contains("<span>Mon profil</span>"));
            assert_eq!(
                html.contains(r#"<details class="rail-settings" open data-active>"#),
                section == ConsoleSection::Settings
            );
        }
    }
}
