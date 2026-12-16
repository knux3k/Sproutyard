# 0561: Pool coverage per category, replayed captures, and HDRI skies

Date: 2026-12-16
Status: accepted (roadmap package AST-13)

## Decision

1. `pool_coverage` counts the pool per category a game asks for, against a target, by source,
   thinnest first. An asset falls in one category, from its kind and tags only
   (`crates/engine-pool/src/coverage.rs` holds the rules in order):

   | category | rule | target |
   |---|---|---|
   | rigged_characters | model tagged `rigged` | 20 |
   | environment_kits | model with a level-piece tag (wall, floor, hex, dungeon, ...) | 100 |
   | props | any other model, not a clip set | 30 |
   | textures | texture or material not tagged `sky`/`hdri` | 30 |
   | sky_images | texture tagged `sky` or `hdri` | 6 |
   | sounds | sound not tagged `music` | 25 |
   | music | sound tagged `music` | 6 |
   | fonts | font | 8 |

   Targets are what a first game of each template needs without generating anything: a
   cast, two kits, a room of props, a material per common surface, a sky per time of day, a
   sound per common event, a loop per mood plus two jingles, a few faces. Icons and prompts
   are counted by AST-10's own sets, not here. The assets repository's CI prints the report.
2. The live check of the online adapters runs from a capture: a folder with `capture.json`
   (`sproutyard.http_capture/1`: URL, status, body file) recorded on a machine that can reach
   the sites. `SPROUTYARD_POOL_REPLAY=<folder>` makes `asset_search` (online step) and
   `pool_ingest` answer from it (`engine_pool::net::Replay`). A URL not in the capture is a
   network error. This lets a build machine whose network blocks the libraries check them
   against real answers, and keeps the check repeatable.
3. Poly Haven HDRIs are pooled as sky images: `sky.hdr` (Radiance, the asked resolution),
   tags `sky` and `hdri`, kind texture. Admission loads a `.hdr` main with the engine's
   Radiance decoder. Search lists HDRIs with the `hdri` tag.
4. `pool_ingest` takes KayKit archives by URL (its GitHub organization), as Kenney and
   Quaternius.
5. Sounds and music the pool lacked are made with the engine's synth
   (`crates/engine-pool/examples/make_fill.rs`): the 15 sfx recipes and six short pieces,
   origin `made`. Music is 22.05 kHz to keep the repository small.

## What the live run found (2026-12-16)

- Poly Haven and ambientCG: lists, info, file tables and downloads match the adapters; sizes
  and MD5s check out; 13 assets ingested from the capture. Textures now also list a `gltf`
  entry, which the adapter ignores. All six license pages still carry the quoted sentence.
- Kenney: `download-link/<id>` answers 403 to a plain GET; links are issued to a browser
  session. Packs are added from a downloaded archive (`pool_add`).
- Quaternius: pack pages link to another host for downloads; same route.

## Why

A count per category turns "a fuller pool" into a list of what to fetch next. Replaying a
capture is the only way a machine without access can check adapters against what the sites
really send. Made audio is CC0 by construction and needs no network.

## Consequences

- New categories or targets change `CATEGORIES` and this record.
- Bytes of made audio are pinned by the pool's SHA-256s, not by the generator: another
  target may round floats differently.
