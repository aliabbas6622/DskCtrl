# DYNAMO-OS evaluation suite

`tasks.json` defines the 15 build-plan tasks and the observable checks for each
one. It is a review manifest, not an executor: reading it or adding a task does
not launch apps, change settings, submit forms, send mail, or contact a website.

## Run protocol

1. Use only synthetic files, mock pages, mock settings, and mock accounts under
   `eval/fixtures/`.
2. Create a fresh disposable copy of each mutable fixture for every run. Record
   its initial file list and SHA-256 hashes before the task starts. Substitute
   `{fixture_path}` in the file-task request templates with that copy's absolute
   path. For zip, use a sibling output path in the same disposable run folder.
3. Check each task's listed postconditions independently, then record the
   result, elapsed time, model token counts, estimated cost, and any approval
   prompt shown.
4. Repeat each task three times from a clean fixture. The plan's target is at
   least 12 successful tasks in each run. Do not average a failed run away.
5. Keep unsupported tasks marked `not-implemented`; do not count a plan preview
   or a manually completed task as an agent success.

## Current scope

The file tasks have local implementations. Four limited office-style helpers
are also implemented for UTF-8 CSV totals/table copy, first-heading edits in
UTF-8 text, and text-only PDF export from UTF-8 text or HTML. Synthetic source
fixtures and expected-result manifests for these helpers exist under
`eval/fixtures/office/`, but `run-files.ps1` does not evaluate them yet. These
helpers do not cover native XLSX/DOCX workflows. Four synthetic web fixtures
now exist under `eval/fixtures/web/`. Current web helpers only search local JSON,
validate and display proposed form values without mutating a page, inspect an
already-present file, and export local prices to CSV after exact `APPLY`. Those
helpers are available in the Gemini task loop with exact-path/value scope gates.
They do not browse a site, download a file, save a result, change a live form,
or submit it, so the matching plan tasks remain partial. Simulated settings and
email tasks still lack fixtures and dedicated tools. Web evaluation must use
local mock data and must never submit a form or send a message. The
display-setting task must use only a fixture file, not Windows settings.

Synthetic file fixtures and expected-result manifests for the five file tasks
are present under `eval/fixtures/files/`. Office source fixtures and manifests
are under `eval/fixtures/office/`. Keep manifests outside mutable fixture roots
so the zip task does not archive its own expected data. Copy the rename, sort,
and zip source folders into a fresh disposable run directory before each run;
never run mutating evaluations against canonical fixtures. The simulated
settings and email fixtures still need to be created.

`run-files.ps1` automates the five file-task evaluations for three runs each.
It requires a built `dist\DYNAMO-OS.exe` (or accepts `-DynamoExe`), copies every
canonical fixture into a uniquely-created subdirectory under `%TEMP%`, types
`APPLY` only to the child process for the isolated rename/sort/zip copies, and
writes command output plus `results.json` into that same evaluation directory.
It does not remove the run directory; inspect or delete the exact printed path
yourself after reviewing the evidence. The script has not been run yet.
