# Measurements

## Flash 0.2.0 in a terminal

At `997e396` on Apple silicon, 59 library tests, 15 binary tests and 36
integration tests passed on Rust 1.89.0 and 1.94.1. The 1.94.1 release
build passed the same 110 tests. The eight pseudo-terminal tests ran five
more times in release mode. They start the real binary, decode the terminal
output, and check the resulting files. They cover first launch, secret
masking, session-only settings, interrupted writes and restores, an
unchecked edit and a failed check. HTTP fixtures use loopback.
Both Linux musl targets below cross-compiled with their tests on Rust
1.89.0. Execution of the 0.2.0 test suite was limited to macOS.

```sh
cargo test --locked --release
cargo test --locked --release --test cli terminal::
cargo test --locked --release --bin flash long_transcript -- --ignored --nocapture
```

Two opt-in checks also passed. A temporary macOS Keychain item survived a
save and reload. The test removed the item and found no key in the settings
file. The long transcript test averaged 0.063 ms per redraw over 16 edits
to the input after rendering 80 question and answer pairs. This measures a
warm 96 by 30 Ratatui test buffer. It excludes terminal I/O, model latency
and the initial layout.

### Installed binary with a local model

The installed file matched the release binary byte for byte. A fresh
interactive zsh launched `flash` and displayed the provider picker.
Three complete renders matched the [setup preview](images/setup.png)
at 96 by 30 cells in a true-color pseudo-terminal.

For the Rust fixture in [the earlier local repair](#a-real-local-repair),
we used the same 7B model, server build and sampling settings. We chose
JSON Schema in the wizard, limited generation to 1,024 tokens and sent
these two lines separately in the terminal.

```text
/check rustc --test src/lib.rs -o "$TMPDIR/test" && "$TMPDIR/test"
/fix Fix @src/lib.rs so double returns twice its input. Change just the expression on line 2. Keep the test intact. Give a short answer after the edit.
```

The initial test exited with 101. The model changed one line from `n + 2`
to `n * 2`. The same test then exited with 0. The run took 23.439 seconds,
one model request, 922 input tokens and 43 output tokens. The checkout
still contained `n + 2` at [review](images/review.png). After acceptance,
a separate invocation of `rustc --test` passed. Undo restored the original
source. We supplied the filename, line, intent and visible test. This is
one guided example, with no hidden cases or general performance claim.

With a reasoning budget of 256 the same model recalled a Chinese project
name in a second chat turn. Other trials included repeated file reads and
an answer without the requested edit. The local results do not measure
cloud providers or establish a speed or quality ratio against other agents.

## Earlier runtime checks

The runtime and tests at `857a611` passed the following checks. All 48
library tests and 27 CLI integration tests ran on each target. The CLI
tests include real subprocesses, loopback HTTP, interruption and recovery,
Git index comparisons, and verification against a newly captured checkout.

| Flash target | Build compiler | Execution | Unit | CLI |
| --- | --- | --- | ---: | ---: |
| `aarch64-apple-darwin` | Rust 1.94.1 | macOS 14.5, debug and release | 48/48 | 27/27 |
| `aarch64-apple-darwin` | Rust 1.89.0 | macOS 14.5, debug | 48/48 | 27/27 |
| `aarch64-unknown-linux-musl` | Rust 1.89.0 | Alpine Linux ARM64 VM, release | 48/48 | 27/27 |
| `x86_64-unknown-linux-musl` | Rust 1.89.0 | QEMU 10.0 user mode inside that VM, release | 48/48 | 27/27 |

The Linux guest used kernel 6.12.115, with loopback only and no shared
host directory. The x86_64 run emulated the test programs and the Flash
executable. The guest's shell, Git 2.49.1 and Rust 1.87 compiler for the
small demo all ran on ARM64. Physical x86_64 hardware remains untested.

To run the suite on a local target with the locked dependencies cached,
allow loopback connections and run the following commands.

```sh
cargo test --locked --offline --all-targets
cargo test --locked --offline --release --lib --test cli
```

Flash also checked its own source at `991921b` using `--check-first`.
The command required a fresh copy without `.git`, `target` or
`agent_memory`. It used a temporary Cargo cache and ran all targets
offline. The result was `no_changes`, with 75 passing tests, zero model
requests and the same tree ID before and after the run.

A separate clean clone of the remote branch at `857a611` passed
`cargo install --locked --offline --path .` with an isolated install
root. The installed CLI reproduced the failing check at step 7, the
edit at step 11 and the passing check at step 14. Reconnecting with
`watch --after 11` emitted every remaining committed event in order.
The checkout stayed clean.

## Process startup

On one Apple Silicon Mac, both programs were native arm64 executables.
Flash was built in release mode with Rust 1.94.1.
The installed Maka CLI reported 0.3.0. The benchmark used a temporary home
and repository. It alternated launch order, discarded five warm-ups and
sampled 51 launches per command. Times include process creation and exit.

| Measurement | Flash `857a611` | Maka | Flash `f614010` | Maka in earlier run |
| --- | ---: | ---: | ---: | ---: |
| Main executable, bytes | 4,676,176 | 259,252,000 | 4,626,256 | 259,252,000 |
| `--version` median / p95, ms | 2.234 / 3.009 | 11.516 / 11.828 | 2.120 / 2.497 | 10.827 / 11.213 |
| `run --help` median / p95, ms | 2.209 / 2.468 | 11.277 / 11.869 | 2.195 / 2.360 | 10.947 / 11.361 |

The binaries bundle different capabilities. These numbers cannot establish
relative agent quality, prompt latency or task success. No existing Maka
host or user sessions were used. A task comparison requires the same
model, access policy, workspace and acceptance test in both products.

Reproduce with a release binary. Omit the last argument to measure Flash alone.

```sh
cargo build --locked --release
cargo run --locked --example measure -- ./target/release/flash "$(command -v maka)"
```

With a single offline demo run, replay at `cdd2c2e` took 17.687 ms median
for `show --json` and 17.274 ms for `diff`. After
skipping Git startup for known checkouts, the same benchmark at `f614010`
measured 2.671 ms and 2.607 ms respectively. At `857a611` those times were
3.028 ms and 2.932 ms. Both commands made zero model requests.

## One complete headless turn

The [turn fixture](../examples/turn.rs) sends the same task to each binary.
It uses one Git checkout with a single Rust file, an isolated home, separate
state and the same streaming Chat Completions fixture on loopback. Both
programs must return exactly `OK` and a newline. No model inference or tool
use is involved. Initialization of the temporary Maka root is outside the
timer. No host is started in advance. The CLI handles its normal lifecycle.

Each Flash build and Maka 0.3.0 ran in alternating order on
the same Apple Silicon Mac. After two warm-ups per binary, the medians
over eleven runs per binary were as follows.

| From process launch | Flash `857a611` | Maka | Flash `f614010` | Maka in earlier run |
| --- | ---: | ---: | ---: | ---: |
| Until the fixture received the task, ms | 28.093 | 294.866 | 23.273 | 285.993 |
| Until the process exited, ms | 33.346 | 302.745 | 28.871 | 293.514 |
| Task request body including tool definitions, bytes | 3,551 | 16,116 | 3,551 | 16,116 |

This measures the overhead of starting a new headless task in a tiny
repository. An attached host, larger checkout or real inference can change
the result substantially. Body bytes are not token counts.

```sh
cargo build --release --locked
cargo run --locked --example turn -- ./target/release/flash "$(command -v maka)"
```

## Reading and changing a file

Run the same [turn fixture](../examples/turn.rs) with `--edit`. It supplies
three streaming responses per task. The first asks for `lib.rs`. The second
requires the real source in the tool result and asks to change `42` to
`43`. The third returns `OK`. Flash uses `read` and `edit`. Maka 0.3.0
uses its Code Mode `Read` and `Edit` tools. The timer includes a separate
`flash apply` process so both tools must deliver the same working file.
The fixture checks the exact file contents and restores the input outside
the timer. A failed check stops the benchmark.

These are medians for two Flash builds and Maka 0.3.0 on the same Mac,
with two warm-ups and eleven measured tasks each, alternating order.

| Measurement | Flash `857a611` | Maka | Flash `f614010` | Maka in earlier run |
| --- | ---: | ---: | ---: | ---: |
| Launch to first request, ms | 28.006 | 294.008 | 24.105 | 286.298 |
| Launch to completed edit, ms | 58.511 | 376.486 | 50.946 | 360.062 |
| Combined body bytes of the three task requests | 11,500 | 50,009 | 11,500 | 50,009 |

Both programs actually read and edit the file. The decisions are scripted.
This measures tool and process overhead on one small input. It excludes
model inference, compilation, project tests and human review.

```sh
cargo build --release --locked
cargo run --locked --example turn -- ./target/release/flash "$(command -v maka)" --edit
```

## A real local repair

Run at `41a5433` with an existing DeepSeek-R1 7B model, llama.cpp b13792,
four CPU threads, 8192 context, temperature 0.1, seed 42 and constrained
JSON. The local service had reasoning disabled. The fixture contained a
single `src/lib.rs` with a `double(n: u32)` function returning `n + 2` and a
test asserting `double(3) == 6`.

```sh
flash run --structured --model local-r1 --base-url http://127.0.0.1:48731/v1 \
  --stop-on-pass --max-requests 7 \
  --check 'rustc --test src/lib.rs -o "$TMPDIR/test" && "$TMPDIR/test"' \
  'Fix the double function in src/lib.rs so it returns twice the input. Read the file and edit just the expression. Leave the test intact.'
```

The first check failed with 5 instead of 6. Flash returned the failure.
The model changed only `n + 2` to `n * 2`. The next check passed. The run
recorded 23.913 seconds, four model requests, three model tool calls,
two automatic checks, 2,675 input tokens and 139 output tokens. A previous
attempt without `--stop-on-pass` produced the right edit, then ran out of
requests. Verifying that historical revision took zero additional requests.
The same model supplied no native calls in the initial read-only trial.

This single example is a smoke test. The model saw the test. No independent
hidden suite or distribution of pass rates was measured.

## Repair trials with independent checks

The [Rust trial runner](../examples/trials.rs) creates three small Git
repositories. The model can change only `src/lib.rs`. Each case has one
visible assertion. Flash stops at the first passing edited batch. The runner
verifies the original failing revision separately. It then runs the visible
assertion and additional cases against the proposed revision via `verify`.
The extra assertions are absent from the model's snapshot and messages.
They are published here, so these are repeatable development tests, not a
blind benchmark. An accepted trial also has to apply and undo successfully.

The runner executes model-generated Rust with your OS privileges. Use an
isolated machine and a fresh results path outside your checkout. The program
exits with an error if any task fails. It keeps the evidence for inspection.

```sh
cargo build --locked --release
export FLASH_BASE_URL=http://127.0.0.1:48731/v1
export FLASH_MODEL=local-r1 FLASH_STRUCTURED=true FLASH_MAX_OUTPUT_TOKENS=512
out="$(mktemp -d)/trials"
cargo run --locked --example trials -- ./target/release/flash "$out"
FLASH_HOME="$out/state" ./target/release/flash -C "$out/stock" runs
```

The trial at `706e284` used the same 7B model and server build as above,
with `--reasoning off --reasoning-budget 0`, up to seven requests per task
and a 512-token limit per response. The server used four CPU threads and
one slot. Model decisions are sensitive to sampler settings, prompt caching
and server versions.

| Task | Additional cases | First run |
| --- | --- | --- |
| Remaining stock | Ordinary subtraction and integer extremes | Paused, 4 requests |
| First Unicode scalar | Empty input, Chinese and emoji | Paused, 3 requests |
| Page count | Empty, exact division and overflow | Paused, 3 requests |

All three runs at `706e284` stopped after unsupported completion claims.
None produced an acceptable patch. With no output cap in an earlier
exploratory run, one generation on the stock task exceeded 300 seconds.
That experiment was stopped and is excluded from the table.

To include the initial failing output in the first model request, use a
fresh directory and pass `--check-first` to the trial runner.

```sh
cargo run --locked --example trials -- ./target/release/flash "$(mktemp -d)/trials" --check-first
```

Each cell below gives the outcome and number of model requests. A pass
includes the additional assertions, application and undo. An overflow
means the visible check passed but the independent check failed.

| Flash | Reasoning budget | Initial failure sent | Stock | Unicode | Pages | Accepted |
| --- | ---: | --- | --- | --- | --- | ---: |
| `706e284` | 0 | No | Paused (4) | Paused (3) | Paused (3) | 0/3 |
| `760f699` | 0 | No | Passed (2) | Paused (4) | Paused (4) | 1/3 |
| `760f699` | 256 | No | Passed (3) | Passed (4) | Overflow (2) | 2/3 |
| `0ff0900` | 256 | Yes | Passed (5) | Paused (7) | Overflow (2) | 1/3 |

With `--structured --stop-on-pass`, the later harness requires an action
or an explicit blocker. It preserves argument order and returns current
text after a stale edit. The last two rows used `--reasoning on
--reasoning-budget 256` on the server. Both generated an addition that
overflowed on `usize::MAX`. The independent check caught both patches
before publication with zero additional model requests.

These are individual runs on three tasks. Settings and code changed
between runs. No row estimates a general success rate. Prechecking can
save all requests when a test is already green. In these trials the
extra failure output did not improve acceptance.

### Recovery after the overflow

The failing verification from the third row became the parent of two
`fork` runs. Both inherited the stricter check, including the extra cases.
With a general hint about a standard integer method, the model tried the
same ineffective edit three times. Flash paused after four requests.
A second fork explicitly named `usize::div_ceil`. It needed five requests
to produce `items.div_ceil(size)` and pass all four assertions. A new
`verify` run repeated the check offline. Applying and undoing that result
restored the original source byte for byte. These guided attempts do not
count towards the table.

### Guidance on a paused run

We copied the paused Unicode run from the last row and used
`resume --extra-requests 3 --note`. The note explained that `Iterator::next`
already handles empty input and asked to remove the extra branch. The next
request produced a passing edit. The independent cases passed and undo
restored the source. The expression still had a redundant
`.and_then(|c| Some(c))`. The test covered behavior only.

## A historical Flash defect

At `5efc3ec` the edit tool could shrink a file larger than 1 MiB below
the limit. The tool should reject the original file before loading its
contents. The regression test from `15cb2c5` failed on the original
source. We kept that test and its fix outside the model's snapshot.

We used the local 7B model above with a reasoning budget of 256. All runs
started from the same 42-file tree. They could edit only `src/tools/mod.rs`.
The visible check ran `rustfmt` to detect syntax and formatting problems.
We required separate behavioral verification before applying any patch.

| Flash | Selected lines | Requests | Observation |
| --- | --- | ---: | --- |
| `f614010` | None | 5 | The first read stopped at line 200. The edit arm starts at 270. Repeated replacements failed to match. |
| `a17fd4e` | 267–322 | 1 | Model reported a size blocker. A follow-up request with guidance was truncated. |
| `a17fd4e` | 267–322 | 4 | With a revised task and larger output budget, the target occurred twice. |
| `99371f9` | 267–322 | 3 | Both locations were shown. The model repeated an ambiguous edit. Three guided requests also failed. |
| `99371f9` | 270–276 | 7 | Explicit indentation guidance still produced no matching edit. |
| `857a611` | 267–322 | 6 | A numbered line edit produced invalid Rust. The check failed and recovery stalled. |
| `857a611` | 273 | 1 | A directed insertion produced a replacement with an extra newline. Flash rejected it. |
| `857a611` | 273–315 | 1 | Given the reference and destination lines, the model edited another line. The check failed. |

No model-generated proposal passed this exercise. The first two runs
used a 512-token output cap. Later runs used 1,024. The final two
one-request trials were explicitly guided. The other runs allowed seven
requests each. Settings, code, prompts and cache state varied. This
exercise exposed failure modes and does not isolate the effect of each
change.

To try the revised task from a checkout with the project history and a
configured local model, run the following in a disposable environment.

```sh
cargo build --locked --release
repo="$(mktemp -d)"
git archive 5efc3ec | tar -x -C "$repo"
git -C "$repo" init -q
git -C "$repo" add .
./target/release/flash -C "$repo" run --structured --stop-on-pass \
  --max-requests 7 --max-output-tokens 1024 \
  --allow-write src/tools/mod.rs --focus src/tools/mod.rs:267-322 \
  --check 'rustfmt --edition 2024 --check src/tools/mod.rs' \
  'Fix a bug in the implementation of Tool::Edit in src/tools/mod.rs. It currently checks the resulting size only. Make it check the input size too, before loading the contents, using the same limit and error as Tool::Delete. Exactly 1 MiB must still be accepted. Use edit with the shortest unique old text. Change only the Edit arm.'
```

### Fixed-action control

A separate loopback fixture supplied the known fix as one `edit_line`
action before line 273, with lines 270–276 selected. The result passed
formatting. An offline `verify` child applied only the test hunk from
`15cb2c5` to a disposable copy and added checks at 1 MiB minus one byte,
exactly 1 MiB and 1 MiB plus one byte. All 43 library tests, 20 CLI tests
and the added boundary test passed. The candidate and verification had
identical tree IDs. After applying the child, the production code matched
`15cb2c5` byte for byte. Undo restored the original source and left the
Git index unchanged. The fixture supplied the answer, so this tests the
runtime only.

## A checkout with 2,000 files

The [checkout fixture](../examples/checkout.rs) creates 20 directories
with 100 unique Rust files each. It measures the whole command, including
Git discovery, capture, logging, writing a disposable copy, running `true`
and cleanup. `--check-first` skips the model. Each pair starts with an
empty Flash state directory and then reuses it. The OS file cache stays
warm. The fixture alternates the binaries and requires identical tree IDs
across all twelve invocations.

Release builds with Rust 1.94.1 on the same Apple Silicon Mac gave these
medians over three pairs per binary.

| Flash | Empty state, ms | Reused state, ms |
| --- | ---: | ---: |
| `6b1f703` | 10,599 | 769 |
| `61c7fde` | 541 | 416 |

The second version batches directory synchronization and uses at most
four filesystem workers. These numbers cover a synthetic checkout and
an empty check. They compare two versions of Flash.

```sh
cargo build --release --locked
cargo run --locked --example checkout -- ./target/release/flash
```

Pass a second release binary to compare revisions.
