# 0532: Containers and more widgets inside one panel

Date: 2026-12-11. Status: accepted. Roadmap package UI-8. Extends 0200 (world UI panels), 0524
(one widget model on screen and in the world), 0526 (focus), 0537 (stick scrolling).
Focuses: modularity, token use, performance; graphics through 0533.

## Context

A panel was one flow of equal columns. A settings screen with a header, tab pages, rows of
label and control and a long list of key bindings needed several panels placed by hand, or
hand-tuned spans. There were no tabs, dropdowns, radio groups or images inside a panel.

## Decision

1. Containers are items of the same flat `UiContent::items` list: `Row`, `Column`, `Grid`,
   `Scroll` and `Tabs` say how many of the following items (`children`, each with its own
   contents) they hold. A screen stays one entity and one list an agent reads top to bottom;
   no nested component type, no second file. Subtrees are contiguous (`boxes::Tree`: the end
   of each subtree and each item's parent), found in one pass; nesting stops at 32 levels, so
   a malformed list cannot recurse without bound. A list without containers lays out exactly
   as before (every item is top-level and flows in the panel's columns).
2. Widths flow down, heights flow up. A `Row` shares its width by each child's `span`; span 0
   takes the width its content needs (text, icon), so a button keeps its label's width and a
   `Spacer` with span 1 is flexible space. `align` (`UiCross`: stretch, start, centre, end)
   places children across the container. `Grid` is the panel's own flow inside a rectangle.
   `padding` and `gap` per container.
3. `Scroll` stacks its children in the item's `height` and moves them by `scroll` meters,
   panel state like a list's `scroll`. The wheel over it, the scroll stick (0537) over or
   focused in it, and focus moving onto a child that is cut off move it. Children are cut at
   its edges (quads and their texture coordinates, `Builder::cut`) and only visible ones are
   drawn or hit; pointers outside its view miss. A thumb shows when its contents are taller.
4. `Tabs` shows a bar of names above its children, one page each; only page `selected` is laid
   out, drawn and focusable, and the bar's height is the tallest page's, so switching never
   moves what is below it. A click on a tab, left and right on the focused bar, and next or
   previous tab while focus is in a page change it (focus then goes to the bar, since its page
   is hidden). Without a `Tabs` holding focus, next and previous tab still move between panels.
5. `Dropdown`: a box with the choice; a press opens its rows over the widgets below (above
   it when there is no room below), a row chooses and closes it, a press elsewhere closes it.
   With focus, accept opens and closes it, up and down change the choice while it is open.
   New event kind `UiEventKind::Open` (value 1 open, 0 closed); a new variant, existing events
   unchanged. `Radio`: options `columns` across; click or left/right (up/down in one column)
   selects; at an end focus moves on, as a list does. `Image` (stretched, square without a
   height) and `Icon` (`size` square, centred) draw image files tinted by `color` (0533).
6. `Layout` gains per item `live` (laid out inside the panel: focus may visit), `shown` (live
   and visible: drawn, hit), `clip` (the scroll view it is cut to), the tree, and contents
   heights. Each item is judged by its own rectangle, so a tall container past the bottom
   still lets the children that fit work. The checks that were written as "above the bottom
   padding" in pointers, focus and drawing read these instead.
7. `ui_layout` reports widget panels on the screen: `ui.panel_overflow` (items past the
   bottom padding or past a container that does not scroll) and `ui.panel_text_overflow` (a
   label wider than the room its widget gives it, a word wider than a label), so an agent
   fixes a screen without looking.

Not chosen: one entity per widget with parent links (a screen of 40 entities, layout across
entities each tick, larger scenes and more tokens); a nested `Vec<UiItem>` inside container
variants (recursive reflected types, deep JSON an agent must balance); flexbox in full
(grow, shrink, wrap, basis): span weights and natural widths cover menus and HUDs.

Every pinned hash and reference stays: a scene without the new items lays out, draws and
hashes as before (`ui-panels` 630646fc, `ui-focus` 9519f9b9, the drift hash, `ui.png`).

## Focuses

Modularity: one panel holds a whole screen, on the screen, in the world or on a canvas.
Token use: a flat list with counts; the settings example is 47 items. Performance: layout runs
when the panel changes and is cached; a 10,000-row `List` scrolled every tick costs about
2 ms with its mesh in a debug build (budget 4 ms); a `Scroll` measures each child once, 19 ms
for 10,000 labels in debug, so long lists belong in a `List`. Graphics: see 0533.

Not covered: drag to scroll, nested scroll areas scrolling an outer one in the same tick,
dropdown rows past the panel's edge on a world canvas, slots inside a scroll area.
