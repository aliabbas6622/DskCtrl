# DYNAMO-OS

Windows desktop agent written in Rust. Double-click
`dist\DYNAMO-OS.exe` to start the floating island and local voice listener.
At rest the island is a small dot at the top center of the screen. It pops out
into a pill while listening, thinking, working, or showing an error. Click it
to open the full panel with details and the close control. Say “hey Dynamo”
followed by your task, or say the task within the next five seconds. Close the
panel to stop the listening session.
If the microphone listener fails, the island reports voice unavailable and
automatically retries with increasing delays up to 60 seconds.

## Build

Run `build.ps1` from PowerShell. It uses the 64-bit MSYS2 UCRT toolchain and
copies the release build to `dist\DYNAMO-OS.exe`. If that file is in use,
the script creates a timestamped executable in the same folder.

## Windows floating island

The default launch opens the island without a command menu. The first launch
downloads and unpacks TinyASR models into
`%LOCALAPPDATA%\DYNAMO-OS\models`. Allow microphone access in Windows.
The listener transcribes locally to detect the wake phrase. Task text can be
sent to the configured AI provider when local handling is insufficient.
Recognition depends on the microphone and background noise.

For example, say “hey Dynamo, open Brave and search YouTube for Kangna.”
Supported YouTube searches are opened locally in the requested browser.
Other requests use the existing task runner. Operations requiring local
confirmation show a Windows dialog with the action details. Very large
previews require the explicit console interface. See
[the island design notes](docs/island-design.md) for interaction references.

Export an offline bitmap using the same rendering path as the island for design
review. This command does not start the microphone listener. `Idle` exports as
the resting dot, active states export as the compact pill, and `--expanded`
exports the full panel.

```powershell
.\dist\DYNAMO-OS.exe island-frame "Idle" .\idle.bmp
.\dist\DYNAMO-OS.exe island-frame "Thinking" .\thinking.bmp --expanded
```

## Commands

```powershell
.\dist\DYNAMO-OS.exe --help
.\dist\DYNAMO-OS.exe inspect-ui --depth 3
.\dist\DYNAMO-OS.exe gemini-ping
.\dist\DYNAMO-OS.exe providers
.\dist\DYNAMO-OS.exe ask antigravity "Explain this idea in one sentence"
.\dist\DYNAMO-OS.exe ask codex "Explain recursion briefly"
.\dist\DYNAMO-OS.exe ask claude-code "Write a short greeting"
.\dist\DYNAMO-OS.exe ask opencode "Suggest a project name"
.\dist\DYNAMO-OS.exe plan "Describe the current foreground app"
.\dist\DYNAMO-OS.exe run "List the largest files in C:\\Users\\me\\Documents"
.\dist\DYNAMO-OS.exe run "Find files on my PC about quarterly budget"
.\dist\DYNAMO-OS.exe dictate
.\dist\DYNAMO-OS.exe browser tabs
.\dist\DYNAMO-OS.exe browser snapshot 0
.\dist\DYNAMO-OS.exe files largest .\testdata\files --count 10
.\dist\DYNAMO-OS.exe files find-text .\testdata\files cedar-lantern
.\dist\DYNAMO-OS.exe files rename-prefix .\testdata\files copy_
.\dist\DYNAMO-OS.exe files sort-by-type .\testdata\files
.\dist\DYNAMO-OS.exe files zip .\testdata\files .\testdata\files.zip
```

File tasks include largest-file listing, text search, batch prefix rename, sort
by extension, and folder zip. Read-only tasks run directly. Rename, sort, and zip
show exact paths and require approval. In the console, type `APPLY`; the island
shows a Windows confirmation. Rename and sort make no-clobber
backups under `.dynamo-backups`. Traversal skips backup folders and is capped.
The `testdata\files` folder contains synthetic examples for safe evaluation.
Copy it before running rename or sort so the original fixtures stay intact.

`inspect-ui` reads a bounded UI Automation tree from the foreground window. It
does not read control values or invoke UI actions. `gemini-ping` makes one
text-only Gemini Interactions API call; it does not enable Computer Use or
execute model actions, and it prints only status/model/reply text.
`plan` sends the task plus foreground UIA control names to Gemini for a
structured preview. It does not send control values and does not execute the
returned actions. Model token counts and estimated standard-tier costs are
stored separately from the step log. Requests set `store=false`.

`run` sends the task and a bounded foreground UIA tree to Gemini, then permits
built-in file, limited Office-style file, browser-read, FindX search,
process-name, and foreground UIA tools. A leading `open <app>` or
`open https://...` is handled locally: DYNAMO
focuses a matching running app or launches one, or opens the URL in the default
browser. A plain open request skips Gemini; follow-up task text runs after the
new window is focused. File paths must appear literally in the user's task.
Rename, sort, and zip still show a local preview and require typing
`APPLY`. UIA control snapshots omit password controls and never read values;
UIA Value writes are read back locally for verification without returning the
actual readback text. Process listing uses one hardcoded read-only PowerShell
query and is available only when explicitly requested. Each task is capped at
40 model/tool steps, $0.50 estimated standard-
tier model cost, five tool calls per model response, and 48 KB of continuation
history. Requests set `store=false`. Foreground UIA can list named controls,
invoke a named control, and set a non-password field value. Every UIA mutation
shows its exact target (and value when applicable) and requires typing `APPLY`.
Arbitrary browser navigation and arbitrary shell commands are not exposed to
this loop. Four limited Office-style file actions are available: totals and
table-copy for UTF-8 CSV, replacing the first Markdown heading in a UTF-8 text
file, and exporting readable text from UTF-8 text or HTML to a text-only PDF.
Each requires the source and new destination paths in the user's task, shows a
preview, and requires typing `APPLY`. These helpers do not edit native XLSX or
DOCX files or provide general office automation.

The `web` CLI exposes local mock-fixture helpers:

```powershell
.\dist\DYNAMO-OS.exe web search-catalog <fixture.json> "product phrase"
.\dist\DYNAMO-OS.exe web prepare-form <fixture.json> '{"name":"Ada"}'
.\dist\DYNAMO-OS.exe web inspect-download <fixture-file> expected-name.txt
.\dist\DYNAMO-OS.exe web export-prices <fixture.json> <output.csv>
```

These commands do not open URLs, contact a website, or submit forms. Form
preparation only validates and prints values; download inspection only reports
metadata for an existing local file; price export previews a new CSV and asks
for `APPLY`. The same local mock-only actions are available in Gemini's task
loop when the request includes the exact fixture paths, query/values, and mock
scope. Search, form preparation, and file inspection are read-only; price CSV
creation requires the local approval prompt.

FindX search uses the installed local CLI at
`C:\Users\aliab\OneDrive\Desktop\Findx\findx\target\release\findx.exe`
and its `%LOCALAPPDATA%\FindX` index. Set `DYNAMO_FINDX_EXE` to use another CLI
path. Search stays on this computer and is read-only.

`dictate` records up to 60 seconds from the default microphone and transcribes
locally with TinyASR. The first run downloads the English/Russian/Ukrainian
model pack, Silero VAD, and language detector from Hugging Face into
`%LOCALAPPDATA%\DYNAMO-OS\models`; later runs reuse the cache. Audio is not
uploaded. The transcript enters the same local app-opening fast path and task
runner, so later task text can still be sent to Gemini.

Browser commands use Chrome DevTools Protocol on `http://127.0.0.1:9222` when
available. Without it, DYNAMO-OS falls back to Windows UI Automation and can
list accessible Brave/Chrome/Edge tabs and read the active tab only when the
browser exposes one unambiguous Document subtree. The fallback does not switch
tabs; inactive-tab snapshots and page text hidden from UIA still need CDP.
`DYNAMO_CDP_URL` changes which local endpoint DYNAMO-OS contacts. Tab listing
and page snapshots are bounded to 100 UIA tabs or 50 CDP tabs and 20,000 text
characters. The CDP endpoint and page WebSocket must use a loopback address.

Set `DYNAMO_PROVIDER` to `gemini`, `openai`, or `anthropic` to choose the
provider for `run` and `dictate`. Set the matching API key
(`GEMINI_API_KEY`, `OPENAI_API_KEY`, or `ANTHROPIC_API_KEY`) and optionally its
model variable (`GEMINI_MODEL`, `OPENAI_MODEL`, or `ANTHROPIC_MODEL`).
`DYNAMO_MODEL` overrides the provider-specific model. Settings come from the
process environment or `DYNAMO_ENV_FILE`; without that override, DYNAMO searches
ancestor folders for `whiteboard-teacher\.env`. Process environment values take
precedence. The defaults are Gemini `gemini-helium`, OpenAI `gpt-5.4-mini`, and
Anthropic `claude-sonnet-5-6`. OpenAI/ChatGPT API use requires an OpenAI API key;
it does not use a ChatGPT subscription or Codex CLI login. Anthropic API use
requires an Anthropic API key; it is separate from Claude Code sign-in. API
keys stay in memory and are never printed or written to the SQLite log. Logs
are stored in `dynamo.sqlite3` in the current directory; set `DYNAMO_DB` to
choose another path. Codex, Claude Code, Antigravity, and OpenCode support
one-turn text replies through `ask`. Use `--model <model>` to select a CLI
model where supported. The CLI uses its existing sign-in and may consume
subscription quota. Each request starts a fresh process. Desktop task-loop
integration for these CLIs remains pending.

## Source layout

- `src/app.rs`: CLI and launch routing
- `src/island/`: floating island and voice runtime
- `src/speech/wake.rs`: local wake-phrase listener
- `src/agent/`: bounded Gemini function-call validation and task loop
- `src/budget.rs`: per-task step and estimated-cost limits
- `src/platform/apps.rs`: local running-app detection and launch
- `src/platform/actions.rs`: bounded snapshot-scoped UIA controls and approvals
- `src/search/`: FindX CLI adapter for local PC search
- `src/speech.rs`: local TinyASR microphone transcription
- `src/config/`: local Gemini settings
- `src/providers/`: Gemini, OpenAI, and Anthropic API adapters
- `src/gemini/`: Gemini Interactions API adapter
- `src/platform/`: Windows UI Automation
- `src/browser.rs`: read-only CDP and browser UIA access
- `src/tasks/files/`: bounded file tasks and approval/backup handling
- `src/logging.rs`: SQLite step log
- `testdata/files/`: synthetic task inputs

## Remaining from the build plan

General browser navigation, full office
document/spreadsheet workflows, and the automated three-run evaluation remain
incomplete. UIA Invoke and ValuePattern actions are available with local
approval, but broader keyboard and pointer control is not implemented. The
plan's 15-task pass gate has not been measured yet. TinyASR source is vendored
at a pinned revision under `vendor/`; model weights download on first use.
