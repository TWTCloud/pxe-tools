// SPDX-License-Identifier: LGPL-3.0-only

use super::*;
use serde_json::json;
use std::os::unix::fs::{symlink, PermissionsExt};

const SCHEMA: &str = include_str!("../../../../../app/db/schema.sqlite.sql");
const JOB: i64 = 7;

struct Bench {
    root: PathBuf,
    db: Connection,
}

impl Bench {
    fn new() -> Self {
        let root = std::env::temp_dir()
            .canonicalize()
            .unwrap()
            .join(format!("pxe-tools-media-{}", crate::random_hex::<16>().unwrap()));
        fs::create_dir(&root).unwrap();
        let db = Connection::open_in_memory().unwrap();
        db.execute_batch(SCHEMA).unwrap();
        Self { root, db }
    }

    fn file(&self, path: &str, content: &str) -> PathBuf {
        let path = self.root.join(path);
        let folder = path.parent().unwrap();
        fs::create_dir_all(folder).unwrap();
        fs::set_permissions(folder, fs::Permissions::from_mode(0o755)).unwrap();
        fs::write(&path, content).unwrap();
        path
    }

    fn proxmox(&self) -> MediaKey {
        for name in ["linux", "initrd.gz", "source.iso", ".managed-answer"] {
            self.file(&format!("netboot/proxmox/9.2-1/amd64/{name}"), "x");
        }
        MediaKey::parse("proxmox/9.2-1/amd64").unwrap()
    }

    /// Un média tiré d’une ISO, dont l’image est aussi dans le cache comme après un vrai import.
    fn windows(&self, iso: &str, image: &str) -> MediaKey {
        let cached = self.root.join(format!("media/windows-cache/{image}/install.wim"));
        if !cached.exists() {
            self.file(&format!("media/windows-cache/{image}/install.wim"), "image");
        }
        let manifest = json!({"install_image": "install.wim", "install_sha256": image}).to_string();
        self.file(&format!("media/windows-cache/iso-{iso}.json"), &manifest);
        self.file(&format!("media/windows/{iso}/media.json"), &manifest);
        self.file(&format!("media/windows/{iso}/boot.wim"), "boot");
        fs::hard_link(&cached, self.root.join(format!("media/windows/{iso}/install.wim"))).unwrap();
        MediaKey::WindowsIso(iso.into())
    }

    fn place<'a>(&self, media: &'a MediaKey, job: i64) -> Place<'a> {
        let (parent, name) = media.location(&self.root);
        // Le compte qui lance les essais tient la place de root.
        Place { parent, name, job, owner: unsafe { libc::geteuid() } }
    }

    fn decide(&mut self, media: &MediaKey) -> Result<Option<String>, ErrorBox> {
        let place = self.place(media, JOB);
        set_aside(&mut self.db, media, &place, || Ok(()))
    }

    fn finish(&self, media: &MediaKey) -> u64 {
        let cache = self.root.join("media/windows-cache");
        clean(media, &self.place(media, JOB), cache.exists().then_some(&*cache), |_| Ok(0)).unwrap()
    }

    fn remove(&mut self, media: &MediaKey) -> u64 {
        assert_eq!(self.decide(media).unwrap(), None);
        self.finish(media)
    }

    fn exists(&self, path: &str) -> bool {
        exists(&self.root.join(path)).unwrap()
    }
}

impl Drop for Bench {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

#[test]
fn un_media_retire_rend_sa_place_et_laisse_les_autres() {
    let mut bench = Bench::new();
    let media = bench.proxmox();
    bench.file("netboot/proxmox/9.2-1/arm64/linux", "x");
    assert_eq!(bench.remove(&media), 4);
    assert!(!bench.exists("netboot/proxmox/9.2-1/amd64"));
    assert!(bench.exists("netboot/proxmox/9.2-1/arm64/linux"));
    // Demandé deux fois, il est simplement déjà parti.
    assert_eq!(bench.remove(&media), 0);
}

#[test]
fn seul_un_dossier_prepare_par_pxe_tools_se_retire() {
    let mut bench = Bench::new();
    let media = bench.proxmox();
    fs::remove_file(bench.root.join("netboot/proxmox/9.2-1/amd64/.managed-answer")).unwrap();
    assert!(bench.decide(&media).is_err());

    let media = bench.proxmox();
    let folder = bench.root.join("netboot/proxmox/9.2-1/amd64");
    fs::set_permissions(&folder, fs::Permissions::from_mode(0o777)).unwrap();
    assert!(bench.decide(&media).is_err());
    fs::set_permissions(&folder, fs::Permissions::from_mode(0o755)).unwrap();
    let mut place = bench.place(&media, JOB);
    place.owner += 1;
    assert!(set_aside(&mut bench.db, &media, &place, || Ok(())).is_err());
    assert!(bench.exists("netboot/proxmox/9.2-1/amd64/linux"));
}

#[test]
fn un_lien_symbolique_n_est_jamais_suivi() {
    let mut bench = Bench::new();
    let sha256 = "a".repeat(64);
    bench.file("ailleurs/.pxe-media.json", "{}");
    fs::create_dir_all(bench.root.join("media/rhel9")).unwrap();
    symlink(bench.root.join("ailleurs"), bench.root.join("media/rhel9").join(&sha256)).unwrap();
    let media = MediaKey::Rhel(sha256.clone());
    assert!(bench.decide(&media).is_err());

    // Un lien posé dans le média, ou à la place d’un reste de retrait, n’entraîne rien dehors.
    fs::remove_file(bench.root.join("media/rhel9").join(&sha256)).unwrap();
    bench.file(&format!("media/rhel9/{sha256}/.pxe-media.json"), "{}");
    symlink(bench.root.join("ailleurs"), bench.root.join(format!("media/rhel9/{sha256}/BaseOS"))).unwrap();
    bench.remove(&media);
    assert!(!bench.exists(&format!("media/rhel9/{sha256}")));
    symlink(bench.root.join("ailleurs"), bench.root.join(format!("media/rhel9/{sha256}.pxe-delete-3"))).unwrap();
    assert!(clean(&media, &bench.place(&media, JOB), None, |_| Ok(0)).is_err());
    assert!(bench.exists("ailleurs/.pxe-media.json"));
}

#[test]
fn une_installation_en_cours_ou_prevue_retient_le_media() {
    let mut bench = Bench::new();
    let proxmox = bench.proxmox();
    let sha256 = "a".repeat(64);
    bench.file(&format!("media/rhel9/{sha256}/.pxe-media.json"), "{}");
    let rhel = MediaKey::Rhel(sha256.clone());
    let plan = |source: serde_json::Value| {
        json!({"linux_deployment": {"source": source, "arch": "amd64"}}).to_string()
    };
    bench
        .db
        .execute(
            "INSERT INTO machines(id,mac,hostname,status,install_config_json)
             VALUES(1,'02:00:00:00:00:01','srv-demo','discovered',?1),(2,'02:00:00:00:00:02','','discovered',NULL)",
            [plan(json!({"Proxmox": "9.2-1"}))],
        )
        .unwrap();
    // La configuration gardée d’une installation finie ne retient rien.
    assert!(proxmox.users(&bench.db).unwrap().is_empty());

    bench
        .db
        .execute_batch("INSERT INTO actions(id,machine_id,type,status,token) VALUES(1,1,'install_only','pending','t');")
        .unwrap();
    assert_eq!(proxmox.users(&bench.db).unwrap(), [(1, "srv-demo".to_owned())]);
    assert!(rhel.users(&bench.db).unwrap().is_empty());
    let refusal = bench.decide(&proxmox).unwrap().unwrap();
    assert!(refusal.contains("installation en cours ou prévue"), "{refusal}");
    assert!(bench.exists("netboot/proxmox/9.2-1/amd64/linux"));

    bench
        .db
        .execute(
            "INSERT INTO wipes(machine_id,action_id,disks_json,wipe_mode,wipe_status,chain_install_config_json) VALUES(2,1,'[]','quick','pending',?1)",
            [json!({"install_config": serde_json::from_str::<serde_json::Value>(
                &plan(json!({"Rhel9": format!("/pxe/rhel9/{sha256}/")}))).unwrap()}).to_string()],
        )
        .unwrap();
    assert_eq!(rhel.users(&bench.db).unwrap(), [(2, "02:00:00:00:00:02".to_owned())]);
    assert!(bench.decide(&rhel).unwrap().is_some());
}

#[test]
fn une_installation_windows_retient_son_iso_jusqu_a_la_copie() {
    let mut bench = Bench::new();
    let media = bench.windows(&"a".repeat(64), &"c".repeat(64));
    let bind = |bench: &Bench, applied: bool, expires: i64| {
        let binding = json!({
            "device": 1, "boot_mac": "02:00:00:00:00:01", "client": "192.0.2.10", "served": true,
            "edition": format!("iso:{}:1", "a".repeat(64)),
            "plan": {"serial": "DEMO-01", "key": "k", "expires": expires, "applied": applied},
        });
        bench
            .db
            .execute(
                "INSERT OR REPLACE INTO settings(key,value) VALUES('winpe_model_target',?1)",
                [binding.to_string()],
            )
            .unwrap();
    };
    bench
        .db
        .execute_batch("INSERT INTO machines(id,mac,status) VALUES(1,'02:00:00:00:00:01','discovered');")
        .unwrap();
    bind(&bench, false, crate::now() + 600);
    assert!(bench.decide(&media).unwrap().is_some());
    bind(&bench, false, crate::now() - 600);
    assert!(media.users(&bench.db).unwrap().is_empty());
    bind(&bench, true, crate::now() + 600);
    assert_eq!(bench.decide(&media).unwrap(), None);
}

#[test]
fn le_cache_windows_part_avec_le_dernier_media_qui_l_utilise() {
    let mut bench = Bench::new();
    let (first, second, image) = ("a".repeat(64), "b".repeat(64), "c".repeat(64));
    let cached = format!("media/windows-cache/{image}/install.wim");
    let one = bench.windows(&first, &image);
    let two = bench.windows(&second, &image);

    let kept = bench.remove(&one);
    assert!(bench.exists(&cached));
    assert!(!bench.exists(&format!("media/windows-cache/iso-{first}.json")));
    let freed = bench.remove(&two);
    assert_eq!(freed - kept, "image".len() as u64);
    assert!(!bench.exists(&format!("media/windows-cache/{image}")));
    assert!(!bench.exists(&format!("media/windows-cache/iso-{second}.json")));
}

#[test]
fn une_image_windows_seule_se_retire_sauf_si_un_media_la_partage() {
    let mut bench = Bench::new();
    let (iso, image) = ("a".repeat(64), "c".repeat(64));
    let key = MediaKey::WindowsImage(image.clone());
    bench.windows(&iso, &image);
    assert!(bench.decide(&key).unwrap().unwrap().contains("autre média"));

    fs::remove_dir_all(bench.root.join("media/windows")).unwrap();
    bench.file(&format!("media/windows-cache/iso-{iso}.no-winpe"), "");
    assert_eq!(bench.remove(&key), "image".len() as u64);
    assert_eq!(fs::read_dir(bench.root.join("media/windows-cache")).unwrap().count(), 0);
}

#[test]
fn une_reprise_finit_le_nettoyage_sans_toucher_au_media_reimporte() {
    let mut bench = Bench::new();
    let (iso, image) = ("a".repeat(64), "c".repeat(64));
    let media = bench.windows(&iso, &image);
    assert_eq!(bench.decide(&media).unwrap(), None);
    // Arrêt ici, puis nouvel import : la reprise ne décide plus rien.
    fs::remove_file(bench.root.join(format!("media/windows-cache/{image}/install.wim"))).unwrap();
    bench.windows(&iso, &image);
    assert_eq!(bench.decide(&media).unwrap(), None);
    bench.finish(&media);
    assert!(bench.exists(&format!("media/windows/{iso}/install.wim")));
    assert!(bench.exists(&format!("media/windows-cache/{image}/install.wim")));
    assert!(bench.exists(&format!("media/windows-cache/iso-{iso}.json")));
    assert!(!bench.exists(&format!("media/windows/{iso}.pxe-delete-{JOB}")));
}

#[test]
fn un_volume_absent_ne_retire_rien() {
    let mut bench = Bench::new();
    let media = bench.proxmox();
    let place = bench.place(&media, JOB);
    let refusal = set_aside(&mut bench.db, &media, &place, || Err(io::Error::from(io::ErrorKind::NotFound)))
        .unwrap()
        .unwrap();
    assert!(refusal.contains("volume"));
    assert!(bench.exists("netboot/proxmox/9.2-1/amd64/linux"));
}

#[test]
fn le_compte_rendu_donne_la_place_rendue() {
    assert_eq!(report(12_345_000_000), "Média retiré. 12,3 Go libérés.");
    assert_eq!(report(350_200_000), "Média retiré. 351 Mo libérés.");
}
