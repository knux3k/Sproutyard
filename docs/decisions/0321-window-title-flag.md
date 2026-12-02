# 0321: A window title flag for windowed runs

Date: 2026-12-01. Status: accepted. Focuses 1 (modularity), 2 (limited context).

## Context

A game that ships through `run` (its own binary handing `run <scene>` to the engine's command
line) shows the window title `Marionette - <scene path>`. When the scene is written to a
temporary folder, that title is a long temporary path. Packaged games already pass their own
title, but a game binary that builds its command line itself had no way to.

## Options

1. A `--title` flag on the windowed run, next to the other play-feel flags.
2. A title field in the scene file. Mixes window chrome into scene data that headless runs and
   tests also read.

## Decision

Option 1. `--title <TEXT>` sets the window's title; without it the title stays
`Marionette - <scene>`. A packaged game's own title still wins.

## Consequences

Game binaries pass their name with `--title`. No scene format change, no cost when unused.
