# Migrations table

Every break of a stable name ([COMPATIBILITY.md](COMPATIBILITY.md)), one row each, oldest
first. `marionette docs` reads the `Entry` column: a surface entry that disappears or changes
shape is allowed only when a row's entry equals its key or is a prefix of it at a `.` or a
space. The old name must also appear in `CHANGELOG.md`. Rows are never removed: DOC-2's
`engine_changes` reads them.

| Entry | Version | Change | What a game does |
| --- | --- | --- | --- |
