# Shared code between scripts

Put code several scripts use in a helper file and import it with a relative path:
`import { clamp } from "../lib/math";` (`.ts` optional). Imports stay inside the project
(the folder with `marionette.json`); no packages, no `import()`. Each file loads once per
world, so a top-level `let` in a helper is shared by every script and is not saved: it is
reported as `script.module_state`. Refusals: `script.import_missing`,
`script.import_outside`, `script.import_bare`, `script.import_dynamic`. `script_reload`
lists the `changed` files and the scripts they `reached`.
