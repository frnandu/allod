//! Allod's releases on Nostr for the web UI: what each version changed (everywhere), and
//! installing a newer one from the UI: through the stack's updater service with Docker
//! Compose ([`Host`]), and by itself where the platform owns the container and offers no way
//! to replace it (Archipelago, [`Config`]; the rest of this text).
//!
//! The container stays; the programs in it are replaced by
//! those of a newer signed release, kept in the data directory:
//!
//! Installing: 1. [`Updates::start`], asked by the owner, finds the release on Nostr like the VPS
//!    installer does (`crate::release`), downloads the image its signed app manifest pins by
//!    digest and unpacks the parts that are Allod's ([`KEPT`]) into `next/`.
//! 2. Allod exits with [`RESTART_EXIT`]; the image's launcher (`archy-allod-start`) then
//!    runs `allod self-update exec`, always with the program of the *image*, whose root file
//!    system is read-only.
//! 3. [`prepare`] checks everything again, from the publisher's signature down to each
//!    unpacked file, and the launcher continues with that release's `archy-allod-run`.
//!
//! The data directory is writable by every service, so nothing in it is trusted: a file
//! changed there is put back before anything runs. The chain is: publisher key (built into
//! the image's program) → release event → app manifest (sha256) → image index → image →
//! layers → files.
//!
//! Only forward: a newer database is refused by an older Allod, and older channel state can
//! lose funds, so neither [`prepare`] nor the installer goes back to an older version.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::{self, Read, Write};
use std::os::unix::fs::{symlink, PermissionsExt};
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, Mutex as StdMutex};
use std::time::{Duration, Instant};

use nostr::prelude::{Event, PublicKey};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use tokio::sync::{Mutex, Notify};

use crate::release::{self, plain_version, Notes, Query, ALLOD_APP, ALLOD_PUBLISHER};

/// Exit status of `allod serve` that asks the launcher to start again, with the update.
pub const RESTART_EXIT: i32 = 75;
/// The release file naming the image, signed like every release file.
const MANIFEST: &str = "allod-archipelago-manifest.yml";
/// Relays `scripts/publish-nostr.sh` publishes to. Not the installer's list: a relay
/// without the release holds the answer until its timeout.
const RELAYS: &[&str] =
    &["wss://relay.ditto.pub", "wss://relay.primal.net", "wss://relay.ngit.dev"];
/// Image label: the lowest [`Config::runtime`] the image's programs work with.
const LABEL_NEEDS: &str = "me.allod.self-update.needs";
/// The parts of the image an update replaces. The rest (libc, nginx, tor, bash…) stays the
/// platform image's; a release that needs a newer rest raises its [`LABEL_NEEDS`].
const KEPT: &[&str] = &["usr/local", "etc/caddy", "etc/nginx"];
/// Starts the services; in the image and in every update.
pub const RUN_SCRIPT: &str = "usr/local/bin/archy-allod-run";
/// The image's own environment defaults, one `NAME=value` per line.
const ENV_FILE: &str = "usr/local/share/allod/image-env";
/// Programs whose shared libraries must be there before Allod switches to them.
const PROGRAMS: &[&str] = &["allod", "allod-gossip", "ldk-server", "bitcoind"];

/// A release found is kept this long, a failed lookup is not repeated before `RETRY`.
const FRESH: Duration = Duration::from_secs(3600);
const RETRY: Duration = Duration::from_secs(60);
/// Releases the UI lists.
const MAX_LISTED: usize = 30;
/// No byte for this long ends a download attempt.
const STALL: Duration = Duration::from_secs(60);
const MAX_DOCUMENT: u64 = 4 * 1024 * 1024;
/// Free space to leave after an update: the wallet and bitcoind share the disk.
const KEEP_FREE: u64 = 1024 * 1024 * 1024;

/// Where releases are read from.
#[derive(Debug, Clone)]
pub struct Source {
    pub publisher: PublicKey,
    pub relays: Vec<String>,
    pub blossom: Vec<String>,
    /// Testing only: this image registry instead of the image's own.
    pub registry: Option<String>,
}

type Var<'a> = &'a dyn Fn(&str) -> Option<String>;

fn env_var(name: &str) -> Option<String> {
    std::env::var(name).ok().map(|v| v.trim().to_string()).filter(|v| !v.is_empty())
}

impl Source {
    /// Allod's own releases. The `ALLOD_RELEASE_*` stand-ins are for tests; they come from
    /// the container's settings, which only the platform can change, never from the data
    /// directory or from a release.
    pub fn from_env() -> Self {
        Self::from_vars(&env_var)
    }

    fn from_vars(var: Var<'_>) -> Self {
        let list = |name: &str, default: &[&str]| match var(name) {
            Some(v) => v.split(',').map(|s| s.trim().to_string()).collect(),
            None => default.iter().map(|s| s.to_string()).collect(),
        };
        let publisher = var("ALLOD_RELEASE_PUBLISHER").and_then(|k| PublicKey::parse(&k).ok());
        Source {
            publisher: publisher
                .unwrap_or_else(|| PublicKey::from_hex(ALLOD_PUBLISHER).expect("valid key")),
            relays: list("ALLOD_RELEASE_RELAYS", RELAYS),
            blossom: list("ALLOD_RELEASE_BLOSSOM", release::DEFAULT_BLOSSOM),
            registry: var("ALLOD_RELEASE_REGISTRY"),
        }
    }

    fn query(&self, version: Option<&str>) -> Query {
        Query {
            publisher: self.publisher,
            app: ALLOD_APP.into(),
            channel: "main".into(),
            version: version.map(String::from),
        }
    }
}

/// What the platform image says about itself, where Allod can install updates.
#[derive(Debug, Clone)]
pub struct Config {
    /// Where updates are kept; writable, on the data volume.
    pub dir: PathBuf,
    /// Version of the image this container was made from.
    pub image_version: String,
    /// Generation of the image's base (libraries, tools, launcher).
    pub runtime: u32,
    pub source: Source,
}

impl Config {
    /// `None` where updates come another way: no `ALLOD_SELF_UPDATE_RUNTIME`, or an image
    /// that is not a release (nightly and development builds have no order).
    pub fn from_env() -> Option<Self> {
        Self::from_vars(&env_var)
    }

    fn from_vars(var: Var<'_>) -> Option<Self> {
        let runtime = var("ALLOD_SELF_UPDATE_RUNTIME")?.parse().ok()?;
        let image_version = var("ALLOD_IMAGE_VERSION").or_else(|| var("ALLOD_BUILD_VERSION"))?;
        plain_version(&image_version)?;
        Some(Config {
            dir: var("ALLOD_SELF_UPDATE_DIR").unwrap_or_else(|| "/data/releases".into()).into(),
            image_version,
            runtime,
            source: Source::from_vars(var),
        })
    }

    fn next(&self) -> PathBuf {
        self.dir.join("next")
    }

    fn current(&self) -> PathBuf {
        self.dir.join("current")
    }

    fn last_error_file(&self) -> PathBuf {
        self.dir.join("last-error")
    }
}

/// `release.json`: which release a directory holds. Untrusted: read back through
/// [`release::from_events`].
#[derive(Serialize, Deserialize)]
struct Stored {
    version: String,
    events: Vec<Event>,
}

#[derive(Debug, Clone, Deserialize)]
struct Descriptor {
    #[serde(default, rename = "mediaType")]
    media_type: String,
    digest: String,
    #[serde(default)]
    size: u64,
}

/// A layer on disk.
#[derive(Debug, Clone)]
struct Layer {
    path: PathBuf,
    gzip: bool,
}

type Progress<'a> = &'a (dyn Fn(u64, u64) + Send + Sync);

fn io_err(path: &Path) -> impl Fn(io::Error) -> String + '_ {
    move |e| format!("{}: {e}", path.display())
}

/// The sha256 in a `sha256:<hex>` digest.
fn sha256_of(digest: &str) -> Result<&str, String> {
    digest
        .strip_prefix("sha256:")
        .filter(|h| h.len() == 64 && h.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')))
        .ok_or_else(|| format!("unsupported digest {digest:?}"))
}

/// `(registry, repository, digest)` of the manifest's image, which must be pinned by digest.
fn image_of(manifest: &str) -> Result<(String, String, String), String> {
    let image = manifest
        .lines()
        .find_map(|l| l.trim().strip_prefix("image:"))
        .map(|v| v.trim().trim_matches(['"', '\'']))
        .ok_or("the app manifest names no image")?;
    let (name, digest) =
        image.split_once('@').ok_or("the app manifest does not pin its image by digest")?;
    sha256_of(digest)?;
    let (registry, repo) =
        name.split_once('/').ok_or("the app manifest's image has no registry")?;
    // A tag next to the digest says nothing the digest does not.
    let repo = repo.split(':').next().unwrap_or(repo);
    let registry = match registry {
        "docker.io" => "registry-1.docker.io",
        other => other,
    };
    Ok((format!("https://{registry}"), repo.to_string(), digest.to_string()))
}

/// The image platform name of this machine.
fn architecture() -> &'static str {
    match std::env::consts::ARCH {
        "x86_64" => "amd64",
        "aarch64" => "arm64",
        other => other,
    }
}

fn hash_file(path: &Path) -> Result<String, String> {
    let mut file = fs::File::open(path).map_err(io_err(path))?;
    let mut hasher = Sha256::new();
    io::copy(&mut file, &mut hasher).map_err(io_err(path))?;
    Ok(hex::encode(hasher.finalize()))
}

/// Whether `path` is a plain file with this sha256.
async fn has_hash(path: &Path, sha256: &str) -> bool {
    let (path, sha256) = (path.to_path_buf(), sha256.to_string());
    tokio::task::spawn_blocking(move || {
        fs::symlink_metadata(&path).is_ok_and(|m| m.is_file())
            && hash_file(&path).is_ok_and(|h| h == sha256)
    })
    .await
    .unwrap_or(false)
}

/// An image registry, read anonymously. Everything it returns is checked by digest.
struct Registry<'a> {
    http: &'a reqwest::Client,
    base: String,
    repo: String,
    token: Option<String>,
}

impl Registry<'_> {
    async fn get(&mut self, kind: &str, digest: &str) -> Result<reqwest::Response, String> {
        let url = format!("{}/v2/{}/{kind}/{digest}", self.base, self.repo);
        for attempt in 0..2 {
            let mut req = self.http.get(&url).header(
                reqwest::header::ACCEPT,
                "application/vnd.oci.image.index.v1+json, \
                 application/vnd.docker.distribution.manifest.list.v2+json, \
                 application/vnd.oci.image.manifest.v1+json, \
                 application/vnd.docker.distribution.manifest.v2+json, */*",
            );
            if let Some(t) = &self.token {
                req = req.bearer_auth(t);
            }
            let resp = req.send().await.map_err(|e| e.to_string())?;
            if resp.status() == reqwest::StatusCode::UNAUTHORIZED && attempt == 0 {
                let challenge = resp
                    .headers()
                    .get(reqwest::header::WWW_AUTHENTICATE)
                    .and_then(|v| v.to_str().ok())
                    .unwrap_or_default()
                    .to_string();
                self.token = Some(self.anonymous_token(&challenge).await?);
                continue;
            }
            if !resp.status().is_success() {
                return Err(format!("{url}: HTTP {}", resp.status()));
            }
            return Ok(resp);
        }
        Err(format!("{url}: the registry refuses anonymous downloads"))
    }

    async fn anonymous_token(&self, challenge: &str) -> Result<String, String> {
        let field = |name: &str| {
            let rest = challenge.split_once(&format!("{name}=\""))?.1;
            rest.split_once('"').map(|(v, _)| v.to_string())
        };
        let realm = field("realm")
            .filter(|r| r.starts_with("https://"))
            .ok_or("the registry asks for an unknown sign-in")?;
        let mut query = vec![("scope", format!("repository:{}:pull", self.repo))];
        query.extend(field("service").map(|s| ("service", s)));
        let resp = self.http.get(&realm).query(&query).send().await.map_err(|e| e.to_string())?;
        let body: Value = resp.json().await.map_err(|e| e.to_string())?;
        body["token"]
            .as_str()
            .or_else(|| body["access_token"].as_str())
            .map(String::from)
            .ok_or_else(|| "the registry gave no download token".into())
    }

    /// Downloads a blob or manifest to `dest` unless it is there already.
    async fn fetch(
        &mut self,
        kind: &str,
        digest: &str,
        max: u64,
        dest: &Path,
        progress: &(dyn Fn(u64) + Send + Sync),
    ) -> Result<(), String> {
        let sha256 = sha256_of(digest)?;
        let mut last = String::new();
        for attempt in 0..3u32 {
            if attempt > 0 {
                tokio::time::sleep(Duration::from_secs(2u64.pow(attempt))).await;
            }
            match self.fetch_once(kind, digest, max, dest, progress).await {
                Ok(hash) if hash == sha256 => return Ok(()),
                Ok(hash) => last = format!("wrong content (sha256 {hash})"),
                Err(e) => last = e,
            }
            let _ = fs::remove_file(dest);
        }
        Err(format!("cannot download {digest}: {last}"))
    }

    async fn fetch_once(
        &mut self,
        kind: &str,
        digest: &str,
        max: u64,
        dest: &Path,
        progress: &(dyn Fn(u64) + Send + Sync),
    ) -> Result<String, String> {
        use tokio::io::AsyncWriteExt;
        let mut resp = self.get(kind, digest).await?;
        // Never write through something planted at the destination.
        let _ = fs::remove_file(dest);
        let mut file = tokio::fs::File::create(dest).await.map_err(io_err(dest))?;
        let mut hasher = Sha256::new();
        let mut len = 0u64;
        loop {
            let chunk = tokio::time::timeout(STALL, resp.chunk())
                .await
                .map_err(|_| "the download stalled".to_string())?
                .map_err(|e| e.to_string())?;
            let Some(chunk) = chunk else { break };
            len += chunk.len() as u64;
            if len > max {
                return Err("larger than the signed size".into());
            }
            hasher.update(&chunk);
            file.write_all(&chunk).await.map_err(io_err(dest))?;
            progress(len);
        }
        file.flush().await.map_err(io_err(dest))?;
        Ok(hex::encode(hasher.finalize()))
    }
}

/// Checks `dir` (a `next/` or `current/`) from the signature down to the layers,
/// downloading what is missing or damaged. Returns the version and its layers, lowest first.
async fn complete(
    cfg: &Config,
    dir: &Path,
    progress: Progress<'_>,
) -> Result<(String, Vec<Layer>), String> {
    let stored = dir.join("release.json");
    let bytes = fs::read(&stored).map_err(io_err(&stored))?;
    let stored: Stored =
        serde_json::from_slice(&bytes).map_err(|e| format!("release.json: {e}"))?;
    let rel = release::from_events(&stored.events, &cfg.source.query(Some(&stored.version)))?;
    plain_version(&rel.version).ok_or("not a release version")?;

    let http = reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(15))
        .read_timeout(STALL)
        .user_agent(concat!("allod-release/", env!("CARGO_PKG_VERSION")))
        .build()
        .map_err(|e| e.to_string())?;

    let asset = rel
        .assets
        .iter()
        .find(|a| a.filename == MANIFEST)
        .ok_or_else(|| format!("release {} has no {MANIFEST}", rel.version))?;
    let manifest = dir.join(MANIFEST);
    if !has_hash(&manifest, &asset.sha256).await {
        let _ = fs::remove_file(&manifest);
        release::download(&http, asset, &cfg.source.blossom, dir).await?;
    }
    let text = fs::read_to_string(&manifest).map_err(io_err(&manifest))?;
    let (base, repo, digest) = image_of(&text)?;
    let base = cfg.source.registry.clone().unwrap_or(base);
    let mut registry = Registry { http: &http, base, repo, token: None };

    let blobs = dir.join("blobs");
    fs::create_dir_all(&blobs).map_err(io_err(&blobs))?;
    let blob = |digest: &str| sha256_of(digest).map(|h| blobs.join(h));
    let mut document = async |kind: &str, digest: &str| -> Result<Value, String> {
        let path = blob(digest)?;
        if !has_hash(&path, sha256_of(digest)?).await {
            registry.fetch(kind, digest, MAX_DOCUMENT, &path, &|_| {}).await?;
        }
        serde_json::from_slice(&fs::read(&path).map_err(io_err(&path))?)
            .map_err(|e| format!("{digest}: {e}"))
    };

    let mut image = document("manifests", &digest).await?;
    if let Some(list) = image["manifests"].as_array() {
        let arch = architecture();
        let own = list
            .iter()
            .find(|m| m["platform"]["architecture"] == arch && m["platform"]["os"] == "linux")
            .and_then(|m| m["digest"].as_str())
            .ok_or_else(|| format!("release {} has no image for {arch}", rel.version))?
            .to_string();
        image = document("manifests", &own).await?;
    }
    let config: Descriptor =
        serde_json::from_value(image["config"].clone()).map_err(|e| format!("image: {e}"))?;
    let config = document("blobs", &config.digest).await?;
    let needs =
        config["config"]["Labels"][LABEL_NEEDS].as_str().and_then(|v| v.parse::<u32>().ok());
    match needs {
        Some(n) if n <= cfg.runtime => {}
        Some(_) => {
            return Err(format!(
                "version {} needs a newer Allod package: update Allod in the app store of this \
                 machine instead",
                rel.version
            ))
        }
        None => {
            return Err(format!("version {} cannot be installed from here", rel.version));
        }
    }

    let layers: Vec<Descriptor> =
        serde_json::from_value(image["layers"].clone()).map_err(|e| format!("image: {e}"))?;
    let total: u64 = layers.iter().map(|l| l.size).sum();
    let mut done = 0;
    let mut out = Vec::new();
    for l in &layers {
        let gzip = match l.media_type.as_str() {
            t if t.ends_with("+gzip") || t.ends_with(".gzip") => true,
            t if t.ends_with(".tar") => false,
            t => return Err(format!("unsupported layer type {t}")),
        };
        let path = blob(&l.digest)?;
        if !has_hash(&path, sha256_of(&l.digest)?).await {
            registry
                .fetch("blobs", &l.digest, l.size, &path, &|n| progress(done + n, total))
                .await?;
        }
        done += l.size;
        progress(done, total);
        out.push(Layer { path, gzip });
    }
    Ok((rel.version, out))
}

/// Makes `root` hold exactly the [`KEPT`] files of the layers (lowest first). Files that are
/// right already are only read, so checking an update at every start writes nothing.
fn unpack(layers: &[Layer], root: &Path) -> Result<(), String> {
    real_dir(root)?;
    // From the top: the first layer to name a path decides it.
    let mut decided: HashMap<PathBuf, bool> = HashMap::new(); // path -> is a directory
    let mut removed: Vec<(PathBuf, bool)> = Vec::new(); // path, itself too (not only below)
    for layer in layers.iter().rev() {
        let mut removed_here = Vec::new();
        let file = fs::File::open(&layer.path).map_err(io_err(&layer.path))?;
        let reader: Box<dyn Read> = if layer.gzip {
            Box::new(flate2::read::MultiGzDecoder::new(io::BufReader::new(file)))
        } else {
            Box::new(io::BufReader::new(file))
        };
        let mut archive = tar::Archive::new(reader);
        for entry in archive.entries().map_err(|e| format!("layer: {e}"))? {
            let mut entry = entry.map_err(|e| format!("layer: {e}"))?;
            let raw = entry.path().map_err(|e| format!("layer: {e}"))?.into_owned();
            let Some(path) = kept_path(&raw)? else { continue };
            let name = path.file_name().and_then(|n| n.to_str()).unwrap_or_default().to_string();
            let parent = path.parent().unwrap_or(Path::new("")).to_path_buf();
            if name == ".wh..wh..opq" {
                removed_here.push((parent, false));
                continue;
            }
            if let Some(gone) = name.strip_prefix(".wh.") {
                removed_here.push((parent.join(gone), true));
                continue;
            }
            let hidden =
                removed.iter().any(|(p, itself)| path.starts_with(p) && (*itself || path != *p))
                    || path.ancestors().skip(1).any(|a| decided.get(a) == Some(&false));
            if hidden || decided.contains_key(&path) {
                continue;
            }
            for dir in parent.ancestors().collect::<Vec<_>>().into_iter().rev() {
                real_dir(&root.join(dir))?;
                decided.insert(dir.to_path_buf(), true);
            }
            let dest = root.join(&path);
            let kind = entry.header().entry_type();
            decided.insert(path, kind.is_dir());
            if kind.is_dir() {
                real_dir(&dest)?;
            } else if kind.is_file() {
                let executable = entry.header().mode().unwrap_or(0) & 0o111 != 0;
                write_file(&mut entry, &dest, executable)?;
            } else if kind.is_symlink() {
                let target = entry
                    .link_name()
                    .ok()
                    .flatten()
                    .ok_or_else(|| format!("{}: link without a target", dest.display()))?;
                if fs::read_link(&dest).ok().as_deref() != Some(&*target) {
                    remove(&dest)?;
                    symlink(&target, &dest).map_err(io_err(&dest))?;
                }
            } else {
                return Err(format!("{}: unsupported kind of file", dest.display()));
            }
        }
        removed.extend(removed_here);
    }
    prune(root, Path::new(""), &decided)
}

/// The entry's path when it belongs to [`KEPT`] or leads there.
fn kept_path(raw: &Path) -> Result<Option<PathBuf>, String> {
    let mut path = PathBuf::new();
    for c in raw.components() {
        match c {
            Component::Normal(n) => path.push(n),
            Component::CurDir | Component::RootDir => {}
            _ => return Err(format!("layer: refusing path {}", raw.display())),
        }
    }
    Ok(KEPT.iter().any(|k| path.starts_with(k)).then_some(path))
}

fn remove(path: &Path) -> Result<(), String> {
    match fs::symlink_metadata(path) {
        Ok(m) if m.is_dir() => fs::remove_dir_all(path).map_err(io_err(path)),
        Ok(_) => fs::remove_file(path).map_err(io_err(path)),
        Err(_) => Ok(()),
    }
}

/// A directory, not a link to one.
fn real_dir(path: &Path) -> Result<(), String> {
    if !fs::symlink_metadata(path).is_ok_and(|m| m.is_dir()) {
        remove(path)?;
        fs::create_dir_all(path).map_err(io_err(path))?;
    }
    set_mode(path, 0o755)
}

fn set_mode(path: &Path, mode: u32) -> Result<(), String> {
    let now = fs::metadata(path).map_err(io_err(path))?.permissions().mode() & 0o7777;
    if now != mode {
        fs::set_permissions(path, fs::Permissions::from_mode(mode)).map_err(io_err(path))?;
    }
    Ok(())
}

/// Fills `buf` as far as the reader goes.
fn read_full(r: &mut impl Read, buf: &mut [u8]) -> io::Result<usize> {
    let mut n = 0;
    while n < buf.len() {
        match r.read(&mut buf[n..]) {
            Ok(0) => break,
            Ok(k) => n += k,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
    Ok(n)
}

/// `dest` gets the content of `from`, and is left alone when it has it already.
fn write_file(from: &mut impl Read, dest: &Path, executable: bool) -> Result<(), String> {
    let err = io_err(dest);
    let mode = if executable { 0o755 } else { 0o644 };
    let existing = fs::symlink_metadata(dest).is_ok_and(|m| m.is_file());
    let mut same = 0u64; // bytes of `dest` that were right
    let mut rest = Vec::new(); // read from `from` but not in `dest`
    if existing {
        let mut old = fs::File::open(dest).map_err(&err)?;
        let (mut a, mut b) = (vec![0; 64 * 1024], vec![0; 64 * 1024]);
        loop {
            let n = read_full(from, &mut a).map_err(&err)?;
            let m = read_full(&mut old, &mut b).map_err(&err)?;
            if a[..n] != b[..m] {
                rest = a[..n].to_vec();
                break;
            }
            if n == 0 {
                return set_mode(dest, mode);
            }
            same += n as u64;
        }
    }
    let name = dest.file_name().and_then(|n| n.to_str()).unwrap_or("file");
    let tmp = dest.with_file_name(format!(".{name}.new"));
    remove(&tmp)?;
    let mut out = fs::File::create(&tmp).map_err(&err)?;
    if same > 0 {
        io::copy(&mut fs::File::open(dest).map_err(&err)?.take(same), &mut out).map_err(&err)?;
    }
    out.write_all(&rest).map_err(&err)?;
    io::copy(from, &mut out).map_err(&err)?;
    drop(out);
    set_mode(&tmp, mode)?;
    if fs::symlink_metadata(dest).is_ok_and(|m| m.is_dir()) {
        remove(dest)?;
    }
    fs::rename(&tmp, dest).map_err(&err)
}

/// Removes everything no layer names.
fn prune(root: &Path, dir: &Path, keep: &HashMap<PathBuf, bool>) -> Result<(), String> {
    let full = root.join(dir);
    for entry in fs::read_dir(&full).map_err(io_err(&full))? {
        let entry = entry.map_err(io_err(&full))?;
        let path = dir.join(entry.file_name());
        match keep.get(&path) {
            Some(true) => prune(root, &path, keep)?,
            Some(false) => {}
            None => remove(&root.join(&path))?,
        }
    }
    Ok(())
}

async fn unpack_async(layers: Vec<Layer>, root: PathBuf) -> Result<(), String> {
    tokio::task::spawn_blocking(move || unpack(&layers, &root)).await.map_err(|e| e.to_string())?
}

/// Whether the platform image's libraries can load the new programs. Asks the dynamic
/// loader only; the programs do not run.
async fn check_programs(root: &Path) -> Result<(), String> {
    if !root.join(RUN_SCRIPT).is_file() {
        return Err("the release has no start script".into());
    }
    for name in PROGRAMS {
        let program = root.join("usr/local/bin").join(name);
        let out = tokio::process::Command::new(&program)
            .env("LD_TRACE_LOADED_OBJECTS", "1")
            .stdin(std::process::Stdio::null())
            .output()
            .await
            .map_err(|e| format!("{name} does not start on this machine: {e}"))?;
        let said = [out.stdout, out.stderr].concat();
        let said = String::from_utf8_lossy(&said);
        if !out.status.success() || said.contains("not found") {
            tracing::warn!(program = name, output = %said, "update: program does not load");
            return Err(format!("{name} does not start on this machine's version of the package"));
        }
    }
    Ok(())
}

/// Free bytes on the disk of `dir`; `None` when unknown.
async fn free_space(dir: &Path) -> Option<u64> {
    let out =
        tokio::process::Command::new("df").args(["-Pk", "--"]).arg(dir).output().await.ok()?;
    let text = String::from_utf8(out.stdout).ok()?;
    let kib: u64 = text.lines().nth(1)?.split_whitespace().nth(3)?.parse().ok()?;
    Some(kib * 1024)
}

/// An update to run instead of the image's own programs.
#[derive(Debug)]
pub struct Launch {
    pub version: String,
    pub root: PathBuf,
}

/// Called by the image's launcher before every start: moves a finished download into place,
/// checks the update again and returns it, or `None` to run the image's own version.
pub async fn prepare(cfg: &Config) -> Option<Launch> {
    match prepare_inner(cfg).await {
        Ok(launch) => {
            if launch.is_some() {
                let _ = fs::remove_file(cfg.last_error_file());
            }
            launch
        }
        Err(e) => {
            tracing::error!(error = %e, "update not used, starting version {}", cfg.image_version);
            let _ = fs::write(cfg.last_error_file(), &e);
            None
        }
    }
}

async fn prepare_inner(cfg: &Config) -> Result<Option<Launch>, String> {
    let (next, current) = (cfg.next(), cfg.current());
    if next.join("ready").is_file() {
        remove(&current)?;
        fs::rename(&next, &current).map_err(io_err(&next))?;
        remove(&current.join("ready"))?;
    }
    if !current.exists() {
        return Ok(None);
    }
    let (version, layers) = complete(cfg, &current, &|_, _| {}).await?;
    if plain_version(&version) <= plain_version(&cfg.image_version) {
        // The platform caught up: its image wins again.
        tracing::info!(%version, image = %cfg.image_version, "removing the downloaded version");
        remove(&current)?;
        return Ok(None);
    }
    let root = current.join("root");
    unpack_async(layers, root.clone()).await?;
    if !root.join(RUN_SCRIPT).is_file() {
        return Err("the release has no start script".into());
    }
    Ok(Some(Launch { version, root }))
}

fn env_file(path: &Path) -> HashMap<String, String> {
    let text = fs::read_to_string(path).unwrap_or_default();
    text.lines()
        .filter_map(|l| l.split_once('='))
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect()
}

/// Environment changes for starting `launch`: `Some` sets, `None` removes. The defaults of
/// the image become those of the release; what the platform set itself stays.
pub fn environment(
    cfg: &Config,
    launch: &Launch,
    image_root: &Path,
    now: &HashMap<String, String>,
) -> Vec<(String, Option<String>)> {
    let old = env_file(&image_root.join(ENV_FILE));
    let new = env_file(&launch.root.join(ENV_FILE));
    let fixed = |k: &str| {
        k == "PATH" || k.starts_with("ALLOD_SELF_UPDATE_") || k.starts_with("ALLOD_RELEASE_")
    };
    let is_default = |k: &str| now.get(k).is_none_or(|v| old.get(k) == Some(v));
    let mut out: Vec<(String, Option<String>)> = Vec::new();
    for (k, v) in new.iter().filter(|(k, _)| !fixed(k) && is_default(k)) {
        out.push((k.clone(), Some(v.clone())));
    }
    for k in old.keys().filter(|k| !fixed(k) && !new.contains_key(*k)) {
        if now.contains_key(k) && is_default(k) {
            out.push((k.clone(), None));
        }
    }
    let root = launch.root.display();
    let path = now.get("PATH").cloned().unwrap_or_else(|| "/usr/local/bin:/usr/bin:/bin".into());
    out.push(("PATH".into(), Some(format!("{root}/usr/local/bin:{path}"))));
    out.push(("ALLOD_ROOT".into(), Some(root.to_string())));
    out.push(("ALLOD_IMAGE_VERSION".into(), Some(cfg.image_version.clone())));
    out.push(("ALLOD_BUILD_VERSION".into(), Some(launch.version.clone())));
    out
}

/// How far an update asked for in the UI is.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Phase {
    Idle,
    Downloading {
        done: u64,
        total: u64,
    },
    Checking,
    /// The Docker updater's job, which says in words how far it is.
    Working {
        percent: u64,
        step: String,
    },
    Restarting,
    /// Stopped with nothing changed: the Lightning node would restart, and the request did
    /// not allow that.
    LightningRestart,
    Failed(String),
}

impl Phase {
    /// No update is running.
    fn over(&self) -> bool {
        matches!(self, Phase::Idle | Phase::LightningRestart | Phase::Failed(_))
    }
}

struct Found {
    at: Instant,
    releases: Result<Arc<Vec<Notes>>, String>,
}

/// Why an update did not start.
#[derive(Debug, thiserror::Error)]
pub enum StartError {
    #[error("Allod cannot update itself here")]
    Unsupported,
    #[error("an update is already running")]
    Busy,
    #[error("Lightning payments are in progress, and this update restarts the node")]
    InFlight,
    #[error("version {0} is not newer than the running one")]
    NotNewer(String),
    #[error("cannot ask the updater service: {0}")]
    Request(String),
}

/// How a newer release gets installed from the UI.
#[derive(Debug, Clone)]
pub enum Installer {
    /// Allod replaces its own programs (Archipelago).
    Programs(Config),
    /// The stack's updater service does (Docker Compose).
    Host(Host),
}

impl Installer {
    /// `None` where only the platform can.
    pub fn from_env() -> Option<Self> {
        Config::from_env()
            .map(Installer::Programs)
            .or_else(|| Host::from_env().map(Installer::Host))
    }

    fn available(&self) -> bool {
        match self {
            Installer::Programs(_) => true,
            Installer::Host(host) => host.available(),
        }
    }
}

/// The running Allod's side: reads the releases, and has one installed when asked.
pub struct Updates {
    installer: Option<Installer>,
    source: Source,
    /// The version running now.
    version: String,
    phase: StdMutex<Phase>,
    found: Mutex<Option<Found>>,
    restart: Notify,
}

impl Updates {
    pub fn new(installer: Option<Installer>, source: Source, version: String) -> Arc<Self> {
        Arc::new(Updates {
            installer,
            source,
            version,
            phase: StdMutex::new(Phase::Idle),
            found: Mutex::new(None),
            restart: Notify::new(),
        })
    }

    /// Resolves when Allod should exit with [`RESTART_EXIT`].
    pub async fn restart_requested(&self) {
        self.restart.notified().await;
    }

    /// How far an update is, and what went wrong with the last one if it is over.
    fn progress(&self) -> (Phase, Option<String>) {
        match &self.installer {
            Some(Installer::Host(host)) => match host.progress() {
                Some((version, phase)) if self.newer(&version) => (phase, None),
                Some((version, Phase::Failed(m))) if version == self.version => {
                    (Phase::Idle, Some(m))
                }
                _ => (Phase::Idle, None),
            },
            Some(Installer::Programs(cfg)) => (
                self.phase.lock().expect("phase lock").clone(),
                // Why the last start did not use a downloaded version.
                fs::read_to_string(cfg.last_error_file()).ok(),
            ),
            None => (Phase::Idle, None),
        }
    }

    fn set_phase(&self, p: Phase) {
        *self.phase.lock().expect("phase lock") = p;
    }

    /// Whether `version` is a release newer than the running one. Never for nightly and
    /// development builds, which have no order.
    fn newer(&self, version: &str) -> bool {
        match (plain_version(version), plain_version(&self.version)) {
            (Some(theirs), Some(ours)) => theirs > ours,
            _ => false,
        }
    }

    /// Every release, asked from the relays at most every few minutes.
    async fn releases(&self) -> Result<Arc<Vec<Notes>>, String> {
        let mut slot = self.found.lock().await;
        let stale = slot
            .as_ref()
            .is_none_or(|f| f.at.elapsed() > if f.releases.is_ok() { FRESH } else { RETRY });
        if stale {
            let releases =
                release::history(&self.source.query(None), &self.source.relays).await.map(Arc::new);
            if let Err(e) = &releases {
                tracing::warn!(error = %e, "reading Allod's releases");
            }
            *slot = Some(Found { at: Instant::now(), releases });
        }
        slot.as_ref().expect("filled above").releases.clone()
    }

    /// For `GET /api/update`. Asks the relays, except while an update runs.
    pub async fn status(&self) -> Value {
        let (phase, last_error) = self.progress();
        let (state, progress, message) = match &phase {
            Phase::Idle => ("idle", None, None),
            Phase::Downloading { done, total } => ("downloading", Some((*done, *total)), None),
            Phase::Checking => ("checking", None, None),
            Phase::Working { percent, step } => {
                ("working", Some((*percent, 100)), Some(step.clone()))
            }
            Phase::Restarting => ("restarting", None, None),
            Phase::LightningRestart => ("lightning_restart", None, None),
            Phase::Failed(m) => ("failed", None, Some(m.clone())),
        };
        let mut out = json!({
            "version": self.version,
            "can_install": self.installer.as_ref().is_some_and(Installer::available),
            // With Docker only a service that a release changes restarts; which ones the
            // updater finds out on the way.
            "lightning_restarts": match &self.installer {
                Some(Installer::Host(_)) => "if_changed",
                _ => "always",
            },
            "state": state,
            "message": message,
            "progress": progress.map(|(done, total)| json!({"done": done, "total": total})),
            "newer": null,
            "releases": [],
            "error": null,
            "last_error": last_error,
        });
        if phase.over() {
            match self.releases().await {
                Ok(list) => {
                    out["newer"] =
                        json!(list.first().map(|r| &r.version).filter(|v| self.newer(v)));
                    out["releases"] = json!(list.iter().take(MAX_LISTED).collect::<Vec<_>>());
                }
                Err(e) => out["error"] = json!(e),
            }
        }
        out
    }

    /// Has `version` installed in the background; Allod then restarts, or is replaced.
    /// Without `restart_lightning` it stops before the Lightning node would restart, at once
    /// where it always does.
    pub fn start(
        self: &Arc<Self>,
        version: &str,
        restart_lightning: bool,
    ) -> Result<(), StartError> {
        let installer =
            self.installer.as_ref().filter(|i| i.available()).ok_or(StartError::Unsupported)?;
        if !self.newer(version) {
            return Err(StartError::NotNewer(version.to_string()));
        }
        let cfg = match installer {
            Installer::Programs(_) if !restart_lightning => return Err(StartError::InFlight),
            Installer::Programs(cfg) => cfg.clone(),
            Installer::Host(host) => {
                let _one_at_a_time = self.phase.lock().expect("phase lock");
                if !self.progress().0.over() {
                    return Err(StartError::Busy);
                }
                return host.request(version, restart_lightning).map_err(StartError::Request);
            }
        };
        {
            let mut phase = self.phase.lock().expect("phase lock");
            if !phase.over() {
                return Err(StartError::Busy);
            }
            *phase = Phase::Downloading { done: 0, total: 0 };
        }
        let (this, version) = (self.clone(), version.to_string());
        tokio::spawn(async move {
            match this.install(&cfg, &version).await {
                Ok(()) => {
                    tracing::info!(%version, "update ready, restarting");
                    this.set_phase(Phase::Restarting);
                    // Lets the page see the state before the connection goes.
                    tokio::time::sleep(Duration::from_secs(2)).await;
                    this.restart.notify_one();
                }
                Err(e) => {
                    tracing::warn!(%version, error = %e, "update failed");
                    this.set_phase(Phase::Failed(format!("{e}. Nothing was changed.")));
                }
            }
        });
        Ok(())
    }

    /// Leaves the release in `next/`, complete, unpacked and marked `ready`.
    async fn install(&self, cfg: &Config, version: &str) -> Result<(), String> {
        let (release, _) =
            release::find(&self.source.query(Some(version)), &self.source.relays).await?;
        let next = cfg.next();
        remove(&next.join("ready"))?;
        // What an interrupted download of the same release left is used again.
        let same = fs::read(next.join("release.json"))
            .ok()
            .and_then(|b| serde_json::from_slice::<Stored>(&b).ok())
            .is_some_and(|s| s.version == version);
        if !same {
            remove(&next)?;
        }
        let blobs = next.join("blobs");
        fs::create_dir_all(&blobs).map_err(io_err(&blobs))?;
        // Layers that did not change (checked like the downloaded ones).
        if let Ok(old) = fs::read_dir(cfg.current().join("blobs")) {
            for e in old.flatten() {
                let _ = fs::hard_link(e.path(), blobs.join(e.file_name()));
            }
        }
        let stored = Stored { version: release.version, events: release.events };
        let file = next.join("release.json");
        remove(&file)?;
        fs::write(&file, serde_json::to_vec(&stored).map_err(|e| e.to_string())?)
            .map_err(io_err(&file))?;

        if free_space(&next).await.is_some_and(|free| free < KEEP_FREE) {
            return Err("not enough free disk space for an update (1 GB)".into());
        }
        let (_, layers) = complete(cfg, &next, &|done, total| {
            self.set_phase(Phase::Downloading { done, total });
        })
        .await?;
        self.set_phase(Phase::Checking);
        let wanted: HashSet<_> = layers.iter().map(|l| l.path.clone()).collect();
        let root = next.join("root");
        unpack_async(layers, root.clone()).await?;
        check_programs(&root).await?;
        // Layers of an older release that were linked above but are not in this one.
        for e in fs::read_dir(&blobs).map_err(io_err(&blobs))?.flatten() {
            let large = e.metadata().is_ok_and(|m| m.len() > MAX_DOCUMENT);
            if large && !wanted.contains(&e.path()) {
                let _ = fs::remove_file(e.path());
            }
        }
        let ready = next.join("ready");
        fs::write(&ready, b"").map_err(io_err(&ready))
    }
}

mod host;
pub use host::Host;

#[cfg(test)]
mod tests;
