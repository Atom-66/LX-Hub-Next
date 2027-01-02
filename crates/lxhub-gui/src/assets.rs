//! Universal device asset manager: licensed photo packs fetched from the
//! configured public asset mirror or imported from a local G HUB installation
//! into a per-user cache, plus runtime enrichment of device visuals.
//!
//! Logitech G HUB device render packs are NOT redistributed with LX-Hub-Next:
//! syncing downloads only the files needed for the matched models into
//! `$XDG_DATA_HOME/lxhub/assets` (subject to Logitech's terms), validates
//! hashes/dimensions/formats, and the webview reads them back through the
//! `lxasset://` protocol so the app keeps working offline afterwards.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use lxhub_devices::{
    ButtonDef, ButtonSpotDef, DeviceDescriptor, DeviceRegistry, SpotSide, Visual, VisualStatus,
    VisualZoneDef, VisualZoneKind,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

const DEFAULT_INDEX_URL: &str = "https://assets.openlogi.org/index.json";
const USER_AGENT: &str = "LX-Hub-Next asset manager (https://lxhub.atomcode.pl)";
const MAX_IMAGE_BYTES: u64 = 32 * 1024 * 1024;
const MAX_JSON_BYTES: u64 = 8 * 1024 * 1024;
const LIGHTING_LAYOUTS: &str = include_str!("../assets/lighting-layouts.json");

/// Provenance notice stored next to every cached pack.
pub const CACHE_NOTICE: &str = "Device render and metadata fetched/imported at the user's request into a local cache. Not part of LX-Hub-Next sources or release artifacts; Logitech G HUB device assets remain subject to Logitech's own terms.";

pub fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

pub fn cache_root() -> PathBuf {
    if let Ok(explicit) = std::env::var("LXHUB_ASSET_CACHE")
        && !explicit.trim().is_empty()
    {
        return PathBuf::from(explicit);
    }
    if let Ok(xdg) = std::env::var("XDG_DATA_HOME")
        && !xdg.trim().is_empty()
    {
        return PathBuf::from(xdg).join("lxhub").join("assets");
    }
    if let Ok(home) = std::env::var("HOME") {
        return PathBuf::from(home).join(".local/share/lxhub/assets");
    }
    PathBuf::from("lxhub-assets")
}

fn index_url() -> String {
    std::env::var("LXHUB_ASSET_INDEX_URL")
        .ok()
        .filter(|v| !v.trim().is_empty())
        .unwrap_or_else(|| DEFAULT_INDEX_URL.to_string())
}

// ---------------------------------------------------------------------------
// Minimal image header parsing (PNG / WebP / JPEG)
// ---------------------------------------------------------------------------

pub fn image_dimensions(bytes: &[u8]) -> Option<(u32, u32, &'static str)> {
    if bytes.len() >= 24 && &bytes[..8] == b"\x89PNG\r\n\x1a\n" && &bytes[12..16] == b"IHDR" {
        let w = u32::from_be_bytes(bytes[16..20].try_into().ok()?);
        let h = u32::from_be_bytes(bytes[20..24].try_into().ok()?);
        return Some((w, h, "png"));
    }
    if bytes.len() >= 16 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        match &bytes[12..16] {
            b"VP8X" if bytes.len() >= 30 => {
                let w = 1 + u32::from_le_bytes([bytes[24], bytes[25], bytes[26], 0]);
                let h = 1 + u32::from_le_bytes([bytes[27], bytes[28], bytes[29], 0]);
                return Some((w, h, "webp"));
            }
            b"VP8L" if bytes.len() >= 25 => {
                let b = u32::from_le_bytes(bytes[21..25].try_into().ok()?);
                return Some(((b & 0x3FFF) + 1, ((b >> 14) & 0x3FFF) + 1, "webp"));
            }
            b"VP8 " if bytes.len() >= 30 => {
                let w = u16::from_le_bytes([bytes[26], bytes[27]]) as u32 & 0x3FFF;
                let h = u16::from_le_bytes([bytes[28], bytes[29]]) as u32 & 0x3FFF;
                return Some((w, h, "webp"));
            }
            _ => {}
        }
    }
    if bytes.len() > 4 && bytes[0] == 0xFF && bytes[1] == 0xD8 {
        let mut i = 2usize;
        while i + 9 < bytes.len() {
            if bytes[i] != 0xFF {
                i += 1;
                continue;
            }
            let marker = bytes[i + 1];
            if marker == 0xD8 || marker == 0x01 || (0xD0..=0xD9).contains(&marker) {
                i += 2;
                continue;
            }
            let len = u16::from_be_bytes([bytes[i + 2], bytes[i + 3]]) as usize;
            if len < 2 || i + 2 + len > bytes.len() {
                break;
            }
            if matches!(
                marker,
                0xC0 | 0xC1
                    | 0xC2
                    | 0xC3
                    | 0xC5
                    | 0xC6
                    | 0xC7
                    | 0xC9
                    | 0xCA
                    | 0xCB
                    | 0xCD
                    | 0xCE
                    | 0xCF
            ) {
                let h = u16::from_be_bytes([bytes[i + 5], bytes[i + 6]]) as u32;
                let w = u16::from_be_bytes([bytes[i + 7], bytes[i + 8]]) as u32;
                return Some((w, h, "jpeg"));
            }
            i += 2 + len;
        }
    }
    None
}

fn ext_for(kind: &str) -> &'static str {
    match kind {
        "png" => "png",
        "webp" => "webp",
        "jpeg" => "jpg",
        _ => "bin",
    }
}

fn find_cached_image(dir: &Path, stems: &[&str]) -> Option<(PathBuf, String)> {
    for stem in stems {
        for ext in ["png", "webp", "jpg", "jpeg"] {
            let p = dir.join(format!("{stem}.{ext}"));
            if p.is_file() {
                return Some((p, ext.to_string()));
            }
        }
    }
    None
}

// ---------------------------------------------------------------------------
// HTTP helpers (async via Tauri's runtime, used from CLI and commands)
// ---------------------------------------------------------------------------

fn http_client(timeout: Duration) -> Result<reqwest::Client, String> {
    reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(10))
        .timeout(timeout)
        .user_agent(USER_AGENT)
        .build()
        .map_err(|e| format!("http client: {e}"))
}

async fn http_bytes(url: &str, limit: u64, timeout: Duration) -> Result<Vec<u8>, String> {
    let client = http_client(timeout)?;
    let resp = client
        .get(url)
        .send()
        .await
        .map_err(|e| format!("GET {url}: {e}"))?;
    if !resp.status().is_success() {
        return Err(format!("GET {url}: HTTP {}", resp.status()));
    }
    if let Some(len) = resp.content_length()
        && len > limit
    {
        return Err(format!("GET {url}: response too large ({len} bytes)"));
    }
    let bytes = resp
        .bytes()
        .await
        .map_err(|e| format!("GET {url}: body: {e}"))?;
    if bytes.len() as u64 > limit {
        return Err(format!("GET {url}: body too large ({} bytes)", bytes.len()));
    }
    Ok(bytes.to_vec())
}

fn fetch_bytes(url: &str, limit: u64) -> Result<Vec<u8>, String> {
    tauri::async_runtime::block_on(http_bytes(url, limit, Duration::from_secs(120)))
}

// ---------------------------------------------------------------------------
// Mirror index
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct IndexFile {
    pub name: String,
    #[serde(default)]
    pub sha256: Option<String>,
    pub bytes: u64,
}

#[derive(Debug, Clone, Deserialize)]
struct RawIndexEntry {
    #[serde(rename = "asset_path")]
    asset_path: String,
    #[serde(rename = "displayName", default)]
    display_name: String,
    #[serde(rename = "modelIds", default)]
    model_ids: Vec<String>,
    #[serde(default)]
    files: Vec<IndexFile>,
}

#[derive(Debug, Clone, Deserialize)]
struct RawIndex {
    #[serde(default)]
    generated_from: String,
    #[serde(default)]
    devices: HashMap<String, RawIndexEntry>,
}

fn load_index(refresh: bool) -> Result<(RawIndex, String, bool), String> {
    let root = cache_root();
    fs::create_dir_all(&root).map_err(|e| format!("create {}: {e}", root.display()))?;
    let cached = root.join("index.json");
    let url = index_url();
    if refresh || !cached.is_file() {
        let bytes = fetch_bytes(&url, MAX_JSON_BYTES)?;
        let parsed: RawIndex = serde_json::from_slice(&bytes)
            .map_err(|e| format!("invalid asset index from {url}: {e}"))?;
        let tmp = root.join("index.json.tmp");
        fs::write(&tmp, &bytes).map_err(|e| format!("write index: {e}"))?;
        fs::rename(&tmp, &cached).map_err(|e| format!("install index: {e}"))?;
        let meta = serde_json::json!({
            "source": url,
            "fetchedAt": now_secs(),
            "generatedFrom": parsed.generated_from,
        });
        let _ = fs::write(
            root.join("index-meta.json"),
            serde_json::to_vec_pretty(&meta).unwrap_or_default(),
        );
        Ok((parsed, url, true))
    } else {
        let bytes = fs::read(&cached).map_err(|e| format!("read cached index: {e}"))?;
        let parsed: RawIndex =
            serde_json::from_slice(&bytes).map_err(|e| format!("cached index invalid: {e}"))?;
        Ok((parsed, url, false))
    }
}

fn norm_alpha(s: &str) -> String {
    s.chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .flat_map(|c| c.to_lowercase())
        .collect()
}

fn norm_name(name: &str) -> String {
    let n = norm_alpha(name);
    n.strip_prefix("logitech").unwrap_or(&n).to_string()
}

fn hex_key(raw: &str) -> Option<String> {
    let t = raw.trim().to_ascii_lowercase();
    let t = t.strip_prefix("0x").unwrap_or(&t);
    if !t.is_empty() && t.chars().all(|c| c.is_ascii_hexdigit()) {
        Some(t.trim_start_matches('0').to_string())
    } else {
        None
    }
}

fn descriptor_pids(desc: &DeviceDescriptor) -> HashSet<String> {
    desc.usb_pids
        .iter()
        .chain(desc.wireless_pids.iter())
        .filter_map(|pid| hex_key(&format!("{pid:x}")))
        .collect()
}

fn score_entry(
    desc: &DeviceDescriptor,
    depot: &str,
    entry: &RawIndexEntry,
) -> (u32, Vec<&'static str>) {
    let mut score = 0u32;
    let mut why = Vec::new();
    let pids = descriptor_pids(desc);
    let mids: HashSet<String> = entry.model_ids.iter().filter_map(|m| hex_key(m)).collect();
    if !pids.is_disjoint(&mids) {
        score += 4;
        why.push("pid");
    }
    if norm_alpha(depot) == norm_alpha(&desc.id) {
        score += 6;
        why.push("slug");
    }
    let en = norm_name(&entry.display_name);
    let dn = norm_name(&desc.name);
    if !en.is_empty() && !dn.is_empty() {
        if en == dn {
            score += 3;
            why.push("name");
        } else {
            let a = en.strip_prefix('g').unwrap_or(&en);
            let b = dn.strip_prefix('g').unwrap_or(&dn);
            if a == b {
                score += 2;
                why.push("name-g");
            } else if a.starts_with(b) || b.starts_with(a) {
                score += 1;
                why.push("name-prefix");
            }
        }
    }
    (score, why)
}

/// Depots that package several hardware variants under one entry, or whose
/// HID++ PID is absent from the G HUB model list but whose product depot is
/// known exactly (verified against the depot manifest model ids).
fn forced_variant(desc_id: &str) -> Option<(&'static str, &'static str)> {
    match desc_id {
        "g502-proteus-spectrum" => Some(("g502_core", "g502_spectrum")),
        "g-pro-x-headset" => Some(("pro_headset", "pro_71_gaming_headset")),
        _ => None,
    }
}

fn match_descriptor<'a>(
    desc: &DeviceDescriptor,
    index: &'a RawIndex,
) -> Option<(&'a str, &'a RawIndexEntry, u32, Vec<&'static str>)> {
    if let Some((depot, _variant)) = forced_variant(&desc.id)
        && let Some(entry) = index.devices.get(depot)
    {
        return Some((depot, entry, 10, vec!["verified-variant"]));
    }
    let mut best: Option<(&str, &RawIndexEntry, u32, Vec<&'static str>)> = None;
    for (depot, entry) in &index.devices {
        let (score, why) = score_entry(desc, depot, entry);
        if score < 2 {
            continue;
        }
        // Ties: prefer the shorter depot name (base model over variants).
        let better = match &best {
            None => true,
            Some((bdepot, _, bscore, _)) => {
                score > *bscore || (score == *bscore && depot.len() < bdepot.len())
            }
        };
        if better {
            best = Some((depot, entry, score, why));
        }
    }
    best
}

// ---------------------------------------------------------------------------
// Manifest resolution / pack installation
// ---------------------------------------------------------------------------

fn fnv_sha256(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    hasher
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

fn pick_front_from_manifest(manifest: &serde_json::Value, depot: &str) -> Option<String> {
    let devices = manifest.get("devices")?.as_array()?;
    let mut fallback = None;
    for device in devices {
        let model_id = device.get("modelId").and_then(|v| v.as_str()).unwrap_or("");
        let resources = device.get("resources").and_then(|v| v.as_array());
        for res in resources.into_iter().flatten() {
            if res.get("key").and_then(|v| v.as_str()) == Some("device_image")
                && let Some(src) = res.get("src").and_then(|v| v.as_str())
            {
                if model_id == depot {
                    return Some(src.to_string());
                }
                if fallback.is_none() {
                    fallback = Some(src.to_string());
                }
            }
        }
    }
    fallback
}

fn pick_side_from_manifest(manifest: &serde_json::Value, depot: &str) -> Option<String> {
    let devices = manifest.get("devices")?.as_array()?;
    let mut fallback = None;
    for device in devices {
        let model_id = device.get("modelId").and_then(|v| v.as_str()).unwrap_or("");
        for res in device
            .get("resources")
            .and_then(|v| v.as_array())
            .into_iter()
            .flatten()
        {
            if matches!(
                res.get("key").and_then(|v| v.as_str()),
                Some("device_side" | "device_side_image")
            ) && let Some(src) = res.get("src").and_then(|v| v.as_str())
            {
                if model_id == depot {
                    return Some(src.to_string());
                }
                if fallback.is_none() {
                    fallback = Some(src.to_string());
                }
            }
        }
    }
    fallback
}

fn fallback_image_name(entry: &RawIndexEntry, side: bool) -> Option<String> {
    let mut names: Vec<&str> = entry.files.iter().map(|f| f.name.as_str()).collect();
    names.sort();
    for name in names {
        let n = name.to_ascii_lowercase();
        if !(n.ends_with(".png")
            || n.ends_with(".webp")
            || n.ends_with(".jpg")
            || n.ends_with(".jpeg"))
        {
            continue;
        }
        if n.contains('/') {
            continue;
        }
        let stem = n.rsplit('/').next().unwrap_or(&n);
        if side {
            if stem.starts_with("side") {
                return Some(name.to_string());
            }
        } else if stem == "front.png" || stem.starts_with("front") {
            return Some(name.to_string());
        }
    }
    None
}

fn metadata_name(entry: &RawIndexEntry) -> Option<String> {
    if entry.files.iter().any(|f| f.name == "metadata.json") {
        return Some("metadata.json".into());
    }
    let mut candidates: Vec<&str> = entry
        .files
        .iter()
        .map(|f| f.name.as_str())
        .filter(|n| {
            let l = n.to_ascii_lowercase();
            l.ends_with(".json") && (l.ends_with("metadata.json") || l.contains("metadata"))
        })
        .collect();
    candidates.sort_by_key(|n| {
        (
            usize::from(!n.to_ascii_lowercase().contains("metadata")),
            n.len(),
            *n,
        )
    });
    candidates.first().map(|s| (*s).to_string())
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Provenance {
    pub model_id: String,
    pub source: String,
    pub source_url: String,
    pub depot: String,
    pub display_name: String,
    pub model_ids: Vec<String>,
    #[serde(default)]
    pub matched_by: Vec<String>,
    #[serde(default)]
    pub front: Option<String>,
    #[serde(default)]
    pub side: Option<String>,
    #[serde(default)]
    pub files: Vec<CachedFile>,
    #[serde(default)]
    pub generated_from: String,
    #[serde(default)]
    pub fetched_at: u64,
    #[serde(default)]
    pub notice: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CachedFile {
    pub name: String,
    pub bytes: u64,
    pub sha256: String,
}

fn install_bytes(dir: &Path, rel: &str, bytes: &[u8]) -> Result<CachedFile, String> {
    let safe = rel.replace('\\', "/");
    if safe.contains("..") || safe.starts_with('/') {
        return Err(format!("unsafe asset path {rel}"));
    }
    let dest = dir.join(&safe);
    if let Some(parent) = dest.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("mkdir {}: {e}", parent.display()))?;
    }
    fs::write(&dest, bytes).map_err(|e| format!("write {}: {e}", dest.display()))?;
    Ok(CachedFile {
        name: safe,
        bytes: bytes.len() as u64,
        sha256: fnv_sha256(bytes),
    })
}

type FileFetcher<'a> = &'a dyn Fn(&str) -> Result<Vec<u8>, String>;

fn build_pack(
    desc: &DeviceDescriptor,
    depot: &str,
    variant: &str,
    entry: &RawIndexEntry,
    index_generated_from: &str,
    source: &str,
    source_url: &str,
    matched_by: Vec<&'static str>,
    get: FileFetcher<'_>,
) -> Result<Provenance, String> {
    let root = cache_root();
    let dir = root.join(&desc.id);
    let staging = root.join(format!(".staging-{}", desc.id));
    if staging.exists() {
        let _ = fs::remove_dir_all(&staging);
    }
    fs::create_dir_all(&staging).map_err(|e| format!("mkdir {}: {e}", staging.display()))?;
    let mut files = Vec::new();

    let has = |name: &str| entry.files.iter().any(|f| f.name == name);
    let mut manifest_bytes: Option<Vec<u8>> = None;
    if has("manifest.json") {
        let bytes = get("manifest.json")?;
        let _ = install_bytes(&staging, "manifest.json", &bytes);
        files.push(CachedFile {
            name: "manifest.json".into(),
            bytes: bytes.len() as u64,
            sha256: fnv_sha256(&bytes),
        });
        manifest_bytes = Some(bytes);
    }
    let manifest_json: Option<serde_json::Value> = manifest_bytes
        .as_deref()
        .and_then(|b| serde_json::from_slice(b).ok());

    // Metadata JSON: prefer the variant's manifest `image_metadata` resource.
    let manifest_meta = manifest_json.as_ref().and_then(|m| {
        m.get("devices")?.as_array()?.iter().find_map(|d| {
            (d.get("modelId").and_then(|v| v.as_str()) == Some(variant)).then(|| {
                d.get("resources")?.as_array()?.iter().find_map(|r| {
                    (r.get("key").and_then(|v| v.as_str()) == Some("image_metadata"))
                        .then(|| r.get("src").and_then(|v| v.as_str()).map(String::from))
                        .flatten()
                })
            })?
        })
    });
    let chosen_meta = manifest_meta
        .filter(|src| has(src))
        .or_else(|| metadata_name(entry));
    if let Some(meta_name) = chosen_meta {
        let bytes = get(&meta_name)?;
        let installed = install_bytes(&staging, "metadata.json", &bytes)?;
        files.push(installed);
    }

    // Front image
    let front_src = manifest_json
        .as_ref()
        .and_then(|m| pick_front_from_manifest(m, variant))
        .filter(|src| has(src))
        .or_else(|| fallback_image_name(entry, false))
        .ok_or_else(|| "entry has no device front image".to_string())?;
    let front_bytes = get(&front_src)?;
    let (fw, fh, fkind) = image_dimensions(&front_bytes)
        .ok_or_else(|| format!("front image {front_src} is not a valid PNG/WebP/JPEG"))?;
    if fw == 0 || fh == 0 || fw > 8192 || fh > 8192 {
        return Err(format!("front image dimensions out of range: {fw}x{fh}"));
    }
    let front_rel = format!("front.{}", ext_for(fkind));
    let front_file = install_bytes(&staging, &front_rel, &front_bytes)?;
    files.push(front_file);

    // Side image (optional)
    let mut side_rel: Option<String> = None;
    let side_src = manifest_json
        .as_ref()
        .and_then(|m| pick_side_from_manifest(m, variant))
        .filter(|src| has(src))
        .or_else(|| fallback_image_name(entry, true));
    if let Some(side_src) = side_src {
        if let Ok(side_bytes) = get(&side_src) {
            if let Some((sw, sh, skind)) = image_dimensions(&side_bytes)
                && sw > 0
                && sh > 0
                && sw <= 8192
                && sh <= 8192
            {
                let rel = format!("side.{}", ext_for(skind));
                let cf = install_bytes(&staging, &rel, &side_bytes)?;
                files.push(cf);
                side_rel = Some(rel);
            }
        }
    }

    // Optional light map (kept for future lighting metadata use).
    if has("light_map.json") {
        let bytes = get("light_map.json")?;
        let cf = install_bytes(&staging, "light_map.json", &bytes)?;
        files.push(cf);
    }

    let prov = Provenance {
        model_id: desc.id.clone(),
        source: source.to_string(),
        source_url: source_url.to_string(),
        depot: depot.to_string(),
        display_name: entry.display_name.clone(),
        model_ids: entry.model_ids.clone(),
        matched_by: matched_by.into_iter().map(String::from).collect(),
        front: Some(front_rel),
        side: side_rel,
        files,
        generated_from: index_generated_from.to_string(),
        fetched_at: now_secs(),
        notice: CACHE_NOTICE.to_string(),
    };
    let st = serde_json::to_vec_pretty(&prov).map_err(|e| e.to_string())?;
    fs::write(staging.join("provenance.json"), st).map_err(|e| e.to_string())?;

    // Swap staging into place.
    if dir.exists() {
        let old = root.join(format!(".old-{}", desc.id));
        let _ = fs::remove_dir_all(&old);
        fs::rename(&dir, &old).map_err(|e| format!("swap old pack: {e}"))?;
        if let Err(e) = fs::rename(&staging, &dir) {
            let _ = fs::rename(&old, &dir);
            return Err(format!("install pack: {e}"));
        }
        let _ = fs::remove_dir_all(&old);
    } else {
        fs::rename(&staging, &dir).map_err(|e| format!("install pack: {e}"))?;
    }
    Ok(prov)
}

// ---------------------------------------------------------------------------
// Sync / status / import summaries
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncDeviceResult {
    pub model_id: String,
    pub model_name: String,
    pub status: String,
    pub depot: Option<String>,
    pub display_name: Option<String>,
    pub matched_by: Vec<String>,
    pub front_sha256: Option<String>,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncSummary {
    pub cache_dir: String,
    pub index_source: String,
    pub index_refreshed: bool,
    pub offline: bool,
    pub matched: usize,
    pub downloaded: usize,
    pub failed: usize,
    pub devices: Vec<SyncDeviceResult>,
    pub error: Option<String>,
}

fn registry_descriptors() -> Result<Vec<DeviceDescriptor>, String> {
    let reg = DeviceRegistry::load_default().map_err(|e| format!("load descriptors: {e}"))?;
    Ok(reg.devices().to_vec())
}

fn pack_usable(dir: &Path) -> bool {
    if !dir.join("provenance.json").is_file() {
        return false;
    }
    let Some((front, _)) = find_cached_image(dir, &["front"]) else {
        return false;
    };
    let Ok(bytes) = fs::read(front) else {
        return false;
    };
    let Some((w, h, _)) = image_dimensions(&bytes) else {
        return false;
    };
    if w == 0 || h == 0 || w > 8192 || h > 8192 {
        return false;
    }
    let Ok(meta) = fs::read(dir.join("metadata.json")) else {
        return false;
    };
    let Ok(meta) = serde_json::from_slice::<serde_json::Value>(&meta) else {
        return false;
    };
    meta.get("images").and_then(|v| v.as_array()).is_some()
}

pub fn sync(models: Option<Vec<String>>, force: bool) -> SyncSummary {
    let root = cache_root();
    let mut summary = SyncSummary {
        cache_dir: root.display().to_string(),
        index_source: index_url(),
        index_refreshed: false,
        offline: false,
        matched: 0,
        downloaded: 0,
        failed: 0,
        devices: Vec::new(),
        error: None,
    };
    // `force = false` is the automatic/offline-friendly path: reuse the cached
    // index when present and only touch the network for missing packs/files.
    let refresh_index = force || !root.join("index.json").is_file();
    let (index, source, refreshed) = match load_index(refresh_index) {
        Ok(v) => v,
        Err(err) => {
            summary.offline = true;
            match load_index(false) {
                Ok((idx, src, _)) => {
                    let _ = err;
                    (idx, src, false)
                }
                Err(e2) => {
                    summary.error = Some(format!("{err}; cache: {e2}"));
                    return summary;
                }
            }
        }
    };
    summary.index_source = source.clone();
    summary.index_refreshed = refreshed;
    let descriptors = match registry_descriptors() {
        Ok(d) => d,
        Err(e) => {
            summary.error = Some(e);
            return summary;
        }
    };
    let wanted: Option<HashSet<String>> =
        models.map(|list| list.into_iter().map(|m| norm_alpha(&m)).collect());
    let base = source
        .trim_end_matches("index.json")
        .trim_end_matches('/')
        .to_string();

    for desc in descriptors {
        if let Some(w) = &wanted
            && !w.contains(&norm_alpha(&desc.id))
        {
            continue;
        }
        let Some((depot, entry, _score, why)) = match_descriptor(&desc, &index) else {
            continue;
        };
        let variant = forced_variant(&desc.id).map(|(_, v)| v).unwrap_or(depot);
        summary.matched += 1;
        let pack_dir = root.join(&desc.id);
        let cached_ok = pack_usable(&pack_dir);
        if cached_ok && !force {
            let front_sha = find_cached_image(&pack_dir, &["front"])
                .and_then(|(p, _)| fs::read(p).ok())
                .map(|b| fnv_sha256(&b));
            summary.downloaded += 1;
            summary.devices.push(SyncDeviceResult {
                model_id: desc.id.clone(),
                model_name: desc.name.clone(),
                status: "cached".into(),
                depot: Some(depot.to_string()),
                display_name: Some(entry.display_name.clone()),
                matched_by: why.into_iter().map(String::from).collect(),
                front_sha256: front_sha,
                error: None,
            });
            continue;
        }
        let asset_base = format!(
            "{}/{}",
            base.trim_end_matches('/'),
            entry.asset_path.trim_matches('/')
        );
        let getter = |name: &str| -> Result<Vec<u8>, String> {
            let meta = entry
                .files
                .iter()
                .find(|f| f.name == name)
                .ok_or_else(|| format!("file {name} missing from index entry"))?;
            let url = format!("{asset_base}/{name}");
            let limit = if name.ends_with(".json") {
                MAX_JSON_BYTES
            } else {
                MAX_IMAGE_BYTES
            };
            let bytes = fetch_bytes(&url, limit)?;
            if bytes.len() as u64 != meta.bytes {
                return Err(format!(
                    "{name}: size mismatch (expected {} bytes, got {})",
                    meta.bytes,
                    bytes.len()
                ));
            }
            if let Some(expected) = meta.sha256.as_deref() {
                let got = fnv_sha256(&bytes);
                if !got.eq_ignore_ascii_case(expected) {
                    return Err(format!("{name}: sha256 mismatch"));
                }
            }
            Ok(bytes)
        };
        let source_label = format!("Public asset mirror ({})", base);
        match build_pack(
            &desc,
            depot,
            variant,
            entry,
            &index.generated_from,
            &source_label,
            &asset_base,
            why,
            &getter,
        ) {
            Ok(_prov) => {
                let front_sha = pack_dir
                    .join(
                        find_cached_image(&pack_dir, &["front"])
                            .map(|(p, _)| p.file_name().unwrap().to_string_lossy().into_owned())
                            .unwrap_or_default(),
                    )
                    .is_file()
                    .then(|| {
                        find_cached_image(&pack_dir, &["front"])
                            .and_then(|(p, _)| fs::read(p).ok())
                            .map(|b| fnv_sha256(&b))
                    })
                    .flatten();
                summary.downloaded += 1;
                summary.devices.push(SyncDeviceResult {
                    model_id: desc.id.clone(),
                    model_name: desc.name.clone(),
                    status: "downloaded".into(),
                    depot: Some(depot.to_string()),
                    display_name: Some(entry.display_name.clone()),
                    matched_by: Vec::new(),
                    front_sha256: front_sha,
                    error: None,
                });
            }
            Err(err) => {
                summary.failed += 1;
                summary.devices.push(SyncDeviceResult {
                    model_id: desc.id.clone(),
                    model_name: desc.name.clone(),
                    status: "failed".into(),
                    depot: Some(depot.to_string()),
                    display_name: Some(entry.display_name.clone()),
                    matched_by: Vec::new(),
                    front_sha256: None,
                    error: Some(err),
                });
            }
        }
    }
    summary
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CachedPackView {
    pub model_id: String,
    pub source: String,
    pub depot: String,
    pub display_name: String,
    pub fetched_at: u64,
    pub front: Option<String>,
    pub side: Option<String>,
    pub front_width: Option<u32>,
    pub front_height: Option<u32>,
    pub notice: String,
}

pub fn status() -> Vec<CachedPackView> {
    let root = cache_root();
    let mut out = Vec::new();
    let Ok(read) = fs::read_dir(&root) else {
        return out;
    };
    for entry in read.flatten() {
        let dir = entry.path();
        if !dir.is_dir() {
            continue;
        }
        let name = dir
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .to_string();
        if name.starts_with('.') {
            continue;
        }
        let Ok(pbytes) = fs::read(dir.join("provenance.json")) else {
            continue;
        };
        let Ok(prov) = serde_json::from_slice::<Provenance>(&pbytes) else {
            continue;
        };
        let front = find_cached_image(&dir, &["front"]);
        let side = find_cached_image(&dir, &["side"]);
        let dims = front
            .as_ref()
            .and_then(|(p, _)| fs::read(p).ok())
            .and_then(|b| image_dimensions(&b))
            .map(|(w, h, _)| (w, h));
        out.push(CachedPackView {
            model_id: prov.model_id,
            source: prov.source,
            depot: prov.depot,
            display_name: prov.display_name,
            fetched_at: prov.fetched_at,
            front: front.map(|(_, e)| e),
            side: side.map(|(_, e)| e),
            front_width: dims.map(|d| d.0),
            front_height: dims.map(|d| d.1),
            notice: prov.notice,
        });
    }
    out.sort_by(|a, b| a.model_id.cmp(&b.model_id));
    out
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportSummary {
    pub root: String,
    pub imported: Vec<String>,
    pub skipped: Vec<String>,
    pub errors: Vec<String>,
}

fn walk(dir: &Path, depth: usize, out: &mut Vec<PathBuf>) {
    if depth > 5 {
        return;
    }
    let Ok(read) = fs::read_dir(dir) else {
        return;
    };
    for entry in read.flatten() {
        let p = entry.path();
        let name = entry.file_name().to_string_lossy().to_string();
        if name == "node_modules" || name == ".git" || name == "target" {
            continue;
        }
        if p.is_dir() {
            walk(&p, depth + 1, out);
        } else if p.is_file() {
            out.push(p);
        }
    }
}

/// Import a G HUB resource pack from a local folder: either an extracted
/// folder (manifest.json + metadata.json + front/side PNG files anywhere under
/// the folder) or unencrypted G HUB `.depot` packages (magic 0x20170110).
/// Encrypted capsules (0x20210506) are reported with a precise error because
/// reading them requires Logitech's G HUB capsule key exchange.
pub fn import_local(root_in: &str) -> ImportSummary {
    let path = PathBuf::from(root_in);
    let mut summary = ImportSummary {
        root: root_in.to_string(),
        imported: Vec::new(),
        skipped: Vec::new(),
        errors: Vec::new(),
    };
    if !path.exists() {
        summary
            .errors
            .push(format!("path does not exist: {root_in}"));
        return summary;
    }
    let descriptors = match registry_descriptors() {
        Ok(d) => d,
        Err(e) => {
            summary.errors.push(e);
            return summary;
        }
    };
    let mut files = Vec::new();
    if path.is_file() {
        files.push(path.clone());
    } else {
        walk(&path, 0, &mut files);
    }
    // Extracted folders: handle per directory once.
    let mut dirs_done: HashSet<PathBuf> = HashSet::new();
    for file in &files {
        let name = file
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .to_string();
        if name == "manifest.json" {
            let dir = file.parent().unwrap_or(file).to_path_buf();
            if dirs_done.insert(dir.clone()) {
                import_extracted_dir(&dir, &descriptors, &mut summary);
            }
        } else if name.to_ascii_lowercase().ends_with(".depot") {
            import_depot(file, &descriptors, &mut summary);
        }
    }
    if summary.imported.is_empty() && summary.errors.is_empty() {
        summary
            .errors
            .push("no G HUB extracted resource folders (manifest.json + metadata.json + PNG) or unencrypted .depot files found".into());
    }
    summary
}

fn find_descriptor_for_slug(
    descriptors: &[DeviceDescriptor],
    slug: &str,
) -> Option<DeviceDescriptor> {
    let norm = norm_alpha(slug);
    descriptors
        .iter()
        .find(|d| norm_alpha(&d.id) == norm)
        .or_else(|| {
            descriptors.iter().find(|d| {
                let dn = norm_name(&d.name);
                let sn = norm_alpha(slug);
                dn == sn || dn.strip_prefix('g') == Some(sn.as_str())
            })
        })
        .cloned()
}

fn resolve_image_path(dir: &Path, src: Option<String>) -> Option<PathBuf> {
    if let Some(s) = src {
        let direct = dir.join(&s);
        if direct.is_file() {
            return Some(direct);
        }
    }
    let mut candidates = Vec::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        let Ok(rd) = fs::read_dir(&d) else { continue };
        for e in rd.flatten() {
            let p = e.path();
            if p.is_dir() {
                stack.push(p);
            } else if p.is_file() {
                let n = p
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .to_ascii_lowercase();
                if n.ends_with(".png")
                    || n.ends_with(".webp")
                    || n.ends_with(".jpg")
                    || n.ends_with(".jpeg")
                {
                    candidates.push(p);
                }
            }
        }
    }
    candidates.sort();
    candidates
        .iter()
        .find(|p| {
            let n = p
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .to_ascii_lowercase();
            n.contains("front")
        })
        .cloned()
        .or_else(|| candidates.into_iter().next())
}

fn import_extracted_dir(dir: &Path, descriptors: &[DeviceDescriptor], summary: &mut ImportSummary) {
    let manifest_bytes = match fs::read(dir.join("manifest.json")) {
        Ok(b) => b,
        Err(e) => {
            summary
                .errors
                .push(format!("{}: read manifest: {e}", dir.display()));
            return;
        }
    };
    let manifest: serde_json::Value = match serde_json::from_slice(&manifest_bytes) {
        Ok(v) => v,
        Err(e) => {
            summary
                .errors
                .push(format!("{}: invalid manifest: {e}", dir.display()));
            return;
        }
    };
    let devices = manifest
        .get("devices")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();
    if devices.is_empty() {
        summary
            .skipped
            .push(format!("{}: manifest has no devices", dir.display()));
        return;
    }
    let first_model = devices[0]
        .get("modelId")
        .and_then(|v| v.as_str())
        .unwrap_or("");
    // Try each device modelId to find our descriptor.
    let mut desc = None;
    let mut depot = String::new();
    for dev in &devices {
        if let Some(mid) = dev.get("modelId").and_then(|v| v.as_str()) {
            if let Some(found) = find_descriptor_for_slug(descriptors, mid) {
                desc = Some(found);
                depot = mid.to_string();
                break;
            }
            if depot.is_empty() {
                depot = mid.to_string();
            }
        }
    }
    let Some(desc) = desc else {
        summary.skipped.push(format!(
            "{}: no matching LX-Hub-Next model for {}",
            dir.display(),
            first_model
        ));
        return;
    };
    let front_src = pick_front_from_manifest(&manifest, &depot);
    let side_src = pick_side_from_manifest(&manifest, &depot);
    let Some(front_path) = resolve_image_path(dir, front_src) else {
        summary
            .errors
            .push(format!("{}: front image not found", dir.display()));
        return;
    };
    let Ok(front_bytes) = fs::read(&front_path) else {
        summary
            .errors
            .push(format!("{}: cannot read front image", dir.display()));
        return;
    };
    let Some((fw, fh, fkind)) = image_dimensions(&front_bytes) else {
        summary
            .errors
            .push(format!("{}: front image invalid", dir.display()));
        return;
    };
    // Find metadata json anywhere in folder.
    let meta_candidates = [
        "metadata.json",
        "core_metadata.json",
        "spectrum_metadata.json",
    ];
    let meta_path = meta_candidates
        .iter()
        .map(|n| dir.join(n))
        .find(|p| p.is_file())
        .or_else(|| {
            let rd = fs::read_dir(dir).ok()?;
            rd.flatten().map(|e| e.path()).find(|p| {
                p.file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .ends_with("metadata.json")
            })
        });
    let Some(meta_path) = meta_path else {
        summary
            .errors
            .push(format!("{}: metadata.json missing", dir.display()));
        return;
    };
    let Ok(meta_bytes) = fs::read(&meta_path) else {
        summary
            .errors
            .push(format!("{}: cannot read metadata", dir.display()));
        return;
    };
    if serde_json::from_slice::<serde_json::Value>(&meta_bytes).is_err() {
        summary
            .errors
            .push(format!("{}: metadata.json invalid", dir.display()));
        return;
    }

    let root = cache_root();
    let staging = root.join(format!(".import-{}", desc.id));
    if staging.exists() {
        let _ = fs::remove_dir_all(&staging);
    }
    if fs::create_dir_all(&staging).is_err() {
        summary
            .errors
            .push("cannot create cache staging dir".into());
        return;
    }
    let mut files = Vec::new();
    let mut push = |rel: &str, bytes: &[u8]| -> Result<(), String> {
        let cf = install_bytes(&staging, rel, bytes)?;
        files.push(cf);
        Ok(())
    };
    let front_rel = format!("front.{}", ext_for(fkind));
    if let Err(e) = push(&front_rel, &front_bytes) {
        summary.errors.push(e);
        return;
    }
    let mut side_rel = None;
    if let Some(side_src) = resolve_image_path(dir, side_src) {
        if let Ok(sb) = fs::read(&side_src)
            && let Some((_, _, sk)) = image_dimensions(&sb)
        {
            let rel = format!("side.{}", ext_for(sk));
            let _ = push(&rel, &sb);
            side_rel = Some(rel);
        }
    }
    let _ = push("metadata.json", &meta_bytes);
    let _ = push("manifest.json", &manifest_bytes);
    let prov = Provenance {
        model_id: desc.id.clone(),
        source: "Local G HUB import".into(),
        source_url: format!("file://{}", dir.display()),
        depot: depot.clone(),
        display_name: desc.name.clone(),
        model_ids: vec![],
        matched_by: vec!["import".into()],
        front: Some(front_rel),
        side: side_rel,
        files,
        generated_from: String::new(),
        fetched_at: now_secs(),
        notice: CACHE_NOTICE.to_string(),
    };
    if fs::write(
        staging.join("provenance.json"),
        serde_json::to_vec_pretty(&prov).unwrap_or_default(),
    )
    .is_err()
    {
        summary.errors.push("cannot write provenance".into());
        return;
    }
    let dest = root.join(&desc.id);
    let _ = fs::remove_dir_all(&dest);
    if let Err(e) = fs::rename(&staging, &dest) {
        summary.errors.push(format!("install {}: {e}", desc.id));
        return;
    }
    // Validate by reading back.
    if check_pack(&dest).is_ok() {
        summary.imported.push(format!("{} ({fw}x{fh})", desc.id));
    } else {
        summary
            .errors
            .push(format!("{}: imported pack failed validation", desc.id));
    }
}

fn read_at(f: &mut fs::File, off: u64, len: usize) -> Result<Vec<u8>, String> {
    f.seek(SeekFrom::Start(off)).map_err(|e| e.to_string())?;
    let mut buf = vec![0u8; len];
    f.read_exact(&mut buf).map_err(|e| e.to_string())?;
    Ok(buf)
}

/// Parse an unencrypted G HUB depot (magic 0x20170110) and install the
/// requested device images. Capsules (0x20210506) need G HUB's key exchange.
fn import_depot(file: &Path, descriptors: &[DeviceDescriptor], summary: &mut ImportSummary) {
    let mut f = match fs::File::open(file) {
        Ok(f) => f,
        Err(e) => {
            summary
                .errors
                .push(format!("{}: open: {e}", file.display()));
            return;
        }
    };
    let mut head = [0u8; 8];
    if f.read_exact(&mut head).is_err() {
        summary
            .errors
            .push(format!("{}: truncated depot header", file.display()));
        return;
    }
    let magic = u32::from_le_bytes(head[0..4].try_into().unwrap());
    let header_len = u32::from_le_bytes(head[4..8].try_into().unwrap()) as usize;
    if magic == 0x20210506 {
        summary.errors.push(format!(
            "{}: encrypted G HUB capsule (0x20210506); use the online asset refresh or an extracted G HUB resource folder",
            file.display()
        ));
        return;
    }
    if magic != 0x20170110 || header_len == 0 || header_len > 4 * 1024 * 1024 {
        summary.errors.push(format!(
            "{}: not an unencrypted G HUB depot",
            file.display()
        ));
        return;
    }
    let header_bytes = match read_at(&mut f, 8, header_len) {
        Ok(b) => b,
        Err(e) => {
            summary
                .errors
                .push(format!("{}: header: {e}", file.display()));
            return;
        }
    };
    let header: serde_json::Value = match serde_json::from_slice(&header_bytes) {
        Ok(v) => v,
        Err(e) => {
            summary
                .errors
                .push(format!("{}: header JSON: {e}", file.display()));
            return;
        }
    };
    let entries = header
        .get("files")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();
    if entries.is_empty() {
        summary
            .errors
            .push(format!("{}: depot header has no files", file.display()));
        return;
    }
    // Walk file table: each file has u32 length then payload.
    let mut pos = 8u64 + header_len as u64;
    let mut table: Vec<(String, u64, u64, Option<String>)> = Vec::new();
    for entry in &entries {
        let name = entry
            .get("name")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        let sha = entry.get("sha").and_then(|v| v.as_str()).map(String::from);
        let mut lenbuf = [0u8; 4];
        if f.seek(SeekFrom::Start(pos)).is_err() || f.read_exact(&mut lenbuf).is_err() {
            break;
        }
        pos += 4;
        let mut size = u32::from_le_bytes(lenbuf) as u64;
        if size == 0xFFFF_FFFF {
            let mut lb = [0u8; 8];
            if f.seek(SeekFrom::Start(pos)).is_err() || f.read_exact(&mut lb).is_err() {
                break;
            }
            pos += 8;
            size = u64::from_le_bytes(lb);
        }
        table.push((name, pos, size, sha));
        pos = pos.saturating_add(size);
    }
    let find = |n: &str| table.iter().find(|(name, _, _, _)| name == n);
    let read_entry = |f: &mut fs::File, name: &str, max: u64| -> Result<Vec<u8>, String> {
        let (_, off, len, sha) = find(name)
            .cloned()
            .ok_or_else(|| format!("missing {name}"))?;
        if len > max {
            return Err(format!("{name}: too large ({len})"));
        }
        let bytes = read_at(f, off, len as usize)?;
        if let Some(expected) = sha {
            let got = fnv_sha256(&bytes);
            if !got.eq_ignore_ascii_case(&expected) {
                return Err(format!("{name}: sha mismatch"));
            }
        }
        Ok(bytes)
    };
    let manifest_bytes = match read_entry(&mut f, "manifest.json", MAX_JSON_BYTES) {
        Ok(b) => b,
        Err(e) => {
            summary.errors.push(format!("{}: {e}", file.display()));
            return;
        }
    };
    let manifest: serde_json::Value = match serde_json::from_slice(&manifest_bytes) {
        Ok(v) => v,
        Err(e) => {
            summary
                .errors
                .push(format!("{}: manifest: {e}", file.display()));
            return;
        }
    };
    let devices = manifest
        .get("devices")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();
    let mut desc_opt = None;
    let mut depot_slug = String::new();
    for dev in &devices {
        if let Some(mid) = dev.get("modelId").and_then(|v| v.as_str()) {
            if depot_slug.is_empty() {
                depot_slug = mid.to_string();
            }
            if let Some(found) = find_descriptor_for_slug(descriptors, mid) {
                desc_opt = Some(found);
                depot_slug = mid.to_string();
                break;
            }
        }
    }
    let Some(desc) = desc_opt else {
        summary
            .skipped
            .push(format!("{}: no matching LX-Hub-Next model", file.display()));
        return;
    };
    let front_src = pick_front_from_manifest(&manifest, &depot_slug);
    let side_src = pick_side_from_manifest(&manifest, &depot_slug);
    let meta_name = [
        "metadata.json",
        "core_metadata.json",
        "spectrum_metadata.json",
    ]
    .iter()
    .find(|n| find(n).is_some())
    .map(|s| s.to_string());
    let Some(front_name) = front_src else {
        summary
            .errors
            .push(format!("{}: front image not in manifest", file.display()));
        return;
    };
    let front_bytes = match read_entry(&mut f, &front_name, MAX_IMAGE_BYTES) {
        Ok(b) => b,
        Err(e) => {
            summary.errors.push(format!("{}: {e}", file.display()));
            return;
        }
    };
    let Some((fw, fh, fkind)) = image_dimensions(&front_bytes) else {
        summary
            .errors
            .push(format!("{}: invalid front image", file.display()));
        return;
    };
    let meta_bytes = meta_name.and_then(|n| read_entry(&mut f, &n, MAX_JSON_BYTES).ok());
    let side_bytes = side_src.and_then(|s| read_entry(&mut f, &s, MAX_IMAGE_BYTES).ok());

    let root = cache_root();
    let staging = root.join(format!(".import-{}", desc.id));
    let _ = fs::remove_dir_all(&staging);
    if fs::create_dir_all(&staging).is_err() {
        summary
            .errors
            .push("cannot create cache staging dir".into());
        return;
    }
    let mut files = Vec::new();
    let front_rel = format!("front.{}", ext_for(fkind));
    if let Ok(cf) = install_bytes(&staging, &front_rel, &front_bytes) {
        files.push(cf);
    }
    let mut side_rel = None;
    if let Some(sb) = side_bytes
        && let Some((_, _, sk)) = image_dimensions(&sb)
    {
        let rel = format!("side.{}", ext_for(sk));
        if let Ok(cf) = install_bytes(&staging, &rel, &sb) {
            files.push(cf);
            side_rel = Some(rel);
        }
    }
    if let Some(mb) = meta_bytes
        && let Ok(cf) = install_bytes(&staging, "metadata.json", &mb)
    {
        files.push(cf);
    }
    let _ = install_bytes(&staging, "manifest.json", &manifest_bytes);
    let prov = Provenance {
        model_id: desc.id.clone(),
        source: "Local G HUB depot import".into(),
        source_url: format!("file://{}", file.display()),
        depot: depot_slug,
        display_name: desc.name.clone(),
        model_ids: vec![],
        matched_by: vec!["depot".into()],
        front: Some(front_rel),
        side: side_rel,
        files,
        generated_from: String::new(),
        fetched_at: now_secs(),
        notice: CACHE_NOTICE.to_string(),
    };
    let _ = fs::write(
        staging.join("provenance.json"),
        serde_json::to_vec_pretty(&prov).unwrap_or_default(),
    );
    let dest = root.join(&desc.id);
    let _ = fs::remove_dir_all(&dest);
    if fs::rename(&staging, &dest).is_err() {
        summary.errors.push(format!("install {} failed", desc.id));
        return;
    }
    if check_pack(&dest).is_ok() {
        summary
            .imported
            .push(format!("{} ({fw}x{fh}, depot)", desc.id));
    } else {
        summary.errors.push(format!(
            "{}: imported depot pack failed validation",
            desc.id
        ));
    }
}

fn check_pack(dir: &Path) -> Result<(), String> {
    let prov: Provenance = serde_json::from_slice(
        &fs::read(dir.join("provenance.json")).map_err(|e| format!("provenance: {e}"))?,
    )
    .map_err(|e| format!("provenance JSON: {e}"))?;
    if prov.notice.is_empty() {
        return Err("provenance notice missing".into());
    }
    let (fp, _) = find_cached_image(dir, &["front"]).ok_or("front image missing")?;
    let bytes = fs::read(&fp).map_err(|e| e.to_string())?;
    let (w, h, _) = image_dimensions(&bytes).ok_or("front image invalid")?;
    if w == 0 || h == 0 || w > 8192 || h > 8192 {
        return Err("front image dimensions invalid".into());
    }
    let meta = fs::read(dir.join("metadata.json")).map_err(|e| format!("metadata: {e}"))?;
    serde_json::from_slice::<serde_json::Value>(&meta)
        .map_err(|e| format!("metadata JSON: {e}"))?;
    Ok(())
}

// ---------------------------------------------------------------------------
// Runtime visuals: cached pack + original lighting layouts
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Deserialize)]
struct LayoutZone {
    zone: u8,
    name: String,
    mask: String,
    #[serde(default)]
    kind: String,
}

fn lighting_layout(model_id: &str) -> Vec<VisualZoneDef> {
    let Ok(map) = serde_json::from_str::<HashMap<String, Vec<LayoutZone>>>(LIGHTING_LAYOUTS) else {
        return Vec::new();
    };
    map.get(model_id)
        .map(|zones| {
            zones
                .iter()
                .map(|z| VisualZoneDef {
                    zone: z.zone,
                    name: z.name.clone(),
                    mask: z.mask.clone(),
                    kind: if z.kind == "indicator" {
                        VisualZoneKind::Indicator
                    } else {
                        VisualZoneKind::Rgb
                    },
                })
                .collect()
        })
        .unwrap_or_default()
}

#[derive(Debug, Clone, Copy)]
struct Marker {
    button: u8,
    x: f32,
    y: f32,
}

fn slot_g_number(slot: &str) -> Option<u8> {
    // Examples: g502x-plus_g1_m1, g502x-plus_g10_m1, g102g203_g4_m1
    let (rest, mode) = slot.rsplit_once('_')?;
    if !mode.starts_with('m') {
        return None;
    }
    let (_, tail) = rest.rsplit_once("_g")?;
    let digits: String = tail.chars().take_while(|c| c.is_ascii_digit()).collect();
    digits.parse::<u8>().ok()
}

/// Maps a G HUB metadata assignment to a descriptor physical button. G HUB
/// mixes `gN` slots with named control slots (MX family) and `scroll1/2`
/// markers (G604 wheel tilt/scroll buttons); mapping is done by the descriptor's
/// declared physical labels rather than by guessing geometry.
fn slot_button_id(assignment: &serde_json::Value, descriptor: &DeviceDescriptor) -> Option<u8> {
    let slot_id = assignment.get("slotId").and_then(|v| v.as_str())?;
    if let Some(button) = slot_g_number(slot_id) {
        return Some(button);
    }
    let slot_name = assignment
        .get("slotName")
        .and_then(|v| v.as_str())
        .unwrap_or("");
    let tail = slot_id
        .strip_suffix("_m1")
        .and_then(|rest| rest.rsplit_once('_').map(|(_, tail)| tail))
        .unwrap_or("");
    let aliases: &[&str] = match (slot_name, tail) {
        ("SLOT_NAME_MIDDLE_BUTTON", _) | (_, "c82") => &["Wheel Click", "Middle Click", "Wheel"],
        ("SLOT_NAME_MODESHIFT_BUTTON", _) | (_, "c196") => &["Mode Shift"],
        ("SLOT_NAME_FORWARD_BUTTON", _) | (_, "c86") => &["Forward", "Right Front"],
        ("SLOT_NAME_BACK_BUTTON", _) | (_, "c83") => &["Back", "Right Back"],
        ("SLOT_NAME_GESTURE_BUTTON", _) | (_, "c195") => &["Gesture"],
        ("SLOT_NAME_DPI_BUTTON", _) | (_, "c253") => &["Speed Switch", "DPI Button", "DPI Cycle"],
        ("SLOT_NAME_THUMBWHEEL", _) | (_, "thumb_wheel_adapter") => return None,
        (_, "scroll1") => &["Scroll Up"],
        (_, "scroll2") => &["Scroll Down"],
        _ => return None,
    };
    descriptor
        .buttons
        .iter()
        .find(|def| {
            aliases
                .iter()
                .any(|alias| def.label.eq_ignore_ascii_case(alias))
        })
        .map(|def| def.button)
}

fn parse_image_markers(
    img: &serde_json::Value,
    png_w: u32,
    png_h: u32,
    descriptor: &DeviceDescriptor,
) -> Vec<Marker> {
    let origin = img.get("origin");
    let origin_w = origin
        .and_then(|o| o.get("width"))
        .and_then(|v| v.as_f64())
        .unwrap_or(png_w as f64) as f32;
    let origin_h = origin
        .and_then(|o| o.get("height"))
        .and_then(|v| v.as_f64())
        .unwrap_or(png_h as f64) as f32;
    let assignments = img
        .get("assignments")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();
    if assignments.is_empty() {
        return Vec::new();
    }
    let mut raw: Vec<(u8, f32, f32)> = Vec::new();
    for a in &assignments {
        let Some(button) = slot_button_id(a, descriptor) else {
            continue;
        };
        let Some(marker) = a.get("marker") else {
            continue;
        };
        let x = marker.get("x").and_then(|v| v.as_f64()).unwrap_or(0.0) as f32;
        let y = marker.get("y").and_then(|v| v.as_f64()).unwrap_or(0.0) as f32;
        raw.push((button, x, y));
    }
    if raw.is_empty() {
        return Vec::new();
    }
    let pixel_mode = raw.iter().any(|(_, x, y)| *x > 100.0 || *y > 100.0);
    let trust_origin =
        png_h > 0 && origin_h > 0.0 && ((origin_h - png_h as f32).abs() <= png_h as f32 * 0.05);
    let ow = if trust_origin && origin_w > 0.0 {
        origin_w.min(png_w as f32)
    } else {
        png_w as f32
    };
    let oh = if trust_origin && origin_h > 0.0 {
        origin_h
    } else {
        png_h as f32
    };
    raw.into_iter()
        .map(|(button, mx, my)| {
            if pixel_mode {
                let bbox_frac = ow / png_w.max(1) as f32;
                let off = (1.0 - bbox_frac) / 2.0;
                let x_pct = (off + mx / png_w.max(1) as f32) * 100.0;
                let y_pct = (my / oh.max(1.0)) * 100.0;
                Marker {
                    button,
                    x: x_pct.clamp(0.0, 100.0),
                    y: y_pct.clamp(0.0, 100.0),
                }
            } else {
                Marker {
                    button,
                    x: ((mx / ow.max(1.0)) * 100.0).clamp(0.0, 100.0),
                    y: ((my / oh.max(1.0)) * 100.0).clamp(0.0, 100.0),
                }
            }
        })
        .collect()
}

fn spot_for(button: u8, def: Option<&ButtonDef>, x: f32, y: f32) -> ButtonSpotDef {
    let label = def
        .map(|d| d.label.clone())
        .unwrap_or_else(|| format!("Button {button}"));
    let side = def.map(|d| d.side).unwrap_or(if x < 50.0 {
        SpotSide::Left
    } else {
        SpotSide::Right
    });
    ButtonSpotDef {
        button,
        x,
        y,
        label,
        side,
        polygon: Vec::new(),
        badge: None,
    }
}

/// Builds the runtime visual from a cached G HUB asset pack, if present and
/// valid. Returns `None` when no usable cache entry exists.
pub fn runtime_visual(descriptor: &DeviceDescriptor) -> Option<Visual> {
    let dir = cache_root().join(&descriptor.id);
    let (front_path, front_ext) = find_cached_image(&dir, &["front"])?;
    let front_bytes = fs::read(&front_path).ok()?;
    let (fw, fh, _) = image_dimensions(&front_bytes)?;
    if fw == 0 || fh == 0 || fw > 8192 || fh > 8192 {
        return None;
    }
    let meta_bytes = fs::read(dir.join("metadata.json")).ok()?;
    let meta: serde_json::Value = serde_json::from_slice(&meta_bytes).ok()?;
    let images = meta.get("images").and_then(|v| v.as_array())?;

    let front_meta = images
        .iter()
        .find(|i| i.get("key").and_then(|k| k.as_str()) == Some("device_image"));
    let buttons_meta = images
        .iter()
        .find(|i| i.get("key").and_then(|k| k.as_str()) == Some("device_buttons_image"));
    let side_meta = images
        .iter()
        .find(|i| i.get("key").and_then(|k| k.as_str()) == Some("device_side"));

    let mut front_markers = front_meta
        .map(|img| parse_image_markers(img, fw, fh, descriptor))
        .unwrap_or_default();
    if front_markers.is_empty()
        && let Some(img) = buttons_meta
    {
        front_markers = parse_image_markers(img, fw, fh, descriptor);
    }
    let (side_path, side_ext, sw, sh) = find_cached_image(&dir, &["side"])
        .and_then(|(p, ext)| {
            let bytes = fs::read(&p).ok()?;
            let (w, h, _) = image_dimensions(&bytes)?;
            Some((p, ext, w, h))
        })
        .map_or((None, String::new(), 0, 0), |(p, e, w, h)| {
            (Some(p), e, w, h)
        });
    let side_markers = if sw > 0 && sh > 0 {
        side_meta
            .map(|img| parse_image_markers(img, sw, sh, descriptor))
            .unwrap_or_default()
    } else {
        Vec::new()
    };

    // Optional provenance timestamp for cache busting.
    let stamp = fs::metadata(&front_path)
        .ok()
        .and_then(|m| m.modified().ok())
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let photo_url = format!(
        "lxasset://localhost/{}/front.{}?v={}",
        descriptor.id, front_ext, stamp
    );

    let mut spots = Vec::new();
    let mut front_buttons_seen = HashSet::new();
    for marker in &front_markers {
        if !descriptor.buttons.is_empty()
            && !descriptor.buttons.iter().any(|b| b.button == marker.button)
        {
            continue;
        }
        if !front_buttons_seen.insert(marker.button) {
            continue;
        }
        let def = descriptor
            .buttons
            .iter()
            .find(|b| b.button == marker.button);
        spots.push(spot_for(marker.button, def, marker.x, marker.y));
    }

    let mut side_spots = Vec::new();
    let mut side_buttons_seen = HashSet::new();
    if sw > 0 && sh > 0 {
        for marker in &side_markers {
            if !descriptor.buttons.is_empty()
                && !descriptor.buttons.iter().any(|b| b.button == marker.button)
            {
                continue;
            }
            if front_buttons_seen.contains(&marker.button)
                || !side_buttons_seen.insert(marker.button)
            {
                continue;
            }
            let def = descriptor
                .buttons
                .iter()
                .find(|b| b.button == marker.button);
            side_spots.push(spot_for(marker.button, def, marker.x, marker.y));
        }
    }

    // If both front and side exist but side has no spots, do not expose it.
    let side_url = if sw > 0 && sh > 0 && side_path.is_some() && !side_spots.is_empty() {
        let p = side_path.as_ref().unwrap();
        let sstamp = fs::metadata(p)
            .ok()
            .and_then(|m| m.modified().ok())
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map(|d| d.as_secs())
            .unwrap_or(0);
        Some(format!(
            "lxasset://localhost/{}/side.{}?v={}",
            descriptor.id, side_ext, sstamp
        ))
    } else {
        None
    };

    let zones = lighting_layout(&descriptor.id);
    let mouse_like =
        descriptor.buttons.len() as u8 == descriptor.button_count && !descriptor.buttons.is_empty();
    let covered: usize = spots.len() + side_spots.len();
    let buttons_complete = !mouse_like || covered >= usize::from(descriptor.button_count);
    let zones_complete = usize::from(descriptor.rgb_zones) == zones.len();
    let status = if buttons_complete && zones_complete {
        VisualStatus::Verified
    } else {
        VisualStatus::Partial
    };

    Some(Visual {
        status,
        photo_url: Some(photo_url),
        photo_width: fw,
        photo_height: fh,
        view: "top".into(),
        credit: None,
        zones_source: if zones.is_empty() {
            None
        } else {
            Some("Original masks authored against the Logitech G HUB render and verified with product references".into())
        },
        zones,
        spots,
        side_photo_url: side_url,
        side_width: if sw > 0 && sh > 0 { sw } else { 0 },
        side_height: if sw > 0 && sh > 0 { sh } else { 0 },
        side_spots,
        buttons_source: Some("Logitech G HUB asset metadata markers (local cache); mapped to physical HID++ buttons".into()),
        reason: Some("Runtime visual from local G HUB asset cache; not bundled with LX-Hub-Next sources or releases".into()),
    })
}

/// Lightweight front-view thumbnail URL for the top-bar device switcher.
///
/// Reads only the cache directory listing and descriptor metadata; it does
/// not decode images, build zone masks or parse G HUB markers, so it is cheap
/// enough to call on every periodic device discovery pass.
pub fn thumbnail_url(descriptor: &DeviceDescriptor) -> Option<String> {
    let dir = cache_root().join(&descriptor.id);
    if let Some((path, ext)) = find_cached_image(&dir, &["front"]) {
        let stamp = fs::metadata(&path)
            .ok()
            .and_then(|m| m.modified().ok())
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map(|d| d.as_secs())
            .unwrap_or(0);
        return Some(format!(
            "lxasset://localhost/{}/front.{}?v={}",
            descriptor.id, ext, stamp
        ));
    }
    descriptor
        .visual
        .as_ref()
        .filter(|visual| visual.has_photo())
        .and_then(|visual| visual.photo_url.clone())
}

/// Effective visual: runtime G HUB cache pack first, then descriptor bundle.
/// When the runtime pack has no resolvable button markers (some MX depots use
/// non-G control slot names), a bundled descriptor pack with its own verified
/// hotspots wins; otherwise the runtime photo is still shown as `partial`.
pub fn effective_visual(descriptor: &DeviceDescriptor) -> Option<Visual> {
    let runtime = runtime_visual(descriptor);
    if let Some(rt) = runtime.as_ref()
        && let Some(bundled) = descriptor
            .visual
            .as_ref()
            .filter(|visual| visual.has_photo())
    {
        let runtime_covered = rt.spots.len() + rt.side_spots.len();
        let bundled_covered = bundled.spots.len() + bundled.side_spots.len();
        if runtime_covered == 0 || bundled_covered > runtime_covered {
            return Some(bundled.clone());
        }
    }
    runtime.or_else(|| descriptor.visual.clone())
}

/// Whether a descriptor only has to be shown after its runtime G HUB pack is
/// synced (no usable cached pack yet). Used by startup diagnostics and the
/// worker's automatic background asset refresh.
pub fn has_runtime_visual(descriptor: &DeviceDescriptor) -> bool {
    runtime_visual(descriptor).is_some()
}

// ---------------------------------------------------------------------------
// Tauri protocol response
// ---------------------------------------------------------------------------

pub fn protocol_response(root: &Path, uri_path: &str) -> tauri::http::Response<Vec<u8>> {
    let decoded = percent_decode(uri_path);
    let rel = decoded.trim_start_matches('/');
    let bad = |msg: &str| {
        tauri::http::Response::builder()
            .status(400)
            .header(tauri::http::header::CONTENT_TYPE, "text/plain")
            .body(msg.as_bytes().to_vec())
            .unwrap()
    };
    if rel.is_empty() || rel.contains("..") || rel.contains('\\') {
        return bad("invalid asset path");
    }
    let path = root.join(rel);
    let Ok(bytes) = fs::read(&path) else {
        return tauri::http::Response::builder()
            .status(404)
            .header(tauri::http::header::CONTENT_TYPE, "text/plain")
            .body(b"asset not cached".to_vec())
            .unwrap();
    };
    let mime = match path.extension().and_then(|e| e.to_str()).unwrap_or("") {
        "png" => "image/png",
        "webp" => "image/webp",
        "jpg" | "jpeg" => "image/jpeg",
        "svg" => "image/svg+xml",
        "json" => "application/json",
        _ => "application/octet-stream",
    };
    tauri::http::Response::builder()
        .status(200)
        .header(tauri::http::header::CONTENT_TYPE, mime)
        .header(tauri::http::header::CACHE_CONTROL, "no-cache")
        .body(bytes)
        .unwrap()
}

fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let Ok(v) = u8::from_str_radix(&input[i + 1..i + 3], 16)
        {
            out.push(v);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_g_hub_slot_numbers() {
        assert_eq!(slot_g_number("g502x-plus_g1_m1"), Some(1));
        assert_eq!(slot_g_number("g502x-plus_g10_m1"), Some(10));
        assert_eq!(slot_g_number("g502x-plus_scroll1_m1"), None);
    }

    #[test]
    fn slot_markers_convert_from_pixels_to_percent() {
        let reg = DeviceRegistry::load_default().expect("registry");
        let desc = reg.get("g502x-plus").expect("g502x-plus");
        let meta = serde_json::json!({
            "key": "device_image",
            "origin": {"width": 1391, "height": 2700},
            "assignments": [
                {"slotId": "g502x-plus_g1_m1", "marker": {"x": 480, "y": 450}},
                {"slotId": "g502x-plus_g2_m1", "marker": {"x": 1110, "y": 450}}
            ]
        });
        let markers = parse_image_markers(&meta, 1662, 2800, desc);
        assert_eq!(markers.len(), 2);
        let g1 = markers.iter().find(|m| m.button == 1).unwrap();
        // (1 - 1391/1662)/2 + 480/1662 = 0.3703; 450/2700 = 0.1667
        assert!((g1.x - 37.0).abs() < 0.2, "x was {}", g1.x);
        assert!((g1.y - 16.67).abs() < 0.2, "y was {}", g1.y);
    }

    #[test]
    fn maps_named_mx_and_scroll_slots_to_physical_buttons() {
        let reg = DeviceRegistry::load_default().expect("registry");
        let master = reg.get("mx-master-3s").expect("mx-master-3s");
        let marker = |slot_id: &str, slot_name: &str| {
            serde_json::json!({
                "slotId": slot_id,
                "slotName": slot_name,
                "marker": {"x": 50, "y": 50}
            })
        };
        assert_eq!(
            slot_button_id(
                &marker("mx-master-3s-2b034_c82", "SLOT_NAME_MIDDLE_BUTTON"),
                master
            ),
            Some(3)
        );
        assert_eq!(
            slot_button_id(
                &marker("mx-master-3s-2b034_c196", "SLOT_NAME_MODESHIFT_BUTTON"),
                master
            ),
            Some(4)
        );
        assert_eq!(
            slot_button_id(
                &marker("mx-master-3s-2b034_c83", "SLOT_NAME_BACK_BUTTON"),
                master
            ),
            Some(5)
        );
        assert_eq!(
            slot_button_id(
                &marker("mx-master-3s-2b034_c86", "SLOT_NAME_FORWARD_BUTTON"),
                master
            ),
            Some(6)
        );
        assert_eq!(
            slot_button_id(
                &marker("mx-master-3s-2b034_c195", "SLOT_NAME_GESTURE_BUTTON"),
                master
            ),
            Some(7)
        );
        assert_eq!(
            slot_button_id(
                &marker(
                    "mx-master-3s-2b034_thumb_wheel_adapter",
                    "SLOT_NAME_THUMBWHEEL"
                ),
                master
            ),
            None
        );

        let g604 = reg.get("g604-lightspeed").expect("g604");
        let scroll1 =
            serde_json::json!({"slotId": "g604_scroll1_m1", "marker": {"x": 815, "y": 385}});
        let scroll2 =
            serde_json::json!({"slotId": "g604_scroll2_m1", "marker": {"x": 815, "y": 687}});
        assert_eq!(slot_button_id(&scroll1, g604), Some(15));
        assert_eq!(slot_button_id(&scroll2, g604), Some(14));
        // A G502 scroll slot must not steal a different physical button.
        let g502 = reg.get("g502x").expect("g502x");
        assert_eq!(
            slot_button_id(&serde_json::json!({"slotId": "g502x_scroll1_m1"}), g502),
            None
        );

        let g604_meta = serde_json::json!({
            "key": "device_image",
            "origin": {"width": 1190, "height": 2800},
            "assignments": [
                {"slotId": "g604_g4_m1", "marker": {"x": 200, "y": 600}},
                {"slotId": "g604_scroll2_m1", "marker": {"x": 750, "y": 687}},
                {"slotId": "g604_scroll1_m1", "marker": {"x": 750, "y": 385}}
            ]
        });
        let g604_markers = parse_image_markers(&g604_meta, 1190, 2800, g604);
        assert_eq!(g604_markers.len(), 3);
        assert!(g604_markers.iter().any(|m| m.button == 14));
        assert!(g604_markers.iter().any(|m| m.button == 15));
        assert!(g604_markers.iter().any(|m| m.button == 4));
    }

    #[test]
    fn lighting_layouts_match_descriptors_and_mask_files() {
        let layouts: HashMap<String, Vec<LayoutZone>> =
            serde_json::from_str(LIGHTING_LAYOUTS).expect("valid layouts JSON");
        let reg = DeviceRegistry::load_default().expect("registry");
        let public = Path::new(env!("CARGO_MANIFEST_DIR")).join("frontend/public");
        for (model, zones) in &layouts {
            let desc = reg
                .get(model)
                .unwrap_or_else(|| panic!("layout for unknown model {model}"));
            assert_eq!(
                zones.len(),
                usize::from(desc.rgb_zones),
                "{model}: layout zone count must equal rgb_zones"
            );
            let mut seen = HashSet::new();
            for (index, zone) in zones.iter().enumerate() {
                assert_eq!(
                    zone.zone as usize, index,
                    "{model}: zones must be sequential"
                );
                assert!(seen.insert(zone.zone));
                let rel = zone.mask.trim_start_matches('/');
                assert!(
                    rel.starts_with(&format!("zone-masks/{model}/")),
                    "{model}: mask path {rel}"
                );
                let path = public.join(rel);
                let bytes = fs::read(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
                if rel.ends_with(".svg") {
                    let text = String::from_utf8_lossy(&bytes);
                    assert!(
                        text.contains("<svg") && text.contains("preserveAspectRatio=\"none\""),
                        "{model}: SVG masks must stretch to the photo box"
                    );
                } else {
                    let (w, h, _) = image_dimensions(&bytes).expect("valid mask image");
                    assert!(w > 0 && h > 0, "{model}: mask dimensions");
                }
            }
        }
        // Release gate: the default demo device must have a complete visual
        // layout and hotspots, preventing placeholder screenshots from shipping.
        let demo = reg.get("g502x-plus").expect("default demo descriptor");
        assert_eq!(demo.rgb_zones, 8);
        let zones = layouts
            .get("g502x-plus")
            .expect("default demo lighting layout");
        assert_eq!(zones.len(), 8);
        assert_eq!(demo.buttons.len(), usize::from(demo.button_count));
    }

    #[test]
    fn accepts_valid_png_header_and_rejects_garbage() {
        let png = b"\x89PNG\r\n\x1a\n\x00\x00\x00\rIHDR\x00\x00\x01\x00\x00\x00\x02\x00";
        assert_eq!(image_dimensions(png), Some((256, 512, "png")));
        assert_eq!(image_dimensions(b"not an image"), None);
    }
}

// ---------------------------------------------------------------------------
// Tauri commands
// ---------------------------------------------------------------------------

#[tauri::command]
pub fn assets_status() -> Vec<CachedPackView> {
    status()
}

#[tauri::command]
pub async fn assets_sync(force: Option<bool>, models: Option<Vec<String>>) -> SyncSummary {
    let force = force.unwrap_or(false);
    match tauri::async_runtime::spawn_blocking(move || sync(models, force)).await {
        Ok(summary) => summary,
        Err(e) => SyncSummary {
            cache_dir: cache_root().display().to_string(),
            index_source: index_url(),
            index_refreshed: false,
            offline: false,
            matched: 0,
            downloaded: 0,
            failed: 1,
            devices: Vec::new(),
            error: Some(format!("asset sync task failed: {e}")),
        },
    }
}

#[tauri::command]
pub async fn assets_import(path: String) -> ImportSummary {
    match tauri::async_runtime::spawn_blocking(move || import_local(&path)).await {
        Ok(summary) => summary,
        Err(e) => ImportSummary {
            root: String::new(),
            imported: Vec::new(),
            skipped: Vec::new(),
            errors: vec![format!("asset import task failed: {e}")],
        },
    }
}
