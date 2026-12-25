// SPDX-License-Identifier: LGPL-3.0-only

use crate::{preseed, pxe::normalize_mac};
use base64::{engine::general_purpose::STANDARD, Engine};
use serde::{Deserialize, Serialize};
use serde_json::json;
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
    pub hostname: String,
    pub login: String,
    pub password_hash: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub proxmox_email: String,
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
            && if matches!(&self.source, Source::Proxmox(_)) {
                valid_fqdn(&self.hostname)
                    && self.login == "root"
                    && valid_email(&self.proxmox_email)
            } else {
                valid_hostname(&self.hostname) && preseed::technical_account(&self.login)
            }
            && self.password_hash.starts_with("$6$")
            && preseed::sanitized_hash(&self.password_hash).is_some()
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
        let end = format!(
            "status=$(curl -fsS --connect-timeout 5 --max-time 15 --retry 3 --retry-connrefused \
             --output /dev/null --write-out '%{{http_code}}' --data 'first_boot=1' \
             -H 'Authorization: Bearer {token}' \
             'http://{authority}/api/install-end?mac={machine_mac}&status=success')\n[ \"$status\" = 200 ]"
        );
        let save = format!(
            "umask 077\nmkdir -p /etc/systemd/system-generators\nprintf '%s' '{}' | base64 -d > {target}\nchmod 0700 {target}",
            STANDARD.encode(launcher)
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
                let content = json!({"autoinstall": {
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
                Some(format!(
                    "{header}lang en_US.UTF-8\nkeyboard us\ntimezone Etc/UTC --utc\n\
                     network --bootproto=dhcp --device={boot_mac} --activate --hostname={}\n\
                     url --url={}\nfirstboot --disable\nrootpw --lock\n\
                     user --name={} --groups=wheel --iscrypted --password={}\n\
                     cmdline\nreboot\nignoredisk --only-use={disk}\n\
                     clearpart --all --initlabel --drives={disk}\nautopart --type=lvm --nohome\n\
                     %pre --erroronfail --log=/tmp/pxe-tools-guard.log\n\
                     {signals}\nstep=partitioning_started\n{guard}\n\
                     phase disk-guard success\ncheckpoint info ''\n%end\n\
                     %onerror\n{signals}\nstep=partitioning_started\n{}\nfailed\n%end\n\
                     %packages\n@^{environment}\ncurl\n%end\n\
                     %post --erroronfail\n{signals}\nstep=late_command_started\n{}\nset -eu\n\
                     phase late-command running\ncheckpoint info ''\n\
                     {save}\nrestorecon {target}\n{end}\n%end\n",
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
             {}\ndisks=$(lsblk -dnpo NAME,TYPE,SERIAL)\n\
             actual=$(printf '%s\\n' \"$disks\" | awk -v serial='{}' '$2 == \"disk\" && toupper($3) == toupper(serial) && NF == 3 {{ print $1 }}')\n\
             test \"$actual\" = '{}'\ntest -b '{}'\n",
            reason("L’appareil n’a pas démarré en UEFI"),
            reason("L’architecture ne correspond pas à l’inventaire"),
            reason("La carte réseau de démarrage est absente"),
            reason("Le nom ou le numéro de série du disque cible ne correspond pas à l’inventaire"),
            self.serial,
            self.disk,
            self.disk
        )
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
phase() {{ send "http://{authority}/api/task-phase?task=install&mac={mac}&phase=$1&status=$2"; }}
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
                hostname: name.into(),
                login: login.into(),
                password_hash: hash.to_string(),
                proxmox_email: String::new(),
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

    fn answer(distro: &str, version: &str) -> String {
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
            hostname: "node-a".into(),
            login: "fixtureadmin".into(),
            password_hash: preseed::hash_installation_password("offline-fixture-only")
                .unwrap()
                .to_string(),
            proxmox_email: String::new(),
        }
        .configuration(MAC, &"a".repeat(64), Ipv4Addr::new(192, 0, 2, 1), 80)
        .unwrap()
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
