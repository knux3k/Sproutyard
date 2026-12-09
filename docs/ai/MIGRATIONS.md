# Migrations table

Every break of a stable name ([COMPATIBILITY.md](COMPATIBILITY.md)), one row each, oldest
first. `marionette docs` reads the `Entry` column: a surface entry that disappears or changes
shape is allowed only when a row's entry equals its key or is a prefix of it at a `.` or a
space. The old name must also appear in `CHANGELOG.md`. Rows are never removed:
`engine_changes` reads them (built into the binary). A rename that files carry also gets its
step in `engine_core::migrate::ENGINE` (decision 0696).

| Entry | Version | Change | What a game does |
| --- | --- | --- | --- |
