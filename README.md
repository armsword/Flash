# Flash

A Rust coding agent that leaves your checkout alone until you accept a patch.

Flash starts with your working files, including edits you have not committed.
It saves a revision for each change. A check belongs to the exact revision it
tested. Keep coding while the agent works, inspect an earlier attempt, then
apply or undo the change from the terminal.

[中文指南](README.zh-CN.md) · [Product decisions](docs/product.md) · [Design](docs/design.md) · [Measurements](docs/measurements.md)

## Try a repair without an API key

Use Rust 1.89 or later and Git on macOS or Linux. Run these commands in this
checkout. Cargo needs the locked dependencies on the first build.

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

Install the command with `cargo install --locked --path .`. Run it in a Git
checkout or supply `-C /path/to/repo`.

## Use a model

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
