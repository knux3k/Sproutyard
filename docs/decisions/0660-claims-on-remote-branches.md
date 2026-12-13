# 0660: Claims are read from every fetched remote branch

Date: 2026-12-13. Status: accepted (package AI-4). Focuses 1 (modularity), 2 (agent use).

## Context

Claims are one file per piece of work (decision 0161). An agent on its own branch sees only
the claims of the branches merged into its checkout, so two agents on two branches could
claim the same area and learn it only at merge time.

## Decision

- `handoff_status` also lists `remote_claims`: the claim files on every ref under
  `refs/remotes` (not `HEAD`), read with git from the project folder (so a game in a
  sub-folder of its repository reads its own), at most 64 refs. A claim equal to a local one
  is left out; one claim on several branches is one entry with all its refs.
- Overlaps and the next free decision number count local and remote claims together.
  `handoff_claim` refuses an area that overlaps a claim on another branch and names that
  branch.
- Git runs through `engine_host::spawn`: one call per remote ref plus two, whatever the number of files
  (`for-each-ref`, one `ls-tree` per ref, one `cat-file --batch`). No git, no repository or
  no remotes means no remote claims and no problem.
- The operation never fetches: it reads what the clone has. The skill says to `git fetch`
  first.

## Rejected

- Fetching inside the operation: network use and credentials inside an operation, and a
  call that is not repeatable.
- A claims server or a shared file outside git: a second place to keep in step, and one
  vendor's service.
- Local branches as well: they are the agent's own work, already visible by checking out.

## Consequences

- A claim is seen by others once its branch is pushed and they fetch. A branch deleted on
  the remote is seen until the clone prunes it; more than 64 remote refs is a problem that
  says how to prune.
