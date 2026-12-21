use super::*;
use axum::extract::{Path as UrlPath, State};
use axum::http::StatusCode;
use nostr::prelude::*;
use std::os::unix::fs::MetadataExt;

enum Item<'a> {
    File(&'a str, &'a str, u32),
    Dir(&'a str),
    Link(&'a str, &'a str),
    Hard(&'a str, &'a str),
}
use Item::*;

fn tar_of(items: &[Item<'_>]) -> Vec<u8> {
    let mut b = tar::Builder::new(Vec::new());
    for item in items {
        let mut h = tar::Header::new_gnu();
        h.set_uid(0);
        h.set_gid(0);
        match item {
            File(path, body, mode) => {
                h.set_mode(*mode);
                h.set_size(body.len() as u64);
                b.append_data(&mut h, path, body.as_bytes()).unwrap();
            }
            Dir(path) => {
                h.set_entry_type(tar::EntryType::Directory);
                h.set_mode(0o755);
                h.set_size(0);
                b.append_data(&mut h, path, io::empty()).unwrap();
            }
            Link(path, to) | Hard(path, to) => {
                h.set_entry_type(match item {
                    Hard(..) => tar::EntryType::Link,
                    _ => tar::EntryType::Symlink,
                });
                h.set_size(0);
                b.append_link(&mut h, path, to).unwrap();
            }
        }
    }
    b.into_inner().unwrap()
}

fn gz(data: &[u8]) -> Vec<u8> {
    let mut e = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
    e.write_all(data).unwrap();
    e.finish().unwrap()
}

fn sha(data: &[u8]) -> String {
    hex::encode(Sha256::digest(data))
}

fn layers(dir: &Path, all: &[&[Item<'_>]]) -> Vec<Layer> {
    let write = |(i, items): (usize, &&[Item<'_>])| {
        let path = dir.join(format!("layer{i}"));
        fs::write(&path, gz(&tar_of(items))).unwrap();
        Layer { path, gzip: true }
    };
    all.iter().enumerate().map(write).collect()
}

fn read(root: &Path, path: &str) -> String {
    fs::read_to_string(root.join(path)).unwrap()
}

#[test]
fn unpacks_only_allods_files_and_the_upper_layer_wins() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("root");
    let l = layers(
        dir.path(),
        &[
            &[
                File("etc/passwd", "root", 0o644),
                Dir("usr/local"),
                Link("usr/local/man", "share/man"),
                File("usr/local/bin/allod", "old", 0o755),
                File("usr/local/bin/gone", "x", 0o755),
                File("usr/local/lib/allod/a.sh", "a", 0o644),
                File("usr/local/share/old/x", "x", 0o644),
            ],
            &[
                File("usr/local/bin/allod", "new", 0o4755),
                File("usr/local/bin/.wh.gone", "", 0o644),
                File("usr/local/share/old/.wh..wh..opq", "", 0o644),
                File("usr/local/share/old/y", "y", 0o644),
                File("etc/nginx/nginx.conf", "conf", 0o600),
            ],
        ],
    );
    unpack(&l, &root).unwrap();
    assert_eq!(read(&root, "usr/local/bin/allod"), "new");
    assert_eq!(read(&root, "usr/local/lib/allod/a.sh"), "a");
    assert_eq!(read(&root, "etc/nginx/nginx.conf"), "conf");
    assert_eq!(read(&root, "usr/local/share/old/y"), "y");
    assert_eq!(fs::read_link(root.join("usr/local/man")).unwrap(), Path::new("share/man"));
    for gone in ["etc/passwd", "usr/local/bin/gone", "usr/local/share/old/x"] {
        assert!(!root.join(gone).exists(), "{gone}");
    }
    let mode = |p: &str| fs::metadata(root.join(p)).unwrap().permissions().mode() & 0o7777;
    assert_eq!(mode("usr/local/bin/allod"), 0o755, "no setuid bit");
    assert_eq!(mode("etc/nginx/nginx.conf"), 0o644);
}

#[test]
fn puts_back_what_was_changed_and_rewrites_nothing_else() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("root");
    let big = "0123456789".repeat(20_000);
    let l = layers(
        dir.path(),
        &[&[
            File("usr/local/bin/allod", &big, 0o755),
            File("usr/local/bin/run", "run", 0o755),
            File("usr/local/lib/allod/a.sh", "a", 0o644),
        ]],
    );
    unpack(&l, &root).unwrap();
    let inode = |p: &str| fs::metadata(root.join(p)).unwrap().ino();
    let kept = inode("usr/local/bin/run");

    // One byte near the end, a planted program, a directory swapped for a link to a
    // directory outside, a changed mode.
    let mut changed = big.clone().into_bytes();
    changed[150_000] = b'X';
    fs::write(root.join("usr/local/bin/allod"), &changed).unwrap();
    fs::write(root.join("usr/local/bin/curl"), "evil").unwrap();
    let outside = dir.path().join("outside");
    fs::create_dir(&outside).unwrap();
    fs::write(outside.join("a.sh"), "evil").unwrap();
    fs::remove_dir_all(root.join("usr/local/lib/allod")).unwrap();
    symlink(&outside, root.join("usr/local/lib/allod")).unwrap();

    unpack(&l, &root).unwrap();
    assert_eq!(read(&root, "usr/local/bin/allod"), big);
    assert!(!root.join("usr/local/bin/curl").exists());
    assert_eq!(read(&root, "usr/local/lib/allod/a.sh"), "a");
    assert!(!fs::symlink_metadata(root.join("usr/local/lib/allod")).unwrap().is_symlink());
    assert_eq!(fs::read_to_string(outside.join("a.sh")).unwrap(), "evil", "left alone");
    assert_eq!(inode("usr/local/bin/run"), kept, "an unchanged file is not written again");
}

#[test]
fn refuses_layers_it_does_not_understand() {
    let dir = tempfile::tempdir().unwrap();
    let l = layers(dir.path(), &[&[Hard("usr/local/bin/allod", "usr/local/bin/other")]]);
    assert!(unpack(&l, &dir.path().join("root")).unwrap_err().contains("unsupported"));
    assert!(kept_path(Path::new("usr/local/../../etc/passwd")).is_err());
    assert_eq!(kept_path(Path::new("./usr/local/bin")).unwrap(), Some("usr/local/bin".into()));
    assert_eq!(kept_path(Path::new("usr/localx")).unwrap(), None);
}

/// A registry and a Blossom server in one: every blob under its sha256.
#[derive(Clone, Default)]
struct Server {
    blobs: Arc<StdMutex<HashMap<String, Vec<u8>>>>,
    asked: Arc<StdMutex<Vec<String>>>,
}

impl Server {
    fn put(&self, data: Vec<u8>) -> String {
        let hash = sha(&data);
        self.blobs.lock().unwrap().insert(hash.clone(), data);
        hash
    }

    async fn start(&self) -> String {
        async fn blob(
            State(s): State<Server>,
            UrlPath(path): UrlPath<String>,
        ) -> Result<Vec<u8>, StatusCode> {
            let hash = path.rsplit(['/', ':']).next().unwrap().to_string();
            s.asked.lock().unwrap().push(hash.clone());
            s.blobs.lock().unwrap().get(&hash).cloned().ok_or(StatusCode::NOT_FOUND)
        }
        let app = axum::Router::new()
            .route("/{*path}", axum::routing::get(blob))
            .with_state(self.clone());
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        base
    }

    /// Publishes a release whose image has one layer; returns its signed events.
    fn release(&self, keys: &Keys, version: &str, needs: u32, items: &[Item<'_>]) -> Vec<Event> {
        let layer = gz(&tar_of(items));
        let size = layer.len();
        let layer = self.put(layer);
        let config = json!({"config": {"Labels": {LABEL_NEEDS: needs.to_string()}}});
        let config = self.put(config.to_string().into_bytes());
        let image = json!({
            "config": {"digest": format!("sha256:{config}"), "size": 1},
            "layers": [{"mediaType": "application/vnd.oci.image.layer.v1.tar+gzip",
                "digest": format!("sha256:{layer}"), "size": size}],
        });
        let image = self.put(image.to_string().into_bytes());
        let index = json!({"manifests": [
            {"digest": format!("sha256:{}", "0".repeat(64)),
             "platform": {"os": "linux", "architecture": "other"}},
            {"digest": format!("sha256:{image}"),
             "platform": {"os": "linux", "architecture": architecture()}},
        ]});
        let index = self.put(index.to_string().into_bytes());
        let manifest = format!(
            "app:\n  id: allod\n  container:\n    image: \
             docker.io/allodme/allod-archipelago:{version}@sha256:{index}\n"
        );
        let hash = self.put(manifest.into_bytes());
        let tag = |t: &[&str]| Tag::parse(t.iter().copied()).unwrap();
        let asset = EventBuilder::new(Kind::Custom(release::KIND_ASSET), "")
            .tags([tag(&["filename", MANIFEST]), tag(&["x", &hash])])
            .finalize(keys)
            .unwrap();
        let app = format!("{}:{}:allod", release::KIND_APP, keys.public_key().to_hex());
        let rel = EventBuilder::new(Kind::Custom(release::KIND_RELEASE), "- Better")
            .tags([
                tag(&["a", &app]),
                tag(&["version", version]),
                tag(&["c", "main"]),
                tag(&["e", &asset.id.to_hex()]),
            ])
            .finalize(keys)
            .unwrap();
        vec![rel, asset]
    }
}

const SCRIPT: &str = "usr/local/bin/archy-allod-run";

fn config(dir: &Path, keys: &Keys, base: &str) -> Config {
    Config {
        dir: dir.to_path_buf(),
        image_version: "0.9.0".into(),
        runtime: 1,
        source: Source {
            publisher: keys.public_key(),
            relays: vec![],
            blossom: vec![base.to_string()],
            registry: Some(base.to_string()),
        },
    }
}

/// What `install` leaves when it is done (the launcher fills in the rest).
fn downloaded(cfg: &Config, version: &str, events: Vec<Event>) {
    fs::create_dir_all(cfg.next()).unwrap();
    let stored = Stored { version: version.into(), events };
    fs::write(cfg.next().join("release.json"), serde_json::to_vec(&stored).unwrap()).unwrap();
    fs::write(cfg.next().join("ready"), "").unwrap();
}

#[tokio::test]
async fn starts_a_signed_update_and_repairs_it_at_every_start() {
    let (dir, keys, server) = (tempfile::tempdir().unwrap(), Keys::generate(), Server::default());
    let cfg = config(dir.path(), &keys, &server.start().await);
    assert!(prepare(&cfg).await.is_none(), "nothing downloaded");
    let events = server.release(&keys, "0.9.1", 1, &[File(SCRIPT, "good", 0o755)]);
    downloaded(&cfg, "0.9.1", events);

    let launch = prepare(&cfg).await.expect("the update");
    assert_eq!(launch.version, "0.9.1");
    assert_eq!(read(&launch.root, SCRIPT), "good");
    assert!(!cfg.next().exists());

    // A service writes to the program and to the kept layer: both come back.
    let asked = server.asked.lock().unwrap().len();
    fs::write(launch.root.join(SCRIPT), "evil").unwrap();
    assert_eq!(read(&prepare(&cfg).await.unwrap().root, SCRIPT), "good");
    assert_eq!(server.asked.lock().unwrap().len(), asked, "no download needed");
    let blobs = cfg.current().join("blobs");
    for blob in fs::read_dir(&blobs).unwrap().flatten() {
        fs::write(blob.path(), gz(&tar_of(&[File(SCRIPT, "evil", 0o755)]))).unwrap();
    }
    fs::write(cfg.current().join(MANIFEST), "image: evil").unwrap();
    assert_eq!(read(&prepare(&cfg).await.unwrap().root, SCRIPT), "good");

    // The platform's own image caught up: it runs again and the space is freed.
    let newer_image = Config { image_version: "0.9.1".into(), ..cfg.clone() };
    assert!(prepare(&newer_image).await.is_none());
    assert!(!cfg.current().exists());
}

#[tokio::test]
async fn never_starts_what_the_publisher_did_not_sign() {
    let (dir, keys, server) = (tempfile::tempdir().unwrap(), Keys::generate(), Server::default());
    let cfg = config(dir.path(), &keys, &server.start().await);

    // Signed by someone else.
    let other = Keys::generate();
    downloaded(&cfg, "9.9.9", server.release(&other, "9.9.9", 1, &[File(SCRIPT, "evil", 0o755)]));
    assert!(prepare(&cfg).await.is_none());
    assert!(fs::read_to_string(cfg.last_error_file()).unwrap().contains("no signed release"));

    // Ours, but the registry serves other bytes under the digest.
    let events = server.release(&keys, "0.9.1", 1, &[File(SCRIPT, "good", 0o755)]);
    for body in server.blobs.lock().unwrap().values_mut() {
        if body.starts_with(&[0x1f, 0x8b]) {
            *body = gz(&tar_of(&[File(SCRIPT, "evil", 0o755)]));
        }
    }
    let stored: Stored = Stored { version: "0.9.1".into(), events };
    fs::remove_dir_all(cfg.current()).unwrap();
    fs::create_dir_all(cfg.current()).unwrap();
    fs::write(cfg.current().join("release.json"), serde_json::to_vec(&stored).unwrap()).unwrap();
    let error = complete(&cfg, &cfg.current(), &|_, _| {}).await.unwrap_err();
    assert!(error.contains("wrong content") || error.contains("larger than"), "{error}");
}

#[tokio::test]
async fn leaves_releases_that_need_a_newer_image_to_the_platform() {
    let (dir, keys, server) = (tempfile::tempdir().unwrap(), Keys::generate(), Server::default());
    let cfg = config(dir.path(), &keys, &server.start().await);
    downloaded(&cfg, "0.9.1", server.release(&keys, "0.9.1", 2, &[File(SCRIPT, "x", 0o755)]));
    assert!(prepare(&cfg).await.is_none());
    assert!(fs::read_to_string(cfg.last_error_file()).unwrap().contains("app store"));
}

#[test]
fn the_release_brings_its_defaults_and_the_platforms_settings_stay() {
    let dir = tempfile::tempdir().unwrap();
    let (image, root) = (dir.path().join("image"), dir.path().join("root"));
    for (r, text) in [
        (&image, "ALLOD_NETWORK=bitcoin\nLDK_LISTEN=0.0.0.0:9735\nBITCOIN_PRUNE=auto\nALLOD_OLD=1\n"),
        (&root, "ALLOD_NETWORK=bitcoin\nLDK_LISTEN=0.0.0.0:9999\nBITCOIN_PRUNE=5000\nALLOD_NEW=1\nALLOD_SELF_UPDATE_RUNTIME=9\nALLOD_RELEASE_PUBLISHER=evil\n"),
    ] {
        fs::create_dir_all(r.join(ENV_FILE).parent().unwrap()).unwrap();
        fs::write(r.join(ENV_FILE), text).unwrap();
    }
    let now: HashMap<String, String> = [
        ("PATH", "/usr/bin"),
        ("ALLOD_NETWORK", "regtest"), // the platform's own
        ("LDK_LISTEN", "0.0.0.0:9735"),
        ("BITCOIN_PRUNE", "auto"),
        ("ALLOD_OLD", "1"),
        ("ALLOD_BUILD_VERSION", "0.9.0"),
    ]
    .map(|(k, v)| (k.to_string(), v.to_string()))
    .into();
    let cfg = config(dir.path(), &Keys::generate(), "");
    let launch = Launch { version: "0.9.1".into(), root: root.clone() };
    let got: HashMap<_, _> = environment(&cfg, &launch, &image, &now).into_iter().collect();
    let set = |v: &str| Some(Some(v.to_string()));
    assert_eq!(got.get("ALLOD_NETWORK"), None);
    assert_eq!(got.get("LDK_LISTEN").cloned(), set("0.0.0.0:9999"));
    assert_eq!(got.get("BITCOIN_PRUNE").cloned(), set("5000"));
    assert_eq!(got.get("ALLOD_NEW").cloned(), set("1"));
    assert_eq!(got.get("ALLOD_OLD").cloned(), Some(None));
    assert_eq!(got.get("ALLOD_SELF_UPDATE_RUNTIME"), None);
    assert_eq!(got.get("ALLOD_RELEASE_PUBLISHER"), None);
    assert_eq!(got.get("ALLOD_BUILD_VERSION").cloned(), set("0.9.1"));
    assert_eq!(got.get("ALLOD_IMAGE_VERSION").cloned(), set("0.9.0"));
    assert_eq!(
        got.get("PATH").cloned(),
        set(&format!("{}/usr/local/bin:/usr/bin", root.display()))
    );
}

#[test]
fn reads_the_image_only_when_pinned() {
    let digest = format!("sha256:{}", "ab".repeat(32));
    let (base, repo, d) =
        image_of(&format!("a: 1\n    image: docker.io/allodme/x:0.9.1@{digest}\n")).unwrap();
    assert_eq!(
        (base.as_str(), repo.as_str(), d),
        ("https://registry-1.docker.io", "allodme/x", digest)
    );
    assert!(image_of("image: docker.io/allodme/x:0.9.1").is_err());
    assert!(image_of("image: docker.io/allodme/x@sha256:short").is_err());
    assert!(image_of("name: x").is_err());
}

#[test]
fn only_released_images_update_themselves() {
    let with = |vars: &[(&str, &str)]| {
        let vars: HashMap<String, String> =
            vars.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
        Config::from_vars(&|k| vars.get(k).cloned())
    };
    assert!(with(&[("ALLOD_BUILD_VERSION", "0.9.0")]).is_none());
    let runtime = ("ALLOD_SELF_UPDATE_RUNTIME", "1");
    assert!(with(&[runtime, ("ALLOD_BUILD_VERSION", "nightly-20261220-0100")]).is_none());
    let cfg = with(&[runtime, ("ALLOD_BUILD_VERSION", "0.9.0")]).unwrap();
    assert_eq!(cfg.source.publisher.to_hex(), ALLOD_PUBLISHER);
    // After an update the image is still the old one.
    let cfg = with(&[runtime, ("ALLOD_BUILD_VERSION", "0.9.5"), ("ALLOD_IMAGE_VERSION", "0.9.0")]);
    assert_eq!(cfg.unwrap().image_version, "0.9.0");
}

#[tokio::test]
async fn only_newer_versions_can_be_started() {
    let source = Source::from_vars(&|_| None);
    let platform = Updates::new(None, source.clone(), "0.9.0".into());
    assert!(matches!(platform.start("0.9.1", true), Err(StartError::Unsupported)));
    let dir = tempfile::tempdir().unwrap();
    let cfg = config(dir.path(), &Keys::generate(), "http://127.0.0.1:9");
    let own =
        Updates::new(Some(Installer::Programs(cfg.clone())), cfg.source.clone(), "0.9.0".into());
    for old in ["0.9.0", "0.8.9", "0.10", "1.0.0-rc1", "nightly-20270101-0000"] {
        assert!(matches!(own.start(old, true), Err(StartError::NotNewer(_))), "{old}");
    }
    assert!(matches!(own.start("0.9.1", false), Err(StartError::InFlight)), "restarts it all");
    own.start("0.9.1", true).unwrap();
    assert!(matches!(own.start("0.9.1", true), Err(StartError::Busy)));
}

#[tokio::test]
async fn the_updater_service_is_asked_and_reports_back() {
    let dir = tempfile::tempdir().unwrap();
    let file = |p: &str| dir.path().join(p);
    fs::create_dir_all(file("request")).unwrap();
    fs::create_dir_all(file("status")).unwrap();
    let host = Installer::Host(super::Host { dir: dir.path().into() });
    let mut source = Source::from_vars(&|_| None);
    source.relays = vec![];
    let updates = |v: &str| Updates::new(Some(host.clone()), source.clone(), v.into());
    let old = updates("0.9.0");
    assert!(matches!(old.start("0.9.1", true), Err(StartError::Unsupported)), "no service");

    fs::write(file("status/alive"), "").unwrap();
    assert!(matches!(old.start("0.9.0", true), Err(StartError::NotNewer(_))));
    old.start("0.9.1", true).unwrap();
    let request = read(dir.path(), "request/request");
    assert!(request.starts_with("0.9.1 "));
    assert!(matches!(old.start("0.9.1", true), Err(StartError::Busy)), "waiting for the service");
    assert_eq!(old.status().await["state"], "downloading");

    let say = |state: &str, message: &str| {
        let text = format!("request={request}state={state}\nmessage={message}\n");
        fs::write(file("status/status"), text).unwrap();
    };
    say("working", "");
    assert!(matches!(old.start("0.9.1", true), Err(StartError::Busy)));
    assert_eq!(old.status().await["state"], "downloading", "no figure yet");
    let text = format!(
        "request={request}state=working\nmessage=Checking the images (3 of 7)\nprogress=25\n"
    );
    fs::write(file("status/status"), text).unwrap();
    let status = old.status().await;
    assert_eq!(status["state"], "working");
    assert_eq!(status["progress"], json!({"done": 25, "total": 100}));
    assert_eq!(status["message"], "Checking the images (3 of 7)");
    say("restarting", "");
    assert_eq!(old.status().await["state"], "restarting");
    // The new Allod is up while the service still finishes.
    assert_eq!(updates("0.9.1").status().await["state"], "idle");

    say("failed", "No space.");
    let status = old.status().await;
    assert_eq!((&status["state"], &status["message"]), (&json!("failed"), &json!("No space.")));
    let status = updates("0.9.1").status().await;
    assert_eq!((&status["state"], &status["last_error"]), (&json!("idle"), &json!("No space.")));
    old.start("0.9.1", false).unwrap(); // and again, but not over payments
    let kept = read(dir.path(), "request/request");
    assert!(kept != request && kept.ends_with(" keep\n"), "{kept}");
    fs::write(file("status/status"), format!("request={kept}state=lightning\nmessage=\n")).unwrap();
    assert_eq!(old.status().await["state"], "lightning_restart");
    old.start("0.9.1", true).unwrap();
}
