// SPDX-License-Identifier: AGPL-3.0-only

use crate::{
    disk_identity::{valid_wwid, SOLE_DISK},
    preseed,
    pxe::normalize_mac,
};
use base64::{engine::general_purpose::STANDARD, Engine};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::net::Ipv4Addr;

pub const PREFIX: &str = "/pxe/linux/auto/";

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub enum Source {
    Ubuntu(String),
    Proxmox(String),
    Rhel9(String),
    Rpm { distro: String, version: String },
}

#[derive(Deserialize, Serialize)]
pub struct Plan {
    pub source: Source,
    pub arch: String,
    pub boot_mac: String,
    pub client: Ipv4Addr,
    pub disk: String,
    pub serial: String,
    /// Nature de `serial` : vide pour un numéro de série, sinon `wwid` ou `single`, la taille en
    /// octets du seul disque de la machine.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub identity: String,
    pub hostname: String,
    pub login: String,
    pub password_hash: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub proxmox_email: String,
    #[serde(default, skip_serializing_if = "Regional::is_default")]
    pub regional: Regional,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ansible: Option<preseed::AnsibleAccess>,
}

impl Plan {
    pub fn valid(&self) -> bool {
        matches!(self.arch.as_str(), "amd64" | "arm64")
            && match &self.source {
                Source::Rpm { distro, version } => {
                    crate::catalog::rpm_repository(distro, version, &self.arch).is_some()
                }
                Source::Proxmox(version) => crate::catalog::proxmox::version(version).is_some(),
                _ => true,
            }
            && normalize_mac(&self.boot_mac).as_deref() == Some(self.boot_mac.as_str())
            && !self.client.is_loopback()
            && !self.client.is_unspecified()
            && !self.client.is_multicast()
            && !self.client.is_broadcast()
            && preseed::whole_disk(&self.disk)
            && !self.serial.is_empty()
            && self.serial.len() <= 128
            && self
                .serial
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
            && match self.identity.as_str() {
                "" => true,
                "wwid" => valid_wwid(&self.serial),
                // La réponse de Proxmox VE ne sait ni compter les disques ni lire leur taille.
                SOLE_DISK => {
                    !matches!(self.source, Source::Proxmox(_))
                        && self.serial.bytes().all(|b| b.is_ascii_digit())
                }
                _ => false,
            }
            && if matches!(&self.source, Source::Proxmox(_)) {
                valid_fqdn(&self.hostname)
                    && self.login == "root"
                    && valid_email(&self.proxmox_email)
            } else {
                valid_hostname(&self.hostname) && preseed::technical_account(&self.login)
            }
            && self.password_hash.starts_with("$6$")
            && preseed::sanitized_hash(&self.password_hash).is_some()
            && self.regional.refusal().is_none()
            && self.ansible.as_ref().is_none_or(|access| {
                !matches!(self.source, Source::Proxmox(_))
                    && access.valid()
                    && access.user != self.login
            })
    }

    pub fn configuration(
        &self,
        machine_mac: &str,
        token: &str,
        server: Ipv4Addr,
        port: u16,
    ) -> Option<String> {
        if !self.valid() || !crate::install::valid_token(token) {
            return None;
        }
        let boot_mac = &self.boot_mac;
        let machine_mac = normalize_mac(machine_mac)?;
        let guard = self.guard(&boot_mac);
        let authority = authority(server, port);
        let mut launcher = preseed::first_boot_script(server, port, &machine_mac, token);
        if matches!(&self.source, Source::Rhel9(_) | Source::Rpm { .. }) {
            launcher = launcher.replace("ssh.service", "sshd.service");
        }
        let target = "/etc/systemd/system-generators/pxe-first-boot";
        let rpm = matches!(self.source, Source::Rhel9(_) | Source::Rpm { .. });
        let mut save = format!(
            "umask 077\nmkdir -p /etc/systemd/system-generators\nprintf '%s' '{}' | base64 -d > {target}\nchmod 0700 {target}",
            STANDARD.encode(launcher)
        );
        let mut fingerprint = String::new();
        if let Some(access) = &self.ansible {
            let user = &access.user;
            use std::fmt::Write;
            write!(
                save,
                "\nif id -u {user} >/dev/null 2>&1; then exit 1; fi\n{}\nssh-keygen -A",
                access.commands("")
            )
            .ok()?;
            if rpm {
                write!(save, "\nsystemctl enable sshd.service\nrestorecon -RF /home/{user}/.ssh /etc/sudoers.d/{user} /etc/ssh").ok()?;
            }
            let chroot = if rpm { "" } else { "chroot /target " };
            fingerprint = format!(
                "ssh_key=$({chroot}/usr/bin/ssh-keygen -E sha256 -lf /etc/ssh/ssh_host_ed25519_key.pub)\nssh_fingerprint=$(printf '%s\\n' \"$ssh_key\" | awk '{{print $2}}')\n"
            );
        }
        let fingerprint_arg = if self.ansible.is_some() {
            " --data-urlencode \"ssh_host_fingerprint=$ssh_fingerprint\""
        } else {
            ""
        };
        let end = format!(
            "{fingerprint}status=$(curl -fsS --connect-timeout 5 --max-time 15 --retry 3 --retry-connrefused \
             --output /dev/null --write-out '%{{http_code}}' --data 'first_boot=1'{fingerprint_arg} \
             -H 'Authorization: Bearer {token}' \
             'http://{authority}/api/install-end?mac={machine_mac}&status=success')\n[ \"$status\" = 200 ]"
        );
        match &self.source {
            Source::Proxmox(_) => None,
            Source::Ubuntu(_) => {
                let late = format!(
                    "set -eu\ncurtin in-target --target=/target -- /bin/sh -ec \
                     \"$(printf '%s' '{}' | base64 -d)\"\n{end}",
                    STANDARD.encode(&save)
                );
                // JSON is valid YAML and safely quotes every value and command.
                let mut content = json!({"autoinstall": {
                    "version": 1,
                    "refresh-installer": {"update": false},
                    "apt": {"geoip": false, "fallback": "offline-install"},
                    "identity": {
                        "hostname": self.hostname,
                        "username": self.login,
                        "password": self.password_hash
                    },
                    "ssh": {"install-server": true, "allow-pw": true},
                    "storage": {"layout": {"name": "lvm", "match": {"path": self.disk}}},
                    "packages": ["curl"],
                    "early-commands": [["/bin/sh", "-ec", guard]],
                    "late-commands": [["/bin/sh", "-ec", late]],
                    "shutdown": "reboot"
                }});
                if self.ansible.is_some() {
                    content["autoinstall"]["packages"] =
                        json!(["curl", "sudo", "python3", "iproute2"]);
                    content["autoinstall"]["user-data"] = json!({"ssh_deletekeys": false});
                }
                Some(format!("#cloud-config\n{content}\n"))
            }
            Source::Rhel9(_) | Source::Rpm { .. } => {
                let disk = self.disk.strip_prefix("/dev/")?;
                let header = if matches!(&self.source, Source::Rhel9(_)) {
                    "#version=RHEL9\n"
                } else {
                    ""
                };
                // Fedora Server ne publie plus d’environnement minimal ; celui-ci n’installe que « core ».
                let environment = match &self.source {
                    Source::Rpm { distro, .. } if distro == "fedora" => "custom-environment",
                    _ => "minimal-environment",
                };
                let signals = kickstart_signals(&authority, &machine_mac, token);
                let repo = match &self.source {
                    Source::Rhel9(repo) if repo.starts_with(crate::media::RHEL_PREFIX) => {
                        format!("http://{authority}{repo}")
                    }
                    Source::Rhel9(repo) => repo.clone(),
                    Source::Rpm { distro, version } => {
                        crate::catalog::rpm_repository(distro, version, &self.arch)?
                    }
                    Source::Ubuntu(_) | Source::Proxmox(_) => {
                        unreachable!("Not a Kickstart installation")
                    }
                };
                let (packages, appstream) = match (&self.ansible, &self.source) {
                    (None, _) => ("", String::new()),
                    // Le Python d’origine d’Enterprise Linux 8 est trop ancien pour Ansible Core.
                    (Some(_), Source::Rpm { version, .. }) if version == "8" => (
                        "\nopenssh-server\nsudo\npython3.11\niproute",
                        format!("repo --name=pxe-appstream --baseurl={}\n", repo.replacen("/BaseOS/", "/AppStream/", 1)),
                    ),
                    (Some(_), _) => ("\nopenssh-server\nsudo\npython3\niproute", String::new()),
                };
                Some(format!(
                    "{header}{}\n\
                     network --bootproto=dhcp --device={boot_mac} --activate --hostname={}\n\
                     url --url={}\n{appstream}firstboot --disable\nrootpw --lock\n\
                     user --name={} --groups=wheel --iscrypted --password={}\n\
                     cmdline\nreboot\nignoredisk --only-use={disk}\n\
                     clearpart --all --initlabel --drives={disk}\nautopart --type=lvm --nohome\n\
                     %pre --erroronfail --log=/tmp/pxe-tools-guard.log\n\
                     {signals}\nstep=partitioning_started\n{guard}\n\
                     phase disk-guard success\ncheckpoint info ''\n%end\n\
                     %onerror\n{signals}\nstep=partitioning_started\n{}\nfailed\n%end\n\
                     %packages\n@^{environment}\ncurl{packages}\n%end\n\
                     %post --erroronfail\n{signals}\nstep=late_command_started\n{}\nset -eu\n\
                     phase late-command running\ncheckpoint info ''\n\
                     {save}\nrestorecon {target}\nphase late-command success\n{end}\n%end\n",
                    self.regional.kickstart(),
                    self.hostname,
                    repo,
                    self.login,
                    self.password_hash,
                    reason("Erreur de l’installateur, détaillée à l’écran de l’appareil"),
                    reason("La configuration finale n’a pas abouti"),
                ))
            }
        }
    }

    fn guard(&self, boot_mac: &str) -> String {
        let arch = if self.arch == "arm64" {
            "aarch64"
        } else {
            "x86_64"
        };
        format!(
            "set -eu\nexport LC_ALL=C\n\
             {}\ntest -d /sys/firmware/efi\n\
             {}\ntest \"$(uname -m)\" = {arch}\n\
             udevadm settle\n\
             {}\ngrep -Fiqx -- '{boot_mac}' /sys/class/net/*/address\n\
             {}\n{}test -b '{}'\n",
            reason("L’appareil n’a pas démarré en UEFI"),
            reason("L’architecture ne correspond pas à l’inventaire"),
            reason("La carte réseau de démarrage est absente"),
            reason("Le disque cible ne correspond pas à l’inventaire"),
            self.disk_check(),
            self.disk
        )
    }

    /// Le disque cible, vérifié par l’installateur juste avant d’écrire : un échec l’arrête.
    fn disk_check(&self) -> String {
        if self.identity.is_empty() {
            return format!(
                "disks=$(lsblk -dnpo NAME,TYPE,SERIAL)\n\
                 actual=$(printf '%s\\n' \"$disks\" | awk -v serial='{}' '$2 == \"disk\" && toupper($3) == toupper(serial) && NF == 3 {{ print $1 }}')\n\
                 test \"$actual\" = '{}'\n",
                self.serial, self.disk
            );
        }
        // Sans numéro de série, la règle est celle de l’installation Debian, par le même script :
        // en mode strict, le disque doit aussi porter le chemin prévu.
        // L’installateur Anaconda n’a pas `base64` : le script est écrit tel quel, sans ses
        // commentaires accentués, et relit en clair la valeur, déjà limitée à des caractères sûrs.
        let script = preseed::DISK_GUARD
            .replace("__BOOTMODE__", "")
            .replace("__TOKEN__", "");
        let script: Vec<_> = script
            .lines()
            .filter(|line| !line.trim_start().starts_with('#'))
            .collect();
        let mut check = format!(
            "(\nset +eu\nbase64() {{ cat; }}\n\
             set -- strict '' - '' '{}:{}={}'\n{}\n)\n",
            self.disk,
            self.identity,
            self.serial,
            script.join("\n")
        );
        if self.identity == SOLE_DISK {
            // sysfs ne donne pas le numéro des disques SATA et SCSI ; udev, présent ici, le donne.
            check.push_str(&format!(
                "udev=$(lsblk -dnpo SERIAL '{}')\n\
                 test -z \"$(printf '%s' \"$udev\" | tr -d '[:space:]')\"\n",
                self.disk
            ));
        }
        check
    }
}

/// Langues proposées : celles que la console de l’appareil sait écrire, en alphabet latin.
pub const LOCALES: &[(&str, &str)] = &[
    ("fr_FR.UTF-8", "Français (France)"),
    ("fr_BE.UTF-8", "Français (Belgique)"),
    ("fr_CA.UTF-8", "Français (Canada)"),
    ("fr_CH.UTF-8", "Français (Suisse)"),
    ("fr_LU.UTF-8", "Français (Luxembourg)"),
    ("en_US.UTF-8", "Anglais (États-Unis)"),
    ("en_GB.UTF-8", "Anglais (Royaume-Uni)"),
    ("de_DE.UTF-8", "Allemand (Allemagne)"),
    ("de_AT.UTF-8", "Allemand (Autriche)"),
    ("de_CH.UTF-8", "Allemand (Suisse)"),
    ("es_ES.UTF-8", "Espagnol (Espagne)"),
    ("es_MX.UTF-8", "Espagnol (Mexique)"),
    ("it_IT.UTF-8", "Italien"),
    ("nl_NL.UTF-8", "Néerlandais (Pays-Bas)"),
    ("nl_BE.UTF-8", "Néerlandais (Belgique)"),
    ("pt_PT.UTF-8", "Portugais (Portugal)"),
    ("pt_BR.UTF-8", "Portugais (Brésil)"),
    ("da_DK.UTF-8", "Danois"),
    ("fi_FI.UTF-8", "Finnois"),
    ("nb_NO.UTF-8", "Norvégien"),
    ("sv_SE.UTF-8", "Suédois"),
    ("cs_CZ.UTF-8", "Tchèque"),
    ("hu_HU.UTF-8", "Hongrois"),
    ("pl_PL.UTF-8", "Polonais"),
    ("ro_RO.UTF-8", "Roumain"),
    ("sk_SK.UTF-8", "Slovaque"),
];

/// Claviers proposés, écrits comme pour Debian : disposition X, puis variante entre parenthèses.
/// Le paquet `kbd` des distributions RPM fournit la console de chacun sous le nom
/// `disposition-variante`.
pub const KEYMAPS: &[(&str, &str)] = &[
    ("fr(latin9)", "Français (latin9)"),
    ("fr", "Français"),
    ("fr(bepo)", "Français (bépo)"),
    ("be", "Belge"),
    ("ca", "Canadien français"),
    ("ch(fr)", "Suisse romand"),
    ("ch", "Suisse alémanique"),
    ("us", "Américain"),
    ("us(intl)", "Américain international"),
    ("gb", "Britannique"),
    ("de", "Allemand"),
    ("de(nodeadkeys)", "Allemand sans touches mortes"),
    ("at", "Autrichien"),
    ("es", "Espagnol"),
    ("latam", "Espagnol (Amérique latine)"),
    ("it", "Italien"),
    ("nl", "Néerlandais"),
    ("pt", "Portugais"),
    ("br", "Brésilien"),
    ("dk", "Danois"),
    ("fi", "Finnois"),
    ("no", "Norvégien"),
    ("se", "Suédois"),
    ("cz", "Tchèque"),
    ("hu", "Hongrois"),
    ("pl", "Polonais"),
    ("ro", "Roumain"),
    ("sk", "Slovaque"),
];

/// Langue, clavier et fuseau d’un Kickstart, sous les mêmes clés que la recette Debian. Un champ
/// vide garde l’anglais, le clavier américain ou l’heure UTC des recettes sans ces choix.
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(default)]
pub struct Regional {
    #[serde(skip_serializing_if = "String::is_empty")]
    pub locale: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub keymap: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub zone: String,
}

impl Regional {
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }

    /// Ce que propose un nouveau formulaire : les valeurs par défaut de Debian.
    pub fn proposed() -> Self {
        Self {
            locale: preseed::DEFAULT_LOCALE.into(),
            keymap: preseed::DEFAULT_KEYMAP.into(),
            zone: preseed::DEFAULT_ZONE.into(),
        }
    }

    /// Les choix enregistrés dans les options avancées d’un modèle.
    pub fn saved(advanced: &Value) -> Self {
        let text = |section: &str, key: &str| {
            advanced[section][key].as_str().unwrap_or_default().to_owned()
        };
        Self {
            locale: text("localization", "locale"),
            keymap: text("localization", "keymap"),
            zone: text("timezone", "zone"),
        }
    }

    /// Les options avancées du modèle ; `Null` quand rien n’est choisi.
    pub fn advanced(&self) -> Value {
        let mut advanced = json!({});
        for (section, key, value) in [
            ("localization", "locale", &self.locale),
            ("localization", "keymap", &self.keymap),
            ("timezone", "zone", &self.zone),
        ] {
            if !value.is_empty() {
                advanced[section][key] = json!(value);
            }
        }
        if self.is_default() {
            Value::Null
        } else {
            advanced
        }
    }

    /// Le premier champ inconnu, avec sa phrase. Seules des valeurs de listes fermées passent :
    /// aucune ne peut ajouter une ligne au Kickstart.
    pub fn refusal(&self) -> Option<(&'static str, &'static str)> {
        let unknown = |value: &str, list: &[(&str, &str)]| {
            !value.is_empty() && !list.iter().any(|(id, _)| *id == value)
        };
        if unknown(&self.locale, LOCALES) {
            Some(("locale", "Cette langue n’est pas prise en charge. Choisissez une langue de la liste."))
        } else if unknown(&self.keymap, KEYMAPS) {
            Some(("keymap", "Ce clavier n’est pas pris en charge. Choisissez un clavier de la liste."))
        } else if !self.zone.is_empty() && !crate::preset_import::zone_valid(&self.zone) {
            Some(("zone", "Ce fuseau horaire est inconnu. Indiquez un nom comme Europe/Paris, ou UTC."))
        } else {
            None
        }
    }

    fn kickstart(&self) -> String {
        let locale = match self.locale.as_str() {
            "" => "en_US.UTF-8",
            locale => locale,
        };
        let keyboard = match self.keymap.trim_end_matches(')').split_once('(') {
            _ if self.keymap.is_empty() => String::from("us"),
            Some((layout, variant)) => {
                format!("--vckeymap={layout}-{variant} --xlayouts='{layout} ({variant})'")
            }
            None => format!("--vckeymap={0} --xlayouts='{0}'", self.keymap),
        };
        let zone = match self.zone.as_str() {
            "" | "UTC" => "Etc/UTC",
            zone => zone,
        };
        format!("lang {locale}\nkeyboard {keyboard}\ntimezone {zone} --utc")
    }
}

/// Chaîne JSON sans caractère accentué : dracut relit le Kickstart avant toute locale UTF-8.
fn reason(text: &str) -> String {
    let escaped: String = text
        .chars()
        .map(|character| {
            if character.is_ascii() {
                character.to_string()
            } else {
                format!("\\u{:04x}", character as u32)
            }
        })
        .collect();
    format!("reason='{escaped}'")
}

/// Anaconda n’exécute pas `%onerror` quand `%pre` ou `%post` échoue : chaque script signale
/// donc lui-même son échec.
fn kickstart_signals(authority: &str, mac: &str, token: &str) -> String {
    format!(
        r#"send() {{ curl -fsS --connect-timeout 5 --max-time 15 -o /dev/null "$@" || true; }}
phase() {{ send -H 'Authorization: Bearer {token}' "http://{authority}/api/task-phase?task=install&mac={mac}&phase=$1&status=$2"; }}
checkpoint() {{
    send -H 'Authorization: Bearer {token}' -H 'Content-Type: application/json' --data-raw "$2" \
        "http://{authority}/api/internal/checkpoint?mac={mac}&code=$step&level=$1"
}}
failed() {{
    checkpoint error "{{\"raison\":\"$reason\"}}"
    send -H 'Authorization: Bearer {token}' --data '' 'http://{authority}/api/install-end?mac={mac}&status=failed'
}}
trap 'code=$?; [ "$code" = 0 ] || failed; exit "$code"' EXIT"#
    )
}

pub fn valid_fqdn(value: &str) -> bool {
    value.len() <= 253 && value.contains('.') && value.split('.').all(valid_hostname)
}

pub(crate) fn valid_email(value: &str) -> bool {
    value.len() <= 254
        && value.split_once('@').is_some_and(|(local, host)| {
            !local.is_empty()
                && local
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b".+_-".contains(&b))
                && valid_fqdn(host)
        })
}

pub fn valid_hostname(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 63
        && !name.starts_with('-')
        && !name.ends_with('-')
        && name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

pub fn authority(server: Ipv4Addr, port: u16) -> String {
    if port == 80 {
        server.to_string()
    } else {
        format!("{server}:{port}")
    }
}

#[cfg(test)]
mod reusable_linux_model {
    use super::*;

    // Extract generated printf payloads as data. Never execute installer commands.
    fn payload(script: &str) -> String {
        let (_, rest) = script.split_once("printf '%s' '").unwrap();
        let (encoded, _) = rest.split_once("' | base64 -d").unwrap();
        String::from_utf8(STANDARD.decode(encoded).unwrap()).unwrap()
    }

    fn characterize(source: Source) {
        let login = "fixtureadmin";
        let password = "offline-fixture-only";
        let hash = preseed::hash_installation_password(password).unwrap();
        let server = Ipv4Addr::new(192, 0, 2, 1);
        let targets = [
            ("node-a", "02:00:00:00:00:01", "/dev/sda", "FIXTURE-A", "a"),
            (
                "node-b",
                "02:00:00:00:00:02",
                "/dev/nvme0n1",
                "FIXTURE-B",
                "b",
            ),
        ];
        for (index, &(name, mac, disk, serial, digit)) in targets.iter().enumerate() {
            let token = digit.repeat(64);
            let mut plan = Plan {
                source: source.clone(),
                arch: "amd64".into(),
                boot_mac: mac.into(),
                client: Ipv4Addr::new(192, 0, 2, 10 + index as u8),
                disk: disk.into(),
                serial: serial.into(),
                identity: String::new(),
                hostname: name.into(),
                login: login.into(),
                password_hash: hash.to_string(),
                proxmox_email: String::new(),
                regional: Regional::default(),
                ansible: None,
            };
            let answer = plan.configuration(mac, &token, server, 80).unwrap();
            let (guard, finish, save) = match &source {
                Source::Ubuntu(_) => {
                    let cloud: serde_json::Value =
                        serde_json::from_str(answer.strip_prefix("#cloud-config\n").unwrap())
                            .unwrap();
                    let config = &cloud["autoinstall"];
                    assert_eq!(
                        config["identity"],
                        json!({"hostname": name, "username": login, "password": hash.as_str()})
                    );
                    assert_eq!(
                        config["storage"]["layout"],
                        json!({"name":"lvm","match":{"path":disk}})
                    );
                    assert_eq!(config["shutdown"], "reboot");
                    let early = config["early-commands"][0][2].as_str().unwrap();
                    let late = config["late-commands"][0][2].as_str().unwrap();
                    (early.to_owned(), late.to_owned(), payload(late))
                }
                Source::Rhel9(_) => {
                    let drive = disk.strip_prefix("/dev/").unwrap();
                    for line in [
                        "#version=RHEL9".to_owned(),
                        format!(
                            "user --name={login} --groups=wheel --iscrypted --password={}",
                            hash.as_str()
                        ),
                        format!(
                            "network --bootproto=dhcp --device={mac} --activate --hostname={name}"
                        ),
                        format!("ignoredisk --only-use={drive}"),
                        format!("clearpart --all --initlabel --drives={drive}"),
                        "autopart --type=lvm --nohome".to_owned(),
                        "reboot".to_owned(),
                    ] {
                        assert!(answer.lines().any(|entry| entry == line));
                    }
                    let guard = answer
                        .split_once("%pre --erroronfail")
                        .unwrap()
                        .1
                        .split_once("%end")
                        .unwrap()
                        .0;
                    let finish = answer.split_once("%post --erroronfail").unwrap().1;
                    (guard.to_owned(), finish.to_owned(), finish.to_owned())
                }
                _ => unreachable!(),
            };
            assert!(guard.contains(&format!("grep -Fiqx -- '{mac}'")));
            assert!(guard.contains(&format!("awk -v serial='{serial}'")));
            assert!(guard.contains(&format!("test \"$actual\" = '{disk}'")));
            assert!(finish.contains(&format!("/api/install-end?mac={mac}&status=success")));
            assert!(finish.contains("first_boot=1"));
            assert!(
                !finish.contains("phase late-command running")
                    || finish.contains("phase late-command success")
            );
            assert!(save.contains("/etc/systemd/system-generators/pxe-first-boot"));
            let launcher = payload(&save);
            assert!(launcher.contains("code=os_first_boot&ack=1"));
            assert!(launcher.contains(mac));
            assert!(launcher.contains(&token));
            let (other_name, other_mac, other_disk, other_serial, _) = targets[1 - index];
            for rendered in [&answer, &save, &launcher] {
                for forbidden in [password, other_name, other_mac, other_disk, other_serial] {
                    assert!(!rendered.contains(forbidden));
                }
            }
            plan.password_hash = password.into();
            assert!(plan.configuration(mac, &token, server, 80).is_none());
            plan.password_hash = hash.to_string();
            plan.serial.clear();
            assert!(plan.configuration(mac, &token, server, 80).is_none());
        }
    }

    #[test]
    fn each_installer_provisions_the_same_ansible_account_and_reports_its_host_identity() {
        let db = rusqlite::Connection::open_in_memory().unwrap();
        db.execute_batch(
            "CREATE TABLE settings(key TEXT, value TEXT);
             INSERT INTO settings(key,value) VALUES ('ansible_enabled','on'),
             ('ansible_target_user','provisioning'),
             ('ansible_ssh_pubkey','ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIExempleFictif');",
        )
        .unwrap();
        let mut sources = vec![
            Source::Ubuntu("24.04".into()),
            Source::Ubuntu("26.04".into()),
            Source::Rhel9("https://repo.example.invalid/rhel9".into()),
        ];
        sources.extend(
            ["almalinux", "rocky", "centos", "fedora"].map(|distro| Source::Rpm {
                distro: distro.into(),
                version: if distro == "fedora" { "45" } else { "9" }.into(),
            }),
        );
        sources.extend(["almalinux", "rocky"].map(|distro| Source::Rpm {
            distro: distro.into(),
            version: "8".into(),
        }));
        let mac = "02:00:00:00:00:01";
        let server = Ipv4Addr::new(192, 0, 2, 1);
        for source in sources {
            let plan = Plan {
                source,
                arch: "amd64".into(),
                boot_mac: mac.into(),
                client: Ipv4Addr::new(192, 0, 2, 9),
                disk: "/dev/sda".into(),
                serial: "DEMO".into(),
                identity: String::new(),
                hostname: "srv-demo".into(),
                login: "operator".into(),
                password_hash: "$6$demo$exemple".into(),
                proxmox_email: String::new(),
                regional: Regional::default(),
                ansible: preseed::AnsibleAccess::read(&db).unwrap(),
            };
            let answer = plan
                .configuration(mac, &"a".repeat(64), server, 8080)
                .unwrap();
            let (late, save) = if matches!(plan.source, Source::Ubuntu(_)) {
                let cloud: Value =
                    serde_json::from_str(answer.strip_prefix("#cloud-config\n").unwrap()).unwrap();
                assert_eq!(cloud["autoinstall"]["user-data"]["ssh_deletekeys"], false);
                let late = cloud["autoinstall"]["late-commands"][0][2]
                    .as_str()
                    .unwrap();
                (late.to_owned(), payload(late))
            } else {
                let python = match &plan.source {
                    Source::Rpm { version, .. } if version == "8" => {
                        assert!(answer.contains("/8/AppStream/x86_64/os"));
                        "python3.11"
                    }
                    _ => "python3",
                };
                assert!(answer.contains(&format!("openssh-server\nsudo\n{python}\niproute")));
                let late = answer
                    .split_once("%post --erroronfail")
                    .unwrap()
                    .1
                    .to_owned();
                assert!(late.contains(
                    "systemctl enable sshd.service\nrestorecon -RF /home/provisioning/.ssh"
                ));
                assert!(payload(&late).contains("After=network-online.target sshd.service"));
                (late.clone(), late)
            };
            assert!(late.contains("ssh_host_ed25519_key.pub"));
            assert!(late.contains(r#"--data-urlencode "ssh_host_fingerprint=$ssh_fingerprint""#));
            assert!(late.contains("http://192.0.2.1:8080/api/install-end"));
            assert!(save.contains("/home/provisioning/.ssh/authorized_keys"));
            assert!(save.contains("visudo -cf /etc/sudoers.d/provisioning"));
            assert!(payload(&save).contains("os_first_boot&ack=1"));
        }
    }

    #[test]
    fn ubuntu_autoinstall() {
        characterize(Source::Ubuntu("24.04".into()));
    }

    #[test]
    fn rhel_kickstart() {
        characterize(Source::Rhel9("https://repo.example.invalid/rhel9".into()));
    }
}

#[cfg(test)]
mod kickstart {
    use super::*;
    use std::process::Command;

    const MAC: &str = "02:00:00:00:00:01";

    fn plan(distro: &str, version: &str) -> Plan {
        Plan {
            source: Source::Rpm {
                distro: distro.into(),
                version: version.into(),
            },
            arch: "amd64".into(),
            boot_mac: MAC.into(),
            client: Ipv4Addr::new(192, 0, 2, 10),
            disk: "/dev/sda".into(),
            serial: "FIXTURE-A".into(),
            identity: String::new(),
            hostname: "node-a".into(),
            login: "fixtureadmin".into(),
            password_hash: preseed::hash_installation_password("offline-fixture-only")
                .unwrap()
                .to_string(),
            proxmox_email: String::new(),
            regional: Regional::default(),
            ansible: None,
        }
    }

    fn render(plan: &Plan) -> Option<String> {
        plan.configuration(MAC, &"a".repeat(64), Ipv4Addr::new(192, 0, 2, 1), 80)
    }

    fn answer(distro: &str, version: &str) -> String {
        render(&plan(distro, version)).unwrap()
    }

    fn regional(locale: &str, keymap: &str, zone: &str) -> Regional {
        Regional {
            locale: locale.into(),
            keymap: keymap.into(),
            zone: zone.into(),
        }
    }

    #[test]
    fn a_plan_recorded_without_language_keeps_its_answer() {
        let stored = serde_json::to_value(plan("almalinux", "10")).unwrap();
        assert!(stored.get("regional").is_none());
        let plan: Plan = serde_json::from_value(stored).unwrap();
        assert!(render(&plan).unwrap().starts_with(
            "lang en_US.UTF-8\nkeyboard us\ntimezone Etc/UTC --utc\nnetwork --bootproto=dhcp "
        ));
    }

    #[test]
    fn language_keyboard_and_time_zone_follow_the_kickstart_syntax() {
        for (choice, expected) in [
            (
                regional("fr_FR.UTF-8", "fr(latin9)", "Europe/Paris"),
                "lang fr_FR.UTF-8\nkeyboard --vckeymap=fr-latin9 --xlayouts='fr (latin9)'\ntimezone Europe/Paris --utc\n",
            ),
            (
                regional("de_CH.UTF-8", "ch", "UTC"),
                "lang de_CH.UTF-8\nkeyboard --vckeymap=ch --xlayouts='ch'\ntimezone Etc/UTC --utc\n",
            ),
            (
                regional("", "gb", ""),
                "lang en_US.UTF-8\nkeyboard --vckeymap=gb --xlayouts='gb'\ntimezone Etc/UTC --utc\n",
            ),
        ] {
            let mut plan = plan("rocky", "9");
            plan.regional = choice;
            let stored = serde_json::to_value(&plan).unwrap();
            let plan: Plan = serde_json::from_value(stored).unwrap();
            let answer = render(&plan).unwrap();
            assert!(answer.starts_with(expected), "{answer}");
            assert!(answer.is_ascii());
        }
    }

    #[test]
    fn an_unknown_value_never_reaches_the_kickstart() {
        for (choice, field) in [
            (regional("xx_YY.UTF-8", "", ""), "locale"),
            (regional("fr_FR.UTF-8\n%pre", "", ""), "locale"),
            (regional("", "fr-latin9", ""), "keymap"),
            (regional("", "us'\nrootpw demo", ""), "keymap"),
            (regional("", "", "Europe/Atlantide"), "zone"),
            (regional("", "", "Europe/Paris\nreboot"), "zone"),
            (regional("", "", "Europe/Paris --nontp"), "zone"),
        ] {
            assert_eq!(choice.refusal().map(|(field, _)| field), Some(field), "{choice:?}");
            let mut plan = plan("almalinux", "10");
            plan.regional = choice;
            assert!(render(&plan).is_none(), "{field}");
        }
    }

    #[test]
    fn the_proposed_values_are_known_and_survive_a_model() {
        let proposed = Regional::proposed();
        assert_eq!(proposed.refusal(), None);
        assert_eq!(Regional::saved(&proposed.advanced()), proposed);
        assert_eq!(Regional::default().advanced(), Value::Null);
        assert_eq!(Regional::saved(&Value::Null), Regional::default());
    }

    #[test]
    fn each_distribution_gets_an_environment_that_it_publishes() {
        for (distro, version, environment) in [
            ("almalinux", "10", "@^minimal-environment"),
            ("rocky", "9", "@^minimal-environment"),
            ("fedora", "45", "@^custom-environment"),
        ] {
            let answer = answer(distro, version);
            assert!(answer.lines().any(|line| line == environment), "{distro}");
            assert!(answer.is_ascii(), "{distro}");
            for section in ["%pre --erroronfail", "%onerror", "%post --erroronfail"] {
                let (_, script) = answer.split_once(section).unwrap();
                let (script, _) = script.split_once("%end").unwrap();
                assert!(script.contains("&status=failed"), "{distro}: {section}");
            }
        }
    }

    // Only the signals run, with curl replaced: no installer command is executed.
    fn signals(ending: &str) -> (Option<i32>, String) {
        let script = format!(
            "curl() {{ printf '%s\\n' \"$*\"; }}\n{}\nstep=partitioning_started\n{}\nset -eu\n{ending}\n",
            kickstart_signals("192.0.2.1", MAC, "jeton"),
            reason("Disque différent"),
        );
        let output = Command::new("bash").args(["-c", &script]).output().unwrap();
        (
            output.status.code(),
            String::from_utf8(output.stdout).unwrap(),
        )
    }

    #[test]
    fn a_script_that_stops_reports_its_reason_then_closes_the_installation() {
        let (code, calls) = signals("false\ncheckpoint info ''");
        let calls: Vec<_> = calls.lines().collect();
        assert_eq!(code, Some(1));
        assert_eq!(calls.len(), 2, "{calls:?}");
        assert!(calls[0].contains(r#"{"raison":"Disque diff\u00e9rent"}"#), "{calls:?}");
        assert!(calls[0].ends_with("code=partitioning_started&level=error"), "{calls:?}");
        assert!(calls[1].ends_with(&format!("/api/install-end?mac={MAC}&status=failed")), "{calls:?}");

        let (code, calls) = signals("checkpoint info ''");
        assert_eq!(code, Some(0));
        assert_eq!(calls.lines().count(), 1, "{calls}");
        assert!(calls.trim_end().ends_with("code=partitioning_started&level=info"), "{calls}");
    }
}

#[cfg(test)]
mod disks_without_serial {
    use super::*;
    use std::{path::PathBuf, process::Command};

    const WWID: &str = "NAA.60022480112233445566778899AABBCC";
    const SIZE: u64 = 137_438_953_472;

    /// Un faux disque sous un faux `/sys/block` : nom, taille, numéro de série, WWID Hyper-V.
    type Disk<'a> = (&'a str, u64, &'a str, &'a str);

    struct Sysfs(PathBuf);

    impl Sysfs {
        fn new(disks: &[Disk]) -> Self {
            let root = std::env::temp_dir()
                .join(format!("pxe-disks-{}", crate::random_hex::<8>().unwrap()));
            std::fs::create_dir_all(root.join("block")).unwrap();
            for &(name, size, serial, wwid) in disks {
                let disk = root.join("block").join(name);
                std::fs::create_dir_all(disk.join("device")).unwrap();
                std::fs::write(disk.join("size"), (size / 512).to_string()).unwrap();
                if !serial.is_empty() {
                    std::fs::write(disk.join("device/serial"), serial).unwrap();
                }
                if !wwid.is_empty() {
                    std::fs::write(disk.join("device/vendor"), "Msft    ").unwrap();
                    std::fs::write(disk.join("device/model"), "Virtual Disk    ").unwrap();
                    std::fs::write(disk.join("device/wwid"), wwid.to_ascii_lowercase()).unwrap();
                }
            }
            Self(root)
        }
    }

    impl Drop for Sysfs {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn plan(source: Source, identity: &str, value: &str) -> Plan {
        Plan {
            source,
            arch: "amd64".into(),
            boot_mac: "02:00:00:00:00:01".into(),
            client: Ipv4Addr::new(192, 0, 2, 10),
            disk: "/dev/sda".into(),
            serial: value.into(),
            identity: identity.into(),
            hostname: "node-a".into(),
            login: "fixtureadmin".into(),
            password_hash: preseed::hash_installation_password("offline-fixture-only")
                .unwrap()
                .to_string(),
            proxmox_email: String::new(),
            regional: Regional::default(),
            ansible: None,
        }
    }

    // Only the disk check runs, on a fake /sys and with lsblk replaced: no disk is read.
    fn accepts(plan: &Plan, disks: &[Disk], udev: &str) -> bool {
        let sysfs = Sysfs::new(disks);
        let script = format!(
            "lsblk() {{ printf '%s\\n' '{udev}'; }}\nset -eu\n{}",
            plan.disk_check()
        );
        Command::new("sh")
            .args(["-c", &script])
            .env("PXE_GUARD_SYSFS", sysfs.0.join("block"))
            .env("PXE_GUARD_SYSROOT", &sysfs.0)
            .status()
            .unwrap()
            .success()
    }

    fn rhel() -> Source {
        Source::Rhel9("https://repo.example.invalid/rhel9".into())
    }

    #[test]
    fn a_disk_without_identifier_is_installed_only_when_it_is_still_the_only_one() {
        let plan = plan(rhel(), SOLE_DISK, &SIZE.to_string());
        let bare: Disk = ("sda", SIZE, "", "");
        assert!(accepts(&plan, &[bare], ""));
        for (case, disks, udev) in [
            ("second disk", vec![bare, ("sdb", SIZE, "", "")], ""),
            ("second named disk", vec![bare, ("sdb", SIZE, "DEMO-02", "")], ""),
            ("other size", vec![("sda", SIZE * 2, "", "")], ""),
            ("other name", vec![("vda", SIZE, "", "")], ""),
            ("serial now readable", vec![("sda", SIZE, "DEMO-01", "")], ""),
            ("serial seen by udev", vec![bare], "DEMO-01"),
            ("WWID now readable", vec![("sda", SIZE, "", WWID)], ""),
            ("no disk", vec![], ""),
        ] {
            assert!(!accepts(&plan, &disks, udev), "{case}");
        }
    }

    #[test]
    fn a_wwid_accepts_only_its_own_disk_at_the_planned_path() {
        let plan = plan(rhel(), "wwid", WWID);
        let other = "NAA.600224800000000000000000000000FF";
        assert!(accepts(&plan, &[("sda", SIZE, "", WWID)], ""));
        assert!(accepts(&plan, &[("sda", SIZE, "", WWID), ("sdb", SIZE, "", other)], ""));
        for (case, disks) in [
            ("different disk", vec![("sda", SIZE, "", other)]),
            ("no identifier", vec![("sda", SIZE, "", "")]),
            ("duplicated", vec![("sda", SIZE, "", WWID), ("sdb", SIZE, "", WWID)]),
            ("renamed", vec![("sda", SIZE, "", other), ("sdb", SIZE, "", WWID)]),
        ] {
            assert!(!accepts(&plan, &disks, ""), "{case}");
        }
    }

    #[test]
    fn a_serial_number_is_still_the_only_proof_for_an_identified_disk() {
        let plan = plan(rhel(), "", "DEMO-01");
        assert!(accepts(&plan, &[], "/dev/sda disk demo-01"));
        assert!(!accepts(&plan, &[], "/dev/sda disk DEMO-02"));
        assert!(!accepts(&plan, &[], "/dev/sda disk"));
        assert!(!accepts(&plan, &[], "/dev/sdb disk DEMO-01"));
    }

    #[test]
    fn each_installer_receives_the_check_and_proxmox_refuses_a_disk_without_identifier() {
        let single = SIZE.to_string();
        let server = Ipv4Addr::new(192, 0, 2, 1);
        let configuration = |plan: &Plan| {
            plan.configuration(&plan.boot_mac, &"a".repeat(64), server, 80)
        };
        for source in [rhel(), Source::Ubuntu("24.04".into())] {
            for (identity, value) in [(SOLE_DISK, single.as_str()), ("wwid", WWID)] {
                let answer = configuration(&plan(source.clone(), identity, value)).unwrap();
                assert!(answer.contains(&format!("set -- strict '' - '' '/dev/sda:{identity}={value}'")), "{identity}");
                assert!(answer.is_ascii(), "{identity}");
            }
        }
        for (identity, value) in [
            (SOLE_DISK, "64 Go"),
            ("wwid", "NAA.SHORT"),
            ("unknown", "DEMO-01"),
        ] {
            assert!(!plan(rhel(), identity, value).valid(), "{identity} {value}");
        }
        let mut proxmox = plan(Source::Proxmox("9.3-1".into()), SOLE_DISK, &single);
        proxmox.login = "root".into();
        proxmox.hostname = "pve01.example.test".into();
        proxmox.proxmox_email = "admin@example.test".into();
        assert!(!proxmox.valid());
        proxmox.identity = "wwid".into();
        proxmox.serial = WWID.into();
        assert!(proxmox.valid());
    }
}
