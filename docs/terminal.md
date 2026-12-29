# Flash in the terminal

## The experience

Open a terminal, type `flash` and ask a question. Follow up with “make that
change and add a test”. Inspect the diff, accept it and return to the same
conversation. These steps should take one session, with no run IDs to copy
and no browser, config editor or export command required.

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

## Acceptance

Test the first launch and restart in an isolated home. Exercise Unicode,
paste, scrolling, resize, cancellation and terminal restoration in a real
pseudo-terminal. Against a loopback provider, check request contents, edit a
fixture over multiple turns, verify, review, apply and undo. Exercise bad
credentials, offline history and a changed checkout. Run the existing CLI
suite and repeat the first-launch smoke test using the installed executable.
