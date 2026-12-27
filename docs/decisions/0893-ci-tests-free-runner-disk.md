# 0893: The Linux test job frees runner disk and prints what it used

Date: 2026-12-25. Status: accepted. On decisions 0746 (four test shares) and 0260 (a red run
names everything). Focus 3 (performance of the checks: a share that dies proves nothing).

## Problem

Each test share builds every test binary of the workspace in debug: 430 binaries, 100 to
470 MB each, about a third of that line tables. On the hosted Linux runner this came near the
free disk. A share then died with "No space left on device" (once as "the runner lost
communication"), and kept no log, so nothing said what had grown.

## Decision

- On Linux, the test job first removes preinstalled toolchains it never uses: the Android
  SDK, .NET, Haskell and CodeQL. No test reads them (the Android package job is a separate
  job with its own runner).
- It prints free space after that, before the tests, and after them with the size of
  `target`, also when a step failed.
- Line tables stay. Dropping them would save about a third of each binary, but a red run
  would lose its line numbers.

## If the disk fills again

Read the printed sizes. The next cuts, in order: build the debug test binaries with
`split-debuginfo`, move `target` to the runner's second disk, then drop line tables.
