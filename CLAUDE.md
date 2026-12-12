# Hebnix (App)

Rocket League gateway app (Rust, `hebnix_rs/`; MSVC toolchain + VS Build Tools). Imported context from Codex threads (216 threads, the most active project).

- Do not add or run Rust tests. Verify with build/check commands and direct inspection (from AGENTS.md, the user's preference).
- `directory_key.txt` and `hs_key.txt` are secrets; never print or commit them.
- Recent work: Wry modern UI option, tab animations, live car decal editor, multi-account tracker, Unicode support, camber investigation, RL EOS connection.
- Public API/auth lives in the RLAPI project; website in Hebnix Website.

## Changelogs

Write every Hebnix changelog in this format, and only this format:

```
[Added] Online support for complete-map swaps in the Map Swapper.
[Changed] Delete backups now also deletes patch records, not only the backed-up game files.
[Fixed] Live Cosmetics failing with "name slots changed outside Hebnix" when none of its hooks were installed.
[Removed] Visual-only arena swaps from the Map Swapper.
```

- One change per line, starting with a tag: `[Added]`, `[Changed]`, `[Fixed]` or `[Removed]`.
- Group lines by tag in that order, and sort them alphabetically within each tag.
- Each line is one plain sentence ending in a full stop, written for players, not developers: say what changed for them, not which file or function.
- `[Fixed]` lines name the broken behaviour ("X failing with ...", "X not detecting Y"), quoting the exact error text where there was one.
- Put a platform first when it only applies there: `[Fixed] Linux: ...`.
- No headings, bullets, commit hashes, authors or emoji. Leave out version bumps, merges and debug-only changes.

## graphify

This project has a knowledge graph at graphify-out/ with god nodes, community structure, and cross-file relationships.

Rules:
- When graphify-out/graph.json exists, use the graph before your first grep, search or source-file read for a codebase question, and put this rule in every subagent prompt that explores code. For a precise structural lookup, run a terse `file:line` command — `graphify def NAME`, `graphify callers NAME` / `graphify callees NAME` (add `--depth 3` for callers of callers), `graphify chain FROM TO`, `graphify importers FILE`, `graphify tests NAME`, or `graphify outline FILE`; `callers` already cross-checks with rg, so do not grep again to confirm. Use `graphify query "<question>"` for a broad question about how a feature spans files. Read raw files only for the lines these commands point to. Use `graphify path "<A>" "<B>"` for relationships and `graphify explain "<concept>"` for focused concepts. When the answer is under a Markdown heading, `graphify section "<heading>"` prints that section's text, so the .md need not be opened. These return a scoped subgraph, usually much smaller than GRAPH_REPORT.md or raw grep output.
- If graphify-out/wiki/index.md exists, use it for broad navigation instead of raw source browsing.
- Read graphify-out/GRAPH_REPORT.md only for broad architecture review or when query/path/explain do not surface enough context.
- After modifying code, run `graphify update .` to keep the graph current (AST-only, no API cost).
- A committed graphify-out/graph.json is rewritten whole on every build, so a large diff to it in a pull request is expected. Do not flag it as churn or suggest skipping the graph rebuild or its hooks.
