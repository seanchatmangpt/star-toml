# star-toml migration plan v26.11.16

Standing: UNVERIFIED

## Identity
- Path: /Users/sac/star-toml
- Remote: https://github.com/seanchatmangpt/star-toml.git
- Branch: main@f4abc25 (origin/main: ahead 27, behind 7 — DIVERGED)
- Last commit: 2026-09-24; commits: 40; size: 237 MB (.git 234 MB)
- Languages/build: Rust workspace (Cargo.toml, Makefile, rust-toolchain.toml), mcp_server.py
- Nested repos: none (but 5 `.claude/worktrees/*` entries present)

## Observed state
- Dirty 6 / untracked 11: `.claude/worktrees/` (5), `SECURITY.md`, `docs/security/`,
  `docs/jira/`. Stash 0. No target/.
- 4 local `worktree-wf_*` auto-snapshot branches + dependabot branch (5 unpushed).
- `.ggen/keys/` exists — last commit untracked the ggen keypair (never pushed). SECRET.

## What it is
Config admission framework for Rust ("the * in *.toml"): loading, layering, validating and
admitting configuration as operational law; includes derive, json-schema and LSP crates.

## Classification
ACTIVE (census agrees).

## Migration risk
HIGH. 27 unpushed commits on a diverged main (7 behind), plus a private keypair in
`.ggen/keys/` that must not be copied casually and must not be pushed.

## Recommended action
COMMIT-PUSH
1. `cd /Users/sac/star-toml && git log --oneline main..origin/main` to see the 7 remote commits.
2. DECISION: rebase or merge origin/main into main (NOT done by this catalogue).
3. `git add SECURITY.md docs && git commit -m "docs: security + jira catalogue"`
4. `git push origin main` (after reconciling divergence).
5. DECISION: delete `worktree-wf_*` snapshot branches or push them.
6. Move `.ggen/keys/` out-of-band (password manager / encrypted volume), never via git.
7. CLONE-FRESH afterwards.

## First commands on the new machine
`cargo check --workspace && make check`

## See Also
- ../v26.9.19/
- /Users/sac/docs/jira/v26.11.16/README.md
