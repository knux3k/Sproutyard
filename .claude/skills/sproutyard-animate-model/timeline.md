# Timelines: cutscenes and scripted sequences

A cutscene, an intro or a boss entrance is a `*.timeline.json` file of tracks over time,
played by an entity with `Timeline { file, playing, time, skippable, skip }`. Entities are
named by their scene `name` (names a timeline uses must be unique).

```json
{ "format": "sproutyard.timeline", "version": 1, "length": 20,
  "tracks": [
    { "kind": "clip", "target": "hero", "keys": [ { "at": 0, "clip": "Idle" },
        { "at": 3, "clip": "Walking_A", "fade": 0.4 }, { "at": 15, "clip": "Cheer", "loop": false } ] },
    { "kind": "path", "target": "hero", "path": "road", "start": 3, "end": 11, "from": 0, "to": 13.5,
      "ease": "QuadInOut", "face": true },
    { "kind": "tween", "target": "door", "field": "Transform.translation.y", "start": 9, "end": 11,
      "from": 1.25, "to": 3.6, "ease": "QuadOut" },
    { "kind": "active", "target": "boss", "keys": [ { "at": 0, "on": false }, { "at": 14, "on": true } ] },
    { "kind": "camera", "target": "camera", "keys": [ { "at": 0, "shot": "shot_wide" },
        { "at": 5, "shot": "shot_rail", "blend": 1.5, "ease": "CubicInOut" } ] },
    { "kind": "sound", "keys": [ { "at": 9, "sound": "builtin:thud", "target": "door" } ] },
    { "kind": "event", "keys": [ { "at": 14, "name": "boss_appears", "data": { "hp": 3 } } ] },
    { "kind": "caption", "target": "subtitle", "keys": [ { "at": 1, "text": "The gate is shut.", "for": 3 } ] } ] }
```

- Keys are in time order, within `0..length`. Easings are the tween names (`Linear`,
  `QuadInOut`, ...). A clip key cross-fades from the key before over `fade` seconds.
- A shot is any entity with a `Transform` (and `LookAt` to aim it); give it a `Camera` that
  is `Inactive` to set the lens (`fov_y_degrees`), and a shot without one keeps the lens of
  the shot before. The driven camera must not have `LookAt`. A camera rail is a `path`
  track on a shot entity.
- Scripts hear events with `engine.listen("timeline_event")` (`detail.name`, `detail.data`);
  the end logs "timeline_end" (`skipped`).
- Skip: set `skip` to true on a `skippable` timeline. Everything takes its end state and
  events not yet fired fire in that tick; sounds do not. Play again: `time` 0, `playing`.
- The time is the whole state: a save mid-way plays on the same. Tracks write only while
  their span runs, so game code may move the targets before and after.

## Check and review

- `timeline_check` with `scene` binds every name and lists problems with a JSON pointer
  (`timeline.target`, `timeline.clip`, warnings `timeline.override`); with `file`, shape only.
- `timeline_shots` with `scene` plays it from 0 and draws the camera at `times` (or `count`
  even steps) into one contact sheet PNG, captions listed per frame: review the cutscene
  from one image. The same input gives the same sheet.
- Example: `examples/timeline-intro.scene.json`.
