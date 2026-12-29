# Flash on the desktop

## What the developer should be able to do

1. Open Flash from Finder. Start a conversation or choose a local Git project.
   Return to a previous task without looking up a run ID.
2. Select **Sign in with ChatGPT**. Complete the sign-in in the system browser
   and choose a model returned by the service. Support a separate API key,
   DeepSeek, a local server and other compatible Chat Completions providers.
3. Type a question, follow the reply and ask for a change. Stay in the same
   window to inspect tool output, run a check, compare a patch, accept or undo.
   Keep the checkout intact when the user rejects a patch.
4. Return to the terminal with `flash`. Keep existing command syntax and
   durable project logs. Leave plugins and general desktop automation out of scope.

## How the pieces fit

- A macOS application bundle launches Rust on the main thread. A native
  window hosts the local interface. Load the interface from bundled assets.
  Keep browser navigation, remote scripts and arbitrary shell access out of it.
- Use an independent task loop for model I/O, cancellation, snapshots and
  checks. Reuse the terminal's driver, tools, run store and publication
  checks. A model response can only propose operations. Only the operator
  can approve a check command or write a patch.
- Use the official [Codex App Server](https://developers.openai.com/codex/app-server/)
  over standard I/O. Let it manage browser sign-in and the callback in a
  Flash-specific Codex home. Never copy the user's existing Codex credentials.
  A ChatGPT session stays on that route. It cannot supply API keys to other
  providers. See [OpenAI authentication](https://developers.openai.com/codex/auth/).
- Keep project history local. Do not send a conversation to a different service
  after a switch. Never inject a key, login URL or raw provider event into a
  transcript. Keep checks explicit and show the exact command before execution.

## Acceptance

Run the login handshake and cancel it in a clean state directory. Exercise
success, denied access, cancellation and logout against a test transport.
An actual account owner must finish browser sign-in. Test the installed app
with keyboard input, long messages, project switching, an interrupted task,
diff review, conflict handling, acceptance, undo and restart. Run the terminal
regressions as well.
