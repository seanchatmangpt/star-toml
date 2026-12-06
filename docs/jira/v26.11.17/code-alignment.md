# code-alignment — star-toml v26.11.17

Standing: PASS

## Identity
- Path: `/Users/sac/star-toml`
- Branch at generation: main
- HEAD: f4abc253dd0c993dd0a90b916b3cfe055ad571ac
- Tracked files: 235
- Tracked docs markdown: 84

## Build manifests (tracked at the commit above)
- `Cargo.toml`
- `Makefile`
- `ggen.toml`
- `README.md`

## Top-level layout (tracked file counts)
- `.`: 20
- `.claude`: 5
- `.ggen`: 10
- `.github`: 3
- `docs`: 98
- `examples`: 29
- `schema`: 1
- `scripts`: 1
- `src`: 31
- `star-toml-config-test`: 3
- `star-toml-derive`: 2
- `star-toml-json-schema`: 7
- `star-toml-lsp`: 14
- `templates`: 1
- `tests`: 10

## Prior doc waves
- `docs/jira/v26.6.28`
- `docs/jira/v26.6.29`
- `docs/jira/v26.6.30`

## Falsifiers
- Any tracked path above absent at HEAD, or a count differing from `git ls-files`.
- HEAD sha not equal to or an ancestor of the live HEAD.

## Acceptance
```bash
python3 ~/zcode-cli/scripts/docs_v261117.py validate /Users/sac/star-toml
```
Expected: exit 0 and `PASS`.

## See Also
- `~/zcode-cli/scripts/docs_v261117.py`
