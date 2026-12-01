// Engine install + discovery — mirrors vercel-labs/agent-browser:
//   - `webrain install` downloads Chrome for Testing into a cache dir
//     (agent-browser: last-known-good JSON -> platform zip -> cache).
//   - `find_cft_chrome()` lets launch::chrome_path() prefer the downloaded
//     build over system Chrome (agent-browser `find_chrome`).
//   - `find_lightpanda()` discovers the lightpanda binary for
//     launch::launch_lightpanda() (agent-browser `find_lightpanda`).
//
// ponytail: ureq (already a dep) instead of reqwest; CfT archives are .zip on
// every platform, so the `zip` crate covers win/mac/linux — no tar needed.

use anyhow::{Context, Result};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

const CFG_JSON_URL: &str = "https://googlechromelabs.github.io/chrome-for-testing/last-known-good-versions-with-downloads.json";
const LLAMA_RELEASES_API: &str = "https://api.github.com/repos/ggml-org/llama.cpp/releases/latest";
/// Legacy flat install (single-model layout, `vision/*.gguf`).
const VISION_MODEL: &str = "Qwen3-VL-2B-Instruct-Q4_K_M.gguf";
const VISION_MMPROJ: &str = "mmproj-F16.gguf";

/// One installable local vision model. `webrain install vision --model <id>`
/// accepts ONLY these — a free-form repo name would let a typo pull arbitrary
/// files into the cache. Each entry carries its own mmproj; a model without one
/// loads but cannot see.
pub struct VisionModel {
    pub id: &'static str,
    pub repo: &'static str,
    pub file: &'static str,
    pub mmproj: &'static str,
    /// Download + RAM/VRAM hint, printed with the choices.
    pub about: &'static str,
}

pub const VISION_MODELS: &[VisionModel] = &[
    VisionModel {
        id: "qwen3-vl-2b",
        repo: "unsloth/Qwen3-VL-2B-Instruct-GGUF",
        file: "Qwen3-VL-2B-Instruct-Q4_K_M.gguf",
        mmproj: "mmproj-F16.gguf",
        about: "1.1 GB + 819 MB | 8-16 GB RAM | 2-4 GB VRAM (legacy default)",
    },
    VisionModel {
        id: "qwen3-vl-2b-q6k",
        repo: "unsloth/Qwen3-VL-2B-Instruct-GGUF",
        file: "Qwen3-VL-2B-Instruct-Q6_K.gguf",
        mmproj: "mmproj-F16.gguf",
        about: "1.4 GB + 819 MB | 8-16 GB RAM | 2-4 GB VRAM (recommended)",
    },
    // LFM3-VL-2B (LiquidAI, 125K ctx) — the strongest 2B-class VL on BenchLM's
    // image-understanding ranking (66.4), and small enough for a 2 GB GPU.
    VisionModel {
        id: "lfm3-vl-2b-q4km",
        repo: "LiquidAI/LFM3-VL-2B-GGUF",
        file: "LFM3-VL-2B-Q4_K_M.gguf",
        mmproj: "mmproj-LFM3-VL-2B-Q8_0.gguf",
        about: "1.10 GB + 203 MB | 8-16 GB RAM | 2-4 GB VRAM | 125K ctx",
    },
    VisionModel {
        id: "lfm3-vl-2b-q5km",
        repo: "LiquidAI/LFM3-VL-2B-GGUF",
        file: "LFM3-VL-2B-Q5_K_M.gguf",
        mmproj: "mmproj-LFM3-VL-2B-Q8_0.gguf",
        about: "1.26 GB + 203 MB | 8-16 GB RAM | 2-4 GB VRAM | 125K ctx",
    },
    VisionModel {
        id: "lfm3-vl-2b-q6k",
        repo: "LiquidAI/LFM3-VL-2B-GGUF",
        file: "LFM3-VL-2B-Q6_K.gguf",
        mmproj: "mmproj-LFM3-VL-2B-Q8_0.gguf",
        about: "1.43 GB + 203 MB | 8-16 GB RAM | 2-4 GB VRAM | 125K ctx",
    },
    VisionModel {
        id: "lfm3-vl-2b-q8",
        repo: "LiquidAI/LFM3-VL-2B-GGUF",
        file: "LFM3-VL-2B-Q8_0.gguf",
        mmproj: "mmproj-LFM3-VL-2B-Q8_0.gguf",
        about: "1.85 GB + 203 MB | 8-16 GB RAM | 3-5 GB VRAM | 125K ctx",
    },
    // LFM2.5-VL-3B (LiquidAI, 32K ctx) — the 3B class; needs the larger mmproj
    // (583 MB), so budget VRAM for weights + projector together.
    VisionModel {
        id: "lfm25-vl-3b-q4km",
        repo: "LiquidAI/LFM2.5-VL-3B-GGUF",
        file: "LFM2.5-VL-3B-Q4_K_M.gguf",
        mmproj: "mmproj-LFM2.5-VL-3B-Q8_0.gguf",
        about: "1.67 GB + 583 MB | 8-16 GB RAM | 3-6 GB VRAM | 32K ctx",
    },
    VisionModel {
        id: "lfm25-vl-3b-q5km",
        repo: "LiquidAI/LFM2.5-VL-3B-GGUF",
        file: "LFM2.5-VL-3B-Q5_K_M.gguf",
        mmproj: "mmproj-LFM2.5-VL-3B-Q8_0.gguf",
        about: "1.94 GB + 583 MB | 8-16 GB RAM | 3-6 GB VRAM | 32K ctx",
    },
    VisionModel {
        id: "lfm25-vl-3b-q6k",
        repo: "LiquidAI/LFM2.5-VL-3B-GGUF",
        file: "LFM2.5-VL-3B-Q6_K.gguf",
        mmproj: "mmproj-LFM2.5-VL-3B-Q8_0.gguf",
        about: "2.22 GB + 583 MB | 8-16 GB RAM | 4-6 GB VRAM | 32K ctx",
    },
    VisionModel {
        id: "lfm25-vl-3b-q8",
        repo: "LiquidAI/LFM2.5-VL-3B-GGUF",
        file: "LFM2.5-VL-3B-Q8_0.gguf",
        mmproj: "mmproj-LFM2.5-VL-3B-Q8_0.gguf",
        about: "2.87 GB + 583 MB | 16-32 GB RAM | 6-8 GB VRAM | 32K ctx",
    },
    VisionModel {
        id: "qwen35-9b-q4km",
        repo: "Jackrong/Qwen3.5-9B-DeepSeek-V4-Flash-GGUF",
        file: "Qwen3.5-9B-DeepSeek-V4-Flash-Q4_K_M.gguf",
        mmproj: "mmproj.gguf",
        about: "5.63 GB + 922 MB | 16-32 GB RAM | 8-12 GB VRAM",
    },
    VisionModel {
        id: "qwen35-9b-q5km",
        repo: "Jackrong/Qwen3.5-9B-DeepSeek-V4-Flash-GGUF",
        file: "Qwen3.5-9B-DeepSeek-V4-Flash-Q5_K_M.gguf",
        mmproj: "mmproj.gguf",
        about: "6.47 GB + 922 MB | 16-32 GB RAM | 10-12 GB VRAM",
    },
    VisionModel {
        id: "qwen35-9b-q6k",
        repo: "Jackrong/Qwen3.5-9B-DeepSeek-V4-Flash-GGUF",
        file: "Qwen3.5-9B-DeepSeek-V4-Flash-Q6_K.gguf",
        mmproj: "mmproj.gguf",
        about: "7.36 GB + 922 MB | 24-32 GB RAM | 12-16 GB VRAM",
    },
    VisionModel {
        id: "qwen35-9b-q8",
        repo: "Jackrong/Qwen3.5-9B-DeepSeek-V4-Flash-GGUF",
        file: "Qwen3.5-9B-DeepSeek-V4-Flash-Q8_0.gguf",
        mmproj: "mmproj.gguf",
        about: "9.53 GB + 922 MB | 32-64 GB RAM | 16 GB+ VRAM",
    },
];

pub const DEFAULT_VISION_ID: &str = "qwen3-vl-2b";

pub fn vision_model(id: &str) -> Option<&'static VisionModel> {
    VISION_MODELS.iter().find(|m| m.id == id)
}

/// The choices list for `--help`, a bad `--model`, and `uninstall`.
pub fn vision_model_choices() -> String {
    let mut out = String::new();
    for m in VISION_MODELS {
        out.push_str(&format!("  {:<18} {}\n", m.id, m.about));
    }
    out
}

/// Engine cache root. Override with WEBRAIN_BROWSERS_DIR.
pub fn browsers_dir() -> PathBuf {
    if let Some(p) = std::env::var_os("WEBRAIN_BROWSERS_DIR") {
        return PathBuf::from(p);
    }
    #[cfg(target_os = "windows")]
    {
        if let Ok(local) = std::env::var("LOCALAPPDATA") {
            return PathBuf::from(local).join("webrain").join("browsers");
        }
    }
    #[cfg(target_os = "macos")]
    {
        if let Ok(home) = std::env::var("HOME") {
            return PathBuf::from(home).join("Library/Caches/webrain/browsers");
        }
    }
    if let Ok(x) = std::env::var("XDG_CACHE_HOME") {
        return PathBuf::from(x).join("webrain").join("browsers");
    }
    if let Ok(home) = std::env::var("HOME") {
        return PathBuf::from(home).join(".cache/webrain/browsers");
    }
    PathBuf::from("webrain/browsers")
}

/// Where `webrain install chat-ui` unpacks the browser UI. The binary verifies
/// the four files against digests compiled into it, so the directory is not
/// itself trusted — it only has to be a place both sides agree on.
pub fn chat_ui_dir() -> PathBuf {
    browsers_dir().join("chat-ui")
}

/// Chrome-for-Testing platform key, e.g. "win64", "mac-arm64", "linux64".
pub fn platform_key() -> &'static str {
    let os = if cfg!(target_os = "windows") {
        "windows"
    } else if cfg!(target_os = "macos") {
        "macos"
    } else {
        "linux"
    };
    let arch = if cfg!(target_arch = "aarch64") {
        "arm64"
    } else if cfg!(target_arch = "x86") {
        "x86"
    } else {
        "x86_64"
    };
    match (os, arch) {
        ("windows", "x86_64") => "win64",
        ("windows", "x86") => "win32",
        ("macos", "arm64") => "mac-arm64",
        ("macos", "x86_64") => "mac-x64",
        ("linux", "x86_64") => "linux64",
        ("linux", "arm64") => "linux-arm64",
        // Fallback: install fails with a clear "no chrome download" error.
        _ => "linux64",
    }
}

fn bin_name(base: &str) -> String {
    #[cfg(windows)]
    {
        format!("{base}.exe")
    }
    #[cfg(not(windows))]
    {
        base.to_string()
    }
}

/// First numeric component of a `chrome-<ver>` / `lightpanda-v<tag>` /
/// `obscura-v<tag>` / `chrome-<version>` cache-dir name — for NUMERIC version
/// ordering (newest build first), not lexicographic: `chrome-99` must sort
/// below `chrome-100`, and `lightpanda-0.9.0` below `lightpanda-0.10.0`.
/// Returns the full dotted component list so multi-part tags compare by their
/// major/minor/patch rather than collapsing to the first numeric run.
fn dir_version(name: &std::ffi::OsStr) -> Vec<u64> {
    name.to_string_lossy()
        .split(|c: char| !c.is_ascii_digit())
        .filter_map(|tok| tok.parse::<u64>().ok())
        .collect()
}

/// Depth-limited recursive search for a file by exact name (CfT zip layout is
/// shallow: `chrome-win64/chrome.exe`, `.../Google Chrome for Testing.app/...`).
fn find_named(root: &Path, name: &str, depth: usize) -> Option<PathBuf> {
    if depth == 0 {
        return None;
    }
    // Newest version directory first: the cache is version-keyed, so a stale
    // sibling must not win just because the filesystem listed it first — that is
    // how a runtime bump looks applied and stays old.
    let mut entries: Vec<_> = std::fs::read_dir(root).ok()?.flatten().collect();
    entries.sort_by_key(|e| std::cmp::Reverse(dir_version(&e.file_name())));
    for e in entries {
        let p = e.path();
        if p.is_file() && p.file_name().and_then(|n| n.to_str()) == Some(name) {
            return Some(p);
        }
        if p.is_dir() {
            if let Some(f) = find_named(&p, name, depth - 1) {
                return Some(f);
            }
        }
    }
    None
}

/// Chrome downloaded by `webrain install`, newest `chrome-<version>` first.
pub fn find_cft_chrome() -> Option<PathBuf> {
    let mut entries: Vec<_> = std::fs::read_dir(browsers_dir()).ok()?.flatten().collect();
    entries.sort_by_key(|e| std::cmp::Reverse(dir_version(&e.file_name())));
    for e in entries {
        let p = e.path();
        if p.is_dir() && e.file_name().to_string_lossy().starts_with("chrome-") {
            // macOS ships the executable as "Google Chrome for Testing" inside the
            // .app bundle (not a bare `chrome`), so look for the platform name.
            let exe = if cfg!(target_os = "macos") {
                "Google Chrome for Testing".to_string()
            } else {
                bin_name("chrome")
            };
            if let Some(b) = find_named(&p, &exe, 6) {
                return Some(b);
            }
        }
    }
    None
}

/// lightpanda binary: WEBRAIN_LIGHTPANDA, then PATH, then agent-browser's
/// home candidates (~/.lightpanda, ~/.local/bin), then the
/// `webrain install --engine lightpanda` cache (lightpanda-<tag>/).
pub fn find_lightpanda() -> Option<PathBuf> {
    if let Some(p) = std::env::var_os("WEBRAIN_LIGHTPANDA") {
        let p = PathBuf::from(p);
        if p.exists() {
            return Some(p);
        }
    }
    if let Ok(p) = crate::launch::which("lightpanda") {
        return Some(p);
    }
    if let Some(home) = std::env::var_os("HOME") {
        let home = PathBuf::from(home);
        for cand in [
            home.join(".lightpanda/lightpanda"),
            home.join(".local/bin/lightpanda"),
        ] {
            if cand.exists() {
                return Some(cand);
            }
        }
    }
    let mut entries: Vec<_> = std::fs::read_dir(browsers_dir()).ok()?.flatten().collect();
    entries.sort_by_key(|e| std::cmp::Reverse(dir_version(&e.file_name())));
    for e in entries {
        let p = e.path();
        if p.is_dir() && e.file_name().to_string_lossy().starts_with("lightpanda-") {
            if let Some(b) = find_named(&p, &bin_name("lightpanda"), 1) {
                return Some(b);
            }
        }
    }
    None
}

/// Obscura binary: WEBRAIN_OBSCURA, PATH, ~/.obscura / ~/.local/bin, then the
/// `webrain install --engine obscura` cache (obscura-<tag>/).
pub fn find_obscura() -> Option<PathBuf> {
    if let Some(p) = std::env::var_os("WEBRAIN_OBSCURA") {
        let p = PathBuf::from(p);
        if p.exists() {
            return Some(p);
        }
    }
    if let Ok(p) = crate::launch::which("obscura") {
        return Some(p);
    }
    if let Some(home) = std::env::var_os("HOME") {
        let home = PathBuf::from(home);
        for cand in [
            home.join(".obscura/obscura"),
            home.join(".local/bin/obscura"),
        ] {
            if cand.exists() {
                return Some(cand);
            }
        }
    }
    let mut entries: Vec<_> = std::fs::read_dir(browsers_dir()).ok()?.flatten().collect();
    entries.sort_by_key(|e| std::cmp::Reverse(dir_version(&e.file_name())));
    for e in entries {
        let p = e.path();
        if p.is_dir() && e.file_name().to_string_lossy().starts_with("obscura-") {
            if let Some(b) = find_named(&p, &bin_name("obscura"), 3) {
                return Some(b);
            }
        }
    }
    None
}

/// Obscura release asset key, e.g. "x86_64-windows", "aarch64-linux"
/// (obscura ships only x86_64-windows).
fn obscura_asset_key() -> &'static str {
    if cfg!(target_os = "windows") {
        "x86_64-windows"
    } else if cfg!(all(target_os = "macos", target_arch = "aarch64")) {
        "aarch64-macos"
    } else if cfg!(all(target_os = "macos", target_arch = "x86_64")) {
        "x86_64-macos"
    } else if cfg!(all(target_os = "linux", target_arch = "aarch64")) {
        "aarch64-linux"
    } else {
        "x86_64-linux"
    }
}

const OBSCURA_RELEASES_URL: &str =
    "https://api.github.com/repos/h4ckf0r0day/obscura/releases/latest";

/// Download the latest Obscura release (agent-browser-style: fetch a known
/// release, extract into the engine cache). `--stealth` picks the BoringSSL
/// stealth build, `--no-render` the headless no-render build. Windows assets
/// are .zip; linux/macos are .tar.gz.
///
/// v0.2.0 ships 4 packages per platform — exact suffix match, no heuristic:
///   render+stealth   -> obscura-<key>-stealth.<ext>
///   render (default) -> obscura-<key>.<ext>
///   no-render+stealth-> obscura-<key>-no-render-stealth.<ext>
///   no-render        -> obscura-<key>-no-render.<ext>
/// v0.1.11 fallback only has the plain (render, no-stealth) package.
pub fn install_obscura(force: bool, stealth: bool, render: bool) -> Result<PathBuf> {
    if !force {
        if let Some(bin) = find_obscura() {
            println!("Obscura already installed: {}", bin.display());
            return Ok(bin);
        }
    }
    let dir = browsers_dir();
    std::fs::create_dir_all(&dir)?;

    let raw = String::from_utf8(download_bytes(OBSCURA_RELEASES_URL)?)
        .context("obscura releases JSON is not UTF-8")?;
    let rel: Value = serde_json::from_str(&raw).context("parse obscura releases JSON")?;
    let tag = rel["tag_name"]
        .as_str()
        .context("no tag_name in obscura release")?;
    let key = obscura_asset_key();
    // Try /latest first. If no matching asset (new release missing platform
    // binaries, or v0.2.0 lacks the requested variant), fall back to v0.1.11.
    // ponytail: one retry, not a loop.
    fn find_asset<'a>(rel: &'a Value, key: &str, stealth: bool, render: bool) -> Option<&'a str> {
        let suffix = match (render, stealth) {
            (true, false) => "",
            (true, true) => "-stealth",
            (false, false) => "-no-render",
            (false, true) => "-no-render-stealth",
        };
        let prefix = format!("obscura-{key}{suffix}");
        rel["assets"].as_array()?.iter().find_map(|a| {
            let n = a["name"].as_str().unwrap_or("");
            let rest = n.strip_prefix(&prefix)?;
            if rest.is_empty() || rest == ".tar.gz" || rest == ".zip" {
                a["browser_download_url"].as_str()
            } else {
                None
            }
        })
    }
    let (asset_url, tag) = match find_asset(&rel, key, stealth, render) {
        Some(url) => (url.to_string(), tag.to_string()),
        None => {
            let fallback_url = OBSCURA_RELEASES_URL.replace("/latest", "/tags/v0.1.11");
            let raw2 = String::from_utf8(download_bytes(&fallback_url)?)
                .context("obscura fallback release JSON")?;
            let rel2: Value = serde_json::from_str(&raw2).context("parse fallback release")?;
            let url = find_asset(&rel2, key, stealth, render)
                .context("no matching obscura asset (tried latest + v0.1.11)")?;
            let t = rel2["tag_name"].as_str().unwrap_or("v0.1.11");
            (url.to_string(), t.to_string())
        }
    };

    let fname = asset_url
        .rsplit('/')
        .next()
        .unwrap_or("archive")
        .to_string();
    println!("Downloading Obscura {tag} ({fname})...");
    let bytes = download_bytes(&asset_url)?;
    let dest = dir.join(format!("obscura-{tag}"));
    extract_archive(&bytes, &dest, &fname)?;
    find_named(&dest, &bin_name("obscura"), 3)
        .with_context(|| format!("obscura binary not found in {}", dest.display()))
}

/// bblanchon/pdfium-binaries asset key for this target. `None` on musl: the
/// published `.so` is glibc-linked, so an Alpine binary cannot load it — there
/// `op=extract` and `op=images` still work, only `op=render` needs pdfium.
fn pdfium_asset_key() -> Option<&'static str> {
    let arm = cfg!(target_arch = "aarch64");
    if cfg!(target_os = "linux") {
        if cfg!(target_env = "musl") {
            None
        } else if arm {
            Some("linux-arm64")
        } else {
            Some("linux-x64")
        }
    } else if cfg!(target_os = "macos") {
        Some(if arm { "mac-arm64" } else { "mac-x64" })
    } else if cfg!(target_os = "windows") {
        Some(if arm { "win-arm64" } else { "win-x64" })
    } else {
        None
    }
}

/// The file `Pdfium::bind_to_library` must be pointed at inside the package.
fn pdfium_lib_name() -> &'static str {
    if cfg!(target_os = "windows") {
        "pdfium.dll"
    } else if cfg!(target_os = "macos") {
        "libpdfium.dylib"
    } else {
        "libpdfium.so"
    }
}

/// Locate a pdfium library this process can load: the engine cache first (what
/// `webrain install pdfium` fills), then a copy sitting beside the executable.
/// `None` means "use the system loader", which is the old behaviour.
pub fn find_pdfium() -> Option<PathBuf> {
    find_named(&browsers_dir().join("pdfium"), pdfium_lib_name(), 4).or_else(|| {
        let beside = std::env::current_exe()
            .ok()?
            .parent()?
            .join(pdfium_lib_name());
        beside.exists().then_some(beside)
    })
}

/// Download the prebuilt pdfium shared library for this target into the engine
/// cache, so `webrain_pdf op=render` works on a released binary without the
/// user touching PATH. Static asset names, so no releases-API round trip.
pub fn install_pdfium(force: bool) -> Result<PathBuf> {
    if !force {
        if let Some(lib) = find_pdfium() {
            println!("pdfium already installed: {}", lib.display());
            return Ok(lib);
        }
    }
    let key = pdfium_asset_key()
        .context("no prebuilt pdfium for this target (the published library is glibc-only, so musl builds cannot load it — use op=extract / op=images)")?;
    let name = format!("pdfium-{key}.tgz");
    let url =
        format!("https://github.com/bblanchon/pdfium-binaries/releases/latest/download/{name}");
    println!("Downloading pdfium ({name})...");
    let bytes = download_bytes(&url)?;
    let dest = browsers_dir().join("pdfium");
    let _ = std::fs::remove_dir_all(&dest);
    extract_archive(&bytes, &dest, &name)?;
    let lib = find_named(&dest, pdfium_lib_name(), 4)
        .with_context(|| format!("{} not found in {}", pdfium_lib_name(), dest.display()))?;
    println!("pdfium ready: {}", lib.display());
    println!("  `webrain_pdf op=render` finds it automatically (engine cache)");
    Ok(lib)
}

/// The Copilot CLI release `copilot-sdk` is built against. The SDK pins this
/// exact tag and its JSON-RPC surface is version-coupled, so `latest` is
/// not interchangeable — bump this only together with the SDK (`cli-version.txt`
/// in the crate carries both the tag and these digests).
const COPILOT_VERSION: &str = "1.0.114";

/// Official runtime asset for this target, with the SHA-256 its own release
/// publishes. These are the values `copilot-sdk`'s build script pins, so
/// a re-cut or tampered asset fails closed instead of being executed.
fn copilot_asset() -> Option<(&'static str, &'static str)> {
    let arm = cfg!(target_arch = "aarch64");
    if cfg!(target_os = "windows") {
        Some(if arm {
            (
                "copilot-win32-arm64.zip",
                "8b87093bb46d8d6700482b58ef0039d00e4445bc13755ac49795e79f8cd565a5",
            )
        } else {
            (
                "copilot-win32-x64.zip",
                "be5af88c044842949560535b083c47e0c2b41904769cca599ee2cbf937dc9eed",
            )
        })
    } else if cfg!(target_os = "macos") {
        Some(if arm {
            (
                "copilot-darwin-arm64.tar.gz",
                "35e8165a6ca811fb907b5afb7892e53d1bb85426bb77fe3f83b7f0b4e955249a",
            )
        } else {
            (
                "copilot-darwin-x64.tar.gz",
                "9ac9f8785ad036c8d6a976a386fd05d721b510b57f083f1aac0cac9e378051bb",
            )
        })
    } else if cfg!(target_os = "linux") {
        let musl = cfg!(target_env = "musl");
        Some(match (musl, arm) {
            (true, true) => (
                "copilot-linuxmusl-arm64.tar.gz",
                "34f0d94344b564571c6d658558dbf2a4fb57aa612fb130564307f23042e01276",
            ),
            (true, false) => (
                "copilot-linuxmusl-x64.tar.gz",
                "2ecbdb5f7b3af2a861bee2ae24854478c798863f0219ce41f417b08d10985be5",
            ),
            (false, true) => (
                "copilot-linux-arm64.tar.gz",
                "a204154d4522a7c3aa73a65ba598e432f6aafe37d5fa31cf853163a27d98018e",
            ),
            (false, false) => (
                "copilot-linux-x64.tar.gz",
                "b91a96f2257297cfb67ed6784a2a658609a6b8c2ee2ded18af9c9abe8cc790ae",
            ),
        })
    } else {
        None
    }
}

fn copilot_dir() -> PathBuf {
    browsers_dir().join("copilot").join(COPILOT_VERSION)
}

/// The official artifact is one Node SEA executable, not the `copilot-runtime`
/// plus `runtime.node` pair — that pair is something the SDK's own build script
/// derives from this binary. Verified: the SDK spawns this directly when
/// `CliProgram::Path` / `COPILOT_CLI_PATH` names it.
fn copilot_bin_name() -> &'static str {
    if cfg!(target_os = "windows") {
        "copilot.exe"
    } else {
        "copilot"
    }
}

/// The runtime at THIS build's pin — the only one safe to spawn, because the
/// SDK's JSON-RPC surface is version-coupled (see `COPILOT_VERSION` above).
fn pinned_copilot() -> Option<PathBuf> {
    find_named(&copilot_dir(), copilot_bin_name(), 4)
}

/// Is *any* Copilot runtime in the engine cache? `webrain upgrade` refreshes
/// only what the user opted into: nobody who never ran `install copilot` wants
/// a 166 MB archive fetched behind their back by a version bump.
pub fn copilot_present() -> bool {
    find_named(&browsers_dir().join("copilot"), copilot_bin_name(), 4).is_some()
}

/// A Copilot runtime `webrain chat` can start: `COPILOT_CLI_PATH` when it names
/// a real file, otherwise what `webrain install copilot` put in the engine cache.
pub fn find_copilot() -> Option<PathBuf> {
    if let Some(p) = std::env::var_os("COPILOT_CLI_PATH").map(PathBuf::from)
        && p.is_file()
    {
        return Some(p);
    }
    // The pin first. `find_named` prefers the newest version dir, so a runtime
    // left by a NEWER webrain — a downgrade, or an upgrade whose `install` step
    // has not run yet — would otherwise win the search and be spoken to by a
    // build it was never compiled against.
    pinned_copilot().or_else(|| find_named(&browsers_dir().join("copilot"), copilot_bin_name(), 4))
}

/// `webrain install copilot` — the runtime `webrain chat` drives.
///
/// The released binary does not embed it (166 MB of archives in every platform
/// download), so this is the install step. The official asset is the GitHub
/// Copilot CLI itself: one self-contained executable, SHA-256 verified against
/// the digest the SDK pins before it is ever spawned.
pub fn install_copilot(force: bool) -> Result<PathBuf> {
    if !force {
        // Pin, not "any runtime": this is the check that used to make `--force`
        // the step everyone missed after a Copilot bump. A `COPILOT_CLI_PATH`
        // runtime is the user's own and is left alone.
        if let Some(p) = std::env::var_os("COPILOT_CLI_PATH").map(PathBuf::from)
            && p.is_file()
        {
            println!("copilot runtime already installed: {}", p.display());
            return Ok(p);
        }
        if let Some(bin) = pinned_copilot() {
            println!("copilot runtime already installed: {}", bin.display());
            return Ok(bin);
        }
    }
    let (asset, sha) = copilot_asset().context("no official Copilot runtime for this target")?;
    let url = format!(
        "https://github.com/github/copilot-cli/releases/download/v{COPILOT_VERSION}/{asset}"
    );
    println!("Downloading Copilot runtime {COPILOT_VERSION} ({asset})...");
    let bytes = download_bytes(&url)?;
    let got = sha256_hex(&bytes);
    if !got.eq_ignore_ascii_case(sha) {
        anyhow::bail!("copilot runtime checksum mismatch: expected {sha}, got {got}");
    }
    let dest = copilot_dir();
    let _ = std::fs::remove_dir_all(&dest);
    extract_archive(&bytes, &dest, asset)?;
    let bin = find_named(&dest, copilot_bin_name(), 4)
        .with_context(|| format!("{} not found in {}", copilot_bin_name(), dest.display()))?;
    prune_other_copilot();
    println!("copilot runtime ready: {}", bin.display());
    println!("  `webrain chat` finds it automatically (engine cache)");
    Ok(bin)
}

/// Drop runtime dirs from other pins once this build's is in place. Each is
/// ~166 MB and `find_copilot` will never spawn one now that it looks at the pin
/// first, so keeping them only makes an upgrade look like it doubled the cache.
/// Best-effort: a runtime another process still has open stays until next time.
fn prune_other_copilot() {
    prune_copilot_except(&browsers_dir().join("copilot"), COPILOT_VERSION);
}

/// Every version dir under `root` except `keep`. Split from the caller so the
/// delete — recursively, 166 MB at a time — can be checked without a download.
fn prune_copilot_except(root: &Path, keep: &str) {
    let Ok(rd) = std::fs::read_dir(root) else {
        return;
    };
    for e in rd.flatten() {
        if e.path().is_dir() && e.file_name().to_string_lossy() != keep {
            let _ = std::fs::remove_dir_all(e.path());
        }
    }
}

fn sha256_hex(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    let mut h = Sha256::new();
    h.update(bytes);
    h.finalize().iter().map(|b| format!("{b:02x}")).collect()
}

/// lightpanda asset suffix, e.g. "x86_64-linux". lightpanda ships NO Windows
/// build — on Windows there is nothing to download (use the Docker image
/// lightpanda/browser:nightly instead).
fn lightpanda_asset_key() -> Option<&'static str> {
    let arch = if cfg!(target_arch = "aarch64") {
        "aarch64"
    } else {
        "x86_64"
    };
    if cfg!(target_os = "linux") {
        Some(match arch {
            "aarch64" => "aarch64-linux",
            _ => "x86_64-linux",
        })
    } else if cfg!(target_os = "macos") {
        Some(match arch {
            "aarch64" => "aarch64-macos",
            _ => "x86_64-macos",
        })
    } else {
        None
    }
}

const LIGHTPANDA_RELEASES_URL: &str =
    "https://api.github.com/repos/lightpanda-io/browser/releases/latest";

/// Download the latest lightpanda binary (raw asset, no archive — unlike
/// obscura). Mirrors install_obscura: cache under browsers_dir(), chmod +x on
/// unix. On Windows it bails — lightpanda publishes no Windows asset.
/// ponytail: find_named depth 1, the binary lands directly in the cache dir.
pub fn install_lightpanda(force: bool) -> Result<PathBuf> {
    if !force {
        if let Some(bin) = find_lightpanda() {
            println!("lightpanda already installed: {}", bin.display());
            return Ok(bin);
        }
    }
    let key = lightpanda_asset_key().ok_or_else(|| {
        anyhow::anyhow!(
            "lightpanda ships no {} binary — use the Docker image (lightpanda/browser:nightly) or a linux/macos host",
            if cfg!(target_os = "windows") {
                "Windows"
            } else {
                "this-platform"
            }
        )
    })?;
    let dir = browsers_dir();
    std::fs::create_dir_all(&dir)?;

    let raw = String::from_utf8(download_bytes(LIGHTPANDA_RELEASES_URL)?)
        .context("lightpanda releases JSON is not UTF-8")?;
    let rel: Value = serde_json::from_str(&raw).context("parse lightpanda releases JSON")?;
    let tag = rel["tag_name"]
        .as_str()
        .context("no tag_name in lightpanda release")?;
    let want = format!("lightpanda-{key}");
    let asset = rel["assets"]
        .as_array()
        .context("no assets in lightpanda release")?
        .iter()
        .find(|a| a["name"].as_str().unwrap_or("") == want)
        .and_then(|a| a["browser_download_url"].as_str())
        .context("no matching lightpanda asset for this platform")?;

    println!("Downloading lightpanda {tag} ({key})...");
    let bytes = download_bytes(asset)?;
    let dest = dir.join(format!("lightpanda-{tag}"));
    std::fs::create_dir_all(&dest)?;
    let out = dest.join(bin_name("lightpanda"));
    std::fs::write(&out, &bytes)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&out, std::fs::Permissions::from_mode(0o755))?;
    }
    Ok(out)
}

/// whisper.cpp GGUF model names `webrain install whisper` accepts.
const WHISPER_MODELS: &[&str] = &[
    "tiny.en",
    "tiny",
    "base.en",
    "base",
    "small.en",
    "small",
    "medium.en",
    "medium",
    "large-v1",
    "large-v2",
    "large-v3",
    "large-v3-turbo",
];

/// Download a whisper.cpp GGUF model into `<browsers_dir>/whisper/` for the
/// local `webrain watch` backend. The `whisper-cli` binary stays PATH/env
/// (like yt-dlp/ffmpeg — no reliable cross-OS prebuilt we can ship); the model
/// is the 100MB-1.5GB part worth managing here.
/// ponytail: whitelist instead of arbitrary paths — no URL/path injection.
pub fn install_whisper_model(model: &str, force: bool) -> Result<PathBuf> {
    let model = model.trim();
    if !WHISPER_MODELS.contains(&model) {
        anyhow::bail!(
            "unknown model `{model}` — pick one of: {}",
            WHISPER_MODELS.join(", ")
        );
    }
    let dir = browsers_dir().join("whisper");
    std::fs::create_dir_all(&dir)?;
    let dest = dir.join(format!("ggml-{model}.bin"));
    if !force && dest.exists() {
        println!("whisper model already installed: {}", dest.display());
        return Ok(dest);
    }
    let url = format!("https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-{model}.bin");
    println!("Downloading whisper model {model} (~{})...", dest.display());
    let bytes = download_bytes(&url)?;
    std::fs::write(&dest, &bytes)?;
    println!("whisper model ready: {}", dest.display());
    Ok(dest)
}

/// NeMo-Speech.cpp release the runtime archives below are pinned to.
const NEMO_SPEECH_VER: &str = "0.3.0";
const NEMO_SPEECH_BASE: &str = "https://github.com/NVIDIA/NeMo-Speech.cpp/releases";

/// Nemotron 3.5 ASR: `nvidia/nemotron-3.5-asr-streaming-0.6b` — 0.6B
/// FastConformer-RNNT, 40 language-locales, prompt-conditioned, in the single
/// q8_0 GGUF NVIDIA publishes for it (742 MB, measured). One quant means no
/// `--model` flag: there is no trade-off here to dress up as a choice.
const NEMOTRON_BASE: &str =
    "https://huggingface.co/nvidia/nemotron-3.5-asr-streaming-0.6b/resolve/main";
const NEMOTRON_FILE: &str = "nemotron-3.5-asr-streaming-0.6b.q8_0.gguf";

/// Download the Nemotron 3.5 ASR GGUF into `<browsers_dir>/nemotron/`.
///
/// No sha256 check: the `ETag` a HEAD through Hugging Face's CDN redirect
/// returns is NOT this file's sha256 — compared against a file that transcribes
/// correctly, it does not match — so checking it would fail a good install.
/// What `download_to_file` does prove is that every chunk completed and the file
/// is the size the server reported, which is the claim this can actually back.
pub fn install_nemotron_model(force: bool) -> Result<PathBuf> {
    let dir = browsers_dir().join("nemotron");
    std::fs::create_dir_all(&dir)?;
    let dest = dir.join(NEMOTRON_FILE);
    if !force && dest.exists() {
        println!("nemotron model already installed: {}", dest.display());
        return Ok(dest);
    }
    let url = format!("{NEMOTRON_BASE}/{NEMOTRON_FILE}");
    println!("Downloading Nemotron 3.5 ASR (q8_0, ~708 MB)...");
    // Straight to the destination: `download_bytes` would hold all 708 MB in
    // memory, and this is the largest file webrain ever fetches.
    download_to_file(&url, &dest)?;
    println!("nemotron model ready: {}", dest.display());
    Ok(dest)
}

/// Unpack NeMo-Speech.cpp's `nemo-speech` into `tools/nemo-speech/`. The
/// archive that ships the CLI is per platform and per backend; CPU builds only,
/// because one dictated take is a sub-second 0.6B decode and CUDA/Vulkan
/// archives are 20-500 MB bigger for nothing here.
fn install_nemo_speech(force: bool) -> Result<PathBuf> {
    let (os, arch) = (std::env::consts::OS, std::env::consts::ARCH);
    let (asset, ext) = match (os, arch) {
        ("windows", "x86_64") => ("windows-x86_64-cpu", "zip"),
        ("linux", "aarch64") => ("linux-aarch64-cpu", "tar.gz"),
        ("linux", _) => ("linux-x86_64-cpu", "tar.gz"),
        ("macos", "aarch64") => ("macos-aarch64-cpu", "tar.gz"),
        ("macos", _) => ("macos-x86_64-cpu", "tar.gz"),
        _ => anyhow::bail!(
            "NeMo-Speech.cpp ships no {os}/{arch} CPU archive — build it and point WEBRAIN_ASR_BIN at nemo-speech"
        ),
    };
    let dir = browsers_dir().join("tools").join("nemo-speech");
    let dest = dir.join(bin_name("nemo-speech"));
    if !force && dest.exists() {
        println!("nemo-speech already installed: {}", dest.display());
        return Ok(dest);
    }
    let fname = format!("nemo-speech-{NEMO_SPEECH_VER}-{asset}.{ext}");
    println!("Downloading nemo-speech ({fname})...");
    let bytes = download_bytes(&format!(
        "{NEMO_SPEECH_BASE}/download/v{NEMO_SPEECH_VER}/{fname}"
    ))?;
    let work = dir.join("_extract");
    let _ = std::fs::remove_dir_all(&work);
    extract_archive(&bytes, &work, &fname)?;
    let src = find_named(&work, &bin_name("nemo-speech"), 4)
        .with_context(|| "nemo-speech not found after extract")?;
    // Copy the release dir flat: the binary loads its ggml/onnx siblings from
    // its OWN directory, exactly like whisper-cli.
    let src_dir = src
        .parent()
        .context("nemo-speech extract dir")?
        .to_path_buf();
    std::fs::create_dir_all(&dir)?;
    for e in std::fs::read_dir(&src_dir)? {
        let e = e?;
        let p = e.path();
        if p.is_file() {
            // Propagate: a missing DLL would leave an install that reports ok
            // and cannot run.
            std::fs::copy(&p, dir.join(p.file_name().unwrap()))?;
        }
    }
    let _ = std::fs::remove_dir_all(&work);
    make_executable(&dest);
    println!("nemo-speech ready: {}", dest.display());
    Ok(dest)
}

/// `webrain install nemotron`: everything chat dictation needs, offline — the
/// recognizer, its GGUF, and ffmpeg to turn the browser's webm/ogg into the
/// 16 kHz mono WAV the recognizer wants.
pub fn install_nemotron(force: bool) -> Result<Value> {
    // One line per part, the shape `install_watch` already has: a step that
    // fails says why and the rest still runs, so a re-run only fixes the gap.
    fn state<T>(r: &Result<T>) -> String {
        match r {
            Ok(_) => "ok".to_string(),
            Err(e) => format!("skip: {e}"),
        }
    }
    let ffmpeg = install_ffmpeg(force);
    let bin = install_nemo_speech(force);
    let model = install_nemotron_model(force);
    let mut out = serde_json::Map::new();
    out.insert("ffmpeg".into(), json!(state(&ffmpeg)));
    out.insert("nemo-speech".into(), json!(state(&bin)));
    out.insert("model".into(), json!(state(&model)));
    let mut warnings: Vec<String> = Vec::new();
    if bin.is_err() || model.is_err() {
        warnings.push(
            "dictation needs both the runtime and the GGUF — `webrain install nemotron` again, or set WEBRAIN_ASR_BIN / WEBRAIN_ASR_MODEL".to_string(),
        );
    }
    if ffmpeg.is_err() {
        warnings.push(
            "no ffmpeg: the browser records webm/ogg, and the recognizer reads 16 kHz WAV — put ffmpeg on PATH or install it".to_string(),
        );
    }
    out.insert("warnings".into(), json!(warnings));
    Ok(Value::Object(out))
}

/// Download `url` into memory via the parallel chunked `download_to_file` (so
/// every `install_*` — obscura, chrome, ffmpeg, whisper, yt-dlp — gets the same
/// animated progress bar + honest per-chunk completion as the vision model).
/// Streams to a temp file in the cache dir, reads it back, removes it.
///
/// Public because `webrain install chat-ui` downloads an archive and hands the
/// bytes to the CLI, which is where the digest manifest lives.
pub fn download_bytes(url: &str) -> Result<Vec<u8>> {
    // Unique per-call temp name (pid + monotonic nonce): concurrent installs in
    // one process no longer collide, a stale sidecar from a *different* URL can't
    // be resumed, and a predictable PID-only path can't be symlink-attacked.
    static NONCE: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let tmp = std::env::temp_dir().join(format!(
        "webrain-dl-{}-{}",
        std::process::id(),
        NONCE.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    ));
    let _ = std::fs::remove_file(&tmp);
    download_to_file(url, &tmp)?;
    let bytes = std::fs::read(&tmp)?;
    // download_to_file leaves .part/.part.done/.ok sidecars — clean them all.
    let _ = std::fs::remove_file(&tmp);
    let _ = std::fs::remove_file(tmp.with_extension("part"));
    let _ = std::fs::remove_file(tmp.with_extension("part.done"));
    let _ = std::fs::remove_file(tmp.with_extension("ok"));
    Ok(bytes)
}

fn extract_zip(bytes: &[u8], dest: &Path) -> Result<()> {
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(bytes))?;
    for i in 0..zip.len() {
        let mut f = zip.by_index(i)?;
        let raw = f.name()?.replace('\\', "/");
        // Zip-slip guard: reject host-absolute paths (incl. Windows `C:/`
        // drive prefixes, which `Path::join` treats as absolute on Windows),
        // `..` traversal components, and any drive-prefixed component.
        if Path::new(&raw).is_absolute() || raw.split('/').any(|c| c == ".." || c.contains(':')) {
            anyhow::bail!("unsafe zip entry name: {raw:?}");
        }
        let out = dest.join(&raw);
        if f.is_dir() || raw.ends_with('/') {
            std::fs::create_dir_all(&out)?;
            continue;
        }
        if let Some(parent) = out.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let mut w = std::fs::File::create(&out)?;
        std::io::copy(&mut f, &mut w)?;
        #[cfg(unix)]
        if let Some(mode) = f.unix_mode() {
            // Preserve the archive's mode — CfT/whisper archives ship
            // `chrome`/`whisper-cli` as 0755; File::create alone (0644 & ~umask)
            // would leave them non-executable on Linux/macOS.
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&out, std::fs::Permissions::from_mode(mode));
        }
    }
    Ok(())
}

/// .zip via the zip crate; .tar.gz / .tar.xz via system `tar` (ships on all OS).
/// Public for the same reason as `download_bytes`: the chat UI archive.
pub fn extract_archive(bytes: &[u8], dest: &Path, fname: &str) -> Result<()> {
    std::fs::create_dir_all(dest)?;
    if fname.ends_with(".zip") {
        return extract_zip(bytes, dest);
    }
    let (flags, tmp) = if fname.ends_with(".tar.xz") {
        ("-xJf", dest.join("archive.tar.xz"))
    } else {
        ("-xzf", dest.join("archive.tar.gz"))
    };
    std::fs::write(&tmp, bytes)?;
    let status = std::process::Command::new("tar")
        .arg(flags)
        .arg(&tmp)
        .arg("-C")
        .arg(dest)
        .status()?;
    let _ = std::fs::remove_file(&tmp);
    if !status.success() {
        anyhow::bail!("tar {flags} failed for {fname}");
    }
    Ok(())
}

/// Download Chrome for Testing (agent-browser `install`). Skips if already
/// present unless `force`. Returns the binary path.
pub fn install_chrome(force: bool) -> Result<PathBuf> {
    if !force {
        if let Some(bin) = find_cft_chrome() {
            println!("Chrome for Testing already installed: {}", bin.display());
            return Ok(bin);
        }
    }
    let dir = browsers_dir();
    std::fs::create_dir_all(&dir)?;

    let raw = String::from_utf8(download_bytes(CFG_JSON_URL)?).context("CfT JSON is not UTF-8")?;
    let body: Value = serde_json::from_str(&raw).context("parse Chrome for Testing JSON")?;
    let version = body["channels"]["Stable"]["version"]
        .as_str()
        .context("no Stable version in CfT JSON")?;
    let url = body["channels"]["Stable"]["downloads"]["chrome"]
        .as_array()
        .and_then(|arr| {
            arr.iter()
                .find(|d| d["platform"].as_str() == Some(platform_key()))
        })
        .and_then(|d| d["url"].as_str())
        .context("no chrome download for this platform (cf. platform_key())")?;

    println!(
        "Downloading Chrome for Testing {version} ({})...",
        platform_key()
    );
    println!("  {url}");
    let bytes = download_bytes(url)?;
    let dest = dir.join(format!("chrome-{version}"));
    extract_zip(&bytes, &dest)?;
    // macOS ships "Google Chrome for Testing.app/Contents/MacOS/Google Chrome
    // for Testing" (not a bare `chrome`), so search for the platform exe name.
    let exe = if cfg!(target_os = "macos") {
        "Google Chrome for Testing".to_string()
    } else {
        bin_name("chrome")
    };
    find_named(&dest, &exe, 4).with_context(|| {
        format!(
            "chrome binary not found after extract in {}",
            dest.display()
        )
    })
}

// ---------------------------------------------------------------------------
// Watch bundle — self-contained `webrain watch` (mono packages, all OS).
// `webrain install watch` downloads ffmpeg(+ffprobe), yt-dlp, whisper-cli and
// a GGUF model into <browsers_dir>/tools/. watch auto-resolves bundled →
// WEBRAIN_*_BIN → PATH, so nothing has to be installed on the system PATH.
// ---------------------------------------------------------------------------

const BTBN_BASE: &str =
    "https://github.com/BtbN/FFmpeg-Builds/releases/latest/download/ffmpeg-master-latest";
const YTDLP_BASE: &str = "https://github.com/yt-dlp/yt-dlp/releases/latest/download";
const WHISPER_BIN_BASE: &str = "https://github.com/ggml-org/whisper.cpp/releases/latest/download";

/// Resolve a tool binary: <browsers_dir>/tools/<tool>/<bin> (bundled mono
/// package) else PATH. `webrain watch` uses this for ffmpeg/ffprobe/yt-dlp/
/// whisper-cli so the bundle is self-contained — no system install needed.
pub fn find_tool(tool: &str) -> Option<PathBuf> {
    let exe = bin_name(tool);
    let base = browsers_dir().join("tools");
    let own = base.join(tool).join(&exe);
    if own.is_file() {
        return Some(own);
    }
    // yt-dlp installs as yt-dlp_linux / yt-dlp_macos / yt-dlp.exe (not the
    // bare name) — check the platform variants too so the bundled binary is
    // found on every OS. ponytail: one match, mirror of install_ytdlp's names.
    let exe_variant = match (std::env::consts::OS, std::env::consts::ARCH) {
        ("windows", _) => None,
        ("linux", "aarch64") => Some("yt-dlp_linux_aarch64".to_string()),
        ("linux", _) => Some("yt-dlp_linux".to_string()),
        ("macos", _) => Some("yt-dlp_macos".to_string()),
        _ => None,
    };
    if tool == "yt-dlp" {
        if let Some(v) = exe_variant {
            let own_v = base.join(tool).join(&v);
            if own_v.is_file() {
                return Some(own_v);
            }
        }
    }
    // ffprobe rides in the ffmpeg dir (shared av DLLs).
    if tool == "ffprobe" {
        let in_ffmpeg = base.join("ffmpeg").join(&exe);
        if in_ffmpeg.is_file() {
            return Some(in_ffmpeg);
        }
    }
    std::env::var_os("PATH").and_then(|paths| {
        std::env::split_paths(&paths).find_map(|d| {
            let f = d.join(&exe);
            f.is_file().then_some(f)
        })
    })
}

fn make_executable(p: &Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(p, std::fs::Permissions::from_mode(0o755));
    }
    #[cfg(not(unix))]
    {
        let _ = p;
    }
}

/// Install yt-dlp (single-file binary) into tools/yt-dlp/.
fn install_ytdlp(force: bool) -> Result<PathBuf> {
    let (os, arch) = (std::env::consts::OS, std::env::consts::ARCH);
    let (name, url) = match (os, arch) {
        ("windows", _) => ("yt-dlp.exe", format!("{YTDLP_BASE}/yt-dlp.exe")),
        ("linux", "aarch64") => (
            "yt-dlp_linux_aarch64",
            format!("{YTDLP_BASE}/yt-dlp_linux_aarch64"),
        ),
        ("linux", _) => ("yt-dlp_linux", format!("{YTDLP_BASE}/yt-dlp_linux")),
        ("macos", _) => ("yt-dlp_macos", format!("{YTDLP_BASE}/yt-dlp_macos")),
        _ => anyhow::bail!("yt-dlp has no binary for {os}/{arch}"),
    };
    let dir = browsers_dir().join("tools").join("yt-dlp");
    std::fs::create_dir_all(&dir)?;
    let dest = dir.join(name);
    if !force && dest.exists() {
        println!("yt-dlp already installed: {}", dest.display());
        return Ok(dest);
    }
    println!("Downloading yt-dlp...");
    let bytes = download_bytes(&url)?;
    std::fs::write(&dest, &bytes)?;
    make_executable(&dest);
    println!("yt-dlp ready: {}", dest.display());
    Ok(dest)
}

/// Install ffmpeg + ffprobe (BtbN shared builds) into tools/ffmpeg/ — exe and
/// sibling av DLLs copied flat so both binaries resolve there.
fn install_ffmpeg(force: bool) -> Result<(PathBuf, PathBuf)> {
    let (os, arch) = (std::env::consts::OS, std::env::consts::ARCH);
    let asset = match (os, arch) {
        ("windows", _) => "win64-gpl.zip",
        ("linux", "aarch64") => "linuxarm64-gpl.tar.xz",
        ("linux", _) => "linux64-gpl.tar.xz",
        ("macos", "aarch64") => "macosarm64-gpl.tar.xz",
        ("macos", _) => "macos64-gpl.tar.xz",
        _ => anyhow::bail!("ffmpeg (BtbN) has no build for {os}/{arch}"),
    };
    let dir = browsers_dir().join("tools").join("ffmpeg");
    let ffmpeg = dir.join(bin_name("ffmpeg"));
    let ffprobe = dir.join(bin_name("ffprobe"));
    if !force && ffmpeg.exists() && ffprobe.exists() {
        println!("ffmpeg + ffprobe already installed");
        return Ok((ffmpeg, ffprobe));
    }
    println!("Downloading ffmpeg ({asset})...");
    let bytes = download_bytes(&format!("{BTBN_BASE}-{asset}"))?;
    let work = dir.join("_extract");
    let _ = std::fs::remove_dir_all(&work);
    extract_archive(&bytes, &work, asset)?;
    let ffmpeg_src = find_named(&work, &bin_name("ffmpeg"), 4)
        .with_context(|| "ffmpeg not found after extract")?;
    // Copy the whole bin/ dir flat — BtbN is a shared build (avcodec-*.dll etc.)
    // that ffprobe needs alongside ffmpeg.exe.
    let bin_dir = ffmpeg_src
        .parent()
        .context("ffmpeg extract dir")?
        .to_path_buf();
    std::fs::create_dir_all(&dir)?;
    for e in std::fs::read_dir(&bin_dir)? {
        let e = e?;
        let p = e.path();
        if p.is_file() {
            // Propagate: a failed DLL copy (Windows avcodec-*.dll) must not
            // silently produce a broken install reported as "ok".
            std::fs::copy(&p, dir.join(p.file_name().unwrap()))?;
        }
    }
    let _ = std::fs::remove_dir_all(&work);
    make_executable(&ffmpeg);
    make_executable(&ffprobe);
    println!("ffmpeg ready: {}", ffmpeg.display());
    println!("ffprobe ready: {}", ffprobe.display());
    Ok((ffmpeg, ffprobe))
}

/// Install whisper-cli (whisper.cpp prebuilt) into tools/whisper/. macOS ships
/// no prebuilt — PATH (brew install whisper-cpp) is the fallback there.
fn install_whisper_bin(force: bool) -> Result<PathBuf> {
    let (os, arch) = (std::env::consts::OS, std::env::consts::ARCH);
    let asset = match (os, arch) {
        ("windows", "x86_64") => "whisper-bin-x64.zip",
        ("windows", _) => "whisper-bin-Win32.zip",
        ("linux", "aarch64") => "whisper-bin-ubuntu-arm64.tar.gz",
        ("linux", _) => "whisper-bin-ubuntu-x64.tar.gz",
        _ => anyhow::bail!(
            "whisper.cpp ships no {} prebuilt — install whisper-cli via PATH (macOS: `brew install whisper-cpp`) or set WEBRAIN_WHISPER_BIN",
            if os == "macos" {
                "macOS"
            } else {
                "this-platform"
            }
        ),
    };
    let dir = browsers_dir().join("tools").join("whisper-cli");
    let dest = dir.join(bin_name("whisper-cli"));
    if !force && dest.exists() {
        println!("whisper-cli already installed: {}", dest.display());
        return Ok(dest);
    }
    println!("Downloading whisper-cli ({asset})...");
    let bytes = download_bytes(&format!("{WHISPER_BIN_BASE}/{asset}"))?;
    let work = dir.join("_extract");
    let _ = std::fs::remove_dir_all(&work);
    extract_archive(&bytes, &work, asset)?;
    let src = find_named(&work, &bin_name("whisper-cli"), 4)
        .with_context(|| "whisper-cli not found after extract")?;
    // Copy the whole release dir flat — whisper-cli loads whisper.dll / ggml.dll
    // / a ggml-cpu-*.dll backend from its OWN directory at runtime.
    let src_dir = src
        .parent()
        .context("whisper-cli extract dir")?
        .to_path_buf();
    std::fs::create_dir_all(&dir)?;
    for e in std::fs::read_dir(&src_dir)? {
        let e = e?;
        let p = e.path();
        if p.is_file() {
            // Propagate: whisper.dll/ggml-cpu-*.dll must land or the install fails.
            std::fs::copy(&p, dir.join(p.file_name().unwrap()))?;
        }
    }
    let _ = std::fs::remove_dir_all(&work);
    make_executable(&dest);
    println!("whisper-cli ready: {}", dest.display());
    Ok(dest)
}

/// Format a byte count as human-readable (B/KB/MB/GB).
fn human_bytes(n: u64) -> String {
    let units = ["B", "KB", "MB", "GB"];
    let mut v = n as f64;
    let mut u = 0;
    while v >= 1024.0 && u < units.len() - 1 {
        v /= 1024.0;
        u += 1;
    }
    if u == 0 {
        format!("{v:.0} {}", units[u])
    } else {
        format!("{v:.1} {}", units[u])
    }
}

/// Parse an HTTP validator that carries a SHA-256. Hugging Face's Xet bridge
/// sends `X-Linked-ETag: "<hex>"`; Git LFS uses `"sha256:<hex>"`. Anything
/// else (weak Etags, multipart Etags) is ignored rather than misread.
fn sha256_from_etag(v: &str) -> Option<String> {
    let t = v.trim().trim_matches('"');
    let t = t.strip_prefix("W/").unwrap_or(t).trim_matches('"');
    let t = t.strip_prefix("sha256:").unwrap_or(t);
    (t.len() == 64 && t.bytes().all(|c| c.is_ascii_hexdigit())).then(|| t.to_ascii_lowercase())
}

/// Parse the total size out of `Content-Range: bytes a-b/total`.
fn content_range_total<B>(resp: &ureq::http::Response<B>) -> Option<u64> {
    resp.headers()
        .get("Content-Range")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.rsplit('/').next())
        .and_then(|v| v.parse().ok())
}

/// The SHA-256 a CDN advertises for the linked file, if any.
///
/// Only `X-Linked-ETag` (Hugging Face's LFS digest) or an ETag that explicitly
/// names the algorithm are trusted. A CDN's bare ETag is often a Xet/storage
/// key, not SHA-256 — trusting it fails a good download with a bogus mismatch.
fn etag_sha256<B>(resp: &ureq::http::Response<B>) -> Option<String> {
    if let Some(v) = resp
        .headers()
        .get("X-Linked-ETag")
        .and_then(|v| v.to_str().ok())
        && let Some(sha) = sha256_from_etag(v)
    {
        return Some(sha);
    }
    let etag = resp.headers().get("ETag").and_then(|v| v.to_str().ok())?;
    etag.contains("sha256:")
        .then(|| sha256_from_etag(etag))
        .flatten()
}

/// Streaming SHA-256 of a file (256 KiB buffer, no whole-file allocation).
fn sha256_file(path: &Path) -> Result<String> {
    use sha2::{Digest, Sha256};
    use std::io::Read;
    let mut f = std::fs::File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 256 * 1024];
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    let digest = hasher.finalize();
    Ok(digest.iter().map(|b| format!("{b:02x}")).collect())
}

/// Read an overridable env integer, clamped so a typo can't spawn 10k threads
/// or make a chunk smaller than a packet.
fn env_knob(name: &str, default: u64, min: u64, max: u64) -> u64 {
    std::env::var(name)
        .ok()
        .and_then(|v| v.trim().parse::<u64>().ok())
        .unwrap_or(default)
        .clamp(min, max)
}

/// One portable progress line for every installer download. ASCII only (`#`/`-`)
/// and `\r` redraws with trailing-space clearing: no ANSI escapes, no Unicode
/// blocks, so Windows cmd, PowerShell, macOS Terminal and Linux terminals all
/// render the same bar. `finish` writes the final newline.
#[derive(Default)]
struct StatusLine {
    last_len: usize,
}

impl StatusLine {
    fn draw(&mut self, text: &str) {
        use std::io::Write as _;
        print!("\r{text}");
        if self.last_len > text.len() {
            print!("{}", " ".repeat(self.last_len - text.len()));
        }
        let _ = std::io::stdout().flush();
        self.last_len = text.len();
    }

    fn finish(&mut self, text: &str) {
        self.draw(text);
        println!();
        self.last_len = 0;
    }
}

/// `[##########----------]  50%  12.3 MB / 24.6 MB  [ 2.1 MiB/s]`.
/// `rate` is MiB/s; `total=None` (no Content-Length) shows bytes and `--%`.
fn progress_text(done: u64, total: Option<u64>, rate: f64) -> String {
    const W: usize = 28;
    match total.filter(|t| *t > 0) {
        Some(total) => {
            let pct = ((done as f64 / total as f64) * 100.0).min(100.0) as u64;
            let filled = ((pct as usize) * W / 100).min(W);
            let bar = format!("{}{}", "#".repeat(filled), "-".repeat(W - filled));
            format!(
                "  [{bar}] {pct:>3}%  {} / {}  [{rate:>5.1} MiB/s]",
                human_bytes(done),
                human_bytes(total)
            )
        }
        None => format!(
            "  [{}]  --%  {}  [{rate:>5.1} MiB/s]",
            "-".repeat(W),
            human_bytes(done)
        ),
    }
}

/// Fallback for servers that ignore Range (GitHub API JSON etc.): one plain GET
/// streamed to `<dest>.part`, length/checksum-verified, then renamed. Never
/// leaves a partial file under the final name (an old version wrote `dest`
/// directly, so a killed plain download looked installed to `vision_local`).
fn download_plain(url: &str, dest: &Path, expected_sha: Option<&str>) -> Result<()> {
    use std::io::{Read, Write};
    let part = dest.with_extension("part");
    let ok = dest.with_extension("ok");
    let resp = ureq::get(url)
        .header("User-Agent", "webrain")
        .call()
        .with_context(|| format!("GET {url}"))?;
    let status = resp.status().as_u16();
    if status != 200 {
        anyhow::bail!("{url}: plain GET returned HTTP {status}");
    }
    let total = resp
        .headers()
        .get("Content-Length")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.parse::<u64>().ok());
    let name = url.rsplit('/').next().unwrap_or(url).to_string();
    let mut body = resp.into_body().into_reader();
    let mut file = std::fs::File::create(&part)?;
    let mut done: u64 = 0;
    let mut last: i64 = -1;
    let mut last_done = 0u64;
    let mut last_t = std::time::Instant::now();
    let mut status = StatusLine::default();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = body.read(&mut buf)?;
        if n == 0 {
            break;
        }
        done += n as u64;
        file.write_all(&buf[..n])?;
        let pct = total
            .filter(|t| *t > 0)
            .map(|t| ((done as f64 / t as f64) * 100.0) as i64)
            .unwrap_or(-1);
        if pct != last || done.saturating_sub(last_done) >= 512 * 1024 {
            let dt = last_t.elapsed().as_secs_f64().max(1e-6);
            let rate = done.saturating_sub(last_done) as f64 / dt / 1048576.0;
            status.draw(&progress_text(done, total, rate));
            last_done = done;
            last_t = std::time::Instant::now();
            last = pct;
        }
    }
    status.finish(&progress_text(done, total, 0.0));
    let _ = std::io::stdout().flush();
    if let Some(t) = total
        && done != t
    {
        let _ = std::fs::remove_file(&part);
        anyhow::bail!("{name}: short plain download ({done}/{t} bytes)");
    }
    if let Some(exp) = expected_sha {
        let got = sha256_file(&part)?;
        if !got.eq_ignore_ascii_case(exp) {
            let _ = std::fs::remove_file(&part);
            anyhow::bail!(
                "{name}: checksum mismatch (expected {exp}, got {got}) — discarded the corrupt file"
            );
        }
    }
    std::fs::rename(&part, dest)?;
    let marker = expected_sha
        .map(|h| format!("sha256:{h}"))
        .unwrap_or_else(|| "ok".to_string());
    std::fs::write(&ok, marker)?;
    Ok(())
}

/// Download a URL to `dest` in **parallel Range chunks** (the vision model is
/// ~1.8 GiB; a single connection to HF/CDN throttles to ~KB/s, N parallel GETs
/// multiply throughput). Downloads to `<dest>.part` then renames on success.
///
/// **Completion is tracked per-chunk, not by file size** — pre-allocating the
/// `.part` (set_len) makes its length == total even when empty, so a length
/// check would "resume" a file of zeros. Each finished chunk appends its index
/// to `<dest>.part.done`; the file is renamed ONLY when every chunk is marked,
/// and a `<dest>.ok` marker (not size) proves a dest is genuinely complete.
/// A killed run therefore resumes the missing chunks instead of faking success.
fn download_to_file(url: &str, dest: &Path) -> Result<()> {
    use std::io::Write;
    use std::sync::Arc;
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::Duration;

    let part = dest.with_extension("part");
    let sidecar = dest.with_extension("part.done");
    let ok = dest.with_extension("ok");
    let name = url.rsplit('/').next().unwrap_or(url).to_string();
    let timeout_secs = env_knob("WEBRAIN_FETCH_TIMEOUT_SECS", 60, 5, 600);
    // One keep-alive agent shared by the probe and EVERY chunk: the old code
    // built a fresh Agent per chunk (and per retry), paying a TCP+TLS handshake
    // each time and losing ureq's connection pool.
    //
    // NO global/whole-request budget: on a slow link a legitimate 88 MB chunk
    // can take far longer than any fixed total (that is exactly how a 300 s
    // global budget failed an install at 100%). Detect a DEAD peer instead:
    // bounded connect, bounded first-byte, and a per-read idle timeout that
    // restarts for every successful read.
    let agent = Arc::new(ureq::Agent::new_with_config(
        ureq::config::Config::builder()
            .timeout_connect(Some(Duration::from_secs(30)))
            .timeout_recv_response(Some(Duration::from_secs(timeout_secs)))
            .timeout_per_read(Some(Duration::from_secs(timeout_secs)))
            .build(),
    ));
    // A no-redirect agent used only to read the ORIGINAL response's
    // X-Linked-ETag: Hugging Face's 302 carries the LFS SHA-256, while the CDN's
    // final 206 exposes a Xet-hash ETag (different value) instead.
    let meta_agent = ureq::Agent::new_with_config(
        ureq::config::Config::builder()
            .max_redirects(0)
            .max_redirects_will_error(false)
            .timeout_connect(Some(Duration::from_secs(30)))
            .timeout_recv_response(Some(Duration::from_secs(timeout_secs)))
            .timeout_per_read(Some(Duration::from_secs(timeout_secs)))
            .build(),
    );

    // Probe total size + the SHA-256 the server publishes (HF X-Linked-ETag),
    // with a 1-byte Range. Retry: a transient probe failure must not abort a
    // multi-GB install.
    let mut last_probe_err: Option<String> = None;
    let mut probe = None;
    for attempt in 0..3 {
        match agent
            .get(url)
            .header("User-Agent", "webrain")
            .header("Range", "bytes=0-0")
            .call()
        {
            Ok(p) => {
                probe = Some(p);
                break;
            }
            Err(e) => {
                last_probe_err = Some(e.to_string());
                std::thread::sleep(Duration::from_millis(500 * (attempt + 1)));
            }
        }
    }
    let mut probe = probe.ok_or_else(|| {
        anyhow::anyhow!(
            "probe {url}: {}",
            last_probe_err.unwrap_or_else(|| "unknown error".into())
        )
    })?;
    // A redirect can drop the Range header (HF -> CDN does, intermittently):
    // the probe then returns 200 with the full body. Re-issue the probe against
    // the FINAL uri so chunks are Range requests to the CDN directly — that
    // both restores 206 and saves N redirect round-trips per download.
    use ureq::ResponseExt;
    let final_url = probe.get_uri().to_string();
    let mut range_ok = probe.status() == 206;
    let mut total = content_range_total(&probe);
    let mut expected_sha = etag_sha256(&probe);
    // The final CDN response's ETag can be a Xet hash; ask the original URL
    // (without following) for the LFS SHA-256 before falling back to no check.
    if expected_sha.is_none()
        && let Ok(hop) = meta_agent
            .get(url)
            .header("User-Agent", "webrain")
            .header("Range", "bytes=0-0")
            .call()
    {
        expected_sha = etag_sha256(&hop);
    }
    if !range_ok {
        if let Ok(p2) = agent
            .get(&final_url)
            .header("User-Agent", "webrain")
            .header("Range", "bytes=0-0")
            .call()
        {
            range_ok = p2.status() == 206;
            total = content_range_total(&p2).or(total);
            expected_sha = etag_sha256(&p2).or(expected_sha);
            probe = p2;
        }
    }
    // A 200 probe still tells us the size, which lets the skip/reconcile checks
    // below avoid re-downloading a complete file even when Range is unavailable.
    let total = total.or_else(|| {
        probe
            .headers()
            .get("Content-Length")
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.parse::<u64>().ok())
    });

    // Server ignored Range (e.g. GitHub API JSON) — plain single-stream copy.
    let Some(total) = total else {
        return download_plain(url, dest, expected_sha.as_deref());
    };

    // Genuinely complete: `.ok` marker + dest + server-reported size. If the
    // marker carries a SHA-256 and the server now advertises a different one,
    // treat it as an upstream change even when the size is unchanged.
    if ok.exists() && dest.exists() {
        let have = std::fs::metadata(dest).map(|m| m.len()).unwrap_or(0);
        let marker = std::fs::read_to_string(&ok).unwrap_or_default();
        let hash_changed = marker.strip_prefix("sha256:").is_some_and(|m| {
            expected_sha
                .as_deref()
                .is_some_and(|e| !m.eq_ignore_ascii_case(e))
        });
        if have == total && !hash_changed {
            println!("  ✓ {name}: {} (already complete)", human_bytes(total));
            return Ok(());
        }
        let _ = std::fs::remove_file(&ok);
        let why = if hash_changed {
            "upstream checksum changed".to_string()
        } else {
            format!(
                "upstream changed ({} → {})",
                human_bytes(have),
                human_bytes(total)
            )
        };
        println!("  ↑ {name}: {why}");
    }

    // A complete dest without a marker (older build, manual copy): verify the
    // size (and the SHA-256 when the server publishes one) instead of blindly
    // re-downloading gigabytes.
    if !ok.exists() && dest.exists() {
        let have = std::fs::metadata(dest).map(|m| m.len()).unwrap_or(0);
        if have == total {
            let trusted = match expected_sha.as_deref() {
                Some(exp) => sha256_file(dest)?.eq_ignore_ascii_case(exp),
                None => true,
            };
            if trusted {
                let marker = expected_sha
                    .as_deref()
                    .map(|h| format!("sha256:{h}"))
                    .unwrap_or_else(|| "ok".to_string());
                std::fs::write(&ok, marker)?;
                println!(
                    "  ✓ {name}: {} (already complete, marker restored)",
                    human_bytes(total)
                );
                return Ok(());
            }
            let _ = std::fs::remove_file(dest);
        }
    }

    // Range unavailable for this origin: skip/reconcile is done, so the only
    // correct path left is one plain stream.
    if !range_ok {
        return download_plain(url, dest, expected_sha.as_deref());
    }

    // Resume loss is bounded by one chunk. A fixed 8 workers meant 1/8 of the
    // file (~177 MB for a 1.4 GB model) could be redone after a kill; a 32 MB
    // chunk target + up to 16 workers keeps more progress and shortens the
    // slowest-chunk tail. Both knobs are env-overridable for slow links / CI.
    let target_chunk = env_knob("WEBRAIN_DL_CHUNK_MB", 32, 1, 256) * 1024 * 1024;
    let max_workers = env_knob("WEBRAIN_DL_WORKERS", 16, 1, 64) as usize;
    let chunk_count = total.div_ceil(target_chunk).max(1);
    let workers = (chunk_count as usize).min(max_workers).max(1);
    let chunk = total.div_ceil(workers as u64);
    let done = Arc::new(AtomicU64::new(0));
    let completed = Arc::new(Mutex::new(std::collections::HashSet::<u64>::new()));
    // Counts workers that have RETURNED (success or failure) so the progress
    // loop can terminate even when done never reaches total (a failed chunk
    // would otherwise spin the loop forever at 120 ms).
    let finished = Arc::new(AtomicU64::new(0));

    // The sidecar must identify the chunk geometry: an index is only
    // meaningful for the (chunk size, worker count) that produced it. A
    // default/knob change would otherwise map old indices onto different byte
    // ranges and silently corrupt the merged file.
    let layout = format!("webrain-v1 chunk={chunk} total={total} workers={workers}");
    // Recover completed chunks from a prior run's sidecar (true resume).
    if let Ok(s) = std::fs::read_to_string(&sidecar) {
        let mut lines = s.lines();
        let header_ok = lines.next().map(str::trim) == Some(layout.as_str());
        let mut recovered_set = std::collections::HashSet::<u64>::new();
        if header_ok {
            for line in lines {
                if let Ok(i) = line.trim().parse::<u64>()
                    && i < workers as u64
                {
                    recovered_set.insert(i);
                }
            }
        } else {
            let _ = std::fs::remove_file(&sidecar);
        }
        *completed.lock().unwrap() = recovered_set;
    }
    let recovered = completed.lock().unwrap().len() as u64;
    done.store(recovered * chunk, Ordering::Relaxed);

    // The .part is pre-allocated so parallel chunks can write at any offset;
    // empty regions are fine because only marked chunks are trusted.
    if !part.exists() {
        let f = std::fs::OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(false) // pre-allocated .part: never truncate parallel chunks
            .open(&part)?;
        f.set_len(total)?;
    }
    let t0 = std::time::Instant::now();
    let fetch_url = final_url;

    let handles: Vec<_> = (0..workers)
        .filter(|w| !completed.lock().unwrap().contains(&(*w as u64))) // skip recovered
        .map(|w| {
            let start = w as u64 * chunk;
            let end = (start + chunk - 1).min(total - 1);
            let url = fetch_url.clone();
            let part = part.to_path_buf();
            let sidecar = sidecar.to_path_buf();
            let done = Arc::clone(&done);
            let completed = Arc::clone(&completed);
            let finished = Arc::clone(&finished);
            let agent = Arc::clone(&agent);
            let layout = layout.clone();
            std::thread::spawn(move || -> Result<()> {
                let mut last_err = None;
                for attempt in 0..3 {
                    match fetch_chunk(&agent, &url, &part, start, end, &done) {
                        Ok(()) => {
                            // mark chunk done + persist, so a kill resumes here
                            let mut c = completed.lock().unwrap();
                            c.insert(w as u64);
                            let body = c
                                .iter()
                                .map(|i| i.to_string())
                                .collect::<Vec<_>>()
                                .join("\n");
                            let _ = std::fs::write(&sidecar, format!("{layout}\n{body}"));
                            finished.fetch_add(1, Ordering::Relaxed);
                            return Ok(());
                        }
                        Err(e) => last_err = Some(e), // transient drop -> retry
                    }
                    std::thread::sleep(std::time::Duration::from_millis(500 * (attempt + 1)));
                }
                finished.fetch_add(1, Ordering::Relaxed);
                Err(last_err.unwrap_or_else(|| anyhow::anyhow!("chunk {start}-{end} failed")))
            })
        })
        .collect();

    // Portable single-line progress: ASCII bar + percent, redrawn in place.
    let mut status = StatusLine::default();
    let mut last_pct: i64 = -1;
    let mut last_done = 0u64;
    let spawned = handles.len() as u64;
    let mut last_t = std::time::Instant::now();
    let mut connecting = true;
    loop {
        let d = done.load(Ordering::Relaxed);
        let pct = if total > 0 {
            (d as f64 / total as f64 * 100.0) as i64
        } else {
            0
        };
        let dt = last_t.elapsed().as_secs_f64().max(1e-6);
        let rate = (d.saturating_sub(last_done)) as f64 / dt / 1048576.0;
        if d > 0 && connecting {
            connecting = false;
        }
        if connecting {
            status.draw(&format!("  Connecting...  [{workers} parallel chunks]"));
        } else if pct != last_pct || rate >= 0.5 {
            status.draw(&progress_text(d, Some(total), rate));
        }
        last_done = d;
        last_t = std::time::Instant::now();
        last_pct = pct;
        // Bail when all bytes arrived OR every worker has returned — a chunk
        // that permanently failed (3 retries) would otherwise spin forever.
        if d >= total || finished.load(Ordering::Relaxed) >= spawned {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(120));
    }
    status.finish(&progress_text(
        done.load(Ordering::Relaxed),
        Some(total),
        0.0,
    ));
    // The progress loop breaks when done >= total; join the workers and verify
    // EVERY chunk actually completed (sidecar count) before trusting the file.
    let mut first_err: Option<anyhow::Error> = None;
    for h in handles {
        match h.join() {
            Ok(Ok(())) => {}
            Ok(Err(e)) => {
                if first_err.is_none() {
                    first_err = Some(e);
                }
            }
            Err(_) => {
                if first_err.is_none() {
                    first_err = Some(anyhow::anyhow!("download worker panicked"));
                }
            }
        }
    }
    if let Some(e) = first_err {
        if e.to_string().contains("Range ignored") {
            // The CDN answered a Range request with the whole body; a chunked
            // merge cannot be trusted. Re-download as one stream (slow but
            // correct), then write the completion marker the chunk path would.
            print!("\r  {name}: CDN ignored Range - falling back to a single stream\n");
            let _ = std::io::stdout().flush();
            let _ = std::fs::remove_file(&part);
            let _ = std::fs::remove_file(&sidecar);
            download_plain(url, dest, expected_sha.as_deref())?;
            return Ok(());
        }
        return Err(e);
    }
    let completed_count = completed.lock().unwrap().len();
    if completed_count < workers {
        anyhow::bail!("incomplete download: {completed_count}/{workers} chunks done for {name}");
    }
    // A merge can be byte-complete and still wrong when a CDN serves corrupt
    // chunks. Verify against the server-published SHA-256 before renaming: a
    // wrong model must never become visible to `vision_local`, which only
    // checks that the file exists.
    if let Some(exp) = expected_sha.as_deref() {
        let got = sha256_file(&part)?;
        if !got.eq_ignore_ascii_case(exp) {
            let _ = std::fs::remove_file(&part);
            let _ = std::fs::remove_file(&sidecar);
            anyhow::bail!(
                "{name}: checksum mismatch (expected {exp}, got {got}) — discarded the corrupt .part; rerun the install"
            );
        }
    }
    print!(
        "\r  {name}: {} in {:.1}s\n",
        human_bytes(total),
        t0.elapsed().as_secs_f64()
    );
    let _ = std::io::stdout().flush();

    std::fs::rename(&part, dest)?;
    // `.ok` marker is the ONLY proof a dest is complete (not file length); it
    // carries the SHA-256 when the server gave us one.
    let marker = expected_sha
        .as_deref()
        .map(|h| format!("sha256:{h}"))
        .unwrap_or_else(|| "ok".to_string());
    std::fs::write(&ok, marker)?;
    let _ = std::fs::remove_file(&sidecar);
    Ok(())
}

/// One parallel Range chunk: GET `bytes=start-end`, write at the file offset.
/// `done` is bumped per-read so the progress line moves live (not only when a
/// whole multi-MB chunk completes).
fn fetch_chunk(
    agent: &ureq::Agent,
    url: &str,
    path: &std::path::Path,
    start: u64,
    end: u64,
    done: &std::sync::atomic::AtomicU64,
) -> Result<()> {
    use std::io::{Read, Seek, Write};
    use std::sync::atomic::Ordering;
    // The caller shares one keep-alive Agent across all chunks/retries; its
    // global timeout is set once in `download_to_file` (WEBRAIN_FETCH_TIMEOUT_SECS).
    let resp = agent
        .get(url)
        .header("User-Agent", "webrain")
        .header("Range", &format!("bytes={start}-{end}"))
        .call()
        .with_context(|| format!("GET {url} chunk {start}-{end}"))?;
    // A Range request that comes back 200 means the server sent the WHOLE file.
    // Writing that at a chunk offset corrupts the merge (and the progress byte
    // counter jumps past the total, wedging the joins) — refuse, let the caller
    // fall back to a single stream.
    let status = resp.status().as_u16();
    if status != 206 {
        anyhow::bail!("{url}: Range ignored for bytes {start}-{end} (HTTP {status})");
    }
    let expected = end - start + 1;
    let content_range = resp
        .headers()
        .get("Content-Range")
        .and_then(|v| v.to_str().ok())
        .map(str::to_string);
    match content_range.as_deref() {
        Some(cr) => {
            let ok = cr
                .strip_prefix("bytes ")
                .and_then(|rest| rest.split_once('/'))
                .and_then(|(range, _)| range.split_once('-'))
                .and_then(|(a, b)| Some((a.parse::<u64>().ok()?, b.parse::<u64>().ok()?)));
            match ok {
                Some((a, b)) if a == start && b == end => {}
                _ => anyhow::bail!("{url}: unexpected Content-Range {cr:?} for {start}-{end}"),
            }
        }
        None => anyhow::bail!("{url}: missing Content-Range for bytes {start}-{end}"),
    }
    let mut body = resp.into_body().into_reader();
    let mut file = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(path)?;
    file.seek(std::io::SeekFrom::Start(start))?;
    let mut buf = [0u8; 256 * 1024];
    let mut written = 0u64;
    loop {
        let k = body.read(&mut buf)?;
        if k == 0 {
            break;
        }
        if written + k as u64 > expected {
            anyhow::bail!(
                "{url}: chunk {start}-{end} sent {} bytes, capped at {expected}",
                written + k as u64
            );
        }
        file.write_all(&buf[..k])?;
        written += k as u64;
        done.fetch_add(k as u64, Ordering::Relaxed);
    }
    if written != expected {
        anyhow::bail!("{url}: short chunk {start}-{end}: {written}/{expected} bytes");
    }
    Ok(())
}

/// Latest llama.cpp CPU release (tag, asset name) per OS/arch — always
/// current, no pinned version to rot. CPU builds are small (~10-18 MB).
fn llama_cpp_release() -> Result<(String, String)> {
    let resp = ureq::get(LLAMA_RELEASES_API)
        .header("User-Agent", "webrain")
        .call()
        .with_context(|| "GET llama.cpp latest release")?;
    let v: Value = resp.into_body().read_json()?;
    let tag = v["tag_name"]
        .as_str()
        .context("llama.cpp tag_name")?
        .to_string();
    let suffix = match (std::env::consts::OS, std::env::consts::ARCH) {
        ("windows", "x86_64") => "win-cpu-x64.zip",
        ("windows", _) => "win-cpu-arm64.zip",
        ("linux", "aarch64") => "ubuntu-arm64.tar.gz",
        ("linux", _) => "ubuntu-x64.tar.gz",
        ("macos", "aarch64") => "macos-arm64.tar.gz",
        ("macos", _) => "macos-x64.tar.gz",
        _ => anyhow::bail!(
            "llama.cpp has no CPU build for {}/{}",
            std::env::consts::OS,
            std::env::consts::ARCH
        ),
    };
    let name = v["assets"]
        .as_array()
        .context("llama.cpp assets")?
        .iter()
        .find_map(|a| {
            a["name"]
                .as_str()
                .filter(|n| n.ends_with(suffix))
                .map(str::to_string)
        })
        .with_context(|| format!("no `{suffix}` asset in llama.cpp {tag}"))?;
    let url = format!("https://github.com/ggml-org/llama.cpp/releases/download/{tag}/{name}");
    Ok((name, url))
}

/// Copy a whole tree into one flat dir — llama.cpp/whisper releases nest their
/// binaries + sibling DLLs under a `bin/` folder; both need to sit together.
fn copy_flat(src: &Path, dest: &Path) -> Result<()> {
    for e in std::fs::read_dir(src)? {
        let e = e?;
        let p = e.path();
        if p.is_dir() {
            copy_flat(&p, dest)?;
        } else if let Some(name) = p.file_name() {
            let _ = std::fs::copy(&p, dest.join(name));
        }
    }
    Ok(())
}

/// Install llama-server (llama.cpp, CPU build) into tools/llama-server/ — the
/// local vision runner, the whisper-cli analog for the vision path.
fn install_llama_server(force: bool) -> Result<PathBuf> {
    let dir = browsers_dir().join("tools").join("llama-server");
    std::fs::create_dir_all(&dir)?;
    let exe = dir.join(bin_name("llama-server"));
    if !force && exe.exists() {
        println!("llama-server already installed: {}", exe.display());
        return Ok(exe);
    }
    let (name, url) = llama_cpp_release()?;
    println!("Downloading llama.cpp ({name})...");
    let tmp = dir.join("_dl");
    download_to_file(&url, &tmp)?;
    let bytes = std::fs::read(&tmp)?;
    let _ = std::fs::remove_file(&tmp);
    let work = dir.join("_extract");
    let _ = std::fs::remove_dir_all(&work);
    std::fs::create_dir_all(&work)?;
    extract_archive(&bytes, &work, &name)?;
    copy_flat(&work, &dir)?;
    let _ = std::fs::remove_dir_all(&work);
    if !exe.exists() {
        anyhow::bail!("llama-server not found after extract");
    }
    make_executable(&exe);
    println!("llama-server ready: {}", exe.display());
    Ok(exe)
}

/// Download one catalog model + its mmproj into `vision/<id>/`. No exists()
/// short-circuit: a truncated file must be re-validated, never trusted.
fn install_one_vision_model(m: &VisionModel) -> Result<(PathBuf, PathBuf)> {
    let dir = browsers_dir().join("vision").join(m.id);
    std::fs::create_dir_all(&dir)?;
    let model = dir.join(m.file);
    let mmproj = dir.join(m.mmproj);
    for (n, (file, dest)) in [(m.file, &model), (m.mmproj, &mmproj)]
        .into_iter()
        .enumerate()
    {
        let url = format!("https://huggingface.co/{}/resolve/main/{file}", m.repo);
        println!("[{}/2] {} / {file}", n + 1, m.id);
        // download_to_file re-validates against the server every run: probes the
        // total size, skips a genuinely-complete file, resumes a .part, and
        // re-downloads when the upstream size changed (that IS `--model-update`).
        download_to_file(&url, dest)?;
    }
    Ok((model, mmproj))
}

/// `webrain install vision [--model ID] [--model-update]` — llama-server plus
/// one catalog model. `update` re-checks only the model files against Hugging
/// Face, leaving the server alone.
pub fn install_vision(model_id: &str, update: bool) -> Result<Value> {
    let Some(m) = vision_model(model_id) else {
        anyhow::bail!(
            "unknown vision model `{model_id}` — choose one of:\n{}",
            vision_model_choices()
        );
    };
    if update {
        let (model, mmproj) = install_one_vision_model(m)?;
        return Ok(json!({
            "model": m.id,
            "model_file": model.display().to_string(),
            "mmproj": mmproj.display().to_string(),
            "checked": "hugging face",
        }));
    }
    let server = match install_llama_server(false) {
        Ok(p) => format!("ok: {}", p.display()),
        Err(e) => format!("skip: {e}"),
    };
    let model = match install_one_vision_model(m) {
        Ok(_) => format!("ok: {}", m.id),
        // A failed model download is NOT a skip. Reporting it as one printed
        // `"model": "skip: probe https://…404"` and exited 0, so a wrong
        // filename looked like a deliberate no-op instead of a broken install.
        Err(e) => anyhow::bail!("vision model `{}` not installed: {e:#}", m.id),
    };
    Ok(json!({"llama-server": server, "model": model}))
}

/// `webrain uninstall vision [--model ID | --all]`. Also clears the legacy flat
/// files that an older single-model install left in `vision/`.
pub fn uninstall_vision(model_id: Option<&str>) -> Result<Value> {
    let root = browsers_dir().join("vision");
    let Some(id) = model_id else {
        if root.exists() {
            std::fs::remove_dir_all(&root)?;
        }
        return Ok(json!({"removed": root.display().to_string(), "all": true}));
    };
    if vision_model(id).is_none() {
        anyhow::bail!(
            "unknown vision model `{id}` — choose one of:\n{}",
            vision_model_choices()
        );
    }
    let dir = root.join(id);
    if dir.exists() {
        std::fs::remove_dir_all(&dir)?;
    }
    if id == DEFAULT_VISION_ID {
        for f in [VISION_MODEL, VISION_MMPROJ] {
            let p = root.join(f);
            let _ = std::fs::remove_file(p.with_extension("ok"));
            let _ = std::fs::remove_file(&p);
        }
    }
    Ok(json!({"removed": dir.display().to_string()}))
}

/// Bundled local vision stack, if installed — `webrain install vision` (the
/// whisper analog): returns (llama-server, model, mmproj).
/// `WEBRAIN_LLAMA_SERVER` points at a different llama-server binary (e.g. a
/// CUDA/Vulkan build, which then gets `-ngl 99` automatically);
/// `WEBRAIN_VISION_MODEL` picks which installed model to load — default is the
/// legacy 2B, else whatever is installed.
pub fn vision_local() -> Option<(PathBuf, PathBuf, PathBuf)> {
    let server = std::env::var("WEBRAIN_LLAMA_SERVER")
        .ok()
        .map(PathBuf::from)
        .filter(|p| p.is_file())
        .or_else(|| find_tool("llama-server"))?;
    let root = browsers_dir().join("vision");
    let want = std::env::var("WEBRAIN_VISION_MODEL")
        .ok()
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| DEFAULT_VISION_ID.to_string());
    let installed = |id: &str| {
        let m = vision_model(id)?;
        let d = root.join(m.id);
        let (model, mmproj) = (d.join(m.file), d.join(m.mmproj));
        (model.is_file() && mmproj.is_file()).then_some((model, mmproj))
    };
    let (model, mmproj) = installed(&want)
        .or_else(|| VISION_MODELS.iter().find_map(|m| installed(m.id)))
        // legacy flat layout left by the single-model install
        .or_else(|| {
            let (m, p) = (root.join(VISION_MODEL), root.join(VISION_MMPROJ));
            (m.is_file() && p.is_file()).then_some((m, p))
        })?;
    Some((server, model, mmproj))
}

pub fn install_watch(force: bool, model: &str) -> Result<Value> {
    let mut out = serde_json::Map::new();
    let ffmpeg = match install_ffmpeg(force) {
        Ok(_) => "ok".to_string(),
        Err(e) => format!("skip: {e}"),
    };
    let ytdlp = match install_ytdlp(force) {
        Ok(_) => "ok".to_string(),
        Err(e) => format!("skip: {e}"),
    };
    let whisper_bin = match install_whisper_bin(force) {
        Ok(_) => "ok".to_string(),
        Err(e) => format!("skip: {e}"),
    };
    let llama = match install_llama_server(force) {
        Ok(_) => "ok".to_string(),
        Err(e) => format!("skip: {e}"),
    };
    let vision = match install_one_vision_model(&VISION_MODELS[0]) {
        Ok(_) => "ok".to_string(),
        Err(e) => format!("skip: {e}"),
    };
    let model_res = install_whisper_model(model, force);
    out.insert("ffmpeg".into(), json!(ffmpeg));
    out.insert("yt-dlp".into(), json!(ytdlp));
    out.insert("whisper-cli".into(), json!(whisper_bin));
    out.insert("llama-server".into(), json!(llama));
    out.insert("qwen3-vl-2b".into(), json!(vision));
    out.insert(
        "model".into(),
        json!(match &model_res {
            Ok(p) => format!("ok: {}", p.display()),
            Err(e) => format!("skip: {e}"),
        }),
    );
    // Warnings: what's actually usable after install — one chokepoint covering
    // the whole watch stack (transcript + vision paths).
    let mut warnings: Vec<String> = Vec::new();
    let any_key = |keys: &[&str]| {
        keys.iter()
            .any(|k| std::env::var(k).map(|v| !v.is_empty()).unwrap_or(false))
    };
    let stt_keys = ["GROQ_API_KEY", "OPENAI_API_KEY", "FIREWORKS_API_KEY"];
    let vision_keys = ["GROQ_API_KEY", "OPENAI_API_KEY"];
    let model_file = browsers_dir()
        .join("whisper")
        .join(format!("ggml-{model}.bin"));
    if !(find_tool("whisper-cli").is_some() && model_file.exists()) && !any_key(&stt_keys) {
        warnings.push(
            "no local whisper (binary + model) and no cloud STT key — videos without captions will return an empty transcript; set GROQ_API_KEY | OPENAI_API_KEY | FIREWORKS_API_KEY or run `webrain install whisper --model small.en`"
                .to_string(),
        );
    }
    let local_vision = vision_local().is_some();
    if !any_key(&vision_keys) && !local_vision {
        warnings.push(
            "no vision key and no local Qwen3-VL-2B — `watch --vision` will return vision_error; set GROQ_API_KEY | OPENAI_API_KEY or run `webrain install vision` (bundles llama-server + Qwen3-VL-2B locally, like whisper)"
                .to_string(),
        );
    }
    out.insert("warnings".into(), json!(warnings));
    Ok(Value::Object(out))
}

#[cfg(test)]
mod tests {
    #[test]
    fn progress_text_has_ascii_bar_and_percent() {
        let half = super::progress_text(512, Some(1024), 2.0);
        assert!(half.contains("50%"), "{half}");
        assert!(half.contains('#') && half.contains('-'), "{half}");
        let unknown = super::progress_text(512, None, 0.0);
        assert!(unknown.contains("--%"), "{unknown}");
    }

    // ponytail: one self-check for the non-trivial recursive binary finder.
    #[test]
    fn find_named_walks_nested() {
        let dir = std::env::temp_dir().join(format!("webrain-inst-{}", std::process::id()));
        let bin = dir.join("chrome-win64/chrome.exe");
        std::fs::create_dir_all(bin.parent().unwrap()).unwrap();
        std::fs::write(&bin, b"").unwrap();
        let found = super::find_named(&dir, "chrome.exe", 4);
        assert_eq!(found, Some(bin));
        let _ = std::fs::remove_dir_all(&dir);
    }

    // The prune is a recursive delete, so it gets a check: it must take the
    // superseded runtime and leave the pinned one alone (an inverted predicate
    // here would delete the runtime it just verified).
    #[test]
    fn prune_keeps_only_the_pinned_runtime() {
        let root = std::env::temp_dir().join(format!("webrain-copilot-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        for v in ["1.0.114", "1.0.120"] {
            let d = root.join(v);
            std::fs::create_dir_all(&d).unwrap();
            std::fs::write(d.join("copilot.exe"), b"").unwrap();
        }
        super::prune_copilot_except(&root, "1.0.114");
        assert!(
            root.join("1.0.114/copilot.exe").is_file(),
            "the pin survives"
        );
        assert!(!root.join("1.0.120").exists(), "the superseded pin is gone");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn sha256_file_matches_known_digest() {
        let path = std::env::temp_dir().join(format!("webrain-sha-{}.bin", std::process::id()));
        std::fs::write(&path, b"abc").unwrap();
        assert_eq!(
            super::sha256_file(&path).unwrap(),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn etag_parser_accepts_hf_and_lfs_forms() {
        let hex = "cd5a851d3928697fa1bd76d459d2cc409b6cf40c9d9682b2f5c8e7c6a9f9630f";
        assert_eq!(
            super::sha256_from_etag(&format!("\"{hex}\"")),
            Some(hex.into())
        );
        assert_eq!(
            super::sha256_from_etag(&format!("sha256:{hex}")),
            Some(hex.into())
        );
        // A short/opaque or multipart validator is not a SHA-256.
        assert_eq!(super::sha256_from_etag("\"abc123\""), None);
        assert_eq!(super::sha256_from_etag("\"deadbeef-2\""), None);
    }
}
