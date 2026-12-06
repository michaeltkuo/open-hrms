//! Bulk worker import (WP-207, PPL-7). Parses CSV with `hrms_core::imports`, then runs each row through
//! the worker services, one row at a time, so one bad row never stops the others.
//!
//! Permission: `ImportsRun` and `WorkersWrite`, and `SensitiveWrite` when any row has a TIN or date of
//! birth (checked for the whole file before anything is written). A dry run validates every row,
//! including duplicate checks, and writes nothing.
//!
//! Each row is written by the existing services: `create_worker`, then `set_sensitive` (a separate
//! transaction), then, for `hire_started` rows, a hire action in its own transaction. A failure after
//! the first step leaves the worker created as a candidate; the row is reported as `error` with its
//! `worker_id` so it can be fixed by hand.
use std::collections::{BTreeMap, HashSet};

use chrono::{DateTime, NaiveDate, Utc};
use hrms_core::auth::{Actor, Permission};
use hrms_core::ids::new_id;
use hrms_core::imports::{self as rules, ParsedRow, Profile, RowInput};
use hrms_core::organization::Address;
use hrms_core::personnel_actions::{ActionStatus, ActionType, NewPersonnelAction};
use hrms_core::workers::*;
use hrms_core::{Error, FieldError, Result};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::Store;
use crate::audit;
use crate::db::{db_err, now};
use crate::personnel_actions::insert_action_in_tx;
use crate::workers::{apply_employment_change, create_worker, set_sensitive};

const PROFILE: &str = "import_profile";

// ---------- request and report ----------

/// Body of `POST /imports/workers`. Unknown fields are rejected.
///
/// Not `Debug`: `csv` holds TINs and dates of birth.
#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ImportRequest {
    /// A built-in profile name (`open_hrms`, `patriot_employees`) or a saved profile id.
    pub profile: String,
    pub csv: String,
    pub legal_employer_id: Uuid,
    pub default_worker_type: WorkerType,
    #[serde(default)]
    pub dry_run: bool,
    /// Rows with a start date on or before today become active through an applied `hire` action
    /// (reason "import").
    #[serde(default)]
    pub hire_started: bool,
    /// Import rows that match an existing worker or an earlier row instead of skipping them.
    #[serde(default)]
    pub allow_duplicates: bool,
}

/// What happened to one row.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RowStatus {
    Created,
    WouldCreate,
    Duplicate,
    Error,
}

/// The outcome of one data row.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct RowResult {
    /// 1-based data row number (the header is not counted).
    pub row: usize,
    pub status: RowStatus,
    /// Set when the worker record exists (created, or created and then failed on a later step).
    pub worker_id: Option<Uuid>,
    pub name: String,
    pub errors: Vec<FieldError>,
}

/// The result of `import_workers`.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ImportReport {
    pub dry_run: bool,
    /// Workers created by this run. Always 0 on a dry run; see `rows` for `would_create`.
    pub created: usize,
    pub errors: usize,
    pub duplicates: usize,
    pub rows: Vec<RowResult>,
    /// Notes about the profile or the run.
    pub note: Option<String>,
}

// ---------- saved profiles ----------

/// A saved column mapping for this organization.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SavedProfile {
    pub id: Uuid,
    pub organization_id: Uuid,
    pub name: String,
    pub mapping: BTreeMap<String, String>,
    pub date_format: String,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

/// A profile as listed: the built-in ones (no id) and the organization's saved ones.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ProfileInfo {
    pub id: Option<Uuid>,
    pub builtin: bool,
    pub name: String,
    pub mapping: BTreeMap<String, String>,
    pub date_format: String,
}

/// Body of `POST /import-profiles`.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NewImportProfile {
    pub name: String,
    pub mapping: BTreeMap<String, String>,
    /// strftime pattern for dates in the file. Defaults to `%Y-%m-%d`.
    #[serde(default)]
    pub date_format: Option<String>,
}

#[derive(sqlx::FromRow)]
struct ProfileRow {
    id: Uuid,
    organization_id: Uuid,
    name: String,
    mapping: String,
    date_format: String,
    created_at: DateTime<Utc>,
    updated_at: DateTime<Utc>,
}

fn profile_from_row(r: ProfileRow) -> Result<SavedProfile> {
    let mapping = serde_json::from_str(&r.mapping).map_err(Error::internal)?;
    Ok(SavedProfile {
        id: r.id,
        organization_id: r.organization_id,
        name: r.name,
        mapping,
        date_format: r.date_format,
        created_at: r.created_at,
        updated_at: r.updated_at,
    })
}

const PROFILE_COLS: &str =
    "id, organization_id, name, mapping, date_format, created_at, updated_at";

/// Creates a saved profile. Names are unique per organization and cannot reuse a built-in name.
/// Audited as `create`.
pub async fn save_profile(
    store: &Store,
    actor: &Actor,
    input: NewImportProfile,
) -> Result<SavedProfile> {
    actor.require(Permission::ImportsRun)?;
    let name = input.name.trim().to_string();
    let date_format = input.date_format.unwrap_or_else(|| "%Y-%m-%d".into());
    rules::validate_profile(&name, &input.mapping, &date_format)?;
    if rules::builtin_profile(&name).is_some() {
        return Err(Error::Conflict(format!(
            "{name} is the name of a built-in profile"
        )));
    }
    let t = now();
    let p = SavedProfile {
        id: new_id(),
        organization_id: actor.organization_id,
        name,
        mapping: input.mapping,
        date_format,
        created_at: t,
        updated_at: t,
    };
    let mapping_json = serde_json::to_string(&p.mapping).map_err(Error::internal)?;
    let mut tx = store.begin().await?;
    let taken = sqlx::query_scalar::<_, i64>(
        "SELECT COUNT(*) FROM import_profiles WHERE organization_id = ? AND name = ?",
    )
    .bind(actor.organization_id)
    .bind(&p.name)
    .fetch_one(&mut *tx)
    .await
    .map_err(db_err)?;
    if taken > 0 {
        return Err(Error::Conflict(format!(
            "an import profile named {} already exists",
            p.name
        )));
    }
    sqlx::query(
        "INSERT INTO import_profiles (id, organization_id, name, entity, mapping, date_format,
             created_at, updated_at)
         VALUES (?, ?, ?, 'worker', ?, ?, ?, ?)",
    )
    .bind(p.id)
    .bind(p.organization_id)
    .bind(&p.name)
    .bind(mapping_json)
    .bind(&p.date_format)
    .bind(p.created_at)
    .bind(p.updated_at)
    .execute(&mut *tx)
    .await
    .map_err(db_err)?;
    audit::record(
        &mut tx,
        actor,
        "create",
        PROFILE,
        p.id,
        None::<&()>,
        Some(&p),
    )
    .await?;
    tx.commit().await.map_err(db_err)?;
    Ok(p)
}

/// Lists the built-in profiles, then the organization's saved profiles by name.
pub async fn list_profiles(store: &Store, actor: &Actor) -> Result<Vec<ProfileInfo>> {
    actor.require(Permission::ImportsRun)?;
    let mut out: Vec<ProfileInfo> = rules::builtin_profiles()
        .into_iter()
        .map(|p| ProfileInfo {
            id: None,
            builtin: true,
            name: p.name,
            mapping: p.mapping,
            date_format: p.date_format,
        })
        .collect();
    let rows = sqlx::query_as::<_, ProfileRow>(sqlx::AssertSqlSafe(format!(
        "SELECT {PROFILE_COLS} FROM import_profiles WHERE organization_id = ? ORDER BY name"
    )))
    .bind(actor.organization_id)
    .fetch_all(&store.pool)
    .await
    .map_err(db_err)?;
    for r in rows {
        let p = profile_from_row(r)?;
        out.push(ProfileInfo {
            id: Some(p.id),
            builtin: false,
            name: p.name,
            mapping: p.mapping,
            date_format: p.date_format,
        });
    }
    Ok(out)
}

/// Reads one saved profile. Another organization's profile reads as not found.
pub async fn get_profile(store: &Store, actor: &Actor, id: Uuid) -> Result<SavedProfile> {
    actor.require(Permission::ImportsRun)?;
    let row = sqlx::query_as::<_, ProfileRow>(sqlx::AssertSqlSafe(format!(
        "SELECT {PROFILE_COLS} FROM import_profiles WHERE organization_id = ? AND id = ?"
    )))
    .bind(actor.organization_id)
    .bind(id)
    .fetch_optional(&store.pool)
    .await
    .map_err(db_err)?
    .ok_or(Error::NotFound(PROFILE))?;
    profile_from_row(row)
}

/// Resolves `ImportRequest::profile`: a built-in name, or a saved profile id.
async fn resolve_profile(store: &Store, org: Uuid, name_or_id: &str) -> Result<Profile> {
    let key = name_or_id.trim();
    if let Some(p) = rules::builtin_profile(key) {
        return Ok(p);
    }
    let Ok(id) = Uuid::parse_str(key) else {
        return Err(Error::Validation(vec![FieldError::new(
            "profile",
            "must be a built-in profile name or a saved profile id",
        )]));
    };
    let row = sqlx::query_as::<_, ProfileRow>(sqlx::AssertSqlSafe(format!(
        "SELECT {PROFILE_COLS} FROM import_profiles WHERE organization_id = ? AND id = ?"
    )))
    .bind(org)
    .bind(id)
    .fetch_optional(&store.pool)
    .await
    .map_err(db_err)?
    .ok_or(Error::NotFound(PROFILE))?;
    let p = profile_from_row(row)?;
    Ok(Profile {
        name: p.name,
        mapping: p.mapping,
        date_format: p.date_format,
    })
}

// ---------- the import ----------

/// Reference data and the duplicate keys for one organization, loaded once per run.
struct Lookups {
    locations: Vec<(Uuid, String)>,
    departments: Vec<(Uuid, String)>,
    /// Lowercased emails of existing workers.
    emails: HashSet<String>,
    /// (lowercased first name, lowercased last name) of existing workers.
    names: HashSet<(String, String)>,
}

async fn load_lookups(store: &Store, org: Uuid) -> Result<Lookups> {
    let locations = sqlx::query_as::<_, (Uuid, String)>(
        "SELECT id, name FROM work_locations WHERE organization_id = ? AND active = 1",
    )
    .bind(org)
    .fetch_all(&store.pool)
    .await
    .map_err(db_err)?;
    let departments = sqlx::query_as::<_, (Uuid, String)>(
        "SELECT id, name FROM departments WHERE organization_id = ? AND active = 1",
    )
    .bind(org)
    .fetch_all(&store.pool)
    .await
    .map_err(db_err)?;
    let people = sqlx::query_as::<_, (Option<String>, String, String)>(
        "SELECT email, legal_first_name, legal_last_name FROM workers WHERE organization_id = ?",
    )
    .bind(org)
    .fetch_all(&store.pool)
    .await
    .map_err(db_err)?;
    let mut emails = HashSet::new();
    let mut names = HashSet::new();
    for (email, first, last) in people {
        if let Some(e) = email {
            emails.insert(e.trim().to_lowercase());
        }
        names.insert(name_key(&first, &last));
    }
    Ok(Lookups {
        locations,
        departments,
        emails,
        names,
    })
}

fn name_key(first: &str, last: &str) -> (String, String) {
    (first.trim().to_lowercase(), last.trim().to_lowercase())
}

/// Finds one active record by case-insensitive name. Missing or ambiguous names are errors.
fn find_named(
    items: &[(Uuid, String)],
    name: &str,
    what: &str,
) -> std::result::Result<Uuid, String> {
    let hits: Vec<Uuid> = items
        .iter()
        .filter(|(_, n)| n.trim().eq_ignore_ascii_case(name))
        .map(|(id, _)| *id)
        .collect();
    match hits.as_slice() {
        [one] => Ok(*one),
        [] => Err(format!("no active {what} named {name}")),
        _ => Err(format!("{what} {name} is ambiguous: more than one match")),
    }
}

/// "123456789" → "123-45-6789". The core rules guarantee nine digits.
fn format_ssn(digits: &str) -> String {
    format!(
        "{}-{}-{}",
        digits.get(..3).unwrap_or_default(),
        digits.get(3..5).unwrap_or_default(),
        digits.get(5..).unwrap_or_default()
    )
}

/// One row, checked and turned into the calls the services need. Nothing is written yet.
struct Prepared {
    new_worker: NewWorker,
    sensitive: Option<SensitivePatch>,
    /// Start date for the applied hire action, when the row starts today or earlier.
    hire_date: Option<NaiveDate>,
    key_email: Option<String>,
    key_name: (String, String),
}

fn prepare(
    input: &RowInput,
    lookups: &Lookups,
    req: &ImportRequest,
    today: NaiveDate,
) -> std::result::Result<Prepared, Vec<FieldError>> {
    let mut errs = Vec::new();
    let mut resolve = |r: std::result::Result<Uuid, String>, field: &str| match r {
        Ok(id) => Some(id),
        Err(m) => {
            errs.push(FieldError::new(field, m));
            None
        }
    };
    let home_location_id = input.location_name.as_deref().and_then(|n| {
        resolve(
            find_named(&lookups.locations, n, "work location"),
            "location_name",
        )
    });
    let department_id = input.department_name.as_deref().and_then(|n| {
        resolve(
            find_named(&lookups.departments, n, "department"),
            "department_name",
        )
    });

    let address = if input.address_line1.is_some()
        || input.city.is_some()
        || input.state.is_some()
        || input.postal_code.is_some()
    {
        Some(Address {
            line1: input.address_line1.clone().unwrap_or_default(),
            line2: input.address_line2.clone(),
            city: input.city.clone().unwrap_or_default(),
            state: input.state.clone().unwrap_or_default(),
            postal_code: input.postal_code.clone().unwrap_or_default(),
        })
    } else {
        None
    };
    let contractor_entity = match input.worker_type {
        WorkerType::Contractor => Some(if input.business_name.is_some() {
            ContractorEntity::Business
        } else {
            ContractorEntity::Individual
        }),
        WorkerType::Employee => None,
    };
    let new_worker = NewWorker {
        legal_first_name: input.legal_first_name.clone(),
        legal_middle_name: input.legal_middle_name.clone(),
        legal_last_name: input.legal_last_name.clone(),
        preferred_name: input.preferred_name.clone(),
        email: input.email.clone(),
        phone: input.phone.clone(),
        address,
        custom_fields: serde_json::Map::new(),
        worker_type: input.worker_type,
        status: WorkerStatus::Candidate,
        legal_employer_id: req.legal_employer_id,
        home_location_id,
        department_id,
        manager_id: None,
        flsa_status: input.flsa_status,
        contractor_entity,
        business_name: input.business_name.clone(),
        start_date: input.start_date,
        end_date: None,
    };
    if let Err(Error::Validation(mut e)) = validate_new_worker(&new_worker) {
        errs.append(&mut e);
    }

    let sensitive = if input.tin.is_some() || input.date_of_birth.is_some() {
        let patch = SensitivePatch {
            tin: input.tin.as_deref().map(|t| Some(format_ssn(t))),
            tin_type: input.tin.as_ref().map(|_| Some(TinType::Ssn)),
            date_of_birth: input.date_of_birth.map(Some),
            bank_routing: None,
            bank_account: None,
        };
        if let Err(Error::Validation(mut e)) =
            validate_sensitive(&patch.apply(SensitiveData::default()), today)
        {
            errs.append(&mut e);
        }
        Some(patch)
    } else {
        None
    };

    if !errs.is_empty() {
        return Err(errs);
    }
    let hire_date = input.start_date.filter(|d| req.hire_started && *d <= today);
    Ok(Prepared {
        new_worker,
        sensitive,
        hire_date,
        key_email: input.email.as_deref().map(|e| e.trim().to_lowercase()),
        key_name: name_key(&input.legal_first_name, &input.legal_last_name),
    })
}

/// Writes one prepared row. Returns the worker id once the worker exists, and the outcome of the
/// steps after creation.
async fn write_row(store: &Store, actor: &Actor, p: Prepared) -> (Option<Uuid>, Result<()>) {
    let worker = match create_worker(store, actor, p.new_worker).await {
        Ok(w) => w,
        Err(e) => return (None, Err(e)),
    };
    let id = worker.id;
    let rest: Result<()> = async {
        if let Some(patch) = p.sensitive {
            set_sensitive(store, actor, id, patch).await?;
        }
        if let Some(day) = p.hire_date {
            let change = EmploymentChange {
                status: Some(WorkerStatus::Active),
                start_date: Some(Some(day)),
                ..Default::default()
            };
            let mut tx = store.begin().await?;
            insert_action_in_tx(
                &mut tx,
                actor,
                NewPersonnelAction {
                    worker_id: id,
                    action_type: ActionType::Hire,
                    effective_date: day,
                    reason_code: "import".into(),
                    notes: None,
                    change: change.clone(),
                },
                ActionStatus::Applied,
            )
            .await?;
            apply_employment_change(&mut tx, actor, id, change).await?;
            tx.commit().await.map_err(db_err)?;
        }
        Ok(())
    }
    .await;
    (Some(id), rest)
}

fn error_fields(e: Error) -> Vec<FieldError> {
    match e {
        Error::Validation(f) => f,
        other => vec![FieldError::new("_row", other.to_string())],
    }
}

/// "First Last" from the raw cells, for rows that did not parse.
fn raw_name(row: &ParsedRow) -> String {
    let cell = |f: &str| row.values.get(f).map(|s| s.trim()).unwrap_or_default();
    format!("{} {}", cell("legal_first_name"), cell("legal_last_name"))
        .trim()
        .to_string()
}

/// Imports workers from CSV. See the module comment for the rules.
pub async fn import_workers(
    store: &Store,
    actor: &Actor,
    req: ImportRequest,
) -> Result<ImportReport> {
    actor.require(Permission::ImportsRun)?;
    actor.require(Permission::WorkersWrite)?;
    let org = actor.organization_id;
    let profile = resolve_profile(store, org, &req.profile).await?;
    let employer_exists = sqlx::query_scalar::<_, i64>(
        "SELECT COUNT(*) FROM legal_employers WHERE organization_id = ? AND id = ?",
    )
    .bind(org)
    .bind(req.legal_employer_id)
    .fetch_one(&store.pool)
    .await
    .map_err(db_err)?;
    if employer_exists == 0 {
        return Err(Error::Validation(vec![FieldError::new(
            "legal_employer_id",
            "does not exist in this organization",
        )]));
    }

    let parsed = rules::parse(&req.csv, &profile)?;
    let has_sensitive_column = parsed.iter().any(|r| {
        ["tin", "date_of_birth"]
            .iter()
            .any(|f| r.values.get(*f).is_some_and(|v| !v.trim().is_empty()))
    });
    if has_sensitive_column {
        actor.require(Permission::SensitiveWrite)?;
    }

    let lookups = load_lookups(store, org).await?;
    let today = now().date_naive();
    let mut seen_emails: HashSet<String> = HashSet::new();
    let mut seen_names: HashSet<(String, String)> = HashSet::new();
    let mut rows = Vec::with_capacity(parsed.len());

    for parsed_row in &parsed {
        let typed = rules::row_to_input(parsed_row, &profile, req.default_worker_type);
        let input = match typed {
            Ok(i) => i,
            Err(errs) => {
                rows.push(RowResult {
                    row: parsed_row.row,
                    status: RowStatus::Error,
                    worker_id: None,
                    name: raw_name(parsed_row),
                    errors: errs
                        .into_iter()
                        .map(|(f, m)| FieldError::new(f, m))
                        .collect(),
                });
                continue;
            }
        };
        let name = format!("{} {}", input.legal_first_name, input.legal_last_name);
        let prepared = match prepare(&input, &lookups, &req, today) {
            Ok(p) => p,
            Err(errors) => {
                rows.push(RowResult {
                    row: parsed_row.row,
                    status: RowStatus::Error,
                    worker_id: None,
                    name,
                    errors,
                });
                continue;
            }
        };

        if !req.allow_duplicates {
            let duplicate = match &prepared.key_email {
                Some(e) => lookups.emails.contains(e) || seen_emails.contains(e),
                None => {
                    lookups.names.contains(&prepared.key_name)
                        || seen_names.contains(&prepared.key_name)
                }
            };
            if duplicate {
                rows.push(RowResult {
                    row: parsed_row.row,
                    status: RowStatus::Duplicate,
                    worker_id: None,
                    name,
                    errors: vec![FieldError::new(
                        "email",
                        "matches an existing worker or an earlier row",
                    )],
                });
                continue;
            }
        }
        if let Some(e) = &prepared.key_email {
            seen_emails.insert(e.clone());
        }
        seen_names.insert(prepared.key_name.clone());

        if req.dry_run {
            rows.push(RowResult {
                row: parsed_row.row,
                status: RowStatus::WouldCreate,
                worker_id: None,
                name,
                errors: vec![],
            });
            continue;
        }
        let (worker_id, outcome) = write_row(store, actor, prepared).await;
        match outcome {
            Ok(()) => rows.push(RowResult {
                row: parsed_row.row,
                status: RowStatus::Created,
                worker_id,
                name,
                errors: vec![],
            }),
            Err(e) => rows.push(RowResult {
                row: parsed_row.row,
                status: RowStatus::Error,
                worker_id,
                name,
                errors: error_fields(e),
            }),
        }
    }

    let count = |s: RowStatus| rows.iter().filter(|r| r.status == s).count();
    let mut notes = Vec::new();
    if req.dry_run {
        notes.push("Dry run: nothing was written.".to_string());
    }
    if profile.name == rules::PATRIOT_EMPLOYEES {
        notes.push(
            "The patriot_employees mapping is a best guess at Patriot Software's employee export, \
             not checked against a real file."
                .to_string(),
        );
    }
    Ok(ImportReport {
        dry_run: req.dry_run,
        created: count(RowStatus::Created),
        errors: count(RowStatus::Error),
        duplicates: count(RowStatus::Duplicate),
        rows,
        note: (!notes.is_empty()).then(|| notes.join(" ")),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::organization::create_legal_employer;
    use crate::personnel_actions::worker_history;
    use crate::testing::{actor_with, bootstrap, setup};
    use crate::users::{authenticate, create_token};
    use crate::workers::{create_worker, get_sensitive, get_worker, list_workers};
    use hrms_core::auth::{AccessRole, ActorType};
    use hrms_core::departments::NewDepartment;
    use hrms_core::organization::{Address, NewLegalEmployer, NewWorkLocation};

    const COLUMNS: [&str; 14] = [
        "legal_first_name",
        "legal_last_name",
        "email",
        "worker_type",
        "flsa_status",
        "start_date",
        "location_name",
        "department_name",
        "address_line1",
        "city",
        "state",
        "postal_code",
        "tin",
        "date_of_birth",
    ];

    /// The header line for `COLUMNS`.
    fn header() -> String {
        COLUMNS.join(",")
    }

    /// One CSV line with the given cells; every other column is empty.
    fn line(cells: &[(&str, &str)]) -> String {
        COLUMNS
            .iter()
            .map(|c| cells.iter().find(|(k, _)| k == c).map_or("", |(_, v)| *v))
            .collect::<Vec<_>>()
            .join(",")
    }

    /// A person with a name, email and the given cells.
    fn person(first: &str, last: &str, email: &str, extra: &[(&str, &str)]) -> String {
        let mut cells = vec![
            ("legal_first_name", first),
            ("legal_last_name", last),
            ("email", email),
            ("worker_type", "employee"),
            ("flsa_status", "exempt"),
        ];
        cells.extend_from_slice(extra);
        line(&cells)
    }

    fn addr(state: &str) -> Address {
        Address {
            line1: "1 Main St".into(),
            line2: None,
            city: "Orlando".into(),
            state: state.into(),
            postal_code: "32801".into(),
        }
    }

    /// An employer, a work location "Orlando HQ" and a department "Operations". Returns the employer id.
    async fn fixture(store: &Store, owner: &Actor) -> Uuid {
        let employer = create_legal_employer(
            store,
            owner,
            NewLegalEmployer {
                name: "Studio LLC".into(),
                ein: None,
                address: addr("FL"),
            },
        )
        .await
        .unwrap();
        crate::organization::create_work_location(
            store,
            owner,
            NewWorkLocation {
                legal_employer_id: employer.id,
                name: "Orlando HQ".into(),
                address: addr("FL"),
                time_zone: "America/New_York".into(),
            },
        )
        .await
        .unwrap();
        crate::departments::create_department(
            store,
            owner,
            NewDepartment {
                name: "Operations".into(),
                code: None,
                parent_id: None,
            },
        )
        .await
        .unwrap();
        employer.id
    }

    fn request(employer: Uuid, csv: &str) -> ImportRequest {
        ImportRequest {
            profile: "open_hrms".into(),
            csv: csv.into(),
            legal_employer_id: employer,
            default_worker_type: WorkerType::Employee,
            dry_run: false,
            hire_started: false,
            allow_duplicates: false,
        }
    }

    fn good_rows() -> String {
        let ana = line(&[
            ("legal_first_name", "Ana"),
            ("legal_last_name", "Lopez"),
            ("email", "ana@example.com"),
            ("worker_type", "employee"),
            ("flsa_status", "non_exempt"),
            ("location_name", "Orlando HQ"),
            ("department_name", "Operations"),
            ("address_line1", "1 Main St"),
            ("city", "Orlando"),
            ("state", "FL"),
            ("postal_code", "32801"),
        ]);
        let ben = person(
            "Ben",
            "Diaz",
            "ben@example.com",
            &[
                ("location_name", "Orlando HQ"),
                ("address_line1", "1 Main St"),
                ("city", "Orlando"),
                ("state", "FL"),
                ("postal_code", "32801"),
            ],
        );
        format!("{}\n{ana}\n{ben}\n", header())
    }

    async fn list_all(store: &Store, owner: &Actor) -> Vec<Worker> {
        list_workers(
            store,
            owner,
            &WorkerFilter::default(),
            crate::db::Page {
                limit: 1000,
                offset: 0,
            },
        )
        .await
        .unwrap()
        .0
    }

    #[tokio::test]
    async fn dry_run_validates_and_writes_nothing() {
        let (store, owner) = setup().await;
        let employer = fixture(&store, &owner).await;
        let mut req = request(employer, &good_rows());
        req.dry_run = true;
        let report = import_workers(&store, &owner, req).await.unwrap();
        assert!(report.dry_run);
        assert_eq!(report.created, 0);
        assert_eq!(report.rows.len(), 2);
        assert!(
            report
                .rows
                .iter()
                .all(|r| r.status == RowStatus::WouldCreate)
        );
        assert!(list_all(&store, &owner).await.is_empty());
    }

    #[tokio::test]
    async fn real_run_creates_candidates() {
        let (store, owner) = setup().await;
        let employer = fixture(&store, &owner).await;
        let report = import_workers(&store, &owner, request(employer, &good_rows()))
            .await
            .unwrap();
        assert_eq!(report.created, 2);
        assert_eq!(report.errors, 0);
        let workers = list_all(&store, &owner).await;
        assert_eq!(workers.len(), 2);
        assert!(workers.iter().all(|w| w.status == WorkerStatus::Candidate));
        let ana = workers
            .iter()
            .find(|w| w.legal_first_name == "Ana")
            .unwrap();
        assert!(ana.home_location_id.is_some());
        assert!(ana.department_id.is_some());
        assert_eq!(ana.flsa_status, Some(FlsaStatus::NonExempt));
        let row = report.rows[0].worker_id;
        assert_eq!(row, Some(ana.id));
    }

    #[tokio::test]
    async fn hire_started_makes_active_with_applied_hire() {
        let (store, owner) = setup().await;
        let employer = fixture(&store, &owner).await;
        let csv = format!(
            "{}\n{}\n{}\n",
            header(),
            person(
                "Past",
                "Start",
                "past@example.com",
                &[("start_date", "2020-01-06")]
            ),
            person(
                "Future",
                "Start",
                "future@example.com",
                &[("start_date", "2999-01-06")]
            ),
        );
        let mut req = request(employer, &csv);
        req.hire_started = true;
        let report = import_workers(&store, &owner, req).await.unwrap();
        assert_eq!(report.created, 2, "{report:?}");

        let past = report.rows[0].worker_id.unwrap();
        let w = get_worker(&store, &owner, past).await.unwrap();
        assert_eq!(w.status, WorkerStatus::Active);
        assert_eq!(w.start_date, NaiveDate::from_ymd_opt(2020, 1, 6));
        let history = worker_history(&store, &owner, past).await.unwrap();
        assert_eq!(history.len(), 1);
        assert_eq!(history[0].action_type, ActionType::Hire);
        assert_eq!(history[0].status, ActionStatus::Applied);
        assert_eq!(history[0].reason_code, "import");

        let future = report.rows[1].worker_id.unwrap();
        let f = get_worker(&store, &owner, future).await.unwrap();
        assert_eq!(f.status, WorkerStatus::Candidate);
        assert!(
            worker_history(&store, &owner, future)
                .await
                .unwrap()
                .is_empty()
        );
    }

    #[tokio::test]
    async fn duplicate_email_is_skipped_unless_allowed() {
        let (store, owner) = setup().await;
        let employer = fixture(&store, &owner).await;
        create_worker(
            &store,
            &owner,
            NewWorker {
                legal_first_name: "Ana".into(),
                legal_middle_name: None,
                legal_last_name: "Lopez".into(),
                preferred_name: None,
                email: Some("ANA@example.com".into()),
                phone: None,
                address: None,
                custom_fields: Default::default(),
                worker_type: WorkerType::Employee,
                status: WorkerStatus::Candidate,
                legal_employer_id: employer,
                home_location_id: None,
                department_id: None,
                manager_id: None,
                flsa_status: Some(FlsaStatus::Exempt),
                contractor_entity: None,
                business_name: None,
                start_date: None,
                end_date: None,
            },
        )
        .await
        .unwrap();
        let csv = format!(
            "{}\n{}\n{}\n{}\n",
            header(),
            person("Ana", "Again", "ana@example.com", &[]),
            person("New", "Person", "new@example.com", &[]),
            person("New", "Twin", "new@example.com", &[]),
        );
        let report = import_workers(&store, &owner, request(employer, &csv))
            .await
            .unwrap();
        assert_eq!(report.duplicates, 2, "{report:?}");
        assert_eq!(report.created, 1);
        assert_eq!(report.rows[0].status, RowStatus::Duplicate);
        assert_eq!(report.rows[2].status, RowStatus::Duplicate);

        // With allow_duplicates the skip is off, but the database still rejects a second worker with
        // the same email (unique, case-insensitive). The row without an email goes through.
        let csv = format!(
            "{}\n{}\n{}\n",
            header(),
            person("Ana", "Again", "", &[]),
            person("New", "Person", "NEW@example.com", &[]),
        );
        let mut req = request(employer, &csv);
        req.allow_duplicates = true;
        let report = import_workers(&store, &owner, req).await.unwrap();
        assert_eq!(report.duplicates, 0);
        assert_eq!(report.created, 1, "{report:?}");
        assert_eq!(report.rows[0].status, RowStatus::Created);
        assert_eq!(report.rows[1].status, RowStatus::Error);
    }

    #[tokio::test]
    async fn bad_state_on_one_row_does_not_stop_the_others() {
        let (store, owner) = setup().await;
        let employer = fixture(&store, &owner).await;
        let address = [
            ("address_line1", "1 Main St"),
            ("city", "Orlando"),
            ("postal_code", "32801"),
        ];
        let mut bad_cells = address.to_vec();
        bad_cells.push(("state", "ZZ"));
        let mut good_cells = address.to_vec();
        good_cells.push(("state", "FL"));
        let csv = format!(
            "{}\n{}\n{}\n",
            header(),
            person("Bad", "State", "bad@example.com", &bad_cells),
            person("Good", "State", "good@example.com", &good_cells),
        );
        let report = import_workers(&store, &owner, request(employer, &csv))
            .await
            .unwrap();
        assert_eq!(report.errors, 1);
        assert_eq!(report.created, 1);
        assert_eq!(report.rows[0].status, RowStatus::Error);
        assert_eq!(report.rows[0].worker_id, None);
        assert!(
            report.rows[0]
                .errors
                .iter()
                .any(|e| e.field == "address.state")
        );
        assert_eq!(list_all(&store, &owner).await.len(), 1);
    }

    #[tokio::test]
    async fn unknown_department_is_a_row_error() {
        let (store, owner) = setup().await;
        let employer = fixture(&store, &owner).await;
        let csv = format!(
            "{}\n{}\n",
            header(),
            person(
                "Ana",
                "Lopez",
                "ana@example.com",
                &[("department_name", "Nowhere")]
            ),
        );
        let report = import_workers(&store, &owner, request(employer, &csv))
            .await
            .unwrap();
        assert_eq!(report.created, 0);
        assert_eq!(report.rows[0].status, RowStatus::Error);
        assert_eq!(report.rows[0].errors[0].field, "department_name");
        assert!(list_all(&store, &owner).await.is_empty());
    }

    #[tokio::test]
    async fn agent_with_tin_column_is_forbidden() {
        let (store, owner) = setup().await;
        let employer = fixture(&store, &owner).await;
        let token = create_token(&store, &owner, owner.user_id, "bot", ActorType::Agent)
            .await
            .unwrap();
        let agent = authenticate(&store, &token).await.unwrap();
        let csv = format!(
            "{}\n{}\n",
            header(),
            person("Ana", "Lopez", "ana@example.com", &[("tin", "123-45-6789")]),
        );
        let err = import_workers(&store, &agent, request(employer, &csv))
            .await
            .unwrap_err();
        assert!(matches!(err, Error::Forbidden(_)), "{err:?}");
        assert!(list_all(&store, &owner).await.is_empty());

        // The same file without the sensitive column is allowed for the agent.
        let plain = format!(
            "{}\n{}\n",
            header(),
            person("Ana", "Lopez", "ana@example.com", &[]),
        );
        let report = import_workers(&store, &agent, request(employer, &plain))
            .await
            .unwrap();
        assert_eq!(report.created, 1);
    }

    #[tokio::test]
    async fn tin_and_birth_date_are_stored_encrypted() {
        let (store, owner) = setup().await;
        let employer = fixture(&store, &owner).await;
        let csv = format!(
            "{}\n{}\n",
            header(),
            person(
                "Ana",
                "Lopez",
                "ana@example.com",
                &[("tin", "123456789"), ("date_of_birth", "1990-12-31")],
            ),
        );
        let report = import_workers(&store, &owner, request(employer, &csv))
            .await
            .unwrap();
        assert_eq!(report.created, 1, "{report:?}");
        let id = report.rows[0].worker_id.unwrap();
        let s = get_sensitive(&store, &owner, id).await.unwrap();
        assert_eq!(s.tin.as_deref(), Some("123-45-6789"));
        assert_eq!(s.tin_type, Some(TinType::Ssn));
        assert_eq!(s.date_of_birth, NaiveDate::from_ymd_opt(1990, 12, 31));
        let w = get_worker(&store, &owner, id).await.unwrap();
        assert_eq!(w.tin_last4.as_deref(), Some("6789"));
    }

    #[tokio::test]
    async fn import_needs_imports_run() {
        let (store, owner) = setup().await;
        let employer = fixture(&store, &owner).await;
        let accountant = actor_with(&store, &owner, &[AccessRole::Accountant]).await;
        let err = import_workers(&store, &accountant, request(employer, &good_rows()))
            .await
            .unwrap_err();
        assert!(matches!(err, Error::Forbidden(_)));
    }

    #[tokio::test]
    async fn patriot_profile_maps_dates_and_adds_a_note() {
        let (store, owner) = setup().await;
        let employer = fixture(&store, &owner).await;
        let csv = "First Name,Last Name,Email,Hire Date,Employee Type,Birth Date\n\
                   Ana,Lopez,ana@example.com,03/04/2020,W-2,\n";
        let req = ImportRequest {
            profile: "patriot_employees".into(),
            csv: csv.into(),
            legal_employer_id: employer,
            default_worker_type: WorkerType::Employee,
            dry_run: true,
            hire_started: false,
            allow_duplicates: false,
        };
        let report = import_workers(&store, &owner, req).await.unwrap();
        // Employees need an FLSA status, which Patriot's export does not carry.
        assert_eq!(report.rows[0].status, RowStatus::Error);
        assert!(
            report.rows[0]
                .errors
                .iter()
                .any(|e| e.field == "flsa_status")
        );
        assert!(report.note.unwrap().contains("best guess"));
    }

    #[tokio::test]
    async fn saved_profiles_crud_and_isolation() {
        let (store, owner) = setup().await;
        let employer = fixture(&store, &owner).await;
        let mapping: BTreeMap<String, String> = [
            ("legal_first_name", "First"),
            ("legal_last_name", "Last"),
            ("email", "E-mail"),
            ("start_date", "Begins"),
        ]
        .iter()
        .map(|(f, h)| (f.to_string(), h.to_string()))
        .collect();
        let saved = save_profile(
            &store,
            &owner,
            NewImportProfile {
                name: " Acme HR ".into(),
                mapping: mapping.clone(),
                date_format: Some("%d.%m.%Y".into()),
            },
        )
        .await
        .unwrap();
        assert_eq!(saved.name, "Acme HR");

        let again = save_profile(
            &store,
            &owner,
            NewImportProfile {
                name: "Acme HR".into(),
                mapping: mapping.clone(),
                date_format: None,
            },
        )
        .await
        .unwrap_err();
        assert!(matches!(again, Error::Conflict(_)));

        let builtin_name = save_profile(
            &store,
            &owner,
            NewImportProfile {
                name: "open_hrms".into(),
                mapping: mapping.clone(),
                date_format: None,
            },
        )
        .await
        .unwrap_err();
        assert!(matches!(builtin_name, Error::Conflict(_)));

        let mut bad = mapping.clone();
        bad.insert("favorite_color".into(), "Color".into());
        let invalid = save_profile(
            &store,
            &owner,
            NewImportProfile {
                name: "Bad".into(),
                mapping: bad,
                date_format: Some("%Q".into()),
            },
        )
        .await
        .unwrap_err();
        let Error::Validation(fields) = invalid else {
            panic!("expected validation")
        };
        let names: Vec<_> = fields.iter().map(|f| f.field.as_str()).collect();
        assert!(names.contains(&"mapping"));
        assert!(names.contains(&"date_format"));

        let listed = list_profiles(&store, &owner).await.unwrap();
        assert_eq!(listed.iter().filter(|p| p.builtin).count(), 2);
        assert!(listed.iter().any(|p| p.id == Some(saved.id)));
        assert_eq!(get_profile(&store, &owner, saved.id).await.unwrap(), saved);

        // Another organization cannot see it, list it, or import with it.
        let other = bootstrap(&store).await;
        let other_owner = authenticate(&store, &other.token).await.unwrap();
        assert!(matches!(
            get_profile(&store, &other_owner, saved.id).await,
            Err(Error::NotFound(_))
        ));
        assert!(
            list_profiles(&store, &other_owner)
                .await
                .unwrap()
                .iter()
                .all(|p| p.id != Some(saved.id))
        );
        let req = ImportRequest {
            profile: saved.id.to_string(),
            csv: "First,Last\nAna,Lopez\n".into(),
            legal_employer_id: employer,
            default_worker_type: WorkerType::Employee,
            dry_run: true,
            hire_started: false,
            allow_duplicates: false,
        };
        assert!(matches!(
            import_workers(&store, &other_owner, req).await,
            Err(Error::NotFound(_))
        ));

        // Imported with the saved mapping and its date format.
        let req = ImportRequest {
            profile: saved.id.to_string(),
            csv: "First,Last,E-mail,Begins\nAna,Lopez,ana@example.com,04.03.2025\n".into(),
            legal_employer_id: employer,
            default_worker_type: WorkerType::Contractor,
            dry_run: false,
            hire_started: false,
            allow_duplicates: false,
        };
        let report = import_workers(&store, &owner, req).await.unwrap();
        assert_eq!(report.created, 1, "{report:?}");
        let w = get_worker(&store, &owner, report.rows[0].worker_id.unwrap())
            .await
            .unwrap();
        assert_eq!(w.worker_type, WorkerType::Contractor);
        // "%d.%m.%Y": 04.03.2025 is 4 March 2025.
        assert_eq!(w.start_date, NaiveDate::from_ymd_opt(2025, 3, 4));
    }
}
