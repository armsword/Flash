# Flash on macOS

Flash 0.3.1 opens a native macOS window. The Rust app renders the interface
in the system WebKit view. The desktop and [terminal](terminal.md) use the
same project driver, model settings, task logs and patch checks. The desktop
does not need a local web server. The separate `flash web` command provides
read-only review in a browser.

## Start

Build from the checkout with Git and Rust 1.89 or later.

```sh
./scripts/install-macos.sh
open "$HOME/Applications/Flash.app"
```

The installer signs the local build with an ad hoc signature. It installs
into `~/Applications` and accepts an absolute destination directory.
Quit Flash before you install an update. The script checks the old bundle
identifier and refuses to replace an unrelated app.

To add the terminal command, run `cargo install --locked --path .`. Launch
`flash desktop` from a Git checkout or use `flash -C /path/to/repo desktop`.
Closing this window returns control to the shell. If you opened Flash in
Finder, the Dock icon can reopen the window. Press `⌘Q` to quit.

![First launch in a clean profile](images/desktop.png)

## Connect an OpenAI account

1. Install the [official Codex CLI](https://developers.openai.com/codex/cli/)
   if needed. Check `codex --version`. Flash looks in the user bin directories,
   Homebrew paths, standard app locations and absolute directories in `PATH`.
   Finder does not load your shell profile. If you keep Codex in a custom
   directory, try `flash desktop` from a terminal that can run `codex`.
2. Select **使用 ChatGPT 登录**. Use your default browser to authorize
   access. Flash does not ask for your password or an API key.
3. Return to Flash. Select a model from the account list. A valid existing
   Flash login goes straight to the list. Access depends on your account.
4. Press `⌘,` to change the model or select **退出 ChatGPT 登录**. To change
   accounts, sign out of Flash first. You can cancel while waiting for
   approval. A login attempt times out after five minutes.

Flash runs the [Codex App Server](https://developers.openai.com/codex/app-server/)
over standard input and output. Codex handles [authentication](https://developers.openai.com/codex/auth/)
and the browser callback. Flash gives the process a separate `CODEX_HOME`
under `openai/` in the Flash state directory. Codex keeps credentials in
a file in that private directory. Flash does not import an existing Codex
login or send the ChatGPT session as an API key to another service.

For API access, choose **API Key 或本地模型**. Select a provider, enter
the endpoint when applicable, then fetch the model list or enter a model ID.
The service must support Chat Completions. A keyless local service is
supported. Use JSON Schema mode if required by your server. Flash stores a
new API key in macOS Keychain unless you select **新密钥仅本次使用**.

## Reasoning effort

After ChatGPT sign-in, choose a model and then its reasoning effort.
If you already selected a model in 0.3.0, click **推理** beside the model
name in the composer or open **推理强度** with `⌘,`. Use the arrow keys and
`Enter` or click a level. The draft and conversation stay in place.

![A sample model with extra high selected and Ultra marked as a collaboration mode](images/reasoning.png)

Flash reads the supported levels and the default from
[the model catalog](https://developers.openai.com/codex/app-server/).
A model can offer **高** (`high`), **极高** (`xhigh`), **Max** or other levels.
**模型默认** omits the override. If a saved override is no longer available,
Flash stops before it sends the next prompt. Choose a supported level to continue.

Some clients offer [Ultra](https://learn.chatgpt.com/docs/agent-configuration/subagents).
This mode allows automatic delegation. The client chooses the underlying
reasoning effort. Flash stops a turn if it observes an external tool call.
For a single high-effort response, choose **Max** when available.

Desktop and terminal use the same saved option on the next launch.
New messages use the active choice. A resumed task keeps its recorded
model and effort. The API key and local server forms are unchanged.

## Work in a project

- Ask a question without a project to chat without file tools. Click
  **本机保存** before the first message to start a temporary chat.
- Press `⌘O` to choose a Git folder. Type `@`, filter the files, and press
  `Tab` to insert a path. Choose **只读** to ask about the code. Choose
  **编程** for a patch. Use the terminal icon to set a check for the next task.
- Expand a tool entry to read its output. Open **改动** to inspect the diff.
  **检查** lets you test the proposed revision before you accept it.
  **A check can run generated code with your OS permissions.** It runs in a
  temporary copy and can access the network and files outside that copy.
  Inspect the exact command before you approve it.
- Select **应用到项目** and confirm the files. If a target changed after
  review, Flash rejects the stale write. **撤销改动** also checks for conflicts.
- Press `Esc` to stop. Open the task again with `⌘K` to continue. A check
  whose result was lost requires explicit approval to run again.

To try the flow without a model, choose **先体验一次离线修复**. Flash creates
a separate temporary Rust project. You approve the displayed test command.
The actions are scripted. The check runs twice and the diff is real.

![Offline repair with the test history and a single-line change](images/desktop-review.png)

| Control | Action |
| --- | --- |
| `⌘/` | Show quick start and shortcuts |
| `⌘N` | Start a conversation |
| `⌘O` | Choose a Git project |
| `⌘K` | Search the current history |
| `⌘B` | Toggle the sidebar |
| `⌘,` | Open model and account settings |
| `Enter`, `Shift+Enter` | Send, insert a line break |
| `Esc` | Close a picker or dialog, or stop a running task |

The sun control selects light, dark or system appearance. Flash remembers
the setting and sidebar visibility on restart.

## Local data

The state directory defaults to `~/.local/state/flash`. An explicit
`FLASH_HOME` takes priority over `$XDG_STATE_HOME/flash`. Keep it outside
your projects. Both interfaces must use the same directory to share settings.

- `settings/model.json` holds the active model configuration.
  `settings/desktop.json` records recent projects and appearance.
- Normal desktop conversations are plain text logs in `chats/`. Temporary
  chat skips this log. The provider still receives your messages.
- Project tasks keep local journals, check results and source snapshots.
  Files, instructions and tool results can reach the selected model.
  Opening a saved task alone does not make a model request.
- With ChatGPT, Flash starts ephemeral model turns in a temporary directory
  and asks for read-only operation. For project work the model returns a
  structured decision. Flash executes its own snapshot tools. Only the user
  can authorize a check command or publish a patch.

## Verification

Run `cargo test --locked` on macOS with loopback sockets available.
The default tests use simulated services. To run additional checks, use

```sh
cargo test --locked --lib official_login_handshake -- --ignored
cargo test --locked --lib official_app_server_turn -- --ignored
cargo test --locked --bin flash desktop_previews -- --ignored
```

The first two checks need Codex CLI. They cover login start and cancellation
in an empty account directory and a turn against a local Responses fixture.
They do not authorize a real account. The last command writes isolated view
fixtures under `target/desktop-qa/`. The images here show the bundled interface
rendered from those fixtures. The macOS title bar controls are outside that view.
