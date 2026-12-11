# 0358: A character's shape follows its collider

Date: 2026-12-11. Status: proposed (PHY-17). Focuses 1 (modularity), 3 (performance).

The physics area has no spare number left, so this record takes a spare number of the core
area, lent on the physics page.

## Context

The owner answered the open question under KIT-9: physics rebuilds a character's shape when
its `Collider` changes. Today a script that changes a character's `Collider` changes the
component and nothing else, because the body is built at load and again only after a live
edit (decision 0350).

## Decision

To be written as built.
