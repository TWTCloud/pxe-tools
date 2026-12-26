// SPDX-License-Identifier: LGPL-3.0-only

use super::{
    acme, admin, assets, certificates, connection, console_port, linux_boot, setup, Reply, Site,
};
use futures_util::FutureExt;
use http_body_util::BodyExt;
use rusqlite::Connection;
use std::{
    fs::{self, OpenOptions},
    net::{Ipv4Addr, SocketAddrV4},
    os::unix::fs::OpenOptionsExt,
    path::{Path, PathBuf},
    sync::{Arc, OnceLock},
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    sync::{mpsc, Semaphore},
};

const SCHEMA: &str = include_str!("../../../app/db/schema.sqlite.sql");

pub(crate) fn database() -> Connection {
    let db = Connection::open_in_memory().unwrap();
    db.execute_batch(SCHEMA).unwrap();
    db
}

// For the handlers that open the database themselves.
pub(super) struct DatabaseFile(pub(super) PathBuf);

impl DatabaseFile {
    pub(super) fn new(seed: &str) -> Self {
        let name = crate::random_hex::<16>().unwrap();
        let file = Self(
            std::env::temp_dir()
                .canonicalize()
                .unwrap()
                .join(format!("pxe-tools-test-{name}.sqlite")),
        );
        file.open()
            .execute_batch(&format!("{SCHEMA}{seed}"))
            .unwrap();
        file
    }

    pub(super) fn open(&self) -> Connection {
        Connection::open(&self.0).unwrap()
    }
}

impl Drop for DatabaseFile {
    fn drop(&mut self) {
        for suffix in ["", "-wal", "-shm"] {
            let mut path = self.0.clone().into_os_string();
            path.push(suffix);
            let _ = std::fs::remove_file(path);
        }
    }
}

pub(super) fn html(reply: Reply) -> String {
    let body = reply
        .into_body()
        .collect()
        .now_or_never()
        .expect("complete body")
        .unwrap()
        .to_bytes();
    String::from_utf8(body.to_vec()).unwrap()
}

pub(crate) fn master_key() {
    static KEY: OnceLock<PathBuf> = OnceLock::new();
    KEY.get_or_init(|| {
        let path = std::env::temp_dir().canonicalize().unwrap().join(format!(
            "pxe-tools-test-{}.key",
            crate::random_hex::<16>().unwrap()
        ));
        OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&path)
            .and_then(|mut file| {
                std::io::Write::write_all(&mut file, crate::random_hex::<16>().unwrap().as_bytes())
            })
            .unwrap();
        // Set once for the whole test process: every test shares this fixture key.
        std::env::set_var("PXE_MASTER_KEY_PATH", &path);
        path
    });
}

// A device ready to receive Debian, with a model whose disk, account and network suit it.
pub(super) const INSTALLABLE: &str = r#"
    INSERT INTO settings(key,value) VALUES('pxe_subnet','192.0.2.0/24'),('pxe_ip','192.0.2.1'),('pxe_enabled','on');
    INSERT INTO os_images(id,distro,version,version_full,arch,codename,extract_method,status,enabled)
      VALUES(1,'debian','trixie','13.7.0','amd64','trixie','direct','downloaded',1);
    INSERT INTO presets(id,name,distro,codename,network_mode,partition_mode,root_login_mode,admin_user_login,admin_user_pwhash,hostname_pattern)
      VALUES(1,'Debian 13','debian','trixie','dhcp','default','disabled','technique','$6$demo','srv-web');
    INSERT INTO machines(id,mac,hostname,status,boot_arch,inventory_json) VALUES(7,'02:00:00:00:00:07','srv-demo','discovered','amd64',
      '{"disks":[{"name":"sda","serial":"DEMO-01","size_bytes":64000000000,"identity":{"kind":"serial","value":"DEMO-01","status":"valid"}}]}');"#;

// The files that make the image of `INSTALLABLE` ready, shared by every test of the process.
pub(super) fn debian_media() {
    static ROOT: OnceLock<PathBuf> = OnceLock::new();
    ROOT.get_or_init(|| {
        let root = std::env::temp_dir()
            .canonicalize()
            .unwrap()
            .join("pxe-tools-test-http");
        let folder = root.join("netboot/debian/13.7.0/amd64");
        fs::create_dir_all(&folder).unwrap();
        for name in ["linux", "initrd.gz"] {
            fs::write(folder.join(name), b"x").unwrap();
        }
        std::env::set_var("PXE_HTTP_ROOT", &root);
        root
    });
}

// A prepared Windows ISO offering the given (index, EDITIONID, label) images.
pub(super) struct WindowsMedia {
    pub(super) root: PathBuf,
    pub(super) digest: String,
}

impl WindowsMedia {
    pub(super) fn new(editions: &[(u32, &str, &str)]) -> Self {
        let digest = "6".repeat(64);
        let root = std::env::temp_dir().canonicalize().unwrap().join(format!(
            "pxe-tools-windows-{}",
            crate::random_hex::<16>().unwrap()
        ));
        let folder = root.join("media/windows").join(&digest);
        std::fs::create_dir_all(&folder).unwrap();
        for name in ["wimboot", "boot.wim", "install.wim"] {
            std::fs::write(folder.join(name), b"x").unwrap();
        }
        let editions: Vec<_> = editions
            .iter()
            .map(|(index, id, label)| serde_json::json!({"index": index, "id": id, "label": label}))
            .collect();
        let manifest = serde_json::json!({
            "iso_sha256": digest, "arch": "amd64", "install_image": "install.wim",
            "install_sha256": "a".repeat(64), "install_size": 1,
            "boot_sha256": "b".repeat(64), "boot_size": 1, "wimboot_size": 1,
            "editions": editions,
        });
        std::fs::write(folder.join("media.json"), manifest.to_string()).unwrap();
        Self { root, digest }
    }

    pub(super) fn edition(&self, index: u32) -> String {
        format!("iso:{}:{index}", self.digest)
    }
}

impl Drop for WindowsMedia {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

const HTTP_PORT: u16 = 8080;
const HTTPS_PORT: u16 = 8443;
const LOOPBACK: Ipv4Addr = Ipv4Addr::LOCALHOST;

pub(super) struct RoutingFixture(pub(super) PathBuf);

impl RoutingFixture {
    pub(super) fn new() -> Self {
        let root = std::env::temp_dir().canonicalize().unwrap().join(format!(
            "pxe-tools-routing-{}",
            crate::random_hex::<16>().unwrap()
        ));
        fs::create_dir(&root).unwrap();
        Self(root)
    }

    fn site(&self, pxe_ip: Option<Ipv4Addr>) -> Arc<Site> {
        self.site_with(pxe_ip, admin::Console::new())
    }

    pub(super) fn site_with(&self, pxe_ip: Option<Ipv4Addr>, admin: admin::Console) -> Arc<Site> {
        let (errors, _) = mpsc::unbounded_channel();
        Arc::new(Site {
            database: self.0.join("database.json"),
            assets: assets::Assets::new(self.0.clone()).unwrap(),
            catalog: Arc::new(serde_json::from_str(include_str!("../checkpoints.json")).unwrap()),
            pxe_ip,
            boot_networks: None,
            local_names: Vec::new(),
            console_port: console_port::ConsolePort::new(HTTP_PORT, HTTPS_PORT, errors),
            http_port: HTTP_PORT,
            winpe_client: None,
            rhel_repositories: linux_boot::RhelRepositories::default(),
            public_host: Some("example.test".into()),
            requests: Semaphore::new(8),
            connections: Arc::new(Semaphore::new(64)),
            admin,
            console_app: None,
            setup: setup::Wizard::new(),
            tls: Arc::new(certificates::Certificates::for_routing_test(self.0.clone())),
            acme_challenge: Arc::new(acme::ChallengeResponse::default()),
        })
    }

    pub(super) fn finish_setup(config: &Path) -> DatabaseFile {
        let db = DatabaseFile::new(
            "INSERT INTO settings (key, value) VALUES ('wizard_completed', '1');",
        );
        fs::write(
            config,
            serde_json::json!({"driver": "sqlite", "path": db.0}).to_string(),
        )
        .unwrap();
        db
    }
}

impl Drop for RoutingFixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

pub(super) struct RoutingReply {
    pub(super) status: u16,
    location: Option<String>,
    pub(super) headers: String,
    pub(super) body: String,
}

async fn request_route(
    site: &Arc<Site>,
    secure: bool,
    (local, peer): (Ipv4Addr, Ipv4Addr),
    method: &str,
    path: &str,
    headers: &str,
) -> RoutingReply {
    let port = if secure { HTTPS_PORT } else { HTTP_PORT };
    let request = format!(
        "{method} {path} HTTP/1.1\r\nHost: example.test:{port}\r\nConnection: close\r\n{headers}\r\n"
    );
    send_request(site, secure, (local, peer), &request).await
}

pub(super) async fn send_request(
    site: &Arc<Site>,
    secure: bool,
    (local, peer): (Ipv4Addr, Ipv4Addr),
    request: &str,
) -> RoutingReply {
    let port = if secure { HTTPS_PORT } else { HTTP_PORT };
    // The listener has already performed TLS negotiation when it calls connection().
    let (mut client, stream) = tokio::io::duplex(8192);
    let server = tokio::spawn(connection(
        stream,
        SocketAddrV4::new(peer, 50000).into(),
        SocketAddrV4::new(local, port),
        secure,
        Arc::clone(site),
    ));
    // The server may answer and close before it has read an oversized body.
    let _ = client.write_all(request.as_bytes()).await;
    let mut response = String::new();
    client.read_to_string(&mut response).await.unwrap();
    server.await.unwrap();
    let (header, body) = response.split_once("\r\n\r\n").unwrap();
    let mut lines = header.lines();
    let status = lines
        .next()
        .unwrap()
        .split_whitespace()
        .nth(1)
        .unwrap()
        .parse()
        .unwrap();
    let location = lines.find_map(|line| {
        let (name, value) = line.split_once(':')?;
        name.eq_ignore_ascii_case("location")
            .then(|| value.trim().to_owned())
    });
    RoutingReply {
        status,
        location,
        headers: header.to_ascii_lowercase(),
        body: body.to_owned(),
    }
}

#[tokio::test]
async fn console_navigation_matrix() {
    let fixture = RoutingFixture::new();
    let site = fixture.site(None);
    let home = (302, Some("/admin/"));
    let welcome = (302, Some("/init/welcome"));
    let missing = (404, None);
    let unauthorized = (401, None);
    let ok = (200, None);
    // Each HTTPS group contains the response without and with browser navigation headers.
    // Each HTTP response is independent of the setup stage and navigation headers.
    let cases = [
        (
            "/",
            [home, welcome],
            [home; 2],
            (302, Some("https://example.test:8443/admin/")),
        ),
        (
            "/admin/",
            [welcome; 2],
            [unauthorized, (302, Some("/login?next=%2Fadmin%2F"))],
            (302, Some("https://example.test:8443/admin/")),
        ),
        (
            "/admin/inventaire",
            [unauthorized, welcome],
            [
                unauthorized,
                (302, Some("/login?next=%2Fadmin%2Finventaire")),
            ],
            (302, Some("https://example.test:8443/admin/inventaire")),
        ),
        (
            "/admin/devices",
            [(302, Some("/admin/inventaire")), welcome],
            [(302, Some("/admin/inventaire")); 2],
            (302, Some("https://example.test:8443/admin/devices")),
        ),
        (
            "/login",
            [welcome; 2],
            [ok; 2],
            (302, Some("https://example.test:8443/login")),
        ),
        ("/nimporte-quoi", [missing, welcome], [missing; 2], missing),
        ("/healthz", [ok; 2], [ok; 2], ok),
        ("/api/health", [ok; 2], [ok; 2], ok),
        (
            "/api/v1/devices",
            [unauthorized; 2],
            [unauthorized; 2],
            missing,
        ),
    ];
    let missing_paths = [
        "/api/nimporte-quoi",
        "/boot.ipxe",
        "/netboot/debian/amd64/linux",
        "/%6eetboot/debian/amd64/linux",
        "/pxe/windows/boot.ipxe",
        "/pxe/windows/native/02-00-00-00-00-07/pxe-install.cmd",
        "/pxe/linux/amd64/boot.ipxe",
        "/pxe/linux/auto/nimporte-quoi",
        "/pxe/rhel9/nimporte-quoi",
        "/pxe/proxmox/nimporte-quoi",
        "/pxe/preseed.cfg",
        "/pxe/postboot/nimporte-quoi",
        "/static-bin/dmidecode",
        "/wipe.sh",
        "/console-assets/nimporte-quoi",
        "/.well-known/acme-challenge/nimporte-quoi",
    ];
    let cases = cases.into_iter().chain(
        missing_paths
            .into_iter()
            .map(|path| (path, [missing; 2], [missing; 2], missing)),
    );

    for configured in [false, true] {
        let _completed_database = configured.then(|| RoutingFixture::finish_setup(&site.database));
        for secure in [false, true] {
            for method in ["GET", "HEAD"] {
                for (browser, headers) in [
                    (false, ""),
                    (true, "Sec-Fetch-Mode: navigate\r\n"),
                    (true, "Accept: text/html,application/xhtml+xml;q=0.9\r\n"),
                ] {
                    for (path, pending_https, configured_https, http) in cases.clone() {
                        let reply = request_route(
                            &site,
                            secure,
                            (LOOPBACK, LOOPBACK),
                            method,
                            path,
                            headers,
                        )
                        .await;
                        let expected = if !secure {
                            http
                        } else {
                            let https = if configured {
                                configured_https
                            } else {
                                pending_https
                            };
                            https[usize::from(browser)]
                        };
                        let context = format!("{method} {path} HTTPS={secure}, configuré={configured}, en-têtes={headers:?}");
                        assert_eq!(
                            (reply.status, reply.location.as_deref()),
                            expected,
                            "{context}"
                        );
                        if method == "HEAD" {
                            assert!(reply.body.is_empty(), "{context}");
                        } else if path == "/healthz" {
                            assert_eq!(reply.body, "ok\n", "{context}");
                        } else if path == "/api/health" {
                            assert_eq!(reply.body, r#"{"status":"ok"}"#, "{context}");
                        } else if expected == unauthorized && !path.starts_with("/api/") {
                            assert_eq!(reply.body, "Authentication required\n", "{context}");
                        } else if expected == missing
                            && (path == "/nimporte-quoi" || path == "/boot.ipxe")
                        {
                            assert_eq!(reply.body, "Page introuvable\n", "{context}");
                        }
                    }
                }
            }
        }
    }
}

#[tokio::test]
async fn console_http_upgrade_keeps_path_and_query() {
    let fixture = RoutingFixture::new();
    let site = fixture.site(None);
    let paths = [
        "/logout",
        "/init",
        "/init/welcome",
        "/settings/network",
        "/machines/42?redirect=%2F",
        "/login?next=%2Fadmin%2F",
    ];
    for configured in [false, true] {
        let _completed_database = configured.then(|| RoutingFixture::finish_setup(&site.database));
        for path in paths {
            let location = format!("https://example.test:8443{path}");
            let reply = request_route(&site, false, (LOOPBACK, LOOPBACK), "GET", path, "").await;
            assert_eq!(
                (reply.status, reply.location.as_deref()),
                (302, Some(location.as_str())),
                "{path}, configuré={configured}"
            );
        }
    }
}

#[tokio::test]
async fn unavailable_setup_preserves_unknown_pages() {
    let fixture = RoutingFixture::new();
    let site = fixture.site(None);
    fs::write(&site.database, "invalid database configuration").unwrap();
    let headers = "Accept: text/html\r\n";
    for (path, status) in [("/nimporte-quoi", 404), ("/admin/", 503), ("/login", 503)] {
        let reply = request_route(&site, true, (LOOPBACK, LOOPBACK), "GET", path, headers).await;
        assert_eq!((reply.status, reply.location), (status, None), "{path}");
    }
}

#[tokio::test]
async fn console_navigation_respects_setup_network() {
    let fixture = RoutingFixture::new();
    let site = fixture.site(None);
    let private = (Ipv4Addr::new(10, 0, 0, 1), Ipv4Addr::new(10, 0, 0, 2));
    let public = (Ipv4Addr::new(192, 0, 2, 1), Ipv4Addr::new(192, 0, 2, 2));
    let headers = "Sec-Fetch-Mode: navigate\r\n";
    let allowed = request_route(&site, true, private, "GET", "/nimporte-quoi", headers).await;
    assert_eq!(
        (allowed.status, allowed.location.as_deref()),
        (302, Some("/init/welcome"))
    );
    for path in ["/nimporte-quoi", "/init/welcome"] {
        let denied = request_route(&site, true, public, "GET", path, headers).await;
        assert_eq!((denied.status, denied.location), (404, None), "{path}");
    }
    let active = fixture.site(Some(private.0));
    for path in ["/nimporte-quoi", "/init/welcome"] {
        let denied = request_route(&active, true, private, "GET", path, headers).await;
        assert_eq!((denied.status, denied.location), (404, None), "{path}");
    }
}
