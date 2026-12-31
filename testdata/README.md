# Local file task fixtures

These synthetic files are safe targets for exercising DYNAMO-OS file commands.
Use `testdata\files` for read-only search and largest-file checks. For rename,
sort, and zip checks, make a disposable copy of this folder first; those commands
require an explicit `APPLY` confirmation and create backups for moved/renamed
files.
