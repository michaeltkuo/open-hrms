# Backlog

Work packages derived from the [PRD](../PRD.md). Status: ⬜ todo · 🟦 in progress · ✅ merged.
Packages in the same wave touch disjoint files and run in parallel.

## v0.1 Foundation

| WP | Title | Wave | Depends on | Status |
|---|---|---|---|---|
| WP-000 | Skeleton + reference slice (employers, locations, users, tokens, audit, crypto, web shell) | 0 | — | ✅ |
| [WP-101](work-packages/WP-101-job-roles.md) | Job roles | 1 | 000 | ✅ |
| [WP-102](work-packages/WP-102-departments.md) | Departments | 1 | 000 | ✅ |
| [WP-103](work-packages/WP-103-workers.md) | Workers + sensitive data | 1 | 000 | ✅ |
| [WP-105](work-packages/WP-105-custom-fields.md) | Custom field definitions | 1 | 000 | ✅ |
| [WP-106](work-packages/WP-106-mcp-server.md) | MCP server | 1 | 000 | ✅ |
| [WP-104](work-packages/WP-104-personnel-actions.md) | Personnel actions | 2 | 103 | ✅ |
| [WP-107](work-packages/WP-107-web-ui-people.md) | Web UI for people setup | 2 | 101–105 | ✅ |
| WP-108 | Integration: department + custom-field checks on workers, hourly `apply_due_actions`, null-clearing PATCH, MCP tools verified against real API, end-to-end smoke test | 3 | 101–107 | ✅ |
| WP-109 | Tauri desktop shell wrapping `hrms serve` | 3 | — | ⬜ (needs a machine with WebKitGTK / macOS) |

### v0.1 follow-ups (small, unscheduled)
- `workers.rs` duplicates the address validator; switch to `hrms_core::organization::validate_address` (now public).
- `POST /personnel-actions/{id}/approve` requires a JSON body (`{}`); accept an empty body.
- `apply_due_actions` uses the UTC date; use each work location's time zone.
- Web UI for personnel actions (request / approve / history on the worker page).
- `WorkLocation` PATCH has no nullable fields today; keep `double_option` in mind when adding some.

## v0.2 Offers & onboarding (to be specified)
Offer templates · structured pay terms (compensation agreements) · PDF generation · e-signature records ·
onboarding checklists and state rules (FL, GA) · policies & acknowledgements · document store with confidential files.

## v0.3+
See PRD §11.
