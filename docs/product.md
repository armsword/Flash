# What Flash should do

A developer should be able to hand off an unfinished checkout, keep working,
and later decide whether to take a change. The unit of work is a **proposal**
with a question, a patch and evidence. A chat transcript alone cannot answer
“which version passed?” or “will this overwrite my work?”

## The first five minutes

1. Open [Flash.app](desktop.md) on macOS or type `flash` in a
   [terminal](terminal.md). Sign in with ChatGPT or choose a provider.
   To try a repair offline, choose the desktop example or run `/demo`
   inside a Git checkout in the terminal.
2. Ask a question and follow up with a coding task in the same conversation.
   Watch tool results arrive. Keep editing your checkout as the agent works.
3. Review the proposed edits, check output and cost in model requests.
   Jump back to the failed attempt. Compare it with the successful one.
4. Accept the proposal in the same window. Keep unrelated changes and the
   Git index intact. Undo only what Flash applied. Refuse stale edits.
5. Interrupt a second run. Continue from the last recorded result or explore
   a different solution without destroying the first.

## Acceptance tests

| Situation | Observable outcome |
| --- | --- |
| The model says “done” before the test passes | Show the failure to the model. A green result requires a successful check on the final proposal. |
| No check was supplied | Show an explicit unverified result. Do not invent evidence. |
| The model asks to run an arbitrary command | Only a check selected by the operator can run. Read-only tasks cannot edit or execute. |
| The model writes, the check runs a formatter, the user types | Keep these three sets of changes separate. |
| The last model response is truncated | No partial tool call runs. |
| The process dies during a check | Show an uncertain outcome. Never silently rerun that command. |
| A changed file drifts before acceptance | Reject the proposal before writing the first file. Apply the same rule to undo. |
| The developer reviews yesterday's work offline | Show steps, patch and evidence with zero model requests. |
| A large tool result would dominate future prompts | Bound the next request. Retain local evidence and the original goal. |
| A script drives Flash | Provide structured output, cancellation, finite budgets and meaningful exit status. |

## What to borrow

[Apache Maka](https://github.com/apache/maka/blob/main/ARCHITECTURE.md)
treats uncertainty after a side effect as a first-class result. Keep that
discipline. [DeepSeek Harness](https://github.com/deepseek-ai/deepseek-harness/blob/master/docs/architecture.md)
separates transient generation from committed messages and their tool results.
Keep that distinction across retries and context limits.

Concentrate on repository work in the desktop and terminal interfaces. Leave plugin loading, messaging integrations, remote
administration and general desktop automation out of scope.

## What “100×” would have to mean

A fair comparison needs the same repository state, model, task, permissions,
check and failure injection. Count successful accepted patches, human actions,
input bytes, model requests, time to first useful result and recovery cost
separately. A quick startup cannot compensate for losing a file. Require
zero lost edits, zero false green checks and zero silent retries of uncertain
effects in the test suite before considering speed. Report the units, fixture
and comparison method with any number. There is no global quality multiplier.
