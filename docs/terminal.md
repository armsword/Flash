# Flash in the terminal

## The experience

Open a terminal, type `flash` and ask a question. Follow up with “make that
change and add a test”. Inspect the diff, accept it and return to the same
conversation. These steps should take one session. The user can work
without copying run IDs, editing a config file or exporting a patch.

1. **First launch.** Choose a provider, enter a model and a masked key if
   needed. Explain where each value goes. Allow a local endpoint with no key.
   Show a way to try an offline example. It must identify itself as scripted.
2. **Work.** Keep the project, model and permissions visible. Stream actual
   replies. Show tool targets, failures and check results as they happen.
   A follow-up can refer to the previous answer and change a pending patch.
3. **Review.** Display the proposed changes in place. Distinguish unchecked
   code from a pass. Ask before touching the checkout. The user can decline,
   request another edit, apply or undo without losing the conversation.
4. **Return.** Reuse the saved model after restart. Browse local work, inspect
   the last result and pick up a paused task. A provider failure must leave a
   usable input box and an obvious way to fix the settings.

![The initial provider picker](images/setup.png)

## Model and project settings

Under **OpenAI**, choose **使用 ChatGPT 登录** to sign in with the
[official Codex CLI](desktop.md#connect-an-openai-account). Finish the
browser flow and choose a model. If it offers [reasoning levels](desktop.md#reasoning-effort),
use `↑↓` and press `Enter` to save. Use `Home` to select the provider default
or `Esc` to return to the model list. The desktop and terminal share the
saved model, reasoning effort and Flash-specific login. Choose
**使用 API Key** to use the OpenAI API instead.

The API presets start with [deepseek-flash](https://api-docs.deepseek.com/)
and [gpt-5.4-mini](https://developers.openai.com/api/docs/models/gpt-5.4-mini).
Each is editable. The local preset starts at `http://127.0.0.1:11434/v1`.
Choose the native tool format for a model that supports tool calls or try
JSON Schema for a compatible local server. A server must support the chosen
format. Model discovery sends a GET to the service's models endpoint only
on request. It sends no project data.

Use `/model` to change the connection. Public settings live in
`settings/model.json` in the Flash state directory. Flash looks up a
provider key only at the provider's origin. It uses `FLASH_API_KEY` only
when `FLASH_BASE_URL` identifies the same endpoint and no vendor key is
available. A saved environment reference needs the same environment on
restart. On macOS a manually saved key lives in Keychain. Linux stores
it in the settings file with mode `0600`. The session-only choice skips
the settings write, including for a local server with no key.

## Interaction and boundaries

- A terminal on both input and output opens the interactive view. Explicit
  subcommands keep their current output and exit codes. Pipes never wait for
  a terminal. Outside Git, the user can configure Flash and open a checkout
  without Flash running `git init` or walking their home directory.
- Use a single conversation column. Reserve the bottom for the draft and
  context-sensitive keys. Move setup and detailed reviews out of the reading
  path. Keep the cursor on a grapheme boundary and count terminal cells,
  including Chinese input. Resize without resetting the draft.
- Keep setup separate from task data. Credentials stay out of prompts, run
  logs, command arguments and rendered strings. Scope saved credentials to
  their endpoint. Changing providers must not silently forward history.
- Use the same driver, tools, snapshots, checks and publication preflight as
  the CLI. Render committed actions separately from streaming text. An
  interrupted generation cannot create a tool call. A check requires an
  operator-selected command. An unknown outcome requires explicit retry.
- Carry a bounded window of complete user and answer pairs. Give the next
  turn the saved proposal until accepted. After acceptance take a new
  snapshot of the checkout. Do not replay hidden provider state as chat.

## What a restart restores

A new process starts with an empty editor. In a checkout, `Ctrl+R` opens
local tasks. Select one to read the saved steps and continue the conversation.
A turn retains up to 16 complete recent question and answer pairs, bounded
by 24 KiB before encoding. Tool results are kept in the local journal.
Reopening a verification restores the conversation at that point. It never
silently authorizes the previous check. A change of service starts a fresh
conversation. Chat outside Git stays in memory and has no project tools.

## Acceptance

Run `cargo test --locked --test cli terminal::` on a host with loopback and
pseudo-terminals. The tests launch the compiled binary and decode the screen.
The setup and chat previews use captured terminal cells at 96 × 30.
The [review example](images/review.png) uses a 100 × 34 terminal.

Test the first launch and restart in an isolated home. Exercise Unicode,
paste, scrolling, resize, cancellation and terminal restoration in a real
pseudo-terminal. Against a loopback provider, check request contents, edit a
fixture over multiple turns, verify, review, apply and undo. Exercise bad
credentials, offline history and a changed checkout. Run the existing CLI
suite and repeat the first-launch smoke test using the installed executable.
