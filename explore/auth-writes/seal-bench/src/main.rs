//! Seal a ~20 MB JSONL transcript line by line with a pure-Rust AEAD, open it
//! again, and print the timings as JSON. Spike measurement only.
//!
//! Record format per line: 24-byte random nonce || ciphertext+16-byte tag.
use aes_gcm::Aes256Gcm;
use chacha20poly1305::aead::{Aead, AeadCore, KeyInit, OsRng};
use chacha20poly1305::XChaCha20Poly1305;
use std::time::Instant;

const TARGET_BYTES: usize = 20 * 1024 * 1024;

/// Build a JSONL transcript whose line sizes mimic a harness transcript: many
/// short events, some multi-KB tool outputs, a few large file reads.
fn transcript() -> Vec<Vec<u8>> {
    let mut lines = Vec::new();
    let mut total = 0;
    let mut i: u64 = 0;
    while total < TARGET_BYTES {
        let body = match i % 20 {
            0 => 60_000,
            1..=5 => 4_000,
            _ => 300,
        };
        let text: String = (0..body).map(|j| (b'a' + ((i as usize + j) % 26) as u8) as char).collect();
        let line = format!(
            "{{\"type\":\"assistant\",\"uuid\":\"{i:032x}\",\"timestamp\":\"2026-12-04T00:00:00Z\",\"message\":{{\"content\":[{{\"type\":\"text\",\"text\":\"{text}\"}}]}}}}"
        );
        total += line.len() + 1;
        lines.push(line.into_bytes());
        i += 1;
    }
    lines
}

fn run<A: Aead + AeadCore>(name: &str, cipher: &A, nonce_len: usize, lines: &[Vec<u8>]) -> String {
    let t = Instant::now();
    let mut sealed = Vec::with_capacity(lines.len());
    for line in lines {
        let nonce = A::generate_nonce(&mut OsRng);
        let mut rec = nonce.to_vec();
        rec.extend(cipher.encrypt(&nonce, line.as_slice()).expect("seal"));
        sealed.push(rec);
    }
    let seal_ms = t.elapsed().as_secs_f64() * 1000.0;
    let t = Instant::now();
    let mut opened_bytes = 0;
    for rec in &sealed {
        let (nonce, ct) = rec.split_at(nonce_len);
        let pt = cipher.decrypt(nonce.into(), ct).expect("open");
        opened_bytes += pt.len();
    }
    let open_ms = t.elapsed().as_secs_f64() * 1000.0;
    let plain: usize = lines.iter().map(|l| l.len()).sum();
    let sealed_bytes: usize = sealed.iter().map(|r| r.len()).sum();
    assert_eq!(opened_bytes, plain);
    format!(
        "{{\"aead\":\"{name}\",\"lines\":{},\"plaintext_bytes\":{plain},\"sealed_bytes\":{sealed_bytes},\"seal_ms\":{seal_ms:.1},\"open_ms\":{open_ms:.1},\"seal_mb_per_s\":{:.0},\"open_mb_per_s\":{:.0}}}",
        lines.len(),
        plain as f64 / 1048576.0 / (seal_ms / 1000.0),
        plain as f64 / 1048576.0 / (open_ms / 1000.0)
    )
}

fn main() {
    let lines = transcript();
    let xc = XChaCha20Poly1305::new(&XChaCha20Poly1305::generate_key(&mut OsRng));
    let gcm = Aes256Gcm::new(&Aes256Gcm::generate_key(&mut OsRng));
    let reps: usize = std::env::args().nth(1).and_then(|a| a.parse().ok()).unwrap_or(3);
    for _ in 0..reps {
        println!("{}", run("XChaCha20Poly1305 (chacha20poly1305 0.10)", &xc, 24, &lines));
        println!("{}", run("AES-256-GCM (aes-gcm 0.10)", &gcm, 12, &lines));
    }
}
