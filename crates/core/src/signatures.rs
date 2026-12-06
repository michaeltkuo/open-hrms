//! E-signature records (PRD OFR-5, v0.2 WP-204).
//!
//! A signature is a typed name plus an explicit consent tick, stored with the signer's IP,
//! user agent and the SHA-256 of the document that was signed. The record is immutable:
//! there is no update or delete path.
use chrono::{DateTime, SecondsFormat, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::Result;
use crate::validate::Validator;

/// What the signer sends.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SignInput {
    /// The name the signer typed. Must match the expected legal name (see `validate_sign`).
    pub typed_name: String,
    /// The signer ticked the consent box. Must be `true`.
    pub consent: bool,
}

/// Fixed consent wording shown next to the box; stored with every signature.
pub const CONSENT_TEXT: &str = "I agree to sign this document electronically. My typed name is my signature and has the same effect as a handwritten signature.";

/// A stored signature. Immutable once written.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Signature {
    pub id: Uuid,
    pub organization_id: Uuid,
    /// What was signed, e.g. "offer" or "policy_version".
    pub subject_type: String,
    pub subject_id: Uuid,
    /// The user account that signed, if the signer had one.
    pub signer_user_id: Option<Uuid>,
    /// The signer's expected legal name, as on record.
    pub signer_name: String,
    pub signer_email: Option<String>,
    /// The name exactly as typed (trimmed).
    pub typed_name: String,
    /// The consent wording the signer agreed to.
    pub consent_text: String,
    pub ip: String,
    pub user_agent: String,
    pub document_title: String,
    /// Lowercase hex SHA-256 of the signed document bytes.
    pub document_sha256: String,
    pub signed_at: DateTime<Utc>,
    pub created_at: DateTime<Utc>,
}

/// Lowercases, trims and collapses inner whitespace so that name comparison ignores case
/// and spacing differences only.
fn normalize_name(s: &str) -> String {
    s.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

/// Checks a signature attempt: consent must be given, and the typed name must be 2 to 200
/// characters and match `expected_name` after normalization (case and extra spaces ignored).
pub fn validate_sign(input: &SignInput, expected_name: &str) -> Result<()> {
    let mut v = Validator::new();
    v.check(input.consent, "consent", "must be accepted");
    let typed = input.typed_name.trim();
    let len = typed.chars().count();
    v.check(
        (2..=200).contains(&len),
        "typed_name",
        "must be 2 to 200 characters",
    );
    v.check(
        normalize_name(typed) == normalize_name(expected_name),
        "typed_name",
        &format!("must match {expected_name}"),
    );
    v.finish()
}

/// Lowercase hex SHA-256 of `bytes`. Used as the document fingerprint.
pub fn sha256_hex(bytes: &[u8]) -> String {
    sha256(bytes).iter().map(|b| format!("{b:02x}")).collect()
}

/// Escapes the five HTML-significant characters: `& < > " '`.
pub fn html_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#x27;"),
            c => out.push(c),
        }
    }
    out
}

/// An HTML fragment (every user-supplied value escaped) describing the signature. The API
/// wraps it in a page for the certificate route.
pub fn certificate_html(sig: &Signature) -> String {
    let email = sig
        .signer_email
        .as_deref()
        .map(html_escape)
        .unwrap_or_else(|| "not provided".into());
    let signed_at = sig.signed_at.to_rfc3339_opts(SecondsFormat::Secs, true);
    format!(
        "<section class=\"signature-certificate\">\
<h1>Certificate of signature</h1>\
<dl>\
<dt>Document</dt><dd>{title}</dd>\
<dt>Document SHA-256</dt><dd><code>{sha}</code></dd>\
<dt>Signer</dt><dd>{signer}</dd>\
<dt>Typed name</dt><dd>{typed}</dd>\
<dt>Email</dt><dd>{email}</dd>\
<dt>Signed at (UTC)</dt><dd>{signed_at}</dd>\
<dt>IP address</dt><dd>{ip}</dd>\
<dt>User agent</dt><dd>{ua}</dd>\
<dt>Consent</dt><dd>{consent}</dd>\
<dt>Signature ID</dt><dd>{id}</dd>\
</dl>\
</section>",
        title = html_escape(&sig.document_title),
        sha = html_escape(&sig.document_sha256),
        signer = html_escape(&sig.signer_name),
        typed = html_escape(&sig.typed_name),
        email = email,
        signed_at = html_escape(&signed_at),
        ip = html_escape(&sig.ip),
        ua = html_escape(&sig.user_agent),
        consent = html_escape(&sig.consent_text),
        id = sig.id,
    )
}

// ---------- SHA-256 (FIPS 180-4) ----------

const K: [u32; 64] = [
    0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5,
    0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174,
    0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da,
    0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967,
    0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85,
    0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070,
    0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
    0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
];

const H0: [u32; 8] = [
    0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19,
];

fn sha256(input: &[u8]) -> [u8; 32] {
    let bit_len = (input.len() as u64).wrapping_mul(8);
    let mut msg = input.to_vec();
    msg.push(0x80);
    while msg.len() % 64 != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&bit_len.to_be_bytes());

    let mut h = H0;
    for block in msg.chunks_exact(64) {
        let mut w = [0u32; 64];
        for (i, word) in block.chunks_exact(4).enumerate() {
            w[i] = u32::from_be_bytes([word[0], word[1], word[2], word[3]]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }

        let mut v = h;
        for (i, k) in K.iter().enumerate() {
            let [a, b, c, d, e, f, g, hh] = v;
            let big_s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ (!e & g);
            let t1 = hh
                .wrapping_add(big_s1)
                .wrapping_add(ch)
                .wrapping_add(*k)
                .wrapping_add(w[i]);
            let big_s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let t2 = big_s0.wrapping_add(maj);
            v = [t1.wrapping_add(t2), a, b, c, d.wrapping_add(t1), e, f, g];
        }
        for (x, y) in h.iter_mut().zip(v) {
            *x = x.wrapping_add(y);
        }
    }

    let mut out = [0u8; 32];
    for (chunk, word) in out.chunks_exact_mut(4).zip(h) {
        chunk.copy_from_slice(&word.to_be_bytes());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Error;
    use chrono::TimeZone;

    fn input(name: &str, consent: bool) -> SignInput {
        SignInput {
            typed_name: name.into(),
            consent,
        }
    }

    fn sample_signature(title: &str) -> Signature {
        Signature {
            id: Uuid::nil(),
            organization_id: Uuid::nil(),
            subject_type: "offer".into(),
            subject_id: Uuid::nil(),
            signer_user_id: None,
            signer_name: "Ada Lovelace".into(),
            signer_email: Some("ada@example.com".into()),
            typed_name: "Ada Lovelace".into(),
            consent_text: CONSENT_TEXT.into(),
            ip: "203.0.113.7".into(),
            user_agent: "Mozilla/5.0".into(),
            document_title: title.into(),
            document_sha256: sha256_hex(b"abc"),
            signed_at: Utc.with_ymd_and_hms(2026, 1, 2, 3, 4, 5).unwrap(),
            created_at: Utc.with_ymd_and_hms(2026, 1, 2, 3, 4, 5).unwrap(),
        }
    }

    fn fields(r: Result<()>) -> Vec<String> {
        match r {
            Err(Error::Validation(errs)) => errs.into_iter().map(|e| e.field).collect(),
            other => panic!("expected validation error, got {other:?}"),
        }
    }

    #[test]
    fn name_match_ignores_case_and_spacing() {
        let expected = "Ada Lovelace";
        assert!(validate_sign(&input("Ada Lovelace", true), expected).is_ok());
        assert!(validate_sign(&input("  ada    LOVELACE ", true), expected).is_ok());
        assert_eq!(
            fields(validate_sign(&input("Ada Byron", true), expected)),
            ["typed_name"]
        );
    }

    #[test]
    fn consent_must_be_true() {
        assert_eq!(
            fields(validate_sign(&input("Ada Lovelace", false), "Ada Lovelace")),
            ["consent"]
        );
    }

    #[test]
    fn typed_name_length_bounds() {
        assert_eq!(
            fields(validate_sign(&input("A", true), "A")),
            ["typed_name"]
        );
        let long = "x".repeat(201);
        assert_eq!(
            fields(validate_sign(&input(&long, true), &long)),
            ["typed_name"]
        );
        let max = "x".repeat(200);
        assert!(validate_sign(&input(&max, true), &max).is_ok());
    }

    #[test]
    fn sha256_known_vectors() {
        assert_eq!(
            sha256_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert_eq!(
            sha256_hex(b""),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert_eq!(
            sha256_hex(b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq"),
            "248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1"
        );
        // NIST long-message vector: one million 'a' characters.
        assert_eq!(
            sha256_hex(&vec![b'a'; 1_000_000]),
            "cdc76e5c9914fb9281a1c7e284d73e67f1809a48a497200e046d39ccc7112cd0"
        );
    }

    #[test]
    fn html_escape_covers_special_characters() {
        assert_eq!(
            html_escape(r#"<a href="x">'&'</a>"#),
            "&lt;a href=&quot;x&quot;&gt;&#x27;&amp;&#x27;&lt;/a&gt;"
        );
    }

    #[test]
    fn certificate_escapes_script_tags() {
        let html = certificate_html(&sample_signature("<script>alert(1)</script>"));
        assert!(!html.contains("<script>"));
        assert!(html.contains("&lt;script&gt;alert(1)&lt;/script&gt;"));
        assert!(html.contains("ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"));
        assert!(html.contains("2026-01-02T03:04:05Z"));
    }
}
