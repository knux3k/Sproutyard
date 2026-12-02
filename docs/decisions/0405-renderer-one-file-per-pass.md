# 0405: Renderer split into one file per pass

Date: 2026-12-02. Status: in progress. Focuses 1 (modularity), 2 (limited context). Roadmap
package REN-0.

## Context

`crates/marionette-render/src/renderer.rs` holds set-up, asset caches and every pass in one
file, so rendering packages built in parallel would all conflict there.
