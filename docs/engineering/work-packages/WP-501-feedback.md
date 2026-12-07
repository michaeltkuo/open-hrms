# WP-501: Feedback notes, 1:1s and goals (FBK-1..5, FBK-7)

Read `../v0.3-v0.5-design.md` first. Migration **0034**.

## Files you own
- `crates/core/src/feedback.rs`, `crates/store/src/feedback.rs`, `crates/api/src/routes/feedback.rs`,
  `crates/store/migrations/0034_feedback.sql`

## Model
```rust
pub enum Visibility { Private /* author + author's management chain + HR */, Shared /* also the worker */, HrOnly }
pub enum NoteKind { Praise, Coaching, Observation, ContractorPerformance }
pub struct FeedbackNote { id, organization_id, worker_id, author_user_id, kind, visibility, body: String /* 1..=10000 */,
    shift_id: Option<Uuid>, event_id: Option<Uuid>, created_at, updated_at }
pub struct OneOnOne { id, organization_id, worker_id, manager_user_id, held_on: NaiveDate, notes: String, shared: bool,
    action_items: Vec<ActionItem> /* JSON */, next_on: Option<NaiveDate>, created_at, updated_at }
pub struct ActionItem { pub text: String, pub owner: String /* "worker" | "manager" */, pub due: Option<NaiveDate>, pub done: bool }
pub enum GoalStatus { Active, Achieved, Dropped }
pub struct Goal { id, organization_id, worker_id, title, description, due: Option<NaiveDate>, status, created_by, created_at, updated_at }
pub struct GoalCheckIn { id, goal_id, author_user_id, note, progress_percent: i32 /* 0..=100 */, at }
```
`ContractorPerformance` notes only on contractors; other kinds only on employees (FBK-7).

## Access
- Write: `FeedbackWrite` (managers, HR, owner).
- Read a note: HR/Owner (`FeedbackRead` + role HrAdmin or Owner) see all; the author sees own; a Manager sees
  `Private`/`Shared` notes on workers whose `manager_id` chain (walk up ≤ 20) includes the manager's own worker_id;
  the worker sees only `Shared`. `HrOnly`: HR/Owner only. Agents: same as their user, never `HrOnly`.
- 1:1s: the manager who held it, HR/Owner; the worker when `shared`. Goals: the worker (and they may add check-ins
  and create own goals), their management chain, HR.
Audit reads of `HrOnly` notes (action "view").

## API
`GET/POST /workers/{id}/feedback` · `PATCH /feedback/{id}` (author only, within 24 h, else 409) ·
`GET/POST /workers/{id}/one-on-ones` · `PATCH /one-on-ones/{id}` · `GET/POST /workers/{id}/goals` · `PATCH /goals/{id}` ·
`POST /goals/{id}/check-ins` · `GET /me/feedback` (shared notes, shared 1:1s, my goals).

## Tests
visibility matrix (HR, author, manager in chain, manager outside chain, worker, agent); contractor kind rule; edit
window; goal check-in by the worker; other org.

## Done when
`cargo test --workspace && cargo clippy --workspace --all-targets -- -D warnings` pass.
