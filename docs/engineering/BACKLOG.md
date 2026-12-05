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
| [WP-104](work-packages/WP-104-personnel-actions.md) | Personnel actions | 2 | 103 | 🟦 |
| [WP-107](work-packages/WP-107-web-ui-people.md) | Web UI for people setup | 2 | 101–105 | 🟦 |
| WP-108 | Integration: department existence check on workers, custom-field validation on workers, daily `apply_due_actions`, null-clearing PATCH in reference slice, shared address validator, MCP tool fields checked against real handlers | 3 | 101–106 | ⬜ (orchestrator) |
| WP-109 | Tauri desktop shell wrapping `hrms serve` | 3 | — | ⬜ (needs a machine with WebKitGTK / macOS) |

## v0.2 Offers & onboarding (to be specified)
Offer templates · structured pay terms (compensation agreements) · PDF generation · e-signature records ·
onboarding checklists and state rules (FL, GA) · policies & acknowledgements · document store with confidential files.

## v0.3+
See PRD §11.
