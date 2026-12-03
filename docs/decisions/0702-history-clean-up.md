# 0702: One history clean-up, and commit identities are checked

Date: 2026-12-03. Status: accepted. Focus 2 (limited context).

## Context

RULES.md rule 9 and decision 0016 want commits that name nobody. Three things broke that on
main. Merges made with the host's merge button carried the merging account's own address
(150 of 785 commits). Commits made without the repository-local identity carried other
identities. And 279 messages held a session link, a model name or an address in a trailer.
A commit on main cannot be corrected without rewriting history, which changes every commit
id after it. The first plan refresh (0331) set this for the 1.0 release. The owner decided
the same day, 2026-12-02, to do it at once, while the repository has no tags and no forks.

## Options

1. Leave the history and check new commits only (0650).
2. Rewrite once before 1.0, the earlier plan: every month adds commits, pins and readers.
3. Rewrite now, every branch at once.

## Decision

Option 3. The asset pool was rewritten on 2026-12-02, the engine repository on 2026-12-03
at 00:39 UTC.

- What changed in a commit: author and committer became the contributors' identity with
  their dates kept, signatures were dropped, messages lost session trailers, and every form
  of the AI credit became the plain line of rule 9. Nothing else changed: every commit has
  the tree, the parents, the dates and the subject of the commit it replaces.
- The tools are in `scripts/history-cleanup/`. `rewrite_history.py` is a pure function of a
  commit and its rewritten parents, so every copy of the repository gives the same ids.
  `verify_rewrite.py`, written apart from it, fails unless each commit matches its twin.
  `run_cleanup.py` runs both and replaces all branches in one all-or-nothing push in which
  every branch carries a lease, so a branch that moved meanwhile stops the whole push.
- Counts for the engine repository: 882 commits on 107 branches, 782 identity lines and 279
  messages changed, 823 signatures dropped, 44 commits kept their id. No file version in
  the history holds the address the merges carried, so no tree had to change. A fresh
  clone after the push showed all 107 branch heads at the ids worked out beforehand.
- From now on `scripts/check-commit-identities.sh` runs in the secret scan job over the
  whole history of HEAD and is part of the CI gate. It allows an address under the reserved
  `.invalid` domain, the plain no-reply address of the AI credit, and the two no-reply forms
  the host writes for a merge made on its site. The merging account keeps its address
  private, so a web merge names the account and no address.

## Consequences

- Every commit id after the first 44 changed. Ids quoted in tracked files were updated
  in the same pull request. A game that pins the engine by commit id moves its pin to the
  new id of the same commit.
- A branch or a clone from before the clean-up must never be merged with anything
  rewritten: that brings every old commit back, and the identity check refuses it. Take the
  rewritten twin of the branch instead; the head of the check script says how.
- Rewritten commits have no signature, so the host no longer shows them as verified.
- The check holds every commit to rule 9, an outside contributor's too. Whether such
  commits may keep their own identity is the owner's call when the first one arrives.
- Old commits stay reachable on the host through pull request refs until the host removes
  them at the owner's request (OWN-9). Copies made before the clean-up keep the old
  history, and public archives of the host's activity may hold old metadata. Nothing here
  can change that, which is why new commits are checked: 0650 for messages, this record for
  identities.
- The message check of 0650 judges commits from its cutoff on. Older messages were cleaned
  by this rewrite. Two old subjects still trip its trailer rule by their wording alone; they
  name nothing and stay.
