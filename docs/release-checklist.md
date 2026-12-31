# Windows release checklist

The release executable is a 64-bit Windows GUI application. Static inspection
of the current build found only Windows system DLL imports. It still needs a
supported Windows installation, microphone permission and network access for
the initial speech model download. Static inspection cannot verify microphone
capture or visual behavior on another computer.

1. Run `.\build.ps1` from PowerShell in the project directory. The script prints the executable path and SHA256 hash. If the canonical executable is in use, use the timestamped path printed by the script.
2. Open the printed executable. The floating island should appear at the top of the screen. Click it to expand the status, then close it to stop listening.
3. Allow microphone access in Windows settings. On first launch, allow time for the speech models to download into `%LOCALAPPDATA%\DYNAMO-OS\models`. Speak “hey Dynamo, open Brave and search YouTube for Kangna.” Check that the island changes state and the search opens.
4. Open the CLI from a terminal with `& .\dist\DYNAMO-OS.exe --help` or substitute the printed executable path. Check that help is visible. For a file change, use a disposable folder and confirm the approval prompt appears before changes.
5. Close the island and confirm listening stops. Record the executable hash and any launch or microphone errors with the release notes. Keep API keys and recordings out of release artifacts.

For an offline visual review, run `& .\dist\DYNAMO-OS.exe island-frame "Thinking" .\thinking.bmp --expanded` and inspect the bitmap. This does not exercise microphone capture. If the listener fails during a live check, verify that the status changes to voice unavailable and that it retries. Windows confirmations cover file, office and UI actions. Large previews can require the explicit console interface.
