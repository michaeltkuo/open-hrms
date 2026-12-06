# WP-217: Background jobs and end-to-end smoke test (orchestrator)

Done by the orchestrator, not a builder.
- `crates/server/src/main.rs`: an hourly loop that runs, each catching and logging its own error: `apply_due_actions`,
  offers expiry (WP-210), onboarding reminders (WP-211), time-off accrual grants (WP-401), training expiry reminders
  (WP-504), compliance digest (WP-507), webhook delivery is its own 15-second loop (WP-309), email outbox 30 seconds (WP-202).
- `crates/api/tests/e2e.rs`: offer → accept → invite → onboarding → hire applies → shift → clock in/out → timesheet
  approve → pay run build/lock → export, all through the HTTP router.
