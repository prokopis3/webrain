//! Hash the chat UI.
//!
//! The page is served from disk, not from the binary (`src/chat_ui.rs`), so the
//! binary has to be able to prove the files it finds are the ones it shipped.
//! The digests are computed here, at build time, from the same `assets/` the
//! `bun run build` wrote — which is why they cannot drift: rebuilding the UI
//! changes this constant and the old archive stops verifying.

use sha2::{Digest, Sha256};
use std::path::Path;

/// Every file the server answers with, in the order `chat_ui::Ui` holds them.
const FILES: [&str; 4] = ["chat.html", "chat.css", "chat.js", "chunk-markdown.js"];

/// CRLF → LF, the same normalization `src/chat_ui.rs` applies when it verifies and
/// serves these files. Without it the digest is a Windows-vs-Linux fact: a
/// Windows checkout converts line endings, so its binary hashed CRLF and refused
/// the archive that the Linux job packed from LF.
fn lf(bytes: &[u8]) -> Vec<u8> {
    bytes.iter().copied().filter(|b| *b != b'\r').collect()
}

fn main() {
    println!("cargo:rerun-if-changed=assets");
    let mut out = String::from("pub const MANIFEST: [(&str, &str, u64); 4] = [\n");
    for name in FILES {
        let path = Path::new("assets").join(name);
        println!("cargo:rerun-if-changed={}", path.display());
        // A missing asset is a build error, not a warning: a binary that cannot
        // serve a page should fail here rather than at the first `--serve`.
        let raw = match std::fs::read(&path) {
            Ok(b) => b,
            Err(e) => panic!(
                "{}: {e} — run `cd ui && bun run build` to write the chat UI assets",
                path.display()
            ),
        };
        let bytes = lf(&raw);
        let sha = Sha256::digest(&bytes);
        let hex: String = sha.iter().map(|b| format!("{b:02x}")).collect();
        out.push_str(&format!("    (\"{name}\", \"{hex}\", {}),\n", bytes.len()));
    }
    out.push_str("];\n");
    let dest = Path::new(&std::env::var("OUT_DIR").expect("OUT_DIR")).join("chat_ui_manifest.rs");
    std::fs::write(&dest, out).expect("write chat_ui_manifest.rs");
    link_chat_openssl_on_linux();
}

/// `chat`'s network-forwarding links OS OpenSSL while wreq links prefixed
/// BoringSSL. A bare `-lssl -lcrypto` resolves to BoringSSL's static archives
/// in the link search order, leaving OpenSSL symbols undefined; pass the
/// shared OS libraries by absolute path and keep BoringSSL's static archives
/// untouched for btls.
fn link_chat_openssl_on_linux() {
    if std::env::var_os("CARGO_FEATURE_CHAT").is_none()
        || std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("linux")
        || std::env::var("CARGO_CFG_TARGET_ENV").as_deref() != Ok("gnu")
    {
        return;
    }
    let arch = std::env::var("CARGO_CFG_TARGET_ARCH").unwrap_or_default();
    let multiarch = match arch.as_str() {
        "x86_64" => "x86_64-linux-gnu",
        "aarch64" => "aarch64-linux-gnu",
        _ => return,
    };
    for lib in ["ssl", "crypto"] {
        let path = format!("/usr/lib/{multiarch}/lib{lib}.so");
        if Path::new(&path).exists() {
            println!("cargo:rustc-link-arg={path}");
        }
    }
}
