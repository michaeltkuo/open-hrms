//! Document templates and the merge renderer (PRD OFR-1, v0.2 WP-209).
//!
//! A template body is plain text with a small Markdown subset and merge fields such as
//! `{{ candidate.full_name }}`. Rendering is pure: callers pass a context map and get an
//! HTML fragment (or a full page). Offers copy the rendered HTML at send time, so editing a
//! template never changes a sent offer.
use std::collections::BTreeMap;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::Result;
use crate::signatures::html_escape;
use crate::validate::Validator;

/// Merge fields a template body may use. Any other `{{ name }}` is a validation error.
pub const MERGE_FIELDS: &[&str] = &[
    "organization.name",
    "legal_employer.name",
    "legal_employer.address",
    "candidate.first_name",
    "candidate.last_name",
    "candidate.full_name",
    "candidate.email",
    "offer.worker_type",
    "offer.start_date",
    "offer.expires_on",
    "offer.roles",
    "offer.location",
    "offer.department",
    "offer.manager",
    "offer.pay_terms_html",
    "offer.custom_clauses_html",
    "today",
];

/// Values for merge fields, keyed by field name.
pub type MergeContext = BTreeMap<String, String>;

/// Maximum template name length in characters.
pub const MAX_NAME: usize = 100;
/// Maximum template body length in characters.
pub const MAX_BODY: usize = 50_000;

/// What a template produces.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TemplateKind {
    OfferLetter,
    ContractorAgreement,
}

impl TemplateKind {
    /// The stored text form.
    pub fn as_str(self) -> &'static str {
        match self {
            TemplateKind::OfferLetter => "offer_letter",
            TemplateKind::ContractorAgreement => "contractor_agreement",
        }
    }

    /// Parses the stored text form.
    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "offer_letter" => TemplateKind::OfferLetter,
            "contractor_agreement" => TemplateKind::ContractorAgreement,
            _ => return None,
        })
    }
}

/// Input for creating a template.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NewTemplate {
    pub kind: TemplateKind,
    pub name: String,
    pub body: String,
}

/// Input for changing a template. Absent fields are left alone.
#[derive(Debug, Clone, Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub struct UpdateTemplate {
    pub name: Option<String>,
    pub body: Option<String>,
    pub active: Option<bool>,
}

/// A stored template.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Template {
    pub id: Uuid,
    pub organization_id: Uuid,
    pub kind: TemplateKind,
    pub name: String,
    pub body: String,
    pub active: bool,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

/// Checks a template body: non-empty, at most `MAX_BODY` characters, and every merge field
/// is one of `MERGE_FIELDS`. Each unknown name is reported as its own error on `body`.
pub fn validate_body(body: &str) -> Result<()> {
    let mut v = Validator::new();
    v.required("body", body, MAX_BODY);
    for name in merge_field_names(body) {
        if !MERGE_FIELDS.contains(&name.as_str()) {
            v.error("body", &format!("unknown merge field: {name}"));
        }
    }
    v.finish()
}

/// Validates a new template (name 1..=100 characters, body rules as in `validate_body`).
pub fn validate_new_template(input: &NewTemplate) -> Result<()> {
    let mut v = Validator::new();
    v.required("name", &input.name, MAX_NAME);
    v.finish()?;
    validate_body(&input.body)
}

/// Validates the fields present in an update.
pub fn validate_update_template(input: &UpdateTemplate) -> Result<()> {
    let mut v = Validator::new();
    if let Some(name) = &input.name {
        v.required("name", name, MAX_NAME);
    }
    v.finish()?;
    match &input.body {
        Some(body) => validate_body(body),
        None => Ok(()),
    }
}

/// Names of every `{{ ... }}` field in a body, trimmed, in order of appearance.
fn merge_field_names(body: &str) -> Vec<String> {
    let mut names = Vec::new();
    let mut rest = body;
    while let Some(start) = rest.find("{{") {
        let after = &rest[start + 2..];
        let Some(end) = after.find("}}") else { break };
        names.push(after[..end].trim().to_string());
        rest = &after[end + 2..];
    }
    names
}

/// Renders a template body to an HTML fragment. A field missing from `ctx` renders as an
/// empty string. Field values are escaped, except names ending in `_html`, which are
/// inserted as given (they are built by our own code).
pub fn render_html(body: &str, ctx: &MergeContext) -> String {
    let mut blocks = Vec::new();
    let mut current: Vec<&str> = Vec::new();
    for line in body.lines() {
        if line.trim().is_empty() {
            if !current.is_empty() {
                blocks.push(render_block(&current, ctx));
                current.clear();
            }
        } else {
            current.push(line.trim());
        }
    }
    if !current.is_empty() {
        blocks.push(render_block(&current, ctx));
    }
    blocks.join("\n")
}

/// Renders one block (lines with no blank line between them). A leading heading line is
/// emitted on its own and the rest of the block is rendered as another block.
fn render_block(lines: &[&str], ctx: &MergeContext) -> String {
    let Some(first) = lines.first() else {
        return String::new();
    };
    let (tag, text) = if let Some(t) = first.strip_prefix("## ") {
        ("h2", t)
    } else if let Some(t) = first.strip_prefix("# ") {
        ("h1", t)
    } else {
        ("", "")
    };
    if !tag.is_empty() {
        let heading = format!("<{tag}>{}</{tag}>", render_inline(text, ctx));
        let rest = &lines[1..];
        return if rest.is_empty() {
            heading
        } else {
            format!("{heading}\n{}", render_block(rest, ctx))
        };
    }
    if first.starts_with("- ") {
        let n = lines.iter().take_while(|l| l.starts_with("- ")).count();
        let items: String = lines[..n]
            .iter()
            .map(|l| format!("<li>{}</li>", render_inline(&l[2..], ctx)))
            .collect();
        let list = format!("<ul>{items}</ul>");
        let rest = &lines[n..];
        return if rest.is_empty() {
            list
        } else {
            format!("{list}\n{}", render_block(rest, ctx))
        };
    }
    let body: Vec<String> = lines.iter().map(|l| render_inline(l, ctx)).collect();
    format!("<p>{}</p>", body.join("<br>"))
}

/// Renders the inline content of one line: merge fields, then `**bold**`, escaping plain text.
fn render_inline(line: &str, ctx: &MergeContext) -> String {
    let mut out = String::new();
    let mut bold = false;
    let mut rest = line;
    loop {
        let Some(start) = rest.find("{{") else {
            push_text(&mut out, rest, &mut bold);
            break;
        };
        let after = &rest[start + 2..];
        let Some(end) = after.find("}}") else {
            push_text(&mut out, rest, &mut bold);
            break;
        };
        push_text(&mut out, &rest[..start], &mut bold);
        let name = after[..end].trim();
        let value = ctx.get(name).map(String::as_str).unwrap_or("");
        if name.ends_with("_html") {
            out.push_str(value);
        } else {
            out.push_str(&html_escape(value));
        }
        rest = &after[end + 2..];
    }
    if bold {
        out.push_str("</strong>");
    }
    out
}

/// Appends escaped plain text, turning each `**` into a `<strong>` or `</strong>` tag.
fn push_text(out: &mut String, text: &str, bold: &mut bool) {
    for (i, part) in text.split("**").enumerate() {
        if i > 0 {
            out.push_str(if *bold { "</strong>" } else { "<strong>" });
            *bold = !*bold;
        }
        out.push_str(&html_escape(part));
    }
}

/// Wraps an HTML fragment in a standalone UTF-8 page with simple print styles.
pub fn html_page(title: &str, fragment: &str) -> String {
    format!(
        "<!DOCTYPE html>\n<html lang=\"en\">\n<head>\n<meta charset=\"utf-8\">\n<title>{}</title>\n\
         <style>\n\
         body {{ font-family: Georgia, \"Times New Roman\", serif; color: #111; max-width: 720px; margin: 2rem auto; line-height: 1.5; }}\n\
         h1 {{ font-size: 1.6rem; margin-bottom: 0.5rem; }}\n\
         h2 {{ font-size: 1.25rem; margin-top: 1.5rem; }}\n\
         p, li {{ margin: 0.6rem 0; }}\n\
         @media print {{ body {{ margin: 0; max-width: none; }} a {{ color: inherit; }} }}\n\
         </style>\n</head>\n<body>\n{}\n</body>\n</html>\n",
        html_escape(title),
        fragment
    )
}

/// Realistic merge values for previews.
pub fn sample_context() -> MergeContext {
    [
        ("organization.name", "Acme Studio"),
        ("legal_employer.name", "Acme Studio LLC"),
        ("legal_employer.address", "1 Main St, Orlando, FL 32801"),
        ("candidate.first_name", "Jane"),
        ("candidate.last_name", "Doe"),
        ("candidate.full_name", "Jane Doe"),
        ("candidate.email", "jane.doe@example.com"),
        ("offer.worker_type", "Full-time employee"),
        ("offer.start_date", "January 11, 2027"),
        ("offer.expires_on", "December 20, 2026"),
        ("offer.roles", "Photo Editor"),
        ("offer.location", "Orlando HQ"),
        ("offer.department", "Production"),
        ("offer.manager", "Sam Lee"),
        (
            "offer.pay_terms_html",
            "<p>Salary: $58,000.00 per year, paid semi-monthly.</p>",
        ),
        (
            "offer.custom_clauses_html",
            "<p>Relocation is not included.</p>",
        ),
        ("today", "December 6, 2026"),
    ]
    .into_iter()
    .map(|(k, v)| (k.to_string(), v.to_string()))
    .collect()
}

/// The starter templates installed for a new organization: one W-2 offer letter and one
/// 1099 contractor agreement. The contractor text avoids employee language.
pub fn default_templates() -> Vec<NewTemplate> {
    vec![
        NewTemplate {
            kind: TemplateKind::OfferLetter,
            name: "Offer letter (W-2)".into(),
            body: "# Offer letter\n\n\
                   {{ today }}\n\n\
                   Dear {{ candidate.full_name }},\n\n\
                   **{{ organization.name }}** is pleased to offer you a position as {{ offer.roles }} \
                   at {{ legal_employer.name }}, {{ legal_employer.address }}.\n\n\
                   - Start date: {{ offer.start_date }}\n\
                   - Work location: {{ offer.location }}\n\
                   - Department: {{ offer.department }}\n\
                   - Reports to: {{ offer.manager }}\n\n\
                   ## Compensation\n\n\
                   {{ offer.pay_terms_html }}\n\n\
                   ## Additional terms\n\n\
                   {{ offer.custom_clauses_html }}\n\n\
                   This offer expires on {{ offer.expires_on }}. Please review it and respond through the \
                   link we sent to {{ candidate.email }}.\n\n\
                   We look forward to working with you.\n"
                .into(),
        },
        NewTemplate {
            kind: TemplateKind::ContractorAgreement,
            name: "Independent contractor agreement (1099)".into(),
            body: "# Independent contractor agreement\n\n\
                   {{ today }}\n\n\
                   This agreement is between {{ legal_employer.name }}, {{ legal_employer.address }} \
                   (the Company), and {{ candidate.full_name }}, {{ candidate.email }} (the Contractor).\n\n\
                   ## Services\n\n\
                   The Contractor will provide services as {{ offer.roles }} for {{ organization.name }}, \
                   starting on {{ offer.start_date }}. The Contractor controls the manner and means of the \
                   work and sets their own schedule.\n\n\
                   ## Compensation\n\n\
                   {{ offer.pay_terms_html }}\n\n\
                   The Contractor is responsible for their own taxes. The Company will report payments on Form 1099.\n\n\
                   ## Additional terms\n\n\
                   {{ offer.custom_clauses_html }}\n\n\
                   Either party may end this agreement with written notice as set out in the Company's \
                   standard terms.\n"
                .into(),
        },
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Error;

    fn ctx(pairs: &[(&str, &str)]) -> MergeContext {
        pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect()
    }

    #[test]
    fn values_are_escaped() {
        let c = ctx(&[("candidate.full_name", "<b>Jane</b> & co")]);
        let html = render_html("Hi {{ candidate.full_name }}", &c);
        assert_eq!(html, "<p>Hi &lt;b&gt;Jane&lt;/b&gt; &amp; co</p>");
    }

    #[test]
    fn body_text_is_escaped() {
        let html = render_html("<script>alert(1)</script> & more", &MergeContext::new());
        assert_eq!(
            html,
            "<p>&lt;script&gt;alert(1)&lt;/script&gt; &amp; more</p>"
        );
    }

    #[test]
    fn headings_lists_and_paragraphs() {
        let body = "# Title\n\n## Sub\n\nFirst line\nsecond line\n\n- one\n- two\n";
        assert_eq!(
            render_html(body, &MergeContext::new()),
            "<h1>Title</h1>\n<h2>Sub</h2>\n<p>First line<br>second line</p>\n<ul><li>one</li><li>two</li></ul>"
        );
    }

    #[test]
    fn heading_followed_by_text_in_same_block() {
        assert_eq!(
            render_html("# Title\nBody text", &MergeContext::new()),
            "<h1>Title</h1>\n<p>Body text</p>"
        );
    }

    #[test]
    fn bold_markup() {
        assert_eq!(
            render_html(
                "A **bold** word and **{{ today }}**",
                &ctx(&[("today", "Jan 1")])
            ),
            "<p>A <strong>bold</strong> word and <strong>Jan 1</strong></p>"
        );
    }

    #[test]
    fn unclosed_bold_is_closed_at_end_of_line() {
        assert_eq!(
            render_html("**open", &MergeContext::new()),
            "<p><strong>open</strong></p>"
        );
    }

    #[test]
    fn merge_fields_allow_spaces_and_missing_values_render_empty() {
        let c = ctx(&[("today", "Dec 6")]);
        assert_eq!(render_html("{{  today }}", &c), "<p>Dec 6</p>");
        assert_eq!(render_html("[{{today}}]", &c), "<p>[Dec 6]</p>");
        assert_eq!(render_html("[{{ offer.roles }}]", &c), "<p>[]</p>");
    }

    #[test]
    fn html_fields_are_not_escaped() {
        let c = ctx(&[("offer.pay_terms_html", "<p>Salary &amp; bonus</p>")]);
        assert_eq!(
            render_html("{{ offer.pay_terms_html }}", &c),
            "<p><p>Salary &amp; bonus</p></p>"
        );
    }

    #[test]
    fn unknown_merge_fields_are_rejected() {
        let Err(Error::Validation(errs)) = validate_body("Hi {{ candidate.nickname }} {{ bogus }}")
        else {
            panic!("unknown fields must fail")
        };
        assert_eq!(errs.len(), 2);
        assert!(errs.iter().all(|e| e.field == "body"));
        assert!(errs[0].message.contains("candidate.nickname"));
        assert!(errs[1].message.contains("bogus"));
    }

    #[test]
    fn known_merge_fields_and_plain_braces_validate() {
        assert!(validate_body("{{ today }} and { single } braces").is_ok());
        assert!(validate_body("unclosed {{ today").is_ok());
    }

    #[test]
    fn empty_body_is_rejected() {
        assert!(matches!(validate_body("   "), Err(Error::Validation(_))));
    }

    #[test]
    fn new_template_name_rules() {
        let ok = NewTemplate {
            kind: TemplateKind::OfferLetter,
            name: "Letter".into(),
            body: "x".into(),
        };
        assert!(validate_new_template(&ok).is_ok());
        let blank = NewTemplate {
            name: " ".into(),
            ..ok.clone()
        };
        assert!(matches!(
            validate_new_template(&blank),
            Err(Error::Validation(e)) if e[0].field == "name"
        ));
        let long = NewTemplate {
            name: "n".repeat(MAX_NAME + 1),
            ..ok
        };
        assert!(validate_new_template(&long).is_err());
    }

    #[test]
    fn update_validates_only_present_fields() {
        assert!(validate_update_template(&UpdateTemplate::default()).is_ok());
        let bad = UpdateTemplate {
            body: Some("{{ nope }}".into()),
            ..Default::default()
        };
        assert!(validate_update_template(&bad).is_err());
    }

    #[test]
    fn kind_round_trips() {
        for k in [TemplateKind::OfferLetter, TemplateKind::ContractorAgreement] {
            assert_eq!(TemplateKind::parse(k.as_str()), Some(k));
        }
        assert_eq!(TemplateKind::parse("nope"), None);
    }

    #[test]
    fn html_page_wraps_fragment_with_title() {
        let page = html_page("Offer <1>", "<p>Hi</p>");
        assert!(page.starts_with("<!DOCTYPE html>"));
        assert!(page.contains("<meta charset=\"utf-8\">"));
        assert!(page.contains("<title>Offer &lt;1&gt;</title>"));
        assert!(page.contains("<body>\n<p>Hi</p>"));
        assert!(page.contains("@media print"));
    }

    #[test]
    fn sample_context_covers_every_merge_field() {
        let c = sample_context();
        for f in MERGE_FIELDS {
            assert!(c.contains_key(*f), "sample context missing {f}");
        }
    }

    #[test]
    fn default_templates_validate() {
        let defaults = default_templates();
        assert_eq!(defaults.len(), 2);
        for t in &defaults {
            validate_new_template(t).unwrap();
        }
        assert!(defaults.iter().any(|t| t.kind == TemplateKind::OfferLetter));
        assert!(
            defaults
                .iter()
                .any(|t| t.kind == TemplateKind::ContractorAgreement)
        );
    }

    #[test]
    fn default_contractor_template_avoids_employee_wording() {
        let t = default_templates()
            .into_iter()
            .find(|t| t.kind == TemplateKind::ContractorAgreement)
            .unwrap();
        let lower = t.body.to_lowercase();
        for word in ["employment", "employee", "hire"] {
            assert!(
                !lower.contains(word),
                "contractor template contains {word:?}"
            );
        }
    }
}
