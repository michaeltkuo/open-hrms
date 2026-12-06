//! WP-206: document store rules (PRD DOC-1..8). Pure: validates uploads and decodes their bytes.
//! The encrypted bytes and the access rules live in `hrms-store`.
use chrono::{DateTime, NaiveDate, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::validate::Validator;
use crate::{Error, FieldError, Result};

/// What a file is. Drives confidentiality and who may upload it themselves.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DocumentCategory {
    OfferLetter,
    ContractorAgreement,
    TaxForm,
    I9,
    Identity,
    CertificateOfInsurance,
    BusinessLicense,
    Policy,
    Medical,
    Certification,
    Other,
}

impl DocumentCategory {
    /// The snake_case name used in the database and the API.
    pub fn as_str(self) -> &'static str {
        match self {
            DocumentCategory::OfferLetter => "offer_letter",
            DocumentCategory::ContractorAgreement => "contractor_agreement",
            DocumentCategory::TaxForm => "tax_form",
            DocumentCategory::I9 => "i9",
            DocumentCategory::Identity => "identity",
            DocumentCategory::CertificateOfInsurance => "certificate_of_insurance",
            DocumentCategory::BusinessLicense => "business_license",
            DocumentCategory::Policy => "policy",
            DocumentCategory::Medical => "medical",
            DocumentCategory::Certification => "certification",
            DocumentCategory::Other => "other",
        }
    }

    /// Inverse of `as_str`.
    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "offer_letter" => DocumentCategory::OfferLetter,
            "contractor_agreement" => DocumentCategory::ContractorAgreement,
            "tax_form" => DocumentCategory::TaxForm,
            "i9" => DocumentCategory::I9,
            "identity" => DocumentCategory::Identity,
            "certificate_of_insurance" => DocumentCategory::CertificateOfInsurance,
            "business_license" => DocumentCategory::BusinessLicense,
            "policy" => DocumentCategory::Policy,
            "medical" => DocumentCategory::Medical,
            "certification" => DocumentCategory::Certification,
            "other" => DocumentCategory::Other,
            _ => return None,
        })
    }

    /// I-9, identity and medical files are confidential whatever the upload flag says (DOC-8).
    pub fn always_confidential(self) -> bool {
        matches!(
            self,
            DocumentCategory::I9 | DocumentCategory::Identity | DocumentCategory::Medical
        )
    }
}

/// A stored document's metadata. The bytes are never part of this struct.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Document {
    pub id: Uuid,
    pub organization_id: Uuid,
    /// The worker the file is about. `None` for organization-level files.
    pub worker_id: Option<Uuid>,
    pub category: DocumentCategory,
    pub title: String,
    pub filename: String,
    pub content_type: String,
    pub size_bytes: i64,
    /// Hex SHA-256 of the plaintext bytes.
    pub sha256: String,
    pub confidential: bool,
    pub expires_on: Option<NaiveDate>,
    /// The e-signature this document records, if it is a signed copy.
    pub signature_id: Option<Uuid>,
    pub uploaded_by: Uuid,
    pub archived_at: Option<DateTime<Utc>>,
    pub created_at: DateTime<Utc>,
}

/// Upload request body for `POST /documents`. Content is base64 (standard alphabet).
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NewDocument {
    pub worker_id: Option<Uuid>,
    pub category: DocumentCategory,
    pub title: String,
    pub filename: String,
    pub content_type: String,
    pub content_base64: String,
    pub expires_on: Option<NaiveDate>,
    #[serde(default)]
    pub confidential: bool,
}

/// Largest accepted file, after base64 decoding.
pub const MAX_BYTES: usize = 10 * 1024 * 1024;

/// Content types the store accepts.
pub const ALLOWED_TYPES: &[&str] = &[
    "application/pdf",
    "image/png",
    "image/jpeg",
    "image/heic",
    "text/html",
    "text/plain",
];

/// Whether an upload is confidential: the flag, or a category that is always confidential.
pub fn is_confidential(d: &NewDocument) -> bool {
    d.confidential || d.category.always_confidential()
}

fn check_meta(v: &mut Validator, title: &str, filename: &str, content_type: &str) {
    v.required("title", title, 200);
    v.required("filename", filename, 200);
    v.check(
        !filename
            .chars()
            .any(|c| c == '/' || c == '\\' || c.is_control()),
        "filename",
        "must not contain / or \\ or control characters",
    );
    v.check(
        ALLOWED_TYPES.contains(&content_type),
        "content_type",
        "is not an allowed file type",
    );
}

fn check_size(v: &mut Validator, field: &str, size: usize) {
    v.check(size > 0, field, "is required");
    v.check(size <= MAX_BYTES, field, "must be at most 10 MB");
}

/// Checks an upload and returns its decoded bytes (1..=`MAX_BYTES`).
pub fn validate_new_document(d: &NewDocument) -> Result<Vec<u8>> {
    let mut v = Validator::new();
    check_meta(&mut v, &d.title, &d.filename, &d.content_type);
    let decoded = decode_base64(&d.content_base64);
    match &decoded {
        None => v.error("content_base64", "must be valid standard base64"),
        Some(bytes) => check_size(&mut v, "content_base64", bytes.len()),
    }
    v.finish()?;
    decoded.ok_or_else(|| {
        Error::Validation(vec![FieldError::new(
            "content_base64",
            "must be valid standard base64",
        )])
    })
}

/// Checks metadata and the size of bytes that are already decoded (used by other modules).
pub fn validate_document_meta(
    title: &str,
    filename: &str,
    content_type: &str,
    size: usize,
) -> Result<()> {
    let mut v = Validator::new();
    check_meta(&mut v, title, filename, content_type);
    check_size(&mut v, "content", size);
    v.finish()
}

const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

/// Standard base64 with padding. The inverse of the decoder used by `validate_new_document`.
pub fn encode_base64(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b0 = chunk[0];
        let b1 = chunk.get(1).copied().unwrap_or(0);
        let b2 = chunk.get(2).copied().unwrap_or(0);
        let n = (u32::from(b0) << 16) | (u32::from(b1) << 8) | u32::from(b2);
        // One input byte gives 2 characters, two give 3, three give 4.
        let used = chunk.len() + 1;
        for i in 0..4 {
            if i < used {
                out.push(ALPHABET[((n >> (18 - 6 * i)) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

fn sextet(c: u8) -> Option<u8> {
    Some(match c {
        b'A'..=b'Z' => c - b'A',
        b'a'..=b'z' => c - b'a' + 26,
        b'0'..=b'9' => c - b'0' + 52,
        b'+' => 62,
        b'/' => 63,
        _ => return None,
    })
}

/// Standard base64 with required padding. Returns `None` for any malformed input.
fn decode_base64(s: &str) -> Option<Vec<u8>> {
    let bytes = s.as_bytes();
    if !bytes.len().is_multiple_of(4) {
        return None;
    }
    let groups = bytes.len() / 4;
    let mut out = Vec::with_capacity(groups * 3);
    for (i, group) in bytes.chunks(4).enumerate() {
        let pad = group.iter().rev().take_while(|&&c| c == b'=').count();
        let last = i + 1 == groups;
        if pad > 2 || (pad > 0 && !last) {
            return None;
        }
        let mut n: u32 = 0;
        for &c in &group[..4 - pad] {
            n = (n << 6) | u32::from(sextet(c)?);
        }
        n <<= 6 * (pad as u32);
        out.push((n >> 16) as u8);
        if pad < 2 {
            out.push((n >> 8) as u8);
        }
        if pad < 1 {
            out.push(n as u8);
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Error;

    fn doc(category: DocumentCategory, content: &str) -> NewDocument {
        NewDocument {
            worker_id: None,
            category,
            title: "Handbook".into(),
            filename: "handbook.pdf".into(),
            content_type: "application/pdf".into(),
            content_base64: content.into(),
            expires_on: None,
            confidential: false,
        }
    }

    fn bad_fields(d: &NewDocument) -> Vec<String> {
        match validate_new_document(d) {
            Err(Error::Validation(errs)) => errs.into_iter().map(|e| e.field).collect(),
            other => panic!("expected validation error, got {other:?}"),
        }
    }

    #[test]
    fn valid_upload_returns_decoded_bytes() {
        let d = doc(DocumentCategory::Policy, "aGVsbG8=");
        assert_eq!(validate_new_document(&d).unwrap(), b"hello");
    }

    #[test]
    fn base64_round_trips_all_padding_cases() {
        for bytes in [
            &b""[..],
            b"a",
            b"ab",
            b"abc",
            b"hello world",
            &[0u8, 255, 16, 7],
        ] {
            let s = encode_base64(bytes);
            assert_eq!(s.len() % 4, 0);
            if !bytes.is_empty() {
                assert_eq!(decode_base64(&s).unwrap(), bytes);
            }
        }
        assert_eq!(encode_base64(b"hello world"), "aGVsbG8gd29ybGQ=");
    }

    #[test]
    fn bad_base64_is_rejected() {
        for content in ["aGVsbG8", "!!!!", "aGVs=bG8", "QQ==QQ==", "aGVsbG8*"] {
            assert_eq!(
                bad_fields(&doc(DocumentCategory::Policy, content)),
                ["content_base64"],
                "{content}"
            );
        }
    }

    #[test]
    fn empty_and_oversized_content_are_rejected() {
        assert_eq!(
            bad_fields(&doc(DocumentCategory::Policy, "")),
            ["content_base64"]
        );
        // "AAAA" decodes to 3 zero bytes; this is one group more than MAX_BYTES allows.
        let too_big = "AAAA".repeat(MAX_BYTES / 3 + 1);
        assert_eq!(
            bad_fields(&doc(DocumentCategory::Policy, &too_big)),
            ["content_base64"]
        );
        let at_limit = "AAAA".repeat(MAX_BYTES / 3);
        assert_eq!(
            validate_new_document(&doc(DocumentCategory::Policy, &at_limit))
                .unwrap()
                .len(),
            (MAX_BYTES / 3) * 3
        );
    }

    #[test]
    fn bad_type_title_and_filename_are_rejected() {
        let mut d = doc(DocumentCategory::Policy, "aGVsbG8=");
        d.content_type = "application/x-msdownload".into();
        assert_eq!(bad_fields(&d), ["content_type"]);

        let mut d = doc(DocumentCategory::Policy, "aGVsbG8=");
        d.filename = "../etc/passwd".into();
        assert_eq!(bad_fields(&d), ["filename"]);

        let mut d = doc(DocumentCategory::Policy, "aGVsbG8=");
        d.filename = "a\\b.pdf".into();
        assert_eq!(bad_fields(&d), ["filename"]);

        let mut d = doc(DocumentCategory::Policy, "aGVsbG8=");
        d.filename = "a\nb.pdf".into();
        assert_eq!(bad_fields(&d), ["filename"]);

        let mut d = doc(DocumentCategory::Policy, "aGVsbG8=");
        d.title = "  ".into();
        assert_eq!(bad_fields(&d), ["title"]);

        let mut d = doc(DocumentCategory::Policy, "aGVsbG8=");
        d.title = "x".repeat(201);
        assert_eq!(bad_fields(&d), ["title"]);
    }

    #[test]
    fn i9_identity_and_medical_are_always_confidential() {
        for c in [
            DocumentCategory::I9,
            DocumentCategory::Identity,
            DocumentCategory::Medical,
        ] {
            assert!(c.always_confidential());
            assert!(is_confidential(&doc(c, "aGVsbG8=")));
        }
        assert!(!DocumentCategory::Policy.always_confidential());
        assert!(!is_confidential(&doc(DocumentCategory::Policy, "aGVsbG8=")));
        let mut flagged = doc(DocumentCategory::Policy, "aGVsbG8=");
        flagged.confidential = true;
        assert!(is_confidential(&flagged));
    }

    #[test]
    fn category_names_match_serde() {
        let all = [
            DocumentCategory::OfferLetter,
            DocumentCategory::ContractorAgreement,
            DocumentCategory::TaxForm,
            DocumentCategory::I9,
            DocumentCategory::Identity,
            DocumentCategory::CertificateOfInsurance,
            DocumentCategory::BusinessLicense,
            DocumentCategory::Policy,
            DocumentCategory::Medical,
            DocumentCategory::Certification,
            DocumentCategory::Other,
        ];
        for c in all {
            assert_eq!(DocumentCategory::parse(c.as_str()), Some(c));
            let json = serde_json::to_string(&c).unwrap();
            assert_eq!(json, format!("\"{}\"", c.as_str()));
        }
        assert_eq!(DocumentCategory::parse("passport"), None);
    }

    #[test]
    fn unknown_request_fields_are_refused() {
        let json = r#"{"category":"policy","title":"t","filename":"f.pdf",
            "content_type":"application/pdf","content_base64":"aGVsbG8=","owner":"x"}"#;
        assert!(serde_json::from_str::<NewDocument>(json).is_err());
    }
}
