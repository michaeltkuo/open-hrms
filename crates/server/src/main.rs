//! `hrms`: the single binary. Subcommands:
//!   hrms init  --org "Studio" --email you@x.com --name "You" [--password ...]
//!   hrms serve [--port 7400] [--web-dir apps/web/dist]
//!   hrms mcp   --token hrms_... [--api-url http://127.0.0.1:7400]
//! Data lives in `--data-dir` (default `.hrms-data`): `hrms.db` and `key.bin` (the
//! data-encryption key; back it up with the database, losing it loses sensitive fields).
use std::net::SocketAddr;
use std::path::{Path, PathBuf};

use anyhow::Context;
use clap::{Parser, Subcommand};
use hrms_store::Store;
use hrms_store::crypto::Crypto;
use hrms_store::users::{NewUser, init_organization};

#[derive(Parser)]
#[command(name = "hrms", version, about = "Open HRMS")]
struct Cli {
    #[arg(
        long,
        env = "HRMS_DATA_DIR",
        default_value = ".hrms-data",
        global = true
    )]
    data_dir: PathBuf,
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Create the organization and its owner. Prints an owner API token.
    Init {
        #[arg(long)]
        org: String,
        #[arg(long)]
        email: String,
        #[arg(long)]
        name: String,
        #[arg(long, env = "HRMS_OWNER_PASSWORD")]
        password: Option<String>,
    },
    /// Run the HTTP API (and the web UI if built).
    Serve {
        #[arg(long, env = "HRMS_PORT", default_value_t = 7400)]
        port: u16,
        /// Listen on all interfaces (local server mode for phones on the same network).
        #[arg(long)]
        lan: bool,
        #[arg(long, default_value = "apps/web/dist")]
        web_dir: PathBuf,
    },
    /// Run the MCP server over stdio, acting with the given token.
    Mcp {
        #[arg(long, env = "HRMS_TOKEN")]
        token: String,
        #[arg(long, env = "HRMS_API_URL", default_value = "http://127.0.0.1:7400")]
        api_url: String,
    },
}

fn load_or_create_key(dir: &Path) -> anyhow::Result<Crypto> {
    let path = dir.join("key.bin");
    if path.exists() {
        let bytes = std::fs::read(&path)?;
        let key: [u8; 32] = bytes
            .try_into()
            .map_err(|_| anyhow::anyhow!("key.bin must be 32 bytes"))?;
        return Ok(Crypto::from_key(key));
    }
    let c = Crypto::random();
    std::fs::write(&path, c.key_bytes())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600))?;
    }
    Ok(c)
}

async fn open_store(dir: &Path) -> anyhow::Result<Store> {
    std::fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
    let crypto = load_or_create_key(dir)?;
    Ok(Store::open(&dir.join("hrms.db"), crypto).await?)
}

/// Sends queued outbox emails every 30 seconds (mode from `HRMS_MAIL`, sender from `HRMS_MAIL_FROM`).
/// Errors are logged and the loop keeps running.
async fn deliver_mail_forever(store: Store) {
    let mode = hrms_store::notifications::MailMode::from_env();
    let from =
        std::env::var("HRMS_MAIL_FROM").unwrap_or_else(|_| "Open HRMS <no-reply@localhost>".into());
    let mut tick = tokio::time::interval(std::time::Duration::from_secs(30));
    loop {
        tick.tick().await;
        match hrms_store::notifications::deliver_pending_emails(&store, &mode, &from).await {
            Ok(0) => {}
            Ok(n) => tracing::info!("sent {n} email(s)"),
            Err(e) => tracing::error!("delivering email: {e}"),
        }
    }
}

/// Every 15 seconds: fans new events out to subscriptions, then delivers due webhook requests.
/// Errors are logged and the loop keeps running.
async fn deliver_webhooks_forever(store: Store) {
    let client = match hrms_store::webhooks::delivery_client() {
        Ok(c) => c,
        Err(e) => {
            tracing::error!("webhook delivery disabled: {e}");
            return;
        }
    };
    let mut tick = tokio::time::interval(std::time::Duration::from_secs(15));
    loop {
        tick.tick().await;
        if let Err(e) = hrms_store::webhooks::fan_out(&store).await {
            tracing::error!("fanning out webhook events: {e}");
        }
        match hrms_store::webhooks::deliver_due(&store, &client).await {
            Ok(0) => {}
            Ok(n) => tracing::info!("attempted {n} webhook deliver(ies)"),
            Err(e) => tracing::error!("delivering webhooks: {e}"),
        }
    }
}

/// Runs the periodic jobs once at startup and then hourly, for every organization: applies
/// approved future-dated personnel actions, expires offers, sends onboarding and training
/// reminders, grants annual time off, expires time off above carryover for the past year, and
/// sends the compliance digest. Each job logs its own error and the others still run; every job is
/// idempotent per day or year, so running hourly is safe.
/// Uses the UTC date; per-location time zones come with multi-state rules.
async fn hourly_jobs_forever(store: Store) {
    let mut tick = tokio::time::interval(std::time::Duration::from_secs(3600));
    loop {
        tick.tick().await;
        let today = chrono::Utc::now().date_naive();
        let orgs: Vec<uuid::Uuid> = match sqlx::query_scalar("SELECT id FROM organizations")
            .fetch_all(&store.pool)
            .await
        {
            Ok(ids) => ids,
            Err(e) => {
                tracing::error!("listing organizations: {e}");
                continue;
            }
        };
        for org in orgs {
            run_hourly_jobs(&store, org, today).await;
        }
    }
}

/// One pass of the hourly jobs for one organization. Returns how many jobs failed.
async fn run_hourly_jobs(store: &Store, org: uuid::Uuid, today: chrono::NaiveDate) -> usize {
    use chrono::Datelike;
    let mut failed = 0;
    match hrms_store::personnel_actions::apply_due_actions(store, org, today).await {
        Ok(r) => {
            if !r.applied.is_empty() {
                tracing::info!("applied {} personnel action(s)", r.applied.len());
            }
            for (id, err) in r.failed {
                tracing::warn!("personnel action {id} could not be applied: {err}");
            }
        }
        Err(e) => {
            tracing::error!("applying personnel actions: {e}");
            failed += 1;
        }
    }
    failed += log_job(
        "expiring offers",
        hrms_store::offers::expire_offers(store, org, today).await,
    );
    failed += log_job(
        "onboarding reminders",
        hrms_store::onboarding::send_overdue_reminders(store, org, today).await,
    );
    failed += log_job(
        "annual time-off grants",
        hrms_store::time_off::run_annual_grants(store, org, today).await,
    );
    failed += log_job(
        "time-off year end",
        hrms_store::time_off::run_year_end(store, org, today.year() - 1).await,
    );
    failed += log_job(
        "training expiry reminders",
        hrms_store::training::send_expiry_reminders(store, org, today).await,
    );
    failed += log_job(
        "compliance digest",
        hrms_store::compliance::send_digest(store, org, today).await,
    );
    failed
}

/// Logs a job's outcome; returns 1 if it failed, else 0.
fn log_job(name: &str, result: hrms_core::Result<usize>) -> usize {
    match result {
        Ok(0) => 0,
        Ok(n) => {
            tracing::info!("{name}: {n}");
            0
        }
        Err(e) => {
            tracing::error!("{name}: {e}");
            1
        }
    }
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let cli = Cli::parse();
    // Logs go to stderr so `hrms mcp` keeps stdout clean for the protocol.
    tracing_subscriber::fmt()
        .with_writer(std::io::stderr)
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()),
        )
        .init();

    match cli.cmd {
        Cmd::Init {
            org,
            email,
            name,
            password,
        } => {
            let store = open_store(&cli.data_dir).await?;
            if hrms_store::users::organization_count(&store).await? > 0 {
                eprintln!(
                    "error: {} already holds an organization; use a new --data-dir",
                    cli.data_dir.display()
                );
                std::process::exit(1);
            }
            let b = init_organization(
                &store,
                &org,
                NewUser {
                    email,
                    display_name: name,
                    password,
                    roles: vec![],
                    worker_id: None,
                },
            )
            .await?;
            println!(
                "{}",
                serde_json::json!({ "organization_id": b.organization_id, "owner_id": b.owner.id, "token": b.token })
            );
        }
        Cmd::Serve { port, lan, web_dir } => {
            let store = open_store(&cli.data_dir).await?;
            tokio::spawn(hourly_jobs_forever(store.clone()));
            tokio::spawn(deliver_mail_forever(store.clone()));
            tokio::spawn(deliver_webhooks_forever(store.clone()));
            let mut app = hrms_api::router(hrms_api::AppState { store });
            if web_dir.join("index.html").exists() {
                let spa = tower_http::services::ServeDir::new(&web_dir).fallback(
                    tower_http::services::ServeFile::new(web_dir.join("index.html")),
                );
                app = app.fallback_service(spa);
            }
            let ip = if lan { [0, 0, 0, 0] } else { [127, 0, 0, 1] };
            let addr = SocketAddr::from((ip, port));
            tracing::info!("listening on http://{addr}");
            let listener = tokio::net::TcpListener::bind(addr).await?;
            axum::serve(
                listener,
                app.into_make_service_with_connect_info::<SocketAddr>(),
            )
            .await?;
        }
        Cmd::Mcp { token, api_url } => hrms_mcp::run_stdio(api_url, token).await?,
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn hourly_jobs_run_cleanly_on_a_new_organization() {
        let store = Store::memory().await.unwrap();
        let owner = hrms_store::users::init_organization(
            &store,
            "Test Org",
            hrms_store::users::NewUser {
                email: "owner@test.dev".into(),
                display_name: "Owner".into(),
                password: None,
                roles: vec![],
                worker_id: None,
            },
        )
        .await
        .unwrap();
        let today = chrono::NaiveDate::from_ymd_opt(2027, 1, 2).unwrap();
        // Twice: every job must be safe to repeat within the same day.
        assert_eq!(
            run_hourly_jobs(&store, owner.organization_id, today).await,
            0
        );
        assert_eq!(
            run_hourly_jobs(&store, owner.organization_id, today).await,
            0
        );
    }
}
