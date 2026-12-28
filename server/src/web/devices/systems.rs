// SPDX-License-Identifier: AGPL-3.0-only

use super::{image_catalog_link, image_options, linux, Device};
use crate::{
    deployment_model,
    web::{
        admin::escape,
        images::distro_icon,
        linux_boot::{self, RhelRepositories},
        ui::{page, status_badge, ConsoleSection},
        winpe::Editions,
        ErrorBox, Reply,
    },
};
use rusqlite::Connection;
use std::{fmt::Write, path::PathBuf, sync::Arc};

// Where the installation forms look for the images of each system.
pub(in crate::web) struct Library {
    pub(in crate::web) root: PathBuf,
    pub(in crate::web) repositories: RhelRepositories,
    pub(in crate::web) editions: Arc<Editions>,
    pub(in crate::web) windows_client: bool,
}

impl Library {
    fn ready(&self, db: &Connection, arch: &str) -> Result<Vec<&'static str>, ErrorBox> {
        let mut systems = Vec::new();
        let mut debian = String::new();
        image_options(db, &mut debian, arch)?;
        if !debian.is_empty() {
            systems.push("debian");
        }
        let entries =
            linux_boot::available(db, &self.root, &self.repositories, arch, "127.0.0.1")?;
        systems.extend(
            entries
                .iter()
                .filter_map(|entry| deployment_model::system(linux::identity(entry).0)),
        );
        if self.editions.installable(self.windows_client) {
            systems.push("windows");
        }
        Ok(systems)
    }
}

pub(super) fn choose(
    db: &Connection,
    id: i64,
    device: &Device,
    library: &Library,
) -> Result<Reply, ErrorBox> {
    let base = format!("/admin/inventaire/{id}");
    let uefi = linux::supports(device);
    let ready = match &device.arch {
        Some(arch) => Some(library.ready(db, arch)?),
        None => None,
    };
    let mut choices: Vec<_> = deployment_model::SYSTEMS
        .iter()
        .filter_map(|&(system, label)| {
            let href = match system {
                "debian" => format!("{base}/install"),
                // Ce système se sélectionne dans le catalogue de la nouvelle console.
                "proxmox-backup" | "opensuse" | "sles" => return None,
                "windows" if uefi && device.arch.as_deref() == Some("amd64") => {
                    format!("{base}/install/windows")
                }
                system if uefi && system != "windows" => {
                    format!("{base}/install/linux?system={system}")
                }
                _ => return None,
            };
            let available = ready.as_ref().map(|ready| ready.contains(&system));
            Some((system, label, href, available))
        })
        .collect();
    choices.sort_by_key(|(_, _, _, available)| *available == Some(false));

    let mut html = format!(
        r#"<nav class="page-links"><a href="{base}">Retour à la fiche</a></nav><p>Cible · "#
    );
    escape(
        &mut html,
        if device.hostname.is_empty() {
            &device.mac
        } else {
            &device.hostname
        },
    );
    html.push_str(r#"</p><section class="panel panel--form"><h2>Système d’exploitation</h2><ul class="system-choices system-choices--images">"#);
    for (system, label, href, available) in choices {
        let icon = distro_icon(if system == "rhel" { "rhel9" } else { system });
        write!(html, r#"<li>{icon}<a href="{href}">{label}</a>"#)?;
        match available {
            Some(true) => status_badge(&mut html, "success", "Image prête"),
            Some(false) => {
                status_badge(&mut html, "neutral", "Aucune image");
                write!(
                    html,
                    r#"<a class="system-choice-add" href="{}" aria-label="Ajouter une image {label}">Ajouter</a>"#,
                    image_catalog_link(system)
                )?;
            }
            None => {}
        }
        html.push_str("</li>");
    }
    html.push_str("</ul></section>");
    Ok(page(
        ConsoleSection::Devices,
        "Programmer une installation",
        &html,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::web::testing::{database, html};

    struct Folder(PathBuf);

    impl Folder {
        fn new() -> Self {
            let name = crate::random_hex::<16>().unwrap();
            let folder = std::env::temp_dir()
                .canonicalize()
                .unwrap()
                .join(format!("pxe-tools-images-{name}"));
            std::fs::create_dir(&folder).unwrap();
            Self(folder)
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn choices(folder: &Folder, arch: &str, boot: &str) -> String {
        let db = database();
        db.execute(
            "INSERT INTO machines(id,mac,hostname,status,boot_arch,inventory_json) VALUES(7,'02:00:00:00:00:07','srv-demo','discovered',NULLIF(?1,''),?2)",
            [arch, &format!(r#"{{"inventory":{{"boot_mode":"{boot}"}}}}"#)],
        )
        .unwrap();
        let device = Device::get(&db, 7).unwrap().unwrap();
        let library = Library {
            root: folder.0.clone(),
            repositories: RhelRepositories::default(),
            editions: Arc::new(Editions::Invalid),
            windows_client: true,
        };
        let page = html(choose(&db, 7, &device, &library).unwrap());
        let list = page.find(r#"<ul class="system-choices"#).unwrap();
        page[list..].split("</ul>").next().unwrap().to_owned()
    }

    fn row<'a>(page: &'a str, label: &str) -> &'a str {
        let name = page.find(&format!(">{label}</a>")).expect(label);
        let start = page[..name].rfind("<li>").unwrap();
        page[start..].split("</li>").next().unwrap()
    }

    #[test]
    fn a_system_with_an_image_comes_first_and_the_others_say_what_is_missing() {
        let folder = Folder::new();
        let image = folder.0.join("media/rhel9").join("a".repeat(64));
        std::fs::create_dir_all(&image).unwrap();
        std::fs::write(
            image.join(".pxe-media.json"),
            r#"{"arch":"amd64","version":"9.6"}"#,
        )
        .unwrap();

        let page = choices(&folder, "amd64", "UEFI");

        let rhel = row(&page, "Red Hat Enterprise Linux");
        assert!(rhel.contains("Image prête") && !rhel.contains("Ajouter"));
        let debian = row(&page, "Debian");
        assert!(debian.contains(r#"href="/admin/inventaire/7/install">"#));
        assert!(debian.contains("Aucune image"));
        assert!(debian.contains(&format!(r#"href="{}""#, image_catalog_link("debian"))));
        assert!(page.find(">Red Hat Enterprise Linux</a>") < page.find(">Debian</a>"));
        assert!(page.find(">Debian</a>") < page.find(">Ubuntu</a>"));
        assert_eq!(page.matches("Image prête").count(), 1);
        assert!(row(&page, "Oracle Linux").contains("Aucune image"));
        assert_eq!(page.matches("Aucune image").count(), 9);

        // The same image does not fit another architecture.
        let page = choices(&folder, "arm64", "UEFI");
        assert!(!page.contains("Image prête") && !page.contains(">Windows</a>"));
    }

    #[test]
    fn the_list_keeps_the_limits_of_the_device() {
        let folder = Folder::new();
        let bios = choices(&folder, "amd64", "BIOS");
        assert!(bios.contains(">Debian</a>") && !bios.contains(">Ubuntu</a>"));
        // Without an architecture, no image can be called ready or missing.
        let unknown = choices(&folder, "", "UEFI");
        assert!(unknown.contains(">Debian</a>"));
        assert!(!unknown.contains("Image prête") && !unknown.contains("Aucune image"));
    }
}
