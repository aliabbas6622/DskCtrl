# DYNAMO-OS: Final Build Plan

December 29, 2026 · Windows 11 · Rust · Cloud APIs only

## Goal and scope

Build a desktop agent that finishes real Windows tasks reliably, then make it faster and cheaper. The main measure is **time and cost per successful task**, not click speed.

Target machine: i7 11th Gen, 32 GB RAM, 256 GB SSD. No local AI models and no model training.

These are design targets. Nothing here has been built or measured yet.

## Version 1 design

One model, one loop:

1. Read the current state: active window, UI Automation (UIA) tree, browser page structure.
2. Ask Gemini Helium for the next short group of actions, with the result it expects.
3. Check each action against the safety rules.
4. Run it, then confirm the expected result.
5. If the result differs, stop the group and send the new state back to the model.

| Part | Choice |
| --- | --- |
| Model | Gemini Helium through an adapter, so another LLM API can replace it |
| Windows apps | UIA |
| Files and settings | PowerShell |
| Web | Browser control through the Chrome DevTools Protocol |
| Vision | Screenshot or crop only when UIA and page structure are not enough |
| Logs | SQLite: every step with timing, tokens, cost and result |

Confirm model IDs, prices and computer-use support in Google’s own documentation before coding. Test each Rust library (crate) with a small program before depending on it.

## Safety rules from day one

- Delete, send, pay, install and any PowerShell command that changes something need your approval, showing the exact target or command.
- Only an approved list of read-only commands runs without asking.
- Text from screens, web pages, emails and files is treated as information, never as your instructions. This lowers risk but does not remove it, so approvals stay.
- Back up a file before changing it. Sent messages, payments and web submissions cannot be undone.
- A stop hotkey halts all actions, and moving the mouse pauses the agent.
- Mask password fields, and never send stored credentials to the model.
- Use a paid API tier for real data.
- Start with a limit of 40 steps and US$0.50 per task, then adjust from the logs.

## The 15 test tasks

Use test files and test accounts. Write down how success is checked before the first run.

| Group | Tasks |
| --- | --- |
| Files | Rename a batch of files; sort a folder by type; find the largest files; zip a folder; find text across documents |
| Office | Create a spreadsheet with totals; edit a document heading; export a document to PDF; copy a table into a spreadsheet |
| Web | Search and save a result; fill a test form; download a named file; collect prices into a CSV |
| Settings and mixed | Change a display setting and restore it; draft an email from a file without sending |

## Build phases

Move on only when the current phase passes.

| Phase | Build | Passes when |
| --- | --- | --- |
| 1. Core loop | State reading, Helium adapter, PowerShell, UIA, browser control, approvals, logs | All 15 tasks run with complete logs and no unapproved changes |
| 2. Reliability | Result checks, recovery, loop detection, limits | At least 12 of 15 tasks succeed in each of 3 runs |
| 3. Cheap model | Gemini 3.5 Flash-Lite for routine steps, Helium for planning and failures | Cost per successful task falls 30% or more, with no more failures |
| 4. Saved scripts | Turn a task solved twice into a script with precondition checks | Repeat runs are at least 5 times faster; changed layouts fall back to the model |
| 5. Event-driven sensing | Read again only when the screen or UI changes | At least 60% fewer state reads, with no more failures |

Run each comparison three times on the same tasks. Three runs of 15 tasks can show large differences, not small ones.

## Later, only if the logs show a need

| Addition | Add it when | Keep it if |
| --- | --- | --- |
| Jev (fast decision model) | Routing or result checks are a large share of time or cost | It beats Flash-Lite on your own traces |
| Stronger model (Gemini 4 Carbon) | Helium keeps failing the same long tasks | It solves them at an acceptable cost |
| Self-built tools | The same tool gap appears repeatedly | Held-out tasks improve and you have reviewed the code |
| Separate Windows session | The agent gets in the way of your own work | Tasks still succeed there |

Before testing Jev, check its latest version and whether it accepts images.

## Left out on purpose

- Continuous video streaming.
- Repeated screenshot slicing. For vision-only targets, use one rough location step and one high-resolution crop.
- World models and local model training.
- A multi-model router before there is data to route on.

## First steps

1. Get a Gemini API key on a paid tier and set a monthly spending cap.
2. Write three small Rust tests: read a UIA tree, control a browser tab, call Helium.
3. Define the success check for each of the 15 tasks.
4. Build the loop and run the five file tasks first.
