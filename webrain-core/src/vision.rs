//! PixelRAG-style vision-embedding index.
//!
//! Tiles (`webrain_pixel` / `TileEngine`) → embed via an OpenAI-compatible
//! `/v1/embeddings` endpoint (`EMBED_*`) → cosine index → retrieve top-k by a
//! text/image query. Embeddings power RETRIEVAL; real tile understanding uses
//! the bundled LOCAL vision model (`Qwen3-VL-2B` via llama-server, `webrain
//! install vision`) — `describe_tiles` captions tiles in one batched chat call
//! (replacing the old `Qwen3-VL-Embedding-2B` @ vLLM:8000 vision fallback).
//!
//! Config via env (primary = OpenAI-compatible embedder, secondary = Qwen3-VL):
//! - `EMBED_URL`   (default `https://api.openai.com/v1/embeddings`; any
//!   OpenAI-compatible server works: OpenAI, Ollama `/v1/embeddings`, TEI,
//!   SiliconFlow `https://api.siliconflow.cn/v1/embeddings`, local vLLM)
//! - `EMBED_MODEL` (default `text-embedding-3-small`)
//! - `EMBED_API_KEY` (Bearer token; required for hosted providers)
//!
//! Verified end-to-end against a local Ollama endpoint (nomic-embed-text): tiles
//! captured via Chrome CDP → data URLs → real HTTP embed → JSONL store → cosine
//! top-k.
//!
//! ponytail: flat JSONL append store + in-memory cosine, zero new deps. Swap for
//! sqlite-vec (same shape) when one index exceeds ~a few thousand vectors.

use crate::browser::BrowserBackend;
use anyhow::Context;
use serde_json::{Value, json};
use std::collections::HashMap;

/// One input to the embedding API. Qwen3-VL-Embedding takes images as data URLs;
/// text-only models take plain strings.
pub enum EmbedInput {
    Text(String),
    /// Base64 PNG, e.g. a `webrain_pixel` tile's `png_b64`.
    Image(String),
}

impl EmbedInput {
    fn to_value(&self) -> Value {
        match self {
            EmbedInput::Text(t) => json!(t),
            EmbedInput::Image(b64) => json!(format!("data:image/png;base64,{b64}")),
        }
    }
}

/// One OpenAI-compatible `/v1/embeddings` endpoint (URL + model + optional key).
struct Endpoint {
    url: String,
    api_key: Option<String>,
    model: String,
}

impl Endpoint {
    fn from_env(prefix: &str, def_url: &str, def_model: &str) -> Self {
        let e = |k: &str| std::env::var(format!("{prefix}_{k}"));
        Self {
            url: e("URL").unwrap_or_else(|_| def_url.to_string()),
            api_key: e("API_KEY").ok(),
            model: e("MODEL").unwrap_or_else(|_| def_model.to_string()),
        }
    }

    fn embed(&self, items: &[Value]) -> anyhow::Result<Vec<Vec<f32>>> {
        let body = json!({ "model": self.model, "input": items });
        let mut req = ureq::post(&self.url)
            .header("Content-Type", "application/json")
            .header("Accept", "application/json");
        if let Some(key) = &self.api_key {
            req = req.header("Authorization", &format!("Bearer {key}"));
        }
        let resp = req.send_json(body).context("embedding request failed")?;
        let data: Value = serde_json::from_str(&resp.into_body().read_to_string()?)
            .context("embedding response was not JSON")?;
        let arr = data["data"]
            .as_array()
            .context("no embeddings in response")?;
        let mut out = Vec::with_capacity(arr.len());
        for e in arr {
            let mut v = Vec::new();
            for n in e["embedding"]
                .as_array()
                .context("embedding item missing vector")?
            {
                // Non-numeric elements were silently coerced to 0.0, producing a
                // plausible-but-garbage index — error instead.
                v.push(n.as_f64().context("embedding value is not a number")? as f32);
            }
            out.push(v);
        }
        Ok(out)
    }
}

/// Primary OpenAI-compatible embedder with an optional Qwen3-VL fallback.
pub struct EmbeddingClient {
    primary: Endpoint,
    fallback: Option<Endpoint>,
}

impl EmbeddingClient {
    /// Primary = `EMBED_*` (default OpenAI); secondary = `EMBED_FALLBACK_*`
    /// (default local vLLM Qwen3-VL-Embedding-2B), tried when primary fails.
    pub fn from_env() -> Self {
        Self {
            primary: Endpoint::from_env(
                "EMBED",
                "https://api.openai.com/v1/embeddings",
                "text-embedding-3-small",
            ),
            fallback: Some(Endpoint::from_env(
                "EMBED_FALLBACK",
                "http://127.0.0.1:8000/v1/embeddings",
                "Qwen/Qwen3-VL-Embedding-2B",
            )),
        }
    }

    /// Embed a batch of text/image inputs. Returns one vector per input.
    /// Falls back to the secondary (Qwen) endpoint if the primary fails.
    /// ponytail: blocking ureq call; spawn on a task if latency ever matters.
    pub fn embed(&self, inputs: &[EmbedInput]) -> anyhow::Result<Vec<Vec<f32>>> {
        let items: Vec<Value> = inputs.iter().map(EmbedInput::to_value).collect();
        match self.primary.embed(&items) {
            Ok(v) => Ok(v),
            Err(primary_err) => match &self.fallback {
                Some(f) => f.embed(&items).with_context(|| {
                    format!("primary embed failed ({primary_err:#}); fallback also failed")
                }),
                None => Err(primary_err),
            },
        }
    }

    pub fn model(&self) -> &str {
        &self.primary.model
    }
}

fn dot(a: &[f32], b: &[f32]) -> f32 {
    a.iter().zip(b).map(|(x, y)| x * y).sum()
}
fn norm(a: &[f32]) -> f32 {
    dot(a, a).sqrt()
}
/// `v` scaled to unit length (returned unchanged when it is all zeros).
/// Stored vectors are kept unit-length so `search` needs no per-candidate sqrt.
fn unit(mut v: Vec<f32>) -> Vec<f32> {
    let n = norm(&v);
    if n > 0.0 {
        for x in v.iter_mut() {
            *x /= n;
        }
    }
    v
}
/// In-memory cosine index with JSONL append persistence (one line per record:
/// `{"id": "...", "vec": [...]}`) at `dir/{index}.jsonl`.
pub struct VectorStore {
    pub index: String,
    pub path: std::path::PathBuf,
    map: HashMap<String, Vec<f32>>,
    texts: HashMap<String, String>,
    dirty: bool,
}

impl VectorStore {
    pub fn new(index: &str, dir: &str) -> Self {
        Self {
            index: index.to_string(),
            path: std::path::PathBuf::from(dir).join(format!("{index}.jsonl")),
            map: HashMap::new(),
            texts: HashMap::new(),
            dirty: false,
        }
    }

    pub fn load(&mut self) -> anyhow::Result<()> {
        if !self.path.exists() {
            return Ok(());
        }
        for line in std::fs::read_to_string(&self.path)?.lines() {
            if line.trim().is_empty() {
                continue;
            }
            if let Ok(v) = serde_json::from_str::<Value>(line) {
                let id = v["id"].as_str().unwrap_or("").to_string();
                let vec: Vec<f32> = v["vec"]
                    .as_array()
                    .map(|a| {
                        a.iter()
                            .filter_map(|n| n.as_f64().map(|f| f as f32))
                            .collect()
                    })
                    .unwrap_or_default();
                if !id.is_empty() && !vec.is_empty() {
                    // Indexes written before add() normalized may hold raw
                    // vectors; normalizing on read keeps search() correct.
                    self.map.insert(id.clone(), unit(vec));
                }
                if let Some(text) = v["text"].as_str() {
                    if !id.is_empty() {
                        self.texts.insert(id, text.to_string());
                    }
                }
            }
        }
        self.dirty = false;
        Ok(())
    }

    pub fn add(&mut self, id: &str, vec: Vec<f32>) {
        // Mutually exclusive per id: a vector entry evicts any caption for the
        // same id (and vice-versa), so has_text()/len()/save() never mix modes
        // or double-count an id.
        self.texts.remove(id);
        self.map.insert(id.to_string(), unit(vec));
        self.dirty = true;
    }

    /// Add a caption-only entry (offline mode — no embedding vector).
    pub fn add_text(&mut self, id: &str, text: &str) {
        self.map.remove(id);
        self.texts.insert(id.to_string(), text.to_string());
        self.dirty = true;
    }

    pub fn len(&self) -> usize {
        self.map.len() + self.texts.len()
    }

    /// True when this index holds no entries at all.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// True when this index holds caption text (offline mode) rather than vectors.
    pub fn has_text(&self) -> bool {
        !self.texts.is_empty()
    }

    pub fn save(&mut self) -> anyhow::Result<()> {
        if !self.dirty {
            return Ok(());
        }
        if let Some(dir) = self.path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let mut s = String::new();
        for (id, vec) in &self.map {
            s.push_str(&json!({ "id": id, "vec": vec }).to_string());
            s.push('\n');
        }
        for (id, text) in &self.texts {
            s.push_str(&json!({ "id": id, "text": text }).to_string());
            s.push('\n');
        }
        // Atomic replace: write a temp file then rename, so a crash mid-write
        // can't corrupt the whole JSONL index.
        let tmp = self.path.with_extension("jsonl.tmp");
        std::fs::write(&tmp, s)?;
        std::fs::rename(&tmp, &self.path)?;
        self.dirty = false;
        Ok(())
    }

    /// Cosine top-k over the query vector, descending by score.
    pub fn search(&self, q: &[f32], k: usize) -> Vec<(String, f32)> {
        let qn = norm(q);
        let mut scored: Vec<(String, f32)> = self
            .map
            .iter()
            // Stored vectors are unit length (add/load) — no sqrt here.
            .map(|(id, v)| (id.clone(), dot(v, q) / qn.max(1e-8)))
            .collect();
        scored.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));
        scored.truncate(k);
        scored
    }

    /// Keyword top-k over caption text (offline mode): fraction of query tokens
    /// present in each caption, descending.
    pub fn search_text(&self, q: &str, k: usize) -> Vec<(String, f32)> {
        let qw: Vec<String> = q.split_whitespace().map(|w| w.to_lowercase()).collect();
        if qw.is_empty() {
            return Vec::new();
        }
        let mut scored: Vec<(String, f32)> = self
            .texts
            .iter()
            .map(|(id, text)| {
                let tl = text.to_lowercase();
                let hits = qw.iter().filter(|w| tl.contains(w.as_str())).count();
                (id.clone(), hits as f32 / qw.len() as f32)
            })
            .collect();
        scored.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));
        scored.truncate(k);
        scored
    }
}

/// Reject a tag that could escape the vision store directory (or address a
/// drive/stream) before it is joined into `{tag}.jsonl`.
fn validate_tag(tag: &str) -> anyhow::Result<()> {
    crate::launch::validate_profile_component(tag).map_err(|_| {
        anyhow::anyhow!("invalid vision tag {tag:?} — must be a single path component")
    })
}

/// Ask the bundled local Qwen3-VL about the current viewport (or a clip
/// region) and return its text answer — the pixel workflow tool for captchas
/// and visual QA: screenshot → local vision → answer. Unlike `describe_tiles`
/// (fixed "describe the page" prompt) this takes an arbitrary prompt, e.g.
/// "which grid tiles contain traffic lights?". No cloud key needed.
pub async fn ask_viewport(
    backend: &impl BrowserBackend,
    prompt: &str,
    clip: Option<(f64, f64, f64, f64)>,
    tiles: &[(f64, f64, f64, f64)],
    // Tile file paths (from `observe what=pixel tiles_dir`). Read from disk —
    // no second capture, and the paths cost the caller no base64.
    images: &[String],
    scale: f64,
) -> anyhow::Result<String> {
    // Cloud-first provider chain: see `video::VISION_PROVIDERS` for the ordered
    // list (OpenRouter → OpenAI → Anthropic → Gemini → Fireworks → DashScope →
    // Groq) then bundled local Qwen3-VL-2B. Try each in order — a flaky
    // provider falls through to the next instead of killing the op (live hit:
    // OpenRouter returned empty, Groq was fine).
    let local = crate::install::vision_local();
    let (s, _m, _p): (std::path::PathBuf, std::path::PathBuf, std::path::PathBuf) = local
        .as_ref()
        .map(|(s, m, p)| (s.clone(), m.clone(), p.clone()))
        .unwrap_or_else(|| {
            (
                std::path::PathBuf::new(),
                std::path::PathBuf::new(),
                std::path::PathBuf::new(),
            )
        });
    let targets = crate::video::vision_targets(
        local.as_ref().map(|t| t.1.as_path()),
        local.as_ref().map(|t| t.2.as_path()),
    );
    if targets.is_empty() {
        anyhow::bail!(
            "no vision backend — set one of {} or run `webrain install vision`",
            crate::video::VISION_PROVIDERS
                .iter()
                .map(|(names, _, _)| names.join("/"))
                .collect::<Vec<_>>()
                .join(" ")
        );
    }

    use base64::Engine;
    // Batch mode: multiple tile clips -> ONE request with all images in order
    // (watch `describe_frames` batching). The prompt tells the model the
    // numbering (1..N). 1 call instead of N sequential per-tile calls.
    // Capture the pixels ONCE — provider-independent. Only the model name in
    // the body differs per target, so a failed provider retries on the next.
    // CDP's clip rect is DOCUMENT-space, but every caller speaks VIEWPORT-space
    // (`click_coords`, `getBoundingClientRect`, this tool's own "clip region"
    // schema). Without the scroll offset a scrolled page silently captures a
    // band that is `scrollY` too high — and the model answers confidently about
    // the wrong pixels.
    let off: Value = backend.evaluate("[window.scrollX, window.scrollY]").await?;
    let (sx, sy) = (
        off[0].as_f64().unwrap_or(0.0),
        off[1].as_f64().unwrap_or(0.0),
    );
    let content: Value = if !images.is_empty() {
        // Already-captured tiles: zero CDP calls, and the caller sent paths
        // instead of megabytes of base64 in the tool arguments.
        let mut c: Vec<Value> = vec![json!({"type":"text","text": prompt})];
        for p in images {
            let bytes =
                std::fs::read(p).with_context(|| format!("vision: cannot read tile {p}"))?;
            let b64 = base64::engine::general_purpose::STANDARD.encode(&bytes);
            c.push(json!({"type":"image_url","image_url":{"url": format!("data:image/png;base64,{b64}")}}));
        }
        json!(c)
    } else if !tiles.is_empty() {
        let mut c: Vec<Value> = vec![json!({"type":"text","text": prompt})];
        for (x, y, w, h) in tiles {
            let png = backend
                .screenshot_clip(*x + sx, *y + sy, *w, *h, scale)
                .await?;
            let b64 = base64::engine::general_purpose::STANDARD.encode(&png);
            c.push(json!({"type":"image_url","image_url":{"url": format!("data:image/png;base64,{b64}")}}));
        }
        json!(c)
    } else {
        let (x, y, w, h) = match clip {
            Some(c) => c,
            None => {
                let vp: Value = backend
                    .evaluate("[window.innerWidth, window.innerHeight]")
                    .await?;
                (
                    0.0,
                    0.0,
                    vp[0].as_f64().unwrap_or(1280.0).max(1.0),
                    vp[1].as_f64().unwrap_or(800.0).max(1.0),
                )
            }
        };
        let png = backend.screenshot_clip(x + sx, y + sy, w, h, scale).await?;
        let b64 = base64::engine::general_purpose::STANDARD.encode(&png);
        json!([{"type":"text","text": prompt}, {"type":"image_url","image_url":{"url": format!("data:image/png;base64,{b64}")}}])
    };
    let agent = ureq::Agent::new_with_config(
        ureq::config::Config::builder()
            .http_status_as_error(false)
            .timeout_global(Some(std::time::Duration::from_secs(120)))
            .build(),
    );
    // post_vision is blocking ureq with up to a 120s timeout — run the whole
    // failover chain off the executor so one slow/dead provider can't stall
    // the runtime, and the call stays cancellable at the single await point.
    let outcome = tokio::task::spawn_blocking(move || {
        // Failover: first provider that returns content wins; try the next on
        // error. (Only providers whose API key is set are in `targets` — the
        // env-key gate IS the consent for cloud upload; no key, no cloud.)
        // Every failure is kept, not just the last: reporting only `last_err`
        // showed "model qwen/qwen3.6-27b does not exist" for a run whose real
        // problem was that no local model was installed and every cloud model id
        // 404s — the message pointed at the wrong fix.
        let mut failures: Vec<String> = Vec::new();
        for t in &targets {
            let (endpoint, auth, model_name): (String, Option<String>, String) = match t {
                crate::video::VisionTarget::Cloud {
                    endpoint,
                    model,
                    key,
                } => (endpoint.clone(), Some(key.clone()), model.clone()),
                crate::video::VisionTarget::Local { model, mmproj } => {
                    let n = model
                        .file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_else(|| "qwen3-vl-2b".to_string());
                    // A spawn failure is a provider failure, not a reason to abort
                    // the chain: `?` here made a missing local model look like the
                    // cloud model id was wrong.
                    match crate::video::llama_vision_endpoint(&s, model, mmproj) {
                        Ok(e) => (e, None, n),
                        Err(err) => {
                            failures.push(format!("{n} (local): {err}"));
                            continue;
                        }
                    }
                }
            };
            // The local 2B narrates ~600 tokens before it emits its answer, so a
            // 512 cap truncated it mid-thought and returned NO label at all.
            // Local inference is free — give it room; a cloud call stays capped.
            let budget = match t {
                crate::video::VisionTarget::Local { .. } => 2048,
                _ => 512,
            };
            let body = json!({
                "model": model_name,
                "messages": [{"role":"user","content": content.clone()}],
                "max_tokens": budget
            });
            match crate::video::post_vision(&agent, &endpoint, auth.as_deref(), &body) {
                Ok(ans) => return Ok(ans),
                Err(e) => failures.push(format!("{model_name} @ {endpoint}: {e}")),
            }
        }
        if failures.is_empty() {
            return Err(anyhow::anyhow!(
                "vision ask: no provider configured — set {} or install the local model with `webrain install vision`",
                crate::video::VISION_PROVIDERS
                    .iter()
                    .map(|(names, _, _)| names.join("/"))
                    .collect::<Vec<_>>()
                    .join(" ")
            ));
        }
        let hint = if failures.len() == targets.len() {
            " (every configured provider failed — a 404/model-not-found means that cloud model id is gone; the local Qwen3-VL-2B is the fallback and is only in the chain once `webrain install vision` has downloaded it)"
        } else {
            ""
        };
        Err(anyhow::anyhow!(
            "vision ask: {} provider(s) failed:{}{hint}",
            failures.len(),
            failures
                .iter()
                .map(|f| format!("\n  - {f}"))
                .collect::<String>()
        ))
    })
    .await
    .unwrap_or_else(|e| Err(anyhow::anyhow!("vision task failed: {e}")))?;
    Ok(outcome)
}

/// Ask the vision model about already-captured image files, without any CDP
/// backend. This is the browserless path used for rendered PDF pages and
/// benchmark evidence; it reuses the same provider chain as `ask_viewport`.
pub async fn ask_images(prompt: &str, images: &[String]) -> anyhow::Result<String> {
    if images.is_empty() {
        anyhow::bail!("ask_images: at least one image path is required");
    }
    let local = crate::install::vision_local();
    let s = local
        .as_ref()
        .map(|(s, _, _)| s.clone())
        .unwrap_or_default();
    let targets = crate::video::vision_targets(
        local.as_ref().map(|t| t.1.as_path()),
        local.as_ref().map(|t| t.2.as_path()),
    );
    if targets.is_empty() {
        anyhow::bail!(
            "no vision backend — set one of {} or run `webrain install vision`",
            crate::video::VISION_PROVIDERS
                .iter()
                .map(|(names, _, _)| names.join("/"))
                .collect::<Vec<_>>()
                .join(" ")
        );
    }
    use base64::Engine;
    let mut content: Vec<Value> = vec![json!({"type":"text","text": prompt})];
    for p in images {
        let bytes = std::fs::read(p).with_context(|| format!("vision: cannot read tile {p}"))?;
        let b64 = base64::engine::general_purpose::STANDARD.encode(&bytes);
        content.push(
            json!({"type":"image_url","image_url":{"url": format!("data:image/png;base64,{b64}")}}),
        );
    }
    let content = json!(content);
    let agent = ureq::Agent::new_with_config(
        ureq::config::Config::builder()
            .http_status_as_error(false)
            .timeout_global(Some(std::time::Duration::from_secs(120)))
            .build(),
    );
    tokio::task::spawn_blocking(move || {
        let mut failures: Vec<String> = Vec::new();
        for t in &targets {
            let (endpoint, auth, model_name): (String, Option<String>, String) = match t {
                crate::video::VisionTarget::Cloud {
                    endpoint,
                    model,
                    key,
                } => (endpoint.clone(), Some(key.clone()), model.clone()),
                crate::video::VisionTarget::Local { model, mmproj } => {
                    let n = model
                        .file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_else(|| "qwen3-vl-2b".to_string());
                    match crate::video::llama_vision_endpoint(&s, model, mmproj) {
                        Ok(e) => (e, None, n),
                        Err(err) => {
                            failures.push(format!("{n} (local): {err}"));
                            continue;
                        }
                    }
                }
            };
            let budget = match t {
                crate::video::VisionTarget::Local { .. } => 2048,
                _ => 512,
            };
            let body = json!({
                "model": model_name,
                "messages": [{"role":"user","content": content.clone()}],
                "max_tokens": budget
            });
            match crate::video::post_vision(&agent, &endpoint, auth.as_deref(), &body) {
                Ok(ans) => return Ok(ans),
                Err(e) => failures.push(format!("{model_name} @ {endpoint}: {e}")),
            }
        }
        Err(anyhow::anyhow!(
            "vision ask: {} provider(s) failed: {}",
            failures.len(),
            failures.join("; ")
        ))
    })
    .await
    .unwrap_or_else(|e| Err(anyhow::anyhow!("vision task failed: {e}")))
}

/// Caption a batch of base64 tile PNGs with the bundled LOCAL vision model
/// (Qwen3-VL-2B via llama-server, `webrain install vision`) — the PixelRAG
/// "vision model" path (embeddings can't read pixels). One batched chat call,
/// capped at 8 evenly-sampled tiles; returns the model's page description.
pub fn describe_tiles(b64: &[String]) -> anyhow::Result<String> {
    let (server, model, mmproj) = crate::install::vision_local()
        .ok_or_else(|| anyhow::anyhow!("no local vision stack — run `webrain install vision`"))?;
    let step = (b64.len() as f64 / 8.0).ceil().max(1.0) as usize;
    let mut content: Vec<Value> = vec![json!(
        {"type":"text","text":"These are PNG tiles captured from a web page in reading order. Describe the page's visible content in 2-3 sentences."}
    )];
    for b in b64.iter().step_by(step).take(8) {
        content.push(
            json!({"type":"image_url","image_url":{"url": format!("data:image/png;base64,{b}")}}),
        );
    }
    let model_name = model
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "qwen3-vl-2b".to_string());
    let body = json!({
        "model": model_name,
        "messages": [{"role":"user","content": content}],
        "max_tokens": 512
    });
    let agent = ureq::Agent::new_with_config(
        ureq::config::Config::builder()
            .http_status_as_error(false)
            .timeout_global(Some(std::time::Duration::from_secs(120)))
            .build(),
    );
    let endpoint = crate::video::llama_vision_endpoint(&server, &model, &mmproj)?;
    crate::video::post_vision(&agent, &endpoint, None, &body)
        .map_err(|e| anyhow::anyhow!("local vision: {e:#}"))
}

/// Caption every tile with the bundled local Qwen3-VL — one llama-server spawn
/// for all tiles, then a few BATCHED requests (like `watch` batches frames): a
/// group of tiles per request, answered as numbered per-tile captions. Batching
/// beats per-tile calls because llama-server runs a single slot (concurrency
/// would only queue). Used as the offline fallback when no embedding backend.
fn caption_tiles(b64: &[String]) -> anyhow::Result<Vec<String>> {
    let (server, model, mmproj) = crate::install::vision_local()
        .ok_or_else(|| anyhow::anyhow!("no local vision stack — run `webrain install vision`"))?;
    let endpoint = crate::video::llama_vision_endpoint(&server, &model, &mmproj)?;
    let agent = ureq::Agent::new_with_config(
        ureq::config::Config::builder()
            .http_status_as_error(false)
            .timeout_global(Some(std::time::Duration::from_secs(120)))
            .build(),
    );
    let model_name = model
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "qwen3-vl-2b".to_string());
    let group = 4usize;
    let mut out: Vec<String> = vec![String::new(); b64.len()];
    for (start, chunk) in b64.chunks(group).enumerate() {
        let base = start * group;
        let mut content: Vec<Value> = vec![json!({
            "type":"text",
            "text": format!(
                "Caption each of these {} images on its own numbered line as '1. caption', '2. caption', ... Each under 8 words.",
                chunk.len()
            )
        })];
        for b in chunk {
            content.push(json!({"type":"image_url","image_url":{"url": format!("data:image/png;base64,{b}")}}));
        }
        let body = json!({
            "model": model_name,
            "messages": [{"role":"user","content": content}],
            "max_tokens": (32 + 24 * chunk.len()).min(512)
        });
        // ponytail: health flips to "ok" a beat before the model accepts
        // inference — a single retry after a pause absorbs that first 503.
        let mut raw = crate::video::post_vision(&agent, &endpoint, None, &body);
        if raw.is_err() {
            std::thread::sleep(std::time::Duration::from_secs(5));
            raw = crate::video::post_vision(&agent, &endpoint, None, &body);
        }
        // Surface the real error instead of silently returning empty captions
        // (" |  |  | " looked like success but was a swallowed failure).
        let raw = raw.map_err(|e| anyhow::anyhow!("local vision batch {base}: {e:#}"))?;
        for (j, cap) in parse_numbered(&raw, chunk.len()).into_iter().enumerate() {
            out[base + j] = cap;
        }
    }
    Ok(out)
}

/// Split a "1. cap / 2. cap ..." model answer into per-index captions.
fn parse_numbered(raw: &str, n: usize) -> Vec<String> {
    let mut caps: Vec<Option<String>> = vec![None; n];
    for line in raw.lines() {
        let t = line.trim();
        if t.is_empty() {
            continue;
        }
        let ne = t.find(|c: char| !c.is_ascii_digit());
        if let Some(ne) = ne {
            if ne > 0 {
                if let Ok(k) = t[..ne].parse::<usize>() {
                    if (1..=n).contains(&k) {
                        let cap = t[ne..]
                            .trim_start_matches(['.', ':', '-', ')'])
                            .trim()
                            .to_string();
                        caps[k - 1] = Some(cap);
                        continue;
                    }
                }
            }
        }
        // no leading number → fill the first empty slot positionally
        if let Some(slot) = caps.iter_mut().find(|c| c.is_none()) {
            *slot = Some(t.to_string());
        }
    }
    caps.into_iter().map(|c| c.unwrap_or_default()).collect()
}

/// Index the current page: capture PixelRAG tiles, embed them as images, store.
/// When the bundled local vision model is installed, also captions the tiles
/// (returned as `vision`) — real understanding the embeddings can't provide.
pub async fn index_current_page(
    backend: &impl BrowserBackend,
    tag: &str,
    tile_w: f64,
    tile_h: f64,
    max_tiles: usize,
) -> anyhow::Result<Value> {
    validate_tag(tag)?;
    let engine = crate::engines::TileEngine::new(tile_w, tile_h, max_tiles);
    let tiles = engine.tile(backend, None).await?;
    if tiles.is_empty() {
        anyhow::bail!("no tiles captured — navigate first, or the page is empty");
    }
    let url = backend
        .evaluate("location.href")
        .await?
        .as_str()
        .unwrap_or("")
        .to_string();
    let indexed = tiles.len();
    let url_for = url.clone();
    let tag_for = tag.to_string();
    let client = EmbeddingClient::from_env();
    // One copy of the PNG payloads per call: the embedder needs owned Strings,
    // but describe/caption borrow this same set instead of cloning it again.
    let pngs: Vec<String> = tiles.iter().map(|t| t.png_b64.clone()).collect();
    let inputs: Vec<EmbedInput> = pngs.iter().cloned().map(EmbedInput::Image).collect();
    // Blocking ureq embed + caption HTTP (with 5s retry sleeps) + store fs IO —
    // off the executor so a slow embedder/captioner can't tie up a tokio worker.
    let (mode, vision, total) = tokio::task::spawn_blocking(move || -> anyhow::Result<(String, Option<String>, usize)> {
        let mut store = VectorStore::new(&tag_for, "vision");
        store.load()?;
        let (mode, vision): (&str, Option<String>) = match client.embed(&inputs) {
            Ok(vecs) => {
                // An embedder must return exactly one vector per input, in order —
                // fewer (rate-limit/partial error) would panic on vecs[i].
                if vecs.len() != indexed {
                    anyhow::bail!(
                        "embedder returned {} vectors for {} inputs — refusing to index",
                        vecs.len(),
                        indexed
                    );
                }
                for (i, t) in tiles.iter().enumerate() {
                    store.add(&format!("{url_for}#tile{}", t.index), vecs[i].clone());
                }
                let v = crate::install::vision_local()
                    .is_some()
                    .then(|| describe_tiles(&pngs).ok())
                    .flatten();
                ("embed", v)
            }
            Err(_) => {
                // ponytail: offline fallback — caption each tile with the bundled
                // local Qwen3-VL so webrain_vision works without a cloud embed key.
                if crate::install::vision_local().is_some() {
                    let caps = caption_tiles(&pngs)?;
                    for (i, t) in tiles.iter().enumerate() {
                        store.add_text(&format!("{url_for}#tile{}", t.index), &caps[i]);
                    }
                    ("captions", Some(caps.join(" | ")))
                } else {
                    anyhow::bail!(
                        "no embedding backend (set EMBED_URL/EMBED_API_KEY) and no local vision (run `webrain install vision`)"
                    );
                }
            }
        };
        let total = store.len();
        store.save()?;
        Ok((mode.to_string(), vision, total))
    })
    .await
    .unwrap_or_else(|e| Err(anyhow::anyhow!("vision index task failed: {e}")))?;
    Ok(json!({
        "status": "ok", "mode": mode, "tag": tag, "indexed": indexed, "total": total,
        "url": url, "vision": vision
    }))
}

/// Embed a text query and return the cosine top-k stored tile ids.
pub fn retrieve(tag: &str, query: &str, k: usize) -> anyhow::Result<Value> {
    validate_tag(tag)?;
    let mut store = VectorStore::new(tag, "vision");
    store.load()?;
    // Offline caption index (no embed backend): keyword-match over captions.
    if store.has_text() {
        let top = store.search_text(query, k);
        let results: Vec<Value> = top
            .into_iter()
            .map(|(id, s)| json!({ "id": id, "score": s }))
            .collect();
        return Ok(json!({
            "status": "ok", "mode": "captions", "tag": tag,
            "total": store.len(), "results": results
        }));
    }
    let client = EmbeddingClient::from_env();
    let vecs = client.embed(&[EmbedInput::Text(query.to_string())])?;
    let q = vecs
        .into_iter()
        .next()
        .ok_or_else(|| anyhow::anyhow!("embedder returned no vector for the query"))?;
    let top = store.search(&q, k);
    let results: Vec<Value> = top
        .into_iter()
        .map(|(id, s)| json!({ "id": id, "score": s }))
        .collect();
    Ok(json!({
        "status": "ok", "mode": "embed", "tag": tag,
        "total": store.len(), "results": results
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    // ponytail: one self-check for the non-trivial cosine store round-trip.
    #[test]
    fn store_cosine_roundtrip() {
        let dir = std::env::temp_dir().to_str().unwrap().to_string();
        let mut st = VectorStore::new("test_idx", &dir);
        st.add("a", vec![1.0, 0.0]);
        st.add("b", vec![0.0, 1.0]);
        st.save().unwrap();

        let mut st2 = VectorStore::new("test_idx", &dir);
        st2.load().unwrap();
        assert_eq!(st2.len(), 2);
        let top = st2.search(&[1.0, 0.1], 1);
        assert_eq!(top[0].0, "a");
        assert!(top[0].1 > 0.99, "cosine score was {}", top[0].1);

        let _ = std::fs::remove_file(st2.path);
    }

    #[test]
    fn vision_tag_is_a_single_safe_path_component() {
        for bad in ["", ".", "..", "../x", "a/b", "a\\b", "C:tag", "nul\0tag"] {
            assert!(validate_tag(bad).is_err(), "accepted unsafe tag {bad:?}");
        }
        for good in ["default", "page-1_v2", "site.example"] {
            assert!(validate_tag(good).is_ok(), "rejected safe tag {good:?}");
        }
    }
}
