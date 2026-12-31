use crate::backends::cdp::{CdpBackend, NavOpts};
use crate::browser::{BrowserBackend, PageResult};
use serde_json::{Value, json};

/// PixelRAG-style tile capture: split the page into a grid of screenshot tiles
/// so a vision model can read specific regions (tables/charts/layout survive).
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct TileShot {
    pub index: usize,
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
    /// Base64 of the tile encoded in [`TileEngine::format`] — png unless the
    /// caller asked for jpeg/webp. Empty when a `tiles_dir` was passed: the
    /// bytes are on disk at `path` instead. A 660 KB PNG page is ~10 MB of
    /// base64 across 16 tiles, which is the whole cost of a tool call — paths
    /// keep the reply at a few hundred bytes.
    pub png_b64: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
}

/// One frame of a motion burst: `frame` is the 0-based index, `at_ms` the time
/// since the burst started, and `tiles` keeps the exact `TileShot` shape so the
/// vision/`images:[paths]` path works on a burst without new code.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct FrameShot {
    pub frame: usize,
    pub at_ms: u64,
    pub clip: (f64, f64, f64, f64),
    pub tiles: Vec<TileShot>,
}

pub struct TileEngine {
    pub tile_width: f64,
    pub tile_height: f64,
    pub max_tiles: usize,
    /// `png` (default) | `jpeg` | `webp`. Tiles were PNG-only, so a clipped
    /// puzzle cost ~120 KB where the same page encodes to 27 KB as webp; jpeg
    /// exists for thumbnails only — it blurs the edges a curve trace needs.
    pub format: String,
    pub quality: u8,
}

/// Above this a full-page raster is ~160 MB of RGBA in the renderer, so the
/// per-tile clip path is used instead of one capture + crops.
const MAX_FULL_PAGE_PX: f64 = 40_000_000.0;

impl TileEngine {
    pub fn new(tile_width: f64, tile_height: f64, max_tiles: usize) -> Self {
        Self {
            tile_width,
            tile_height,
            max_tiles,
            format: "png".to_string(),
            quality: 80,
        }
    }

    /// Tile encoding. CDP only encodes a capture it makes itself; a cropped
    /// tile has to be re-encoded here, which is why this used to ignore
    /// `format` entirely.
    pub fn with_format(mut self, format: &str, quality: u8) -> Self {
        self.format = format.to_ascii_lowercase();
        self.quality = quality.clamp(1, 100);
        self
    }

    fn ext(&self) -> &'static str {
        match self.format.as_str() {
            "jpeg" | "jpg" => "jpg",
            "webp" => "webp",
            _ => "png",
        }
    }

    /// Split the current page into tiles. Call navigate/snapshot first; does NOT navigate.
    /// `dir` writes the PNGs there and leaves `png_b64` empty.
    ///
    /// One capture for the whole page, then local crops: `captureBeyondViewport`
    /// re-rasterizes the whole surface on every call, so N clip calls cost N full
    /// renders of the same pixels.
    pub async fn tile(
        &self,
        backend: &impl BrowserBackend,
        dir: Option<&str>,
    ) -> anyhow::Result<Vec<TileShot>> {
        let size: Value = backend
            .evaluate(
                "[document.documentElement.scrollWidth, document.documentElement.scrollHeight]",
            )
            .await?;
        let page_w = size[0].as_f64().unwrap_or(1280.0).max(1.0);
        let page_h = size[1].as_f64().unwrap_or(800.0).max(1.0);

        let rects = tile_rects(
            page_w,
            page_h,
            self.tile_width,
            self.tile_height,
            self.max_tiles,
        );

        // The CLIP form (not `screenshot(full_page)`) on purpose: same scale and
        // document coordinate space as the per-tile path, so falling back to a
        // clip can never shift a tile by the device-pixel ratio.
        let whole = if page_w * page_h <= MAX_FULL_PAGE_PX {
            match backend.screenshot_clip(0.0, 0.0, page_w, page_h, 1.0).await {
                Ok(bytes) => image::load_from_memory(&bytes).ok(),
                Err(_) => None,
            }
        } else {
            None
        };

        let mut tiles = Vec::with_capacity(rects.len());
        for (index, (x, y, w, h)) in rects.into_iter().enumerate() {
            let png = match whole.as_ref().and_then(|img| crop_png(img, x, y, w, h)) {
                Some(p) => p,
                None => backend.screenshot_clip(x, y, w, h, 1.0).await?,
            };
            let encoded = encode_tile(&png, &self.format, self.quality)?;
            let path = match dir {
                Some(d) => Some(write_tile(d, index, &encoded, self.ext())?),
                None => None,
            };
            tiles.push(TileShot {
                index,
                x,
                y,
                width: w,
                height: h,
                png_b64: if path.is_some() {
                    String::new()
                } else {
                    base64_encode(&encoded)
                },
                path,
            });
        }
        Ok(tiles)
    }

    /// Capture a motion burst: `frames` screenshots `gap_ms` apart, each clipped
    /// to `clip` (document coordinates; `None` = whole page surface). The
    /// time-series twin of [`TileEngine::tile`]: one frame answers "what is on
    /// screen", two or more answer "which way is it moving" — animated captcha
    /// challenges ("where are the dots coming from"), spinners, before/after.
    pub async fn frames(
        &self,
        backend: &impl BrowserBackend,
        dir: Option<&str>,
        frames: usize,
        gap_ms: u64,
        clip: Option<(f64, f64, f64, f64)>,
    ) -> anyhow::Result<Vec<FrameShot>> {
        let count = frames.clamp(1, 8);
        let (x, y, w, h) = match clip {
            Some(r) => r,
            None => {
                let size: Value = backend
                    .evaluate(
                        "[document.documentElement.scrollWidth, document.documentElement.scrollHeight]",
                    )
                    .await?;
                let arr = size.as_array().cloned().unwrap_or_default();
                (
                    0.0,
                    0.0,
                    arr.first()
                        .and_then(|v| v.as_f64())
                        .unwrap_or(1280.0)
                        .max(1.0),
                    arr.get(1)
                        .and_then(|v| v.as_f64())
                        .unwrap_or(800.0)
                        .max(1.0),
                )
            }
        };
        let started = std::time::Instant::now();
        let mut out = Vec::with_capacity(count);
        for frame in 0..count {
            if frame > 0 && gap_ms > 0 {
                tokio::time::sleep(std::time::Duration::from_millis(gap_ms)).await;
            }
            let png = backend.screenshot_clip(x, y, w, h, 1.0).await?;
            let encoded = encode_tile(&png, &self.format, self.quality)?;
            let path = match dir {
                Some(d) => Some(write_tile_frame(d, frame, 0, &encoded, self.ext())?),
                None => None,
            };
            out.push(FrameShot {
                frame,
                at_ms: started.elapsed().as_millis() as u64,
                clip: (x, y, w, h),
                tiles: vec![TileShot {
                    index: 0,
                    x,
                    y,
                    width: w,
                    height: h,
                    png_b64: if path.is_some() {
                        String::new()
                    } else {
                        base64_encode(&png)
                    },
                    path,
                }],
            });
        }
        Ok(out)
    }
}

/// Tile grid for a page, row-major, clipped to the page edges, capped at `max`.
fn tile_rects(
    page_w: f64,
    page_h: f64,
    tile_w: f64,
    tile_h: f64,
    max: usize,
) -> Vec<(f64, f64, f64, f64)> {
    let mut cols = ((page_w / tile_w).ceil() as usize).max(1);
    let mut rows = ((page_h / tile_h).ceil() as usize).max(1);
    // A last row or column thinner than a quarter tile is a sliver — a 1210 px
    // page with 1200 tiles emitted a 10 px strip, a 935 px page with 900 tiles a
    // 35 px column, and each one costs a whole image in the vision call while
    // carrying at most a line or two. Fold it into the neighbour instead: that
    // tile simply runs to the page edge.
    if cols > 1 && page_w - (cols - 1) as f64 * tile_w < tile_w * 0.25 {
        cols -= 1;
    }
    if rows > 1 && page_h - (rows - 1) as f64 * tile_h < tile_h * 0.25 {
        rows -= 1;
    }
    let mut out = Vec::new();
    'outer: for r in 0..rows {
        for c in 0..cols {
            if out.len() >= max {
                break 'outer;
            }
            let x = c as f64 * tile_w;
            let y = r as f64 * tile_h;
            // The last row/column absorbs the remainder: wider or taller than the
            // nominal tile, never padded.
            let w = if c == cols - 1 { page_w - x } else { tile_w };
            let h = if r == rows - 1 { page_h - y } else { tile_h };
            out.push((x, y, w.min(page_w - x), h.min(page_h - y)));
        }
    }
    out
}

/// Crop one tile from the page raster. `None` when the rect is empty or outside
/// the image — the caller then re-captures that one tile.
fn crop_png(img: &image::DynamicImage, x: f64, y: f64, w: f64, h: f64) -> Option<Vec<u8>> {
    let (iw, ih) = (img.width() as f64, img.height() as f64);
    let x = x.round().clamp(0.0, iw);
    let y = y.round().clamp(0.0, ih);
    let w = w.round().clamp(0.0, iw - x);
    let h = h.round().clamp(0.0, ih - y);
    if w < 1.0 || h < 1.0 {
        return None;
    }
    let tile = image::imageops::crop_imm(img, x as u32, y as u32, w as u32, h as u32).to_image();
    let mut buf = Vec::new();
    tile.write_to(&mut std::io::Cursor::new(&mut buf), image::ImageFormat::Png)
        .ok()?;
    Some(buf)
}

fn write_tile(dir: &str, index: usize, bytes: &[u8], ext: &str) -> anyhow::Result<String> {
    std::fs::create_dir_all(dir)?;
    let path = std::path::Path::new(dir).join(format!("tile_{index:03}.{ext}"));
    std::fs::write(&path, bytes)?;
    Ok(path.to_string_lossy().into_owned())
}

/// Burst naming: `frame_00_tile_000.png` — one directory per burst, frames
/// ordered by name so `images:[paths]` (and a human) sees the sequence.
fn write_tile_frame(
    dir: &str,
    frame: usize,
    index: usize,
    bytes: &[u8],
    ext: &str,
) -> anyhow::Result<String> {
    std::fs::create_dir_all(dir)?;
    let path = std::path::Path::new(dir).join(format!("frame_{frame:02}_tile_{index:03}.{ext}"));
    std::fs::write(&path, bytes)?;
    Ok(path.to_string_lossy().into_owned())
}

/// Re-encode one captured (PNG) tile into the requested format.
///
/// CDP's `Page.captureScreenshot` encodes png/jpeg/webp itself, but a tile is
/// cropped locally (`crop_png`) or captured as PNG, so the encoding has to
/// happen here. webp is lossless: same pixels as png, a fraction of the bytes,
/// which is what a clipped puzzle capture needs. jpeg is lossy on purpose and
/// only sensible for thumbnails.
fn encode_tile(png: &[u8], format: &str, quality: u8) -> anyhow::Result<Vec<u8>> {
    use image::ImageEncoder;
    match format {
        "" | "png" => Ok(png.to_vec()),
        "jpeg" | "jpg" => {
            let rgb = image::load_from_memory(png)?.to_rgb8();
            let (w, h) = (rgb.width(), rgb.height());
            let mut out = Vec::new();
            image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, quality).write_image(
                rgb.as_raw(),
                w,
                h,
                image::ExtendedColorType::Rgb8,
            )?;
            Ok(out)
        }
        "webp" => {
            let rgba = image::load_from_memory(png)?.to_rgba8();
            let (w, h) = (rgba.width(), rgba.height());
            let mut out = Vec::new();
            image::codecs::webp::WebPEncoder::new_lossless(&mut out).write_image(
                rgba.as_raw(),
                w,
                h,
                image::ExtendedColorType::Rgba8,
            )?;
            Ok(out)
        }
        other => anyhow::bail!("unsupported tile format {other:?}: use png, jpeg or webp"),
    }
}

fn base64_encode(data: &[u8]) -> String {
    use base64::Engine;
    base64::engine::general_purpose::STANDARD.encode(data)
}

#[cfg(test)]
mod tests {
    // ponytail: one self-check for the non-trivial tile encoder.
    #[test]
    fn encode_tile_honours_format() {
        let img = image::RgbaImage::from_pixel(8, 8, image::Rgba([200, 30, 30, 255]));
        let mut png = Vec::new();
        image::DynamicImage::ImageRgba8(img)
            .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
            .unwrap();

        let webp = super::encode_tile(&png, "webp", 80).unwrap();
        assert_eq!(&webp[0..4], b"RIFF");
        assert_eq!(&webp[8..12], b"WEBP");
        assert!(webp.len() < png.len(), "lossless webp should beat png here");

        let jpg = super::encode_tile(&png, "jpeg", 70).unwrap();
        assert_eq!(&jpg[0..2], &[0xFF, 0xD8]);

        assert_eq!(super::encode_tile(&png, "png", 80).unwrap(), png);
        assert!(super::encode_tile(&png, "avif", 80).is_err());
    }

    // ponytail: one self-check for the non-trivial base64 encoder.
    #[test]
    fn base64_roundtrip() {
        let s = b"hello";
        let encoded = super::base64_encode(s);
        assert_eq!(encoded, "aGVsbG8=");
        assert_eq!(super::base64_encode(b"a"), "YQ==");
        assert_eq!(super::base64_encode(b"ab"), "YWI=");
    }

    /// A batch that cannot open a tab must still answer once per URL: one row for
    /// three URLs reads as "one URL was batched" and loses two silently.
    #[test]
    fn a_failed_batch_answers_once_per_url() {
        let urls: Vec<String> = ["a", "b", "c"].iter().map(|s| s.to_string()).collect();
        let rows = super::batch_all_err(&urls, "Failed to open a new tab");
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[2].url, "c");
        assert_eq!(rows[2].error.as_deref(), Some("Failed to open a new tab"));
        assert!(super::batch_all_err(&[], "x").is_empty());
    }

    // ponytail: one check for the tile grid + local crop — the whole point of
    // capturing once is that these rects land on the same pixels as N clips.
    /// A structured interaction return must reach `data`, not be replaced by the
    /// whole page innerText (the batch twin of `batch_eval`'s shape handling).
    #[test]
    fn batch_interact_structured_returns_are_data() {
        let (text, data) = super::interaction_payload(&serde_json::json!([{"a": 1}]));
        assert!(text.is_empty());
        assert_eq!(data.unwrap()[0]["a"], 1);
        let (text, data) = super::interaction_payload(&serde_json::json!({"count": 3}));
        assert!(text.is_empty());
        assert_eq!(data.unwrap()["count"], 3);
        // A JSON string is parsed into data, exactly as before.
        let (text, data) = super::interaction_payload(&serde_json::json!("[\"x\"]"));
        assert!(text.is_empty());
        assert_eq!(data.unwrap()[0], "x");
        // Plain text stays the text payload.
        let (text, data) = super::interaction_payload(&serde_json::json!("plain text"));
        assert_eq!(text, "plain text");
        assert!(data.is_none());
    }

    #[test]
    fn tile_rects_tile_the_page_and_respect_the_cap() {
        let r = super::tile_rects(400.0, 600.0, 200.0, 200.0, 99);
        assert_eq!(r.len(), 6); // 2 cols x 3 rows
        assert_eq!(r[0], (0.0, 0.0, 200.0, 200.0));
        assert_eq!(r[1], (200.0, 0.0, 200.0, 200.0));
        assert_eq!(r[5], (200.0, 400.0, 200.0, 200.0));
        // ragged last column/row is clipped to the page edge, never padded
        let ragged = super::tile_rects(250.0, 250.0, 200.0, 200.0, 99);
        assert_eq!(ragged[1], (200.0, 0.0, 50.0, 200.0));
        assert_eq!(super::tile_rects(400.0, 600.0, 200.0, 200.0, 2).len(), 2);
        // A 10 px last row is folded into the row above, not emitted as a sliver.
        let tall = super::tile_rects(935.0, 1210.0, 900.0, 1200.0, 99);
        assert_eq!(tall.len(), 1);
        assert_eq!((tall[0].2, tall[0].3), (935.0, 1210.0));
        // Same rule across the page: a 35 px column strip is not its own image.
        assert_eq!(super::tile_rects(935.0, 600.0, 900.0, 1200.0, 99).len(), 1);
        // A remainder worth its own image (>= a quarter tile) still gets one.
        let two = super::tile_rects(935.0, 1600.0, 900.0, 1200.0, 99);
        assert_eq!(two.len(), 2);
        assert_eq!(two[1], (0.0, 1200.0, 935.0, 400.0));
    }

    // ponytail: one check for the caption scan — it decides which pages are worth
    // a vision call, so both its hits and its misses matter.
    #[test]
    fn caption_scan_finds_figure_and_table_captions_only() {
        assert!(super::has_caption(
            "Figure 2: Title page of the DocLayNet paper"
        ));
        assert!(super::has_caption(
            "Table 1: Runtime characteristics of Docling"
        ));
        assert!(super::has_caption(
            "see Fig. 3 for the annotation interface"
        ));
        assert!(!super::has_caption(
            "The tables were configured as shown in the diagram"
        ));
        assert!(!super::has_caption(
            "Body text with no captions at all, just prose."
        ));
        // spliced figure text alone is NOT a caption — the page's real caption is
        // what flags it, so this stays false by design
        assert!(!super::has_caption(
            "Interpupillary Slide Adjustment **Model AY11230**"
        ));
        assert!(!super::has_caption(""));
    }

    #[test]
    fn crop_png_cuts_the_requested_region_and_refuses_empty_rects() {
        let img = image::DynamicImage::ImageRgba8(image::RgbaImage::from_pixel(
            10,
            30,
            image::Rgba([9, 9, 9, 255]),
        ));
        let png = super::crop_png(&img, 0.0, 20.0, 10.0, 10.0).expect("tile");
        let cut = image::load_from_memory(&png).expect("png");
        assert_eq!((cut.width(), cut.height()), (10, 10));
        // past the bottom edge -> None, so the caller re-captures that one tile
        assert!(super::crop_png(&img, 0.0, 30.0, 10.0, 10.0).is_none());
    }

    // ponytail: one check for the regex JS builder (builtin present, custom overrides).
    #[test]
    fn regex_js_has_builtins_and_overrides() {
        let js = super::build_regex_js(&[]);
        assert!(js.contains("\"label\":\"email\""));
        assert!(js.contains("document.documentElement.outerHTML"));
        let custom = vec![serde_json::json!({"label": "email", "re": "x@y"})];
        let js2 = super::build_regex_js(&custom);
        assert!(js2.contains("\"re\":\"x@y\""));
        assert!(!js2.contains(r"[A-Za-z0-9._%+-]+@"));
    }

    // ponytail: one check for extended extract_js — nested, base_fields, list.
    #[test]
    fn extract_js_nested_and_base_fields() {
        let base_fields = vec![serde_json::json!({"name":"url","attribute":"href"})];
        let fields = vec![
            serde_json::json!({
                "name": "title", "selector": "h2", "type": "text"
            }),
            serde_json::json!({
                "name": "details", "selector": "div.details", "type": "nested",
                "fields": [
                    {"name":"brand","selector":"span.brand","type":"text"},
                    {"name":"model","selector":"span.model","type":"text"}
                ]
            }),
        ];
        let js = super::build_extract_js("div.product", &base_fields, &fields);
        // base_fields: url from container href
        assert!(js.contains("\"url\": (el.getAttribute('href') ?? null)"));
        // nested: {details: {brand:..., model:...}}
        assert!(js.contains("\"details\": (function(){const c=el.querySelector('div.details');"));
        assert!(js.contains("\"brand\":"));
        assert!(js.contains("\"model\":"));
        // list type
        let list_fields = vec![serde_json::json!({
            "name":"features","selector":"ul.features li","type":"list"
        })];
        let js2 = super::build_extract_js("div.product", &[], &list_fields);
        assert!(js2.contains("Array.from(el.querySelectorAll('ul.features li')).map(c=>"));
    }

    // ponytail: one check for adaptive extract — exact path + relocation fallback present.
    #[test]
    fn adaptive_js_has_exact_and_relocation_paths() {
        let fields = vec![
            serde_json::json!({
                "name": "title", "selector": "h2", "type": "text"
            }),
            serde_json::json!({
                "name": "price", "selector": "span.price", "type": "text"
            }),
        ];
        let js = super::build_adaptive_extract_js("div.product", &[], &fields);
        // exact path first: querySelectorAll('div.product')
        assert!(js.contains("document.querySelectorAll('div.product')"));
        assert!(js.contains("if (exact.length) return JSON.stringify(exact);"));
        // relocation probe embeds field selectors and requires >= 2 hits
        assert!(js.contains("FIELD_SELS = ['h2', 'span.price']"));
        assert!(js.contains("hits >= 2"));
        assert!(js.contains("c.contains(d)"));
        // exact builder stays untouched (no fallback)
        let exact = super::build_extract_js("div.product", &[], &fields);
        assert!(!exact.contains("FIELD_SELS"));
        assert!(exact.contains("JSON.stringify(Array.from"));
    }

    // ponytail: regression for the clean-text selector list — a trailing comma
    // makes querySelectorAll throw SyntaxError, so the default (exclude_social
    // = false) must produce a valid list and the social form a leading comma.
    #[test]
    fn clean_js_selector_list_is_valid() {
        let plain = super::build_clean_js(2, false);
        // The default selector list must not end in a trailing comma.
        assert!(!plain.contains("header,aside,"));
        assert!(!plain.contains("aside,)"));
        assert!(
            plain.contains(
                "querySelectorAll('script,style,noscript,iframe,nav,footer,header,aside')"
            )
        );
        let social = super::build_clean_js(2, true);
        // Social selectors are a LEADING comma append, still valid when empty.
        assert!(social.contains("aside,[href*=\"facebook.com\"]"));
        assert!(social.contains("[href*=\"youtube.com\"]"));
    }

    // ponytail: one check for BM25 — query "rust" ranks the rust doc first.
    #[test]
    fn bm25_ranks_relevant_first() {
        let items = vec![
            "A guide to cooking pasta with tomatoes".to_string(),
            "Rust programming language async runtime documentation".to_string(),
            "Python web framework tutorial".to_string(),
        ];
        let r = super::bm25_filter(&items, "rust documentation", 2);
        assert_eq!(r.len(), 2);
        assert_eq!(r[0]["index"], 1); // rust doc scores highest
    }

    // ponytail: one check for the op=markdown pipeline — htmd converts HTML to
    // real Markdown (script/style skipped) and bm25 prunes to the query-relevant
    // chunks (the batch_markdown path, minus the CDP hop).
    #[test]
    fn markdown_convert_and_prune() {
        let html = r#"<html><head><script>let x=1;</script><style>body{}</style></head>
<body><h1>ESP32 Drone</h1><p>Wiring the motors to the ESC and MPU6050 IMU.</p>
<pre><code>pinMode(13,OUTPUT);

still code inside the fence</code></pre>
<p>Unrelated cooking tips for pasta.</p></body></html>"#;
        let conv = htmd::HtmlToMarkdown::builder()
            .skip_tags(vec!["script", "style", "noscript"])
            .build();
        let md = conv.convert(html).unwrap();
        assert!(md.contains("# ESP32 Drone"));
        assert!(md.contains("Wiring the motors"));
        assert!(!md.contains("let x=1")); // script skipped, no JS dump
        // fence-aware chunking: the blank line inside the code block must NOT
        // split the fence — one chunk holds both opener and closer.
        let chunks = super::markdown_chunks(&md);
        let fenced = chunks
            .iter()
            .find(|c| c.contains("```"))
            .expect("fenced chunk");
        assert_eq!(fenced.matches("```").count(), 2);
        // prune + restore original order (index sort), drop the pasta chunk
        let mut kept = super::bm25_filter(&chunks, "motor wiring", 2);
        kept.sort_by_key(|v| v.get("index").and_then(|i| i.as_u64()).unwrap_or(u64::MAX));
        let joined = kept
            .iter()
            .filter_map(|v| v.get("text").and_then(|t| t.as_str()).map(String::from))
            .collect::<Vec<_>>()
            .join("\n\n");
        assert!(joined.contains("Wiring the motors"));
        assert!(!joined.contains("pasta")); // pruned as irrelevant
        let h = joined.find("# ESP32 Drone");
        let w = joined.find("Wiring the motors");
        assert!(h.is_some() && w.is_some() && h.unwrap() < w.unwrap()); // doc order kept
    }

    // ponytail: one check for the Chrome header contract — sec-ch-ua GREASE
    // brand (v=24) + Chrome brand major agree with the UA, so the HTTP layer
    // looks internally consistent (obscura's identity-alignment point).
    #[test]
    fn chrome_headers_agree_with_ua() {
        let h = super::browser_headers();
        let ua = h
            .iter()
            .find(|(k, _)| k == "User-Agent")
            .map(|(_, v)| v.clone())
            .unwrap_or_default();
        let sec = h
            .iter()
            .find(|(k, _)| k == "sec-ch-ua")
            .map(|(_, v)| v.clone())
            .unwrap_or_default();
        assert!(ua.contains("Chrome/"), "derived UA is a Chrome UA: {ua}");
        assert!(
            sec.contains("\"Google Chrome\";v=\""),
            "sec-ch-ua chrome brand: {sec}"
        );
        assert!(
            sec.contains("Not)A;Brand\";v=\"24\""),
            "GREASE brand: {sec}"
        );
        assert!(h.iter().all(|(k, v)| !k.is_empty() && !v.is_empty()));
    }

    // ponytail: one check for the spider allow/deny filter (branchy logic).
    // Sitemap parse is verified live — regex over simple XML, low risk.
    #[test]
    fn spider_filters_allow_deny() {
        let s = super::SpiderEngine::new(2, 10).with_filters(
            vec!["/product/".to_string()],
            vec!["/cart".to_string(), "/login".to_string()],
        );
        assert!(s.url_ok("https://site.com/product/1"));
        assert!(!s.url_ok("https://site.com/about")); // fails allow
        assert!(!s.url_ok("https://site.com/product/cart")); // fails deny
        // empty allow = allow all; deny still prunes
        let s2 = super::SpiderEngine::new(2, 10).with_filters(vec![], vec!["/login".to_string()]);
        assert!(s2.url_ok("https://site.com/product/1"));
        assert!(!s2.url_ok("https://site.com/login"));
    }

    // ponytail: one check for AutoThrottle math — fast server speeds up, a block
    // doubles (capped at max), and the politeness floor is never undercut.
    #[test]
    fn autothrottle_speeds_up_and_backs_off() {
        let s = super::SpiderEngine::new(2, 10)
            .with_delay_ms(100)
            .with_autothrottle(true, 200, 5000);
        let mut d = std::collections::HashMap::new();
        // fast server (50ms latency): delay moves down toward ~50, floored at 100
        let d1 = s.throttle_tick(&mut d, "fast.com", 50, true);
        assert!((100..200).contains(&d1));
        // slow-but-ok server (800ms): delay rises toward 800
        let d2 = s.throttle_tick(&mut d, "slow.com", 800, true);
        assert!((400..=800).contains(&d2));
        // blocked: doubles each time, capped at max
        let d3 = s.throttle_tick(&mut d, "blocked.com", 5, false);
        let d4 = s.throttle_tick(&mut d, "blocked.com", 5, false);
        assert!(
            d4 >= d3 * 2 || d4 >= 200,
            "block should double: {d3} -> {d4}"
        );
        let mut dmax = std::collections::HashMap::new();
        for _ in 0..10 {
            s.throttle_tick(&mut dmax, "capped.com", 1, false);
        }
        assert!(
            *dmax.get("capped.com").unwrap() <= 5000,
            "never exceeds max"
        );
    }

    // robots.txt: an `Allow:` carve-out must win inside a blocked tree, the
    // longest pattern decides, and a blank Disallow means "everything allowed".
    #[test]
    fn robots_allow_carve_out_wins_inside_disallowed_tree() {
        let r =
            super::RobotsRules::parse("User-agent: *\nDisallow: /private/\nAllow: /private/help\n");
        assert!(!r.allows("/private/secret"));
        assert!(r.allows("/private/help/page"));
        assert!(r.allows("/public"));
    }

    #[test]
    fn robots_other_agents_are_ignored() {
        let r = super::RobotsRules::parse(
            "User-agent: googlebot\nDisallow: /\n\nUser-agent: *\nDisallow: /tmp\n",
        );
        assert!(r.allows("/products"));
        assert!(!r.allows("/tmp/x"));
    }

    #[test]
    fn robots_wildcards_and_end_anchor() {
        let r = super::RobotsRules::parse("User-agent: *\nDisallow: /*/checkout$\n");
        assert!(!r.allows("/en/checkout"));
        assert!(r.allows("/en/checkout/step2"));
        assert!(r.allows("/en/cart"));
    }

    #[test]
    fn robots_blank_disallow_allows_everything() {
        let r = super::RobotsRules::parse("User-agent: *\nDisallow:\n");
        assert!(r.blocks_nothing());
        assert!(r.allows("/anything"));
    }

    #[test]
    fn robots_delay_floor_prefers_crawl_delay_then_request_rate() {
        let r = super::RobotsRules::parse("User-agent: *\nCrawl-delay: 1.5\n");
        assert_eq!(r.delay_floor_ms(), 1500);
        // Request-rate is the fallback: 6 requests / 60 s = one per 10 s.
        let r = super::RobotsRules::parse("User-agent: *\nRequest-rate: 6/60\n");
        assert_eq!(r.delay_floor_ms(), 10_000);
        // Neither present = no floor at all.
        let r = super::RobotsRules::parse("User-agent: *\nDisallow: /x\n");
        assert_eq!(r.delay_floor_ms(), 0);
    }

    #[test]
    fn robots_rules_never_lower_an_explicit_delay() {
        // The crawler takes max(delay_ms, floor) — a fast robots policy must not
        // speed up a caller who asked for a slower crawl.
        let r = super::RobotsRules::parse("User-agent: *\nCrawl-delay: 0.2\n");
        assert_eq!(2000u64.max(r.delay_floor_ms()), 2000);
    }

    #[test]
    fn robots_are_fetched_per_origin_and_cached() {
        use std::io::{Read, Write};
        // One-shot robots.txt server: accepts a single request, replies, exits —
        // so the listener is gone by the time the second call would need it.
        fn stub(body: &'static str) -> std::net::SocketAddr {
            let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            let addr = l.local_addr().unwrap();
            std::thread::spawn(move || {
                if let Ok((mut s, _)) = l.accept() {
                    let mut buf = [0u8; 1024];
                    let _ = s.read(&mut buf);
                    let resp = format!(
                        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                        body.len(),
                        body
                    );
                    let _ = s.write_all(resp.as_bytes());
                }
            });
            addr
        }
        let strict = stub("User-agent: *\nDisallow: /\n");
        let partial = stub("User-agent: *\nDisallow: /blocked\n");

        let engine = super::SpiderEngine::new(1, 2).with_respect_robots(true);
        let cache: super::RobotsCache =
            std::sync::Arc::new(tokio::sync::Mutex::new(std::collections::HashMap::new()));
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();

        let a = rt.block_on(engine.robots_for_origin(&format!("http://{strict}"), &cache));
        let b = rt.block_on(engine.robots_for_origin(&format!("http://{partial}"), &cache));
        // Different origins, different policies — not the seed's applied to all.
        assert!(!a.allows("/anything"));
        assert!(!b.allows("/blocked/x"));
        assert!(b.allows("/ok"));

        // Both servers are gone now: the answers above must come from the cache,
        // and a repeat call must still answer (no network, default would allow).
        let again = rt.block_on(engine.robots_for_origin(&format!("http://{partial}"), &cache));
        assert!(!again.allows("/blocked/x"));
        assert_eq!(cache.blocking_lock().len(), 2);
    }

    #[test]
    fn polite_delay_takes_the_largest_of_base_seed_and_origin() {
        // A stranger asking for 2 s must not be crawled at the seed's 0.2 s…
        assert_eq!(super::polite_delay_ms(0, 200, 2_000), 2_000);
        // …and a caller's explicit 3 s is never sped up by either policy.
        assert_eq!(super::polite_delay_ms(3_000, 200, 2_000), 3_000);
        // No robots / no floors: the caller's own delay stands.
        assert_eq!(super::polite_delay_ms(100, 0, 0), 100);
    }

    #[test]
    fn origin_of_normalises_scheme_host_and_port() {
        // Path/query/fragment never belong to the robots key.
        assert_eq!(
            super::origin_of("https://Example.com/a/b?q=1#frag"),
            "https://example.com"
        );
        assert_eq!(
            super::origin_of("http://localhost:8080/x"),
            "http://localhost:8080"
        );
        // Non-URL input keeps the old take(3) behaviour instead of panicking.
        assert_eq!(super::origin_of("not a url"), "not a url");
    }

    #[test]
    fn per_domain_cap_skips_capped_domains_and_keeps_order() {
        use std::collections::{HashMap, VecDeque};
        let q: VecDeque<(String, usize)> = [
            ("https://a.com/1", 0),
            ("https://a.com/2", 0),
            ("https://b.com/1", 0),
        ]
        .into_iter()
        .map(|(u, d)| (u.to_string(), d))
        .collect();

        let bfs = super::SpiderEngine::new(2, 10);
        let mut counts = HashMap::new();
        counts.insert("a.com".to_string(), 1usize);

        // a.com is at its cap (1 in flight): the b.com entry (index 2) is next,
        // and the a.com entries stay in the frontier — skipped, not dropped.
        assert_eq!(bfs.next_claim_index(&q, &counts, 1), Some(2));
        // No cap: the front stays the front.
        assert_eq!(bfs.next_claim_index(&q, &counts, 0), Some(0));
        // Everything capped: claim nothing (the worker waits, then retries).
        counts.insert("b.com".to_string(), 1);
        assert_eq!(bfs.next_claim_index(&q, &counts, 1), None);

        // DFS consumes the back, so it must skip a capped b.com and take the
        // last eligible a.com instead of silently reordering the crawl.
        let mut dfs_counts = HashMap::new();
        dfs_counts.insert("b.com".to_string(), 1usize);
        let dfs = super::SpiderEngine::new(2, 10).with_strategy(super::CrawlStrategy::Dfs);
        assert_eq!(dfs.next_claim_index(&q, &dfs_counts, 1), Some(1));
    }

    #[test]
    fn cache_ttl_expires_and_deletes_stale_entries() {
        let dir = std::env::temp_dir().join(format!(
            "webrain-cache-ttl-{}",
            std::process::id() as u64 ^ 0x5bd1_e995
        ));
        let _ = std::fs::remove_dir_all(&dir);
        let url = "https://example.com/ttl";
        let page = super::PageResult {
            url: url.into(),
            title: Some("T".into()),
            content: Some("body".into()),
            error: None,
            duration_ms: 0,
        };
        let plain = super::SpiderEngine::new(1, 2).with_cache_dir(Some(dir.clone()));
        plain.cache_put(url, &page, &[]);
        assert!(plain.cache_get(url).is_some(), "no TTL = always valid");

        // Age the entry: saved_at two minutes in the past.
        let path = plain.cache_file(url).expect("cache path");
        let mut entry: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs();
        entry["saved_at"] = serde_json::json!(now.saturating_sub(120));
        std::fs::write(&path, serde_json::to_string(&entry).unwrap()).unwrap();

        let ttl = super::SpiderEngine::new(1, 2)
            .with_cache_dir(Some(dir.clone()))
            .with_cache_ttl(Some(60));
        assert!(ttl.cache_get(url).is_none(), "older than TTL = miss");
        assert!(
            !path.exists(),
            "expired entry is removed for a clean refetch"
        );

        // TTL 0 / None is the same as no expiry.
        plain.cache_put(url, &page, &[]);
        let no_ttl = super::SpiderEngine::new(1, 2)
            .with_cache_dir(Some(dir.clone()))
            .with_cache_ttl(Some(0));
        assert!(no_ttl.cache_get(url).is_some());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn response_cache_round_trips_a_page_and_its_links() {
        let dir = std::env::temp_dir().join(format!(
            "webrain-cache-test-{}",
            std::process::id() as u64 ^ 0x9e37_79b9
        ));
        let _ = std::fs::remove_dir_all(&dir);
        let engine = super::SpiderEngine::new(2, 10).with_cache_dir(Some(dir.clone()));

        // Nothing cached yet.
        assert!(engine.cache_get("https://example.com/a").is_none());

        let page = super::PageResult {
            url: "https://example.com/a".into(),
            title: Some("A".into()),
            content: Some("hello".into()),
            error: None,
            duration_ms: 12,
        };
        engine.cache_put(
            "https://example.com/a",
            &page,
            &["https://example.com/b".to_string()],
        );
        let hit = engine
            .cache_get("https://example.com/a")
            .expect("cached page");
        assert_eq!(hit.title.as_deref(), Some("A"));
        assert_eq!(hit.content.as_deref(), Some("hello"));
        assert_eq!(hit.links, vec!["https://example.com/b".to_string()]);
        assert!(engine.cache_get("https://example.com/other").is_none());

        // A failure must never be cached: replaying it would look like the site
        // is still down after it recovered.
        let failed = super::PageResult {
            url: "https://example.com/bad".into(),
            title: None,
            content: None,
            error: Some("timeout".into()),
            duration_ms: 0,
        };
        engine.cache_put("https://example.com/bad", &failed, &[]);
        assert!(engine.cache_get("https://example.com/bad").is_none());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn crawl_stats_counts_challenges_separately_from_errors() {
        let mut s = super::CrawlStats::default();
        let page = |err: Option<&str>| super::PageResult {
            url: "https://x/".into(),
            title: None,
            content: None,
            error: err.map(str::to_string),
            duration_ms: 0,
        };
        s.record_page(&page(Some("challenge: cloudflare_challenge")));
        assert_eq!(s.challenged, 1);
        s.record_page(&page(Some("net::ERR_TIMED_OUT")));
        assert_eq!(s.challenged, 1, "a plain error is not a challenge");
        s.record_page(&page(None));
        assert_eq!(s.challenged, 1);
        // Every counter is present in the reply shape the tool merges.
        s.links_seen = 7;
        let v = serde_json::to_value(&s).unwrap();
        for key in [
            "links_seen",
            "links_offsite",
            "links_filtered",
            "links_robots",
            "links_duplicate",
            "challenged",
            "retries",
            "cache_hits",
            "cache_misses",
        ] {
            assert!(v.get(key).is_some(), "missing {key}");
        }
        assert_eq!(v["links_seen"].as_u64(), Some(7));
    }

    #[test]
    fn retry_backoff_grows_then_caps() {
        assert_eq!(super::retry_backoff_ms(0), 500);
        assert_eq!(super::retry_backoff_ms(1), 1_000);
        assert_eq!(super::retry_backoff_ms(3), 4_000);
        assert_eq!(super::retry_backoff_ms(6), 30_000); // 32 s capped
        assert_eq!(super::retry_backoff_ms(20), 30_000); // shift must not overflow
    }

    #[test]
    fn retry_after_parses_seconds_and_http_date() {
        let now = 1_445_412_000; // 2015-10-21T06:20:00Z
        assert_eq!(super::parse_retry_after("120", now), Some(120_000));
        // Same instant the header names (+8 min in the future).
        assert_eq!(
            super::parse_retry_after("Wed, 21 Oct 2015 07:28:00 GMT", now),
            Some(480_000)
        );
        // A date already in the past must not produce a negative wait.
        assert_eq!(
            super::parse_retry_after("Wed, 21 Oct 2015 07:28:00 GMT", now + 100_000),
            Some(0)
        );
        assert_eq!(super::parse_retry_after("later", now), None);
        assert_eq!(super::parse_retry_after("  ", now), None);
    }

    #[test]
    fn http_date_epoch_is_correct() {
        assert_eq!(
            super::parse_http_date_epoch("Sun, 06 Nov 1994 08:49:37 GMT"),
            Some(784_111_777)
        );
        assert_eq!(
            super::parse_http_date_epoch("Wed, 21 Oct 2015 07:28:00 GMT"),
            Some(1_445_412_480)
        );
        assert_eq!(super::parse_http_date_epoch("not a date"), None);
        assert_eq!(
            super::parse_http_date_epoch("Wed, 99 Oct 2015 07:28:00 GMT"),
            None
        );
    }

    /// Record-level dedupe: one changed field stays a duplicate, unrelated rows
    /// do not merge, and the count reports what was dropped.
    #[test]
    fn record_dedupe_merges_near_rows_only() {
        let rows = vec![
            serde_json::json!({"name": "Widget A", "price": "$10", "brand": "Acme"}),
            serde_json::json!({"name": "Widget A", "price": "$11", "brand": "Acme"}),
            serde_json::json!({"name": "Completely different product", "price": "$99", "brand": "Other"}),
        ];
        let (kept, dropped) = super::dedupe_records(&rows, super::RECORD_DUPLICATE_RADIUS);
        assert_eq!(dropped, 1, "one changed number is the same record shape");
        assert_eq!(kept.len(), 2);
        assert_eq!(kept[1]["name"], "Completely different product");
        // Radius 0 merges exact rows only.
        let (kept, dropped) = super::dedupe_records(&rows, 0);
        assert_eq!(dropped, 0);
        assert_eq!(kept.len(), 3);
    }

    #[test]
    fn url_alive_keeps_blocked_and_throttled_pages() {
        assert!(!super::url_alive(None));
        assert!(super::url_alive(Some(200)));
        assert!(super::url_alive(Some(403)), "blocked is not dead");
        assert!(super::url_alive(Some(429)), "throttled is not dead");
        assert!(!super::url_alive(Some(404)));
        assert!(!super::url_alive(Some(500)));
    }

    #[test]
    fn schema_fetches_keep_gates_and_errors_as_errors() {
        assert!(super::html_gate_error(200, "<html>ok</html>").is_none());
        let gate = super::html_gate_error(403, "<div class=\"g-recaptcha\"></div>").unwrap();
        assert!(gate.to_string().starts_with("challenge: captcha"), "{gate}");
        let dead = super::html_gate_error(404, "<html>missing</html>").unwrap();
        assert_eq!(dead.to_string(), "http status: 404");
    }

    #[test]
    fn http_text_decode_honours_the_content_type_charset() {
        let (bytes, _, _) = encoding_rs::SHIFT_JIS.encode("日本語のページ");
        assert_eq!(
            super::decode_http_text(&bytes, "text/html; charset=shift_jis"),
            "日本語のページ"
        );
        assert_eq!(
            super::decode_http_text(b"plain ascii", "text/html"),
            "plain ascii"
        );
    }

    #[test]
    fn a_robots_group_with_two_user_agents_keeps_its_rules() {
        // The canonical AdSense snippet: only the last UA line used to win, so
        // the Disallow (and the delay) of the whole group were dropped.
        let r = super::RobotsRules::parse(
            "User-agent: *\nUser-agent: Mediapartners-Google\nDisallow: /search\nCrawl-delay: 2\n",
        );
        assert!(!r.allows("/search/results"));
        assert_eq!(r.delay_floor_ms(), 2_000);
    }

    #[test]
    fn an_unreachable_robots_txt_means_disallow() {
        use std::io::{Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        std::thread::spawn(move || {
            if let Ok((mut s, _)) = listener.accept() {
                let mut buf = [0u8; 1024];
                let _ = s.read(&mut buf);
                let _ = s.write_all(
                    b"HTTP/1.1 503 Service Unavailable\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                );
            }
        });
        let engine = super::SpiderEngine::new(1, 1).with_respect_robots(true);
        let cache: super::RobotsCache =
            std::sync::Arc::new(tokio::sync::Mutex::new(std::collections::HashMap::new()));
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let rules = rt.block_on(engine.robots_for_origin(&format!("http://{addr}"), &cache));
        assert!(
            !rules.allows("/anything"),
            "RFC 9309 §2.3.1.4: an unreachable robots.txt means complete disallow"
        );
    }

    #[test]
    fn an_http_crawl_records_a_block_page_as_a_challenge() {
        use std::io::{Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        std::thread::spawn(move || {
            if let Ok((mut s, _)) = listener.accept() {
                let mut buf = [0u8; 2048];
                let _ = s.read(&mut buf);
                let body = "<html><head><title>Just a moment...</title></head><body>\
                            Performing security verification. Ray ID: abc</body></html>";
                let resp = format!(
                    "HTTP/1.1 403 Forbidden\r\nContent-Type: text/html\r\n\
                     cf-mitigated: challenge\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = s.write_all(resp.as_bytes());
            }
        });
        let rt = tokio::runtime::Runtime::new().unwrap();
        let engine = super::SpiderEngine::new(1, 1).with_delay_ms(0);
        let seed = format!("http://{addr}/");
        let (out, stats) = rt.block_on(engine.crawl_http(&seed, Vec::new(), None));
        let page = out.iter().find(|r| r.page.url == seed).unwrap();
        assert_eq!(
            page.page.error.as_deref(),
            Some("challenge: cloudflare_challenge")
        );
        assert!(page.page.content.is_none(), "the block page is not content");
        assert_eq!(
            stats.challenged, 1,
            "a recorded gate must reach stats.challenged on the HTTP path too"
        );
    }

    #[test]
    fn sitemap_locs_decode_xml_entities_and_cdata() {
        let xml = "<urlset><url><loc>https://x.example/f?c=1&amp;c2=2</loc></url>\
                   <url><loc><![CDATA[https://x.example/p]]></loc></url>\
                   <url><loc> https://x.example/plain </loc></url></urlset>";
        assert_eq!(
            super::sitemap_locs(xml),
            vec![
                "https://x.example/f?c=1&c2=2".to_string(),
                "https://x.example/p".to_string(),
                "https://x.example/plain".to_string(),
            ]
        );
    }

    #[test]
    fn link_resolution_honours_a_base_tag() {
        let html = r#"<html><head><base href="https://example.com/app/"></head>
                      <body><a href="page.aspx?id=1">x</a></body></html>"#;
        assert_eq!(
            super::parse_links_from_html(html, "https://example.com/other/index").unwrap(),
            vec!["https://example.com/app/page.aspx?id=1".to_string()]
        );
    }

    #[test]
    fn tailwind_classes_are_escaped_in_autoschema_selectors() {
        assert_eq!(super::css_escape_ident("md:flex"), "md\\:flex");
        let html = r#"<div class="md:flex"><h3>A</h3></div>
                      <div class="md:flex"><h3>B</h3></div>
                      <div class="md:flex"><h3>C</h3></div>"#;
        let candidate = super::autoschema_candidates(html, 3);
        let selector = candidate[0]["selector"].as_str().unwrap();
        assert!(selector.contains("md\\:flex"), "{selector}");
        let rows = super::extract_fields(
            html,
            selector,
            &[serde_json::json!({"name": "title", "selector": "h3"})],
        );
        assert_eq!(rows.len(), 3, "the escaped candidate must actually match");
    }

    #[test]
    fn a_backslash_selector_survives_the_generated_js_string() {
        // `.md\:flex` must reach querySelectorAll with its backslash intact; the
        // old escape only handled the quote, so JS ate it and threw.
        let js = super::build_extract_js("div.md\\:flex", &[], &[]);
        assert!(js.contains(r"querySelectorAll('div.md\\:flex')"), "{js}");
    }

    #[test]
    fn sitemap_seed_limit_bounds_the_inventory() {
        use std::io::{Read, Write};
        use std::sync::Arc;
        use std::sync::atomic::{AtomicBool, Ordering};

        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let addr = listener.local_addr().unwrap();
        let stop = Arc::new(AtomicBool::new(false));
        let stop_srv = stop.clone();
        let server = std::thread::spawn(move || {
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
            while !stop_srv.load(Ordering::Relaxed) && std::time::Instant::now() < deadline {
                let Ok((mut s, _)) = listener.accept() else {
                    std::thread::sleep(std::time::Duration::from_millis(5));
                    continue;
                };
                s.set_nonblocking(false).ok();
                let mut buf = [0u8; 4096];
                let n = s.read(&mut buf).unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]).to_string();
                let path = req.split_whitespace().nth(1).unwrap_or("/").to_string();
                let body = if path == "/sitemap.xml" {
                    format!(
                        "<sitemapindex><sitemap><loc>http://{addr}/leaf.xml</loc></sitemap></sitemapindex>"
                    )
                } else {
                    let mut leaf = String::from("<urlset>");
                    for i in 0..6 {
                        leaf.push_str(&format!("<url><loc>http://{addr}/page-{i}</loc></url>"));
                    }
                    leaf.push_str("</urlset>");
                    leaf
                };
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/xml\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = s.write_all(resp.as_bytes());
            }
        });

        let rt = tokio::runtime::Runtime::new().unwrap();
        let seed = format!("http://{addr}/sitemap.xml");
        let out = rt
            .block_on(async {
                tokio::task::spawn_blocking(move || {
                    super::sitemap_urls_limited(&seed, None, Some(3))
                })
                .await
            })
            .unwrap()
            .unwrap();
        stop.store(true, Ordering::Relaxed);
        let _ = server.join();
        assert_eq!(out["count"].as_u64(), Some(3), "{out}");
        assert_eq!(out["urls"].as_array().map(|a| a.len()), Some(3));
    }

    #[test]
    fn retry_after_ms_reads_a_live_retry_after_header() {
        // A real HEAD against a 429 stub: proves the probe reads the header, not
        // just the parser. std listener + one-shot thread, no test framework.
        use std::io::{Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let server = std::thread::spawn(move || {
            if let Ok((mut sock, _)) = listener.accept() {
                let mut buf = [0u8; 1024];
                let _ = sock.read(&mut buf);
                let _ = sock.write_all(
                    b"HTTP/1.1 429 Too Many Requests\r\nRetry-After: 2\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                );
            }
        });
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let got = rt.block_on(super::retry_after_ms(&format!("http://{addr}/throttled")));
        let _ = server.join();
        assert_eq!(got, Some(2_000));
    }
}

/// Spider engine: BFS, DFS, or BestFirst crawler (crawl4ai deep-crawl strategies).
/// ponytail: BFS/DFS = VecDeque front/back; BestFirst = insertion-sorted by
/// keyword-relevance score (max at front). Domain + robots filter at enqueue.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CrawlStrategy {
    Bfs,
    Dfs,
    BestFirst,
}

/// Parsed robots.txt policy for one origin — the RFC 9309 subset a crawler
/// actually acts on: `Allow` + `Disallow` with **longest-match** precedence
/// (`Allow` wins a tie, §2.2.2), `Crawl-delay`, and `Request-rate`.
///
/// Previously this was a lowercase `Vec<String>` of `Disallow` prefixes, so an
/// `Allow:` carve-out inside a blocked tree was ignored and `Crawl-delay` /
/// `Request-rate` never became a politeness floor.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RobotsRules {
    /// (is_allow, pattern) in file order.
    rules: Vec<(bool, String)>,
    /// `Crawl-delay: N` → milliseconds (fractional seconds truncated).
    pub crawl_delay_ms: u64,
    /// `Request-rate: N/S` → N requests per S seconds.
    pub request_rate: Option<(u32, u64)>,
}

impl RobotsRules {
    /// Parse the group(s) addressed to `*` (and anything before the first
    /// `User-agent`, which is how a one-group file is usually written).
    pub fn parse(txt: &str) -> Self {
        let mut out = Self::default();
        // A group is one or more `User-agent` lines followed by its rules.
        // `applies` is OR-ed across those lines, so the canonical snippet
        // `User-agent: *` + `User-agent: Mediapartners-Google` keeps its rules
        // (the old code overwrote `applies` per line and dropped them).
        let mut applies = false;
        let mut in_group = false;
        let mut saw_rule = false;
        for raw in txt.lines() {
            let line = raw.split('#').next().unwrap_or("").trim();
            let Some((k, v)) = line.split_once(':') else {
                continue;
            };
            let key = k.trim().to_ascii_lowercase();
            let val = v.trim().to_ascii_lowercase();
            if key == "user-agent" {
                if saw_rule {
                    // A rule ended the previous group; this line starts a new one.
                    applies = false;
                    saw_rule = false;
                }
                in_group = true;
                if val == "*" || val.is_empty() {
                    applies = true;
                }
                continue;
            }
            // Rules before the first User-agent belong to no group (RFC 9309
            // §2.2.1) and are ignored.
            if !in_group {
                continue;
            }
            match key.as_str() {
                "allow" if applies && !val.is_empty() => {
                    out.rules.push((true, val));
                    saw_rule = true;
                }
                "disallow" if applies && !val.is_empty() => {
                    out.rules.push((false, val));
                    saw_rule = true;
                }
                "crawl-delay" if applies => {
                    saw_rule = true;
                    if let Ok(secs) = val.parse::<f64>() {
                        if secs.is_finite() && secs > 0.0 {
                            out.crawl_delay_ms = (secs * 1000.0).round() as u64;
                        }
                    }
                }
                "request-rate" if applies => {
                    saw_rule = true;
                    if let Some((n, s)) = val.split_once('/') {
                        if let (Ok(n), Ok(s)) = (n.trim().parse::<u32>(), s.trim().parse::<u64>())
                            && n > 0
                            && s > 0
                        {
                            out.request_rate = Some((n, s));
                        }
                    }
                }
                "allow" | "disallow" | "crawl-delay" | "request-rate" => saw_rule = true,
                _ => {}
            }
        }
        out
    }

    /// The RFC 9309 §2.3.1.4 answer for an unreachable robots.txt (5xx or a
    /// transport failure): assume complete disallow rather than the old
    /// allow-everything default.
    pub fn disallow_all() -> Self {
        Self {
            rules: vec![(false, "/".to_string())],
            ..Self::default()
        }
    }

    /// Is anything forbidden? An empty rule set must not slow a crawl down.
    pub fn blocks_nothing(&self) -> bool {
        !self.rules.iter().any(|(allow, _)| !allow)
    }

    /// Longest matching rule wins; `Allow` wins an equal-length tie.
    pub fn allows(&self, path: &str) -> bool {
        let path = path.to_ascii_lowercase();
        let mut best: Option<(usize, bool)> = None;
        for (allow, pat) in &self.rules {
            if !robots_pattern_matches(pat, &path) {
                continue;
            }
            let len = pat.len();
            match best {
                Some((best_len, best_allow))
                    if len < best_len || (len == best_len && best_allow) => {}
                _ => best = Some((len, *allow)),
            }
        }
        best.map(|(_, allow)| allow).unwrap_or(true)
    }

    /// Politeness floor: `Crawl-delay`, else the `Request-rate` window divided
    /// by its request count. 0 = no floor.
    pub fn delay_floor_ms(&self) -> u64 {
        if self.crawl_delay_ms > 0 {
            return self.crawl_delay_ms;
        }
        match self.request_rate {
            Some((n, s)) if n > 0 => (s.saturating_mul(1000)) / u64::from(n),
            _ => 0,
        }
    }
}

/// robots pattern match: `*` = any run of characters, trailing `$` = end
/// anchor; otherwise the pattern is a path prefix (the RFC's default).
fn robots_pattern_matches(pat: &str, path: &str) -> bool {
    let anchored = pat.ends_with('$');
    let pat = if anchored { &pat[..pat.len() - 1] } else { pat };
    let mut rest = path;
    for (i, seg) in pat.split('*').enumerate() {
        if seg.is_empty() {
            continue;
        }
        if i == 0 {
            let Some(r) = rest.strip_prefix(seg) else {
                return false;
            };
            rest = r;
        } else {
            let Some(pos) = rest.find(seg) else {
                return false;
            };
            rest = &rest[pos + seg.len()..];
        }
    }
    !anchored || rest.is_empty()
}

/// PATH + QUERY of a link, lowercased — what robots rules are matched against.
/// Relative links fall back to the whole string.
///
/// Lowercasing is deliberate though RFC 9309 says matching SHOULD be case
/// sensitive: over-blocking is the safe direction for politeness, and a rule
/// `Disallow: /Admin` is more likely a case mistake than an intentional carve-out.
fn robots_path(link: &str) -> String {
    url::Url::parse(link)
        .map(|u| {
            let mut p = u.path().to_ascii_lowercase();
            if let Some(q) = u.query() {
                p.push('?');
                p.push_str(&q.to_ascii_lowercase());
            }
            p
        })
        .unwrap_or_else(|_| link.to_ascii_lowercase())
}

/// Politeness delay for one request: the caller's own delay, the seed policy's
/// floor, and the **target origin's** floor. The largest wins, so a host that
/// asks for 2 s is never crawled at the seed's 0.2 s (and a caller asking for
/// 3 s is never sped up by either).
/// Reserve the next start time for `domain`: `delay_ms` spacing that lets a
/// parallel batch overlap while the origin still sees spaced request starts.
fn reserve_start(
    starts: &mut std::collections::HashMap<String, tokio::time::Instant>,
    domain: &str,
    delay_ms: u64,
) -> tokio::time::Instant {
    let now = tokio::time::Instant::now();
    let at = starts.get(domain).copied().unwrap_or(now).max(now);
    starts.insert(
        domain.to_string(),
        at + std::time::Duration::from_millis(delay_ms),
    );
    at
}

async fn sleep_until(at: tokio::time::Instant) {
    let now = tokio::time::Instant::now();
    if at > now {
        tokio::time::sleep(at - now).await;
    }
}

fn polite_delay_ms(base_ms: u64, seed_floor_ms: u64, origin_floor_ms: u64) -> u64 {
    base_ms.max(seed_floor_ms).max(origin_floor_ms)
}

/// Backoff for the Nth retry of a page that failed or came back blocked.
/// 500 ms, 1 s, 2 s, 4 s … capped at 30 s. Deterministic on purpose: the crawl
/// is already paced per domain, and a jittered curve cannot be asserted in a
/// unit test.
fn retry_backoff_ms(attempt: u32) -> u64 {
    const BASE: u64 = 500;
    const CAP: u64 = 30_000;
    BASE.saturating_mul(1u64 << attempt.min(6)).min(CAP)
}

fn days_from_civil(y: i64, m: u32, d: u32) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * i64::from(mp) + 2) / 5 + i64::from(d) - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// `Retry-After` in either RFC 9309 form: delay-seconds (`120`) or an
/// IMF-fixdate (`Wed, 21 Oct 2015 07:28:00 GMT`). Returns milliseconds to wait,
/// clamped at 0 for a date already in the past.
fn parse_retry_after(value: &str, now_epoch: u64) -> Option<u64> {
    let v = value.trim();
    if v.is_empty() {
        return None;
    }
    if let Ok(secs) = v.parse::<u64>() {
        return Some(secs.saturating_mul(1000));
    }
    parse_http_date_epoch(v).map(|epoch| epoch.saturating_sub(now_epoch).saturating_mul(1000))
}

/// Epoch seconds for an IMF-fixdate (`Sun, 06 Nov 1994 08:49:37 GMT`), or
/// `None` when the string is not one. Hand-rolled so the crawler needs no date
/// dependency; the format is fixed-width and case-insensitive by month name.
fn parse_http_date_epoch(s: &str) -> Option<u64> {
    let parts: Vec<&str> = s.split_whitespace().collect();
    if parts.len() < 5 {
        return None;
    }
    // ["Wed,", "21", "Oct", "2015", "07:28:00", "GMT"] — the weekday and the
    // trailing zone are ignored (the format only ever carries GMT/UTC).
    let day: u32 = parts[1].parse().ok()?;
    let month = [
        "jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec",
    ]
    .iter()
    .position(|m| m.eq_ignore_ascii_case(parts[2]))? as u32
        + 1;
    let year: i64 = parts[3].parse().ok()?;
    let mut hms = parts[4].split(':');
    let hour: u64 = hms.next()?.parse().ok()?;
    let min: u64 = hms.next()?.parse().ok()?;
    let sec: u64 = hms.next()?.parse::<u64>().ok()?;
    if !(1..=31).contains(&day) || hour > 23 || min > 59 || sec > 60 {
        return None;
    }
    let days = days_from_civil(year, month, day);
    let secs = days * 86_400 + i64::try_from(hour * 3600 + min * 60 + sec).ok()?;
    u64::try_from(secs).ok()
}

/// Probe a blocked URL for `Retry-After` (HEAD, pooled agent, no browser).
/// The page itself already told the browser the status; this only reads the
/// header cheaply so the retry can wait exactly as long as the origin asked.
async fn retry_after_ms(url: &str) -> Option<u64> {
    let url = url.to_string();
    tokio::task::spawn_blocking(move || {
        // ureq 3 treats 4xx/5xx as errors by default, which would discard the
        // very header we are here for — the 429 response. Ask for the response
        // object regardless of status.
        // The crawl rotates exits like its page fetches: `browser_agent()` would
        // go out from the host IP and ignore WEBRAIN_PROXIES, so a proxied crawl
        // still contacted the origin directly for Retry-After information.
        let agent = http_agent(None).ok()?;
        let resp = browser_req(
            agent
                .head(&url)
                .config()
                .http_status_as_error(false)
                .build(),
        )
        .call()
        .ok()?;
        let raw = resp
            .headers()
            .get("retry-after")?
            .to_str()
            .ok()?
            .to_string();
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .ok()?
            .as_secs();
        parse_retry_after(&raw, now)
    })
    .await
    .ok()
    .flatten()
}

/// Host part of a crawl URL (`""` for a relative or malformed one). The single
/// definition used by the frontier, the throttle and the per-domain cap, so a
/// cap and a delay can never disagree about which domain a URL belongs to.
fn domain_of(url: &str) -> String {
    url.split('/').nth(2).unwrap_or("").to_string()
}

/// `scheme://host[:port]` — the key a robots policy is fetched and cached under.
fn origin_of(url: &str) -> String {
    if let Ok(u) = url::Url::parse(url)
        && let Some(host) = u.host_str()
    {
        return match u.port() {
            Some(p) => format!("{}://{host}:{p}", u.scheme()),
            None => format!("{}://{host}", u.scheme()),
        };
    }
    url.split('/').take(3).collect::<Vec<_>>().join("/")
}

/// Per-origin robots policies for one crawl. Built lazily: a cross-host crawl
/// asks each new origin for its own robots.txt instead of applying the seed's.
type RobotsCache =
    std::sync::Arc<tokio::sync::Mutex<std::collections::HashMap<String, RobotsRules>>>;

#[derive(Debug, Clone)]
pub struct SpiderEngine {
    max_depth: usize,
    max_pages: usize,
    strategy: CrawlStrategy,
    same_domain: bool,
    allowed_domains: Vec<String>,
    /// Prefetch mode (crawl4ai `prefetch=True`): use the link-only `discover_links`
    /// fast path (no innerText extraction) and return URLs only.
    discover_only: bool,
    /// Honor robots.txt Disallow for the seed origin (crawl4ai `check_robots_txt`).
    respect_robots: bool,
    /// KeywordRelevanceScorer for BestFirst (crawl4ai): URL scored by keyword hits.
    keywords: Vec<String>,
    /// Only follow URLs matching ALL of these regexes (LinkExtractor
    /// `allow` / spider-rs `whitelist_url`). Empty = allow all.
    allow: Vec<regex::Regex>,
    /// Skip URLs matching ANY of these regexes (`deny` / spider-rs
    /// `blacklist_url`). Applied after allow.
    deny: Vec<regex::Regex>,
    /// Retry a failed page fetch up to N extra times (200ms backoff between).
    retry: u32,
    /// Polite delay between page fetches, ms (spider-rs `with_delay`).
    delay_ms: u64,
    /// Hard wall-clock cap on the whole crawl, seconds (spider-rs `crawl_timeout`).
    crawl_timeout_secs: Option<u64>,
    /// AutoThrottle (AutoThrottle): per-domain adaptive delay tuned from
    /// observed latency. Speeds up on fast servers, doubles on a blocked/challenge
    /// response, capped at max. Floor = delay_ms (never undercut politeness).
    autothrottle: bool,
    autothrottle_start_delay_ms: u64,
    autothrottle_max_delay_ms: u64,
    /// Checkpoint/resume (crawldir): persist {queue, seen, results}
    /// atomically every N NEW pages so a long crawl survives interruption; a
    /// resumed run returns prior + new results without re-fetching. Deleted on
    /// a clean finish.
    crawldir: Option<std::path::PathBuf>,
    checkpoint_every: usize,
    /// Concurrent page fetches: N workers each drive their OWN tab (batch's
    /// session-routed pattern) so page loads overlap on real Chrome, obscura,
    /// and Lightpanda 1.0.7+. 1 = sequential (legacy behavior); legacy
    /// single-target backends always fall back to 1 regardless of this.
    concurrency: usize,
    /// Cap on concurrent requests to ONE domain inside a parallel crawl
    /// (0 = no per-domain cap). Global `concurrency` stays the worker count, so
    /// a wide crawl of one host can be held to e.g. 2 in flight while a crawl of
    /// many hosts still uses every worker.
    concurrency_per_domain: usize,
    /// Fetch pages with the pooled HTTP agent instead of a browser tab. Intended
    /// for link discovery on static sites: no tab, no JS, no 300 ms settle. A
    /// JS-rendered site still needs the browser path.
    http_only: bool,
    /// Render-if-needed: fetch every URL over HTTP first and only render the
    /// bodies that are JS shells (`render_need::needs_render`). A static site
    /// then costs ~100 ms/page instead of a tab + its load; a SPA still gets
    /// real content. Ignored when `http_only` is set.
    render_if_needed: bool,
    /// Seed the frontier from robots.txt / sitemap.xml before crawling, so a
    /// crawl can start from the published URL inventory instead of rediscovering
    /// it one depth at a time.
    seed_from_sitemap: bool,
    /// NavOpts applied to every page fetch (stealth is always injected by the
    /// backend; these control blocking, waiting, and timeout).
    nav_opts: NavOpts,
    /// Optional response cache directory: pages that loaded successfully are
    /// stored there and replayed on the next run instead of being re-fetched.
    /// This is a *development* aid (iterate on selectors without hitting the
    /// site); it is off unless the caller names a directory.
    cache_dir: Option<std::path::PathBuf>,
    /// Maximum age of a cached page, seconds (None = never expires). Only
    /// meaningful with `cache_dir`; an expired entry is refetched and replaced.
    cache_ttl_secs: Option<u64>,
    /// Cache counters are engine-level (Arc) because the parallel workers and
    /// the serial loop both report into one stats block.
    cache_hits: std::sync::Arc<std::sync::atomic::AtomicU64>,
    cache_misses: std::sync::Arc<std::sync::atomic::AtomicU64>,
}

impl Default for SpiderEngine {
    fn default() -> Self {
        Self {
            max_depth: 2,
            max_pages: 20,
            strategy: CrawlStrategy::Bfs,
            same_domain: true,
            allowed_domains: vec![],
            discover_only: false,
            respect_robots: false,
            keywords: vec![],
            allow: vec![],
            deny: vec![],
            retry: 0,
            delay_ms: 0,
            crawl_timeout_secs: None,
            autothrottle: false,
            autothrottle_start_delay_ms: 200,
            autothrottle_max_delay_ms: 30_000,
            crawldir: None,
            checkpoint_every: 10,
            concurrency: 1,
            concurrency_per_domain: 0,
            http_only: false,
            render_if_needed: false,
            seed_from_sitemap: false,
            nav_opts: NavOpts::default(),
            cache_dir: None,
            cache_ttl_secs: None,
            cache_hits: std::sync::Arc::new(std::sync::atomic::AtomicU64::new(0)),
            cache_misses: std::sync::Arc::new(std::sync::atomic::AtomicU64::new(0)),
        }
    }
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct SpiderResult {
    pub page: PageResult,
    pub depth: usize,
    pub links: Vec<String>,
}

/// One HTTP-crawl page before the frontier absorbs it. Canonical/noindex are
/// extracted from the body here and folded by the caller (which owns `visited`).
struct HttpFetched {
    page: PageResult,
    links: Vec<String>,
    retries: u64,
    canonical: Option<String>,
    noindex: bool,
}

/// One page stored by `cache_dir`, replayed on a later run.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
struct CachedPage {
    url: String,
    #[serde(default)]
    title: Option<String>,
    #[serde(default)]
    content: Option<String>,
    #[serde(default)]
    links: Vec<String>,
    /// Epoch seconds — informational only; the cache never expires on its own.
    #[serde(default)]
    saved_at: u64,
}

impl CachedPage {
    fn into_page(self) -> PageResult {
        PageResult {
            url: self.url,
            title: self.title,
            content: self.content,
            error: None,
            duration_ms: 0,
        }
    }
}

/// Per-crawl counters surfaced beside the results. Deliberately small and
/// additive: `pages_ok`/`pages_err` already exist in the tool reply, so these
/// explain *why* pages were skipped rather than duplicating the totals.
#[derive(Debug, Clone, Default, serde::Serialize)]
pub struct CrawlStats {
    /// Every link examined from a fetched page (before any filter).
    pub links_seen: u64,
    /// Dropped by the domain filter (`same_domain` / `allowed_domains`).
    pub links_offsite: u64,
    /// Dropped by the `allow`/`deny` URL filters.
    pub links_filtered: u64,
    /// Dropped by the robots policy.
    pub links_robots: u64,
    /// Already in the frontier/visited set (including query-param reorderings).
    pub links_duplicate: u64,
    /// Pages that ended as an anti-bot challenge after the retry budget.
    pub challenged: u64,
    /// Extra fetches spent on the retry budget (load failures + blocks).
    pub retries: u64,
    /// Pages folded to their `rel=canonical` target (the target was queued once).
    pub canonicalized: u64,
    /// Pages that answered `meta robots noindex` (fetched for links, not content).
    pub noindex: u64,
    /// Pages served from `cache_dir` instead of the network.
    pub cache_hits: u64,
    /// Pages the cache could not serve (empty or disabled cache counts 0).
    pub cache_misses: u64,
}

impl CrawlStats {
    /// Fold one finished page into the counters.
    pub fn record_page(&mut self, page: &PageResult) {
        if page
            .error
            .as_deref()
            .is_some_and(|e| e.starts_with("challenge:"))
        {
            self.challenged += 1;
        }
    }
}

/// Shared frontier/result state for the concurrent (multi-tab) crawl path. All
/// mutations — claim, enqueue, result-push, checkpoint — happen under ONE mutex
/// so workers can't double-crawl a URL or lose a result. Contention is nil vs
/// the ~100ms+ page loads each worker performs outside the lock.
struct SpiderShared {
    queue: std::collections::VecDeque<(String, usize)>,
    visited: std::collections::HashSet<String>,
    results: Vec<SpiderResult>,
    /// Pages claimed but not yet completed (budget accounting).
    inflight: usize,
    /// results.len() at which the next checkpoint save fires.
    next_checkpoint: usize,
    /// Constant per-crawl context (never checkpointed): seed host for the domain
    /// filter, the per-origin robots cache, its politeness floor, and the deadline.
    seed_host: String,
    robots_cache: RobotsCache,
    /// `max(delay_ms, robots.delay_floor_ms())` — computed once per crawl.
    polite_ms: u64,
    /// Counters surfaced in the tool reply (links_*, challenged, retries).
    stats: CrawlStats,
    /// Pages currently in flight per domain — the per-domain concurrency cap.
    inflight_domains: std::collections::HashMap<String, usize>,
    deadline: Option<std::time::Instant>,
}

/// Tracking/campaign parameters that never change the document a crawler gets;
/// keeping them turns one page into dozens of frontier entries.
fn is_tracking_param(param: &str) -> bool {
    let key = param
        .split_once('=')
        .map(|(k, _)| k)
        .unwrap_or(param)
        .to_ascii_lowercase();
    key.starts_with("utm_")
        || matches!(
            key.as_str(),
            "fbclid"
                | "gclid"
                | "dclid"
                | "gbraid"
                | "wbraid"
                | "mc_cid"
                | "mc_eid"
                | "yclid"
                | "msclkid"
                | "_ga"
                | "_gl"
                | "igshid"
                | "mkt_tok"
                | "ref_src"
                | "ref_url"
        )
}

/// Dedupe key for the crawl frontier: drop the fragment and sort the query
/// params, so `?b=2&a=1#top` and `?a=1&b=2` are the same page. Tracking
/// parameters are removed (they select a campaign, not a document); every other
/// rewrite is avoided — lowercasing a path or trimming a trailing slash can
/// change what the server returns, and a wrong page costs more than a duplicate.
fn canonical_url(url: &str) -> String {
    let head = match url.split_once('#') {
        // A hash route (`#/page/2`, `#!/x`) is a real page in an SPA; an anchor
        // (`#section`) is not. Dropping the former would lose whole routes.
        Some((_, f)) if f.starts_with('/') || f.starts_with('!') => return url.to_string(),
        Some((h, _)) => h,
        None => url,
    };
    match head.split_once('?') {
        None => head.to_string(),
        Some((path, q)) => {
            let mut params: Vec<&str> = q
                .split('&')
                .filter(|s| !s.is_empty() && !is_tracking_param(s))
                .collect();
            if params.is_empty() {
                return path.to_string();
            }
            params.sort_unstable();
            format!("{path}?{}", params.join("&"))
        }
    }
}

impl SpiderEngine {
    pub fn new(max_depth: usize, max_pages: usize) -> Self {
        Self {
            max_depth,
            max_pages,
            ..Default::default()
        }
    }

    pub fn with_strategy(mut self, s: CrawlStrategy) -> Self {
        self.strategy = s;
        self
    }
    pub fn with_same_domain(mut self, v: bool) -> Self {
        self.same_domain = v;
        self
    }
    pub fn with_allowed_domains(mut self, d: Vec<String>) -> Self {
        self.allowed_domains = d;
        self
    }
    pub fn with_discover_only(mut self, v: bool) -> Self {
        self.discover_only = v;
        self
    }
    pub fn with_respect_robots(mut self, v: bool) -> Self {
        self.respect_robots = v;
        self
    }
    pub fn with_keywords(mut self, k: Vec<String>) -> Self {
        self.keywords = k;
        self
    }
    /// Compile allow/deny regexes once. Invalid patterns are ignored (a bad deny
    /// regex must not silently let everything through — log it, skip the pattern).
    pub fn with_filters(mut self, allow: Vec<String>, deny: Vec<String>) -> Self {
        let compile = |pats: Vec<String>| -> Vec<regex::Regex> {
            pats.iter()
                .filter_map(|p| match regex::Regex::new(p) {
                    Ok(r) => Some(r),
                    Err(e) => {
                        tracing::warn!("spider filter regex invalid '{p}': {e}");
                        None
                    }
                })
                .collect()
        };
        self.allow = compile(allow);
        self.deny = compile(deny);
        self
    }
    pub fn with_retry(mut self, n: u32) -> Self {
        self.retry = n;
        self
    }
    pub fn with_delay_ms(mut self, ms: u64) -> Self {
        self.delay_ms = ms;
        self
    }
    /// Enable render-if-needed: HTTP first, render only a JS shell.
    pub fn with_render_if_needed(mut self, v: bool) -> Self {
        self.render_if_needed = v;
        self
    }
    /// 0 = no cap (Some(0) would make the deadline `now` and kill the crawl
    /// before the first page — treat it as "not set" at the shared entry point).
    pub fn with_crawl_timeout(mut self, secs: u64) -> Self {
        self.crawl_timeout_secs = if secs > 0 { Some(secs) } else { None };
        self
    }
    /// Enable AutoThrottle. `floor_ms` = the spider's own
    /// `delay_ms` floor (never undercut). `max_ms` caps the adaptive delay.
    pub fn with_autothrottle(mut self, enabled: bool, start_ms: u64, max_ms: u64) -> Self {
        self.autothrottle = enabled;
        self.autothrottle_start_delay_ms = start_ms.max(self.delay_ms);
        self.autothrottle_max_delay_ms = max_ms.max(self.autothrottle_start_delay_ms);
        self
    }
    /// Enable checkpoint/resume: persist crawl state every `every` pages to `dir`.
    pub fn with_checkpoint(mut self, dir: String, every: usize) -> Self {
        self.crawldir = if dir.is_empty() {
            None
        } else {
            Some(std::path::PathBuf::from(dir))
        };
        self.checkpoint_every = every.max(1);
        self
    }
    /// Concurrent multi-tab crawl width (real Chrome/obscura). 1 = sequential.
    pub fn with_concurrency(mut self, n: usize) -> Self {
        self.concurrency = n.max(1);
        self
    }
    /// Cap concurrent requests to one domain inside a parallel crawl
    /// (0 = no per-domain cap; the global worker count still applies).
    pub fn with_concurrency_per_domain(mut self, n: usize) -> Self {
        self.concurrency_per_domain = n;
        self
    }

    /// Replay successfully loaded pages from this directory instead of fetching
    /// them again (development aid for selector work). Empty = cache off.
    pub fn with_cache_dir(mut self, dir: Option<std::path::PathBuf>) -> Self {
        self.cache_dir = dir.filter(|d| !d.as_os_str().is_empty());
        self
    }

    /// Maximum age of a cached page, seconds. `None`/`0` = never expire: a
    /// replay stays valid until the file is deleted, which is what selector work
    /// wants. Set it when the cache is reused across sessions against a site
    /// whose content moves.
    pub fn with_cache_ttl(mut self, secs: Option<u64>) -> Self {
        self.cache_ttl_secs = secs.filter(|s| *s > 0);
        self
    }

    /// Cache file for a canonical URL: one JSON file per page, named by a
    /// stable hash so the directory is browsable and collisions are theoretical
    /// (64-bit DefaultHasher over the exact URL string).
    fn cache_file(&self, url: &str) -> Option<std::path::PathBuf> {
        use std::hash::{Hash, Hasher};
        let dir = self.cache_dir.as_ref()?;
        let mut h = std::collections::hash_map::DefaultHasher::new();
        url.hash(&mut h);
        Some(dir.join(format!("{:016x}.json", h.finish())))
    }

    /// Cached page for a URL, when the cache is on and the entry is readable.
    fn cache_get(&self, url: &str) -> Option<CachedPage> {
        let path = self.cache_file(url)?;
        let text = std::fs::read_to_string(&path).ok()?;
        let entry: CachedPage = serde_json::from_str(&text).ok()?;
        // A renamed/edited cache file must not serve another URL's page.
        if entry.url != url {
            return None;
        }
        // TTL: an entry older than the caller's window is a miss, and the file is
        // removed so a refetch can replace it cleanly. saved_at = 0 (hand-written
        // or older format) counts as expired whenever a TTL is set.
        if let Some(ttl) = self.cache_ttl_secs {
            let now = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_secs())
                .unwrap_or(0);
            if entry.saved_at.saturating_add(ttl) <= now {
                let _ = std::fs::remove_file(&path);
                return None;
            }
        }
        self.cache_hits
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        Some(entry)
    }

    /// Store a successful page + its links. Failures are never cached: replaying
    /// a transient error would look like a site that is still down. Writes are
    /// atomic (temp file + rename) so a killed crawl cannot leave half a JSON.
    fn cache_put(&self, url: &str, page: &PageResult, links: &[String]) {
        let Some(path) = self.cache_file(url) else {
            return;
        };
        if page.error.is_some() || page.content.is_none() {
            return;
        }
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let entry = CachedPage {
            url: url.to_string(),
            title: page.title.clone(),
            content: page.content.clone(),
            links: links.to_vec(),
            saved_at: std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_secs())
                .unwrap_or(0),
        };
        let Ok(json) = serde_json::to_string(&entry) else {
            return;
        };
        let tmp = path.with_extension("json.tmp");
        if std::fs::write(&tmp, json).is_ok() {
            let _ = std::fs::rename(&tmp, &path);
        }
    }

    fn cache_miss(&self) {
        if self.cache_dir.is_some() {
            self.cache_misses
                .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        }
    }
    /// Link-only crawls over plain HTTP: no browser tab. Falls back to the
    /// browser path only if the caller leaves this false (the default).
    pub fn with_http_only(mut self, v: bool) -> Self {
        self.http_only = v;
        self
    }
    /// Seed the frontier from robots.txt / sitemap.xml on a fresh crawl.
    pub fn with_sitemap_seed(mut self, v: bool) -> Self {
        self.seed_from_sitemap = v;
        self
    }
    pub fn with_nav_opts(mut self, opts: NavOpts) -> Self {
        self.nav_opts = opts;
        self
    }

    /// AutoThrottle: move the per-domain delay toward observed latency (fast
    /// servers speed up), or double it on a block (slow/hostile servers back off).
    /// Returns the delay to sleep before the next request to that domain.
    /// ponytail: `(cur + target) / 2` averaging like the reference crawler; block doubling
    /// capped at max; delay never below the politeness floor.
    fn throttle_tick(
        &self,
        delays: &mut std::collections::HashMap<String, u64>,
        domain: &str,
        latency_ms: u64,
        ok: bool,
    ) -> u64 {
        if !self.autothrottle {
            return self.delay_ms;
        }
        let floor = self.delay_ms;
        let cur = *delays
            .get(domain)
            .unwrap_or(&self.autothrottle_start_delay_ms);
        let new_delay = if ok {
            // Latency-driven: move halfway toward the server's real response
            // time (a slow server then steps toward `target` instead of jumping
            // straight to it — the old expression simplified to max(avg,target)).
            let target = latency_ms.max(floor);
            let avg = (cur + target) / 2;
            avg.min(self.autothrottle_max_delay_ms).max(floor)
        } else {
            // Blocked/challenge: double (or wait longer if the site already
            // slowed us down). A block never speeds the crawl up.
            cur.saturating_mul(2)
                .max(cur)
                .min(self.autothrottle_max_delay_ms)
                .max(floor)
        };
        delays.insert(domain.to_string(), new_delay);
        new_delay
    }

    /// LinkExtractor filter: URL must match every `allow` (if any) and
    /// no `deny`. Empty allow = pass.
    fn url_ok(&self, url: &str) -> bool {
        if !self.allow.is_empty() && !self.allow.iter().all(|r| r.is_match(url)) {
            return false;
        }
        !self.deny.iter().any(|r| r.is_match(url))
    }

    /// Checkpoint file: {queue: [[url, depth]...], seen: [...], results: [...]}.
    /// One JSON file, atomically rewritten (tmp + rename) so a crash never leaves
    /// a torn file that would read back as a fresh crawl. ponytail: no serde for
    /// the queue — (String, usize) pairs serialize fine as arrays.
    fn checkpoint_path(&self) -> Option<std::path::PathBuf> {
        self.crawldir.as_ref().map(|d| d.join("checkpoint.json"))
    }

    /// Persist crawl state: pending frontier + seen URLs + results collected so
    /// far. Crash-serious: a resumed crawl returns prior + new results, never
    /// re-fetches a seen URL, and respects the combined max_pages budget.
    fn save_checkpoint(
        &self,
        queue: &std::collections::VecDeque<(String, usize)>,
        visited: &std::collections::HashSet<String>,
        results: &[SpiderResult],
    ) {
        if let Some(json) = self.checkpoint_json(queue, visited, results) {
            self.write_checkpoint(&json);
        }
    }

    /// Serialize the crawl state. Pure in-memory work, so it can run while the
    /// crawl lock is held; the disk write is `write_checkpoint` and must not.
    fn checkpoint_json(
        &self,
        queue: &std::collections::VecDeque<(String, usize)>,
        visited: &std::collections::HashSet<String>,
        results: &[SpiderResult],
    ) -> Option<String> {
        self.checkpoint_path()?;
        let q: Vec<Value> = queue.iter().map(|(u, d)| json!([u, d])).collect();
        let saved_at = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        // No `visited` clone: serde serializes the set directly.
        let data = json!({"queue": q, "seen": visited, "results": results, "saved_at": saved_at});
        serde_json::to_string(&data).ok()
    }

    /// Atomic write. Blocking I/O — call it outside the crawl lock and off the
    /// async executor, or every worker stalls for the duration of the write.
    fn write_checkpoint(&self, json: &str) {
        let Some(path) = self.checkpoint_path() else {
            return;
        };
        let _ = std::fs::create_dir_all(path.parent().unwrap_or(std::path::Path::new(".")));
        let tmp = path.with_extension("json.tmp");
        if std::fs::write(&tmp, json).is_ok() {
            let _ = std::fs::rename(&tmp, &path);
        }
    }

    /// Restore {queue, seen, results}. Missing/corrupt checkpoint = fresh crawl.
    /// ponytail: read/parse failures and absent fields degrade to empty, never
    /// error — a resume is best-effort.
    fn load_checkpoint(
        &self,
    ) -> (
        std::collections::VecDeque<(String, usize)>,
        std::collections::HashSet<String>,
        Vec<SpiderResult>,
    ) {
        let mut queue = std::collections::VecDeque::new();
        let mut seen = std::collections::HashSet::new();
        let mut results = Vec::new();
        let Some(path) = self.checkpoint_path() else {
            return (queue, seen, results);
        };
        let Ok(raw) = std::fs::read_to_string(path) else {
            return (queue, seen, results);
        };
        let Ok(data) = serde_json::from_str::<Value>(&raw) else {
            return (queue, seen, results);
        };
        if let Some(q) = data.get("queue").and_then(|v| v.as_array()) {
            for item in q {
                if let (Some(u), Some(d)) = (item[0].as_str(), item[1].as_u64()) {
                    queue.push_back((u.to_string(), d as usize));
                }
            }
        }
        if let Some(s) = data.get("seen").and_then(|v| v.as_array()) {
            for u in s.iter().filter_map(|x| x.as_str()) {
                seen.insert(u.to_string());
            }
        }
        if let Some(r) = data.get("results").and_then(|v| v.as_array()) {
            for x in r {
                if let Ok(row) = serde_json::from_value::<SpiderResult>(x.clone()) {
                    results.push(row);
                }
            }
        }
        (queue, seen, results)
    }

    fn delete_checkpoint(&self) {
        if let Some(path) = self.checkpoint_path() {
            let _ = std::fs::remove_file(path);
        }
    }

    /// Accept a URL for crawling based on domain filter.
    fn domain_ok(&self, href: &str, seed_host: &str) -> bool {
        if self.allowed_domains.is_empty() && !self.same_domain {
            return true;
        }
        // ponytail: url::Url parse; if the href is a relative path or malformed, let it in
        let host = if let Ok(u) = url::Url::parse(href) {
            u.host_str().unwrap_or("").to_lowercase()
        } else {
            return true; // relative URLs pass
        };
        if !self.allowed_domains.is_empty() {
            return self
                .allowed_domains
                .iter()
                .any(|d| host == d.as_str() || host.ends_with(&format!(".{d}")));
        }
        host == seed_host || host.ends_with(&format!(".{seed_host}"))
    }

    /// Crawl the seed and return the pages (the stats-carrying variant is
    /// `crawl_with_stats`).
    pub async fn crawl(&self, browser: &CdpBackend, seed_url: &str) -> Vec<SpiderResult> {
        self.crawl_with_stats(browser, seed_url).await.0
    }

    /// Crawl the seed and return the pages plus the counter block the tool
    /// reports (`links_*`, `challenged`, `retries`).
    /// Browserless crawl entry point: no CDP backend at all.
    ///
    /// `crawl_with_stats` takes a backend because the browser branches need one;
    /// an `http_only` crawl (or a sitemap-seeded HTTP crawl) never touches a
    /// page, so the MCP layer uses this to run the advertised "no browser" mode
    /// on a machine where Chrome is not running at all.
    pub async fn crawl_http_only(&self, seed_url: &str) -> (Vec<SpiderResult>, CrawlStats) {
        let sitemap_seeds = if self.seed_from_sitemap {
            self.sitemap_seed_urls(seed_url)
        } else {
            Vec::new()
        };
        let (results, stats) = self.crawl_http(seed_url, sitemap_seeds, None).await;
        (results, stats)
    }

    pub async fn crawl_with_stats(
        &self,
        browser: &CdpBackend,
        seed_url: &str,
    ) -> (Vec<SpiderResult>, CrawlStats) {
        // Sitemap seeding happens before the path split: both the browser crawl
        // and the browserless one start from the published URL inventory.
        let sitemap_seeds = if self.seed_from_sitemap {
            self.sitemap_seed_urls(seed_url)
        } else {
            Vec::new()
        };
        // Link-only HTTP crawl: no tab, no JS, no 300 ms settle. Use this for
        // static sites and for `webrain_crawl {no_content:true,http_only:true}`;
        // a JS-rendered site still needs the browser path below.
        if self.http_only {
            return self.crawl_http(seed_url, sitemap_seeds, None).await;
        }
        // Render-if-needed: the same HTTP crawl, but a JS shell in the body pays
        // for ONE browser render instead of every URL paying for one. Measured
        // rationale: a static page costs a tab + its load (~1-20 s) for HTML a
        // pooled GET returns in ~100 ms; the 17,160-site study behind
        // render-if-needed measured 20 % faster with no coverage loss.
        if self.render_if_needed {
            return self
                .crawl_http(seed_url, sitemap_seeds, Some(browser))
                .await;
        }
        // Multi-tab concurrent crawl (real Chrome/obscura/Lightpanda 1.0.7+)
        // when concurrency > 1 on a multi-target backend. Legacy single-target
        // engines and concurrency = 1 fall through to the exact sequential path
        // below. The capability probe costs two scratch createTargets, so it
        // only runs when parallelism is actually requested.
        if self.concurrency > 1 && matches!(browser.single_target_probe().await, Ok(false)) {
            let seed_host = url::Url::parse(seed_url)
                .ok()
                .and_then(|u| u.host_str().map(String::from))
                .unwrap_or_default();
            let seed_origin = seed_url.split('/').take(3).collect::<Vec<_>>().join("/");
            let robots = if self.respect_robots {
                self.fetch_robots(&seed_origin).await
            } else {
                RobotsRules::default()
            };
            return self
                .crawl_parallel(browser, seed_url, seed_host, robots, sitemap_seeds)
                .await;
        }
        use std::collections::{HashSet, VecDeque};

        let seed_host = url::Url::parse(seed_url)
            .ok()
            .and_then(|u| u.host_str().map(String::from))
            .unwrap_or_default();

        // robots.txt: one fetch for the seed origin (per-origin fetch for
        // multi-domain crawls when same_domain is off). The parsed policy holds
        // Allow/Disallow precedence plus Crawl-delay / Request-rate.
        let seed_origin = seed_url.split('/').take(3).collect::<Vec<_>>().join("/");
        let robots: RobotsRules = if self.respect_robots {
            self.fetch_robots(&seed_origin).await
        } else {
            RobotsRules::default()
        };
        // Crawl-delay is a floor under the user's own delay, never an override:
        // asking for 2 s must not be silently lowered to 0.5 s by robots.
        let polite_ms = self.delay_ms.max(robots.delay_floor_ms());
        // Per-origin policies: the seed's is already fetched; any other host the
        // crawl reaches gets its own robots.txt on first use (claim-time check),
        // so a cross-host crawl never applies the seed's rules to a stranger.
        let robots_cache: RobotsCache =
            std::sync::Arc::new(tokio::sync::Mutex::new(std::collections::HashMap::new()));
        if self.respect_robots {
            robots_cache
                .lock()
                .await
                .insert(seed_origin.clone(), robots.clone());
        }

        let mut visited: HashSet<String> = HashSet::new();
        let mut queue: VecDeque<(String, usize)> = VecDeque::new();
        let mut results: Vec<SpiderResult> = Vec::new();
        let crawl_deadline = self
            .crawl_timeout_secs
            .map(|s| std::time::Instant::now() + std::time::Duration::from_secs(s));
        // AutoThrottle per-domain delays (learned during this crawl, not persisted).
        let mut throttle: std::collections::HashMap<String, u64> = std::collections::HashMap::new();

        // Checkpoint/resume: restore {queue, seen, results} from an interrupted
        // run so a resume returns prior + new results without re-fetching.
        if self.crawldir.is_some() {
            let (q, s, r) = self.load_checkpoint();
            queue = q;
            visited = s;
            results = r;
        }
        // Seed only a genuinely fresh crawl (empty frontier AND nothing seen). A
        // kept checkpoint must never re-seed — the old `queue.is_empty()` guard
        // re-crawled the whole site after a drained-but-kept checkpoint.
        if visited.is_empty() && queue.is_empty() {
            if sitemap_seeds.is_empty() {
                let seed = canonical_url(seed_url);
                visited.insert(seed.clone());
                queue.push_back((seed, 0));
            } else {
                for seed in sitemap_seeds.iter().take(self.max_pages) {
                    let seed = canonical_url(seed);
                    if visited.insert(seed.clone()) {
                        queue.push_back((seed, 0));
                    }
                }
            }
        }
        let mut since_checkpoint = 0usize;
        // Fresh counters for this crawl (the engine may be reused).
        self.cache_hits
            .store(0, std::sync::atomic::Ordering::Relaxed);
        self.cache_misses
            .store(0, std::sync::atomic::Ordering::Relaxed);
        let mut stats = CrawlStats::default();

        loop {
            // Budget AND deadline checked BEFORE popping, so an early stop never
            // drops the frontier item — a resume continues exactly where it left
            // off. The deadline used to be checked after the pop, and `pop` marks
            // the URL visited, so a crawl that ran out of wall clock lost one URL
            // on every run (never fetched, never resumed).
            if results.len() >= self.max_pages {
                break;
            }
            if let Some(deadline) = crawl_deadline {
                if std::time::Instant::now() >= deadline {
                    break; // wall-clock cap (spider-rs crawl_timeout) — stop the crawl.
                }
            }
            let Some((url, depth)) = self.pop(&mut queue) else {
                break;
            };

            let start = std::time::Instant::now();

            // robots policy for THIS url's origin (lazily fetched + cached).
            // Claim-time rather than enqueue-time is what makes it correct across
            // hosts: the origin is only known once the URL is about to load.
            let mut origin_floor_ms = 0u64;
            if self.respect_robots {
                let rules = self
                    .robots_for_origin(&origin_of(&url), &robots_cache)
                    .await;
                if !self.robots_ok(&rules, &url) {
                    stats.links_robots += 1;
                    continue;
                }
                // This host's own Crawl-delay/Request-rate, not the seed's.
                origin_floor_ms = rules.delay_floor_ms();
            }

            // AutoThrottle: sleep the learned delay for this domain before
            // fetching (floor = delay_ms; starts at autothrottle_start_delay_ms).
            let domain = url.split('/').nth(2).unwrap_or("").to_string();
            let pre_delay = if self.autothrottle {
                polite_delay_ms(
                    throttle
                        .get(&domain)
                        .copied()
                        .unwrap_or(self.autothrottle_start_delay_ms)
                        .max(self.delay_ms),
                    polite_ms,
                    origin_floor_ms,
                )
            } else {
                polite_delay_ms(self.delay_ms, polite_ms, origin_floor_ms)
            };
            if pre_delay > 0 {
                tokio::time::sleep(std::time::Duration::from_millis(pre_delay)).await;
            }

            // ponytail: discover_only uses the link-only fast path (no innerText,
            // no full-load fallback) — that's crawl4ai prefetch / "no navigation".
            // The response cache sits between the two: a cached page already has
            // its links, so replaying it skips the fetch entirely.
            let (page_result, links): (PageResult, Vec<String>) = if let Some(cached) =
                self.cache_get(&url)
            {
                let links = cached.links.clone();
                (cached.into_page(), links)
            } else if self.discover_only {
                match browser.discover_links(&url).await {
                    Ok(links) => (
                        PageResult {
                            url: url.clone(),
                            title: None,
                            content: None,
                            error: None,
                            duration_ms: start.elapsed().as_millis() as u64,
                        },
                        links,
                    ),
                    Err(e) => {
                        stats.record_page(&PageResult {
                            url: url.clone(),
                            title: None,
                            content: None,
                            error: Some(e.to_string()),
                            duration_ms: 0,
                        });
                        results.push(SpiderResult {
                            page: PageResult {
                                url: url.clone(),
                                title: None,
                                content: None,
                                error: Some(e.to_string()),
                                duration_ms: start.elapsed().as_millis() as u64,
                            },
                            depth,
                            links: vec![],
                        });
                        continue;
                    }
                }
            } else {
                // retry (spider-rs with_retry): re-fetch up to N times on error.
                let mut page_result: PageResult = PageResult {
                    url: url.clone(),
                    title: None,
                    content: None,
                    error: Some("unreached".into()),
                    duration_ms: 0,
                };
                let mut attempts = 0u32;
                loop {
                    match browser.navigate_opts(&url, &self.nav_opts).await {
                        Ok(state) => {
                            // A challenge page is a **blocked** response, not a
                            // successful fetch: back off (honouring Retry-After
                            // when the origin sent one) and try again while the
                            // retry budget lasts, instead of crawling the gate.
                            if let Some(kind) = &state.challenge {
                                if attempts < self.retry {
                                    // Capped like the HTTP path: a `Retry-After: 86400`
                                    // must not sleep a day inside one page (the crawl
                                    // deadline is only checked between pages).
                                    let wait = retry_backoff_ms(attempts)
                                        .max(retry_after_ms(&url).await.unwrap_or(0).min(30_000));
                                    attempts += 1;
                                    stats.retries += 1;
                                    tokio::time::sleep(std::time::Duration::from_millis(wait))
                                        .await;
                                    continue;
                                }
                                page_result = PageResult {
                                    url: url.clone(),
                                    title: Some(state.title.clone()),
                                    content: Some(state.text.chars().take(3000).collect()),
                                    error: Some(format!("challenge: {kind}")),
                                    duration_ms: start.elapsed().as_millis() as u64,
                                };
                                break;
                            }
                            page_result = PageResult {
                                url: url.clone(),
                                title: Some(state.title.clone()),
                                content: Some(state.text),
                                error: None,
                                duration_ms: start.elapsed().as_millis() as u64,
                            };
                            break;
                        }
                        Err(e) => {
                            if attempts >= self.retry {
                                page_result.error = Some(e.to_string());
                                page_result.duration_ms = start.elapsed().as_millis() as u64;
                                break;
                            }
                            let wait = retry_backoff_ms(attempts)
                                .max(retry_after_ms(&url).await.unwrap_or(0).min(30_000));
                            attempts += 1;
                            stats.retries += 1;
                            tokio::time::sleep(std::time::Duration::from_millis(wait)).await;
                        }
                    }
                }
                if page_result.error.is_some() {
                    stats.record_page(&page_result);
                    results.push(SpiderResult {
                        page: page_result,
                        depth,
                        links: vec![],
                    });
                    continue;
                }
                // ponytail: SPA/VitePress render links after initial DOM — short settle.
                tokio::time::sleep(std::time::Duration::from_millis(400)).await;
                let links = match browser
                    .evaluate("Array.from(document.querySelectorAll('a[href]')).map(a => a.href)")
                    .await
                {
                    Ok(v) => {
                        let mut hrefs = vec![];
                        if let Some(arr) = v.as_array() {
                            for item in arr {
                                if let Some(s) = item.as_str() {
                                    hrefs.push(s.to_string());
                                }
                            }
                        }
                        hrefs
                    }
                    Err(_) => vec![],
                };
                self.cache_miss();
                self.cache_put(&url, &page_result, &links);
                (page_result, links)
            };

            stats.record_page(&page_result);
            results.push(SpiderResult {
                page: page_result,
                depth,
                links: links.clone(),
            });

            if depth < self.max_depth {
                for link in &links {
                    stats.links_seen += 1;
                    let link = canonical_url(link);
                    if visited.contains(&link) {
                        stats.links_duplicate += 1;
                        continue;
                    }
                    if !self.domain_ok(&link, &seed_host) {
                        stats.links_offsite += 1;
                        continue;
                    }
                    if !self.url_ok(&link) {
                        stats.links_filtered += 1;
                        continue;
                    }
                    // robots is checked at claim time against the URL's own
                    // origin, not here (a link may point at another host).
                    visited.insert(link.clone());
                    self.push_link(&mut queue, link, depth + 1);
                }
            }

            // AutoThrottle: feed the finished request back. Blocked = the page
            // errored OR carried a challenge (non-2xx / gated) → double the delay.
            if self.autothrottle {
                let blocked = results
                    .last()
                    .map(|r| r.page.error.is_some())
                    .unwrap_or(false);
                let _ = self.throttle_tick(
                    &mut throttle,
                    &domain,
                    start.elapsed().as_millis() as u64,
                    !blocked,
                );
            }
            // No post-page sleep: the politeness floor already ran BEFORE this
            // fetch (pre_delay above), so sleeping again here halved every
            // requested rate — `--delay 500` behaved like 1000 ms per request.

            // Checkpoint: persist {queue, seen, results} every N NEW pages so a
            // long crawl survives interruption and resumes (crawldir).
            since_checkpoint += 1;
            if self.crawldir.is_some() && since_checkpoint >= self.checkpoint_every {
                since_checkpoint = 0;
                self.save_checkpoint(&queue, &visited, &results);
            }
        }

        // Checkpoint lifecycle: a fully drained frontier = finished crawl →
        // delete the checkpoint. Any early stop (max_pages budget, wall-clock
        // timeout, error left in the frontier) keeps it AND writes a final
        // snapshot, so the returned-but-unpersisted tail survives a crash
        // before the next resume.
        let queue_drained = queue.is_empty();
        if self.crawldir.is_some() {
            if queue_drained {
                self.delete_checkpoint();
            } else {
                self.save_checkpoint(&queue, &visited, &results);
            }
        }

        stats.cache_hits = self.cache_hits.load(std::sync::atomic::Ordering::Relaxed);
        stats.cache_misses = self.cache_misses.load(std::sync::atomic::Ordering::Relaxed);
        (results, stats)
    }

    /// Fetch and parse the seed origin's robots.txt once (blocking ureq off the
    /// executor, timed agent). Used by both crawl paths.
    ///
    /// The policy is applied by `RobotsRules::allows`, so `Allow:` carve-outs,
    /// `*`/`$` patterns and `Crawl-delay`/`Request-rate` are honoured rather
    /// than a bare list of `Disallow` prefixes.
    async fn fetch_robots(&self, seed_origin: &str) -> RobotsRules {
        let robots_url = format!("{seed_origin}/robots.txt");
        let fetched = tokio::task::spawn_blocking(move || -> anyhow::Result<(u16, String)> {
            // Same exit pool as the page fetches: a robots request from the host
            // IP while the pages rotate is both a privacy leak and a different
            // policy than the origin sees for the crawl.
            let agent = http_agent(None)?;
            let resp = browser_req(agent.get(&robots_url))
                .config()
                .http_status_as_error(false)
                .build()
                .call()?;
            let status = resp.status().as_u16();
            let content_type = resp
                .headers()
                .get("content-type")
                .and_then(|v| v.to_str().ok())
                .unwrap_or("text/plain")
                .to_string();
            let body = http_body_text(resp, &content_type)?;
            Ok((status, body))
        })
        .await
        .unwrap_or_else(|e| Err(anyhow::anyhow!("robots task failed: {e}")));
        match fetched {
            Ok((status, body)) if (200..300).contains(&status) => RobotsRules::parse(&body),
            // RFC 9309 §2.3.1.3: a 4xx robots.txt is unavailable, not a refusal.
            Ok((status, _)) if (400..500).contains(&status) => RobotsRules::default(),
            // RFC 9309 §2.3.1.4: 5xx or unreachable MUST mean complete disallow.
            // The old `.ok()` turned both into allow-all, the exact inverse, on
            // the WAF hosts where `respect_robots` matters most.
            Ok(_) | Err(_) => RobotsRules::disallow_all(),
        }
    }

    /// RFC 9309 robots match against PATH + QUERY for a link. Shared by both
    /// crawl paths so the serial and parallel decisions can never diverge.
    fn robots_ok(&self, robots: &RobotsRules, link: &str) -> bool {
        robots.blocks_nothing() || robots.allows(&robots_path(link))
    }

    /// GET with the crawl's retry policy.
    ///
    /// The browser crawl has always honoured a `429`/`503` + `Retry-After`; the
    /// HTTP crawl treated it as a failed page and moved on, so a rate-limited
    /// origin lost every URL after the first burst. A throttling answer waits
    /// what the origin asked for (capped at 30 s, the same cap the browser path
    /// uses) or the shared backoff when the header is absent/an HTTP-date, and
    /// retries up to `self.retry`; transport errors retry with the same backoff.
    async fn http_get_with_retry(
        &self,
        url: &str,
    ) -> anyhow::Result<(u16, String, Vec<u8>, Option<String>, u32)> {
        let mut attempt = 0u32;
        loop {
            // ureq is a blocking client. Calling it directly inside an async fn
            // parks a tokio worker for the whole request (tokio's guidance is
            // `spawn_blocking` for blocking I/O), which starved other sessions
            // and made a "parallel" batch only as parallel as the worker count.
            let target = url.to_string();
            let fetched = tokio::task::spawn_blocking(move || http_get_body(&target))
                .await
                .map_err(|e| anyhow::anyhow!("http fetch task failed: {e}"))?;
            match fetched {
                Ok((status, retry_after, content_type, body, gate)) => {
                    let retryable = matches!(status, 429 | 503) || gate.is_some();
                    if retryable && attempt < self.retry {
                        let wait = retry_after
                            .map(|s| s.saturating_mul(1000).min(30_000))
                            .unwrap_or_else(|| retry_backoff_ms(attempt));
                        tracing::debug!(url, status, wait, "crawl http throttled/gated — retrying");
                        tokio::time::sleep(std::time::Duration::from_millis(wait)).await;
                        attempt += 1;
                        continue;
                    }
                    return Ok((status, content_type, body, gate, attempt));
                }
                Err(e) => {
                    if attempt < self.retry {
                        tokio::time::sleep(std::time::Duration::from_millis(retry_backoff_ms(
                            attempt,
                        )))
                        .await;
                        attempt += 1;
                        continue;
                    }
                    return Err(e);
                }
            }
        }
    }

    /// Link crawl over plain HTTP, with an OPTIONAL browser for the pages that
    /// need one.
    ///
    /// `browser: None` is the browserless crawl (fast path for static sites).
    /// `browser: Some(b)` is render-if-needed: every URL is fetched over HTTP
    /// first and parsed there, and only a body that is a JS shell
    /// (`render_need::needs_render`) pays for one browser render. That keeps a
    /// static site at ~100 ms/page while a SPA still gets real content.
    async fn crawl_http(
        &self,
        seed_url: &str,
        sitemap_seeds: Vec<String>,
        browser: Option<&CdpBackend>,
    ) -> (Vec<SpiderResult>, CrawlStats) {
        use std::collections::{HashMap, HashSet, VecDeque};

        let mut stats = CrawlStats::default();

        let seed_host = url::Url::parse(seed_url)
            .ok()
            .and_then(|u| u.host_str().map(String::from))
            .unwrap_or_default();
        // Per-URL policy, fetched lazily and cached. The seed's rules do not apply
        // to another host, and `--no-same-domain` visits those — the old code
        // fetched ONE robots.txt (the seed's) and applied it to every URL.
        let robots_cache = RobotsCache::default();

        let mut visited: HashSet<String> = HashSet::new();
        let mut queue: VecDeque<(String, usize)> = VecDeque::new();
        if !sitemap_seeds.is_empty() {
            for seed in sitemap_seeds.iter().take(self.max_pages) {
                let seed = canonical_url(seed);
                if visited.insert(seed.clone()) {
                    queue.push_back((seed, 0));
                }
            }
        }
        if queue.is_empty() {
            let seed = canonical_url(seed_url);
            visited.insert(seed.clone());
            queue.push_back((seed, 0));
        }

        // `http_only` used to be serial even when `concurrency` was requested:
        // every page paid its full latency one after another. Fetch a batch at a
        // time instead. The browser path has its own pool; this one only batches
        // when no browser render is involved, because a shared `CdpBackend`
        // cannot be navigated concurrently from several futures.
        let parallel = browser.is_none() && self.concurrency > 1;
        let worker = if parallel { self.concurrency.max(1) } else { 1 };
        let engine = parallel.then(|| std::sync::Arc::new(self.clone()));
        // Start-time reservations per domain, so a parallel batch still spaces
        // requests to one host by `delay_ms` / robots Crawl-delay.
        let mut next_start: HashMap<String, tokio::time::Instant> = HashMap::new();

        let mut results = Vec::new();
        let deadline = self
            .crawl_timeout_secs
            .map(|s| std::time::Instant::now() + std::time::Duration::from_secs(s));
        if let Some(engine) = &engine {
            // Sliding window: keep `worker` fetches in flight and absorb results
            // in claim order. A fixed batch waits for its slowest page before the
            // next claim; this refills the pool as soon as any page finishes.
            use std::collections::BTreeMap;
            let mut tasks: tokio::task::JoinSet<(usize, String, usize, HttpFetched)> =
                tokio::task::JoinSet::new();
            let mut done: BTreeMap<usize, (String, usize, HttpFetched)> = BTreeMap::new();
            let mut next_seq = 0usize;
            let mut next_absorb = 0usize;
            loop {
                if results.len() >= self.max_pages {
                    break;
                }
                if let Some(dl) = deadline
                    && std::time::Instant::now() >= dl
                {
                    break;
                }
                while tasks.len() + done.len() < worker
                    && results.len() + tasks.len() + done.len() < self.max_pages
                {
                    let Some((url, depth, start_at)) = self
                        .claim_http_url(&mut queue, &robots_cache, &mut next_start, &mut stats)
                        .await
                    else {
                        break;
                    };
                    let seq = next_seq;
                    next_seq += 1;
                    let engine = engine.clone();
                    tasks.spawn(async move {
                        sleep_until(start_at).await;
                        let page = engine.fetch_http_page(&url, None).await;
                        (seq, url, depth, page)
                    });
                }
                if tasks.is_empty() && done.is_empty() {
                    break;
                }
                match tasks.join_next().await {
                    Some(Ok((seq, url, depth, page))) => {
                        done.insert(seq, (url, depth, page));
                    }
                    Some(Err(e)) => {
                        // A panicked worker loses its seq; do not guess an order.
                        tracing::warn!("http crawl worker failed: {e}");
                        break;
                    }
                    None => break,
                }
                while let Some((url, depth, fetched)) = done.remove(&next_absorb) {
                    next_absorb += 1;
                    self.absorb_http_result(
                        &url,
                        depth,
                        fetched,
                        &mut results,
                        &mut stats,
                        &mut visited,
                        &mut queue,
                        &seed_host,
                    );
                }
            }
            // Wait for whatever is still in flight so the reply is complete.
            while let Some(joined) = tasks.join_next().await {
                if let Ok((seq, url, depth, page)) = joined {
                    done.insert(seq, (url, depth, page));
                }
            }
            while let Some((url, depth, fetched)) = done.remove(&next_absorb) {
                next_absorb += 1;
                self.absorb_http_result(
                    &url,
                    depth,
                    fetched,
                    &mut results,
                    &mut stats,
                    &mut visited,
                    &mut queue,
                    &seed_host,
                );
            }
        } else {
            // Serial path: render_if_needed shares one browser backend.
            while results.len() < self.max_pages {
                if let Some(dl) = deadline
                    && std::time::Instant::now() >= dl
                {
                    break;
                }
                let Some((url, depth, start_at)) = self
                    .claim_http_url(&mut queue, &robots_cache, &mut next_start, &mut stats)
                    .await
                else {
                    break;
                };
                sleep_until(start_at).await;
                let fetched = self.fetch_http_page(&url, browser).await;
                self.absorb_http_result(
                    &url,
                    depth,
                    fetched,
                    &mut results,
                    &mut stats,
                    &mut visited,
                    &mut queue,
                    &seed_host,
                );
            }
        }
        stats.cache_hits = self.cache_hits.load(std::sync::atomic::Ordering::Relaxed);
        stats.cache_misses = self.cache_misses.load(std::sync::atomic::Ordering::Relaxed);
        (results, stats)
    }

    /// Claim the next robots-allowed URL and reserve its per-domain start slot.
    async fn claim_http_url(
        &self,
        queue: &mut std::collections::VecDeque<(String, usize)>,
        robots: &RobotsCache,
        next_start: &mut std::collections::HashMap<String, tokio::time::Instant>,
        stats: &mut CrawlStats,
    ) -> Option<(String, usize, tokio::time::Instant)> {
        loop {
            let (url, depth) = queue.pop_front()?;
            let mut origin_floor_ms = 0u64;
            if self.respect_robots {
                let rules = self.robots_for_origin(&origin_of(&url), robots).await;
                if !self.robots_ok(&rules, &url) {
                    stats.links_robots += 1;
                    continue;
                }
                origin_floor_ms = rules.delay_floor_ms();
            }
            let wait = polite_delay_ms(self.delay_ms, self.delay_ms, origin_floor_ms);
            let start_at = reserve_start(next_start, &domain_of(&url), wait);
            return Some((url, depth, start_at));
        }
    }

    /// Fold one fetched page into results/stats/frontier. Shared by the serial
    /// and parallel HTTP paths so canonical/noindex/link rules cannot drift.
    #[allow(clippy::too_many_arguments)]
    fn absorb_http_result(
        &self,
        url: &str,
        depth: usize,
        fetched: HttpFetched,
        results: &mut Vec<SpiderResult>,
        stats: &mut CrawlStats,
        visited: &mut std::collections::HashSet<String>,
        queue: &mut std::collections::VecDeque<(String, usize)>,
        seed_host: &str,
    ) {
        let HttpFetched {
            page,
            links,
            retries,
            canonical,
            noindex,
        } = fetched;
        stats.retries += retries;
        stats.record_page(&page);
        // Fold `rel=canonical`: a faceted/parameterised URL that names another
        // page must not be crawled as separate content. Only same-domain targets
        // (the frontier's own filter decides).
        if let Some(canonical) = canonical {
            let canonical = canonical_url(&canonical);
            if canonical != canonical_url(url)
                && self.domain_ok(&canonical, seed_host)
                && visited.insert(canonical.clone())
            {
                stats.canonicalized += 1;
                self.push_link(queue, canonical, depth + 1);
            }
        }
        if noindex {
            stats.noindex += 1;
        }
        // Iterate the owned vec, then move it into the result: the old version
        // cloned the whole link list per page just to keep the result copy.
        if depth < self.max_depth {
            for link in &links {
                let link = canonical_url(link);
                stats.links_seen += 1;
                if visited.contains(&link) {
                    stats.links_duplicate += 1;
                    continue;
                }
                if !self.domain_ok(&link, seed_host) {
                    stats.links_offsite += 1;
                    continue;
                }
                if !self.url_ok(&link) {
                    stats.links_filtered += 1;
                    continue;
                }
                visited.insert(link.clone());
                self.push_link(queue, link, depth + 1);
            }
        }
        results.push(SpiderResult { page, depth, links });
    }

    /// Fetch + parse one URL for the HTTP crawl. Cache-aware, content-type aware,
    /// and (when a browser is supplied) render-if-needed aware. Canonical and
    /// noindex are reported for the caller to fold into the frontier.
    async fn fetch_http_page(&self, url: &str, browser: Option<&CdpBackend>) -> HttpFetched {
        let start = std::time::Instant::now();
        let mut retries = 0u64;
        let (title, content, links, error, canonical, noindex) = if let Some(cached) =
            self.cache_get(url)
        {
            (
                cached.title,
                cached.content,
                cached.links.clone(),
                None,
                None,
                false,
            )
        } else {
            self.cache_miss();
            match self.http_get_with_retry(url).await {
                Ok((status, content_type, bytes, gate, attempts)) => {
                    retries = u64::from(attempts);
                    if let Some(kind) = gate {
                        // A block/challenge body is not content, and its links
                        // are not the site's links.
                        (
                            None,
                            None,
                            Vec::new(),
                            Some(format!("challenge: {kind}")),
                            None,
                            false,
                        )
                    } else if !(200..400).contains(&status) {
                        (
                            None,
                            None,
                            Vec::new(),
                            Some(format!("GET {url} -> {status}")),
                            None,
                            false,
                        )
                    } else if is_pdf_content_type(&content_type) {
                        let text = tokio::task::spawn_blocking(move || pdf_text_from_bytes(&bytes))
                            .await
                            .ok()
                            .and_then(Result::ok)
                            .filter(|t| !t.trim().is_empty());
                        match text {
                            Some(t) => (None, Some(t), Vec::new(), None, None, false),
                            None => (
                                None,
                                None,
                                Vec::new(),
                                Some(format!("pdf: no text layer at {url} (OCR needed?)")),
                                None,
                                false,
                            ),
                        }
                    } else if !is_html_content_type(&content_type) {
                        if is_textual_content_type(&content_type) {
                            let text = decode_http_text(&bytes, &content_type);
                            // The raw bytes can be up to 32 MB; release them
                            // before the text is carried into the reply.
                            drop(bytes);
                            (None, Some(text), Vec::new(), None, None, false)
                        } else {
                            (
                                None,
                                None,
                                Vec::new(),
                                Some(format!("skipped: content-type {content_type}")),
                                None,
                                false,
                            )
                        }
                    } else {
                        let body = decode_http_text(&bytes, &content_type);
                        // One parse answers links, canonical and noindex; the raw
                        // bytes are no longer needed.
                        drop(bytes);
                        // The render decision only applies when a browser was
                        // supplied: a browserless crawl parses whatever HTML
                        // it got (links at least) instead of calling a short
                        // page an error.
                        if let Some(b) = browser.filter(|_| crate::render_need::needs_render(&body))
                        {
                            match b.navigate_opts(url, &self.nav_opts).await {
                                Ok(st) if st.challenge.is_none() => {
                                    (Some(st.title), Some(st.text), st.links, None, None, false)
                                }
                                Ok(st) => (
                                    Some(st.title),
                                    None,
                                    Vec::new(),
                                    Some(format!(
                                        "challenge: {}",
                                        st.challenge.unwrap_or_else(|| "blocked".into())
                                    )),
                                    None,
                                    false,
                                ),
                                Err(e) => {
                                    (None, None, Vec::new(), Some(e.to_string()), None, false)
                                }
                            }
                        } else {
                            // A 200-status consent/challenge wall is still a
                            // gate; the browser path checks this, and a
                            // browserless crawl used to record the wall as
                            // the site's content.
                            let title = crate::render_need::title(&body);
                            let text = crate::render_need::main_text(&body);
                            if let Some(kind) = crate::browser::detect_antibot(&title, &text) {
                                (
                                    Some(title),
                                    None,
                                    Vec::new(),
                                    Some(format!("challenge: {kind}")),
                                    None,
                                    false,
                                )
                            } else if crate::browser::detect_consent(&title, &text).is_some() {
                                // A CMP banner is not the article. The browser
                                // path can accept it; a browserless crawl must
                                // not store the wall as the page's content.
                                (
                                        Some(title),
                                        None,
                                        Vec::new(),
                                        Some(
                                            "consent: cookie wall — accept it in a browser (or crawl a URL that skips the wall)"
                                                .to_string(),
                                        ),
                                        None,
                                        false,
                                    )
                            } else {
                                // One DOM parse for links + canonical + noindex.
                                let (links, canonical, noindex) = parse_html_facts(&body, url);
                                (Some(title), Some(text), links, None, canonical, noindex)
                            }
                        }
                    }
                }
                Err(e) => (None, None, Vec::new(), Some(e.to_string()), None, false),
            }
        };
        let page = PageResult {
            url: url.to_string(),
            title,
            content,
            error,
            duration_ms: start.elapsed().as_millis() as u64,
        };
        // Only a successful page is stored; cache_put itself refuses errors.
        self.cache_put(url, &page, &links);
        HttpFetched {
            page,
            links,
            retries,
            canonical,
            noindex,
        }
    }

    /// The published URL inventory: robots.txt → sitemap index → leaves. Empty
    /// when the site exposes no sitemap, so callers can fall back to BFS.
    fn sitemap_seed_urls(&self, seed_url: &str) -> Vec<String> {
        match sitemap_urls_limited(seed_url, None, Some(self.max_pages)) {
            Ok(v) => v
                .get("urls")
                .and_then(|a| a.as_array())
                .map(|a| {
                    a.iter()
                        .filter_map(|u| u.as_str().map(String::from))
                        .collect()
                })
                .unwrap_or_default(),
            Err(e) => {
                tracing::debug!("sitemap seed failed for {seed_url}: {e}");
                Vec::new()
            }
        }
    }

    /// The policy for one origin, fetching it on first use and caching it for
    /// the rest of the crawl. A cross-host crawl therefore obeys each site's own
    /// rules instead of the seed's. Two workers racing on a brand-new origin can
    /// both fetch it — idempotent, and rarer than the fetch itself.
    async fn robots_for_origin(&self, origin: &str, cache: &RobotsCache) -> RobotsRules {
        if !self.respect_robots {
            return RobotsRules::default();
        }
        if let Some(r) = cache.lock().await.get(origin) {
            return r.clone();
        }
        let rules = self.fetch_robots(origin).await;
        cache.lock().await.insert(origin.to_string(), rules.clone());
        rules
    }

    /// Parallel multi-tab crawl: N workers, each owning its own tab (opened via
    /// the backend, driven through a per-session CDP session — batch's proven
    /// pattern), pull URLs from the shared frontier and load them concurrently.
    /// State (queue/visited/results) is shared behind ONE mutex so no URL is
    /// double-crawled and checkpointing stays consistent with the serial path.
    async fn crawl_parallel(
        &self,
        browser: &CdpBackend,
        seed_url: &str,
        seed_host: String,
        robots: RobotsRules,
        sitemap_seeds: Vec<String>,
    ) -> (Vec<SpiderResult>, CrawlStats) {
        use std::collections::{HashMap, HashSet, VecDeque};

        // Restore prior crawl state (frontier + collected results) like the
        // serial path — a resume returns prior + new results.
        let mut queue: VecDeque<(String, usize)> = VecDeque::new();
        let mut visited: HashSet<String> = HashSet::new();
        let mut results: Vec<SpiderResult> = Vec::new();
        if self.crawldir.is_some() {
            let (q, s, r) = self.load_checkpoint();
            queue = q;
            visited = s;
            results = r;
        }
        if visited.is_empty() && queue.is_empty() {
            if sitemap_seeds.is_empty() {
                let seed = canonical_url(seed_url);
                visited.insert(seed.clone());
                queue.push_back((seed, 0));
            } else {
                for seed in sitemap_seeds.iter().take(self.max_pages) {
                    let seed = canonical_url(seed);
                    if visited.insert(seed.clone()) {
                        queue.push_back((seed, 0));
                    }
                }
            }
        }
        // Combined budget across resumes: prior results count toward max_pages.
        let next_checkpoint = results.len() + self.checkpoint_every;
        let deadline = self
            .crawl_timeout_secs
            .map(|s| std::time::Instant::now() + std::time::Duration::from_secs(s));

        let shared = std::sync::Arc::new(tokio::sync::Mutex::new(SpiderShared {
            queue,
            visited,
            results,
            inflight: 0,
            next_checkpoint,
            seed_host,
            robots_cache: {
                let mut m = std::collections::HashMap::new();
                if self.respect_robots {
                    m.insert(origin_of(seed_url), robots.clone());
                }
                std::sync::Arc::new(tokio::sync::Mutex::new(m))
            },
            polite_ms: self.delay_ms.max(robots.delay_floor_ms()),
            stats: CrawlStats::default(),
            inflight_domains: std::collections::HashMap::new(),
            deadline,
        }));
        // Per-domain learned delay (autothrottle) + polite start-spacing gate.
        let throttle = std::sync::Arc::new(tokio::sync::Mutex::new(HashMap::<String, u64>::new()));
        // Keyed by host. `delay` is the gap between request STARTS — 500 ms is
        // 2 req/s — so one global slot made two hosts split those 2 between
        // them; keyed, each host gets its own 2.
        let gate: std::sync::Arc<tokio::sync::Mutex<HashMap<String, tokio::time::Instant>>> =
            std::sync::Arc::new(tokio::sync::Mutex::new(HashMap::new()));

        let engine = std::sync::Arc::new(self.clone());
        let workers = self.concurrency.max(1);
        let mut handles = Vec::with_capacity(workers);
        for _ in 0..workers {
            let e = engine.clone();
            let b = browser.clone();
            let sh = shared.clone();
            let th = throttle.clone();
            let ga = gate.clone();
            handles.push(tokio::spawn(async move {
                Self::spider_worker(e, b, sh, th, ga).await;
            }));
        }
        for h in handles {
            let _ = h.await;
        }

        // Fully drained = finished crawl → drop the checkpoint. Any early stop
        // (budget/timeout) keeps it plus a final snapshot so the returned-but-
        // unpersisted tail survives a crash before the next resume.
        {
            let sh = shared.lock().await;
            if self.crawldir.is_some() {
                if sh.queue.is_empty() && sh.inflight == 0 {
                    self.delete_checkpoint();
                } else {
                    self.save_checkpoint(&sh.queue, &sh.visited, &sh.results);
                }
            }
        }
        // Every worker is joined, so the results can be moved out instead of
        // cloned — a clone would duplicate every page body at peak memory.
        let mut sh = shared.lock().await;
        let mut stats = sh.stats.clone();
        stats.cache_hits = self.cache_hits.load(std::sync::atomic::Ordering::Relaxed);
        stats.cache_misses = self.cache_misses.load(std::sync::atomic::Ordering::Relaxed);
        (std::mem::take(&mut sh.results), stats)
    }

    /// Fetch one page on a given tab session (concurrent path). Mirrors
    /// navigate_opts's text semantics — interactive wait, sparse (<500 chars)
    /// full-load fallback, 3000-char cap, SPA settle before link extraction —
    /// but drives the worker's OWN session instead of the shared active tab, so
    /// N workers load N pages in parallel.
    async fn fetch_page_session(
        &self,
        browser: &CdpBackend,
        sid: &str,
        url: &str,
        start: std::time::Instant,
    ) -> (PageResult, Vec<String>, u32) {
        let links_expr = crate::browser::PAGE_LINKS_JS;
        // Extra fetches spent on this page (reported in the crawl stats).
        let mut retries_used = 0u32;
        // Replayed page: no network, no polite delay, no retries.
        if let Some(cached) = self.cache_get(url) {
            let links = cached.links.clone();
            return (cached.into_page(), links, 0);
        }
        self.cache_miss();

        // Discover-only fast path (crawl4ai prefetch): short-cap nav + links only.
        if self.discover_only {
            let mut opts = self.nav_opts.clone();
            opts.wait_timeout_secs = Some(opts.wait_timeout_secs.unwrap_or(4).min(4));
            let mut links = Vec::new();
            let mut err = None;
            match browser.navigate_session_opts(sid, url, &opts).await {
                Ok(_) => match browser.eval_session(sid, links_expr).await {
                    Ok(v) => {
                        if let Some(arr) = v.as_array() {
                            for item in arr {
                                if let Some(s) = item.as_str() {
                                    links.push(s.to_string());
                                }
                            }
                        }
                    }
                    Err(e) => err = Some(e.to_string()),
                },
                Err(e) => err = Some(e.to_string()),
            }
            return (
                PageResult {
                    url: url.to_string(),
                    title: None,
                    content: None,
                    error: err,
                    duration_ms: start.elapsed().as_millis() as u64,
                },
                links,
                0,
            );
        }

        let mut page = PageResult {
            url: url.to_string(),
            title: None,
            content: None,
            error: Some("unreached".into()),
            duration_ms: 0,
        };
        let mut attempts = 0u32;
        loop {
            let fetched: Result<(String, String), anyhow::Error> = async {
                browser
                    .navigate_session_opts(sid, url, &self.nav_opts)
                    .await?;
                let title = browser
                    .eval_session(sid, "document.title")
                    .await?
                    .as_str()
                    .unwrap_or("")
                    .to_string();
                let mut text = browser
                    .eval_session(sid, "document.body ? document.body.innerText || '' : ''")
                    .await?
                    .as_str()
                    .unwrap_or("")
                    .to_string();
                // Sparse (<500 chars) → wait for full load, re-read (navigate_opts
                // parity — a slow SPA shouldn't yield a half-empty page).
                if text.chars().count() < 500 {
                    let cap2 = self.nav_opts.wait_timeout_secs.unwrap_or(6);
                    let s2 = std::time::Instant::now();
                    loop {
                        let rs = browser
                            .eval_session(sid, "document.readyState")
                            .await?
                            .as_str()
                            .unwrap_or("")
                            .to_string();
                        if rs == "complete" || s2.elapsed().as_secs() > cap2 {
                            break;
                        }
                        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
                    }
                    text = browser
                        .eval_session(sid, "document.body ? document.body.innerText || '' : ''")
                        .await?
                        .as_str()
                        .unwrap_or("")
                        .to_string();
                }
                // Gated page = blocked response. Fail the attempt so the retry
                // loop backs off (and honours Retry-After) instead of recording
                // the challenge page as crawled content. Same classifier the
                // serial path uses, so both paths agree on what a block is.
                if let Some(kind) = crate::browser::detect_antibot(&title, &text) {
                    anyhow::bail!("challenge: {kind}");
                }
                Ok((title, text))
            }
            .await;
            match fetched {
                Ok((title, text)) => {
                    page = PageResult {
                        url: url.to_string(),
                        title: Some(title),
                        content: Some(text),
                        error: None,
                        duration_ms: start.elapsed().as_millis() as u64,
                    };
                    break;
                }
                Err(e) => {
                    if attempts >= self.retry {
                        page.error = Some(e.to_string());
                        page.duration_ms = start.elapsed().as_millis() as u64;
                        break;
                    }
                    // Same 30 s cap as the other retry sites.
                    let wait = retry_backoff_ms(attempts)
                        .max(retry_after_ms(url).await.unwrap_or(0).min(30_000));
                    attempts += 1;
                    retries_used += 1;
                    tokio::time::sleep(std::time::Duration::from_millis(wait)).await;
                }
            }
        }
        if page.error.is_some() {
            return (page, Vec::new(), retries_used);
        }
        // SPA/VitePress render links after initial DOM — short settle.
        tokio::time::sleep(std::time::Duration::from_millis(400)).await;
        let links = match browser.eval_session(sid, links_expr).await {
            Ok(v) => {
                let mut hrefs = vec![];
                if let Some(arr) = v.as_array() {
                    for item in arr {
                        if let Some(s) = item.as_str() {
                            hrefs.push(s.to_string());
                        }
                    }
                }
                hrefs
            }
            Err(_) => vec![],
        };
        self.cache_put(url, &page, &links);
        (page, links, retries_used)
    }

    /// One crawl worker: opens its own tab, then loops claiming frontier URLs
    /// and loading them on that tab until the queue drains, max_pages is hit, or
    /// the wall-clock deadline passes. All state is under `shared`'s one mutex,
    /// so budget/deadline/done decisions are race-free.
    async fn spider_worker(
        engine: std::sync::Arc<Self>,
        browser: CdpBackend,
        shared: std::sync::Arc<tokio::sync::Mutex<SpiderShared>>,
        throttle: std::sync::Arc<tokio::sync::Mutex<std::collections::HashMap<String, u64>>>,
        gate: std::sync::Arc<
            tokio::sync::Mutex<std::collections::HashMap<String, tokio::time::Instant>>,
        >,
    ) {
        // Per-origin robots cache — constant for the whole crawl, so grab the
        // handle once instead of locking per link.
        let robots_cache = shared.lock().await.robots_cache.clone();
        // Own tab (multi-target parallel path); closed when this worker exits.
        let (sid, tab_id) = match browser.open_tab("about:blank").await {
            Ok(id) => match browser.tab_session(&id).await {
                Ok(s) => (s, Some(id)),
                Err(_) => {
                    let _ = browser.close_tab(&id).await;
                    return;
                }
            },
            Err(_) => return,
        };

        loop {
            // Claim one frontier URL — budget/deadline/done checked under the
            // lock so concurrent workers can't over-run max_pages or double-crawl.
            let claimed: Option<(String, usize)> = {
                let mut sh = shared.lock().await;
                if let Some(dl) = sh.deadline {
                    if std::time::Instant::now() >= dl {
                        break;
                    }
                }
                if sh.results.len() + sh.inflight >= engine.max_pages {
                    break;
                }
                if sh.queue.is_empty() {
                    if sh.inflight == 0 {
                        break; // nothing left AND nobody mid-fetch → done
                    }
                    None
                } else {
                    // One atomic decision: which URL may start, and bump both the
                    // global and the per-domain in-flight counters while the same
                    // lock is held. A cap checked outside the lock would overshoot.
                    match engine.next_claim_index(
                        &sh.queue,
                        &sh.inflight_domains,
                        engine.concurrency_per_domain,
                    ) {
                        Some(idx) => {
                            let item = sh.queue.remove(idx);
                            if let Some((url, _)) = &item {
                                *sh.inflight_domains.entry(domain_of(url)).or_insert(0) += 1;
                            }
                            sh.inflight += 1;
                            item
                        }
                        None => None, // every queued domain is at its cap — wait
                    }
                }
            };
            let Some((url, depth)) = claimed else {
                tokio::time::sleep(std::time::Duration::from_millis(15)).await;
                continue;
            };

            let domain = domain_of(&url);
            // robots for THIS url's origin (lazily fetched + cached). Claim-time
            // is the only point where the target origin is known, which is what
            // makes a cross-host crawl obey each site's own rules.
            let mut origin_floor_ms = 0u64;
            if engine.respect_robots {
                let rules = engine
                    .robots_for_origin(&origin_of(&url), &robots_cache)
                    .await;
                if !engine.robots_ok(&rules, &url) {
                    let mut sh = shared.lock().await;
                    sh.stats.links_robots += 1;
                    sh.inflight -= 1;
                    if let Some(c) = sh.inflight_domains.get_mut(&domain) {
                        *c = c.saturating_sub(1);
                    }
                    continue;
                }
                // The target host's own Crawl-delay/Request-rate, not the seed's.
                origin_floor_ms = rules.delay_floor_ms();
            }
            // robots `Crawl-delay` / `Request-rate` is a floor under the user's
            // delay and the learned adapter, so an explicitly polite crawl is
            // never sped up past what the origin asked for.
            let polite_ms = shared.lock().await.polite_ms;
            // Polite spacing (parallel): workers coordinate request START times
            // so the site sees ~one request per `delay` (delay_ms floor, or the
            // learned autothrottle delay) instead of N simultaneous requests.
            let delay = if engine.autothrottle {
                let m = throttle.lock().await;
                polite_delay_ms(
                    m.get(&domain)
                        .copied()
                        .unwrap_or(engine.autothrottle_start_delay_ms)
                        .max(engine.delay_ms),
                    polite_ms,
                    origin_floor_ms,
                )
            } else {
                polite_delay_ms(engine.delay_ms, polite_ms, origin_floor_ms)
            };
            if delay > 0 {
                let wake = {
                    let mut g = gate.lock().await;
                    let now = tokio::time::Instant::now();
                    let w = g.get(&domain).map_or(now, |prev| (*prev).max(now));
                    g.insert(domain.clone(), w + std::time::Duration::from_millis(delay));
                    w
                };
                tokio::time::sleep_until(wake).await;
            }

            let start = std::time::Instant::now();
            let (page, links, retries_used) =
                engine.fetch_page_session(&browser, &sid, &url, start).await;
            if engine.autothrottle {
                let blocked = page.error.is_some();
                let mut m = throttle.lock().await;
                engine.throttle_tick(
                    &mut m,
                    &domain,
                    start.elapsed().as_millis() as u64,
                    !blocked,
                );
            }

            let pending_checkpoint = {
                let mut sh = shared.lock().await;
                sh.stats.retries += u64::from(retries_used);
                sh.stats.record_page(&page);
                sh.results.push(SpiderResult {
                    page,
                    depth,
                    links: links.clone(),
                });
                sh.inflight -= 1;
                if let Some(c) = sh.inflight_domains.get_mut(&domain_of(&url)) {
                    *c = c.saturating_sub(1);
                }
                if depth < engine.max_depth {
                    // Consume `links`: the result above already owns its copy.
                    for link in links {
                        sh.stats.links_seen += 1;
                        let link = canonical_url(&link);
                        if sh.visited.contains(&link) {
                            sh.stats.links_duplicate += 1;
                            continue;
                        }
                        if !engine.domain_ok(&link, &sh.seed_host) {
                            sh.stats.links_offsite += 1;
                            continue;
                        }
                        if !engine.url_ok(&link) {
                            sh.stats.links_filtered += 1;
                            continue;
                        }
                        // robots is enforced at claim time against the target
                        // URL's own origin, so a cross-host link is not judged by
                        // the seed's policy.
                        sh.visited.insert(link.clone());
                        engine.push_link(&mut sh.queue, link, depth + 1);
                    }
                }
                if engine.crawldir.is_some() && sh.results.len() >= sh.next_checkpoint {
                    sh.next_checkpoint = sh.results.len() + engine.checkpoint_every;
                    engine.checkpoint_json(&sh.queue, &sh.visited, &sh.results)
                } else {
                    None
                }
            };
            if let Some(json) = pending_checkpoint {
                // Lock released above. The write blocks, so keep it off the
                // executor as well — otherwise one disk hiccup parks a worker.
                let e = engine.clone();
                let _ = tokio::task::spawn_blocking(move || e.write_checkpoint(&json)).await;
            }
        }

        if let Some(id) = tab_id {
            let _ = browser.close_tab(&id).await;
        }
    }

    /// BestFirst relevance score: count keyword hits (case-insensitive) in the URL.
    fn score(&self, url: &str) -> i64 {
        if self.keywords.is_empty() {
            return 0;
        }
        let u = url.to_lowercase();
        self.keywords
            .iter()
            .filter(|k| u.contains(&k.to_lowercase()))
            .count() as i64
    }

    /// Enqueue a link. BestFirst keeps the frontier sorted by descending score
    /// (max at front via insertion); BFS/DFS append (front/back pop below).
    /// ponytail: O(n) insertion into a modest frontier, not a BinaryHeap.
    fn push_link(
        &self,
        q: &mut std::collections::VecDeque<(String, usize)>,
        link: String,
        depth: usize,
    ) {
        match self.strategy {
            CrawlStrategy::BestFirst => {
                let s = self.score(&link);
                let pos = q
                    .iter()
                    .position(|(u, _)| self.score(u) < s)
                    .unwrap_or(q.len());
                q.insert(pos, (link, depth));
            }
            _ => q.push_back((link, depth)),
        }
    }

    fn pop(&self, q: &mut std::collections::VecDeque<(String, usize)>) -> Option<(String, usize)> {
        match self.strategy {
            // BestFirst keeps max-score at front
            CrawlStrategy::Bfs | CrawlStrategy::BestFirst => q.pop_front(),
            CrawlStrategy::Dfs => q.pop_back(),
        }
    }

    /// Claim the next frontier item that is allowed to start under the
    /// per-domain concurrency cap, without disturbing the crawl order for the
    /// domains that are free. `limit == 0` means "no cap" and is exactly `pop`.
    ///
    /// Returns the queue INDEX (not the item) so the caller can remove it while
    /// holding the same lock that owns the in-flight counter — the two updates
    /// are one atomic decision, which is what keeps the cap from overshooting.
    fn next_claim_index(
        &self,
        q: &std::collections::VecDeque<(String, usize)>,
        inflight_domains: &std::collections::HashMap<String, usize>,
        limit: usize,
    ) -> Option<usize> {
        if limit == 0 {
            if q.is_empty() {
                return None;
            }
            return Some(match self.strategy {
                CrawlStrategy::Dfs => q.len() - 1,
                CrawlStrategy::Bfs | CrawlStrategy::BestFirst => 0,
            });
        }
        let allowed = |idx: usize| {
            q.get(idx).is_some_and(|(url, _)| {
                let d = domain_of(url);
                inflight_domains.get(&d).copied().unwrap_or(0) < limit
            })
        };
        match self.strategy {
            // DFS consumes the back, so scan from the back to keep its order.
            CrawlStrategy::Dfs => (0..q.len()).rev().find(|i| allowed(*i)),
            CrawlStrategy::Bfs | CrawlStrategy::BestFirst => (0..q.len()).find(|i| allowed(*i)),
        }
    }
}

#[cfg(test)]
mod spider_checkpoint_tests {
    // ponytail: the frontier key only has to collapse what the server treats as
    // the same page; over-normalizing would silently drop real pages.
    #[test]
    fn canonical_url_collapses_fragment_and_param_order() {
        assert_eq!(
            super::canonical_url("https://a.test/p?b=2&a=1#top"),
            "https://a.test/p?a=1&b=2"
        );
        assert_eq!(super::canonical_url("https://a.test/p"), "https://a.test/p");
        assert_ne!(
            super::canonical_url("https://a.test/p?a=1"),
            super::canonical_url("https://a.test/p?a=2")
        );
        // A trailing slash is a different request; leave it alone.
        assert_ne!(
            super::canonical_url("https://a.test/p"),
            super::canonical_url("https://a.test/p/")
        );
        // A hash route is a page; an anchor is not.
        assert_eq!(
            super::canonical_url("https://a.test/app#/page/2"),
            "https://a.test/app#/page/2"
        );
        assert_eq!(
            super::canonical_url("https://a.test/p#section"),
            "https://a.test/p"
        );
    }

    // ponytail: one check that checkpoint save/load round-trips queue + seen +
    // results (crash-resume is the whole point of crawldir — a resume must get
    // the already-fetched pages back and never re-fetch them).
    #[test]
    fn checkpoint_round_trip_preserves_results() {
        let dir = std::env::temp_dir().join(format!("webrain_cp_test_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let s =
            super::SpiderEngine::new(2, 10).with_checkpoint(dir.to_string_lossy().into_owned(), 2);
        let mut q = std::collections::VecDeque::new();
        q.push_back(("https://a.com/2".to_string(), 1));
        let mut seen = std::collections::HashSet::new();
        seen.insert("https://a.com/1".to_string());
        let res = vec![super::SpiderResult {
            page: crate::browser::PageResult {
                url: "https://a.com/1".to_string(),
                title: Some("t".to_string()),
                content: Some("body".to_string()),
                error: None,
                duration_ms: 1,
            },
            depth: 0,
            links: vec!["https://a.com/2".to_string()],
        }];
        s.save_checkpoint(&q, &seen, &res);
        let (q2, seen2, res2) = s.load_checkpoint();
        assert_eq!(q2.len(), 1);
        assert_eq!(q2[0].0, "https://a.com/2");
        assert_eq!(q2[0].1, 1);
        assert!(seen2.contains("https://a.com/1"));
        assert_eq!(res2.len(), 1);
        assert_eq!(res2[0].page.url, "https://a.com/1");
        assert_eq!(res2[0].links[0], "https://a.com/2");
        let _ = std::fs::remove_dir_all(&dir);
    }
}

// ── Batch operations (multi-tab, enabled by CdpBackend) ──────────────────────
// ponytail: one tab per URL, sequential — the single browser WebSocket serializes
// commands anyway; parallel throughput needs N browser processes (later).

/// Build in-page JS for CSS/XPath-schema extraction (crawl4ai JsonCssExtractionStrategy
/// surface, zero-LLM). Field types: text|attr|html|xpath|regex|nested|nested_list|list.
/// `base_fields` extracts attributes from the container element (e.g. href from <a>).
/// `source` on a field targets the next sibling element (`+ tr`) instead of the container.
/// ponytail: all JS stays in-page via evaluate(), zero deps, zero serialisation overhead.
/// Escape a value for a single-quoted JS string literal. A CSS selector such as
/// `.md\:flex` already carries a backslash; without this the JS string eats it
/// and `querySelectorAll` throws. The field builders had the right escape; the
/// base/adaptive builders only escaped the quote.
fn js_str_escape(s: &str) -> String {
    s.replace('\\', "\\\\").replace('\'', "\\'")
}

/// CSS-escape one class name for use in a selector. Tailwind classes
/// (`md:flex`, `w-1/2`, `hover:bg-[red]`) are not valid identifiers as written,
/// so `div.md:flex` is a parse error that returns 0 rows.
fn css_escape_ident(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for (i, c) in s.chars().enumerate() {
        let alnum = c.is_ascii_alphanumeric() && !(i == 0 && c.is_ascii_digit());
        if alnum || c == '-' || c == '_' {
            out.push(c);
        } else {
            out.push('\\');
            out.push(c);
        }
    }
    out
}

fn build_field_js(base_fields: &[Value], fields: &[Value]) -> String {
    fn esc(s: &str) -> String {
        js_str_escape(s)
    }
    fn js_name(f: &Value, i: usize) -> String {
        f.get("name")
            .and_then(|v| v.as_str())
            .filter(|n| !n.is_empty())
            .map(|n| serde_json::to_string(n).unwrap_or_default())
            .unwrap_or_else(|| format!("\"field{i}\""))
    }

    let mut field_js = String::new();

    // baseFields: attributes pulled from the container element (e.g. href from <a>)
    for (i, f) in base_fields.iter().enumerate() {
        let n = js_name(f, i);
        let attr = f
            .get("attribute")
            .and_then(|v| v.as_str())
            .unwrap_or("href");
        field_js.push_str(&format!(
            "{n}: (el.getAttribute('{}') ?? null), ",
            attr.replace('\'', "\\'")
        ));
    }

    for (i, f) in fields.iter().enumerate() {
        let n = js_name(f, i + base_fields.len());
        let sel = f.get("selector").and_then(|v| v.as_str()).unwrap_or("");
        let ftype = f.get("type").and_then(|v| v.as_str()).unwrap_or("text");
        let attr = f.get("attr").and_then(|v| v.as_str()).unwrap_or("");
        let re = f.get("pattern").and_then(|v| v.as_str()).unwrap_or("");
        let src = f.get("source").and_then(|v| v.as_str()).unwrap_or("");

        // Target element: el.querySelector(sel), or nextElementSibling when source set
        let tgt = if !src.is_empty() {
            if sel.is_empty() {
                "el.nextElementSibling".to_string()
            } else {
                format!(
                    "(el.nextElementSibling?.querySelector('{}') ?? null)",
                    esc(sel)
                )
            }
        } else if sel.is_empty() {
            "el".to_string()
        } else {
            format!("el.querySelector('{}')", esc(sel))
        };

        let val = match ftype {
            "attr" => format!(
                "({tgt}?.getAttribute('{}') ?? null)",
                attr.replace('\'', "\\'")
            ),
            "html" => format!("({tgt}?.innerHTML ?? null)"),
            "xpath" => format!(
                "(function(){{const r=document.evaluate('{}',el,null,XPathResult.FIRST_ORDERED_NODE_TYPE,null).singleNodeValue;return r?.textContent?.trim()??null;}})()",
                esc(sel)
            ),
            "regex" => {
                let re_escaped = re.replace('\\', "\\\\").replace('\'', "\\'");
                format!(
                    "(function(){{const t={tgt}?.textContent;if(!t)return null;const m=new RegExp('{}','i').exec(t);return m?(m[1]||m[0]).trim():null;}})()",
                    re_escaped
                )
            }
            "nested" => {
                let nf = f
                    .get("fields")
                    .and_then(|v| v.as_array())
                    .cloned()
                    .unwrap_or_default();
                let mut inner = String::new();
                for (j, nff) in nf.iter().enumerate() {
                    let nj = js_name(nff, j);
                    let ns = nff.get("selector").and_then(|v| v.as_str()).unwrap_or("");
                    let nt = nff.get("type").and_then(|v| v.as_str()).unwrap_or("text");
                    let na = nff.get("attr").and_then(|v| v.as_str()).unwrap_or("");
                    let nv = match nt {
                        "attr" => format!(
                            "(c.querySelector('{}')?.getAttribute('{}')??null)",
                            esc(ns),
                            na.replace('\'', "\\'")
                        ),
                        "html" => format!("(c.querySelector('{}')?.innerHTML??null)", esc(ns)),
                        _ => format!(
                            "(c.querySelector('{}')?.textContent?.trim()??null)",
                            esc(ns)
                        ),
                    };
                    inner.push_str(&format!("{nj}: {nv}, "));
                }
                format!("(function(){{const c={tgt}; if(!c)return null; return {{ {inner} }};}})()")
            }
            "nested_list" => {
                let nf = f
                    .get("fields")
                    .and_then(|v| v.as_array())
                    .cloned()
                    .unwrap_or_default();
                let mut inner = String::new();
                for (j, nff) in nf.iter().enumerate() {
                    let nj = js_name(nff, j);
                    let ns = nff.get("selector").and_then(|v| v.as_str()).unwrap_or("");
                    let nt = nff.get("type").and_then(|v| v.as_str()).unwrap_or("text");
                    let na = nff.get("attr").and_then(|v| v.as_str()).unwrap_or("");
                    let nv = match nt {
                        "attr" => format!(
                            "(c.querySelector('{}')?.getAttribute('{}')??null)",
                            esc(ns),
                            na.replace('\'', "\\'")
                        ),
                        "html" => format!("(c.querySelector('{}')?.innerHTML??null)", esc(ns)),
                        _ => format!(
                            "(c.querySelector('{}')?.textContent?.trim()??null)",
                            esc(ns)
                        ),
                    };
                    inner.push_str(&format!("{nj}: {nv}, "));
                }
                format!(
                    "Array.from(el.querySelectorAll('{}')).map(c=>({{ {} }}))",
                    esc(sel),
                    inner
                )
            }
            "list" => format!(
                "Array.from(el.querySelectorAll('{}')).map(c=>c.textContent?.trim()??null)",
                esc(sel)
            ),
            _ => format!("({tgt}?.textContent?.trim() ?? null)"),
        };
        field_js.push_str(&format!("{n}: {val}, "));
    }
    field_js
}

/// Exact CSS extraction: `JSON.stringify(Array.from(document.querySelectorAll(base)).map(extract))`.
pub fn build_extract_js(base_selector: &str, base_fields: &[Value], fields: &[Value]) -> String {
    let field_js = build_field_js(base_fields, fields);
    let base = js_str_escape(base_selector);
    format!(
        "JSON.stringify(Array.from(document.querySelectorAll('{base}')).map(el => ({{ {field_js} }})))"
    )
}

/// Browserless counterpart to `build_extract_js`: the same schema, applied to
/// fetched HTML instead of a live page.
///
/// The field vocabulary is `build_field_js`'s on purpose — `text` (default),
/// `attr`, `html`, `list`, `nested_list`, each scoped to the current
/// `base_selector` match — so ONE schema means the same thing on the HTTP path
/// as on the browser path. A type this cannot express (e.g. an xpath field)
/// yields null rather than a plausible wrong value, which is what makes a
/// half-supported schema visible instead of silent.
///
/// This is what lets the shared pool serve structured extraction at all: no
/// browser, no "current page", so nothing to attribute to another tenant.
pub fn extract_fields(html: &str, base_selector: &str, fields: &[Value]) -> Vec<Value> {
    let doc = scraper::Html::parse_document(html);
    let base = match scraper::Selector::parse(base_selector) {
        Ok(s) => s,
        Err(_) => return Vec::new(),
    };
    let mut out = Vec::new();
    for el in doc.select(&base) {
        out.push(Value::Object(field_map(&el, fields)));
    }
    out
}

/// One base element's fields, keyed by the schema's own `name`.
fn field_map(el: &scraper::ElementRef<'_>, fields: &[Value]) -> serde_json::Map<String, Value> {
    let mut row = serde_json::Map::new();
    for (i, f) in fields.iter().enumerate() {
        let name = match f.get("name").and_then(|v| v.as_str()) {
            Some(n) => n.to_string(),
            None => format!("field{i}"),
        };
        row.insert(name, field_value(el, f));
    }
    row
}

/// One field's value, with `build_field_js`'s per-type semantics.
fn field_value(el: &scraper::ElementRef<'_>, f: &Value) -> Value {
    let sel = f.get("selector").and_then(|v| v.as_str()).unwrap_or("");
    let kind = f.get("type").and_then(|v| v.as_str()).unwrap_or("text");
    let attr = f.get("attr").and_then(|v| v.as_str()).unwrap_or("");
    let parsed = scraper::Selector::parse(sel).ok();

    if kind == "list" {
        let mut items = Vec::new();
        if let Some(s) = &parsed {
            for c in el.select(s) {
                items.push(Value::String(elem_text(&c)));
            }
        }
        return Value::Array(items);
    }

    if kind == "nested_list" {
        let inner = f
            .get("fields")
            .and_then(|v| v.as_array())
            .cloned()
            .unwrap_or_default();
        let mut items = Vec::new();
        if let Some(s) = &parsed {
            for c in el.select(s) {
                items.push(Value::Object(field_map(&c, &inner)));
            }
        }
        return Value::Array(items);
    }

    let first = match &parsed {
        Some(s) => el.select(s).next(),
        None => None,
    };
    match first {
        None => Value::Null,
        Some(e) => match kind {
            "attr" => e
                .value()
                .attr(attr)
                .map(|v| Value::String(v.to_string()))
                .unwrap_or(Value::Null),
            "html" => Value::String(e.inner_html()),
            _ => Value::String(elem_text(&e)),
        },
    }
}

/// An element's text, matching `build_field_js`'s `.textContent?.trim()??null`.
fn elem_text(e: &scraper::ElementRef<'_>) -> String {
    e.text().collect::<String>().trim().to_string()
}

#[cfg(test)]
mod extract_fields_tests {
    use super::*;

    /// The whole point is that a schema means the SAME thing on the HTTP path as
    /// on the browser path, so this pins each field kind against static HTML.
    #[test]
    fn each_field_kind_is_extracted_from_static_html() {
        let html = r#"<ul>
            <li class="item"><h2>One</h2><a href="/a">link a</a></li>
            <li class="item"><h2>Two</h2><a href="/b">link b</a></li>
        </ul>"#;
        let fields = json!([
            {"name": "title", "selector": "h2"},
            {"name": "href", "selector": "a", "type": "attr", "attr": "href"},
            {"name": "raw", "selector": "h2", "type": "html"},
            {"name": "links", "selector": "a", "type": "list"}
        ]);
        let rows = extract_fields(html, ".item", fields.as_array().unwrap());

        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0]["title"], json!("One"));
        assert_eq!(rows[0]["href"], json!("/a"));
        assert_eq!(rows[0]["raw"], json!("One"));
        assert_eq!(rows[0]["links"], json!(["link a"]));
        assert_eq!(rows[1]["title"], json!("Two"));
    }

    /// A schema whose selector matches nothing is a caller mistake, and an empty
    /// list is the honest answer -- not a panic and not a fabricated row.
    #[test]
    fn a_selector_that_matches_nothing_yields_no_rows() {
        assert!(extract_fields("<p>x</p>", ".absent", &[]).is_empty());
    }

    /// A malformed selector is also caller input. It must degrade to no rows
    /// rather than unwinding the whole scrape.
    #[test]
    fn a_malformed_selector_yields_no_rows_not_a_panic() {
        assert!(extract_fields("<p>x</p>", ">>bad", &[]).is_empty());
    }
}

#[cfg(test)]
mod batch_scrape_tests {
    use super::*;

    /// One row per URL, an error on each, never a panic. A browserless batch has no
    /// tab budget to blame, so a bad URL can only be that row's problem — and a
    /// silent empty row is the failure mode this op exists to avoid.
    #[tokio::test]
    async fn every_bad_url_is_its_own_error_row() {
        let urls = vec![
            "http://127.0.0.1:1/nothing".to_string(),
            "http://127.0.0.1:1/other".to_string(),
        ];
        let rows = batch_scrape(&urls, "div", &[], 2, None, false).await;
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].url, urls[0]);
        assert_eq!(rows[1].url, urls[1]);
        assert!(rows.iter().all(|r| r.error.is_some()), "{rows:?}");
        assert!(rows.iter().all(|r| r.data.is_none()), "{rows:?}");
    }

    /// `if_changed` monitoring on a browserless batch: the second pass over the
    /// same list comes back as one flag per row, with no extraction and no body.
    #[tokio::test]
    async fn batch_scrape_if_changed_flags_unchanged_rows() {
        use std::io::{Read as _, Write as _};

        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let server = std::thread::spawn(move || {
            for _ in 0..2 {
                let Ok((mut s, _)) = listener.accept() else {
                    return;
                };
                let mut buf = [0u8; 4096];
                let _ = s.read(&mut buf);
                let body =
                    "<html><head><title>t</title></head><body><div>alpha</div></body></html>";
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = s.write_all(resp.as_bytes());
            }
        });
        let url = format!("http://{addr}/page");
        let urls = vec![url];
        let first = batch_scrape(&urls, "div", &[], 1, None, true).await;
        assert!(first[0].error.is_none(), "{first:?}");
        assert_eq!(
            first[0].data.as_ref().unwrap()["changed"],
            true,
            "{first:?}"
        );
        let second = batch_scrape(&urls, "div", &[], 1, None, true).await;
        assert!(second[0].error.is_none(), "{second:?}");
        assert_eq!(
            second[0].data.as_ref().unwrap(),
            &json!({"changed": false}),
            "an unchanged row carries no payload: {second:?}"
        );
        assert!(second[0].text.is_empty(), "{second:?}");
        let _ = server.join();
    }

    /// `op=read` is the same promise in markdown form: one row per URL, the failure
    /// attached to the row it belongs to, and the payload in `data` (not duplicated
    /// into `text`).
    #[tokio::test]
    async fn read_reports_a_dead_host_as_its_own_row() {
        let urls = vec!["http://127.0.0.1:1/nothing".to_string()];
        let rows = batch_read(&urls, 1, None, "", 0, &crate::read::ReadOpts::default()).await;
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].url, urls[0]);
        assert!(rows[0].error.is_some(), "{rows:?}");
        assert!(rows[0].text.is_empty(), "{rows:?}");
    }
}

/// Adaptive extraction (`adaptive=True`): try the exact base selector, and if it
/// matches nothing (site redesigned/class renamed), relocate to elements that still contain >= 2 of
/// the field selectors, keeping only the deepest (row-level) candidates.
/// ponytail: zero-LLM structural re-anchoring in-page; opt-in via `adaptive: true` on extract_json.
pub fn build_adaptive_extract_js(
    base_selector: &str,
    base_fields: &[Value],
    fields: &[Value],
) -> String {
    let field_js = build_field_js(base_fields, fields);
    let base = js_str_escape(base_selector);
    let sels: Vec<String> = fields
        .iter()
        .filter_map(|f| f.get("selector").and_then(|v| v.as_str()))
        .filter(|s| !s.is_empty())
        .map(js_str_escape)
        .collect();
    let sel_js = sels
        .iter()
        .map(|s| format!("'{s}'"))
        .collect::<Vec<_>>()
        .join(", ");
    format!(
        r#"(() => {{
  const FIELD_SELS = [{sel_js}];
  const extract = (el) => ({{ {field_js} }});
  const exact = Array.from(document.querySelectorAll('{base}')).map(extract);
  if (exact.length) return JSON.stringify(exact);
  if (!FIELD_SELS.length) return JSON.stringify([]);
  // Relocate: find elements that contain >= 2 field selectors, keep the deepest ones.
  const cands = [];
  for (const el of document.querySelectorAll('div, li, article, section, tr, td')) {{
    let hits = 0;
    for (const s of FIELD_SELS) {{ if (el.querySelector(s) && ++hits >= 2) break; }}
    if (hits >= 2) cands.push(el);
  }}
  const minimal = [];
  outer: for (const c of cands) {{
    for (const d of cands) {{ if (d !== c && c.contains(d)) continue outer; }}
    minimal.push(c);
  }}
  return JSON.stringify(minimal.map(extract));
}})()"#
    )
}

/// Built-in regex patterns (crawl4ai RegexExtractionStrategy, 22 patterns, zero-LLM).
/// ponytail: one-liner per pattern; add more on demand.
pub fn regex_patterns() -> Vec<(&'static str, &'static str)> {
    vec![
        ("email", r"[A-Za-z0-9._%+-]+@[A-Za-z0-9.-]+\.[A-Za-z]{2,}"),
        ("url", r#"https?://[^\s"'<>]+"#),
        (
            "phone",
            r"(?:\+?\d{1,3}[-. ]?)?\(?\d{3}\)?[-. ]?\d{3}[-. ]?\d{4}",
        ),
        (
            "price",
            r"(?:[$£€]\s?\d{1,3}(?:,\d{3})*(?:\.\d{2})?|\d+(?:\.\d{2})?\s?(?:USD|EUR|GBP))",
        ),
        (
            "date",
            r"\b\d{4}[-/]\d{1,2}[-/]\d{1,2}\b|\b\d{1,2}[-/]\d{1,2}[-/]\d{2,4}\b",
        ),
        ("time", r"\b\d{1,2}:\d{2}(?::\d{2})?\s?(?:AM|PM)?\b"),
        ("ip", r"\b(?:\d{1,3}\.){3}\d{1,3}\b"),
        (
            "uuid",
            r"\b[0-9a-fA-F]{8}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{12}\b",
        ),
        (
            "currency",
            r"(?:[$£€]\s?\d{1,3}(?:,\d{3})*(?:\.\d{2})?|\d+(?:\.\d{2})?\s?(?:USD|EUR|GBP))",
        ),
        ("percentage", r"\b\d+(?:\.\d+)?\s?%\b"),
        ("number", r"\b\d+(?:\.\d+)?\b"),
        ("date_iso", r"\b\d{4}-\d{2}-\d{2}\b"),
        ("date_us", r"\b\d{1,2}/\d{1,2}/\d{2,4}\b"),
        ("time24h", r"\b[012]\d:[0-5]\d(?::[0-5]\d)?\b"),
        (
            "ipv6",
            r"\b(?:[0-9a-fA-F]{1,4}:){7}[0-9a-fA-F]{1,4}\b|\b::1\b",
        ),
        ("hex_color", r"#(?:[0-9a-fA-F]{3}){1,2}\b"),
        ("postal_us", r"\b\d{5}(?:-\d{4})?\b"),
        ("postal_uk", r"\b[A-Z]{1,2}\d[A-Z\d]?\s?\d[A-Z]{2}\b"),
        ("credit_card", r"\b(?:\d[ -]?){13,19}\b"),
        ("iban", r"\b[A-Z]{2}\d{2}[A-Z0-9]{4,30}\b"),
        ("mac_addr", r"\b(?:[0-9A-Fa-f]{2}[:-]){5}[0-9A-Fa-f]{2}\b"),
        ("twitter_handle", r"@[A-Za-z0-9_]{1,15}\b"),
        ("hashtag", r"#[A-Za-z0-9_]{1,280}\b"),
    ]
}

/// Build in-page JS for regex extraction. Custom `[{label, re}]` overrides or adds
/// builtins. Scans `document.documentElement.outerHTML` so hrefs/mailto are caught.
/// ponytail: native RegExp in-page, zero new deps, capped 200 matches/pattern.
pub fn build_regex_js(custom: &[Value]) -> String {
    let mut patterns: Vec<(&str, &str)> = regex_patterns();
    for c in custom {
        let l = c.get("label").and_then(|v| v.as_str());
        let re = c.get("re").and_then(|v| v.as_str());
        if let (Some(l), Some(re)) = (l, re) {
            patterns.retain(|(l0, _)| *l0 != l);
            patterns.push((l, re));
        }
    }
    let arr: Vec<String> = patterns
        .iter()
        .map(|(l, re)| {
            format!(
                "{{\"label\":{},\"re\":{}}}",
                serde_json::to_string(l).unwrap_or_default(),
                serde_json::to_string(re).unwrap_or_default()
            )
        })
        .collect();
    format!(
        "(() => {{ const P=[{}]; const src=document.documentElement.outerHTML; \
         const out={{}}; for (const p of P) {{ const re=new RegExp(p.re,'gi'); \
         const seen=new Set(); let m,arr=[]; while ((m=re.exec(src))!==null) {{ \
         const v=(m[0]||'').trim(); if (v && !seen.has(v)) {{ seen.add(v); arr.push(v); }} \
         if (m[0].length===0) re.lastIndex++; }} out[p.label]=arr.slice(0,200); }} \
         return JSON.stringify(out); }})()",
        arr.join(",")
    )
}

/// Run regex extraction over the current page (zero-LLM, in-page). Returns the
/// JSON object `{label: [matches]}`.
pub async fn regex_extract(
    browser: &impl BrowserBackend,
    custom: &[Value],
) -> anyhow::Result<Value> {
    let js = build_regex_js(custom);
    let v = browser.evaluate(&js).await?;
    Ok(v.as_str()
        .and_then(|s| serde_json::from_str::<Value>(s).ok())
        .unwrap_or(Value::Null))
}

/// One row of a batch result. Fields are reused per op:
/// fetch → title/text; extract → data = parsed JSON array (text empty — data
/// carries the payload, don't duplicate it); interact → data (schema) or text
/// (raw innerText); screenshot → title = saved file path.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct BatchResult {
    pub url: String,
    pub title: String,
    pub text: String,
    /// Parsed payload for extract/interact (JSON array); null for fetch/screenshot.
    /// ponytail: mirrors webrain_extract_json's `data` so the LLM reads one shape.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub data: Option<Value>,
    pub error: Option<String>,
    /// Wall-clock ms spent on this URL (tab open → result). Lets the LLM see
    /// which URL was slow, and feeds the batch `stats` block.
    #[serde(skip_serializing_if = "is_zero")]
    pub ms: u64,
    /// Retry attempts spent on this URL (0 when it succeeded first try). Lets a
    /// caller tell "succeeded immediately" from "succeeded after recovering".
    #[serde(skip_serializing_if = "is_zero_u32")]
    pub retries: u32,
}

fn is_zero(v: &u64) -> bool {
    *v == 0
}

fn is_zero_u32(v: &u32) -> bool {
    *v == 0
}

fn batch_err(url: &str, e: anyhow::Error) -> BatchResult {
    BatchResult {
        url: url.to_string(),
        title: String::new(),
        text: String::new(),
        data: None,
        error: Some(e.to_string()),
        ms: 0,
        retries: 0,
    }
}

/// A failure that kills the whole batch, as one row per URL. A single row for
/// three URLs reads as "one URL was batched" — the caller cannot tell it lost two.
fn batch_all_err(urls: &[String], msg: &str) -> Vec<BatchResult> {
    urls.iter()
        .map(|u| batch_err(u, anyhow::anyhow!("{msg}")))
        .collect()
}

/// Run one URL on a given (already-open) tab: navigate its session, run
/// `per_url`, return the BatchResult with wall-clock ms. Shared by the parallel
/// path (each URL's own tab) and the single-target sequential fallback (one
/// tab reused for every URL — navigate_session re-navigates it each time).
async fn run_on_tab<F, Fut>(
    browser: &CdpBackend,
    id: String,
    url: String,
    opts: crate::backends::cdp::NavOpts,
    per_url: F,
) -> BatchResult
where
    F: Fn(CdpBackend, String, String) -> Fut + Clone + Sync + Send + 'static,
    Fut: std::future::Future<Output = anyhow::Result<(String, String, Option<Value>)>>
        + Send
        + 'static,
{
    let t0 = std::time::Instant::now();
    // `retry` is the number of EXTRA attempts the caller allows; the tool path
    // caps it at 3 so a bad URL cannot pin a tab for minutes.
    let extra = opts.retry.min(3);
    let mut used = 0u32;
    let mut last: Option<anyhow::Error> = None;
    for attempt in 0..=extra {
        if attempt > 0 {
            // Same tab, same session: a retry is a re-navigation, not a new tab,
            // so the batch keeps its tab and the retried URL inherits the same
            // cookie jar. A short pause keeps a throttling origin from seeing an
            // instant hammer.
            tokio::time::sleep(std::time::Duration::from_millis(250)).await;
        }
        let res = async {
            let sid = browser.tab_session(&id).await?;
            browser.navigate_session_opts(&sid, &url, &opts).await?;
            let (mut title, text, data) =
                per_url(browser.clone(), sid.clone(), url.clone()).await?;
            if title.is_empty() {
                // Only fetch fills `title` itself; extract/eval/markdown/interact left it
                // empty, so a row could not say WHICH document it read — and a challenge or
                // consent title is the cheapest "you are not on the page you asked for"
                // signal a batch row can carry (AGENTS.md rule 4).
                title = browser
                    .eval_session(&sid, "document.title")
                    .await
                    .ok()
                    .and_then(|v| v.as_str().map(str::to_string))
                    .unwrap_or_default();
            }
            // A gated page is not a row (AGENTS.md rule 4). The crawl path already
            // fails its attempt on a challenge; the batch path used to hand the
            // interstitial back as `error: null` content, which is the worst shape —
            // the text reads like a page and every downstream consumer trusts it.
            //
            // Strong markers only: this verdict fails a whole ROW, so a docs page
            // that quotes "403 Forbidden / access denied" must still scrape. Bailing
            // (rather than returning a row) routes it through `retry`/`retry_on`, so
            // a transient interstitial can clear on a warm re-navigation and
            // `retry_on: "timeout"` still will not re-run a hard challenge.
            if let Some(kind) = crate::browser::detect_antibot_strong(&title, &text) {
                anyhow::bail!("challenge: {kind}");
            }
            Ok::<_, anyhow::Error>(BatchResult {
                url: url.clone(),
                title,
                text,
                data,
                error: None,
                ms: 0,
                retries: 0,
            })
        }
        .await;
        match res {
            Ok(mut r) => {
                r.ms = t0.elapsed().as_millis() as u64;
                r.retries = used;
                return r;
            }
            Err(e) => {
                let retryable = opts.retry_on.matches(&e.to_string());
                last = Some(e);
                if attempt < extra && retryable {
                    used += 1;
                    continue;
                }
                break;
            }
        }
    }
    let mut r = batch_err(
        &url,
        last.unwrap_or_else(|| anyhow::anyhow!("batch attempt failed")),
    );
    r.ms = t0.elapsed().as_millis() as u64;
    r.retries = used;
    r
}

/// How often a running batch hit the memory pressure valve. Monotonic, never
/// reset: the caller reports the DELTA across its own call, so two batches on
/// two backends can trip in the same call without one clearing the other's flag.
pub static THROTTLE_EVENTS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// How often a batch worker deliberately paused because `autothrottle` saw
/// failures. Monotonic like `THROTTLE_EVENTS`; the caller reports the delta so a
/// slow-but-successful batch is distinguishable from a throttled one.
pub static AUTOTHROTTLE_EVENTS: std::sync::atomic::AtomicUsize =
    std::sync::atomic::AtomicUsize::new(0);

/// Pacing shared by the pool and serial paths: a fixed `delay_ms` before every
/// URL, plus the currently accumulated adaptive backoff from `batch_after_row`.
async fn batch_pace(opts: &crate::backends::cdp::NavOpts, backoff: &mut u64) {
    let wait = opts.delay_ms.saturating_add(*backoff);
    if wait > 0 {
        tokio::time::sleep(std::time::Duration::from_millis(wait)).await;
    }
}

/// Update the adaptive pause after a row: on failure grow 200 ms → … →
/// `autothrottle_max_ms`; on success decay by half. Only active when the caller
/// asked for `autothrottle`.
async fn batch_after_row(opts: &crate::backends::cdp::NavOpts, backoff: &mut u64, failed: bool) {
    if !opts.autothrottle {
        return;
    }
    if failed {
        *backoff = if *backoff == 0 {
            200
        } else {
            (*backoff * 2).min(opts.autothrottle_max_ms.max(200))
        };
        AUTOTHROTTLE_EVENTS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    } else {
        *backoff /= 2;
    }
    // The pause is taken by the next `batch_pace`, so the caller controls the
    // loop and one failed row never sleeps while holding a tab against the queue.
}

/// Shared batch skeleton. Multi-target browsers (obscura/Chrome/Lightpanda
/// 1.0.7+) load N tabs IN PARALLEL (crawl4ai MemoryAdaptiveDispatcher /
/// arun_many): a fixed pool of `concurrency` workers each holds ONE tab and
/// drains a shared queue, so live documents stay at N whatever the URL count;
/// `open_tab` is what actually refuses past the memory-derived tab budget.
/// Legacy Lightpanda builds hold one browser context and `Target.createTarget`
/// errors `TargetAlreadyLoaded` once one exists (src/cdp/domains/target.zig);
/// batch probes tab capability and falls back to running every URL SEQUENTIALLY
/// on one reused tab for those builds.
/// ponytail: one WS serializes the command layer; parallel page loads overlap
/// on multi-target engines, single-target just accepts the serialization.
async fn batch_map<F, Fut>(
    browser: &CdpBackend,
    urls: &[String],
    concurrency: usize,
    opts: &crate::backends::cdp::NavOpts,
    per_url: F,
) -> Vec<BatchResult>
where
    F: Fn(CdpBackend, String, String) -> Fut + Clone + Sync + Send + 'static,
    Fut: std::future::Future<Output = anyhow::Result<(String, String, Option<Value>)>>
        + Send
        + 'static,
{
    // Empty input: every public batch entry point indexes urls[0] on the probe
    // failure path — bail before any indexing instead of panicking.
    if urls.is_empty() {
        return Vec::new();
    }
    // Admission: below one tab's cost the batch would start and die halfway,
    // and the caller could not tell OOM from a broken site. Refuse once with a
    // reason. `WEBRAIN_MAX_TABS` wins over this probe — a caller who pinned a
    // number already decided what the box can take.
    if std::env::var("WEBRAIN_MAX_TABS").is_err() {
        let avail = crate::backends::cdp::memory_available_mb();
        let total = crate::backends::cdp::memory_total_mb();
        if avail > 0 && total > 0 && avail < crate::backends::cdp::PER_TAB_MB {
            return batch_all_err(
                urls,
                &format!(
                    "refusing to start: {avail} MB free of {total} MB, one tab needs \
                     ~{} MB — close a browser or raise WEBRAIN_MAX_TABS",
                    crate::backends::cdp::PER_TAB_MB
                ),
            );
        }
    }
    // Capability probe (raw CDP — sees the real single-target behavior even
    // when a target already exists): lightpanda errors TargetAlreadyLoaded on
    // any 2nd createTarget → sequential reuse; obscura/Chrome → parallel.
    let single = match browser.single_target_probe().await {
        Ok(s) => s,
        Err(e) => return batch_all_err(urls, &e.to_string()),
    };

    if single {
        return batch_serial(browser, urls, opts, per_url).await;
    }

    // Multi-target: a FIXED pool of `concurrency` tabs, each draining a shared
    // queue — the same shape as SpiderEngine's worker (one tab per worker,
    // closed when the queue drains). The old path opened a target per URL, so a
    // 100-URL batch paid 100 attaches + a fresh tab at peak. The pool holds live
    // documents at N regardless of URL count.
    // ponytail: a worker's tab keeps state across ITS queue (cookies,
    // localStorage, history). Same-origin only, and the browser profile is
    // shared anyway — switch to a tab per URL if cross-URL isolation is ever
    // required.
    let workers = concurrency.max(1).min(urls.len());
    let next = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    // One-way pressure valve. Halving is permanent for this batch: growing back
    // mid-run oscillates harder (open a tab → free drops → close → open) than
    // the rows it would save, and the next batch starts from a fresh reading.
    let pressure = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let rows = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let keep = workers.div_ceil(2);
    let done: std::sync::Arc<tokio::sync::Mutex<Vec<(usize, BatchResult)>>> =
        std::sync::Arc::new(tokio::sync::Mutex::new(Vec::with_capacity(urls.len())));
    let mut handles = Vec::with_capacity(workers);
    // Why the workers retired — the reason matters: a guest-mode Chrome accepts
    // an attach and then REFUSES Target.createTarget (single tab by design), so
    // "no tab available" alone reads like a dead browser when it is a live one.
    let no_tab: std::sync::Arc<tokio::sync::Mutex<Option<String>>> = Default::default();
    // Tabs this batch really obtained — the report reads it instead of assuming
    // `concurrency` was achieved (a worker that never got a tab claimed nothing).
    let opened = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    // One shared copy of the URL list — per-worker `to_vec()` was O(workers × urls).
    let urls_arc = std::sync::Arc::new(urls.to_vec());
    for widx in 0..workers {
        let b = browser.clone();
        let next = next.clone();
        let done = done.clone();
        let urls = urls_arc.clone();
        let opts = opts.clone();
        let per_url = per_url.clone();
        let no_tab = no_tab.clone();
        let opened = opened.clone();
        let pressure = pressure.clone();
        let rows = rows.clone();
        handles.push(tokio::spawn(async move {
            // No tab → this worker retires; `next` was never touched, so the
            // remaining workers still claim every URL.
            let mut id = match b.open_tab("about:blank").await {
                Ok(id) => id,
                Err(e) => {
                    *no_tab.lock().await = Some(e.to_string());
                    return;
                }
            };
            opened.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            let mut backoff = 0u64;
            loop {
                // Retired by the pressure valve: break BEFORE claiming a URL so
                // the survivors' queue is exactly what it would have been.
                if widx >= keep && pressure.load(std::sync::atomic::Ordering::Relaxed) {
                    break;
                }
                let i = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                if i >= urls.len() {
                    break;
                }
                batch_pace(&opts, &mut backoff).await;
                let t0 = std::time::Instant::now();
                let mut r = run_on_tab(
                    &b,
                    id.clone(),
                    urls[i].clone(),
                    opts.clone(),
                    per_url.clone(),
                )
                .await;
                r.ms = t0.elapsed().as_millis() as u64;
                batch_after_row(&opts, &mut backoff, r.error.is_some()).await;
                // A failed URL can leave the tab wedged (renderer crash, hung
                // navigation). Recycle it so one bad URL costs one tab instead of
                // poisoning the rest of this worker's queue — but not when the
                // queue is already drained: that tab would be created and closed
                // for nothing, one createTarget + attach per worker per batch.
                if r.error.is_some() {
                    let _ = b.close_tab(&id).await;
                    if next.load(std::sync::atomic::Ordering::Relaxed) < urls.len() {
                        match b.open_tab("about:blank").await {
                            Ok(fresh) => id = fresh,
                            Err(_) => break,
                        }
                    }
                }
                done.lock().await.push((i, r));
                // Sample once per `workers` rows, not per row: the probe is a
                // syscall round trip and the threshold moves far slower than the
                // queue. Never re-sample after a trip — see `keep`.
                if rows
                    .fetch_add(1, std::sync::atomic::Ordering::Relaxed)
                    .is_multiple_of(workers)
                    && !pressure.load(std::sync::atomic::Ordering::Relaxed)
                {
                    let avail = crate::backends::cdp::memory_available_mb();
                    let total = crate::backends::cdp::memory_total_mb();
                    if crate::backends::cdp::under_pressure(avail, total) {
                        pressure.store(true, std::sync::atomic::Ordering::Relaxed);
                        THROTTLE_EVENTS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                        tracing::warn!(
                            "free memory {avail} of {total} MB is under 12% — \
                             halving batch workers to {keep}"
                        );
                    }
                }
            }
            let _ = b.close_tab(&id).await;
        }));
    }
    for h in handles {
        let _ = h.await;
    }
    // Not one tab, although the probe answered "multi-target" a moment earlier:
    // the browser's answer changed under us (guest-mode Chrome, a wedged one).
    // Run the queue on the single tab that does exist rather than failing every
    // URL — this is what makes a reconnect unnecessary.
    if opened.load(std::sync::atomic::Ordering::Relaxed) == 0 && no_tab.lock().await.is_some() {
        return batch_serial(browser, urls, opts, per_url).await;
    }
    browser.set_batch_tabs(opened.load(std::sync::atomic::Ordering::Relaxed));
    // Workers finish out of order; sort by claimed index to keep URL order.
    let mut pairs: Vec<(usize, BatchResult)> = {
        let mut g = done.lock().await;
        g.drain(..).collect()
    };
    pairs.sort_by_key(|(i, _)| *i);
    // A worker that could not get a tab retires without claiming anything, so a
    // totally unavailable browser would otherwise return an EMPTY list — reading
    // as "no URLs" instead of "every URL failed". Fill the gaps explicitly.
    let mut out: Vec<BatchResult> = Vec::with_capacity(urls.len());
    let mut rest = pairs.into_iter().peekable();
    for (i, url) in urls.iter().enumerate() {
        let taken = match rest.peek() {
            Some((j, _)) if *j == i => rest.next().map(|(_, r)| r),
            _ => None,
        };
        out.push(taken.unwrap_or_else(|| {
            let why = no_tab
                .try_lock()
                .ok()
                .and_then(|g| g.clone())
                .unwrap_or_else(|| "no tab available".to_string());
            batch_err(
                url,
                anyhow::anyhow!("batch worker could not get a tab: {why}"),
            )
        }));
    }
    out
}

/// One tab, one URL at a time. The legacy single-target path (old Lightpanda,
/// a guest-mode Chrome) — and the fallback when a fan-out could not obtain a
/// single tab, so a browser whose answer changed under the probe degrades to
/// serial instead of reporting every URL as failed.
async fn batch_serial<F, Fut>(
    browser: &CdpBackend,
    urls: &[String],
    opts: &crate::backends::cdp::NavOpts,
    per_url: F,
) -> Vec<BatchResult>
where
    F: Fn(CdpBackend, String, String) -> Fut + Clone + Sync + Send + 'static,
    Fut: std::future::Future<Output = anyhow::Result<(String, String, Option<Value>)>>
        + Send
        + 'static,
{
    if urls.is_empty() {
        return Vec::new();
    }
    // Prefer an already-registered tab (e.g. from a prior navigate), else open one.
    let id = match browser.existing_tab().await {
        Some(id) => id,
        None => match browser.open_tab("about:blank").await {
            Ok(id) => id,
            Err(e) => {
                browser.set_batch_tabs(0);
                return batch_all_err(urls, &e.to_string());
            }
        },
    };
    browser.set_batch_tabs(1);
    let mut out = Vec::with_capacity(urls.len());
    let mut backoff = 0u64;
    for url in urls {
        batch_pace(opts, &mut backoff).await;
        let r = run_on_tab(
            browser,
            id.clone(),
            url.clone(),
            opts.clone(),
            per_url.clone(),
        )
        .await;
        batch_after_row(opts, &mut backoff, r.error.is_some()).await;
        out.push(r);
    }
    out
}

/// Batch fetch: read title + visible text per URL, concurrently.
pub async fn batch_fetch(
    browser: &CdpBackend,
    urls: &[String],
    concurrency: usize,
    opts: &crate::backends::cdp::NavOpts,
) -> Vec<BatchResult> {
    batch_map(
        browser,
        urls,
        concurrency,
        opts,
        |b, sid, _url| async move {
            let title = b
                .eval_session(&sid, "document.title")
                .await?
                .as_str()
                .unwrap_or("")
                .to_string();
            let text = b
                .eval_session(&sid, "document.body ? document.body.innerText || '' : ''")
                .await?
                .as_str()
                .unwrap_or("")
                .to_string();
            Ok((title, text.chars().take(3000).collect(), None))
        },
    )
    .await
}

/// Batch scrape: the SAME CSS schema as `batch_extract`, but over plain HTTP — no
/// tab, no render, no per-URL 56 MB. `webrain_scrape` was one URL at a time, so N
/// static pages meant N calls; this is its batch twin.
///
/// A host that refuses an HTTP client fails per row (`http status: 403`), which is
/// the honest answer — `batch_extract` is the browser fallback for exactly those.
pub async fn batch_scrape(
    urls: &[String],
    base_selector: &str,
    fields: &[Value],
    concurrency: usize,
    proxy: Option<&str>,
    if_changed: bool,
) -> Vec<BatchResult> {
    let proxy = proxy.map(str::to_string);
    let mut out = Vec::with_capacity(urls.len());
    // Chunked, not spawned all at once: `concurrency` is a burst bound, and the
    // blocking client has no pool of its own to respect.
    for chunk in urls.chunks(concurrency.max(1)) {
        let handles: Vec<_> = chunk
            .iter()
            .map(|u| {
                let (u, base, fields) = (u.clone(), base_selector.to_string(), fields.to_vec());
                let proxy = proxy.clone();
                tokio::task::spawn_blocking(move || {
                    let t0 = std::time::Instant::now();
                    // Monitoring mode: a page the origin revalidated (or whose
                    // body hash matches) is answered without extracting it, so a
                    // list of watched pages costs one row of flags, not N bodies.
                    // A changed page is extracted from THIS response — one GET,
                    // not a check followed by a second download.
                    if if_changed {
                        match http_fetch_if_changed_raw(&u, proxy.as_deref()) {
                            Ok((_, false, _)) => {
                                return BatchResult {
                                    url: u,
                                    title: String::new(),
                                    text: String::new(),
                                    data: Some(json!({"changed": false})),
                                    error: None,
                                    ms: t0.elapsed().as_millis() as u64,
                                    retries: 0,
                                };
                            }
                            Ok((status, true, Some(body))) if (200..300).contains(&status) => {
                                let mut v = extract_doc(&u, &body, &base, &fields);
                                v["status"] = json!(status);
                                v["changed"] = json!(true);
                                return BatchResult {
                                    url: u,
                                    title: v
                                        .get("title")
                                        .and_then(|t| t.as_str())
                                        .unwrap_or("")
                                        .to_string(),
                                    text: String::new(),
                                    data: Some(v),
                                    error: None,
                                    ms: t0.elapsed().as_millis() as u64,
                                    retries: 0,
                                };
                            }
                            Ok((status, _, _)) => {
                                let mut r = batch_err(&u, anyhow::anyhow!("GET {u} -> {status}"));
                                r.ms = t0.elapsed().as_millis() as u64;
                                return r;
                            }
                            Err(e) => {
                                let mut r = batch_err(&u, e);
                                r.ms = t0.elapsed().as_millis() as u64;
                                return r;
                            }
                        }
                    }
                    let mut r = match http_fetch_extract(&u, &base, &fields, proxy.as_deref()) {
                        Ok(v) => BatchResult {
                            url: u,
                            title: v
                                .get("title")
                                .and_then(|t| t.as_str())
                                .unwrap_or("")
                                .to_string(),
                            text: String::new(),
                            data: Some(v),
                            error: None,
                            ms: 0,
                            retries: 0,
                        },
                        Err(e) => batch_err(&u, e),
                    };
                    r.ms = t0.elapsed().as_millis() as u64;
                    r
                })
            })
            .collect();
        for (u, h) in chunk.iter().zip(handles) {
            out.push(match h.await {
                Ok(r) => r,
                Err(e) => batch_err(u, anyhow::anyhow!("scrape task failed: {e}")),
            });
        }
    }
    out
}

/// Batch read: the batch twin of `webrain read`, over plain HTTP — markdown
/// negotiation, `.md` retry, nearest `llms.txt`, no tab. N docs pages as markdown
/// were N `read` invocations before this.
///
/// The whole `read` payload goes in `data` (never duplicated into `text`), so a row
/// carries `source` (markdown / text / html) and `llms_txt` — the numbers that
/// explain the token count.
pub async fn batch_read(
    urls: &[String],
    concurrency: usize,
    proxy: Option<&str>,
    query: &str,
    top_k: usize,
    read: &crate::read::ReadOpts,
) -> Vec<BatchResult> {
    let proxy = proxy.map(str::to_string);
    let query = query.to_string();
    let base = read.clone();
    let mut out = Vec::with_capacity(urls.len());
    for chunk in urls.chunks(concurrency.max(1)) {
        let handles: Vec<_> = chunk
            .iter()
            .map(|u| {
                let (u, proxy) = (u.clone(), proxy.clone());
                let (query, base) = (query.clone(), base.clone());
                tokio::task::spawn_blocking(move || {
                    let t0 = std::time::Instant::now();
                    let opts = crate::read::ReadOpts { proxy, ..base };
                    let mut r = match crate::read::read_url(&u, &opts) {
                        Ok(mut v) => {
                            // `query` is the cheap way to read N pages for ONE
                            // question: the same fence-aware bm25 prune `op=markdown`
                            // runs, applied to the markdown this row produced.
                            if !query.trim().is_empty() && top_k > 0 {
                                if let Some(t) = v.get("text").and_then(|t| t.as_str()) {
                                    let kept = prune_md(t, &query, top_k);
                                    v["chars"] = json!(kept.chars().count());
                                    v["text"] = json!(kept);
                                    v["pruned"] = json!(true);
                                }
                            }
                            BatchResult {
                                url: u,
                                title: v
                                    .get("title")
                                    .and_then(|t| t.as_str())
                                    .unwrap_or("")
                                    .to_string(),
                                text: String::new(),
                                data: Some(v),
                                error: None,
                                ms: 0,
                                retries: 0,
                            }
                        }
                        Err(e) => batch_err(&u, e),
                    };
                    r.ms = t0.elapsed().as_millis() as u64;
                    r
                })
            })
            .collect();
        for (u, h) in chunk.iter().zip(handles) {
            out.push(match h.await {
                Ok(r) => r,
                Err(e) => batch_err(u, anyhow::anyhow!("read task failed: {e}")),
            });
        }
    }
    out
}

/// Keep the `top_k` fence-aware chunks that answer `query`, in their original
/// order. One implementation for `op=markdown` and `op=read`: the prune is the
/// same job whether the markdown came from a rendered page or from HTTP.
fn prune_md(md: &str, query: &str, top_k: usize) -> String {
    let chunks = markdown_chunks(md);
    let mut kept = bm25_filter(&chunks, query, top_k);
    kept.sort_by_key(|v| v.get("index").and_then(|i| i.as_u64()).unwrap_or(u64::MAX));
    kept.into_iter()
        .filter_map(|v| v.get("text").and_then(|t| t.as_str()).map(String::from))
        .collect::<Vec<_>>()
        .join("\n\n")
}

/// Split Markdown into chunks on blank lines, but NOT inside fenced code
/// blocks (``` … ```) — a blank line inside a fence is code, not a boundary,
/// so pruning can't orphan an opener. ponytail: minimal fence-state scanner.
fn markdown_chunks(md: &str) -> Vec<String> {
    let mut chunks: Vec<String> = Vec::new();
    let mut cur = String::new();
    let mut in_fence = false;
    for line in md.lines() {
        if line.trim_start().starts_with("```") {
            in_fence = !in_fence;
        }
        if line.trim().is_empty() && !in_fence {
            if !cur.is_empty() {
                chunks.push(cur.trim().to_string());
                cur.clear();
            }
            continue;
        }
        cur.push_str(line);
        cur.push('\n');
    }
    if !cur.trim().is_empty() {
        chunks.push(cur.trim().to_string());
    }
    chunks
}

/// Batch markdown: convert each URL's page HTML to Markdown via htmd (pure
/// Rust — the turndown.js-equivalent). Surpasses batch_fetch's 3000-char
/// innerText cap with the FULL page as Markdown. Optional `query` bm25-prunes
/// the markdown to top_k chunks (crawl4ai fit/prune style). Zero LLM.
pub async fn batch_markdown(
    browser: &CdpBackend,
    urls: &[String],
    query: &str,
    top_k: usize,
    concurrency: usize,
    opts: &crate::backends::cdp::NavOpts,
) -> Vec<BatchResult> {
    let query = query.to_string();
    let converter = std::sync::Arc::new(
        htmd::HtmlToMarkdown::builder()
            .skip_tags(vec!["script", "style", "noscript"])
            .build(),
    );
    batch_map(browser, urls, concurrency, opts, move |b, sid, _url| {
        let query = query.clone();
        let converter = converter.clone();
        async move {
            let html = b
                .eval_session(
                    &sid,
                    "document.documentElement ? document.documentElement.outerHTML || '' : ''",
                )
                .await?
                .as_str()
                .unwrap_or("")
                .to_string();
            let mut md = converter
                .convert(&html)
                .map_err(|e| anyhow::anyhow!("htmd markdown conversion failed: {e}"))?;
            if !query.trim().is_empty() && top_k > 0 {
                // ponytail: fence-aware chunk + existing bm25_filter (the same
                // prune crawl4ai's fit_markdown does, zero LLM).
                md = prune_md(&md, &query, top_k);
            }
            Ok((String::new(), md, None))
        }
    })
    .await
}

/// Batch extraction: run a CSS/XPath schema over every URL concurrently
/// (a fixed pool of `concurrency` tabs, one per worker). Zero-LLM, in-page JS.
pub async fn batch_extract(
    browser: &CdpBackend,
    urls: &[String],
    base_selector: &str,
    base_fields: &[Value],
    fields: &[Value],
    concurrency: usize,
    opts: &crate::backends::cdp::NavOpts,
) -> Vec<BatchResult> {
    let js = build_extract_js(base_selector, base_fields, fields);
    batch_map(browser, urls, concurrency, opts, move |b, sid, _url| {
        let js = js.clone();
        async move {
            let v = b.eval_session(&sid, &js).await?;
            let data = v
                .as_str()
                .and_then(|s| serde_json::from_str::<Value>(s).ok())
                .unwrap_or(Value::Null);
            // ponytail: `data` already carries the parsed array — do NOT mirror it
            // into `text` as the same JSON string. That duplicated every extract
            // batch's payload ~2× (response bytes + LLM output tokens). text stays
            // empty for extract; tools/AGENT_GUIDE already say "read data".
            Ok((String::new(), String::new(), Some(data)))
        }
    })
    .await
}

/// Batch eval: run arbitrary JS per URL (one tab per URL, concurrent) and
/// return each result as `data` (JSON string → parsed) or `text`. The
/// game-changer for "extract N pages with custom DOM logic": the LLM writes
/// ONE extractor and batch runs it — no fragile CSS schema, no per-URL loops.
pub async fn batch_eval(
    browser: &CdpBackend,
    urls: &[String],
    js: &str,
    concurrency: usize,
    opts: &crate::backends::cdp::NavOpts,
) -> Vec<BatchResult> {
    let js = js.to_string();
    batch_map(browser, urls, concurrency, opts, move |b, sid, _url| {
        let js = js.clone();
        async move {
            let v = b.eval_session(&sid, &js).await?;
            // A returned STRING is parsed as JSON (the documented
            // `JSON.stringify(...)` idiom), but a JS array/object arrives
            // already structured — and the old `v.as_str()`-only branch dropped
            // it, so `eval: [...links]` came back with data:null AND text:""
            // (i.e. a successful call that looks empty). Keep the value.
            let data = match &v {
                Value::String(s) => serde_json::from_str::<Value>(s).ok(),
                Value::Array(_) | Value::Object(_) => Some(v.clone()),
                _ => None,
            };
            let text = if data.is_some() {
                String::new()
            } else {
                v.as_str().unwrap_or("").to_string()
            };
            Ok((String::new(), text, data))
        }
    })
    .await
}

/// Batch interaction: run an arbitrary async JS interaction (click "Load More"
/// loop, infinite-scroll, form fill) in PARALLEL tabs, one per URL, then
/// optionally extract a schema. The game-changer for "N independent interactive
/// sites" — one call replaces N serial agent loops (each tab drives its own
/// session; the interaction JS does the waiting).
///
/// `interaction` is async JS that drives the page (clicks, scrolls, fills).
/// Its **return value is the payload**: JSON → `data`, plain text → `text`.
/// If it returns nothing (side-effects only), the page innerText is returned
/// instead, so existing callers behave exactly as before.
/// If `base_selector` is non-empty, a schema extract runs after the interaction.
#[allow(clippy::too_many_arguments)] // public batch API: 8 genuinely-distinct params
pub async fn batch_interact(
    browser: &CdpBackend,
    urls: &[String],
    interaction: &str,
    base_selector: &str,
    base_fields: &[Value],
    fields: &[Value],
    concurrency: usize,
    opts: &crate::backends::cdp::NavOpts,
) -> Vec<BatchResult> {
    let interaction = interaction.to_string();
    let extract_js = if base_selector.is_empty() {
        String::new()
    } else {
        build_extract_js(base_selector, base_fields, fields)
    };
    batch_map(browser, urls, concurrency, opts, move |b, sid, _url| {
        let interaction = interaction.clone();
        let extract_js = extract_js.clone();
        async move {
            // Run the interaction; it does its own waits (load-more clicks etc).
            let ret = b.eval_session(&sid, &interaction).await?;
            let raw = if !extract_js.is_empty() {
                b.eval_session(&sid, &extract_js).await?
            } else if matches!(&ret, Value::Array(_) | Value::Object(_)) {
                // A structured interaction return IS the payload. The old
                // string-only read treated it as empty and answered with the whole
                // page innerText instead (batch_eval already handled this shape).
                ret
            } else {
                // ponytail: the interaction's own return value is the cheapest
                // payload — it already holds what the agent acted for. Falling
                // back to innerText keeps side-effects-only interactions working.
                let s = ret.as_str().unwrap_or("");
                let empty = matches!(s.trim(), "" | "null" | "undefined");
                if empty {
                    b.eval_session(&sid, "document.body ? document.body.innerText || '' : ''")
                        .await?
                } else {
                    ret
                }
            };
            let (text, data) = interaction_payload(&raw);
            Ok((String::new(), text, data))
        }
    })
    .await
}

/// Shape one `batch_interact` return: a structured value is `data`, never
/// duplicated into `text`; a JSON string is parsed into `data`; anything else is
/// the text payload.
fn interaction_payload(raw: &Value) -> (String, Option<Value>) {
    match raw {
        Value::Array(_) | Value::Object(_) => (String::new(), Some(raw.clone())),
        _ => {
            let data = raw
                .as_str()
                .and_then(|s| serde_json::from_str::<Value>(s).ok());
            let text = if data.is_some() {
                String::new()
            } else {
                raw.as_str().unwrap_or("").to_string()
            };
            (text, data)
        }
    }
}

/// Batch screenshots: save a full-page PNG per URL into `dir`, concurrently
/// (a fixed pool of `concurrency` tabs, one per worker). Honors `NavOpts`
/// (network_idle, disable_resources, wait_selector) like the other batch ops.
pub async fn batch_screenshot(
    browser: &CdpBackend,
    urls: &[String],
    dir: &str,
    concurrency: usize,
    opts: &crate::backends::cdp::NavOpts,
) -> Vec<BatchResult> {
    std::fs::create_dir_all(dir).ok();
    let dir = dir.to_string();
    batch_map(browser, urls, concurrency, opts, move |b, sid, url| {
        let dir = dir.clone();
        async move {
            let png = b.screenshot_session(&sid, true).await?;
            // ponytail: short URL hash keeps filenames unique across URLs that
            // share a last path segment (page_x/page_y both ending '/page').
            let mut hasher = sha2::Sha256::new();
            use sha2::Digest;
            hasher.update(url.as_bytes());
            // sha2 0.11 output no longer implements LowerHex; format manually.
            let h = hasher
                .finalize()
                .iter()
                .map(|b| format!("{b:02x}"))
                .collect::<String>();
            let path = format!("{dir}/page_{}.png", &h[..12]);
            std::fs::write(&path, &png)?;
            Ok((path, format!("{} bytes", png.len()), None))
        }
    })
    .await
}

/// Chrome-identical HTTP layer for the no-browser fast path (obscura's
/// "GREASE-correct client hints" at the HTTP level). sec-ch-ua follows
/// Chromium's structure — real Chrome brand + GREASE brand (v=24), the form
/// Chrome 101+ actually ships.
/// ponytail: TLS-layer JA3/JA4 byte parity needs a BoringSSL fork (obscura/
/// wreq) — rustls can't emit Chrome's extensions/GREASE. This kills the
/// HTTP-header/UA tells WAFs check first. When a WAF gates past this layer,
/// `impersonate_get` escalates to wreq's BoringSSL Chrome-145 fingerprint.
// ponytail: static Chrome major, must agree with sec-ch-ua. Probe spawned a
// visible Chrome; rustls TLS already gives the fingerprint away. Bump when Chrome drifts.
const CHROME_UA_VER: &str = "145";

/// Chrome-identical HTTP headers for the no-browser fast path.
fn browser_headers() -> Vec<(String, String)> {
    let ver = CHROME_UA_VER;
    vec![
        ("User-Agent".to_string(), format!("Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/{ver}.0.0.0 Safari/537.36")),
        ("sec-ch-ua".to_string(), format!("\"Google Chrome\";v=\"{ver}\", \"Not)A;Brand\";v=\"24\", \"Chromium\";v=\"{ver}\"")),
        ("sec-ch-ua-mobile".to_string(), "?0".to_string()),
        ("sec-ch-ua-platform".to_string(), "\"Windows\"".to_string()),
        ("Accept".to_string(), "text/html,application/xhtml+xml,application/xml;q=0.9,image/avif,image/webp,image/apng,*/*;q=0.8".to_string()),
        ("Accept-Language".to_string(), "en-US,en;q=0.9".to_string()),
        ("sec-fetch-site".to_string(), "none".to_string()),
        ("sec-fetch-mode".to_string(), "navigate".to_string()),
        ("sec-fetch-dest".to_string(), "document".to_string()),
        ("upgrade-insecure-requests".to_string(), "1".to_string()),
    ]
}

/// Shared HTTP agent — ONE connection pool for all no-browser fetches
/// (http_fetch, validate_urls, download_files). Before, every call built a
/// fresh `ureq::Agent`, so each offset probe paid a new TCP+TLS handshake
/// (~0.3-1s each). Agent is cheap to clone (inner Arc → same pool).
/// ponytail: static OnceLock instead of a builder wrapper per call.
static HTTP_AGENT: std::sync::OnceLock<ureq::Agent> = std::sync::OnceLock::new();

pub(crate) fn browser_agent() -> ureq::Agent {
    HTTP_AGENT
        .get_or_init(|| {
            ureq::Agent::new_with_config(
                ureq::config::Config::builder()
                    .timeout_global(Some(std::time::Duration::from_secs(30)))
                    .build(),
            )
        })
        .clone()
}

/// Attach the Chrome header set to a no-body request (GET/HEAD).
/// Generic over the request body so we never name ureq's (re-)exported body
/// types; `.header()` lives on `impl<Any> RequestBuilder<Any>`.
fn browser_req<B>(mut req: ureq::RequestBuilder<B>) -> ureq::RequestBuilder<B> {
    for (k, v) in browser_headers() {
        req = req.header(&k, &v);
    }
    req
}

/// wreq clients cache: one Chrome-145 BoringSSL agent per proxy (empty key =
/// direct). The plain ureq path stays first; this is the WAF escalation, so
/// ordinary fetches pay nothing for the extra TLS stack.
#[cfg(not(target_env = "musl"))]
fn impersonate_clients()
-> &'static std::sync::Mutex<std::collections::HashMap<String, wreq::Client>> {
    static CLIENTS: std::sync::OnceLock<
        std::sync::Mutex<std::collections::HashMap<String, wreq::Client>>,
    > = std::sync::OnceLock::new();
    CLIENTS.get_or_init(|| std::sync::Mutex::new(std::collections::HashMap::new()))
}

/// `WEBRAIN_PROXIES` may store `user:pass@host:port` without a scheme; ureq
/// accepts that shape, wreq's URI parser does not, so normalize it and pass
/// credentials through `Proxy::basic_auth` (never in the request URL).
#[cfg(not(target_env = "musl"))]
fn wreq_proxy(raw: &str) -> anyhow::Result<wreq::Proxy> {
    let raw = raw.trim();
    let normalized = if raw.contains("://") {
        raw.to_string()
    } else {
        format!("http://{raw}")
    };
    let parsed = url::Url::parse(&normalized)?;
    let host = parsed
        .host_str()
        .ok_or_else(|| anyhow::anyhow!("proxy URL missing host"))?;
    let port = parsed
        .port_or_known_default()
        .ok_or_else(|| anyhow::anyhow!("proxy URL missing port"))?;
    let endpoint = format!("{}://{host}:{port}", parsed.scheme());
    let mut proxy = wreq::Proxy::all(endpoint)?;
    if !parsed.username().is_empty() {
        proxy = proxy.basic_auth(parsed.username(), parsed.password().unwrap_or(""));
    }
    Ok(proxy)
}

#[cfg(not(target_env = "musl"))]
fn impersonate_client(proxy: Option<&str>) -> anyhow::Result<wreq::Client> {
    // Same exit rule as `http_agent`: explicit proxy wins, otherwise the pool
    // rotates per call. The key is the exit, so a proxied client keeps its
    // TLS/HTTP2 pool instead of handshaking per URL.
    let pooled;
    let proxy = match proxy {
        Some(p) => Some(p),
        None => {
            pooled = crate::proxy::next_proxy();
            pooled.as_deref()
        }
    };
    let key = proxy.unwrap_or("").to_string();
    let mut clients = impersonate_clients()
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    if let Some(client) = clients.get(&key) {
        return Ok(client.clone());
    }
    let mut builder = wreq::Client::builder()
        .emulation(wreq_util::Emulation::Chrome145)
        .cookie_store(true)
        .timeout(std::time::Duration::from_secs(30));
    if let Some(p) = proxy {
        builder = builder.proxy(wreq_proxy(p)?);
    }
    let client = builder.build()?;
    clients.insert(key, client.clone());
    Ok(client)
}

/// Run a wreq future from a blocking helper. A synchronous handler already on
/// a tokio worker cannot start a second runtime on that thread; a scoped helper
/// thread owns the block_on instead (no new runtime per call: the static one
/// is shared and wreq keeps its own connection pool).
#[cfg(not(target_env = "musl"))]
fn block_on_impersonate<F, T>(future: F) -> anyhow::Result<T>
where
    F: std::future::Future<Output = anyhow::Result<T>> + Send,
    T: Send,
{
    static RT: std::sync::OnceLock<std::result::Result<tokio::runtime::Runtime, String>> =
        std::sync::OnceLock::new();
    let rt = RT.get_or_init(|| {
        tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .worker_threads(2)
            .thread_name("webrain-impersonate")
            .build()
            .map_err(|e| format!("build wreq impersonation runtime: {e}"))
    });
    let rt = rt.as_ref().map_err(|e| anyhow::anyhow!("{e}"))?;
    if tokio::runtime::Handle::try_current().is_ok() {
        std::thread::scope(|scope| match scope.spawn(|| rt.block_on(future)).join() {
            Ok(value) => value,
            Err(_) => Err(anyhow::anyhow!("wreq impersonation worker panicked")),
        })
    } else {
        rt.block_on(future)
    }
}

struct ImpersonatedReply {
    status: u16,
    content_type: String,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
}

impl ImpersonatedReply {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(k, _)| k == name)
            .map(|(_, v)| v.as_str())
    }
}

#[derive(Clone, Copy)]
enum ImpersonateMethod {
    Get,
    Head,
    Post,
}

#[cfg(not(target_env = "musl"))]
async fn impersonated_reply(resp: wreq::Response) -> anyhow::Result<ImpersonatedReply> {
    let status = resp.status().as_u16();
    let headers: Vec<(String, String)> = resp
        .headers()
        .iter()
        .filter_map(|(k, v)| {
            v.to_str()
                .ok()
                .map(|s| (k.as_str().to_ascii_lowercase(), s.to_string()))
        })
        .collect();
    let content_type = headers
        .iter()
        .find(|(k, _)| k == "content-type")
        .map(|(_, v)| v.clone())
        .unwrap_or_default();
    let bytes = resp.bytes().await?;
    anyhow::ensure!(
        bytes.len() as u64 <= MAX_HTTP_BODY,
        "HTTP response body exceeds {MAX_HTTP_BODY} bytes"
    );
    Ok(ImpersonatedReply {
        status,
        content_type,
        headers,
        body: bytes.to_vec(),
    })
}

/// HTTP through the BoringSSL Chrome fingerprint (TLS JA3/JA4 + HTTP/2 settings
/// and original header case). Returns raw bytes so every caller shares the same
/// `encoding_rs` decode and body bound as the ureq path.
#[cfg(not(target_env = "musl"))]
fn impersonate_request(
    method: ImpersonateMethod,
    url: &str,
    headers: &[(&str, &str)],
    body: Option<&str>,
    follow_redirects: bool,
    proxy: Option<&str>,
) -> anyhow::Result<ImpersonatedReply> {
    guard_url(url)?;
    let client = impersonate_client(proxy)?;
    let url = url.to_string();
    let headers: Vec<(String, String)> = headers
        .iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect();
    let body = body.map(str::to_string);
    block_on_impersonate(async move {
        let mut req = match method {
            ImpersonateMethod::Get => client.get(&url),
            ImpersonateMethod::Head => client.head(&url),
            ImpersonateMethod::Post => client.post(&url),
        };
        if !follow_redirects {
            req = req.redirect(wreq::redirect::Policy::none());
        }
        for (k, v) in &headers {
            req = req.header(k.as_str(), v.as_str());
        }
        if let Some(b) = body {
            req = req.body(b);
        }
        let resp = req.send().await?;
        impersonated_reply(resp).await
    })
}

#[cfg(not(target_env = "musl"))]
fn impersonate_get_headers(
    url: &str,
    headers: &[(&str, &str)],
    proxy: Option<&str>,
) -> anyhow::Result<ImpersonatedReply> {
    impersonate_request(ImpersonateMethod::Get, url, headers, None, true, proxy)
}

#[cfg(not(target_env = "musl"))]
fn impersonate_get(
    url: &str,
    accept: Option<&str>,
    proxy: Option<&str>,
) -> anyhow::Result<ImpersonatedReply> {
    let headers: Vec<(&str, &str)> = accept.map(|a| vec![("accept", a)]).unwrap_or_default();
    impersonate_get_headers(url, &headers, proxy)
}

#[cfg(target_env = "musl")]
fn impersonate_request(
    _method: ImpersonateMethod,
    url: &str,
    _headers: &[(&str, &str)],
    _body: Option<&str>,
    _follow_redirects: bool,
    _proxy: Option<&str>,
) -> anyhow::Result<ImpersonatedReply> {
    guard_url(url)?;
    anyhow::bail!("Chrome TLS/HTTP2 impersonation is unavailable in static musl builds")
}

#[cfg(target_env = "musl")]
fn impersonate_get_headers(
    url: &str,
    headers: &[(&str, &str)],
    proxy: Option<&str>,
) -> anyhow::Result<ImpersonatedReply> {
    impersonate_request(ImpersonateMethod::Get, url, headers, None, true, proxy)
}

#[cfg(target_env = "musl")]
fn impersonate_get(
    url: &str,
    _accept: Option<&str>,
    proxy: Option<&str>,
) -> anyhow::Result<ImpersonatedReply> {
    impersonate_request(ImpersonateMethod::Get, url, &[], None, true, proxy)
}

/// Largest body the browserless extraction paths read. ureq's own default is
/// 10 MB: a bigger server-rendered page failed with `BodyExceedsLimit`, which the
/// caller saw as "nothing readable". 32 MB keeps the bound while covering real
/// pages.
const MAX_HTTP_BODY: u64 = 32 * 1024 * 1024;

/// Read a response body as text with an explicit bound and the body's charset.
fn http_body_text(
    resp: ureq::http::Response<ureq::Body>,
    content_type: &str,
) -> anyhow::Result<String> {
    let bytes = resp
        .into_body()
        .into_with_config()
        .limit(MAX_HTTP_BODY)
        .read_to_vec()?;
    Ok(decode_http_text(&bytes, content_type))
}

/// WHATWG decode order for a response: BOM, then the `Content-Type` charset,
/// then a `<meta charset>` prescan, then UTF-8 with replacement. A Shift_JIS/GBK/
/// windows-1252 page was silent mojibake because every fetch used
/// `String::from_utf8_lossy`; a page that declares its charset only in `<meta>`
/// (no transport charset) was still mojibake until the prescan.
fn decode_http_text(bytes: &[u8], content_type: &str) -> String {
    if let Some((enc, bom_len)) = encoding_rs::Encoding::for_bom(bytes) {
        return enc
            .decode_without_bom_handling(&bytes[bom_len..])
            .0
            .into_owned();
    }
    let label = content_type
        .split(';')
        .skip(1)
        .find_map(|p| {
            let p = p.trim();
            p.strip_prefix("charset=")
                .or_else(|| p.strip_prefix("Charset="))
        })
        .map(|s| s.trim().trim_matches('"'));
    let enc = label
        .and_then(|l| encoding_rs::Encoding::for_label(l.as_bytes()))
        .or_else(|| meta_charset(bytes))
        .unwrap_or(encoding_rs::UTF_8);
    enc.decode(bytes).0.into_owned()
}

/// `<meta charset=…>` / `<meta http-equiv=content-type content="…charset=…">`
/// sniffed from the first 2 KiB, per the HTML prescan. Only used when neither a
/// BOM nor a transport charset decided the encoding.
fn meta_charset(bytes: &[u8]) -> Option<&'static encoding_rs::Encoding> {
    let head = &bytes[..bytes.len().min(2048)];
    let ascii = String::from_utf8_lossy(head).to_ascii_lowercase();
    let at = ascii.find("charset")? + "charset".len();
    let rest = ascii[at..].trim_start_matches(['=', '"', '\'', ' ', '\t', '\r', '\n']);
    let label: String = rest
        .chars()
        .take_while(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | ':'))
        .collect();
    if label.is_empty() {
        return None;
    }
    encoding_rs::Encoding::for_label(label.as_bytes())
}

/// Lowercase media type without parameters (`Text/HTML; charset=…` → `text/html`).
fn base_content_type(content_type: &str) -> String {
    content_type
        .split(';')
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase()
}

/// Types the crawl parses as a document. An empty header is treated as HTML:
/// much of the web omits it, and parsing links beats calling the page unreadable.
fn is_html_content_type(content_type: &str) -> bool {
    let base = base_content_type(content_type);
    base.is_empty() || base == "text/html" || base == "application/xhtml+xml"
}

/// Types whose bytes are text (so a body/gate classifier may read them).
fn is_textual_content_type(content_type: &str) -> bool {
    let base = base_content_type(content_type);
    base.starts_with("text/")
        || matches!(
            base.as_str(),
            "application/json"
                | "application/xml"
                | "application/xhtml+xml"
                | "application/ld+json"
                | "application/rss+xml"
                | "application/atom+xml"
                | "application/x-ndjson"
                | "application/javascript"
                | "application/x-www-form-urlencoded"
        )
}

fn is_pdf_content_type(content_type: &str) -> bool {
    base_content_type(content_type) == "application/pdf"
}

/// Full raw HTML GET for SERP parsing — `http_fetch` truncates HTML text to
/// 3000 chars (fine for probes, useless for parsing a results page). Returns
/// `(status, body)` with the FULL body. Reuses the pooled agent + Chrome headers.
/// ponytail: one new fn instead of widening http_fetch's cap for every caller.
///
/// When the cache holds a validator this sends `If-None-Match` /
/// `If-Modified-Since`; a 304 is answered from the stored body as a synthetic
/// 200, so the SERVER vouches freshness and we never serve unvalidated stale
/// content. A 200 replaces the entry. See `crate::httpcache`.
pub(crate) fn serp_http_get(url: &str, proxy: Option<&str>) -> anyhow::Result<(u16, String)> {
    let agent = http_agent(proxy)?;
    let cacheable = !crate::httpcache::disabled();
    // The proxy is part of the key: the same URL through a different exit is
    // not the same resource (that is why we rotate).
    let ck = crate::httpcache::key(proxy, url);
    let validators = if cacheable {
        crate::httpcache::validators(&ck)
    } else {
        None
    };
    let first = get_full(&agent, url, validators.as_ref());
    let (status, etag, last_modified, text) = match first {
        Ok(reply) if !should_impersonate(reply.0, &reply.3) => reply,
        other => {
            let extra = validator_headers(validators.as_ref());
            match impersonate_get_headers(url, &extra, proxy) {
                Ok(reply) => {
                    let text = decode_http_text(&reply.body, &reply.content_type);
                    if other.is_err() || !should_impersonate(reply.status, &text) {
                        (
                            reply.status,
                            reply.header("etag").map(str::to_string),
                            reply.header("last-modified").map(str::to_string),
                            text,
                        )
                    } else {
                        other?
                    }
                }
                Err(_) => other?,
            }
        }
    };
    if status == 304 {
        if let Some(body) = crate::httpcache::body(&ck) {
            crate::httpcache::touch(&ck);
            return Ok((200, body));
        }
        // Entry aged out between the validator read and the 304 (bounded cache
        // raced by concurrent tabs). One unconditional GET beats handing a
        // parser a bodyless 304.
        let (s, e, l, t) = get_full(&agent, url, None)?;
        if s == 200 {
            crate::httpcache::store(&ck, e, l, &t);
        }
        return Ok((s, t));
    }
    if status == 200 {
        crate::httpcache::store(&ck, etag, last_modified, &text);
    }
    Ok((status, text))
}

/// Resolve one hop of a redirect without downloading the target page.
/// Returns the raw `Location` header for a 3xx response (ureq is configured to
/// stop at the first hop); `None` for a non-redirect. Used by Google's opaque
/// `/goto?url=CAES…` result links, which have no target URL in the SERP HTML.
pub(crate) fn serp_redirect_location(
    url: &str,
    proxy: Option<&str>,
) -> anyhow::Result<Option<String>> {
    let first = (|| -> anyhow::Result<Option<String>> {
        let agent = http_agent(proxy)?;
        let resp = browser_req(
            agent
                .get(url)
                .config()
                .max_redirects(0)
                .http_status_as_error(false)
                .build(),
        )
        .call()?;
        let status = resp.status().as_u16();
        if !(300..400).contains(&status) {
            return Ok(None);
        }
        Ok(resp
            .headers()
            .get("location")
            .and_then(|v| v.to_str().ok())
            .map(str::to_string))
    })();
    match first {
        Ok(loc) => Ok(loc),
        Err(e) => match impersonate_request(ImpersonateMethod::Get, url, &[], None, false, proxy) {
            Ok(reply) if (300..400).contains(&reply.status) => {
                Ok(reply.header("location").map(str::to_string))
            }
            _ => Err(e),
        },
    }
}

/// Like `serp_http_get`, but a non-2xx reply comes back as `(status, body)`
/// instead of an error. serpapi answers a refused key / exhausted quota as
/// `401 {"error": "..."}` — the body IS the diagnosis, and ureq's default
/// status-as-error throws it away, leaving a caller with "http status: 401" and
/// no idea which key was wrong or why. No httpcache: a refused reply must never
/// be replayed.
pub(crate) fn serp_http_get_allow_error(
    url: &str,
    proxy: Option<&str>,
) -> anyhow::Result<(u16, String)> {
    let first = (|| -> anyhow::Result<(u16, String)> {
        let agent = http_agent(proxy)?;
        let resp =
            browser_req(agent.get(url).config().http_status_as_error(false).build()).call()?;
        let status = resp.status().as_u16();
        let bytes = resp.into_body().read_to_vec()?;
        Ok((status, String::from_utf8_lossy(&bytes).into_owned()))
    })();
    let retry = !matches!(
        &first,
        Ok((status, body)) if !should_impersonate(*status, body)
    );
    if !retry {
        return first;
    }
    if let Ok(reply) = impersonate_get_headers(url, &[], proxy) {
        let (status, body) = impersonated_status_text(&reply);
        if first.is_err() || !should_impersonate(status, &body) {
            return Ok((status, body));
        }
    }
    first
}

/// Like `serp_http_get`, plus request headers — keyed SERP APIs authenticate
/// with a header (Brave: `X-Subscription-Token`), not a query param. No
/// httpcache: a keyed response must never be replayed for another key.
pub(crate) fn serp_http_get_auth(
    url: &str,
    proxy: Option<&str>,
    headers: &[(&str, &str)],
) -> anyhow::Result<(u16, String)> {
    let first = (|| -> anyhow::Result<(u16, String)> {
        let agent = http_agent(proxy)?;
        let mut req = browser_req(agent.get(url));
        for (k, v) in headers {
            req = req.header(*k, *v);
        }
        let resp = req.call()?;
        let status = resp.status().as_u16();
        let bytes = resp.into_body().read_to_vec()?;
        Ok((status, String::from_utf8_lossy(&bytes).into_owned()))
    })();
    let retry = !matches!(
        &first,
        Ok((status, body)) if !should_impersonate(*status, body)
    );
    if retry {
        if let Ok(reply) = impersonate_get_headers(url, headers, proxy) {
            let (status, body) = impersonated_status_text(&reply);
            if first.is_err() || !should_impersonate(status, &body) {
                return Ok((status, body));
            }
        }
    }
    first
}

/// One GET, returning `(status, etag, last-modified, body)`. Validators are
/// optional so the same helper serves both the conditional and the plain path.
/// Conditional GET for recurring monitoring: did the page change since the last
/// check?
///
/// Two signals, in order:
/// * the stored validators (`If-None-Match` / `If-Modified-Since`) — an
///   unchanged page costs a `304` and no body at all, which is the cheap path
///   the revalidation cache exists to produce;
/// * the stored body hash — for an origin that sends no validator, the only way
///   to tell "same page" from "new page".
///
/// The body is returned only when it changed, so a monitor that just wants "still
/// the same" pays no tokens for a page it already has.
pub fn http_fetch_if_changed(url: &str, proxy: Option<&str>) -> anyhow::Result<Value> {
    let (status, changed, body) = http_fetch_if_changed_raw(url, proxy)?;
    let mut out = json!({"url": url, "status": status, "changed": changed});
    match body {
        Some(body) => {
            out["bytes"] = json!(body.len());
            out["text"] = json!(body.chars().take(3000).collect::<String>());
        }
        None => {
            out["bytes"] = json!(0);
        }
    }
    Ok(out)
}

/// The conditional GET itself: `(status, changed, body when changed)`.
///
/// Split out so a caller that needs the body (the monitoring batch) extracts
/// from THIS response instead of fetching the URL a second time.
pub fn http_fetch_if_changed_raw(
    url: &str,
    proxy: Option<&str>,
) -> anyhow::Result<(u16, bool, Option<String>)> {
    guard_url(url)?;
    let agent = http_agent(proxy)?;
    let ck = crate::httpcache::key(proxy, url);
    let validators = crate::httpcache::validators(&ck);
    let first = get_full(&agent, url, validators.as_ref());
    let (status, etag, last_modified, body) = match first {
        Ok(reply) if !should_impersonate(reply.0, &reply.3) => reply,
        other => {
            let extra = validator_headers(validators.as_ref());
            match impersonate_get_headers(url, &extra, proxy) {
                Ok(reply) => {
                    let text = decode_http_text(&reply.body, &reply.content_type);
                    if other.is_err() || !should_impersonate(reply.status, &text) {
                        (
                            reply.status,
                            reply.header("etag").map(str::to_string),
                            reply.header("last-modified").map(str::to_string),
                            text,
                        )
                    } else {
                        other?
                    }
                }
                Err(_) => other?,
            }
        }
    };
    if status == 304 {
        // The origin vouches the stored copy is current.
        crate::httpcache::touch(&ck);
        return Ok((status, false, None));
    }
    // Only a 200 is a page worth remembering; an error status is reported as a
    // change (state unknown, the caller should look) without poisoning the cache.
    let changed = if status == 200 {
        crate::httpcache::store(&ck, etag, last_modified, &body)
    } else {
        true
    };
    Ok((status, changed, Some(body)))
}

fn get_full(
    agent: &ureq::Agent,
    url: &str,
    validators: Option<&(Option<String>, Option<String>)>,
) -> anyhow::Result<(u16, Option<String>, Option<String>, String)> {
    let mut req = browser_req(agent.get(url));
    if let Some((etag, lm)) = validators {
        if let Some(e) = etag {
            req = req.header("If-None-Match", e);
        }
        if let Some(l) = lm {
            req = req.header("If-Modified-Since", l);
        }
    }
    let resp = req.call()?;
    let status = resp.status().as_u16();
    // Headers must be read before the body is consumed.
    let etag = resp
        .headers()
        .get("etag")
        .and_then(|v| v.to_str().ok())
        .map(str::to_string);
    let last_modified = resp
        .headers()
        .get("last-modified")
        .and_then(|v| v.to_str().ok())
        .map(str::to_string);
    let bytes = resp.into_body().read_to_vec()?;
    Ok((
        status,
        etag,
        last_modified,
        String::from_utf8_lossy(&bytes).into_owned(),
    ))
}

/// Form-POST variant of `serp_http_get` for endpoints that must not leak
/// secrets into the URL (2captcha: the API key + proxy credentials would land
/// in access logs / reverse proxies if sent as query params). Same pooled agent
/// + Chrome headers, `application/x-www-form-urlencoded` body.
pub(crate) fn serp_http_post(
    url: &str,
    form: &[(String, String)],
    proxy: Option<&str>,
) -> anyhow::Result<(u16, String)> {
    let first = (|| -> anyhow::Result<(u16, String)> {
        let agent = http_agent(proxy)?;
        let pairs: Vec<(&str, &str)> = form.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
        // send_form consumes by-value tuples (Item = (K, V)), so use into_iter().
        let resp = browser_req(agent.post(url)).send_form(pairs)?;
        let status = resp.status().as_u16();
        let bytes = resp.into_body().read_to_vec()?;
        let text = String::from_utf8_lossy(&bytes).into_owned();
        Ok((status, text))
    })();
    let retry = !matches!(
        &first,
        Ok((status, body)) if !should_impersonate(*status, body)
    );
    if !retry {
        return first;
    }
    let encoded: String = url::form_urlencoded::Serializer::new(String::new())
        .extend_pairs(form.iter().map(|(k, v)| (k.as_str(), v.as_str())))
        .finish();
    if let Ok(reply) = impersonate_request(
        ImpersonateMethod::Post,
        url,
        &[("content-type", "application/x-www-form-urlencoded")],
        Some(&encoded),
        true,
        proxy,
    ) {
        let body = String::from_utf8_lossy(&reply.body).into_owned();
        if first.is_err() || !should_impersonate(reply.status, &body) {
            return Ok((reply.status, body));
        }
    }
    first
}

/// JSON-POST variant of `serp_http_post` — CapSolver's API takes a JSON body
/// and its key must never travel in a query string. Same pooled agent and
/// Chrome headers, so a proxied solve reuses its connection pool.
pub(crate) fn serp_http_post_json(
    url: &str,
    body: &serde_json::Value,
    proxy: Option<&str>,
) -> anyhow::Result<(u16, String)> {
    let payload = body.to_string();
    let first = (|| -> anyhow::Result<(u16, String)> {
        let agent = http_agent(proxy)?;
        let resp = browser_req(agent.post(url).header("content-type", "application/json"))
            .send(payload.clone())?;
        let status = resp.status().as_u16();
        let bytes = resp.into_body().read_to_vec()?;
        Ok((status, String::from_utf8_lossy(&bytes).into_owned()))
    })();
    let retry = !matches!(
        &first,
        Ok((status, text)) if !should_impersonate(*status, text)
    );
    if !retry {
        return first;
    }
    if let Ok(reply) = impersonate_request(
        ImpersonateMethod::Post,
        url,
        &[("content-type", "application/json")],
        Some(&payload),
        true,
        proxy,
    ) {
        let text = String::from_utf8_lossy(&reply.body).into_owned();
        if first.is_err() || !should_impersonate(reply.status, &text) {
            return Ok((reply.status, text));
        }
    }
    first
}

/// Per-proxy agent cache. Building a fresh agent per proxied call threw away
/// the connection pool, so every proxied request paid a new TCP+TLS handshake
/// — the exact cost the shared agent above exists to avoid — and rotation
/// (crate::proxy) multiplied it by the number of exits. Agents are cheap to
/// clone (inner Arc → same pool).
/// ponytail: unbounded map, but the key space is proxy URLs, which is a small
/// finite list, not the URL space.
fn proxy_agents() -> &'static std::sync::Mutex<std::collections::HashMap<String, ureq::Agent>> {
    static AGENTS: std::sync::OnceLock<
        std::sync::Mutex<std::collections::HashMap<String, ureq::Agent>>,
    > = std::sync::OnceLock::new();
    AGENTS.get_or_init(|| std::sync::Mutex::new(std::collections::HashMap::new()))
}

/// Shared ureq agent for the serp helpers: one pooled agent per proxy URL when
/// a proxy is set, otherwise the shared unproxied pool.
fn http_agent(proxy: Option<&str>) -> anyhow::Result<ureq::Agent> {
    // An explicit exit wins and never rotates; otherwise the pool applies. Without
    // this fallback only the callers that resolved `next_proxy()` themselves honoured
    // `WEBRAIN_PROXIES`, so `read`, `batch op=scrape|read` and every engine-level fetch
    // silently went out from the host IP. Per request, not per batch: rotation is the
    // point of the pool.
    let pooled;
    let proxy = match proxy {
        Some(p) => Some(p),
        None => {
            pooled = crate::proxy::next_proxy();
            pooled.as_deref()
        }
    };
    let Some(p) = proxy else {
        return Ok(browser_agent());
    };
    // One lock for lookup-or-insert. Building an agent is in-memory work, and
    // two separate locks let two callers both build an agent for the same proxy.
    let mut agents = proxy_agents().lock().unwrap_or_else(|e| e.into_inner());
    if let Some(a) = agents.get(p) {
        return Ok(a.clone());
    }
    let parsed = ureq::Proxy::new(p)?;
    let agent = ureq::Agent::new_with_config(
        ureq::config::Config::builder()
            .timeout_global(Some(std::time::Duration::from_secs(30)))
            .proxy(Some(parsed))
            .build(),
    );
    agents.insert(p.to_string(), agent.clone());
    Ok(agent)
}

/// No-browser HTTP fetch (browsemind `http_crawl`): GET a URL, return status +
/// visible-ish text. 10-100x faster than browser navigation, zero memory — but no
/// JS/SPA/auth. ponytail: ureq GET → plain text; cap to keep MCP replies small.
/// Reuses the shared pooled agent (keep-alive). JSON responses are NOT truncated
/// so a single probe can reveal a total; text/HTML is capped at 3000 chars.
/// Returns pagination headers (X-Total-Count/Link/Content-Range) when present
/// so an agent can discover `total` in one call instead of boundary-probing.
pub fn http_fetch(url: &str) -> anyhow::Result<Value> {
    http_fetch_capped(url, 3000)
}

/// `http_fetch` through one proxy exit.
///
/// `None` reuses the shared unproxied pool, which is what keeps a caller that
/// names no proxy byte-identical to the pre-proxy behaviour.
pub fn http_fetch_proxied(url: &str, proxy: Option<&str>) -> anyhow::Result<Value> {
    guard_url(url)?;
    http_fetch_capped_proxied(url, 3000, proxy)
}

/// `http_fetch` with a caller-chosen text cap.
///
/// 3000 chars is the right default for a *probe* (cheap, and 3 KB is enough to
/// see whether a page is server-rendered). It is the wrong cap for a caller who
/// intends to **parse** the page: every row past the cap is silently missing and
/// an empty result looks like a valid answer. `max_chars` (0 = no cap) lets one
/// browserless call return the whole body, which is 10-100x cheaper than
/// upgrading to a browser just to read past a truncation.
pub fn http_fetch_capped(url: &str, max_chars: usize) -> anyhow::Result<Value> {
    http_fetch_capped_proxied(url, max_chars, None)
}

/// `http_fetch_capped` through one proxy exit, or the shared pool when `None`.
pub fn http_fetch_capped_proxied(
    url: &str,
    max_chars: usize,
    proxy: Option<&str>,
) -> anyhow::Result<Value> {
    guard_url(url)?;
    // The pure-Rust pooled ureq agent is the fast common path. Only a classified
    // WAF gate escalates to the BoringSSL Chrome-fingerprinted wreq client; a
    // transport error or ordinary status keeps its existing behaviour.
    match http_fetch_capped_ureq(url, max_chars, proxy) {
        Ok(v) => Ok(v),
        Err(e) => match http_fetch_capped_wreq(url, max_chars, proxy) {
            Ok(v) => Ok(v),
            Err(_) => Err(e),
        },
    }
}

fn fetch_pagination_headers<'a>(
    mut get: impl FnMut(&str) -> Option<&'a str>,
) -> Vec<(String, String)> {
    ["x-total-count", "link", "content-range", "x-next-page"]
        .into_iter()
        .filter_map(|name| get(name).map(|val| (name.to_string(), val.to_string())))
        .collect()
}

fn extra_gate_kind(body: &str) -> Option<&'static str> {
    let lower = body.to_ascii_lowercase();
    // Baidu BIOC answers 200 with its own verification shell instead of a
    // Cloudflare-style non-2xx; the title/host is the reliable signal.
    if body.contains("安全验证码-独立验证")
        || body.contains("百度安全验证")
        || lower.contains("bioc-static.cdn.bcebos.com")
        || lower.contains("wappass.baidu.com")
    {
        return Some("baidu_bioc");
    }
    // Yandex SmartCaptcha "Verification" / "Are you not a robot?" interstitials.
    // Keep the captcha marker so an ordinary page titled Verification is not
    // misclassified.
    if lower.contains("are you not a robot") {
        return Some("yandex_smartcaptcha");
    }
    if lower.contains("<title>verification</title>")
        && (lower.contains("showcaptcha")
            || lower.contains("tmgrdfrend")
            || lower.contains("captcha"))
    {
        return Some("yandex_smartcaptcha");
    }
    None
}

/// WAF gate detection shared by the ureq fetch path, the wreq escalation and the
/// HTML extract/autoschema error path: Cloudflare-style classifier first, then
/// the HTTP-200 challenge shells that Baidu BIOC and Yandex SmartCaptcha use.
pub(crate) fn classify_gate(status: u16, cf_mitigated: Option<&str>, body: &str) -> Option<String> {
    crate::browser::classify_http_gate(status, cf_mitigated, body)
        .or_else(|| extra_gate_kind(body).map(str::to_string))
}

/// A SERP/API reply worth retrying with the Chrome-fingerprinted client:
/// an anti-bot shell (even on HTTP 200), or an explicit WAF throttle.
fn should_impersonate(status: u16, body: &str) -> bool {
    status != 304
        && (classify_gate(status, None, body).is_some() || matches!(status, 403 | 429 | 503))
}

fn validator_headers(
    validators: Option<&(Option<String>, Option<String>)>,
) -> Vec<(&'static str, &str)> {
    let mut headers = Vec::new();
    if let Some((etag, last_modified)) = validators {
        if let Some(e) = etag.as_deref() {
            headers.push(("If-None-Match", e));
        }
        if let Some(l) = last_modified.as_deref() {
            headers.push(("If-Modified-Since", l));
        }
    }
    headers
}

/// Decode a wreq reply into the `(status, body)` shape the SERP helpers return.
fn impersonated_status_text(reply: &ImpersonatedReply) -> (u16, String) {
    (
        reply.status,
        decode_http_text(&reply.body, &reply.content_type),
    )
}

fn finish_http_fetch(
    url: &str,
    max_chars: usize,
    status: u16,
    content_type: &str,
    cf_mitigated: Option<&str>,
    headers: Vec<(String, String)>,
    text: String,
) -> anyhow::Result<Value> {
    if let Some(kind) = classify_gate(status, cf_mitigated, &text) {
        anyhow::bail!(
            "challenge: {kind} (HTTP {status}) - an anti-bot gate, not content; retry with navigate on real Chrome + a persistent profile"
        );
    }
    if !(200..300).contains(&status) {
        anyhow::bail!("http status: {status}");
    }
    let full_len = text.len();
    let is_json = content_type.contains("json") || text.trim_start().starts_with(['{', '[']);
    let out_text = if is_json || max_chars == 0 {
        text
    } else {
        text.chars().take(max_chars).collect::<String>()
    };
    let truncated = out_text.len() < full_len;
    let mut v = json!({
        "url": url,
        "status": status,
        "content_type": content_type,
        "text": out_text,
        "bytes": full_len,
        "truncated": truncated,
    });
    if !headers.is_empty() {
        let hdrs: serde_json::Map<String, Value> = headers
            .into_iter()
            .map(|(k, v)| (k, Value::String(v)))
            .collect();
        v["headers"] = Value::Object(hdrs);
    }
    Ok(v)
}

fn http_fetch_capped_ureq(
    url: &str,
    max_chars: usize,
    proxy: Option<&str>,
) -> anyhow::Result<Value> {
    // Status as data, not as a ureq error: the block page's status AND body are
    // what tell a caller "this is an anti-bot gate" instead of "http status: 403".
    let resp = browser_req(http_agent(proxy)?.get(url))
        .config()
        .http_status_as_error(false)
        .build()
        .call()?;
    let status = resp.status().as_u16();
    let content_type = resp
        .headers()
        .get("content-type")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_string();
    let cf_mitigated = resp
        .headers()
        .get("cf-mitigated")
        .and_then(|v| v.to_str().ok())
        .map(str::to_string);
    let headers =
        fetch_pagination_headers(|name| resp.headers().get(name).and_then(|v| v.to_str().ok()));
    let text = http_body_text(resp, &content_type)?;
    finish_http_fetch(
        url,
        max_chars,
        status,
        &content_type,
        cf_mitigated.as_deref(),
        headers,
        text,
    )
}

fn http_fetch_capped_wreq(
    url: &str,
    max_chars: usize,
    proxy: Option<&str>,
) -> anyhow::Result<Value> {
    let reply = impersonate_get(url, None, proxy)?;
    let headers = fetch_pagination_headers(|name| reply.header(name));
    let text = decode_http_text(&reply.body, &reply.content_type);
    finish_http_fetch(
        url,
        max_chars,
        reply.status,
        &reply.content_type,
        reply.header("cf-mitigated"),
        headers,
        text,
    )
}

/// Fetch a URL's FULL body, with status and content-type.
///
/// No truncation, unlike `http_fetch`: every caller here needs the whole
/// document. A schema parsed from a 3000-char prefix would return zero rows on
/// nearly every real page -- silently, since an empty result is a valid answer
/// and nothing would look broken.
fn http_get_full(url: &str, proxy: Option<&str>) -> anyhow::Result<(u16, String, String)> {
    http_get_accept(url, None, proxy)
}

/// `http_get_full` with a caller-chosen `Accept` header.
///
/// `None` keeps the browser header set exactly as every other HTTP path sends
/// it. A caller that passes one is negotiating a representation: content
/// negotiation is only honest if the request says what it accepts, and the
/// browser default (`text/html,...`) would make a server send HTML even when it
/// has markdown for that URL.
/// A non-2xx HTML reply for the schema/autoschema paths: a classified gate is
/// named (the caller can re-route to real Chrome), any other status keeps the
/// old `http status: NNN` error instead of returning zero rows as success.
fn html_gate_error(status: u16, body: &str) -> Option<anyhow::Error> {
    if let Some(kind) = classify_gate(status, None, body) {
        return Some(anyhow::anyhow!(
            "challenge: {kind} (HTTP {status}) - an anti-bot gate, not content; retry with navigate on real Chrome + a persistent profile"
        ));
    }
    (!(200..300).contains(&status)).then(|| anyhow::anyhow!("http status: {status}"))
}
pub fn http_get_accept(
    url: &str,
    accept: Option<&str>,
    proxy: Option<&str>,
) -> anyhow::Result<(u16, String, String)> {
    guard_url(url)?;
    let (status, content_type, body) = match http_get_accept_ureq(url, accept, proxy) {
        Ok(reply) => reply,
        Err(e) => {
            // A transport/DNS/timeout error from ureq can be the WAF tarpitting
            // the plain TLS client (or a transient resolver failure); give the
            // Chrome-fingerprinted client one attempt before surfacing it.
            if let Ok(reply) = impersonate_get(url, accept, proxy) {
                let body = decode_http_text(&reply.body, &reply.content_type);
                if classify_gate(reply.status, reply.header("cf-mitigated"), &body).is_none()
                    && (200..300).contains(&reply.status)
                {
                    return Ok((reply.status, reply.content_type, body));
                }
            }
            return Err(e);
        }
    };
    // Headers alone cannot impersonate Chrome's TLS/HTTP2 signature. When the
    // pooled ureq reply is a classified WAF gate (or a redirect/error the WAF
    // returns instead of the negotiated body), retry once with wreq's BoringSSL
    // Chrome-145 fingerprint before handing the reply to the caller.
    let gate = classify_gate(status, None, &body);
    if gate.is_some() || !(200..300).contains(&status) {
        if let Ok(reply) = impersonate_get(url, accept, proxy) {
            let body = decode_http_text(&reply.body, &reply.content_type);
            if classify_gate(reply.status, reply.header("cf-mitigated"), &body).is_none()
                && (200..300).contains(&reply.status)
            {
                return Ok((reply.status, reply.content_type, body));
            }
        }
    }
    Ok((status, content_type, body))
}

fn http_get_accept_ureq(
    url: &str,
    accept: Option<&str>,
    proxy: Option<&str>,
) -> anyhow::Result<(u16, String, String)> {
    // Same rule as every other HTTP path: an explicit exit wins, and the agent
    // pool keeps one keep-alive connection per proxy instead of one per call.
    let mut req = browser_req(http_agent(proxy)?.get(url));
    if let Some(a) = accept {
        req = req.header("accept", a);
    }
    // A 4xx/5xx is data here: `read` must be able to say "403, here is the block
    // page" instead of collapsing it into a transport error.
    let resp = req.config().http_status_as_error(false).build().call()?;
    let status = resp.status().as_u16();
    let content_type = resp
        .headers()
        .get("content-type")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_string();
    let body = http_body_text(resp, &content_type)?;
    Ok((status, content_type, body))
}

/// `http_fetch` with a CSS schema applied to the full body.
///
/// No browser and no "current page", which is what makes it safe on the shared
/// pool: the caller names the URL, so there is nothing to attribute to a
/// previous tenant.
pub fn http_fetch_extract(
    url: &str,
    base_selector: &str,
    fields: &[Value],
    proxy: Option<&str>,
) -> anyhow::Result<Value> {
    let (status, content_type, html) = http_get_full(url, proxy)?;
    // A gate body is not data: the anti-bot classifier came from main, and the
    // monitoring split below must not bypass it.
    if let Some(e) = html_gate_error(status, &html) {
        return Err(e);
    }
    let mut v = extract_doc(url, &html, base_selector, fields);
    v["status"] = json!(status);
    v["content_type"] = json!(content_type);
    Ok(v)
}

/// The extraction half of `http_fetch_extract`, split out so a caller that
/// already has the body (the monitoring batch) does not fetch it twice.
fn extract_doc(url: &str, html: &str, base_selector: &str, fields: &[Value]) -> Value {
    let rows = extract_fields(html, base_selector, fields);
    json!({
        "url": url,
        "title": title_of(html),
        "rows": rows.len(),
        "data": rows,
        "bytes": html.len(),
    })
}

/// The document's `<title>`, or "" — the cheapest "which page did I read" signal,
/// and the only challenge/consent hint an HTTP reply can carry.
pub(crate) fn title_of(html: &str) -> String {
    scraper::Html::parse_document(html)
        .select(&match scraper::Selector::parse("title") {
            Ok(s) => s,
            Err(_) => return String::new(),
        })
        .next()
        .map(|e| e.text().collect::<String>().trim().to_string())
        .unwrap_or_default()
}

/// Propose CSS schemas for a page, browserlessly.
///
/// The same job `webrain_autoschema` does, answering in its shape
/// (`{"selector", "count"}`): count repeated containers and offer the most common
/// as candidate base selectors. Browserless is the whole point -- autoschema is
/// the step that spares a caller from inventing a selector, so having it require
/// a private browser made it unavailable to exactly the callers who need it.
pub fn autoschema_candidates(html: &str, min_occurrences: usize) -> Vec<Value> {
    let doc = scraper::Html::parse_document(html);
    let sel = match scraper::Selector::parse("div[class],li,tr,article,section") {
        Ok(s) => s,
        Err(_) => return Vec::new(),
    };
    let mut counts: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
    let mut rich: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
    for el in doc.select(&sel) {
        let mut key = el.value().name().to_lowercase();
        for class in el
            .value()
            .attr("class")
            .unwrap_or("")
            .split_whitespace()
            .take(2)
        {
            key.push('.');
            key.push_str(&css_escape_ident(class));
        }
        *counts.entry(key.clone()).or_insert(0) += 1;
        // A product/article card carries at least two independent leaf texts
        // (title + price/date); a nav `li` or layout `div` carries one. Counting
        // that is the cheap discriminator between a result container and chrome.
        if leaf_text_count(&el) >= 2 {
            *rich.entry(key).or_insert(0) += 1;
        }
    }
    let mut hits: Vec<(String, usize)> = counts
        .into_iter()
        .filter(|(_, n)| *n >= min_occurrences)
        .collect();
    // Richness first, then a named container, then raw count.
    //
    // Count alone is wrong (measured on books.toscrape.com: bare `li` repeats 52
    // times and buried `article.product_pod` at 20). Classed-first alone still
    // proposes an empty named shell when a bare tag is the real container. A
    // candidate whose repeats carry >=2 leaf texts is the one extraction can use;
    // the classed flag then breaks ties toward the named container, and the
    // selector string keeps the order stable across runs.
    hits.sort_by(|a, b| {
        let a_rich = rich.get(&a.0).copied().unwrap_or(0);
        let b_rich = rich.get(&b.0).copied().unwrap_or(0);
        let a_classed = a.0.contains('.');
        let b_classed = b.0.contains('.');
        b_rich
            .cmp(&a_rich)
            .then_with(|| b_classed.cmp(&a_classed))
            .then_with(|| b.1.cmp(&a.1))
            .then_with(|| a.0.cmp(&b.0))
    });
    hits.truncate(8);
    hits.into_iter()
        .map(|(selector, count)| {
            let rich = rich.get(&selector).copied().unwrap_or(0);
            json!({"selector": selector, "count": count, "rich": rich})
        })
        .collect()
}

/// Number of leaf elements with non-empty text under `el` (see the richness note
/// in `autoschema_candidates`). Capped: a big wrapper need not walk thousands of
/// nodes to prove it carries content.
fn leaf_text_count(el: &scraper::ElementRef<'_>) -> usize {
    let mut n = 0;
    // `descendent_elements`/`child_elements`, NOT the ego-tree node iterators:
    // node children include text nodes, so `<h3>P</h3>` looked non-leaf.
    for node in el.descendent_elements() {
        if node.child_elements().next().is_none()
            && !node.text().collect::<String>().trim().is_empty()
        {
            n += 1;
            if n >= 2 {
                break;
            }
        }
    }
    n
}

/// Inner HTML of the FIRST element matching `sel`, truncated to `max` chars.
///
/// Why this exists: the step autoschema cannot do is authoring FIELD selectors,
/// and that needs a text LLM, which needs to SEE one record. A whole page is a
/// wasteful prompt and the visible text is useless (no tags). One container's
/// markup is a few KB and is exactly the context needed to write selectors that
/// match. Truncation is the prompt budget, not a correctness boundary.
fn sample_html(html: &str, sel: &str, max: usize) -> Option<String> {
    let doc = scraper::Html::parse_document(html);
    let sel = scraper::Selector::parse(sel).ok()?;
    let el = doc.select(&sel).next()?;
    Some(el.inner_html().chars().take(max).collect())
}

/// Candidate schemas for a URL, fetched browserlessly.
///
/// `sample` is the top candidate's markup -- see `sample_html`. It is what
/// turns "where are the rows" into "here is what a row looks like", the input
/// the schema compiler needs.
pub fn http_fetch_autoschema(
    url: &str,
    min_occurrences: usize,
    proxy: Option<&str>,
) -> anyhow::Result<Value> {
    let (status, content_type, html) = http_get_full(url, proxy)?;
    if let Some(e) = html_gate_error(status, &html) {
        return Err(e);
    }
    let (candidates, diagnosis) = autoschema_report(&html, min_occurrences);
    let sample = candidates
        .first()
        .and_then(|c| c["selector"].as_str())
        .and_then(|s| sample_html(&html, s, 6000));
    Ok(json!({
        "url": url,
        "status": status,
        "content_type": content_type,
        "candidates": candidates,
        "diagnosis": diagnosis,
        "sample": sample,
        "bytes": html.len(),
    }))
}

/// `autoschema_candidates` plus the reason it came back empty.
///
/// An empty candidate list used to be indistinguishable from a broken tool: the
/// reply said `[]` and the caller could not tell a page with one card from a
/// selector miss. The diagnosis costs one extra parse and runs only on that path.
pub fn autoschema_report(html: &str, min_occurrences: usize) -> (Vec<Value>, Value) {
    let candidates = autoschema_candidates(html, min_occurrences);
    if !candidates.is_empty() {
        return (candidates, json!({"reason": "ok"}));
    }
    let sel = scraper::Selector::parse("div[class],li,tr,article,section").ok();
    let mut containers = 0usize;
    let mut best = 0usize;
    if let Some(sel) = sel {
        let doc = scraper::Html::parse_document(html);
        let mut counts: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
        for el in doc.select(&sel) {
            *counts.entry(el.value().name().to_lowercase()).or_insert(0) += 1;
        }
        containers = counts.values().sum();
        best = counts.values().copied().max().unwrap_or(0);
    }
    let reason = if containers == 0 {
        "no_candidate_containers"
    } else if best < min_occurrences {
        "too_few_repeats"
    } else {
        "no_fields"
    };
    (
        candidates,
        json!({
            "reason": reason,
            "min_occurrences": min_occurrences,
            "best_repeat": best,
            "containers": containers,
        }),
    )
}

#[cfg(test)]
mod autoschema_report_tests {
    use super::autoschema_report;

    #[test]
    fn an_empty_answer_names_why() {
        let (cards, diag) = autoschema_report(r#"<div class="card"><h2>One</h2></div>"#, 3);
        assert!(cards.is_empty());
        assert_eq!(diag["reason"], "too_few_repeats");
        assert_eq!(diag["best_repeat"], 1);

        let (none, diag) = autoschema_report("<p>plain</p>", 3);
        assert!(none.is_empty());
        assert_eq!(diag["reason"], "no_candidate_containers");

        let repeated = r#"<div class="card">x</div>"#.repeat(3);
        let (found, diag) = autoschema_report(&repeated, 3);
        assert!(!found.is_empty());
        assert_eq!(diag["reason"], "ok");
    }
}

#[cfg(test)]
mod autoschema_tests {
    use super::*;

    /// Richness (>=2 leaf texts per repeat) outranks a more-repeated bare nav
    /// tag: count-only buried the product container under list chrome.
    #[test]
    fn richness_outranks_a_bare_repeated_tag() {
        let cards: String = (0..3)
            .map(|i| format!(r#"<div class="card"><h3>Product {i}</h3><span>${i}</span></div>"#))
            .collect();
        let nav: String = (0..10)
            .map(|i| format!("<li><a>nav {i}</a></li>"))
            .collect();
        let html = format!("<html><body><ul>{nav}</ul><section>{cards}</section></body></html>");
        let found = super::autoschema_candidates(&html, 3);
        assert!(
            found[0]["selector"].as_str().unwrap().contains("card"),
            "{found:?}"
        );
        assert_eq!(found[0]["rich"], json!(3));
        let rows = super::extract_fields(
            &html,
            found[0]["selector"].as_str().unwrap(),
            &[
                json!({"name": "title", "selector": "h3"}),
                json!({"name": "price", "selector": "span"}),
            ],
        );
        assert_eq!(rows.len(), 3);
    }

    /// The candidate a caller is handed must be a selector that actually selects
    /// something, so this checks the proposal ROUND-TRIPS through extraction
    /// rather than just asserting a string.
    #[test]
    fn proposes_the_repeated_container_that_extraction_then_uses() {
        let html = r#"<div class="wrap">
            <article class="card x"><h2>One</h2></article>
            <article class="card x"><h2>Two</h2></article>
            <article class="card x"><h2>Three</h2></article>
        </div>"#;
        let found = autoschema_candidates(html, 3);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0]["selector"], json!("article.card.x"));
        assert_eq!(found[0]["count"], json!(3));

        // Round-trip: feed the proposal straight back into extraction.
        let fields = json!([{"name": "title", "selector": "h2"}]);
        let rows = extract_fields(html, "article.card.x", fields.as_array().unwrap());
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[0]["title"], json!("One"));
    }

    /// Below the threshold nothing is proposed -- a one-off container is not a
    /// pattern, and offering it would send a caller down a dead end.
    #[test]
    fn proposes_nothing_below_the_occurrence_threshold() {
        let html = r#"<article class="card"><h2>Only one</h2></article>"#;
        assert!(autoschema_candidates(html, 3).is_empty());
    }

    /// The sample must be ONE container's markup, not the page: it is the whole
    /// context a model gets when it writes field selectors, so page chrome in it
    /// is a wrong answer waiting to be written.
    #[test]
    fn sample_is_one_container_not_the_page() {
        let html = r#"<html><body><div class="noise">junk</div>
            <article class="card"><h2>One</h2><span class="p">5</span></article>
            <article class="card"><h2>Two</h2><span class="p">6</span></article>
        </body></html>"#;
        let s = sample_html(html, "article.card", 6000).expect("a sample");
        assert!(s.contains("<h2>One</h2>"), "sample = {s}");
        assert!(!s.contains("junk"), "sample = {s}");
        // Only the FIRST record, so the prompt cannot show two records and
        // invite a selector that matches the pair rather than the item.
        assert!(!s.contains("<h2>Two</h2>"), "sample = {s}");
        // Truncation is a prompt budget, not a correctness boundary.
        assert_eq!(
            sample_html(html, "article.card", 10)
                .unwrap()
                .chars()
                .count(),
            10
        );
        // An unparsable selector is "no sample", never a panic.
        assert!(sample_html(html, "article.card >", 100).is_none());
    }

    /// Equal counts must come back in a stable order, or the same page proposes
    /// different schemas on different runs.
    #[test]
    fn ties_are_ordered_stably() {
        let html = r#"<ul><li class="a">1</li><li class="b">2</li></ul>"#;
        let first = autoschema_candidates(html, 1);
        let second = autoschema_candidates(html, 1);
        assert_eq!(first, second);
        assert_eq!(first[0]["selector"], json!("li.a"));
    }

    /// Live network test. Not run by default -- a unit suite must not need the
    /// internet -- so run it explicitly:
    ///
    /// `cargo test -p webrain-core --lib live_autoschema -- --ignored --nocapture`
    ///
    /// This is the whole claim in one place, against real HTML: fetch the FULL
    /// body (not a 3000-char probe), propose a schema, then feed the proposal
    /// back and get rows. One request, deliberately.
    #[test]
    #[ignore]
    fn live_autoschema_then_extract_on_a_real_page() {
        // books.toscrape.com is a static catalogue published for scraping
        // practice: a fair target, and stable enough to assert on.
        let (status, _, html) =
            http_get_full("https://books.toscrape.com/", None).expect("live fetch should succeed");
        println!("status = {status}, bytes = {}", html.len());
        assert_eq!(status, 200);
        // The core risk this whole feature exists around: `http_fetch` would have
        // handed us 3000 chars, and every selector below would have found nothing.
        assert!(
            html.len() > 3000,
            "must be the full body, not the truncated probe"
        );

        let candidates = autoschema_candidates(&html, 5);
        println!("candidates = {candidates:#?}");
        assert!(
            !candidates.is_empty(),
            "a catalogue page must expose a repeated container"
        );

        // Round-trip: use the proposal the engine made, not a hardcoded selector.
        let best = candidates[0]["selector"].as_str().unwrap().to_string();
        let fields = json!([
            {"name": "title", "selector": "h3 a", "type": "attr", "attr": "title"},
            {"name": "price", "selector": ".price_color"},
            {"name": "link", "selector": "h3 a", "type": "attr", "attr": "href"}
        ]);
        let rows = extract_fields(&html, &best, fields.as_array().unwrap());
        println!("selector = {best}, rows = {}", rows.len());
        println!("first row = {:#?}", rows.first());
        assert!(rows.len() >= 5, "the proposed selector should yield rows");
        // A proposal that selects containers but extracts nothing is not a
        // schema, so require real values on a real page.
        assert!(rows[0]["title"].is_string(), "title should be extracted");
        assert!(rows[0]["price"].is_string(), "price should be extracted");
        // Codepoints, not the rendered string: a console re-encodes to its own
        // codepage, so a correct `£` and a double-decoded `Â£` can print alike.
        // Correct is [163, 53, ...] (£); a latin-1 mis-decode starts [194, 163].
        println!(
            "price codepoints = {:?}",
            rows[0]["price"]
                .as_str()
                .unwrap()
                .chars()
                .map(|c| c as u32)
                .collect::<Vec<_>>()
        );
    }
}

/// Discover crawlable URLs from the site's sitemap (spider-rs `crawl_sitemap` /
/// `SitemapSpider`). Flow: robots.txt `Sitemap:` → sitemap_index.xml
/// (or the URL given directly) → leaf sitemaps → every `<loc>`. Uses the pooled
/// HTTP agent (no browser), zero new deps — regex `<loc>` parse, sitemap XML is
/// simple enough. ponytail: no XML parser, `<loc>` regex is correct on the
/// sitemap format; if a server serves a nonstandard sitemap, it yields fewer
/// URLs, the agent falls back to crawl.
/// Returns a JSON object: {urls: [...], sources: [fetched sitemap urls], error?}.
/// Fetch one page over the pooled HTTP agent and return its http(s) links.
/// This is the browserless half of a link-only crawl: one GET, `scraper` for
/// `<a>/<area>`, no tab, no JS, no wait. Relative URLs are resolved against the
/// page URL; duplicates are removed in page order.
pub fn fetch_links_http(url: &str) -> anyhow::Result<Vec<String>> {
    // One shared path: ureq first, wreq Chrome-145 escalation on a classified
    // WAF gate, then parse links from the winning body.
    let (status, _content_type, body) = http_get_accept(url, None, None)?;
    if !(200..400).contains(&status) {
        anyhow::bail!("GET {url} -> {status}");
    }
    if let Some(e) = html_gate_error(status, &body) {
        return Err(e);
    }
    parse_links_from_html(&body, url)
}

/// Links in an already-fetched HTML document — the parsing half of
/// `fetch_links_http`, shared with the render-if-needed crawl which already has
/// the body and must not fetch it twice.
/// One GET with the crawl's own pooled agent — status, the origin's
/// `Retry-After` (seconds; an HTTP-date answer is not parsed, the caller falls
/// back to the shared backoff), and the body.
///
/// Deliberately NOT `serp_http_get`: that one consults the persistent HTTP cache
/// and its retry loop, while a crawl has its own cache (`cache_dir`) and retry
/// policy. Sharing it made a crawl able to sit in another subsystem's backoff.
/// One browserless HTTP reply: status, `Retry-After` (seconds), content type,
/// raw body, and the anti-bot gate classified from status/headers/text.
type HttpBodyReply = (u16, Option<u64>, String, Vec<u8>, Option<String>);

fn http_get_body(url: &str) -> anyhow::Result<HttpBodyReply> {
    let first = (|| -> anyhow::Result<HttpBodyReply> {
        let agent = http_agent(None)?;
        let resp = browser_req(agent.get(url))
            .config()
            .http_status_as_error(false)
            .build()
            .call()?;
        let status = resp.status().as_u16();
        // RFC 9110 §10.2.3: delta-seconds is the common form; a date is legal too and
        // is left to the caller's backoff rather than mis-parsed as 0.
        let retry_after = resp
            .headers()
            .get("retry-after")
            .and_then(|v| v.to_str().ok())
            .and_then(|s| s.trim().parse::<u64>().ok());
        let content_type = resp
            .headers()
            .get("content-type")
            .and_then(|v| v.to_str().ok())
            .unwrap_or("")
            .to_string();
        let cf_mitigated = resp
            .headers()
            .get("cf-mitigated")
            .and_then(|v| v.to_str().ok())
            .map(str::to_string);
        // Bytes, not text: a PDF must reach the extractor un-mangled. Only a textual
        // body is decoded for gate classification (a gate marker in binary noise is
        // meaningless).
        let bytes = resp
            .into_body()
            .into_with_config()
            .limit(MAX_HTTP_BODY)
            .read_to_vec()?;
        let gate_body = if is_textual_content_type(&content_type) {
            decode_http_text(&bytes, &content_type)
        } else {
            String::new()
        };
        let gate = classify_gate(status, cf_mitigated.as_deref(), &gate_body);
        Ok((status, retry_after, content_type, bytes, gate))
    })();
    if let Ok(first_reply) = &first {
        // A non-gate reply belongs to the caller's own status policy: the crawl
        // needs 429 + Retry-After to schedule its retry instead of being
        // replaced by a second request here.
        if first_reply.4.is_none() {
            return first;
        }
    }
    if let Ok(reply) = impersonate_get(url, None, None) {
        let retry_after = reply
            .header("retry-after")
            .and_then(|s| s.trim().parse::<u64>().ok());
        let content_type = reply.content_type.clone();
        let gate_body = if is_textual_content_type(&content_type) {
            decode_http_text(&reply.body, &content_type)
        } else {
            String::new()
        };
        let gate = classify_gate(reply.status, reply.header("cf-mitigated"), &gate_body);
        if gate.is_none() {
            return Ok((reply.status, retry_after, content_type, reply.body, None));
        }
    }
    first
}

/// `rel=canonical` target, resolved against the page URL. Only http(s); a
/// canonical on another host is still returned (the fold checks the domain).
pub fn canonical_href(html: &str, base_url: &str) -> Option<String> {
    let doc = scraper::Html::parse_document(html);
    let sel = scraper::Selector::parse("link[rel][href]").ok()?;
    let base = url::Url::parse(base_url).ok()?;
    for el in doc.select(&sel) {
        let is_canonical = el
            .value()
            .attr("rel")
            .unwrap_or("")
            .split_whitespace()
            .any(|r| r.eq_ignore_ascii_case("canonical"));
        if !is_canonical {
            continue;
        }
        let Some(href) = el.value().attr("href") else {
            continue;
        };
        let Ok(u) = base.join(href) else {
            continue;
        };
        if matches!(u.scheme(), "http" | "https") {
            return Some(u.to_string());
        }
    }
    None
}

/// Does the page ask not to be indexed (`meta robots/googlebot noindex`)? The
/// crawl still fetches it for its links, but the row is counted, not silently
/// promoted as a result.
pub fn meta_noindex(html: &str) -> bool {
    let Ok(sel) = scraper::Selector::parse("meta[name][content]") else {
        return false;
    };
    let doc = scraper::Html::parse_document(html);
    doc.select(&sel).any(|el| {
        let name = el.value().attr("name").unwrap_or("");
        let is_robots =
            name.eq_ignore_ascii_case("robots") || name.eq_ignore_ascii_case("googlebot");
        is_robots
            && el
                .value()
                .attr("content")
                .unwrap_or("")
                .split(',')
                .any(|t| t.trim().eq_ignore_ascii_case("noindex"))
    })
}

/// Links, `rel=canonical`, and `meta robots noindex` from ONE document parse.
///
/// The crawl used to parse the same DOM three times per page (links, canonical,
/// noindex). One parse is the cheapest large win on big HTML, and it keeps the
/// three answers consistent (the same `<base href>` resolves all of them).
pub fn parse_html_facts(html: &str, page_url: &str) -> (Vec<String>, Option<String>, bool) {
    let doc = scraper::Html::parse_document(html);
    let mut base = url::Url::parse(page_url).ok();
    if let Some(base) = base.as_mut()
        && let Ok(bsel) = scraper::Selector::parse("base[href]")
        && let Some(el) = doc.select(&bsel).next()
        && let Some(href) = el.value().attr("href")
        && let Ok(b) = base.join(href)
    {
        *base = b;
    }
    let mut canonical = None;
    if let Ok(sel) = scraper::Selector::parse("link[rel][href]") {
        for el in doc.select(&sel) {
            let is_canonical = el
                .value()
                .attr("rel")
                .unwrap_or("")
                .split_whitespace()
                .any(|r| r.eq_ignore_ascii_case("canonical"));
            if !is_canonical {
                continue;
            }
            let (Some(href), Some(base)) = (el.value().attr("href"), base.as_ref()) else {
                continue;
            };
            if let Ok(u) = base.join(href)
                && matches!(u.scheme(), "http" | "https")
            {
                canonical = Some(u.to_string());
                break;
            }
        }
    }
    let noindex = scraper::Selector::parse("meta[name][content]")
        .ok()
        .is_some_and(|sel| {
            doc.select(&sel).any(|el| {
                let name = el.value().attr("name").unwrap_or("");
                let is_robots =
                    name.eq_ignore_ascii_case("robots") || name.eq_ignore_ascii_case("googlebot");
                is_robots
                    && el
                        .value()
                        .attr("content")
                        .unwrap_or("")
                        .split(',')
                        .any(|t| t.trim().eq_ignore_ascii_case("noindex"))
            })
        });
    let mut links = Vec::new();
    if let Some(base) = base.as_ref()
        && let Ok(sel) = scraper::Selector::parse("a[href], area[href]")
    {
        let mut seen = std::collections::HashSet::new();
        for el in doc.select(&sel) {
            let Some(href) = el.value().attr("href").map(str::trim) else {
                continue;
            };
            if href.is_empty() || href.starts_with('#') || href.starts_with("javascript:") {
                continue;
            }
            let Ok(u) = base.join(href) else { continue };
            if !matches!(u.scheme(), "http" | "https") {
                continue;
            }
            let s = u.to_string();
            if seen.insert(s.clone()) {
                links.push(s);
            }
        }
    }
    (links, canonical, noindex)
}

pub fn parse_links_from_html(body: &str, base_url: &str) -> anyhow::Result<Vec<String>> {
    let doc = scraper::Html::parse_document(body);
    let sel = scraper::Selector::parse("a[href], area[href]")
        .map_err(|e| anyhow::anyhow!("link selector: {e}"))?;
    let mut base = url::Url::parse(base_url)?;
    // HTML `<base href>` changes resolution for every relative link on the page.
    // The browser path gets this from `document.baseURI`; the HTTP path used to
    // ignore it, so a legacy site with `<base href="/app/">` resolved every link
    // one directory too high and the crawl 404'd the whole surface.
    if let Ok(bsel) = scraper::Selector::parse("base[href]")
        && let Some(el) = doc.select(&bsel).next()
        && let Some(href) = el.value().attr("href")
        && let Ok(b) = base.join(href)
    {
        base = b;
    }
    let mut out = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for el in doc.select(&sel) {
        let Some(href) = el.value().attr("href").map(str::trim) else {
            continue;
        };
        if href.is_empty() || href.starts_with('#') || href.starts_with("javascript:") {
            continue;
        }
        let Ok(u) = base.join(href) else { continue };
        if u.scheme() != "http" && u.scheme() != "https" {
            continue;
        }
        let s = u.to_string();
        if seen.insert(s.clone()) {
            out.push(s);
        }
    }
    Ok(out)
}

/// Decode the five XML entities a `<loc>` can carry. A sitemap is XML: a query
/// string in a URL is `&amp;` on the wire, and using it verbatim fetched (or
/// seeded) a URL that does not exist.
fn xml_unescape(s: &str) -> String {
    s.replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
}

/// `<loc>` values from a sitemap document. XML-escaped (`&amp;`) and CDATA
/// forms are both legal; the old raw split used each verbatim as a URL.
fn sitemap_locs(xml: &str) -> Vec<String> {
    xml.split("<loc>")
        .skip(1)
        .filter_map(|s| s.split("</loc>").next())
        .map(|raw| {
            let t = raw.trim();
            match t
                .strip_prefix("<![CDATA[")
                .and_then(|v| v.strip_suffix("]]>"))
            {
                Some(inner) => inner.trim().to_string(),
                None => xml_unescape(t),
            }
        })
        .filter(|s| !s.is_empty())
        .collect()
}

/// Discover the site's whole URL inventory (`mode=sitemap`).
pub fn sitemap_urls(start_url: &str, proxy: Option<&str>) -> anyhow::Result<Value> {
    sitemap_urls_limited(start_url, proxy, None)
}

/// `sitemap_urls` with a cap on the collected inventory. The seed path passes
/// `max_pages`: without it a publisher sitemap index is walked and 100k+ URLs are
/// materialised in memory before a 20-page crawl even starts (the call looks hung).
pub fn sitemap_urls_limited(
    start_url: &str,
    proxy: Option<&str>,
    limit: Option<usize>,
) -> anyhow::Result<Value> {
    let limit = limit.filter(|l| *l > 0);
    // A closure, not a nested fn: it needs the exit, and `http_agent` pools one
    // agent per proxy URL so the whole sitemap walk reuses one connection.
    let get_text = |url: &str| -> anyhow::Result<String> {
        guard_url(url)?;
        let first = (|| -> anyhow::Result<(u16, Vec<u8>)> {
            let resp = browser_req(http_agent(proxy)?.get(url))
                .config()
                .http_status_as_error(false)
                .build()
                .call()?;
            let status = resp.status().as_u16();
            let bytes = resp
                .into_body()
                .into_with_config()
                .limit(MAX_HTTP_BODY)
                .read_to_vec()?;
            Ok((status, bytes))
        })();
        let bytes = match first {
            Ok((status, bytes)) if (200..300).contains(&status) => bytes,
            other => match impersonate_get_headers(url, &[], proxy) {
                Ok(reply) if (200..300).contains(&reply.status) => reply.body,
                _ => match other {
                    Ok((status, _)) => return Err(anyhow::anyhow!("GET {url} -> {status}")),
                    Err(e) => return Err(e),
                },
            },
        };
        // Several generators publish `sitemap1.xml.gz`; gzip has magic bytes, so
        // sniff them instead of trusting the suffix. Without this the walk found
        // no <loc> and reported "site may not expose a sitemap".
        let bytes = if bytes.starts_with(&[0x1f, 0x8b]) {
            gunzip_bounded(&bytes, MAX_HTTP_BODY as usize)?
        } else {
            bytes
        };
        Ok(String::from_utf8_lossy(&bytes).into_owned())
    };
    fn locs(xml: &str) -> Vec<String> {
        sitemap_locs(xml)
    }
    fn is_index(xml: &str) -> bool {
        // sitemap index contains <sitemap> entries; leaf contains <url>.
        xml.contains("<sitemap>") && !xml.contains("<url>")
    }

    let mut sources = Vec::new();
    let mut urls: Vec<String> = Vec::new();

    // 1. If not given a sitemap URL, ask robots.txt for the Sitemap: line.
    let mut frontier: Vec<String> = Vec::new();
    let seed = start_url.trim_end_matches('/').to_string();
    let origin = url::Url::parse(&seed).ok().and_then(|u| {
        Some(format!(
            "{}://{}",
            u.scheme(),
            u.host_str().filter(|h| !h.is_empty())?
        ))
    });
    if seed.contains("/sitemap") || seed.ends_with(".xml") {
        frontier.push(seed);
    } else {
        // A docs subpath (`/en/latest/`) usually has no robots.txt of its own;
        // fall back to the origin's robots.txt and sitemap.xml so a caller can
        // pass the page it cares about instead of having to know the site root.
        let mut candidates = vec![format!("{seed}/robots.txt")];
        if let Some(origin) = &origin {
            if origin != &seed {
                candidates.push(format!("{origin}/robots.txt"));
            }
        }
        for robots in candidates {
            if let Ok(text) = get_text(&robots) {
                // ponytail: multi-line Sitemap: entries; case-insensitive key.
                for line in text.lines() {
                    if let Some(idx) = line.to_lowercase().find("sitemap:") {
                        let url = line[idx + 8..].trim();
                        if !url.is_empty() {
                            frontier.push(url.to_string());
                        }
                    }
                }
                sources.push(robots);
                if !frontier.is_empty() {
                    break;
                }
            }
        }
        if frontier.is_empty()
            && let Some(origin) = &origin
        {
            frontier.push(format!("{origin}/sitemap.xml"));
        }
    }

    let mut seen = std::collections::HashSet::new();
    // Sitemap indexes often list dozens of children; fetching them one at a
    // time made a large site's inventory N round-trips. Walk the frontier in
    // small parallel batches (the shared HTTP agent pools connections) while
    // keeping the child order irrelevant — URLs are sorted at the end.
    let batch_size = 8usize;
    'walk: while !frontier.is_empty() {
        let mut batch: Vec<String> = Vec::new();
        while batch.len() < batch_size {
            let Some(f) = frontier.pop() else { break };
            if seen.insert(f.clone()) {
                sources.push(f.clone());
                batch.push(f);
            }
        }
        if batch.is_empty() {
            break;
        }
        let get = &get_text;
        let fetched: Vec<(String, anyhow::Result<String>)> = std::thread::scope(|scope| {
            let handles: Vec<_> = batch
                .into_iter()
                .map(|f| scope.spawn(move || (f.clone(), get(&f))))
                .collect();
            handles.into_iter().filter_map(|h| h.join().ok()).collect()
        });
        for (f, result) in fetched {
            match result {
                Ok(xml) => {
                    if is_index(&xml) {
                        // sitemap index → queue child sitemaps for the next batch.
                        for child in locs(&xml) {
                            if !seen.contains(&child) {
                                frontier.push(child);
                            }
                        }
                    } else {
                        urls.extend(locs(&xml));
                        if let Some(limit) = limit
                            && urls.len() >= limit
                        {
                            urls.truncate(limit);
                            break 'walk;
                        }
                    }
                }
                Err(e) => {
                    // A 404'd sitemap isn't fatal — keep going through the frontier.
                    tracing::debug!("sitemap fetch failed {f}: {e}");
                }
            }
        }
    }

    sources.sort();
    sources.dedup();
    urls.sort();
    urls.dedup();
    let mut v = json!({"urls": urls, "sources": sources, "count": urls.len()});
    if urls.is_empty() {
        v["error"] =
            json!("no sitemap URLs found — site may not expose sitemap.xml/robots.txt Sitemap");
    }
    Ok(v)
}

/// BM25 relevance filter (browsemind BM25 filter / crawl4ai ContentRelevanceFilter):
/// score a list of text items against a query, keep the top_k. Zero LLM.
/// ponytail: stdlib-only tokenizer (lowercase, split on non-alphanumeric),
/// k1=1.5, b=0.75, ln+1 IDF. Good enough to rank; no stemming/stopwords.
pub fn bm25_filter(items: &[String], query: &str, top_k: usize) -> Vec<Value> {
    if items.is_empty() || query.trim().is_empty() || top_k == 0 {
        return vec![];
    }
    let k1 = 1.5f64;
    let b = 0.75f64;
    let tokenize = |s: &str| -> Vec<String> {
        s.to_lowercase()
            .split(|c: char| !c.is_alphanumeric())
            .filter(|t| !t.is_empty())
            .map(String::from)
            .collect()
    };
    let docs: Vec<Vec<String>> = items.iter().map(|i| tokenize(i)).collect();
    let n = docs.len() as f64;
    let avg_len = docs.iter().map(|d| d.len()).sum::<usize>() as f64 / n;
    let q_terms = tokenize(query);

    // ponytail: precompute per-term doc frequency once (O(docs·terms)) instead of
    // re-scanning all docs for every (doc, term) inside the score loop (O(docs²·terms)).
    // Fixes the flagged O(n²) hot path — was linear_scan_in_loop=1 on bm25_filter.
    // df = number of DOCS containing the term (counted once per doc), not raw
    // occurrences — a term repeated inside one doc must not inflate df past n/2
    // and flip IDF negative (which would penalize its own matches).
    let mut df: std::collections::HashMap<String, f64> = std::collections::HashMap::new();
    for d in &docs {
        let mut seen = std::collections::HashSet::new();
        for t in d {
            if seen.insert(t) {
                *df.entry(t.clone()).or_insert(0.0) += 1.0;
            }
        }
    }

    let mut scored: Vec<(f64, usize)> = Vec::with_capacity(docs.len());
    for (i, doc) in docs.iter().enumerate() {
        let doc_len = doc.len() as f64;
        let mut score = 0.0;
        for t in &q_terms {
            let tf = doc.iter().filter(|d| *d == t).count() as f64;
            if tf == 0.0 {
                continue;
            }
            let df = *df.get(t).unwrap_or(&0.0);
            let idf = (1.0 + (n - df + 0.5) / (df + 0.5)).ln();
            let denom = tf + k1 * (1.0 - b + b * doc_len / avg_len);
            score += idf * (tf * (k1 + 1.0)) / denom;
        }
        scored.push((score, i));
    }
    scored.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal));
    scored
        .into_iter()
        .take(top_k)
        .map(|(s, i)| json!({"index": i, "score": s, "text": items[i]}))
        .collect()
}

/// How close two extracted ROWS must be to merge. Rows are short, so this is the
/// literature's 3-bit radius (Manku et al., WWW 2007), not the page radius
/// (`simhash::DUPLICATE_RADIUS`, tuned on ~120-word pages).
pub const RECORD_DUPLICATE_RADIUS: u32 = 3;

/// Drop near-duplicate extracted rows by SimHash over the row's JSON shape.
/// Off by default at the tool boundary: a faceted catalogue legitimately repeats
/// a row with one changed field, and the caller decides whether that is noise.
pub fn dedupe_records(rows: &[Value], radius: u32) -> (Vec<Value>, usize) {
    let mut seen: Vec<u64> = Vec::with_capacity(rows.len());
    let mut kept = Vec::with_capacity(rows.len());
    let mut dropped = 0usize;
    for row in rows {
        let fp = crate::simhash::fingerprint(&row.to_string());
        if seen
            .iter()
            .any(|s| crate::simhash::hamming(*s, fp) <= radius)
        {
            dropped += 1;
            continue;
        }
        seen.push(fp);
        kept.push(row.clone());
    }
    (kept, dropped)
}

/// A URL is alive when the origin answered it at all. 401/403/429 are live
/// (auth-gated, blocked or throttled), not dead: folding them into `false` made
/// a validate pass throw away real pages behind a rate limiter.
fn url_alive(status: Option<u16>) -> bool {
    match status {
        Some(s) => s < 400 || matches!(s, 401 | 403 | 429),
        None => false,
    }
}

/// Validate a list of URLs — which are alive vs dead (404/5xx/errors).
/// browsemind `seed(from_links, validate=True)`. ponytail: HEAD first, GET
/// fallback for HEAD-blocking servers.
pub fn validate_urls(urls: &[String], proxy: Option<&str>) -> Vec<Value> {
    let agent = match http_agent(proxy) {
        Ok(a) => a,
        // A malformed proxy is NOT "every URL is dead" -- say which it was.
        Err(e) => {
            return urls
                .iter()
                .map(|u| json!({"url": u, "alive": false, "error": format!("bad proxy: {e}")}))
                .collect();
        }
    };
    let probe_wreq = |u: &str| -> Option<u16> {
        let head = impersonate_request(ImpersonateMethod::Head, u, &[], None, true, proxy)
            .ok()
            .map(|r| r.status);
        match head {
            Some(s) if !matches!(s, 405 | 501) => Some(s),
            _ => impersonate_get_headers(u, &[], proxy)
                .ok()
                .map(|r| r.status)
                .or(head),
        }
    };
    urls.iter()
        .map(|u| {
            if let Err(e) = guard_url(u) {
                return json!({"url": u, "alive": false, "error": e.to_string()});
            }
            // Status as data (ureq's default turns 4xx/5xx into an error), so the
            // caller can see that a 403/429 is blocked/throttled, not gone.
            let head = browser_req(agent.head(u).config().http_status_as_error(false).build())
                .call()
                .ok()
                .map(|r| r.status().as_u16());
            let status = match head {
                Some(s) if !matches!(s, 405 | 501) => Some(s),
                _ => browser_req(agent.get(u).config().http_status_as_error(false).build())
                    .call()
                    .ok()
                    .map(|r| r.status().as_u16())
                    .or(head),
            };
            let status = if matches!(status, Some(s) if (200..300).contains(&s)) {
                status
            } else {
                match probe_wreq(u) {
                    Some(ws) if status.is_none() || (200..300).contains(&ws) => Some(ws),
                    _ => status,
                }
            };
            json!({"url": u, "alive": url_alive(status), "status": status})
        })
        .collect()
}

/// yt-dlp flags a caller may pass through. Anything else is refused by name.
///
/// A download tool that forwards arbitrary argv is a command runner: yt-dlp's
/// `--exec` runs a shell command on the downloaded file, so one prompt-injected
/// page could turn "download this video" into host command execution. These are
/// the flags the tool's own description promises (cookies, proxy, size, subs).
const YTDLP_ALLOWED: &[&str] = &[
    "--cookies",
    "--proxy",
    "--max-filesize",
    "--write-subs",
    "--write-auto-subs",
    "--sub-langs",
    "--no-playlist",
    "--playlist-items",
    "--rate-limit",
    "--retries",
    "--socket-timeout",
    "--user-agent",
];

/// Flags that consume the following argv entry as their value.
const YTDLP_VALUE_FLAGS: &[&str] = &[
    "--cookies",
    "--proxy",
    "--max-filesize",
    "--sub-langs",
    "--playlist-items",
    "--rate-limit",
    "--retries",
    "--socket-timeout",
    "--user-agent",
];

/// Reject anything outside `YTDLP_ALLOWED`, bare tokens (URLs come from
/// `urls[]`, validated and placed after `--`), and option-smuggled values.
fn check_ytdlp_args(extra: &[String]) -> Result<(), String> {
    let mut i = 0;
    while i < extra.len() {
        let arg = &extra[i];
        if !arg.starts_with('-') {
            return Err(format!(
                "yt-dlp extra argument {arg:?} is not a flag; pass targets in urls[]"
            ));
        }
        if !YTDLP_ALLOWED.contains(&arg.as_str()) {
            return Err(format!(
                "yt-dlp flag {arg} is not allowed; permitted: {}",
                YTDLP_ALLOWED.join(" ")
            ));
        }
        if YTDLP_VALUE_FLAGS.contains(&arg.as_str()) {
            match extra.get(i + 1) {
                Some(value) if !value.starts_with('-') => i += 2,
                _ => return Err(format!("yt-dlp flag {arg} requires a value")),
            }
        } else {
            i += 1;
        }
    }
    Ok(())
}

/// Scheme and address guard for every outbound target (navigate, fetch, download).
///
/// Refuses non-web schemes and link-local / cloud-metadata addresses, which is
/// what a prompt-injected page would ask for next. Loopback stays allowed on
/// purpose: this is a local single-user binary whose documented workflows
/// include a dev server, a self-hosted CDP endpoint and the soak fixture on
/// 127.0.0.1, so blocking it would break the tool to block an attack the tool
/// cannot be attacked by (the caller owns the machine).
///
/// Shortcut: host literals only. A DNS name that resolves to a link-local
/// address is not caught here; upgrade to a resolve-then-check if this binary
/// ever runs on a host with metadata credentials AND is driven by untrusted input.
pub fn guard_url(url: &str) -> anyhow::Result<()> {
    let u = match url::Url::parse(url) {
        Ok(u) => u,
        Err(e) => anyhow::bail!("invalid URL {url}: {e}"),
    };
    match u.scheme() {
        "http" | "https" => {}
        // No network flow: the caller's own disk or an inline document.
        "file" | "data" | "about" => return Ok(()),
        other => anyhow::bail!("refusing {other}: URLs must be http, https, file or data"),
    }
    let host = u.host_str().unwrap_or("").to_ascii_lowercase();
    let metadata = match u.host() {
        Some(url::Host::Ipv4(ip)) => ip.is_link_local() || ip.is_unspecified(),
        Some(url::Host::Ipv6(ip)) => {
            ip.is_unicast_link_local()
                || ip.is_unspecified()
                || ip
                    .to_ipv4_mapped()
                    .is_some_and(|v4| v4.is_link_local() || v4.is_unspecified())
        }
        // The URL parser leaves non-dotted IPv4 spellings as a domain; Chrome
        // resolves them to the same address, so `http://2852039166/` reached the
        // metadata service while the dotted form was blocked.
        Some(url::Host::Domain(d)) => {
            legacy_ipv4(d).is_some_and(|ip| ip.is_link_local() || ip.is_unspecified())
        }
        None => false,
    };
    if metadata || host.ends_with("metadata.google.internal") {
        anyhow::bail!("refusing {host}: link-local / metadata address");
    }
    Ok(())
}

/// The IPv4 address a host string denotes, including the spellings the URL parser
/// leaves as a domain: `2852039166` (decimal), `0xa9fea9fe`, octal parts, and the
/// short forms `127.1` / `169.254.43518` (inet_aton rules).
fn legacy_ipv4(host: &str) -> Option<std::net::Ipv4Addr> {
    let parts: Vec<&str> = host.split('.').collect();
    if parts.is_empty() || parts.len() > 4 {
        return None;
    }
    let mut nums = Vec::with_capacity(parts.len());
    for p in &parts {
        let n = if let Some(h) = p.strip_prefix("0x").or_else(|| p.strip_prefix("0X")) {
            u32::from_str_radix(h, 16).ok()?
        } else if p.len() > 1 && p.starts_with('0') {
            u32::from_str_radix(&p[1..], 8).ok()?
        } else {
            p.parse::<u32>().ok()?
        };
        nums.push(n);
    }
    let n = nums.len();
    let mut value = 0u32;
    for (i, part) in nums.iter().enumerate() {
        if i + 1 == n {
            // The last part fills the remaining bytes (1 part = 32 bits).
            let bits = 8 * (5 - n);
            let max = if bits >= 32 {
                u32::MAX
            } else {
                (1u32 << bits) - 1
            };
            if *part > max {
                return None;
            }
            value |= *part;
        } else {
            if *part > 255 {
                return None;
            }
            value |= *part << (8 * (3 - i));
        }
    }
    Some(std::net::Ipv4Addr::from(value))
}

#[cfg(test)]
mod url_guard_tests {
    use super::{
        guard_url, gunzip_bounded, inflate_bounded, safe_download_name, validate_download_url,
    };

    #[test]
    fn refuses_metadata_and_odd_schemes_but_allows_local_targets() {
        assert!(guard_url("https://example.com/a").is_ok());
        assert!(guard_url("file:///tmp/fixture.html").is_ok());
        assert!(guard_url("data:text/html,<h1>x</h1>").is_ok());
        assert!(
            guard_url("http://127.0.0.1:9222/json").is_ok(),
            "loopback is a documented local target"
        );
        assert!(guard_url("http://169.254.169.254/latest/meta-data").is_err());
        assert!(
            guard_url("http://metadata.google.internal/computeMetadata").is_err(),
            "GCP metadata hostname"
        );
        assert!(guard_url("javascript:alert(1)").is_err());
        assert!(guard_url("ftp://example.com/x").is_err());
    }

    #[test]
    fn legacy_ipv4_spellings_resolve_before_the_metadata_check() {
        use std::net::Ipv4Addr;
        assert_eq!(
            super::legacy_ipv4("2852039166"),
            Some(Ipv4Addr::new(169, 254, 169, 254)),
            "decimal IPv4"
        );
        assert_eq!(
            super::legacy_ipv4("0xa9fea9fe"),
            Some(Ipv4Addr::new(169, 254, 169, 254)),
            "hex IPv4"
        );
        assert_eq!(
            super::legacy_ipv4("169.254.43518"),
            Some(Ipv4Addr::new(169, 254, 169, 254)),
            "short inet_aton form"
        );
        assert_eq!(
            super::legacy_ipv4("0251.0376.0251.0376"),
            Some(Ipv4Addr::new(169, 254, 169, 254)),
            "octal parts"
        );
        assert_eq!(
            super::legacy_ipv4("127.1"),
            Some(Ipv4Addr::new(127, 0, 0, 1))
        );
        assert_eq!(super::legacy_ipv4("example.com"), None);
        assert_eq!(super::legacy_ipv4("1.2.3.4.5"), None);
    }

    #[test]
    fn legacy_and_mapped_metadata_addresses_are_refused() {
        assert!(guard_url("http://2852039166/latest/meta-data").is_err());
        assert!(guard_url("http://0xa9fea9fe/").is_err());
        assert!(guard_url("http://169.254.43518/").is_err());
        assert!(guard_url("http://[::ffff:169.254.169.254]/").is_err());
        // Loopback stays a documented local target, in short form too.
        assert!(guard_url("http://127.1:9222/json").is_ok());
    }

    #[test]
    fn download_targets_reject_options_and_non_web_schemes() {
        for bad in [
            "--exec=id",
            "-o/tmp/x",
            "",
            "file:///etc/passwd",
            "javascript:alert(1)",
            "http://169.254.169.254/latest/meta-data",
        ] {
            assert!(validate_download_url(bad).is_err(), "accepted {bad:?}");
        }
        assert!(validate_download_url("https://example.com/file.pdf").is_ok());
    }

    #[test]
    fn download_names_cannot_escape_the_destination_directory() {
        for bad in [
            "http://attacker/x\\..\\..\\evil.bat",
            "http://attacker/x/..%5C..%5Cevil.bat?y=1",
            "http://attacker/..\\..\\evil.bat#frag",
            "http://attacker/C:%5Cevil.bat",
        ] {
            let name = safe_download_name(bad, "download");
            assert!(!name.is_empty(), "empty name for {bad:?}");
            assert!(
                name != "." && name != ".." && !name.contains(['/', '\\', ':', '\0']),
                "unsafe name {name:?} for {bad:?}"
            );
        }
        assert_eq!(
            safe_download_name("http://attacker/a/..", "download"),
            "download"
        );
        assert_eq!(
            safe_download_name("http://attacker/a/report.pdf?sig=1", "download"),
            "report.pdf"
        );
    }

    #[test]
    fn compressed_bodies_are_bounded() {
        use std::io::Write;
        let mut plain = vec![0u8; 1 << 20];
        plain[0] = b'x';
        let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
        gz.write_all(&plain).unwrap();
        let gz = gz.finish().unwrap();
        assert!(gunzip_bounded(&gz, 1024).is_err());
        assert_eq!(gunzip_bounded(&gz, plain.len()).unwrap().len(), plain.len());

        let mut z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
        z.write_all(&plain).unwrap();
        let z = z.finish().unwrap();
        assert!(inflate_bounded(&z, 1024).is_none());
        assert!(inflate_bounded(&z, plain.len()).is_some());
    }

    #[test]
    fn ytdlp_extra_args_reject_bare_tokens_and_option_values() {
        let ok = vec![
            "--write-subs".to_string(),
            "--sub-langs".to_string(),
            "en".to_string(),
            "--no-playlist".to_string(),
        ];
        assert!(super::check_ytdlp_args(&ok).is_ok());
        for bad in [
            vec!["http://169.254.169.254/latest/meta-data/".to_string()],
            vec!["--write-subs".to_string(), "bare".to_string()],
            vec!["--cookies".to_string()],
            vec!["--cookies".to_string(), "--exec=id".to_string()],
            vec!["--exec=id".to_string()],
        ] {
            assert!(super::check_ytdlp_args(&bad).is_err(), "accepted {bad:?}");
        }
    }
}

/// A download target must be an absolute http(s) URL. The leading-dash check
/// keeps option-shaped strings out of subprocess argv (yt-dlp parses flags
/// anywhere), and `guard_url` blocks metadata and non-web schemes.
fn validate_download_url(url: &str) -> anyhow::Result<()> {
    if url.is_empty() || url.starts_with('-') {
        anyhow::bail!("refusing download target {url:?}: expected an http(s) URL");
    }
    let parsed = url::Url::parse(url)?;
    if !matches!(parsed.scheme(), "http" | "https") {
        anyhow::bail!("refusing download target {url:?}: only http and https are supported");
    }
    guard_url(url)
}

/// Derive one safe filename component from a URL. Callers prefix an index or
/// timestamp, so Windows device names (`CON`, `NUL`, ...) cannot be reached.
fn safe_download_name(url: &str, fallback: &str) -> String {
    let raw = url
        .split(['?', '#'])
        .next()
        .unwrap_or(url)
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or("");
    let mut name: String = raw
        .chars()
        .map(|c| {
            if c.is_control() || matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|') {
                '_'
            } else {
                c
            }
        })
        .collect();
    while name.ends_with('.') || name.ends_with(' ') {
        name.pop();
    }
    if name.is_empty() || name == "." || name == ".." {
        fallback.to_string()
    } else {
        name
    }
}

/// Inflate a gzip body up to `cap` uncompressed bytes, refusing a stream that
/// expands past the cap instead of growing the heap without bound.
fn gunzip_bounded(bytes: &[u8], cap: usize) -> anyhow::Result<Vec<u8>> {
    use std::io::Read;
    let mut out = Vec::new();
    flate2::read::GzDecoder::new(bytes)
        .take(cap.saturating_add(1) as u64)
        .read_to_end(&mut out)?;
    if out.len() > cap {
        anyhow::bail!("gzip body expands past the {cap}-byte cap");
    }
    Ok(out)
}

/// Decompress one zlib image sample stream with an explicit byte cap.
fn inflate_bounded(data: &[u8], cap: usize) -> Option<Vec<u8>> {
    use std::io::Read;
    let mut out = Vec::new();
    flate2::read::ZlibDecoder::new(data)
        .take(cap.saturating_add(1) as u64)
        .read_to_end(&mut out)
        .ok()?;
    (out.len() <= cap).then_some(out)
}

/// Download URLs to `dir` over plain HTTP (no browser). For session-bound files
/// use the browser instead (open a tab, navigate, click).
/// ponytail: ureq stream-to-file via into_reader() (unlimited — read_to_vec caps
/// at 10 MiB, which silently failed on antenna's multi-hundred-MB mp4s);
/// cookie plumbing still pending — add when downloads need auth.
/// yt-dlp download (video/audio/HLS/playlists/age-gated media). Shells out to
/// the installed yt-dlp binary — no new Rust dep; `extra` is allowlisted to the
/// flags the tool advertises (see `YTDLP_ALLOWED`).
/// ponytail: ONE implementation shared by the MCP no-browser path (lib.rs) and
/// the tools.rs dispatch, so the advertised `engine: "ytdlp"` actually works
/// instead of being silently ignored by the HTTP short-circuit.
pub fn download_ytdlp(
    urls: &[String],
    dir: &str,
    audio_only: bool,
    format: Option<&str>,
    extra: &[String],
    proxy: Option<&str>,
) -> Value {
    std::fs::create_dir_all(dir).ok();
    for url in urls {
        if let Err(e) = validate_download_url(url) {
            return json!({"status": "error", "message": e.to_string()});
        }
    }
    // ponytail: reuse install::find_tool so the bundled yt-dlp (`webrain install
    // watch`) wins before PATH — same resolution `webrain watch` uses.
    let bin = crate::install::find_tool("yt-dlp").unwrap_or_else(|| "yt-dlp".into());
    let mut cmd = std::process::Command::new(bin);
    cmd.arg("-o").arg(format!("{dir}/%(title)s_%(id)s.%(ext)s"));
    if audio_only {
        cmd.arg("-x").arg("--audio-format").arg("mp3");
    } else if let Some(f) = format.filter(|f| !f.is_empty()) {
        cmd.arg("-f").arg(f);
    } else {
        cmd.arg("-f").arg("bestvideo*+bestaudio/best");
    }
    // Ours first, so a caller's explicit `args: ["--proxy", ...]` still wins.
    if let Some(p) = proxy.filter(|p| !p.is_empty()) {
        cmd.arg("--proxy").arg(p);
    }
    if let Err(msg) = check_ytdlp_args(extra) {
        return json!({"status": "error", "message": msg});
    }
    for a in extra {
        cmd.arg(a);
    }
    // `--` ends option parsing even if a target somehow resembles a flag.
    cmd.arg("--");
    cmd.args(urls);
    match cmd.output() {
        Ok(o) => {
            let stdout = String::from_utf8_lossy(&o.stdout);
            let stderr = String::from_utf8_lossy(&o.stderr);
            let cap = |s: &str| -> String { s.chars().take(2000).collect() };
            json!({
                "status": if o.status.success() { "ok" } else { "error" },
                "exit": o.status.code(),
                "dir": dir,
                "message": if o.status.success() { cap(&stdout) } else { cap(&stderr) },
            })
        }
        Err(e) => json!({"status": "error", "message": format!("failed to run yt-dlp: {e}")}),
    }
}

/// The ceiling on bytes `download_files` writes for ONE url.
///
/// It exists because the copy used to be unbounded: `std::io::copy` has no cap,
/// so a single URL could fill the disk of whichever process served the call --
/// and on a shared worker that process is every other caller's too. 512 MiB is
/// generous for the files this path is for (documents, images, archives) and
/// still bounded, so a runaway URL costs a bounded amount and a named error
/// rather than the whole filesystem.
///
/// Deliberately NOT applied to `download_ytdlp`: that path exists for video and
/// audio, where large is the expected size rather than a runaway, and yt-dlp
/// already has its own `--max-filesize` for a caller who wants one.
///
/// `WEBRAIN_DOWNLOAD_MAX_BYTES` overrides it, in the same shape as
/// `WEBRAIN_FETCH_TIMEOUT_SECS`: a positive number, with a sane default rather
/// than a value that happens to suit one artefact.
fn download_max_bytes() -> u64 {
    std::env::var("WEBRAIN_DOWNLOAD_MAX_BYTES")
        .ok()
        .and_then(|s| s.trim().parse::<u64>().ok())
        .filter(|n| *n > 0)
        .unwrap_or(512 * 1024 * 1024)
}

pub fn download_files(urls: &[String], dir: &str, proxy: Option<&str>) -> Vec<BatchResult> {
    std::fs::create_dir_all(dir).ok();
    let mut out = Vec::with_capacity(urls.len());
    for (i, url) in urls.iter().enumerate() {
        let res = (|| -> anyhow::Result<BatchResult> {
            validate_download_url(url)?;
            // Per file, but `http_agent` pools one agent per proxy URL, so this is
            // a lock + clone. A malformed proxy therefore fails THIS file instead
            // of silently downloading direct from an exit we never advertised.
            let agent = http_agent(proxy)?;
            let (content_type, wreq_body, resp) = match browser_req(agent.get(url)).call() {
                Ok(resp) => (
                    resp.headers()
                        .get("content-type")
                        .and_then(|v| v.to_str().ok())
                        .unwrap_or("")
                        .to_string(),
                    None,
                    Some(resp),
                ),
                Err(e) => {
                    let reply = match impersonate_get_headers(url, &[], proxy) {
                        Ok(reply) => reply,
                        Err(_) => return Err(e.into()),
                    };
                    if !(200..300).contains(&reply.status) {
                        anyhow::bail!("download failed: HTTP {}", reply.status);
                    }
                    (reply.content_type.clone(), Some(reply.body), None)
                }
            };
            // CDN URLs carry ?sig&params and may contain backslashes; derive one
            // sanitized component instead of writing directly from the URL.
            let name = safe_download_name(url, "download");
            // An extensionless link (`arxiv.org/pdf/2408.09869`) saves a file no
            // pdf tool will accept by name, so take the type from the RESPONSE.
            let mut name = name.to_string();
            if !name.to_ascii_lowercase().ends_with(".pdf") && content_type.contains("pdf") {
                name.push_str(".pdf");
            }
            let path = std::path::Path::new(dir).join(format!("{i}_{name}"));
            let mut f = std::fs::File::create(&path)?;
            // ponytail: bound the write. `Read::take` stops the READ, so the
            // excess is never written -- the file on disk is short, not
            // truncated after the fact. `n == cap` is reported as "capped"
            // rather than "truncated" because a source of EXACTLY `cap` bytes
            // takes the same branch and calling that truncated would be a lie.
            let cap = download_max_bytes();
            let n = if let Some(bytes) = wreq_body {
                let mut limited = std::io::Read::take(bytes.as_slice(), cap);
                std::io::copy(&mut limited, &mut f)?
            } else {
                let resp = resp.ok_or_else(|| anyhow::anyhow!("missing ureq response"))?;
                let reader = resp.into_body().into_reader();
                let mut limited = std::io::Read::take(reader, cap);
                std::io::copy(&mut limited, &mut f)?
            };
            Ok(BatchResult {
                url: url.clone(),
                title: path.display().to_string(),
                text: if n == cap {
                    format!("{n} bytes (capped at WEBRAIN_DOWNLOAD_MAX_BYTES)")
                } else {
                    format!("{n} bytes")
                },
                data: None,
                error: None,
                ms: 0,
                retries: 0,
            })
        })();
        out.push(match res {
            Ok(r) => r,
            Err(e) => batch_err(url, e),
        });
    }
    out
}

// ── Fit-text cleaning ────────────────────────────────────────────────────────
// ponytail: in-page JS that strips nav/footer/script/style/iframe, excludes
// social/ads links, word_count_threshold. Builds a clean text blob for the LLM
// without an HTML→Markdown converter (deliberate: text via innerText, layout
// via vision tiles). Returns JS string to pass to evaluate().

pub fn build_clean_js(word_threshold: usize, exclude_social: bool) -> String {
    // LEADING comma (not trailing): a selector list ending in a comma is a
    // SyntaxError, so the default (exclude_social=false → empty) must stay valid.
    let social = if exclude_social {
        r#",[href*="facebook.com"],[href*="twitter.com"],[href*="instagram.com"],[href*="linkedin.com"],[href*="youtube.com"]"#
    } else {
        ""
    };
    format!(
        r#"(()=>{{const w=document.createElement('div');w.innerHTML=document.body.innerHTML;for(const s of w.querySelectorAll('script,style,noscript,iframe,nav,footer,header,aside{social}'))s.remove();const t=w.textContent||'';return t.split(/\s+/).filter(w=>w.length>={word_threshold}).join(' ').slice(0,8192);}})()"#
    )
}

// ── PDF extraction ──────────────────────────────────────────────────────────
// Engine: Firecrawl `pdf-inspector` (pure Rust on lopdf) — proper ToUnicode
// CMap decoding, Markdown output, table detection, layout classification,
// AND embedded image extraction (DCTDecode/FlateDecode → PNG via lopdf+image crate).
// Text + images work in the default build; the optional `pdfium` feature adds
// vision rendering (`pdf_render`) + JPEG2000/CCITT image fallback via Google Pdfium.

/// A PDF input that may be a link. Resolving happens here — once — so
/// `extract`, `images`, `render` and the whole batch path (which maps onto
/// `pdf_extract`) all accept URLs. The temp copy is removed on every exit path,
/// error returns included, so a failed parse does not leak a 5 MB file.
struct PdfSource {
    path: String,
    temp: bool,
}

impl PdfSource {
    fn open(src: &str) -> anyhow::Result<Self> {
        if !(src.starts_with("http://") || src.starts_with("https://")) {
            return Ok(Self {
                path: src.to_string(),
                temp: false,
            });
        }
        validate_download_url(src)?;
        let (wreq_body, resp) = match browser_req(http_agent(None)?.get(src)).call() {
            Ok(resp) => (None, Some(resp)),
            Err(e) => {
                let reply = match impersonate_get_headers(src, &[], None) {
                    Ok(reply) => reply,
                    Err(_) => {
                        return Err(anyhow::anyhow!("pdf download failed for {src}: {e}"));
                    }
                };
                if !(200..300).contains(&reply.status) {
                    anyhow::bail!("pdf download failed for {src}: HTTP {}", reply.status);
                }
                (Some(reply.body), None)
            }
        };
        // Same filename hygiene as `download_files`: a CDN link carries
        // `?sig&params`, and an extensionless link (`arxiv.org/pdf/2408.09869`)
        // would otherwise save a file no pdf tool can identify.
        let mut name = safe_download_name(src, "download");
        if !name.to_ascii_lowercase().ends_with(".pdf") {
            name.push_str(".pdf");
        }
        let dir = std::env::temp_dir().join("webrain-pdf");
        std::fs::create_dir_all(&dir)?;
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis())
            .unwrap_or(0);
        let path = dir.join(format!("{stamp}-{name}"));
        let mut f = std::fs::File::create(&path)?;
        let cap = download_max_bytes();
        let n = if let Some(bytes) = wreq_body {
            std::io::copy(
                &mut std::io::Read::take(bytes.as_slice(), cap.saturating_add(1)),
                &mut f,
            )?
        } else {
            let resp = resp.ok_or_else(|| anyhow::anyhow!("missing ureq response"))?;
            std::io::copy(
                &mut std::io::Read::take(resp.into_body().into_reader(), cap.saturating_add(1)),
                &mut f,
            )?
        };
        if n > cap {
            let _ = std::fs::remove_file(&path);
            anyhow::bail!(
                "pdf download too large for {src} (capped at WEBRAIN_DOWNLOAD_MAX_BYTES)"
            );
        }
        if n == 0 {
            let _ = std::fs::remove_file(&path);
            anyhow::bail!("{src} returned an empty body (not a PDF)");
        }
        Ok(Self {
            path: path.to_string_lossy().into_owned(),
            temp: true,
        })
    }

    fn path(&self) -> &str {
        &self.path
    }
}

impl Drop for PdfSource {
    fn drop(&mut self) {
        if self.temp {
            let _ = std::fs::remove_file(&self.path);
        }
    }
}

/// Text layer of an in-memory PDF, for crawl content-type routing.
///
/// `pdf_extract` takes a path or URL, so the bytes go to a uniquely named temp
/// file first (the process id + a sequence keeps concurrent crawls apart) and the
/// file is removed afterwards. The full markdown is returned; images/OCR remain
/// the explicit `op=extract`/`op=images` jobs.
fn pdf_text_from_bytes(bytes: &[u8]) -> anyhow::Result<String> {
    use std::sync::atomic::{AtomicU64, Ordering};
    static SEQ: AtomicU64 = AtomicU64::new(0);
    let n = SEQ.fetch_add(1, Ordering::Relaxed);
    let path = std::env::temp_dir().join(format!("webrain-crawl-{}-{n}.pdf", std::process::id()));
    std::fs::write(&path, bytes)?;
    let out = pdf_extract(path.to_string_lossy().as_ref());
    let _ = std::fs::remove_file(&path);
    let v = out?;
    Ok(v.get("markdown")
        .and_then(|m| m.as_str())
        .unwrap_or("")
        .to_string())
}

/// Extract PDF → Markdown + embedded images (Firecrawl pdf-inspector + lopdf).
/// Pure Rust, zero system deps. `path` is a local file **or** an `http(s)` URL
/// (downloaded to a temp `.pdf` first). Returns full-document markdown
/// (headings/lists/tables/bold-italic), per-page text with OCR-needs-flag,
/// layout classification, and embedded images as base64 PNGs (DCTDecode JPEG +
/// FlateDecode raw).
pub fn pdf_extract(requested: &str) -> anyhow::Result<Value> {
    let src = PdfSource::open(requested)?;
    let path = src.path();
    let result =
        pdf_inspector::process_pdf(path).map_err(|e| anyhow::anyhow!("pdf extract failed: {e}"))?;

    let pages_res = pdf_inspector::extract_pages_markdown(path, None)
        .map_err(|e| anyhow::anyhow!("pdf pages failed: {e}"))?;
    let mut texts = serde_json::Map::new();
    for p in &pages_res.pages {
        texts.insert(
            p.page.to_string(),
            json!({"text": p.markdown, "needs_ocr": p.needs_ocr}),
        );
    }

    // ponytail: extract images in the same pass. Errors are non-fatal — we
    // still return text+layout even if image extraction fails on exotic formats.
    // ponytail: inventory only. The bytes belong to `op=images dir:…`; inlining
    // them here made op=extract a 16.8 MB reply for a 4 MB paper the moment the
    // walker started finding nested Form images (29 of them). The decode still
    // runs — it is ~1 s and keeps one walker — but no base64 leaves the process.
    let images: Vec<Value> = extract_images_lopdf(path, None, None)
        .unwrap_or_default()
        .into_iter()
        .map(|mut img| {
            if let Some(obj) = img.as_object_mut() {
                obj.remove("image_b64");
                obj.remove("path");
            }
            img
        })
        .collect();

    // Which pages can the text layer NOT deliver? Two cases, both cheap to spot:
    // a caption whose figure is vector art (no raster in `images`, so op=images
    // cannot see it either), and a page with no text at all. Those are the only
    // pages worth paying a vision call for.
    let mut raster_pages: Vec<u32> = images
        .iter()
        .filter_map(|i| i["page"].as_u64())
        .map(|p| p as u32)
        .collect();
    raster_pages.sort_unstable();
    raster_pages.dedup();
    let mut captioned: Vec<u32> = Vec::new();
    let mut empty: Vec<u32> = Vec::new();
    for p in &pages_res.pages {
        // `p.page` and `raster_pages` disagree on origin (0- vs 1-based), and the
        // sibling `layout.pages_with_*` fields are 1-based — so normalise to 1-based
        // here. Mixing them silently un-filtered a captioned page that HAS a raster.
        if p.markdown.trim().is_empty() {
            empty.push(p.page + 1);
        }
        if has_caption(&p.markdown) {
            captioned.push(p.page + 1);
        }
    }
    let mut need_vision: Vec<u32> = captioned
        .iter()
        .copied()
        .filter(|p| !raster_pages.contains(p))
        .collect();
    for p in &empty {
        if !need_vision.contains(p) {
            need_vision.push(*p);
        }
    }
    need_vision.sort_unstable();

    Ok(json!({
        "path": requested,
        "pages": result.page_count,
        "pdf_type": format!("{:?}", result.pdf_type),
        "confidence": result.confidence,
        "has_encoding_issues": result.has_encoding_issues,
        "layout": {
            "is_complex": result.layout.is_complex,
            "pages_with_tables": result.layout.pages_with_tables,
            "pages_with_columns": result.layout.pages_with_columns,
            "pages_with_captions": captioned,
            "pages_with_raster_images": raster_pages,
            "pages_needing_vision": need_vision,
        },
        "markdown": result.markdown,
        "texts": texts,
        "images": images,
    }))
}

/// Does this page carry a figure/table caption? That is the marker for a figure
/// whose *content* the text layer does not capture — it either drops it or, worse,
/// splices the figure's inner labels into the prose. Hand-rolled scan: a regex
/// dependency for one marker is not worth it.
fn has_caption(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    for marker in ["figure ", "fig. ", "table "] {
        let mut from = 0;
        while let Some(i) = lower[from..].find(marker) {
            let after = &lower[from + i + marker.len()..];
            if after.chars().next().is_some_and(|c| c.is_ascii_digit()) {
                return true;
            }
            from += i + marker.len();
        }
    }
    false
}

/// One render result: a path when `dir` is set, base64 otherwise.
#[cfg(feature = "pdfium")]
fn png_entry(dir: Option<&str>, name: &str, png: &[u8], meta: Value) -> anyhow::Result<Value> {
    let mut obj = meta;
    match dir {
        Some(d) => {
            std::fs::create_dir_all(d)?;
            let full = std::path::Path::new(d).join(name);
            std::fs::write(&full, png)?;
            obj["path"] = json!(full.display().to_string());
        }
        None => {
            use base64::Engine;
            obj["image_b64"] = json!(base64::engine::general_purpose::STANDARD.encode(png));
        }
    }
    Ok(obj)
}

/// Render PDF pages as base64 PNGs — the PixelRAG alternative to text extraction.
/// If `tile_size` is set (e.g. 800), each page is split into square tiles
/// for more efficient vision-model processing. Without tiles, one full image
/// per page. Requires `--features pdfium`.
/// Pass `dir` to write the PNGs there and get paths back instead of base64: a
/// 9-page render is ~15 MB of base64 in the tool reply, which is the whole
/// context budget for a document that would otherwise cost a few hundred bytes.
#[cfg(feature = "pdfium")]
pub fn pdf_render(
    path: &str,
    pages: Option<&[u32]>,
    dpi: Option<f32>,
    tile_size: Option<u32>,
    dir: Option<&str>,
    sheet: bool,
) -> anyhow::Result<Value> {
    use pdfium_render::prelude::*;
    let src = PdfSource::open(path)?;
    // pdfium is bound at runtime. Prefer the copy `webrain install pdfium` put in
    // the engine cache (or one beside the exe); the binding is process-global, so
    // a second call reports "already initialized" and we reuse it.
    let pdfium = match crate::install::find_pdfium() {
        Some(lib) => match Pdfium::bind_to_library(&lib) {
            Ok(bindings) => Pdfium::new(bindings),
            Err(_) => Pdfium::default(),
        },
        None => Pdfium::default(),
    };
    let doc = pdfium.load_pdf_from_file(src.path(), None)?;
    let scale = dpi.unwrap_or(150.0) / 72.0;
    let config = PdfRenderConfig::new().scale_page_by_factor(scale);
    let all_pages = doc.pages();
    let target: Vec<u32> = match pages {
        Some(p) => p.to_vec(),
        None => (1..=all_pages.len() as u32).collect(),
    };
    let mut imgs = Vec::new();
    for &pn in &target {
        if let Ok(page) = all_pages.get(pn as i32 - 1) {
            let bmp = page.render_with_config(&config)?;
            let img = bmp.as_image()?.into_rgba8();
            match tile_size {
                Some(ts) => {
                    let (w, h) = img.dimensions();
                    for row in (0..h).step_by(ts as usize) {
                        for col in (0..w).step_by(ts as usize) {
                            let rw = ts.min(w - col);
                            let rh = ts.min(h - row);
                            let tile = image::imageops::crop_imm(&img, col, row, rw, rh).to_image();
                            let mut buf = Vec::new();
                            tile.write_to(
                                &mut std::io::Cursor::new(&mut buf),
                                image::ImageFormat::Png,
                            )?;
                            let meta = json!({"page": pn, "x": col, "y": row, "w": rw, "h": rh});
                            let name = format!("p{pn:03}_t{col}x{row}.png");
                            imgs.push(png_entry(dir, &name, &buf, meta)?);
                        }
                    }
                }
                None => {
                    let mut buf = Vec::new();
                    img.write_to(&mut std::io::Cursor::new(&mut buf), image::ImageFormat::Png)?;
                    let name = format!("p{pn:03}.png");
                    imgs.push(png_entry(dir, &name, &buf, json!({"page": pn}))?);
                }
            }
        }
    }
    let mut out =
        json!({"path": path, "dpi": dpi.unwrap_or(150.0), "tile_size": tile_size, "pages": imgs});
    if sheet {
        let d =
            dir.ok_or_else(|| anyhow::anyhow!("sheet requires dir so page PNGs can be composed"))?;
        let paths: Vec<std::path::PathBuf> = out["pages"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|e| e.get("path").and_then(|v| v.as_str()))
            .map(std::path::PathBuf::from)
            .collect();
        if !paths.is_empty() {
            let cols = 5usize;
            let tw = 320u32;
            let th = 300u32;
            let rows = paths.len().div_ceil(cols);
            let mut contact = image::RgbaImage::from_pixel(
                (cols as u32) * tw,
                (rows as u32) * th,
                image::Rgba([255, 255, 255, 255]),
            );
            for (i, p) in paths.iter().enumerate() {
                let img = image::open(p)?.to_rgba8();
                let (w, h) = img.dimensions();
                let scale = (tw as f32 / w as f32).min((th as f32 - 24.0) / h as f32);
                let nw = (w as f32 * scale).max(1.0) as u32;
                let nh = (h as f32 * scale).max(1.0) as u32;
                let thumb =
                    image::imageops::resize(&img, nw, nh, image::imageops::FilterType::Triangle);
                let x = (i % cols) as u32 * tw + (tw - nw) / 2;
                let y = (i / cols) as u32 * th + 20 + (th - 20 - nh) / 2;
                image::imageops::overlay(&mut contact, &thumb, x as i64, y as i64);
            }
            let out_path = std::path::Path::new(d).join("contact-sheet.png");
            contact.save(&out_path)?;
            out["sheet"] =
                json!({"path": out_path.display().to_string(), "cols": cols, "rows": rows});
        }
    }
    Ok(out)
}

/// Extract embedded images from PDF as base64 PNGs — zero system deps.
/// Uses lopdf to find image XObjects, then `image` crate decodes DCTDecode
/// (JPEG) and FlateDecode (zlib raw pixels) → re-encodes as PNG.
/// Skips JPEG2000/CCITT/JBIG2 — use `webrain_pdf_render` (pdfium) for those.
/// `path` is a local file or an `http(s)` URL.
/// Returns `[{page, index, width, height, image_b64}]`.
/// Ceiling for one decoded image: 16M pixels (~64 MiB as RGBA) keeps a hostile
/// PDF `/Width /Height` or FlateDecode stream from exhausting memory.
const MAX_PDF_IMAGE_PIXELS: usize = 16 * 1024 * 1024;
const MAX_PDF_DCT_BYTES: usize = 64 * 1024 * 1024;

/// Decode a JPEG embedded image with explicit dimension and allocation limits.
fn decode_pdf_jpeg(content: &[u8]) -> Option<image::DynamicImage> {
    let mut reader = image::ImageReader::new(std::io::Cursor::new(content))
        .with_guessed_format()
        .ok()?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(16_384);
    limits.max_image_height = Some(16_384);
    limits.max_alloc = Some(MAX_PDF_IMAGE_PIXELS as u64 * 4);
    reader.limits(limits);
    let img = reader.decode().ok()?;
    ((img.width() as usize).saturating_mul(img.height() as usize) <= MAX_PDF_IMAGE_PIXELS)
        .then_some(img)
}

pub fn pdf_images(path: &str, pages: Option<&[u32]>, dir: Option<&str>) -> anyhow::Result<Value> {
    let src = PdfSource::open(path)?;
    let imgs = extract_images_lopdf(src.path(), pages, dir)?;
    Ok(json!({"path": path, "count": imgs.len(), "images": imgs}))
}

/// Core image extraction — shared by `pdf_extract` and `pdf_images`.
fn extract_images_lopdf(
    path: &str,
    pages: Option<&[u32]>,
    dir: Option<&str>,
) -> anyhow::Result<Vec<Value>> {
    use lopdf::Document;

    let doc = Document::load(path)?;
    let all_pages = doc.get_pages();
    let target: Vec<u32> = match pages {
        Some(p) => p.to_vec(),
        None => (1u32..=all_pages.len() as u32).collect(),
    };
    let mut out = Vec::new();
    for &pn in &target {
        let (page_id, _) = match all_pages.get(&pn) {
            Some(p) => *p,
            None => continue,
        };
        // lopdf 0.41: get_pages values are u32 (object number), get_dictionary takes (u32, u16).
        let page_dict = match doc.get_dictionary((page_id, 0)) {
            Ok(d) => d,
            Err(_) => continue,
        };
        // Resolve a `/Key` one level: real-world PDFs write /Resources and
        // /XObject as indirect references (`/Resources 100 0 R`). Returns an
        // owned dict so the walker can push it without fighting `doc`'s borrows.
        let sub = |d: &lopdf::Dictionary, key: &[u8]| -> Option<lopdf::Dictionary> {
            match d.get(key).ok()? {
                lopdf::Object::Reference(id) => doc.get_object(*id).ok()?.as_dict().ok().cloned(),
                o => o.as_dict().ok().cloned(),
            }
        };
        // /Resources is an indirect reference in every real-world PDF we tested
        // (`/Resources 100 0 R`), so the unresolved lookup matched nothing and
        // every embedded image was silently dropped. Resolve one level.
        let resources = page_dict
            .get(b"Resources")
            .ok()
            .and_then(|r| match r.as_reference() {
                Ok(id) => doc.get_object(id).ok().and_then(|o| o.as_dict().ok()),
                Err(_) => r.as_dict().ok(),
            });
        if let Some(res) = resources {
            // An included page arrives as a `Form` XObject and keeps its Image
            // XObjects in its own /Resources, so walking only the page's direct
            // XObjects reported **0** images for arxiv 2206.01062 while the file
            // holds 37 (17 of them JPEG). Stack, not recursion — a Form can nest
            // forms, and `depth` stops a self-referencing one from looping.
            let mut idx = 0u32;
            let mut stack: Vec<(lopdf::Dictionary, u8)> = vec![(res.clone(), 4)];
            while let Some((res, depth)) = stack.pop() {
                if depth == 0 {
                    continue;
                }
                let Some(xobj) = sub(&res, b"XObject") else {
                    continue;
                };
                for (_name, obj_val) in xobj.iter() {
                    let obj_id = match obj_val.as_reference().ok() {
                        Some(id) => id,
                        None => continue,
                    };
                    let (content, dict_owned) = match doc.get_object(obj_id) {
                        Ok(lopdf::Object::Stream(s)) => (s.content.clone(), s.dict.clone()),
                        _ => continue,
                    };
                    let subtype: Vec<u8> = dict_owned
                        .get(b"Subtype")
                        .ok()
                        .and_then(|v| v.as_name().ok())
                        .map(|n| n.to_vec())
                        .unwrap_or_default();
                    if subtype == b"Form" {
                        if let Some(inner) = sub(&dict_owned, b"Resources") {
                            stack.push((inner, depth - 1));
                        }
                        continue;
                    }
                    if subtype != b"Image" {
                        continue;
                    }
                    let w = dict_owned
                        .get(b"Width")
                        .ok()
                        .and_then(|v| v.as_i64().ok())
                        .unwrap_or(0) as u32;
                    let h = dict_owned
                        .get(b"Height")
                        .ok()
                        .and_then(|v| v.as_i64().ok())
                        .unwrap_or(0) as u32;
                    let Some(px) = (w as usize)
                        .checked_mul(h as usize)
                        .filter(|p| *p > 0 && *p <= MAX_PDF_IMAGE_PIXELS)
                    else {
                        continue;
                    };
                    // /Filter is a name OR an array — pdfTeX writes `[/FlateDecode]`,
                    // which `as_name()` cannot read, so every image in those PDFs was
                    // silently skipped (5 arXiv papers, 0 images).
                    let filter: Option<&[u8]> = match dict_owned.get(b"Filter").ok() {
                        Some(lopdf::Object::Name(n)) => Some(n.as_slice()),
                        Some(lopdf::Object::Array(a)) => {
                            a.iter().rev().find_map(|o| o.as_name().ok())
                        }
                        _ => None,
                    };
                    let decoded: Option<image::DynamicImage> = match filter {
                        Some(b"DCTDecode") if content.len() <= MAX_PDF_DCT_BYTES => {
                            decode_pdf_jpeg(&content)
                        }
                        Some(b"FlateDecode") => {
                            let Some(dec) = inflate_bounded(&content, px.saturating_mul(4)) else {
                                continue;
                            };
                            flate_to_image(w, h, dec)
                        }
                        _ => None,
                    };

                    if let Some(image) = decoded {
                        let rgba = image.to_rgba8();
                        let mut buf = Vec::new();
                        rgba.write_to(
                            &mut std::io::Cursor::new(&mut buf),
                            image::ImageFormat::Png,
                        )?;
                        let meta = json!({"page": pn, "index": idx, "width": w, "height": h});
                        let name = format!("img_p{pn:03}_{idx:03}.png");
                        match dir {
                            Some(d) => {
                                std::fs::create_dir_all(d)?;
                                let full = std::path::Path::new(d).join(&name);
                                std::fs::write(&full, &buf)?;
                                let mut e = meta;
                                e["path"] = json!(full.display().to_string());
                                out.push(e);
                            }
                            None => {
                                use base64::Engine;
                                let mut e = meta;
                                e["image_b64"] =
                                    json!(base64::engine::general_purpose::STANDARD.encode(&buf));
                                out.push(e);
                            }
                        }
                        idx += 1;
                    }
                }
            }
        }
    }
    Ok(out)
}

/// Decode inflated image samples by their count. /ColorSpace is frequently an
/// /ICCBased *reference* rather than a name, so the previous name match fell
/// through to the gray branch and `from_raw` rejected the length — a silent skip.
fn flate_to_image(w: u32, h: u32, dec: Vec<u8>) -> Option<image::DynamicImage> {
    let px = (w as usize).checked_mul(h as usize)?;
    match dec.len() {
        n if n == px => image::GrayImage::from_raw(w, h, dec).map(image::DynamicImage::ImageLuma8),
        n if n == px * 3 => {
            image::RgbImage::from_raw(w, h, dec).map(image::DynamicImage::ImageRgb8)
        }
        // CMYK: 4 samples/px. Naive conversion, enough to read a figure.
        n if n == px * 4 => {
            let rgb: Vec<u8> = dec
                .as_chunks::<4>()
                .0
                .iter()
                .flat_map(|c| {
                    let k = 255 - c[3] as u32;
                    [
                        ((255 - c[0] as u32) * k / 255) as u8,
                        ((255 - c[1] as u32) * k / 255) as u8,
                        ((255 - c[2] as u32) * k / 255) as u8,
                    ]
                })
                .collect();
            image::RgbImage::from_raw(w, h, rgb).map(image::DynamicImage::ImageRgb8)
        }
        _ => None,
    }
}

/// Batch PDF extraction: extract files CONCURRENTLY. PDF parsing is CPU-bound
/// and single-threaded per file, so real threads (stdlib, no new dep) scale
/// across cores — capped at `available_parallelism()` for massive batches.
/// Returns one JSON object per file, input order preserved.
pub fn pdf_extract_batch(paths: &[String]) -> Vec<Value> {
    if paths.is_empty() {
        return Vec::new(); // empty batch → empty result, no chunks(0) panic
    }
    let n = std::thread::available_parallelism()
        .map(|x| x.get())
        .unwrap_or(4);
    let workers = n.min(paths.len()).max(1);
    // ponytail: fixed worker pool, one thread per chunk; per-file threads would
    // thrash on huge batches. Add a concurrency knob only if measured needs it.
    std::thread::scope(|s| {
        let mut handles = Vec::with_capacity(workers);
        for chunk in paths.chunks(paths.len().div_ceil(workers)) {
            let chunk: Vec<String> = chunk.to_vec();
            handles.push(s.spawn(move || {
                chunk
                    .iter()
                    .map(|p| {
                        pdf_extract(p)
                            .unwrap_or_else(|e| json!({"path": p, "error": e.to_string()}))
                    })
                    .collect::<Vec<Value>>()
            }));
        }
        handles
            .into_iter()
            .flat_map(|h| h.join().unwrap_or_default())
            .collect()
    })
}

#[cfg(test)]
mod crawl_url_tests {
    use super::canonical_url;

    #[test]
    fn canonical_url_sorts_query_and_drops_fragment() {
        assert_eq!(
            canonical_url("https://site/p?b=2&a=1#section"),
            "https://site/p?a=1&b=2"
        );
    }

    #[test]
    fn canonical_url_keeps_hash_routes() {
        assert_eq!(
            canonical_url("https://site/app#/page/2"),
            "https://site/app#/page/2"
        );
    }

    #[test]
    fn canonical_url_strips_tracking_params() {
        assert_eq!(
            canonical_url("https://site/p?id=7&utm_source=x&fbclid=abc&gclid=1"),
            "https://site/p?id=7"
        );
        assert_eq!(
            canonical_url("https://site/p?utm_medium=email"),
            "https://site/p"
        );
    }

    /// A page that declares its charset only in `<meta>` decodes correctly; a
    /// transport charset still wins (WHATWG order).
    #[test]
    fn meta_charset_is_a_fallback_not_an_override() {
        let bytes =
            b"<html><head><meta charset=\"windows-1252\"></head><body>caf\xE9</body></html>";
        let text = super::decode_http_text(bytes, "text/html");
        assert!(text.contains("café"), "{text}");
        let text = super::decode_http_text(bytes, "text/html; charset=utf-8");
        assert!(!text.contains("café"), "transport charset must win: {text}");
        assert!(
            text.contains('\u{FFFD}'),
            "invalid utf-8 is replaced: {text}"
        );
    }

    #[test]
    fn content_type_routing_is_explicit() {
        assert!(super::is_html_content_type(""));
        assert!(super::is_html_content_type("Text/HTML; charset=utf-8"));
        assert!(!super::is_html_content_type("application/pdf"));
        assert!(super::is_pdf_content_type(
            "application/pdf; charset=binary"
        ));
        assert!(super::is_textual_content_type("application/ld+json"));
        assert!(super::is_textual_content_type("text/plain"));
        assert!(!super::is_textual_content_type("image/png"));
    }

    /// One parse answers all three, and the same `<base href>` resolves links
    /// and canonical.
    #[test]
    fn one_parse_returns_links_canonical_and_noindex() {
        let html = r##"<html><head><base href="/app/">
            <link rel="canonical" href="clean">
            <meta name="robots" content="noindex">
            <meta name="description" content="noindex">
        </head><body>
            <a href="a">A</a><a href="#frag">F</a><a href="mailto:x@y">M</a>
        </body></html>"##;
        let (links, canonical, noindex) = super::parse_html_facts(html, "https://site/app/page");
        assert_eq!(links, vec!["https://site/app/a".to_string()]);
        assert_eq!(canonical, Some("https://site/app/clean".to_string()));
        assert!(noindex);
    }

    #[test]
    fn canonical_and_noindex_are_read_from_the_head() {
        let html = r#"<html><head>
            <link rel="Canonical" href="/clean">
            <link rel="alternate" href="/feed">
            <meta name="robots" content="index, noindex">
        </head><body>x</body></html>"#;
        assert_eq!(
            super::canonical_href(html, "https://site/p?utm_source=x"),
            Some("https://site/clean".to_string())
        );
        assert!(super::meta_noindex(html));
        assert!(!super::meta_noindex(
            r#"<meta name="robots" content="index, follow">"#
        ));
        assert!(!super::meta_noindex(
            r#"<meta name="description" content="noindex">"#
        ));
        assert_eq!(
            super::canonical_href(
                r#"<link rel="canonical" href="mailto:a@b">"#,
                "https://site/"
            ),
            None
        );
    }

    /// A canonical target is queued once, not crawled twice, and reported in
    /// `stats.canonicalized`.
    #[test]
    fn http_crawl_folds_rel_canonical() {
        use std::io::{Read, Write};

        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let server = std::thread::spawn(move || {
            for _ in 0..2 {
                let (mut s, _) = listener.accept().unwrap();
                let mut buf = [0u8; 2048];
                let _ = s.read(&mut buf);
                let req = String::from_utf8_lossy(&buf).to_string();
                let path = req.split_whitespace().nth(1).unwrap_or("/");
                let body = if path.starts_with("/a") {
                    r#"<html><head><link rel="canonical" href="/b"></head><body>duplicate</body></html>"#
                } else {
                    "<html><body>canonical content</body></html>"
                };
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = s.write_all(resp.as_bytes());
            }
        });
        let rt = tokio::runtime::Runtime::new().unwrap();
        let engine = super::SpiderEngine::new(2, 3).with_delay_ms(0);
        let (out, stats) =
            rt.block_on(engine.crawl_http(&format!("http://{addr}/a"), Vec::new(), None));
        server.join().unwrap();
        let urls: Vec<&str> = out.iter().map(|r| r.page.url.as_str()).collect();
        assert!(urls.iter().any(|u| u.ends_with("/b")), "{urls:?}");
        assert_eq!(stats.canonicalized, 1, "{stats:?}");
    }

    /// Crawl content follows the content type: JSON is text with no links, a
    /// binary is skipped with a reason, not decoded into mojibake.
    #[test]
    fn http_crawl_routes_by_content_type() {
        use std::io::{Read, Write};

        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let server = std::thread::spawn(move || {
            for _ in 0..2 {
                let (mut s, _) = listener.accept().unwrap();
                let mut buf = [0u8; 2048];
                let n = s.read(&mut buf).unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]).to_string();
                let path = req.split_whitespace().nth(1).unwrap_or("/");
                let (ctype, body) = if path.starts_with("/data") {
                    ("application/json", r#"{"ok":true}"#)
                } else {
                    ("image/png", "PNGDATA")
                };
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: {ctype}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = s.write_all(resp.as_bytes());
            }
        });
        let rt = tokio::runtime::Runtime::new().unwrap();
        let engine = super::SpiderEngine::new(1, 1).with_delay_ms(0);
        let (json, _) =
            rt.block_on(engine.crawl_http(&format!("http://{addr}/data"), Vec::new(), None));
        let page = json.iter().find(|r| r.page.url.ends_with("/data")).unwrap();
        assert_eq!(page.page.content.as_deref(), Some(r#"{"ok":true}"#));
        assert!(page.page.error.is_none());
        assert!(page.page.title.is_none(), "JSON has no HTML title");
        assert!(page.page.content.as_deref().unwrap().contains("\"ok\""));

        let (img, _) =
            rt.block_on(engine.crawl_http(&format!("http://{addr}/img"), Vec::new(), None));
        let page = img.iter().find(|r| r.page.url.ends_with("/img")).unwrap();
        assert!(page.page.content.is_none());
        assert!(
            page.page
                .error
                .as_deref()
                .unwrap_or("")
                .contains("skipped: content-type image/png"),
            "{:?}",
            page.page.error
        );
        server.join().unwrap();
    }

    /// An `http_only` crawl replays `cache_dir`: a second run against a stopped
    /// origin still answers, and the replay is counted.
    #[test]
    fn http_only_crawl_replays_cache_dir() {
        use std::io::{Read, Write};

        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let body = "<html><body><p>cached page content</p></body></html>";
        let resp = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
        let server = std::thread::spawn(move || {
            let (mut s, _) = listener.accept().unwrap();
            let mut buf = [0u8; 2048];
            let _ = s.read(&mut buf);
            let _ = s.write_all(resp.as_bytes());
        });
        let dir = std::env::temp_dir().join(format!("webrain-cache-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let rt = tokio::runtime::Runtime::new().unwrap();
        let engine = super::SpiderEngine::new(1, 1)
            .with_delay_ms(0)
            .with_cache_dir(Some(dir.clone()));
        let url = format!("http://{addr}/");
        let (first, _) = rt.block_on(engine.crawl_http(&url, Vec::new(), None));
        server.join().unwrap();
        assert_eq!(first.len(), 1);
        // The listener is gone: only the disk cache can answer now.
        let (second, stats) = rt.block_on(engine.crawl_http(&url, Vec::new(), None));
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(second.len(), 1);
        assert!(
            second[0]
                .page
                .content
                .as_deref()
                .unwrap_or("")
                .contains("cached page content"),
            "{:?}",
            second[0].page.content
        );
        assert_eq!(stats.cache_hits, 1, "{stats:?}");
    }

    /// `http_only` used to ignore `concurrency`: the HTTP crawl was one serial
    /// loop, so asking for 6 workers cost the same as 1. Five 200 ms pages must
    /// overlap.
    #[test]
    fn http_crawl_uses_concurrency() {
        use std::io::{Read, Write};
        use std::sync::Arc;

        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let addr = listener.local_addr().unwrap();
        let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let stop_srv = stop.clone();
        let server = std::thread::spawn(move || {
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
            while !stop_srv.load(std::sync::atomic::Ordering::Relaxed)
                && std::time::Instant::now() < deadline
            {
                let Ok((mut s, _)) = listener.accept() else {
                    std::thread::sleep(std::time::Duration::from_millis(5));
                    continue;
                };
                // One thread per CONNECTION, or the fixture serializes the very
                // concurrency the crawl is supposed to provide.
                std::thread::spawn(move || {
                    s.set_nonblocking(false).ok();
                    let mut buf = [0u8; 2048];
                    let n = s.read(&mut buf).unwrap_or(0);
                    let req = String::from_utf8_lossy(&buf[..n]).to_string();
                    let path = req.split_whitespace().nth(1).unwrap_or("/");
                    let body = if path == "/" {
                        let mut links = String::new();
                        for i in 1..=5 {
                            links.push_str(&format!(r#"<a href="/p{i}">p{i}</a>"#));
                        }
                        format!("<html><body>{links}</body></html>")
                    } else {
                        std::thread::sleep(std::time::Duration::from_millis(200));
                        format!("<html><body><p>page {path}</p></body></html>")
                    };
                    let resp = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                        body.len()
                    );
                    let _ = s.write_all(resp.as_bytes());
                });
            }
        });
        let seed = format!("http://{addr}/");
        let rt = tokio::runtime::Runtime::new().unwrap();
        let serial_engine = super::SpiderEngine::new(2, 20).with_delay_ms(0);
        let t = std::time::Instant::now();
        let (serial, _) = rt.block_on(serial_engine.crawl_http(&seed, Vec::new(), None));
        let serial_ms = t.elapsed().as_millis();
        let parallel_engine = super::SpiderEngine::new(2, 20)
            .with_delay_ms(0)
            .with_concurrency(6);
        let t = std::time::Instant::now();
        let (parallel, _) = rt.block_on(parallel_engine.crawl_http(&seed, Vec::new(), None));
        let parallel_ms = t.elapsed().as_millis();
        stop.store(true, std::sync::atomic::Ordering::Relaxed);
        let _ = server.join();
        assert_eq!(serial.len(), 6, "seed + 5 pages");
        assert_eq!(parallel.len(), 6, "seed + 5 pages");
        assert!(
            parallel_ms * 4 < serial_ms * 3,
            "concurrency ignored: serial={serial_ms}ms parallel={parallel_ms}ms"
        );
    }

    #[test]
    fn fetch_links_http_resolves_relative_links_and_skips_non_http() {
        use std::io::{Read, Write};

        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let body = "<html><body>\
            <a href=\"/a\">A</a>\
            <a href=\"https://x.test/b\">B</a>\
            <a href=\"#fragment\">C</a>\
            <a href=\"mailto:a@b.test\">D</a>\
            </body></html>";
        let response = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            body.len(),
            body
        );
        let server = std::thread::spawn(move || {
            let (mut socket, _) = listener.accept().unwrap();
            let mut buf = [0u8; 2048];
            let _ = socket.read(&mut buf);
            let _ = socket.write_all(response.as_bytes());
        });
        let links = super::fetch_links_http(&format!("http://{addr}/page")).unwrap();
        server.join().unwrap();
        assert_eq!(
            links,
            vec![format!("http://{addr}/a"), "https://x.test/b".to_string()]
        );
    }

    /// `crawl_http` must read robots.txt for the origin it is actually fetching
    /// and never fetch a disallowed URL. The old code applied the SEED's rules to
    /// every link, so a disallowed path was fetched as long as it was same-host.
    /// `crawl_http` must read robots.txt for the origin it is actually fetching
    /// and never fetch a disallowed URL — and, with render-if-needed, it must
    /// still get content and links for a static page from one HTTP GET.
    #[test]
    fn http_crawl_obeys_robots_for_the_fetched_origin() {
        use std::io::{Read, Write};
        use std::sync::{Arc, Mutex};

        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let addr = listener.local_addr().unwrap();
        // Bounded accept loop: a test fixture must never hang the suite when the
        // crawl asks for fewer URLs than expected.
        let seen: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
        let seen_srv = seen.clone();
        let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let stop_srv = stop.clone();
        let server = std::thread::spawn(move || {
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
            while !stop_srv.load(std::sync::atomic::Ordering::Relaxed)
                && std::time::Instant::now() < deadline
            {
                let Ok((mut s, _)) = listener.accept() else {
                    std::thread::sleep(std::time::Duration::from_millis(5));
                    continue;
                };
                s.set_nonblocking(false).ok();
                let mut buf = [0u8; 4096];
                let n = s.read(&mut buf).unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]).to_string();
                let path = req.split_whitespace().nth(1).unwrap_or("/").to_string();
                seen_srv.lock().unwrap().push(path.clone());
                let (ctype, body) = match path.as_str() {
                    "/robots.txt" => (
                        "text/plain",
                        "User-agent: *\nDisallow: /blocked\n".to_string(),
                    ),
                    "/" => (
                        "text/html",
                        "<html><head><title>home</title></head><body>\
                         <p>a server rendered home page with enough visible text to look \
                         like content rather than a javascript shell</p>\
                         <a href=\"/ok\">ok</a><a href=\"/blocked\">no</a></body></html>"
                            .to_string(),
                    ),
                    _ => (
                        "text/html",
                        "<html><head><title>ok</title></head><body><p>plain page</p></body></html>"
                            .to_string(),
                    ),
                };
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: {ctype}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = s.write_all(resp.as_bytes());
            }
        });

        let rt = tokio::runtime::Runtime::new().unwrap();
        let engine = super::SpiderEngine::new(2, 5)
            .with_respect_robots(true)
            .with_delay_ms(0)
            .with_render_if_needed(true);
        let seed = format!("http://{addr}/");
        let (out, stats) = rt.block_on(engine.crawl_http(&seed, Vec::new(), None));
        stop.store(true, std::sync::atomic::Ordering::Relaxed);
        let _ = server.join();
        let asked: Vec<String> = seen.lock().unwrap().clone();

        assert!(
            stats.links_seen >= 1 && stats.links_robots >= 1,
            "HTTP-path counters must explain the skipped URL: {stats:?}"
        );
        let urls: Vec<&str> = out.iter().map(|r| r.page.url.as_str()).collect();
        assert!(
            urls.iter().any(|u| *u == seed),
            "the seed was crawled: {urls:?} asked={asked:?}"
        );
        assert!(
            urls.iter().any(|u| u.ends_with("/ok")),
            "an allowed link was crawled: {urls:?} asked={asked:?}"
        );
        assert!(
            !urls.iter().any(|u| u.contains("/blocked")),
            "a robots-disallowed URL must never be fetched: {urls:?} asked={asked:?}"
        );
        // render-if-needed on a static page: content came from the GET, not a render.
        let home = out.iter().find(|r| r.page.url == seed).unwrap();
        assert!(
            home.page.error.is_none(),
            "seed error: {:?}",
            home.page.error
        );
        assert!(
            home.page
                .content
                .as_deref()
                .unwrap_or("")
                .contains("server rendered"),
            "static content parsed from HTTP: {:?}",
            home.page.content
        );
    }

    /// A throttled page is retried after honouring `Retry-After`, not recorded
    /// as a dead URL — the HTTP crawl used to treat 429 as a permanent failure.
    #[test]
    fn http_crawl_honours_retry_after() {
        use std::io::{Read, Write};
        use std::sync::{Arc, Mutex};

        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let addr = listener.local_addr().unwrap();
        let hits: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
        let hits_srv = hits.clone();
        let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let stop_srv = stop.clone();
        let server = std::thread::spawn(move || {
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
            let mut count = 0usize;
            while !stop_srv.load(std::sync::atomic::Ordering::Relaxed)
                && std::time::Instant::now() < deadline
            {
                let Ok((mut s, _)) = listener.accept() else {
                    std::thread::sleep(std::time::Duration::from_millis(5));
                    continue;
                };
                s.set_nonblocking(false).ok();
                let mut buf = [0u8; 4096];
                let n = s.read(&mut buf).unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]).to_string();
                let path = req.split_whitespace().nth(1).unwrap_or("/").to_string();
                hits_srv.lock().unwrap().push(path.clone());
                // First "/" is throttled with a zero-second Retry-After, so the
                // retry is immediate and the test stays fast.
                let (status, extra, body) = if path == "/robots.txt" {
                    ("200 OK", "", "User-agent: *\nAllow: /\n".to_string())
                } else if count == 0 {
                    count += 1;
                    (
                        "429 Too Many Requests",
                        "Retry-After: 0\r\n",
                        "slow down".to_string(),
                    )
                } else {
                    (
                        "200 OK",
                        "",
                        "<html><body><p>page after the throttle</p></body></html>".to_string(),
                    )
                };
                let resp = format!(
                    "HTTP/1.1 {status}\r\nContent-Type: text/html\r\n{extra}Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = s.write_all(resp.as_bytes());
            }
        });

        let rt = tokio::runtime::Runtime::new().unwrap();
        let engine = super::SpiderEngine::new(1, 2)
            .with_respect_robots(true)
            .with_delay_ms(0)
            .with_retry(2);
        let seed = format!("http://{addr}/");
        let (out, stats) = rt.block_on(engine.crawl_http(&seed, Vec::new(), None));
        stop.store(true, std::sync::atomic::Ordering::Relaxed);
        let _ = server.join();
        let asked: Vec<String> = hits.lock().unwrap().clone();

        let page = out.iter().find(|r| r.page.url == seed).unwrap();
        assert!(
            stats.retries >= 1,
            "the HTTP path must report the retry it performed: {stats:?}"
        );
        assert!(
            page.page.error.is_none(),
            "a 429 must be retried, not recorded: {:?} asked={asked:?}",
            page.page.error
        );
        assert!(
            page.page
                .content
                .as_deref()
                .unwrap_or("")
                .contains("after the throttle"),
            "content came from the retried request: {:?}",
            page.page.content
        );
        assert_eq!(
            asked.iter().filter(|p| *p == "/").count(),
            2,
            "the throttled URL must be requested twice: {asked:?}"
        );
    }

    /// `http_fetch_if_changed` answers a monitor's only question: did it change?
    /// A validator origin answers 304 on the second check; an origin with no
    /// validators is caught by the stored body hash.
    #[test]
    fn http_fetch_if_changed_reports_304_and_body_hash_changes() {
        use std::io::{Read, Write};
        use std::sync::atomic::{AtomicUsize, Ordering};
        use std::sync::{Arc, Mutex};

        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let addr = listener.local_addr().unwrap();
        let hits = Arc::new(Mutex::new(Vec::<String>::new()));
        let hits_srv = hits.clone();
        let mutable = Arc::new(AtomicUsize::new(0));
        let mutable_srv = mutable.clone();
        let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let stop_srv = stop.clone();
        let server = std::thread::spawn(move || {
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
            while !stop_srv.load(Ordering::Relaxed) && std::time::Instant::now() < deadline {
                let Ok((mut s, _)) = listener.accept() else {
                    std::thread::sleep(std::time::Duration::from_millis(5));
                    continue;
                };
                s.set_nonblocking(false).ok();
                let mut buf = [0u8; 4096];
                let n = s.read(&mut buf).unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]).to_string();
                let path = req.split_whitespace().nth(1).unwrap_or("/").to_string();
                hits_srv.lock().unwrap().push(path.clone());
                // `/etag` revalidates, `/stable` has no validators but a fixed
                // body, `/mutable` has no validators and changes every hit.
                let (status, extra, body) = if path == "/etag" {
                    if req.to_ascii_lowercase().contains("if-none-match: \"v1\"") {
                        ("304 Not Modified", "ETag: \"v1\"\r\n", String::new())
                    } else {
                        ("200 OK", "ETag: \"v1\"\r\n", "page one".to_string())
                    }
                } else if path == "/stable" {
                    ("200 OK", "", "stable body".to_string())
                } else {
                    let n = mutable_srv.fetch_add(1, Ordering::Relaxed) + 1;
                    ("200 OK", "", format!("body {n}"))
                };
                let resp = format!(
                    "HTTP/1.1 {status}\r\nContent-Type: text/html\r\n{extra}Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = s.write_all(resp.as_bytes());
            }
        });

        let etag_url = format!("http://{addr}/etag");
        let first = super::http_fetch_if_changed(&etag_url, None).unwrap();
        assert_eq!(first["changed"], true, "first check is a change: {first}");
        assert_eq!(first["text"], "page one");
        let second = super::http_fetch_if_changed(&etag_url, None).unwrap();
        assert_eq!(second["status"], 304, "{second}");
        assert_eq!(second["changed"], false, "304 means unchanged: {second}");
        assert!(
            second.get("text").is_none(),
            "an unchanged page must not resend the body: {second}"
        );

        // No validators at all: the stored body hash is the only signal.
        let stable = format!("http://{addr}/stable");
        let s1 = super::http_fetch_if_changed(&stable, None).unwrap();
        assert_eq!(s1["changed"], true, "first check is a change: {s1}");
        assert_eq!(s1["text"], "stable body");
        let s2 = super::http_fetch_if_changed(&stable, None).unwrap();
        assert_eq!(
            s2["changed"], false,
            "the same body without a validator is unchanged: {s2}"
        );

        // …and a genuinely different body is still detected.
        let mutable_url = format!("http://{addr}/mutable");
        let m1 = super::http_fetch_if_changed(&mutable_url, None).unwrap();
        assert_eq!(m1["changed"], true, "{m1}");
        let m2 = super::http_fetch_if_changed(&mutable_url, None).unwrap();
        assert_eq!(m2["changed"], true, "a new body is a change: {m2}");

        stop.store(true, Ordering::Relaxed);
        let _ = server.join();
    }
}

#[cfg(test)]
mod pdf_image_tests {
    use super::flate_to_image;

    #[test]
    fn decodes_by_sample_count_not_by_colorspace_name() {
        // ICCBased images carry no /ColorSpace name, so only the length can say.
        assert!(flate_to_image(2, 2, vec![0; 4]).is_some()); // gray
        assert!(flate_to_image(2, 2, vec![0; 12]).is_some()); // rgb
        assert!(flate_to_image(2, 2, vec![0; 16]).is_some()); // cmyk -> rgb
        // 16-bit samples and predictor rows never match w*h*n: still skipped.
        assert!(flate_to_image(2, 2, vec![0; 8]).is_none());
        assert!(flate_to_image(2, 2, vec![0; 14]).is_none());
    }
}

#[cfg(test)]
mod impersonation_helpers_tests {
    #[cfg(not(target_env = "musl"))]
    #[test]
    fn wreq_proxy_accepts_schemeless_and_credentialed_urls() {
        assert!(super::wreq_proxy("user:pass@proxy.example:8000").is_ok());
        assert!(super::wreq_proxy("http://user:pass@proxy.example:8000").is_ok());
        assert!(super::wreq_proxy("http://proxy.example:8000").is_ok());
        assert!(super::wreq_proxy("not a url").is_err());
    }

    #[test]
    fn serp_escalation_and_validator_headers_cover_waf_and_304() {
        assert!(super::should_impersonate(403, "blocked"));
        assert!(super::should_impersonate(429, ""));
        assert!(super::should_impersonate(503, ""));
        assert!(super::should_impersonate(
            200,
            "<title>安全验证码-独立验证</title>"
        ));
        assert!(!super::should_impersonate(304, ""));
        assert!(!super::should_impersonate(200, "normal serp html"));
        let validators = (Some("\"etag\"".to_string()), Some("date".to_string()));
        let headers = super::validator_headers(Some(&validators));
        assert_eq!(
            headers,
            vec![("If-None-Match", "\"etag\""), ("If-Modified-Since", "date")]
        );
        assert!(super::validator_headers(None).is_empty());
    }

    #[test]
    fn extra_gate_detects_baidu_and_yandex_challenge_shells() {
        assert_eq!(
            super::extra_gate_kind("<title>安全验证码-独立验证</title>"),
            Some("baidu_bioc")
        );
        assert_eq!(
            super::extra_gate_kind("redirect https://wappass.baidu.com/static/captcha"),
            Some("baidu_bioc")
        );
        assert_eq!(
            super::extra_gate_kind("<title>Verification</title><script src=showcaptcha.js>"),
            Some("yandex_smartcaptcha")
        );
        assert_eq!(
            super::extra_gate_kind("<title>Are you not a robot?</title>"),
            Some("yandex_smartcaptcha")
        );
        assert_eq!(super::extra_gate_kind("<title>Verification</title>"), None);
        assert_eq!(
            super::extra_gate_kind("<title>Normal</title> captcha docs"),
            None
        );
    }

    #[test]
    fn finish_http_fetch_truncates_and_keeps_pagination_headers() {
        let v = super::finish_http_fetch(
            "https://example.com",
            10,
            200,
            "text/html; charset=utf-8",
            None,
            vec![("x-total-count".to_string(), "42".to_string())],
            "abcdefghijklmnopqrstuvwxyz".to_string(),
        )
        .unwrap();
        assert_eq!(v["text"], "abcdefghij");
        assert_eq!(v["truncated"], true);
        assert_eq!(v["headers"]["x-total-count"], "42");
        assert!(
            super::finish_http_fetch(
                "https://example.com",
                10,
                404,
                "text/html",
                None,
                vec![],
                "missing".to_string(),
            )
            .is_err()
        );
    }

    #[cfg(not(target_env = "musl"))]
    #[test]
    fn impersonation_worker_panic_becomes_error() {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("test runtime");
        rt.block_on(async {
            let ok = super::block_on_impersonate(async { Ok::<u32, anyhow::Error>(7) });
            assert_eq!(ok.expect("success result"), 7);

            let failed: anyhow::Result<u32> = super::block_on_impersonate(async {
                if std::hint::black_box(true) {
                    panic!("simulated wreq panic");
                }
                Ok(7)
            });
            let err = failed.expect_err("worker panic must be returned as an error");
            assert!(err.to_string().contains("worker panicked"), "{err}");
        });
    }
}
