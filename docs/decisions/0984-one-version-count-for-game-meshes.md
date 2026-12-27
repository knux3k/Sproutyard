# 0984: One version count for game meshes and images

Status: accepted. Corrects 0180 (game meshes).

## Problem

A renderer keeps its GPU copy of a game mesh until the mesh's version changes. Every world counted
versions from 1. Two scenes that build the same names in the same order, such as two levels with a
terrain each, gave them the same numbers, so after a scene change the renderer kept drawing the
last level's ground until the player edited it. Game images had the same fault.

## Decision

Versions come from one atomic counter for the process. They are render data: no scene, save or
state hash holds them, and readers only compare them for equality. The renderer needs no change.

Refused: clearing the renderer's copies at a scene change. Every host that swaps worlds would have
to remember to, and meshes both scenes share would be uploaded again.

## Checked

`two_worlds_never_give_a_mesh_the_same_version` (engine-core), and the page of `games/paper-boats`
going from its first level to its fourth.
