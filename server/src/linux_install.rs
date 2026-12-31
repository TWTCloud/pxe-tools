// SPDX-License-Identifier: AGPL-3.0-only

use crate::{
    catalog::proxmox::Product,
    disk_identity::{valid_wwid, SOLE_DISK},
    preseed,
    pxe::normalize_mac,
};
use base64::{engine::general_purpose::STANDARD, Engine};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::net::Ipv4Addr;

pub(crate) mod storage;

pub const PREFIX: &str = "/pxe/linux/auto/";

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub enum Source {
    Ubuntu(String),
    Proxmox(String),
    ProxmoxBackup(String),
    Rhel9(String),
    Agama { distro: String, image: String },
    XcpNg,
    Rpm { distro: String, version: String },
}

impl Source {
    pub(crate) fn supports_ansible(&self) -> bool {
        matches!(self, Self::Ubuntu(_)) || self.kickstart()
    }

    pub(crate) fn kickstart(&self) -> bool {
        matches!(self, Self::Rhel9(_) | Self::Rpm { .. })
    }

    pub(crate) fn ram_stage2_arguments(&self, arch: &str) -> Option<&'static str> {
        if self.detached_live_rootfs(arch) {
            // Ce Dracut crée sinon une boucle sur /overlay, supprimé au changement de racine.
            return Some("rd.live.ram=1 rd.live.overlay.overlayfs=1");
        }
        matches!(self, Self::Rpm { distro, version }
            if distro == "fedora" || (distro == "oracle" && version == "10.3")
                || (distro == "rocky" && version == "10" && matches!(arch, "amd64" | "arm64")))
            .then_some("rd.live.ram=1")
    }

    fn detached_live_rootfs(&self, arch: &str) -> bool {
        self.alma8_amd64(arch)
            || (arch == "amd64"
                && matches!(self, Self::Rpm { distro, version }
                    if distro == "oracle" && version == "9.9"))
    }

    pub(crate) fn alma8_amd64(&self, arch: &str) -> bool {
        arch == "amd64" && matches!(self, Self::Rpm { distro, version }
            if distro == "almalinux" && version == "8")
    }

    pub(crate) fn proxmox(&self) -> Option<(Product, &str)> {
        match self {
            Self::Proxmox(version) => Some((Product::Ve, version)),
            Self::ProxmoxBackup(version) => Some((Product::Backup, version)),
            _ => None,
        }
    }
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) storage: Option<storage::Layout>,
    pub hostname: String,
    pub login: String,
    pub password_hash: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub proxmox_email: String,
    #[serde(default, skip_serializing_if = "Regional::is_default")]
    pub regional: Regional,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub admin_user_pubkeys: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ansible: Option<preseed::AnsibleAccess>,
}

impl Plan {
    pub fn valid(&self) -> bool {
        let proxmox = self.source.proxmox();
        matches!(self.arch.as_str(), "amd64" | "arm64")
            && proxmox.is_none_or(|(product, version)| product.supports(version, &self.arch))
            && match &self.source {
                Source::XcpNg => self.arch == "amd64",
                Source::Agama { distro, image } => match distro.as_str() {
                    "opensuse" => image == crate::catalog::suse::LEAP,
                    "sles" => crate::media::digest(image),
                    _ => false,
                },
                Source::Rpm { distro, version } if distro == "oracle" => {
                    crate::catalog::oracle::media(version, &self.arch).is_some()
                }
                Source::Rpm { distro, version } => {
                    crate::catalog::rpm_repository(distro, version, &self.arch).is_some()
                }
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
                // La réponse de Proxmox ne sait ni compter les disques ni lire leur taille.
                SOLE_DISK => {
                    proxmox.is_none()
                        && !matches!(self.source, Source::Agama { .. } | Source::XcpNg)
                        && self.serial.bytes().all(|b| b.is_ascii_digit())
                }
                _ => false,
            }
            && if proxmox.is_some() {
                valid_fqdn(&self.hostname)
                    && self.login == "root"
                    && valid_email(&self.proxmox_email)
            } else if self.source == Source::XcpNg {
                valid_hostname(&self.hostname) && self.login == "root"
            } else {
                valid_hostname(&self.hostname) && preseed::technical_account(&self.login)
            }
            && self
                .storage
                .as_ref()
                .is_none_or(|layout| self.source.kickstart() && layout.valid(&self.disk))
            && self.password_hash.starts_with("$6$")
            && preseed::sanitized_hash(&self.password_hash).is_some()
            && self.regional.refusal().is_none()
            && (self.admin_user_pubkeys.is_empty()
                || self.source.kickstart()
                    && self.admin_user_pubkeys.len() <= 8192
                    && preseed::public_keys(&self.admin_user_pubkeys).all(preseed::public_key))
            && self.ansible.as_ref().is_none_or(|access| {
                self.source.supports_ansible()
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
        version: &str,
    ) -> Option<String> {
        if !self.valid() || !crate::install::valid_token(token) {
            return None;
        }
        let boot_mac = &self.boot_mac;
        let machine_mac = normalize_mac(machine_mac)?;
        let guard = self.guard(boot_mac);
        let authority = authority(server, port);
        let mut launcher = preseed::first_boot_script(server, port, &machine_mac, token);
        if matches!(
            &self.source,
            Source::Rhel9(_) | Source::Rpm { .. } | Source::Agama { .. }
        ) {
            launcher = launcher.replace("ssh.service", "sshd.service");
        }
        let target = "/etc/systemd/system-generators/pxe-first-boot";
        let rpm = self.source.kickstart();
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
            let chroot = if rpm { r#"chroot "$root" "# } else { "chroot /target " };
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
            Source::Proxmox(_) | Source::ProxmoxBackup(_) | Source::XcpNg => None,
            Source::Agama { distro, .. } => {
                let product = if distro == "opensuse" {
                    "openSUSE_Leap"
                } else {
                    "SLES"
                };
                // The storage search also rejects a missing persistent link if the
                // device changes between the guard and application of the profile.
                let profile = json!({
                    "product": {"id": product},
                    "hostname": {"static": self.hostname},
                    "user": {
                        "fullName": self.login, "userName": self.login,
                        "password": self.password_hash, "hashedPassword": true
                    },
                    "software": {"packages": ["curl", "openssh-server"]},
                    "storage": {
                        "boot": {"configure": true, "device": "system"},
                        "drives": [{
                            "alias": "system",
                            "search": {"condition": {"name": "@TWT_DISK@"}, "ifNotFound": "error"},
                            "partitions": [{"search": "*", "delete": true}, {"generate": "default"}]
                        }]
                    },
                    "scripts": {"post": [{
                        "name": "pxe-first-boot",
                        "chroot": true,
                        "content": format!("#!/bin/sh\nset -eu\n{save}\n{end}\n")
                    }]}
                });
                let signals = install_signals(&authority, &machine_mac, token);
                // Agama may continue after a script error. Only a successful guard can
                // publish the local profile named by inst.auto.
                Some(format!(
                    "#!/bin/bash\nset -eu\numask 077\nprofile=/run/twt-deploy-profile.json\n\
                     {signals}\nstep=partitioning_started\n{}\n\
                     rm -f -- \"$profile\" \"$profile.tmp\"\n{guard}\n\
                     {}\n\
                     sed \"s|@TWT_DISK@|$target|\" > \"$profile.tmp\" <<'PROFILE'\n\
                     {profile}\nPROFILE\nmv -- \"$profile.tmp\" \"$profile\"\nphase disk-guard success\ncheckpoint info ''\n",
                    reason("Le profil Agama ne peut pas être enregistré"),
                    self.persistent_disk(),
                ))
            }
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
                let header = match &self.source {
                    Source::Rhel9(_) if version.starts_with("10.") => {
                        if self.identity == SOLE_DISK {
                            return None;
                        }
                        "#version=RHEL10\n"
                    }
                    Source::Rhel9(_) => "#version=RHEL9\n",
                    _ => "",
                };
                // Fedora Server ne publie plus d’environnement minimal ; celui-ci n’installe que « core ».
                let environment = match &self.source {
                    Source::Rpm { distro, .. } if distro == "fedora" => "custom-environment",
                    _ => "minimal-environment",
                };
                let signals = install_signals(&authority, &machine_mac, token);
                let (repo, mut appstream) = match &self.source {
                    Source::Rhel9(repo) if repo.starts_with(crate::media::RHEL_PREFIX) => {
                        (format!("http://{authority}{repo}"), None)
                    }
                    Source::Rhel9(repo) => (repo.clone(), None),
                    Source::Rpm { distro, version } if distro == "oracle" => {
                        let media = crate::catalog::oracle::media(version, &self.arch)?;
                        (
                            format!("http://{authority}{}", media.repo),
                            media.appstream.map(|path| format!("http://{authority}{path}")),
                        )
                    }
                    Source::Rpm { distro, version } => {
                        (crate::catalog::rpm_repository(distro, version, &self.arch)?, None)
                    }
                    Source::Ubuntu(_)
                    | Source::Proxmox(_)
                    | Source::ProxmoxBackup(_)
                    | Source::XcpNg
                    | Source::Agama { .. } => {
                        unreachable!("Not a Kickstart installation")
                    }
                };
                let failure_report = format!(
                    "report_failure() {{\n    printf '%b\\n' \"$reason\" >&2\n    anaconda_log /tmp | curl -fsS --connect-timeout 5 --max-time 15 -o /dev/null \\\n        -H 'Authorization: Bearer {token}' --data-urlencode 'anaconda_log@-' \\\n        'http://{authority}/api/install-end?mac={machine_mac}&status=failed' 2>/dev/null\n}}\n{ANACONDA_LOG}"
                );
                let signals = format!("{failure_report}\n{signals}");
                let mut accounts = String::new();
                for key in preseed::public_keys(&self.admin_user_pubkeys) {
                    accounts.push_str(&sshkey(&self.login, key));
                }
                let packages = match (&self.ansible, &self.source) {
                    (None, _) if accounts.is_empty() => "",
                    (None, _) => "\nopenssh-server",
                    // Le Python d’origine d’Enterprise Linux 8 est trop ancien pour Ansible Core.
                    (Some(_), Source::Rpm { version, .. }) if version == "8" => {
                        appstream = Some(repo.replacen("/BaseOS/", "/AppStream/", 1));
                        "\nopenssh-server\nsudo\npython3.11\niproute"
                    }
                    (Some(_), _) => "\nopenssh-server\nsudo\npython3\niproute",
                };
                let appstream = appstream
                    .map(|url| format!("repo --name=pxe-appstream --baseurl={url}\n"))
                    .unwrap_or_default();
                if !accounts.is_empty() {
                    accounts.push_str("services --enabled=sshd\n");
                }
                let guards = self.hardware_guard(boot_mac);
                let storage = storage::script(self)?;
                Some(format!(
                    "{header}{}\n\
                     network --bootproto=dhcp --device={boot_mac} --activate --hostname={}\n\
                     url --url={}\n{appstream}firstboot --disable\nrootpw --lock\n\
                     user --name={} --groups=wheel --iscrypted --password={}\n\
                     {accounts}cmdline\nreboot\n%include /tmp/twt-deploy-storage.ks\n\
                     %pre --erroronfail --log=/tmp/pxe-tools-guard.log\n\
                     {signals}\nstep=partitioning_started\n{guards}\n{storage}\n\
                     phase disk-guard success\ncheckpoint info ''\n%end\n\
                     %onerror\n{signals}\nstep=partitioning_started\n{}\nfailed\n%end\n\
                     %packages\n@^{environment}\ncurl{packages}\n%end\n\
                     %post --erroronfail --nochroot\n{signals}\nstep=late_command_started\n{}\nset -eu\n\
                     phase late-command running\ncheckpoint info ''\n\
                     root=/mnt/sysroot\n[ -f \"$root/etc/os-release\" ] || root=/mnt/sysimage\n\
                     chroot \"$root\" /bin/sh -eu <<'TARGET'\n{save}\nrestorecon {target}\nTARGET\n\
                     phase late-command success\n{end}\n%end\n",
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
        format!(
            "{}{}\n{}test -b '{}'\n",
            self.hardware_guard(boot_mac),
            reason("Le disque cible ne correspond pas à l’inventaire"),
            self.disk_check(),
            self.disk
        )
    }

    fn hardware_guard(&self, boot_mac: &str) -> String {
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
             {}\ngrep -Fiqx -- '{boot_mac}' /sys/class/net/*/address\n",
            reason("L’appareil n’a pas démarré en UEFI"),
            reason("L’architecture ne correspond pas à l’inventaire"),
            reason("La carte réseau de démarrage est absente"),
        )
    }

    pub(crate) fn xcp_answer(
        &self,
        mac: &str,
        token: &str,
        authority: &str,
        seed: &str,
        launcher: &str,
    ) -> String {
        let signals = install_signals(authority, mac, token).replace("--data-raw", "--data-binary");
        let guard = self.guard(&self.boot_mac);
        let persistent_disk = self.persistent_disk();
        let target = "/etc/systemd/system-generators/pxe-first-boot";
        let payload = STANDARD.encode(
            launcher
                .replace("ssh.service", "sshd.service")
                .replace("--data-raw", "--data-binary"),
        );
        let repo = crate::catalog::xcp_ng::PREFIX;
        // The generator must succeed and produce XML before XCP-ng can parse any target disk.
        format!(
            r#"#!/bin/bash
set -eu
umask 077
{signals}
step=partitioning_started
reason='Les paramètres de XCP-ng ne peuvent pas être préparés'
marker=/run/twt-deploy-xcp-first-boot
case "$XS_STAGE" in
answerfile)
    rm -f -- "$marker"
    {persistent_disk}
    {guard}
    test "$(readlink -f -- "$target")" = '{disk}'
    phase disk-guard success
    checkpoint info ''
    sed "s|@TWT_DISK@|$target|" <<'ANSWERS'
<installation mode="fresh" sr-type="ext">
    <primary-disk guest-storage="true" preserve-first-partition="false">@TWT_DISK@</primary-disk>
    <hostname>{hostname}</hostname>
    <root-password type="hash">{hash}</root-password>
    <source type="url">http://{authority}{repo}</source>
    <admin-interface hwaddr="{boot_mac}" proto="dhcp"/>
    <script stage="filesystem-populated" type="url">{seed}xcp-ng.sh</script>
    <script stage="installation-complete" type="url">{seed}xcp-ng.sh</script>
</installation>
ANSWERS
    ;;
filesystem-populated)
    step=late_command
    reason='Le signal de premier démarrage de XCP-ng ne peut pas être installé'
    test -n "$1"
    mkdir -p "$1/etc/systemd/system-generators"
    printf '%s' '{payload}' | base64 -d > "$1{target}"
    chmod 0700 "$1{target}"
    touch "$marker"
    ;;
installation-complete)
    step=late_command
    reason='L’installation de XCP-ng a échoué ou le signal de premier démarrage est absent'
    test "$1" = 0 && test -f "$marker" || exit 1
    curl -fsS --connect-timeout 5 --max-time 15 --retry 3 -o /dev/null --data 'first_boot=1' \
        -H 'Authorization: Bearer {token}' 'http://{authority}/api/install-end?mac={mac}&status=success'
    ;;
*) exit 1 ;;
esac
"#,
            hostname = self.hostname,
            hash = self.password_hash,
            boot_mac = self.boot_mac,
            disk = self.disk
        )
    }

    fn persistent_disk(&self) -> String {
        format!(
            "{}\ntypes=$(lsblk -nr -o TYPE '{}')\n\
             test -n \"$types\"\nif printf '%s\\n' \"$types\" | grep -Eqv '^(disk|part)$'; then exit 1; fi\n\
             {}\ntarget=''\nfor link in /dev/disk/by-id/*; do\n\
               case $link in *[!A-Za-z0-9/_.:+-]*) continue ;; esac\n\
               [ \"$(readlink -f -- \"$link\")\" = '{}' ] || continue\n\
               target=$link\n  break\ndone\ntest -n \"$target\"",
            reason("Le disque cible est utilisé par un assemblage de périphériques"),
            self.disk,
            reason("Le disque cible n’a pas de lien persistant utilisable"),
            self.disk,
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

fn sshkey(login: &str, key: &str) -> String {
    // Kickstart only needs the type and payload; comments may contain quotes or non-ASCII text.
    let key = key
        .split_ascii_whitespace()
        .take(2)
        .collect::<Vec<_>>()
        .join(" ");
    format!("sshkey --username={login} \"{key}\"\n")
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

/// Dracut relit le Kickstart avant toute locale UTF-8.
fn ascii(text: &str) -> String {
    text.chars()
        .map(|character| {
            if character.is_ascii() {
                character.to_string()
            } else {
                format!("\\u{:04x}", character as u32)
            }
        })
        .collect()
}

fn reason(text: &str) -> String {
    format!("reason='{}'", ascii(text))
}

// Only installer logs are read, and only complete lines are kept when reading a byte tail.
const ANACONDA_LOG: &str = r#"anaconda_log() (
    export LC_ALL=C
    for name in anaconda storage packaging; do
        log="$1/$name.log"
        [ -r "$log" ] || continue
        printf '\n[%s.log]\n' "$name"
        if [ "$(wc -c < "$log")" -gt 4096 ]; then
            tail -c 4096 "$log" | sed '1d'
        else
            head -c 4096 "$log"
        fi | tr -cd '\11\12\40-\176' | awk '
            { gsub(/[[:alpha:]][[:alnum:]+.-]*:\/\/[^[:space:]]+/, "[adresse masquee]") }
            tolower($0) !~ /passw|pwhash|rootpw|iscrypted|secret|token|credential|authorization|:\/\/|[$]/ && NF
        ' | tail -n 25
    done
)"#;

/// Anaconda n’exécute pas `%onerror` quand `%pre` ou `%post` échoue : chaque script signale
/// donc lui-même son échec.
fn install_signals(authority: &str, mac: &str, token: &str) -> String {
    format!(
        r#"send() {{ curl -fsS --connect-timeout 5 --max-time 15 -o /dev/null "$@" || true; }}
phase() {{ send -H 'Authorization: Bearer {token}' "http://{authority}/api/task-phase?task=install&mac={mac}&phase=$1&status=$2"; }}
checkpoint() {{
    send -H 'Authorization: Bearer {token}' -H 'Content-Type: application/json' --data-raw "$2" \
        "http://{authority}/api/internal/checkpoint?mac={mac}&code=$step&level=$1"
}}
failed() {{
    checkpoint error "{{\"raison\":\"$reason\"}}"
    if command -v report_failure >/dev/null && report_failure; then return; fi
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
                storage: None,
                hostname: name.into(),
                login: login.into(),
                password_hash: hash.to_string(),
                proxmox_email: String::new(),
                regional: Regional::default(),
                admin_user_pubkeys: String::new(),
                ansible: None,
            };
            let answer = plan.configuration(mac, &token, server, 80, "9").unwrap();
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
                    for line in [
                        "#version=RHEL9".to_owned(),
                        format!(
                            "user --name={login} --groups=wheel --iscrypted --password={}",
                            hash.as_str()
                        ),
                        format!(
                            "network --bootproto=dhcp --device={mac} --activate --hostname={name}"
                        ),
                        "%include /tmp/twt-deploy-storage.ks".to_owned(),
                        "ignoredisk --only-use=$disk1".to_owned(),
                        "clearpart --all --initlabel --drives=$disk1".to_owned(),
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
            if source.kickstart() {
                let drive = disk.strip_prefix("/dev/").unwrap();
                assert!(guard.contains(&format!("resolve_disk '' '{serial}' '{drive}'")));
            } else {
                assert!(guard.contains(&format!("awk -v serial='{serial}'")));
                assert!(guard.contains(&format!("test \"$actual\" = '{disk}'")));
            }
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
            assert!(plan.configuration(mac, &token, server, 80, "9").is_none());
            plan.password_hash = hash.to_string();
            plan.serial.clear();
            assert!(plan.configuration(mac, &token, server, 80, "9").is_none());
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
            let version = match &source {
                Source::Ubuntu(version) | Source::Rpm { version, .. } => version.clone(),
                Source::Rhel9(_) => "9".into(),
                _ => unreachable!(),
            };
            let plan = Plan {
                source,
                arch: "amd64".into(),
                boot_mac: mac.into(),
                client: Ipv4Addr::new(192, 0, 2, 9),
                disk: "/dev/sda".into(),
                serial: "DEMO".into(),
                identity: String::new(),
                storage: None,
                hostname: "srv-demo".into(),
                login: "operator".into(),
                password_hash: "$6$demo$exemple".into(),
                proxmox_email: String::new(),
                regional: Regional::default(),
                admin_user_pubkeys: String::new(),
                ansible: preseed::AnsibleAccess::read(&db).unwrap(),
            };
            let answer = plan
                .configuration(mac, &"a".repeat(64), server, 8080, &version)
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
            storage: None,
            hostname: "node-a".into(),
            login: "fixtureadmin".into(),
            password_hash: preseed::hash_installation_password("offline-fixture-only")
                .unwrap()
                .to_string(),
            proxmox_email: String::new(),
            regional: Regional::default(),
            admin_user_pubkeys: String::new(),
            ansible: None,
        }
    }

    fn render(plan: &Plan) -> Option<String> {
        plan.configuration(MAC, &"a".repeat(64), Ipv4Addr::new(192, 0, 2, 1), 80, "")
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
    fn kickstart_installs_each_public_key_and_opens_ssh() {
        let mut plan = plan("almalinux", "10");
        plan.admin_user_pubkeys =
            "ssh-ed25519 AAAA commentaire \"français\"\r\n\nssh-rsa BBBB autre".into();
        let answer = render(&plan).unwrap();
        let keys: Vec<_> = answer
            .lines()
            .filter(|line| line.starts_with("sshkey "))
            .collect();
        assert_eq!(
            keys,
            [
                "sshkey --username=fixtureadmin \"ssh-ed25519 AAAA\"",
                "sshkey --username=fixtureadmin \"ssh-rsa BBBB\"",
            ]
        );
        assert!(answer.contains("services --enabled=sshd\n"));
        assert!(answer.contains("\nopenssh-server\n"));
        assert!(!answer.contains("commentaire"));
        plan.admin_user_pubkeys =
            "-----BEGIN OPENSSH PRIVATE KEY-----\nAAAA\n-----END OPENSSH PRIVATE KEY-----".into();
        assert!(render(&plan).is_none());
    }

    #[test]
    fn the_ansible_account_gets_its_key_sudo_and_python() {
        let mut plan = plan("rocky", "9");
        let db = rusqlite::Connection::open_in_memory().unwrap();
        db.execute_batch(
            "CREATE TABLE settings(key TEXT, value TEXT);
             INSERT INTO settings(key,value) VALUES ('ansible_enabled','on'),
             ('ansible_target_user','automation'),('ansible_ssh_pubkey','ssh-ed25519 AAAA');",
        )
        .unwrap();
        plan.ansible = preseed::AnsibleAccess::read(&db).unwrap();
        let answer = render(&plan).unwrap();
        assert!(answer.contains("\nopenssh-server\nsudo\npython3\n"));
        assert!(answer.contains("visudo -cf /etc/sudoers.d/automation"));
        assert!(answer.contains("chroot \"$root\" /bin/sh -eu"));
        assert!(answer.contains("chroot \"$root\" /usr/bin/ssh-keygen"));
        plan.login = "automation".into();
        assert!(render(&plan).is_none());
    }

    #[test]
    fn each_distribution_gets_an_environment_that_it_publishes() {
        for (distro, version, environment, ram_stage2) in [
            ("almalinux", "8", "@^minimal-environment", true),
            ("almalinux", "10", "@^minimal-environment", false),
            ("rocky", "9", "@^minimal-environment", false),
            ("rocky", "10", "@^minimal-environment", true),
            ("centos", "10", "@^minimal-environment", false),
            ("fedora", "45", "@^custom-environment", true),
            ("oracle", "10.3", "@^minimal-environment", true),
            ("oracle", "9.9", "@^minimal-environment", true),
            ("rhel", "9.6", "@^minimal-environment", false),
        ] {
            let answer = if distro == "rhel" {
                let mut plan = plan("rocky", "9");
                plan.source = Source::Rhel9("https://mirror.example.test/rhel".into());
                render(&plan).unwrap()
            } else {
                answer(distro, version)
            };
            assert!(answer.lines().any(|line| line == environment), "{distro}");
            assert_eq!(
                answer.contains("require_ram_stage2=yes\n"),
                ram_stage2,
                "{distro} {version}"
            );
            assert!(answer.is_ascii(), "{distro}");
            for section in ["%pre --erroronfail", "%onerror", "%post --erroronfail"] {
                let (_, script) = answer.split_once(section).unwrap();
                let (script, _) = script.split_once("%end").unwrap();
                assert!(script.contains("&status=failed"), "{distro}: {section}");
                assert!(
                    script.contains("--data-urlencode 'anaconda_log@-'"),
                    "{distro}: {section}"
                );
                assert!(script.contains("anaconda_log /tmp"), "{distro}: {section}");
            }
        }
    }

    // Only the signals run, with curl replaced: no installer command is executed.
    fn signals(ending: &str) -> (Option<i32>, String) {
        let script = format!(
            "curl() {{ printf '%s\\n' \"$*\"; }}\n{}\nstep=partitioning_started\n{}\nset -eu\n{ending}\n",
            install_signals("192.0.2.1", MAC, "jeton"),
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

    #[test]
    fn failure_upload_keeps_clean_bounded_log_tails_and_can_fall_back() {
        let root = std::env::temp_dir().join(crate::random_hex::<16>().unwrap());
        std::fs::create_dir(&root).unwrap();
        std::fs::write(root.join("anaconda.log"), format!(
            "trop ancien\n{}\nERROR paquet indisponible\x1b\x07\npassword: exemple\nuser --password=$6$exemple$empreinte\n",
            "ancienne trace\n".repeat(400)
        )).unwrap();
        std::fs::write(root.join("storage.log"), "ERROR disque introuvable\n").unwrap();
        std::fs::write(
            root.join("packaging.log"),
            "ERROR miroir injoignable https://miroir.example.test/fedora\n",
        )
        .unwrap();
        let answer = answer("fedora", "45");
        let (script, _) = answer
            .split_once("%onerror\n")
            .unwrap()
            .1
            .split_once("%end")
            .unwrap();
        let script = script.replace("anaconda_log /tmp", "anaconda_log \"$TWT_TEST_LOG_DIR\"");
        for result in ["0", "7"] {
            let stub = r#"curl() {
                case "$*" in
                    *anaconda_log*) cat; return "$2_RESULT" ;;
                    *) printf 'appel %s\n' "$*" ;;
                esac
            }"#
            .replace("$2_RESULT", result);
            let script = script.replace("\nfailed\n", "\nset -eu\nexit 3\n");
            let output = Command::new("bash")
                .args(["-c", &format!("{stub}\n{script}")])
                .env("TWT_TEST_LOG_DIR", &root)
                .output()
                .unwrap();
            let log = String::from_utf8(output.stdout).unwrap();
            assert_eq!(output.status.code(), Some(3));
            assert!(log.contains("ERROR paquet indisponible\n"));
            assert!(log.contains("ERROR disque introuvable\n"));
            assert!(log.contains("ERROR miroir injoignable [adresse masquee]\n"));
            assert!(!log.contains("trop ancien"));
            for omitted in ["password", "empreinte", "\x1b", "\x07"] {
                assert!(!log.contains(omitted));
            }
            assert!(log.len() < 13 * 1024);
            assert_eq!(
                log.contains("--data  http://192.0.2.1/api/install-end"),
                result == "7"
            );
        }
        std::fs::remove_dir_all(root).unwrap();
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
                std::fs::write(disk.join("removable"), "0").unwrap();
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
            storage: None,
            hostname: "node-a".into(),
            login: "fixtureadmin".into(),
            password_hash: preseed::hash_installation_password("offline-fixture-only")
                .unwrap()
                .to_string(),
            proxmox_email: String::new(),
            regional: Regional::default(),
            admin_user_pubkeys: String::new(),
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

    fn kickstart_check(
        plan: &Plan,
        sysfs: &Sysfs,
        disks: &str,
        mounts: &str,
        format: &str,
        size: u64,
    ) -> Result<String, String> {
        let output = sysfs.0.join("storage.ks");
        let fixture = sysfs.0.to_str().unwrap();
        let script = storage::script(plan)
            .unwrap()
            .replace("/sys/block", &format!("{fixture}/block"))
            .replace("/sys/dev/block", &format!("{fixture}/dev-block"))
            .replace("/sys/class/nvme", &format!("{fixture}/nvme"))
            .replace("/proc/cmdline", &format!("{fixture}/cmdline"))
            .replace("/run/initramfs/squashed.img", &format!("{fixture}/ram-stage2"))
            .replace("/initramfs/squashed.img", &format!("{fixture}/initramfs-stage2"))
            .replace("/run/twt-deploy-stage2.", &format!("{fixture}/stage2."))
            .replace("/usr/libexec/platform-python", "platform_python")
            .replace("/tmp/twt-deploy-storage.ks", output.to_str().unwrap());
        if !sysfs.0.join("cmdline").exists() {
            std::fs::write(sysfs.0.join("cmdline"), "inst.repo=https://example.test/\n").unwrap();
        }
        let _ = std::fs::remove_file(&output);
        let run = Command::new("sh")
            .arg("-c")
            .arg(format!(
                r#"set -eu
trap 'status=$?; if [ "$status" -ne 0 ]; then printf "%s" "$reason" >&2; fi' EXIT
lsblk() {{
    case "$2" in
        KNAME,TYPE,SERIAL) printf '%s\n' '{disks}';;
        MOUNTPOINT) printf '%s\n' '{mounts}';;
        FSTYPE) printf '%s\n' '{format}';;
        MAJ:MIN) printf '%s\n' '8:0' '8:1';;
        SIZE) printf '%s\n' '{size}';;
        *) return 2;;
    esac
}}
losetup() {{ cat '{fixture}/'"${{4##*/}}".status 2>/dev/null; }}
udevadm() {{ cat '{fixture}/'"${{5##*/}}".udev 2>/dev/null; }}
stat() {{
    [ ! -e '{fixture}/no-stat' ] || return 127
    cat "$4.stat" 2>/dev/null
}}
platform_python() {{
    [ "$1" = -c ] && [ -e '{fixture}/no-stat' ] || return 1
    cat "$3.stat" 2>/dev/null
}}
findmnt() {{
    case "$2" in
        MAJ:MIN) printf '%s\n' '8:1';;
        MAJ:MIN,FSTYPE) cat "$4.mount" 2>/dev/null;;
        *) return 2;;
    esac
}}
mount() {{
    [ "$#" = 7 ] && [ "$*" = "-t squashfs -o ro,nosuid,nodev,noexec -- /dev/loop0 $7" ] || return 1
    mkdir "$7/LiveOS"
    touch "$7/LiveOS/rootfs.img"
    cat '{fixture}/rootfs.stat' > "$7/LiveOS/rootfs.img.stat"
    cat '{fixture}/rootfs.mount' > "$7/LiveOS/rootfs.img.mount"
}}
umount() {{
    [ "$#" = 2 ] && [ "$1" = -- ] || return 1
    rm "$2/LiveOS/rootfs.img" "$2/LiveOS/rootfs.img.stat" "$2/LiveOS/rootfs.img.mount"
    rmdir "$2/LiveOS"
}}
{script}"#
            ))
            .output()
            .unwrap();
        if run.status.success() {
            Ok(std::fs::read_to_string(output).unwrap())
        } else {
            assert!(!output.exists());
            Err(String::from_utf8_lossy(&run.stderr).into_owned())
        }
    }

    #[test]
    fn kickstart_only_trusts_the_actual_ram_backing_of_a_loop() {
        let plan = plan(
            Source::Rpm { distro: "fedora".into(), version: "45".into() },
            "",
            "DEMO-01",
        );
        let sysfs = Sysfs::new(&[("sda", SIZE, "", "")]);
        let root = &sysfs.0;
        let stage2 = root.join("ram-stage2");
        let loop_file = root.join("block/loop0/loop/backing_file");
        std::fs::create_dir_all(loop_file.parent().unwrap()).unwrap();
        std::fs::write(&loop_file, root.join("initramfs-stage2").as_os_str().as_encoded_bytes())
            .unwrap();
        std::fs::write(&stage2, "").unwrap();
        let check = || kickstart_check(&plan, &sysfs, "sda disk DEMO-01", "", "", SIZE);
        for (status, identity, mount, accepted) in [
            ("0:29 720", "0:29 720", "0:29 tmpfs", true),
            ("0:29 720", "0:29 720", "0:29 ramfs", true),
            ("0:29 720", "0:29 721", "0:29 tmpfs", false),
            ("0:31 720", "0:29 720", "0:29 tmpfs", false),
            ("8:1 720", "8:1 720", "8:1 ext4", false),
            ("253:0 720", "253:0 720", "253:0 xfs", false),
            ("0:29 720", "0:29 720", "0:29 overlay", false),
            ("7:9 720", "7:9 720", "7:9 squashfs", false),
            ("", "0:29 720", "0:29 tmpfs", false),
        ] {
            std::fs::write(root.join("loop0.status"), format!("  {status}\n")).unwrap();
            std::fs::write(root.join("ram-stage2.stat"), identity).unwrap();
            std::fs::write(root.join("ram-stage2.mount"), mount).unwrap();
            assert_eq!(check().is_ok(), accepted, "{status} {identity} {mount}");
        }
        std::fs::remove_file(stage2).unwrap();
        assert!(check().is_err());
    }

    #[test]
    fn older_dracut_proves_the_detached_rootfs_against_its_ram_stage2() {
        let sysfs = Sysfs::new(&[("sda", SIZE, "", "")]);
        let root = &sysfs.0;
        let loop0 = root.join("block/loop0");
        let loop1 = root.join("block/loop1");
        for path in [loop0.join("loop"), loop1.join("loop"), root.join("dev-block")] {
            std::fs::create_dir_all(path).unwrap();
        }
        std::os::unix::fs::symlink(&loop0, root.join("dev-block/7:0")).unwrap();
        std::os::unix::fs::symlink(root.join("block/sda"), root.join("dev-block/8:1")).unwrap();
        std::fs::write(root.join("block/sda/ro"), "1").unwrap();
        std::fs::write(loop0.join("ro"), "1").unwrap();
        std::fs::write(loop0.join("dev"), "7:0").unwrap();
        std::fs::write(loop0.join("loop/backing_file"), root.join("ram-stage2").as_os_str().as_encoded_bytes()).unwrap();
        std::fs::write(loop1.join("loop/backing_file"), "/LiveOS/rootfs.img").unwrap();
        std::fs::write(root.join("ram-stage2"), "verified stage2").unwrap();
        std::fs::write(root.join("ram-stage2.stat"), "26 378").unwrap();
        std::fs::write(root.join("ram-stage2.mount"), "0:26 tmpfs").unwrap();
        std::fs::write(root.join("loop0.status"), "0:26 378\n").unwrap();

        for (distro, version, stage2_device, squashfs_device, other_device, disk_device) in [
            ("oracle", "9.9", "26", "1792", "1793", "2049"),
            ("almalinux", "8", "0:26", "7:0", "7:1", "8:1"),
        ] {
            let plan = plan(
                Source::Rpm {
                    distro: distro.into(),
                    version: version.into(),
                },
                "",
                "DEMO-01",
            );
            let check = || kickstart_check(&plan, &sysfs, "sda disk DEMO-01", "", "", SIZE);
            let cmdline = if distro == "almalinux" {
                std::fs::write(root.join("no-stat"), "").unwrap();
                "root=live:https://repo.example.test/images/install.img inst.repo=https://repo.example.test/"
            } else {
                "inst.repo=https://repo.example.test/"
            };
            std::fs::write(root.join("cmdline"), cmdline).unwrap();
            std::fs::write(root.join("ram-stage2.stat"), format!("{stage2_device} 378")).unwrap();
            for (identity, device, mount, accepted) in [
                ("7:0 2", squashfs_device, "7:0 squashfs", true),
                ("7:0 3", squashfs_device, "7:0 squashfs", false),
                ("7:0 2", other_device, "7:0 squashfs", false),
                ("7:0 2", squashfs_device, "7:0 ext4", false),
                ("8:1 2", disk_device, "8:1 squashfs", false),
            ] {
                std::fs::write(root.join("loop1.status"), format!("{identity}\n")).unwrap();
                std::fs::write(root.join("rootfs.stat"), format!("{device} 2")).unwrap();
                std::fs::write(root.join("rootfs.mount"), mount).unwrap();
                assert_eq!(
                    check().is_ok(),
                    accepted,
                    "{distro} {identity} {device} {mount}"
                );
                assert!(!root.read_dir().unwrap().any(|entry| {
                    entry
                        .unwrap()
                        .file_name()
                        .to_string_lossy()
                        .starts_with("stage2.")
                }));
            }
            std::fs::write(root.join("loop1.status"), "7:0 2\n").unwrap();
            std::fs::write(root.join("rootfs.stat"), format!("{squashfs_device} 2")).unwrap();
            std::fs::write(root.join("rootfs.mount"), "7:0 squashfs").unwrap();
            std::fs::write(root.join("ram-stage2.stat"), format!("{stage2_device} 379")).unwrap();
            assert!(check().is_err());
        }
    }

    #[test]
    fn alma8_kickstart_reads_the_full_hyperv_naa_when_sysfs_prefers_t10() {
        let sysfs = Sysfs::new(&[
            ("sda", SIZE, "", "t10.MSFT target"),
            ("sdb", SIZE, "", "t10.MSFT witness"),
        ]);
        let root = &sysfs.0;
        let mut plan = plan(
            Source::Rpm {
                distro: "almalinux".into(),
                version: "8".into(),
            },
            "wwid",
            WWID,
        );
        plan.disk = "/dev/sdb".into();
        let check = |plan: &Plan| kickstart_check(plan, &sysfs, "sda disk\nsdb disk", "", "", SIZE);
        let expected = "ID_WWN_WITH_EXTENSION=0x60022480112233445566778899aabbcc\n";
        let witness = "ID_WWN_WITH_EXTENSION=0x60022480f21bc19ede346132e5eacf8d\n";
        std::fs::write(root.join("sda.udev"), expected).unwrap();
        std::fs::write(root.join("sdb.udev"), witness).unwrap();
        assert!(check(&plan).unwrap().contains("--only-use=sda\n"));

        std::fs::write(root.join("sdb.udev"), expected).unwrap();
        assert!(check(&plan).unwrap_err().contains("Plusieurs disques"));
        std::fs::write(root.join("sdb.udev"), witness).unwrap();
        for properties in [
            "ID_WWN=0x6002248011223344\n",
            "ID_WWN_WITH_EXTENSION=0x6002248011223344\n",
            "ID_WWN_WITH_EXTENSION=0x00000000000000000000000000000000\n",
            "ID_WWN_WITH_EXTENSION=0x60022480112233445566778899aabbcg\n",
            "ID_WWN_WITH_EXTENSION=0x60022480112233445566778899aabbcc=extra\n",
        ] {
            std::fs::write(root.join("sda.udev"), properties).unwrap();
            assert!(check(&plan).is_err(), "{properties}");
        }
        std::fs::write(root.join("sda.udev"), format!("{expected}{expected}")).unwrap();
        assert!(check(&plan).is_err());
        std::fs::write(root.join("sda.udev"), expected).unwrap();
        std::fs::write(root.join("block/sda/device/vendor"), "Other vendor").unwrap();
        assert!(check(&plan).unwrap_err().contains("Aucun disque"));
        std::fs::write(root.join("block/sda/device/vendor"), "Msft").unwrap();
        plan.arch = "arm64".into();
        assert!(check(&plan).unwrap_err().contains("Aucun disque"));

        plan.arch = "amd64".into();
        std::fs::write(root.join("block/sda/device/wwid"), WWID).unwrap();
        std::fs::write(root.join("sda.udev"), witness).unwrap();
        assert!(check(&plan).unwrap().contains("--only-use=sda\n"));
        std::fs::write(
            root.join("block/sda/device/wwid"),
            "naa.00000000000000000000000000000000",
        )
        .unwrap();
        std::fs::write(root.join("sda.udev"), expected).unwrap();
        assert!(check(&plan).unwrap_err().contains("Aucun disque"));
    }

    #[test]
    fn kickstart_can_follow_a_serial_or_wwid_after_a_rename() {
        let sysfs = Sysfs::new(&[("sdb", SIZE, "", WWID), ("sda", SIZE, "", "")]);
        for (kind, identity) in [("", "DEMO-01"), ("wwid", WWID)] {
            let plan = plan(rhel(), kind, identity);
            assert_eq!(
                kickstart_check(&plan, &sysfs, "sda disk DECOY\nsdb disk demo-01", "", "", SIZE).unwrap(),
                "ignoredisk --only-use=sdb\nclearpart --all --initlabel --drives=sdb\nbootloader --boot-drive=sdb\nautopart --type=lvm --nohome\n"
            );
        }
        let wwid_plan = plan(rhel(), "wwid", WWID);
        let duplicate = Sysfs::new(&[("sda", SIZE, "", WWID), ("sdb", SIZE, "", WWID)]);
        assert!(
            kickstart_check(&wwid_plan, &duplicate, "sda disk\nsdb disk", "", "", SIZE)
                .unwrap_err()
                .contains("Plusieurs disques")
        );
        let plan = plan(rhel(), "", "DEMO-01");
        let sysfs = Sysfs::new(&[("sdb", SIZE, "DEMO-01", "")]);
        assert!(kickstart_check(&plan, &sysfs, "sdb disk", "", "", SIZE)
            .unwrap()
            .contains("--only-use=sdb"));
        assert!(kickstart_check(&plan, &sysfs, "sdb disk OTHER-ID", "", "", SIZE).is_err());
    }

    #[test]
    fn kickstart_refuses_unsafe_or_ambiguous_names_and_installation_media() {
        let plan = plan(rhel(), "", "DEMO-01");
        let sysfs = Sysfs::new(&[("sda", SIZE, "", ""), ("sdb", SIZE, "", "")]);
        for (disks, mounts, format, reason) in [
            ("sda disk DECOY", "", "", "Aucun disque"),
            ("sr0 rom DEMO-01", "", "", "Aucun disque"),
            (
                "sda disk DEMO-01\nsdb disk DEMO-01",
                "",
                "",
                "Plusieurs disques",
            ),
            ("sda,autre disk DEMO-01", "", "", "nom du disque"),
            ("sda disk DEMO-01", "/run/install/repo", "", r"m\u00e9dia"),
            ("sda disk DEMO-01", "", "iso9660", r"m\u00e9dia"),
        ] {
            let error = kickstart_check(&plan, &sysfs, disks, mounts, format, SIZE).unwrap_err();
            assert!(error.contains(reason), "{error}");
        }
        std::fs::write(sysfs.0.join("block/sdb/removable"), "1").unwrap();
        assert!(
            kickstart_check(&plan, &sysfs, "sdb disk DEMO-01", "", "", SIZE)
                .unwrap_err()
                .contains("amovible")
        );
        let backing = sysfs.0.join("image.iso");
        std::fs::write(&backing, "").unwrap();
        std::fs::create_dir_all(sysfs.0.join("block/loop0/loop")).unwrap();
        std::fs::write(
            sysfs.0.join("block/loop0/loop/backing_file"),
            backing.to_str().unwrap(),
        )
        .unwrap();
        assert!(
            kickstart_check(&plan, &sysfs, "sda disk DEMO-01", "", "", SIZE)
                .unwrap_err()
                .contains(r"m\u00e9dia")
        );
        std::fs::write(
            sysfs.0.join("cmdline"),
            "quiet inst.stage2=hd:LABEL=INSTALL",
        )
        .unwrap();
        assert!(
            kickstart_check(&plan, &sysfs, "sda disk DEMO-01", "", "", SIZE)
                .unwrap_err()
                .contains(r"m\u00e9dia")
        );
        std::fs::write(sysfs.0.join("cmdline"), "quiet root=live:LABEL=INSTALL").unwrap();
        assert!(
            kickstart_check(&plan, &sysfs, "sda disk DEMO-01", "", "", SIZE)
                .unwrap_err()
                .contains(r"m\u00e9dia")
        );
    }

    #[test]
    fn kickstart_checks_the_only_unidentified_disks_size() {
        let plan = plan(rhel(), SOLE_DISK, &SIZE.to_string());
        let sysfs = Sysfs::new(&[("sda", SIZE, "", ""), ("sdb", SIZE, "", "")]);
        assert!(kickstart_check(&plan, &sysfs, "sda disk", "", "", SIZE).is_ok());
        for (disks, size) in [
            ("sda disk", SIZE * 2),
            ("sda disk NEW-ID", SIZE),
            ("sda disk\nsdb disk DECOY", SIZE),
            ("sdb disk", SIZE),
        ] {
            assert!(kickstart_check(&plan, &sysfs, disks, "", "", size).is_err());
        }
        let named = Sysfs::new(&[("sda", SIZE, "DEMO-01", "")]);
        assert!(kickstart_check(&plan, &named, "sda disk", "", "", SIZE).is_err());
    }

    #[test]
    fn kickstart_rewrites_both_members_or_writes_nothing() {
        let mut plan = plan(rhel(), "", "DEMO-01");
        plan.storage = Some(storage::Layout {
            recipe: storage::tests::mirror(true),
            second: Some(storage::Disk {
                path: "/dev/sdb".into(),
                kind: "wwid".into(),
                value: WWID.into(),
            }),
        });
        let sysfs = Sysfs::new(&[
            ("sda", SIZE, "", WWID),
            ("sdb", SIZE, "", ""),
            ("sdc", SIZE, "", ""),
        ]);
        let actual = kickstart_check(
            &plan,
            &sysfs,
            "sda disk\nsdb disk DEMO-01\nsdc disk DECOY",
            "",
            "",
            SIZE,
        )
        .unwrap();
        let expected = storage::translate(&plan.storage.as_ref().unwrap().recipe, &Value::Null)
            .unwrap()
            .replace("$disk1", "sdb")
            .replace("$disk2", "sda");
        assert_eq!(actual, expected);
        assert!(kickstart_check(
            &plan,
            &sysfs,
            "sdb disk DEMO-01\nsdc disk DECOY",
            "",
            "",
            SIZE
        )
        .is_err());
        assert!(kickstart_check(&plan, &sysfs, "sda disk DEMO-01", "", "", SIZE).is_err());
    }

    #[test]
    fn rhel_10_kickstart_targets_only_the_identified_disk_and_signals_first_boot() {
        let token = "a".repeat(64);
        let server = Ipv4Addr::new(192, 0, 2, 1);
        let single = plan(rhel(), SOLE_DISK, &SIZE.to_string());
        assert!(single
            .configuration(&single.boot_mac, &token, server, 80, "10.3")
            .is_none());
        assert!(single
            .configuration(&single.boot_mac, &token, server, 80, "9.9")
            .is_some());

        let plan = plan(rhel(), "", "DEMO-01");
        let answer = plan
            .configuration(&plan.boot_mac, &token, server, 80, "10.3")
            .unwrap();
        assert!(answer.starts_with("#version=RHEL10\n"));
        assert!(answer.contains(
            "ignoredisk --only-use=$disk1\nclearpart --all --initlabel --drives=$disk1\n"
        ));
        assert!(answer.contains("%pre --erroronfail"));
        assert!(answer.contains("first_boot=1"));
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
    fn xcp_ng_generator_aborts_before_xml_and_reports_both_installation_outcomes() {
        let mut plan = plan(Source::XcpNg, "", "DEMO-01");
        plan.login = "root".into();
        assert!(plan.valid());
        plan.arch = "arm64".into();
        assert!(!plan.valid());
        plan.arch = "amd64".into();
        plan.identity = SOLE_DISK.into();
        plan.serial = SIZE.to_string();
        assert!(!plan.valid());
        plan.identity.clear();
        plan.serial = "DEMO-01".into();

        let fixture = Sysfs::new(&[]);
        let link = fixture.0.join("scsi-DEMO-01");
        std::fs::write(&link, b"").unwrap();
        let generated = plan.xcp_answer(
            &plan.boot_mac,
            &"a".repeat(64),
            "192.0.2.1:8080",
            "http://192.0.2.1:8080/pxe/linux/auto/1/seed/",
            "#!/bin/sh\n# fixture ssh.service --data-raw os_first_boot",
        );
        let script = generated
            .replace(
                "/run/twt-deploy-xcp-first-boot",
                fixture.0.join("boot").to_str().unwrap(),
            )
            .replace("/dev/disk/by-id/*", link.to_str().unwrap());
        let script = format!(
            "test() {{ if [ \"$1\" = -d ] || [ \"$1\" = -b ]; then return 0; fi; builtin test \"$@\"; }}\n\
             grep() {{ if [ \"$1\" = -Fiqx ]; then return 0; fi; command grep \"$@\"; }}\n\
             udevadm() {{ return 0; }}\nuname() {{ echo x86_64; }}\n\
             lsblk() {{ if [ \"$1\" = -nr ]; then printf '%s\\n' \"$TYPES\"; else printf '%s\\n' \"$DISKS\"; fi; }}\n\
             readlink() {{ printf '%s\\n' \"$LINK\"; }}\ncurl() {{ printf '%s\\n' \"$*\" >&2; }}\n{script}"
        );
        let run = |stage, arg, disks, link, types| {
            Command::new("bash")
                .args(["-c", &script, "xcp-ng.sh", arg])
                .env("XS_STAGE", stage)
                .env("DISKS", disks)
                .env("LINK", link)
                .env("TYPES", types)
                .output()
                .unwrap()
        };
        for (disks, link, types) in [
            ("/dev/sda disk WRONG", "/dev/sda", "disk"),
            (
                "/dev/sda disk DEMO-01\n/dev/sdb disk DEMO-01",
                "/dev/sda",
                "disk",
            ),
            ("/dev/sdb disk DEMO-01", "/dev/sda", "disk"),
            ("/dev/sda disk DEMO-01", "/dev/sdb", "disk"),
            ("/dev/sda disk DEMO-01", "/dev/sda", "disk\npart\nlvm"),
        ] {
            let result = run("answerfile", "", disks, link, types);
            assert!(!result.status.success());
            assert!(result.stdout.is_empty());
            assert!(String::from_utf8_lossy(&result.stderr).contains("&status=failed"));
        }
        let result = run(
            "answerfile",
            "",
            "/dev/sda disk DEMO-01",
            "/dev/sda",
            "disk\npart",
        );
        assert!(result.status.success(), "{:?}", result.stderr);
        let xml = String::from_utf8(result.stdout).unwrap();
        assert!(xml.contains(&format!(">{}</primary-disk>", link.display())));
        assert!(xml.contains(&format!(
            "<root-password type=\"hash\">{}</root-password>",
            plan.password_hash
        )));
        assert!(xml.contains("<source type=\"url\">http://192.0.2.1:8080/pxe/xcp-ng/</source>"));
        assert!(!xml.contains("<guest-disk>"));

        let missed = run("installation-complete", "0", "", "", "");
        assert!(!missed.status.success());
        assert!(String::from_utf8_lossy(&missed.stderr).contains("&status=failed"));
        let late = run(
            "filesystem-populated",
            fixture.0.to_str().unwrap(),
            "",
            "",
            "",
        );
        assert!(late.status.success(), "{:?}", late.stderr);
        let launcher = fixture
            .0
            .join("etc/systemd/system-generators/pxe-first-boot");
        assert!(std::fs::read_to_string(launcher)
            .unwrap()
            .contains("sshd.service --data-binary os_first_boot"));
        let success = run("installation-complete", "0", "", "", "");
        assert!(success.status.success());
        assert!(String::from_utf8_lossy(&success.stderr).contains("first_boot=1"));
        let fail = run("installation-complete", "1", "", "", "");
        assert!(!fail.status.success());
        assert!(String::from_utf8_lossy(&fail.stderr).contains("&status=failed"));
    }

    #[test]
    fn agama_ne_cree_son_profil_que_pour_le_disque_identifie() {
        let source: Source = serde_json::from_value(json!({
            "Agama": {"distro": "sles", "image": "a".repeat(64)}
        }))
        .unwrap();
        let server = Ipv4Addr::new(192, 0, 2, 1);
        let single = plan(source.clone(), SOLE_DISK, "10737418240");
        assert!(!single.valid());
        let target = plan(source, "", "DEMO-01");
        let answer = target
            .configuration(&target.boot_mac, &"a".repeat(64), server, 80, "16.0")
            .unwrap();
        let folder = Sysfs::new(&[]);

        let filename = folder.0.join("profile.json");
        let links = folder.0.join("by-id");
        std::fs::create_dir(&links).unwrap();
        let link_path = links.join("scsi-DEMO-01");
        std::fs::write(&link_path, b"").unwrap();
        let script = answer
            .replace("/run/twt-deploy-profile.json", filename.to_str().unwrap())
            .replace("/dev/disk/by-id/*", &format!("{}/*", links.display()));
        let script = format!(
            "test() {{ if [ \"$1\" = -d ] || [ \"$1\" = -b ]; then return 0; fi; builtin test \"$@\"; }}\n\
             grep() {{ if [ \"$1\" = -Fiqx ]; then return 0; fi; command grep \"$@\"; }}\nudevadm() {{ return 0; }}\nuname() {{ echo x86_64; }}\n\
             lsblk() {{ if [ \"$1\" = -nr ]; then printf '%s\\n' \"$TYPES\"; else printf '%s\\n' \"$DISKS\"; fi; }}\nreadlink() {{ printf '%s\\n' \"$LINK\"; }}\n\
             curl() {{ return 0; }}\n{script}"
        );
        let run = |disks, link, types| {
            Command::new("bash")
                .arg("-c")
                .arg(&script)
                .env("DISKS", disks)
                .env("LINK", link)
                .env("TYPES", types)
                .status()
                .unwrap()
                .success()
        };
        for (disks, link, types) in [
            ("/dev/sda disk WRONG", "/dev/sda", "disk"),
            (
                "/dev/sda disk DEMO-01\n/dev/sdb disk DEMO-01",
                "/dev/sda",
                "disk",
            ),
            ("/dev/sdb disk DEMO-01", "/dev/sda", "disk"),
            ("/dev/sda disk DEMO-01", "/dev/sdb", "disk"),
            ("/dev/sda disk DEMO-01", "/dev/sda", "disk\npart\nlvm"),
        ] {
            assert!(!run(disks, link, types));
            assert!(!filename.exists());
        }
        assert!(run("/dev/sda disk DEMO-01", "/dev/sda", "disk\npart"));
        let profile: Value =
            serde_json::from_str(&std::fs::read_to_string(&filename).unwrap()).unwrap();
        assert_eq!(profile["product"]["id"], "SLES");
        assert_eq!(profile["user"]["hashedPassword"], true);
        assert_eq!(profile["user"]["password"], target.password_hash);
        assert_eq!(profile["storage"]["drives"].as_array().unwrap().len(), 1);
        assert_eq!(profile["storage"]["boot"]["device"], "system");
        let search = &profile["storage"]["drives"][0]["search"];
        assert_eq!(search["condition"]["name"], link_path.to_str().unwrap());
        assert_eq!(search["ifNotFound"], "error");
        assert!(!run("/dev/sda disk WRONG", "/dev/sda", "disk"));
        assert!(!filename.exists());
    }

    #[test]
    fn each_installer_receives_the_check_and_proxmox_refuses_a_disk_without_identifier() {
        let single = SIZE.to_string();
        let server = Ipv4Addr::new(192, 0, 2, 1);
        let configuration =
            |plan: &Plan| plan.configuration(&plan.boot_mac, &"a".repeat(64), server, 80, "9");
        for source in [rhel(), Source::Ubuntu("24.04".into())] {
            for (identity, value) in [(SOLE_DISK, single.as_str()), ("wwid", WWID)] {
                let answer = configuration(&plan(source.clone(), identity, value)).unwrap();
                let expected = if source.kickstart() {
                    format!("resolve_disk '{identity}' '{value}' 'sda'")
                } else {
                    format!("set -- strict '' - '' '/dev/sda:{identity}={value}'")
                };
                assert!(answer.contains(&expected), "{identity}");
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
