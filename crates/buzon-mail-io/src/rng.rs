// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Daniel Miguel Tejedor

//! Cryptographically secure random token generation with unbiased rejection sampling.

/// Generates `len` characters uniformly sampled from ASCII `alphabet` via OS CSPRNG.
pub fn from_alphabet(len: usize, alphabet: &[u8]) -> Result<String, String> {
    if alphabet.is_empty() || alphabet.len() > 256 {
        return Err("invalid RNG alphabet length".to_string());
    }
    let limit = ((256usize / alphabet.len()) * alphabet.len()) as u16;
    let mut out = String::with_capacity(len);
    let mut buf = [0u8; 64];

    while out.len() < len {
        getrandom::fill(&mut buf).map_err(|e| format!("CSPRNG failed: {e}"))?;
        for &byte in &buf {
            if u16::from(byte) < limit {
                out.push(alphabet[(byte as usize) % alphabet.len()] as char);
                if out.len() == len {
                    break;
                }
            }
        }
    }
    Ok(out)
}

const URL_SAFE: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
const ALPHANUM: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789";

/// Generates `len` URL-safe base64 characters (`A-Za-z0-9-_`).
pub fn url_safe(len: usize) -> Result<String, String> {
    from_alphabet(len, URL_SAFE)
}

/// Generates `len` ASCII alphanumeric characters (`A-Za-z0-9`).
pub fn alphanumeric(len: usize) -> Result<String, String> {
    from_alphabet(len, ALPHANUM)
}
