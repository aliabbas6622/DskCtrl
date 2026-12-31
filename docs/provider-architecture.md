# Provider architecture

## Reference review

BUA Dive v5 separates provider code into modules for direct API access, ACP,
Claude Code streaming, Codex app-server, CLI discovery, and readiness. Its
release notes also call out OpenCode session reuse and warm-provider latency.
See the [BUA Dive provider crate](https://github.com/AliSharjeell/BUADive/blob/main/crates/buadive-providers/src/lib.rs),
[model guide](https://github.com/AliSharjeell/BUADive/blob/main/MODELS.md), and
[v5 release notes](https://github.com/AliSharjeell/BUADive/releases).

The useful design choice is to keep each wire protocol in its own adapter and
normalize results at one boundary. DYNAMO is implementing that shape
independently rather than copying provider internals.

## DYNAMO adapters

| Provider | Authentication | Protocol | State |
| --- | --- | --- | --- |
| Gemini | `GEMINI_API_KEY` | Gemini Interactions API | Integrated |
| OpenAI / ChatGPT API | `OPENAI_API_KEY` | OpenAI Responses API | Integrated; this is API billing, not a ChatGPT or Codex subscription session |
| Claude API | `ANTHROPIC_API_KEY` | Anthropic Messages API | Integrated; separate from Claude Code sign-in |
| Codex | Installed Codex CLI sign-in | `codex exec` JSON events | One-turn `ask` replies |
| Claude Code | Installed Claude Code sign-in | Headless JSON | One-turn `ask` replies |
| Antigravity | Installed `agy` sign-in | Print mode JSON | One-turn `ask` replies |
| OpenCode | Installed OpenCode auth | `opencode run` JSON events | One-turn `ask` replies |

The direct API adapters only request DYNAMO's declared local functions. They
normalize tool calls into the existing runner, which still checks user-task
scope, approval, and action results. Unknown model prices fail closed instead
of being estimated as free.

CLI desktop task integration remains pending. These are agent runtimes and can
launch their own tools, while DYNAMO's local actions require its own target
checks and confirmation. They should be connected only after DYNAMO can expose
its guarded actions over a local MCP server and forward each provider's
permission or approval event to the existing local approval flow. DYNAMO must
not read, copy, or replay credentials stored by those CLIs.

Use `dynamo providers` to locate installed CLIs and
`dynamo ask antigravity "Your question"` for a text reply. The accepted CLI
names are `codex`, `claude-code`, `antigravity`, and `opencode`. Optional
`--model` selects a model supported by the installed CLI. Each call starts a
new process and uses the provider's existing sign-in. CLI quota and billing
are managed by the provider. The reply command does not execute DYNAMO actions.

## Configuration

Set `DYNAMO_PROVIDER` to `gemini`, `openai` (or `chatgpt`), or `anthropic` (or
`claude`). Use the matching API key variable above and optionally set
`DYNAMO_MODEL` or the provider-specific model variable. The selected model must
have a known price entry in `src/budget.rs`; otherwise the task is rejected
before making a request.
