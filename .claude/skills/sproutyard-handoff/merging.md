# Merging scenes between branches

Scene files merge by entity id, component and field, not by lines.

## Switch it on (once per clone)

`project_init` writes `.gitattributes` with `*.scene.json merge=sproutyard-scene` and prints
the one command git needs (git keeps drivers out of the repository):

```
git config merge.sproutyard-scene.driver "sproutyard scene merge %O %A %B"
```

An older project adds that `.gitattributes` line itself. Hosting sites never run a merge
driver: merge `main` into your branch on your machine before you open or merge a pull
request.

## What a merge does

- Both sides kept, one side changed, or both changed different fields: joined.
- An id both branches added for different entities: theirs takes the next free id, and every
  reference to it on that side moves (parent, prefab root, any entity field).
- A value changed two ways, or an entity edited on one side and deleted on the other: a
  conflict. Git stops; the file stays a valid scene holding our value, and each conflict is
  printed as `scene.merge_conflict` with `at` (`/entities/<id>/components/<Name>/<field>`),
  base, ours and theirs.
- A reference to an entity the other side deleted: `scene.merge_problem`.

## Finishing a stopped merge

Set the value you want with `component_set`, `entity_update` or `entity_delete`, run
`scene_validate`, then `git add` the file and commit. Or run the operation with choices:

```
sproutyard op merge_scene '{"base": "b.scene.json", "ours": "scenes/main.scene.json",
  "theirs": "t.scene.json", "resolve": [{"at": "/entities/4/components/Position/x", "take": "theirs"}]}'
```

(`git show :1:<file> > b.scene.json` and `git show :3:<file> > t.scene.json` give base and
theirs during a stopped merge.) It writes only a clean result unless `keep_ours` is set.
