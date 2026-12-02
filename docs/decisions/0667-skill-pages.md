# 0667: Skill pages

Date: 2026-12-02. Status: accepted. Focus 2 (token use) first; focus 1 (modularity).

## Context

Decision 0160 caps every skill description (400 characters) and all descriptions together
(6,000 bytes), because descriptions are always in an agent's context. The 26 skills used
5,999 of the 6,000 bytes, and several bodies sat near their own 4,000-byte limit. The
roadmap adds about forty procedures, which cannot each have a description. The owner chose
to keep the 6,000-byte limit and shorten descriptions instead.

## Decision

1. A skill folder may hold pages beside `SKILL.md`: Markdown files without front matter.
   `SKILL.md` stays short (when to use it, the core loop) and names each page in backticks
   with one line on when to read it.
2. `skills_get` takes `page` and lists the skill's `pages`. `skills_install` and
   `project_init` write pages next to their skill in both targets. Pages are registered in
   `skills.rs` with their skill, so they are compiled in like bodies.
3. The skills test checks a page as it checks a body (operations, flags, types, paths, doc
   headings, skills), caps each page at 4,000 bytes, refuses a page that `SKILL.md` does not
   name, and refuses files in a skill folder that are not registered.
4. A new feature adds a page or a line to an existing skill, not a description
   (`engine-add-skill`). The overflow of `marionette-add-rust-code` (meshes, images and
   shaders) and `marionette-multiplayer` (achievements, cloud saves, Steam) moved into pages
   as the example.
5. Descriptions were shortened (without changing what triggers each skill) so about 500
   bytes of the 6,000 are free again. Skills are not renamed or regrouped here, because
   other packages edit them; regrouping into about twenty area skills waits for the next
   plan refresh.

## Consequences

Agents with skill support see no extra context cost for pages. Agents without it read them
through `skills_get`. Not checked: that a real agent follows a page line on its own.
