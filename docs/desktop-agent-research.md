# Desktop agent implementation notes

This note records design ideas checked against public repositories. It is not
an endorsement of their releases or a dependency decision.

## Projects reviewed

- [Freefall](https://github.com/virajverse/freefall) is a native Windows Rust
  agent with model/provider choices and several speech paths. Its release notes
  describe local key protection with DPAPI and immediate voice interruption.
- [OpenSkydive by ThinkFlow Lab](https://github.com/ThinkFlowLab/openSkydive)
  describes a cross-platform app with a Rust core, UI overlay, app adapters,
  model choices, dry-run/guide modes, and an explicit stop/pause flow. Its
  current README reports mixed benchmark results, including Windows being
  ungraded on one listed suite.
- [Freefall Windows driver notes](https://github.com/Dezijer/freefall-windows/blob/main/clients/windows/README.md)
  detail a useful emergency-stop design: low-level keyboard and mouse hooks on
  a separate thread, user-input takeover, held-input release, and stop behavior
  if the hook loop fails.

There are several unrelated repositories named OpenSkydive. The notes above
refer to ThinkFlow Lab's app. These projects have different scopes and maturity;
their documentation is useful for design review, not proof that their behavior
will transfer directly to DYNAMO-OS.

## Decisions for DYNAMO-OS

1. Keep exact app matching and URL opening local and deterministic. Add model
   planning only after an app is found, focused, and its fresh UI state is read.
2. Add an emergency stop and user-takeover signal before broad keyboard or
   pointer control. Poll it before every tool action and before every repeated
   input; release any input DYNAMO holds on stop or takeover.
3. Keep the current UIA-first path for controls and browser accessibility,
   with loopback CDP as an optional richer page adapter. Avoid requiring a
   browser launch flag for ordinary window/tab detection.
4. Keep a dry-run preview available for future broad UI actions. Continue to
   require exact local approval for writes, submissions, and other sensitive
   effects, and show the target and proposed change before approval.
5. Validate with isolated fixtures and three complete runs before changing
   model routing or adding saved scripts. Record success checks, failures,
   latency, and estimated cost per successful task; do not infer a pass from
   isolated successful examples.

## Current gaps

The project has deterministic `open <app>` handling, bounded UIA reads and
approved UIA actions, local FindX search, and a read-only browser fallback.
The emergency-stop/mouse-takeover path, broad navigation, native Office
workflows, and full 15-task evaluation remain open. The release build is also
blocked until Cargo can fetch the pinned TinyASR source.
