# Flash

[中文指南](README.zh-CN.md) · [Desktop](docs/desktop.md) · [Terminal](docs/terminal.md) · [Product decisions](docs/product.md) · [Design](docs/design.md) · [Measurements](docs/measurements.md)

Flash is a Rust coding agent for the desktop and terminal. Ask a question
or open a Git project and give it a task. It edits a snapshot of your working
files, including uncommitted changes. **You review and accept a patch before
Flash writes it to your checkout.** The interface is in Chinese.

![Flash on macOS with ChatGPT sign-in, API or local model setup and an offline example](docs/images/desktop.png)

## macOS app

From the Flash checkout, use Git and Rust 1.89 or later.

```sh
./scripts/install-macos.sh
open "$HOME/Applications/Flash.app"
```

Choose **使用 ChatGPT 登录** to sign in with OpenAI in your browser. Return
to Flash and pick a model. This path uses the [official Codex CLI](https://developers.openai.com/codex/cli/).
Click **推理** beside the model name to [choose a reasoning level](docs/desktop.md#reasoning-effort)
for your next message. The list depends on your account and model.

You can also use an API key or a local service. To try a repair without an
account, select **先体验一次离线修复**. The example uses scripted decisions
and runs real Rust tests in a temporary directory.

Press `⌘O` to open a Git project. Type `@` to choose a file. Inspect the patch,
confirm a check command and decide whether to apply the changes. Use `⌘K`
to find previous sessions, `⌘,` for model settings and `⌘/` for help.
See the [desktop guide](docs/desktop.md) for account storage and controls.

![A failed test, a one-line fix and a passing check in the offline example](docs/images/desktop-review.png)

## Terminal and command line

Use Git and Rust 1.89 or later on macOS or Linux. From the Flash checkout, run

```sh
cargo install --locked --path .
flash
```

Use `flash` for the [interactive terminal](docs/images/flash.png). On macOS,
`flash desktop` opens a desktop window in your current project. You can also
use `flash -C /path/to/repo desktop`. Both interfaces share model settings
and project history.

1. Choose DeepSeek, OpenAI, a local model or a custom service in the
   [first launch wizard](docs/images/setup.png). Under OpenAI, you can
   sign in with ChatGPT and choose a model.
2. For an API connection, enter the key if required. Enter a model ID
   or press `Ctrl+L` to fetch
   the list and paste a name to filter it. Use a Chat Completions endpoint.
   For most custom services the base URL ends in `/v1`.
3. Select **保存并开始** to save and start. Flash requests a completion when
   you send your first message. Type `/` to browse commands.

Start inside a Git checkout or use `flash -C /path/to/repo`. Outside Git,
you can chat without file access. Use `/open /path/to/repo` to open a project.

Flash stores a key you enter in the macOS Keychain or in a plain text file
with mode `0600` on Linux. Select **仅本次使用** to keep the current settings
on disk. The wizard can also use a provider environment variable. Use
`/model` or run `flash setup` to change the interactive connection.

## Try a task

Try these two messages in this checkout.

> Read @src/cli/tui/editor.rs and explain how the cursor moves over an emoji.
>
> Add a test that backspace deletes a whole family emoji and preserves the preceding Chinese text.

Press `Ctrl+G` to [review the diff](docs/images/review.png). Use `Esc` to
return and request another edit. Press `A` then `Y` to write the changes. Use `/undo` and confirm to
reverse them. If a file to be changed has drifted, Flash stops before writing.

| Task | Terminal controls |
| --- | --- |
| Switch between coding and read-only mode | `Shift+Tab` |
| Reference a file | Type `@` and press `Tab` to complete, or use `@src/main.rs:1-8` |
| Set a check | `/check cargo test --locked`, review and confirm with `Y`. Disable with `/check off` |
| Repair a failing check | `/fix describe the defect` runs the check first and stops on a pass |
| Inspect activity or recheck a patch | `Ctrl+O` to see tool results, `/verify` to run the check again |
| Compose or look back | `Ctrl+J` for a new line, `Shift+↑↓` to scroll by line, `PgUp` and `PgDn` by page |
| Interrupt and continue | `Esc` to interrupt, `Ctrl+R` for local history, `/resume` to continue |
| Start over or exit | `/new` for a fresh conversation, `Ctrl+D` on empty input to quit |

**A check runs with your OS permissions.** It can run model-generated code
in a temporary copy. Approve checks only for projects and commands you trust.
Flash labels a patch without a passing check as unverified.

## Try a repair without an API key

Press `Esc` on the first provider screen and type `/demo` in a Git project.
You can also run the following commands in the Flash checkout.

```sh
cargo run --locked -- demo
cargo run --locked -- diff
cargo run --locked -- web
```

Open the private loopback URL printed by `web`. Select **7** to see a failing
pagination test, **11** to inspect the one-line fix, and **14** to see both
tests pass. The demo uses scripted decisions and real `rustc --test` checks.
It works offline after the build. It cannot publish the sample into your project.

```diff
-    items / page_size
+    items.div_ceil(page_size)
```

## Use the CLI in scripts

`flash ask` and `flash run` take their model settings from flags and
environment variables. They do not read the interactive key or start a wizard.

Select a tool-capable Chat Completions model with `--model` or `FLASH_MODEL`.
Set the key in your environment. For example, with `DEEPSEEK_API_KEY` set,
use a model ID available to your account.

```sh
export FLASH_BASE_URL=https://api.deepseek.com
export FLASH_MODEL='your-model-id'
flash ask 'Where is the page count calculated? Cite the file and line.'
flash run --allow-write src --exclude private \
  --check 'cargo test --locked' \
  'Fix the missing final page and add a regression test under src.'
```

**A check runs code with your OS permissions.** Flash runs your fixed shell
command in a fresh temporary copy. Model edits can affect the code it executes.
Use a disposable machine for untrusted projects. Omit `--check` to review a
proposal before executing code. `ask` has no write or check tools.

| Setting | Behavior |
| --- | --- |
| `--base-url`, `FLASH_BASE_URL` | Flash appends `/chat/completions`. HTTPS is required outside loopback. Redirects are disabled. |
| `OPENAI_API_KEY`, `DEEPSEEK_API_KEY` | Each key is used only at its vendor's API origin. The default is `https://api.openai.com/v1`. With only a DeepSeek key, the default is `https://api.deepseek.com`. |
| `FLASH_API_KEY` | Overrides vendor keys for the selected endpoint. Leave it unset for a local server without authentication. |
| `--structured`, `FLASH_STRUCTURED=true` | Ask a server with JSON Schema support for one action per turn. Useful for local models without native tool calls. |

```sh
flash ask --structured --base-url http://127.0.0.1:8080/v1 \
  --model local 'Read src/lib.rs and explain its public API.'
```

The tool set is fixed. It covers file listing, literal search, reading,
planning, diff, edit, create, delete and the operator's check. Flash loads
no plugins. An edit requires a previous read and a unique text match.

When you know where to look, send the relevant lines in the first request.

```sh
flash ask --focus src/tools/mod.rs:307-360 'How do edit and delete check file size?'
```

`ask` and `run` accept one `--focus FILE:LINE` or `--focus FILE:START-END`.
Line numbers start at one and include both ends. The selection uses the
initial snapshot, counts as a read of that file and consumes context space.
It can contain up to 200 lines and 8 KiB. Flash drops the excerpt when the
file changes. Forks start without it. The model can still read other files.
Use `--exclude` to omit paths and `--allow-write` to limit edits.

On a writable selection the model can also use `edit_line`. It supplies
the absolute line number and one line of code to insert before, insert
after, or replace that line. Flash preserves indentation and line endings.
The entire original selection must match once. A change to that file
invalidates the line numbers. The model can read the new version and use
an exact `edit` to continue.

## Review and accept

The run prints a 12-character ID. An unambiguous prefix of four or more
characters works too. `show` and `diff` default to the latest updated run.

```sh
flash runs
flash show
flash diff > proposal.patch
flash web
```

Replace `ID` and `N` below with the run ID and an event number from `show`.
Pick only the operations you need.

| Operation | Command |
| --- | --- |
| Follow a task in a second terminal after event N | `flash watch ID --after N` |
| See a patch as it stood at step N | `flash diff ID --at N` |
| Isolate the edits after step N through step M | `flash diff ID --from N --at M` |
| Test that exact revision without a model | `flash verify ID --at N --check 'cargo test --locked'` |
| Test the patch together with your later work | `flash verify ID --current` |
| Compare two proposals with a shared base | `flash compare LEFT_ID RIGHT_ID` |
| Try another approach from that revision | `flash fork ID --at N 'Keep the API and simplify the fix'` |
| Continue a paused run with five additional requests | `flash resume ID --extra-requests 5` |
| Add guidance without losing context | `flash resume ID --note 'Keep the public API'` |
| Preview edits and conflicts | `flash apply ID --dry-run` or `flash undo ID --dry-run` |
| Accept a completed proposal | `flash apply ID` |
| Reverse that publication | `flash undo ID` |

`verify` creates an independent run with its own ID. It can reuse the
original check. Apply the verified **child ID** to take a historical fix.
`fork` starts with the selected files and a new goal. It keeps the original
base, provider and path restrictions by default.

If you kept editing other files, use `verify ID --current`. Flash captures
the checkout again with the original exclusions and checks a copy with
the patch on top. It stops if you changed a path in the patch. You can
combine this with `--at N`. Applying or undoing the new child affects
only the original patch. The check covers that fresh snapshot. Repeat it
if the checkout changes again.

Only a fork can switch providers on an existing proposal. For example,
`flash fork ID --base-url http://127.0.0.1:8080/v1 --model local --structured 'Simplify the fix'`
sends the new task to a local service. Use `--structured=false` for native
tool calls. The new provider can receive file contents, repository guidance
and the check command. It receives no prior conversation or private provider
state. Check `FLASH_API_KEY` before changing endpoints. A resume always
uses the original provider.

`compare` shows both verdicts, request counts and the patch from left
to right. It flags missing or different check commands. For a fair test,
use `verify` with the same command on both runs and compare the resulting
IDs. Each comparison uses the frozen files and makes zero model calls.

Use `resume --note` to guide a paused task. Read up to 4,096 bytes from
stdin with `--note -`. Flash keeps the latest note in context and retains
earlier notes in local history. Guidance cannot change tool permissions or
the check. Add `--extra-requests` if the budget is spent. Resolve pending
tools and checks before adding a note, or start a fork.

The web view links independent checks of the same snapshot from the 60
most recent runs. A failed check hides the apply hint. Each result is
specific to its own command. The original run keeps its own status.

A dry run leaves the files, index and log untouched. With `--json`,
inspect `ready` and `files`. A conflict returns exit code 2. Flash checks
again when you apply or undo.

`apply` also accepts a completed, explicitly unverified proposal. Review its
status first. Flash checks all touched files for conflicts before writing.
It leaves unrelated files and the Git index alone. Undo checks for drift
again. Replacements are atomic per file. After an interrupted multi-file
operation, repeat the same command to reconcile known versions. Flash stops
on a third version.

## Set limits

- Repeat `--exclude PATH` to skip a file or directory before reading it.
  Repeat `--allow-write PATH` to limit changes to specific paths. Use exact,
  case-sensitive paths relative to the repository root. A directory includes
  its descendants. Exclusions win. There are no globs.
- `--check-first` runs the check on the starting revision. If it passes,
  Flash returns `no_changes` with zero model requests. Otherwise the first
  prompt includes the failure. Check `initial_passed` and `passed` separately.
  A new goal via `fork` clears this option.
- `--stop-on-pass` checks each edited batch and stops on the first pass.
  Use it with a focused acceptance test. With `--structured`, the model
  can report a blocker to pause the run. Only a passing check on an edited
  batch finishes that repair. A passing check covers only what the command tests.
- `--max-requests` defaults to 30, including retries. `--context-kib` defaults
  to 96 KiB of serialized messages, excluding tool definitions. Flash keeps
  the task and recent complete tool exchanges. Full receipts stay local.
- `--max-output-tokens` or `FLASH_MAX_OUTPUT_TOKENS` asks the provider to
  limit each response. Flash discards truncated calls. The [OpenAI endpoint](https://developers.openai.com/api/reference/resources/chat/subresources/completions/methods/create)
  uses `max_completion_tokens`. [DeepSeek](https://api-docs.deepseek.com/api/create-chat-completion/)
  and other compatible servers receive `max_tokens`.
- `--request-timeout` defaults to 300 seconds for a complete model response.
  On expiry, Flash pauses before retrying. Use `resume` to try again.
- `--check-timeout` defaults to 120 seconds. Ctrl+C cancels the active
  operation. If a check started without a recorded result, inspect side
  effects first. Only `flash resume ID --retry-check` repeats that pending check.

## Data and trust

Flash captures regular tracked and unignored working files. It omits links,
special files, Git metadata and [common secret names](src/workspace/mod.rs).
Name filters cannot detect every secret. The task, root `AGENTS.md` guidance,
check command, file excerpts and tool results can reach the model. Keep
credentials out of prompts, files, checks and output.

The snapshot limit is 50,000 files, 16 MiB per file and 512 MiB total.
Edits use UTF-8 text up to 1 MiB. A proposal can change up to 128 paths
and contain 8 MiB of changed output. Each check uses `/bin/sh -c`, a fresh
home and a reduced environment. It may need to fetch dependencies again.
Check writes in the temporary copy are discarded. Network access and
absolute paths remain available to the process.

Local state is stored outside the checkout under `FLASH_HOME`,
`$XDG_STATE_HOME/flash` or `~/.local/state/flash`, in that order. Use an
absolute path. Protect this directory. It contains source snapshots, logs,
check output and private model continuation data in plain text. There is no
automatic deletion. Browser review is read-only. Keep its URL private.

## Automate and test

```sh
flash run --json --events --check 'cargo test --locked' - \
  < task.txt > result.json 2> progress.jsonl

cargo fmt --all -- --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
```

`--json` puts the result on stdout. `--events` sends JSON Lines to stderr.
Numbered records are durable. Text deltas can be interrupted. A completed
run returns 0, a paused run or usage error 2, another command error 1,
and a cancelled task 130. Check `status` and `passed` before accepting a
change. A completed run can be `unverified`, `no_changes` or `uninspected`.

To reconnect a consumer, use `flash watch ID --after N --json --events`.
Set `N` to the last numbered event received. Flash replays later complete
records and follows the current writer until it exits. Transient text
deltas are not replayed. Ctrl+C in the watching terminal stops only the
observer.

Tests use loopback fixtures and need no model credentials. See the
[measurements](docs/measurements.md) for reproducible benchmarks and limits.

[Apache License 2.0](LICENSE)
