# WP-210: Offers: draft, send, accept with e-signature, decline, expire, void (§6.4)

Read `../v0.2-design.md` (the flow diagram) first. Table `offers` (migration 0017). Everything it builds on is merged:
templates (209), signatures (204), agreements (205), documents (206), onboarding (211), accounts (203), pending (208),
notifications (202), personnel actions `insert_action_in_tx` (scaffold).

## Files you own
- `crates/core/src/offers.rs`, `crates/store/src/offers.rs`, `crates/api/src/routes/offers.rs`,
  `crates/api/src/routes/public.rs` (public offer routes), `crates/api/src/pending_registry.rs` (add two entries)

## Core
```rust
pub enum OfferStatus { Draft, Sent, Accepted, Declined, Expired, Void }
#[serde(deny_unknown_fields)]
pub struct NewOffer { candidate_first_name, candidate_last_name, candidate_email, worker_type: WorkerType,
    flsa_status: Option<FlsaStatus>, contractor_entity: Option<ContractorEntity>, business_name: Option<String>,
    legal_employer_id: Uuid, home_location_id: Option<Uuid>, department_id: Option<Uuid>, manager_id: Option<Uuid>,
    template_id: Uuid, role_ids: Vec<Uuid>, pay_lines: Vec<PayLineInput>, start_date: NaiveDate, expires_on: NaiveDate,
    custom_clauses: Option<String> }
#[serde(deny_unknown_fields)] pub struct UpdateOffer { /* every NewOffer field as Option (double_option for nullable ones) */ }
pub struct Offer { id, organization_id, worker_id: Option<Uuid>, /* NewOffer fields */, status, sent_at, responded_at,
    signature_id, document_id, decline_reason, letter_sha256, created_by, created_at, updated_at }   // no letter_html, no token hash
pub fn validate_new_offer(o: &NewOffer, today: NaiveDate) -> Result<()>
pub fn pay_terms_html(lines: &[PayLineInput], role_names: &BTreeMap<Uuid, String>) -> String   // escaped <table>
```
Validation: names 1..=100, email valid; employee ⇒ flsa required, contractor_entity absent; contractor ⇒
contractor_entity required, flsa absent (same rule as workers); 1..=10 roles; pay lines valid per
`agreements::validate_new_agreement` (build a `NewAgreement { effective_date: start_date, lines, notes: None }`);
`expires_on` ≥ today and ≤ start_date + 60 days; custom_clauses ≤ 10_000; template kind must match worker type
(offer_letter ↔ employee, contractor_agreement ↔ contractor) — checked in store.

## Store
Permissions: read `OffersRead`, write `OffersWrite`.
- `create_offer` (draft) / `update_offer` (draft only, else Conflict) / `get_offer` / `list_offers(status?)` /
  `preview_letter(id) -> String` (full HTML page; merge context per `templates::MERGE_FIELDS`, pay terms via
  `pay_terms_html`, custom clauses rendered with `templates::render_html`).
- `send_offer(store, actor, id) -> Result<Offer>`: draft only; re-validates (refs exist and are active, template active);
  freezes `letter_html` and `letter_sha256`; creates a link token (`accounts`-style: 32 random bytes hex, store sha256 in
  `link_token_hash`); status `sent`; emails the candidate via `notify` (subject "Your offer from <org>", link
  `{public_url}/o/{token}`); warnings from `agreements::warnings` are returned but don't block.
- `void_offer(store, actor, id, reason)`: draft or sent → void (token stops working).
- Public (no actor; look up by token hash; NotFound unless status `sent` and `expires_on >= today`):
  - `public_view(store, token) -> PublicOffer { organization_name, candidate_name, worker_type, start_date, expires_on, letter_html, consent_text }`
  - `public_accept(store, token, sign: SignInput, client: (ip, ua)) -> Result<AcceptResult>` — one transaction, as the
    system actor `Actor::system(org)`:
    1. create the worker (status candidate) from the offer (names, email, type, employer, location, department, manager,
       flsa, contractor_entity, business_name, start_date) — use `workers::create_worker` logic; if it isn't callable in a
       tx, add `pub async fn create_worker_in_tx` next to it **in `crates/store/src/workers.rs` (allowed: append this one fn,
       and make `create_worker` call it)**;
    2. `signatures::record_signature_in_tx` (subject "offer", signer name "first last", document = frozen `letter_html` bytes);
    3. `documents::store_document_in_tx` with the letter + `signatures::certificate_html` appended as one HTML page
       (category offer_letter or contractor_agreement, `text/html`);
    4. `agreements::create_agreement_in_tx` (effective start_date, source_offer_id);
    5. `personnel_actions::insert_action_in_tx` type `hire`, status `approved`, effective start_date, reason "offer_accepted",
       change {status active, start_date};
    6. `onboarding::generate_checklist_in_tx`;
    7. `accounts::create_invite_in_tx` (queues the invite email);
    8. offer → accepted, worker_id, signature_id, document_id, responded_at; notify `OffersWrite` holders
       ("<name> accepted the offer").
  - `public_decline(store, token, reason: Option<String>)` → declined; notify `OffersWrite` holders.
- `expire_offers(store, organization_id, today) -> usize`: sent offers with `expires_on < today` → expired (system).
Agents: in the API, `send` and `void` by an agent token create pending actions (kinds `offer.send`, `offer.void`,
notify permission `OffersWrite`) and return 202. Add both executors to `pending_registry.rs`.

## API
`GET/POST /offers` · `GET/PATCH /offers/{id}` · `GET /offers/{id}/letter` (text/html preview, or the frozen letter once sent) ·
`POST /offers/{id}/send` · `POST /offers/{id}/void {"reason"}` ·
public: `GET /public/offers/{token}` · `POST /public/offers/{token}/accept {"typed_name","consent"}` (uses `ClientInfo`) ·
`POST /public/offers/{token}/decline {"reason"}`.

## Tests (minimum)
End to end in store: create → send (outbox has the link) → public_view → accept with the right name → worker candidate,
agreement v1 with the pay lines, approved hire action with the start date, document whose content contains the
certificate and signature id, onboarding checklist, invite email queued; offer accepted. Accept twice → 404.
Wrong typed name → 422 and nothing created. Decline. Expired (today > expires_on) → 404 and `expire_offers` marks it.
Void then view → 404. Update a sent offer → 409. Agent send → 202 pending; human approves pending → sent.
Contractor offer with an offer_letter template → 422. API: each route once.

## Done when
`cargo test --workspace && cargo clippy --workspace -- -D warnings` pass.
