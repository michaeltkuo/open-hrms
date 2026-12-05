# The agent factory

How work moves from the PRD to merged code using small, cheap agents.

```
PRD ──▶ work-package specs ──▶ builder agents (parallel, one git worktree each)
                                      │
                                      ▼
                         orchestrator: review diff, run tests, merge
                                      │
                                      ▼
                              BACKLOG.md status ✅
```

## Roles

| Role | Model | Does |
|---|---|---|
| **Orchestrator** | strongest available | Writes specs, builds reference slices, dispatches, reviews, merges, does integration WPs |
| **Builder** (`.claude/agents/hrms-builder.md`) | Haiku | Implements exactly one WP in its own worktree, runs tests, reports |
| **Reviewer** (`.claude/agents/hrms-reviewer.md`) | Haiku or Sonnet | Optional second read of a builder's diff against the spec |

## Why it works with small models
1. **Reference slice first.** Builders copy a complete, tested pattern instead of designing.
2. **Exact specs.** Types, field rules, permissions, routes and minimum tests are written out.
3. **File ownership.** Every module is pre-registered (`mod`, routes, nav), so parallel WPs touch disjoint files and merge cleanly.
4. **Worktree isolation.** A half-finished WP can't break another WP's build.
5. **Hard gate.** `cargo test --workspace` + `cargo clippy -D warnings` (+ `pnpm build` for UI) must pass.

## Running a wave
1. Pick WPs whose dependencies are ✅ and whose files don't overlap.
2. Launch one builder per WP with the prompt in `.claude/agents/hrms-builder.md` and the WP path.
3. For each result: check `git diff --stat` touches only owned files, run the gate, merge into the working branch.
4. Add the user-facing change under `## [Unreleased]` in `CHANGELOG.md` (orchestrator only; see RELEASING.md). Mark ✅ in BACKLOG.md. Integration issues become a new WP for the next wave.

## Writing a new WP spec
Copy an existing one. Required sections: Files you own · Domain (types + rules) · Storage · Service fns with
permissions · API routes · Tests (minimum) · Done when. If a WP needs a shared file (e.g. a new permission),
say so explicitly in the spec, and don't run another WP touching that file in the same wave.
