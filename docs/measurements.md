# Measurements

## Process startup

On one Apple Silicon Mac, both programs were native arm64 executables.
Flash was built at `cdd2c2e` with Rust 1.94.1 and `cargo build --locked --release`.
The installed Maka CLI reported 0.3.0. The benchmark used a temporary home
and repository. It alternated launch order, discarded five warm-ups and
sampled 51 launches per command. Times include process creation and exit.

| Measurement | Flash | Maka |
| --- | ---: | ---: |
| Main executable, bytes | 4,343,632 | 259,252,000 |
| `--version` median / p95, ms | 2.273 / 2.691 | 11.689 / 12.476 |
| `run --help` median / p95, ms | 2.343 / 2.655 | 11.792 / 12.647 |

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
skipping Git startup for known checkouts, the same benchmark measured
2.724 ms and 2.695 ms respectively. Both made zero model requests.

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
