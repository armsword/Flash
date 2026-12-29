# Flash design

[Product contract](product.md) · macOS and Linux · Rust 2024 · Git

One binary owns execution. A run has one writer. Readers can always inspect
the last committed step. Neither a daemon nor a running model is required
to understand a past decision.

```
checkout ── capture ──► base ──────────────► review ── explicit apply ──► checkout
                         │                    ▲                              │
                         └─► proposal ────────┤                           undo
                              ▲    │          │
                      model + tools│          │
                                   └─► disposable copy ── check result
```

## 1. A version for every edit

Ask Git for tracked and unignored files. Read current bytes, including dirty
files, through a rooted directory handle. Skip links, special files and
sensitive names. Fail on resource limits instead of testing a silently
truncated checkout. Store regular files by digest in private user state,
outside the repository. A tree maps relative paths to immutable content
and mode. Forks share the base and unchanged objects. Never run checkout
hooks or modify the user's index.

Model edits replace a unique text span in a file it has read, or create a
new path. There is no model shell. A check materializes a fresh tree and
runs the operator's exact command with bounded output, a deadline and a
reduced environment. Check writes are discarded. The command can execute
model-authored code with the operator's OS privileges. A temporary directory
is not a security sandbox. Use a disposable machine for untrusted code.

The check receipt names the proposal tree. Edits invalidate old evidence.
When a model stops early, run the missing check. Return failures for repair.
No check means unverified. Never convert exhaustion, cancellation, unknown
outcomes or failed checks into a pass.

## 2. Recovery is a property of the loop

Persist an ordered log per run. Verify the record sequence and integrity.
Sync a complete record before notifying observers. Ignore a torn final line
on read and repair it under the writer lock. Refuse damaged complete records.

| Last durable fact | Continue with |
| --- | --- |
| Goal and base | First model request |
| Complete assistant response | First outstanding tool result, in order |
| Tool result with a new tree | Next tool or model request using that tree |
| Check started without a receipt | Stop. Require an explicit retry decision. |
| Interrupted generation | Retry from the last committed turn. Discard incomplete calls. |
| Final answer | Review or fork. Keep the original run immutable during a fork. |

Derive model context from the log. Preserve the task, instructions and
recent complete assistant/tool groups together. Bound older evidence.
Stream progress separately. Count model requests and reported tokens.
Freeze the model and endpoint across a resume. Resolve credentials only
at execution time. A retry may cost another model request.

### Choosing the next run

The **base** is the input to publication and undo. The **start** is the
first version available to this run. A fork can have a different start
and still produce a complete patch against the original base.

| Operation | Base | Files used next | Model context |
| --- | --- | --- | --- |
| `run` or `ask` | Captured working files | Base | New goal and optional selected source |
| `resume` | Same base | Last durable revision | Same run, plus optional guidance |
| `fork` | Parent base | Selected parent revision | New goal, no prior conversation or selected source |
| `verify` | Parent base | Selected parent revision | No model |
| `verify --current` | Fresh capture | Fresh capture plus the selected patch | No model |

An operator-selected range counts as a read. It comes from the same
immutable base as all other inputs. Drop the excerpt from the next prompt
when the file changes. The original write policy still applies.

A verification creates its own receipt. Rechecking a snapshot leaves the
original result intact, even if another command fails. A fresh capture uses
the same filters. Every path in the patch must still match both on disk and
in the new base. This also catches files that Git has started ignoring.
Later work outside the patch is part of the new base and survives undo.
Comparing runs requires the same base. Comparing verdicts also requires
checking whether the two commands match.

## 3. Acceptance is a separate operation

Compute a patch from the base and the selected tree. Check all touched
paths against the expected input before writing. Serialize publications
per repository. Record intent before the first write. Use atomic file
replacement. A multi-file publication is not one filesystem transaction.
If interrupted, reconcile files against both known versions. Stop on any
third version. Undo uses the same checks with the direction reversed.
Do not accept a second writer's changes as part of a proposal.

## 4. Three views, one history

The [interactive terminal](terminal.md) and the CLI call the same project
and run APIs. Only the terminal keeps an editor, a bounded conversation
and a pending proposal across turns. Explicit CLI commands provide human
progress on stderr and a machine-readable mode. The local web view is read-only.
Bind to loopback. Show the same status, timeline, patch and test evidence
as the CLI. Treat everything in the log as text. Keep credentials, raw
provider reasoning and browser actions out of the review API.

## Verification plan

Build from the boundaries inward. Test storage corruption and confinement,
drift and interrupted writes, stream framing and retry rules, check failure
and repair, budget stops, CLI behavior and visual review. Use a deterministic
offline exercise through the same runtime. Test the HTTP model boundary
against a loopback fixture. Measure real model behavior separately.
