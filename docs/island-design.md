# Floating island design

The island is the default Windows launch surface. At rest it is a small dot at
the top center of the screen, like a camera notch. Hearing the wake phrase,
listening, task activity and errors pop it out into a compact pill with the
state icon and label. Clicking the dot or pill opens the full panel with the
current state, wake-word instructions and the close control. After returning
to idle, an automatically opened pill collapses back to the dot after a short
linger. The close control stops the listening session.

![Rendered island states](images/island-states.png)

## References

- [Apple Live Activities guidance](https://developer.apple.com/design/human-interface-guidelines/live-activities) informed the compact and expanded presentations and the use of short, glanceable status labels.
- [Windows Dynamic Island](https://github.com/nazimferragh/windows-dynamic-island) and [Dynamic Island Windows](https://github.com/d4kw1n/Dynamic-Island-Windows) illustrate the top-edge Windows placement.
- [WinIsland](https://github.com/zHeuzy2/WinIsland) and [Windows Island](https://github.com/HeyyCzer/windows-island) provided additional examples of expandable desktop surfaces.
- [Win Dynamic Island](https://github.com/649472774/win-dynamic-island) demonstrates animated desktop transitions using a web UI.

The implementation uses native Windows windowing and draws its own visuals.
The design references are inspiration. No artwork or implementation code is
copied from those projects.

## Interaction

The island presents distinct visual states for startup, idle listening, model
planning, task execution, pause and failure. Motion and icons supplement text so
that color alone is never needed to understand the state. The wake phrase is
recognized locally using TinyASR. After “hey Dynamo”, speak the command in the
same sentence or within the follow-up window. Close the island to stop listening.

The first launch may need to download and unpack the speech models. A default
microphone and Windows microphone permission are required. The recognizer uses
local transcription to identify the phrase, so recognition quality depends on
the microphone, background noise and pronunciation. Task text may be sent to
the configured AI provider when a local handler cannot complete the task.
The listener retries after a failure with increasing delays up to one minute.

For offline design review, the explicit CLI command
`island-frame "Working" frame.bmp --expanded` exports the same renderer used
by the live island without starting the microphone.
