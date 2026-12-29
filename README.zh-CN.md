# Flash

[English](README.md) · [桌面版](docs/desktop.md) · [终端版](docs/terminal.md) · [产品目标](docs/product.md) · [运行时](docs/design.md) · [实测](docs/measurements.md)

Flash 是用 Rust 编写的编程助手。你可以直接提问，也可以打开 Git 项目，让它读代码、改文件、跑测试。Flash 在快照里工作。**你审阅并确认后，Flash 才把补丁写入项目。**

![Flash 首屏提供 ChatGPT 登录、API Key、本地模型和离线示例。](docs/images/desktop.png)

## macOS 桌面版

在 Flash 源码目录运行下列命令。构建需要 Git 和 Rust 1.89 或更高版本。

```sh
./scripts/install-macos.sh
open "$HOME/Applications/Flash.app"
```

1. 点 **使用 ChatGPT 登录**。在系统浏览器中完成 OpenAI 授权，再回到 Flash 选择模型。此方式需要[官方 Codex CLI](https://developers.openai.com/codex/cli/)，无需手填 API Key。也可以选 **API Key 或本地模型**。
2. 直接输入问题。按 `⌘O` 打开 Git 项目。输入 `@` 引用文件，用 `Tab` 选中。按 `Enter` 发送，按 `Shift+Enter` 换行。
3. 展开工具记录查看执行结果。点 **改动** 审阅补丁。点 **检查** 确认测试命令。点 **应用到项目** 后核对文件并确认写入。你可以撤销这次写入。
4. 按 `⌘K` 搜索历史，按 `⌘,` 换模型或退出登录，按 `⌘/` 查看快捷键。

**调整推理强度。** 登录 ChatGPT 后，点输入框下方模型名旁的 **推理**，或按 `⌘,` 选 **推理强度**。Flash 只列出该模型支持的选项，例如高、极高、Max。选 **模型默认** 可跟随服务设置。选定等级后，从下一条消息生效。已有登录可直接使用。

[查看推理强度选择界面](docs/images/reasoning.png)。部分模型还提供 [Ultra 协作模式](https://learn.chatgpt.com/docs/agent-configuration/subagents)。官方客户端可以自动委派子任务。Flash 遇到外部工具调用会停止该轮请求。

想先看效果，点 **先体验一次离线修复**。Flash 会在临时目录里按固定步骤修复一个分页错误，实际运行 Rust 测试。示例不会读取你的项目。

![离线示例展示首次检查失败、修改一行、再次检查通过。](docs/images/desktop-review.png)

桌面版和交互式终端共用模型设置与项目记录。浏览器登录由[官方 Codex App Server](https://developers.openai.com/codex/app-server/)处理。它将登录凭据保存在 Flash 状态目录下独立的 `openai/` 目录中。Flash 不读取你原有的 Codex 登录文件。普通对话默认在本机以明文保存。发送第一条消息前，点 **本机保存** 可切换到 **临时对话**。项目任务始终记录在本机。

## 终端版与命令行

在 macOS 或 Linux 上安装终端命令。需要 Git 和 Rust 1.89 或更高版本。

```sh
cargo install --locked --path .
flash
```

在 macOS 上，`flash desktop` 会在当前 Git 项目打开桌面窗口。运行 `flash -C /path/to/repo desktop` 可指定项目。直接输入 `flash` 进入[交互式终端](docs/images/flash.png)。

1. 在[首启向导](docs/images/setup.png)里选择 DeepSeek、OpenAI、本地模型或自定义服务。选择 OpenAI 后，可以用 ChatGPT 登录并选择模型。如果模型提供推理强度选项，用方向键选择，按 Enter 保存。
2. 使用 API 时，按提示输入 API Key 和模型 ID。可以按 `Ctrl+L` 获取模型列表，输入或粘贴名称筛选。也可以手填 ID。自定义服务需要兼容 Chat Completions。地址通常填到 `/v1`。
3. 选择“保存并开始”。首次发送消息时才会请求模型生成回答。按 `/` 查看命令。输入 `/模型` 可以筛选相关命令。

在 Git 项目内启动即可编程。也可以运行 `flash -C /path/to/repo`。在其他目录启动时，Flash 只进行自由对话。输入 `/open 项目路径` 可打开已有的 Git 项目。

**手动输入的 API Key 保存在本机。** macOS 默认使用钥匙串。Linux 将手动输入的密钥以明文保存在权限为 `0600` 的文件。选择“仅本次使用”可保留原设置。向导也可以使用服务对应的环境变量。输入 `/model` 重新配置，或在终端运行 `flash setup`。

## 让它做一次改动

在这个仓库里试试下面两条消息。第二条会接着第一条的回答继续工作。

> 读一下 @src/cli/tui/editor.rs，解释光标如何跳过一个完整的 emoji。
>
> 帮我补一个测试，验证退格能一次删除整个家庭 emoji，并保留前面的汉字。

用 `Ctrl+G` 查看[补丁预览](docs/images/review.png)。按 `Esc` 可以退回对话继续改。按 `A` 再按 `Y` 才会写入文件。要撤销，输入 `/undo` 并确认。工作区中的同一文件如果发生冲突，Flash 会停止写入。

| 想做的事 | 在对话中操作 |
| --- | --- |
| 只看代码 | `Shift+Tab` 切换只读和编程模式 |
| 引用文件 | 输入 `@`，选择文件后按 `Tab`。可指定 `@src/main.rs:1-8` |
| 设置检查 | `/check cargo test --locked`，核对命令后按 `Y`。用 `/check off` 关闭 |
| 从失败的测试开始修复 | `/fix 描述问题`。先跑检查，已通过就停止。修改后再检查 |
| 查看工具输出或复验 | `Ctrl+O` 查看执行记录。`/verify` 复验补丁 |
| 换行或回看 | `Ctrl+J` 换行。`Shift+↑↓` 逐行滚动。`PgUp` 和 `PgDn` 翻页 |
| 中断或继续 | `Esc` 中断生成。`Ctrl+R` 查找本地任务。`/resume` 继续未完成的任务 |
| 新对话或退出 | `/new` 开始新对话。输入框为空时按 `Ctrl+D` 退出 |

**检查命令拥有你的系统权限。** 它在临时副本里运行，可能执行模型生成的代码。只在信任项目和命令时批准。未指定检查命令时，Flash 会标出未验证的补丁。

## 离线体验

没有 API Key 时，可以在首启向导的选择页按 `Esc`，在 Git 项目里输入 `/demo`。它使用固定脚本修复分页错误，实际运行 Rust 测试。也可以在 Flash 源码目录中运行以下命令。

```sh
cargo run --locked -- demo
cargo run --locked -- diff
cargo run --locked -- web
```

打开终端打印的本机地址。按右侧的版本号查看修复过程。

| 步骤 | 可核对的证据 |
| --- | --- |
| #7 | 21 个条目，每页 10 个。原实现只返回 2 页，测试要求 3 页。 |
| #11 | 补丁只改一行。此时新版本还没有检查结果。 |
| #14 | 整页和尾页两项测试均通过。 |

```diff
-    items / page_size
+    items.div_ceil(page_size)
```

演示用固定脚本提供决策。实际运行的工具、文件存储、检查和回放逻辑与模型任务相同。构建后可离线运行，无需 API 密钥。演示补丁不能应用到你的仓库。

## 在脚本中使用

`flash ask` 和 `flash run` 单独读取命令行参数和环境变量。它们不会调用交互向导或读取向导保存的密钥。

设置支持 Chat Completions 和工具调用的模型。以下示例假设你已在环境中设置 `DEEPSEEK_API_KEY`。将模型 ID 换成你的服务支持的值。

```sh
export FLASH_BASE_URL=https://api.deepseek.com
export FLASH_MODEL='your-model-id'

flash ask '分页逻辑在哪里？给出文件和行号。'
flash run --allow-write src --exclude private \
  --check 'cargo test --locked' \
  '修复分页遗漏尾页的问题，在 src 下添加回归测试。'
```

`ask` 只能查阅快照和记录计划。`run` 可以提出文件改动。内置工具有文件列表、字面量搜索、读取、计划、差异、编辑、新建、删除和检查。模型必须先读取现有文件才能编辑。每次替换必须精确匹配一处原文。Flash 不加载插件，也不向模型开放任意 shell 命令。

如果你已定位问题，可以用 `--focus` 把相关源码随首次请求发给模型。下面的命令会附上第 307 到 360 行。

```sh
flash ask --focus src/tools/mod.rs:307-360 '编辑和删除文件时，大小限制有何区别？'
```

`ask` 和 `run` 都支持一个区间。行号从 1 开始，包含两端。单行可以写成 `文件:行号`。最多 200 行、8 KiB，计入上下文预算。Flash 从起始快照读取所选内容。该文件随即满足编辑前的读取要求。文件发生变化后，Flash 会移除原片段。`fork` 不继承选择。`--focus` 不限制模型后续可以读取的文件。请用 `--exclude` 排除不应提供的内容，用 `--allow-write` 限制修改范围。

在可写选区中，模型可以用 `edit_line` 在指定行之前或之后插入一行，也可以替换该行。Flash 沿用目标行的缩进和换行格式，并检查整个原片段是否仍然唯一。文件发生变化后，按行编辑失效。模型需要读取最新内容，再用 `edit` 精确替换。

**检查命令拥有当前用户的系统权限。** 你指定的命令可能执行模型写入的代码。Flash 在临时目录中运行 `/bin/sh -c`，提供临时 HOME 和精简的环境变量。检查产生的临时文件会丢弃。检查进程仍能访问网络和外部绝对路径。请在隔离机器中检查不受信任的代码。也可以先省略 `--check`，看过补丁再用 `verify` 验证。

### 连接本地模型

本地服务如果支持 JSON Schema，可以使用 `--structured`。每轮只返回一个操作。下面的例子假设服务已启动，模型别名为 `local`。

```sh
flash ask --structured --base-url http://127.0.0.1:8080/v1 \
  --model local '读取 src/lib.rs，说明公开接口的用途。'
```

| 设置 | 作用 |
| --- | --- |
| `--model` 或 `FLASH_MODEL` | 指定模型 ID。 |
| `--base-url` 或 `FLASH_BASE_URL` | Flash 在地址后加 `/chat/completions`。仅回环地址允许明文 HTTP。禁用重定向。 |
| `OPENAI_API_KEY`、`DEEPSEEK_API_KEY` | 只发送到对应厂商的 API 源。默认使用 `https://api.openai.com/v1`。只设置 DeepSeek 厂商密钥时，默认使用 `https://api.deepseek.com`。 |
| `FLASH_API_KEY` | 优先使用这个密钥访问选定的端点。本地无认证服务应取消该变量。 |
| `FLASH_STRUCTURED=true` | 等同于 `--structured`。 |

## 查证、应用与撤销

`flash runs` 列出当前仓库的任务。`flash show` 和 `flash diff` 默认选取最近更新的任务。脚本应固定任务 ID。以下 `ID` 可使用至少四位的唯一前缀。`N` 是 `show` 中的事件编号。

| 目的 | 命令 |
| --- | --- |
| 在另一个终端跟随任务，跳过前 N 条事件 | `flash watch ID --after N` |
| 查看调用记录和检查输出 | `flash show ID` |
| 导出补丁 | `flash diff ID > proposal.patch` |
| 查看第 N 步后的补丁 | `flash diff ID --at N` |
| 只比较第 N 步到第 M 步之间的修改 | `flash diff ID --from N --at M` |
| 在本机网页查看版本、检查和补丁 | `flash web` |
| 独立检查历史版本 | `flash verify ID --at N --check 'cargo test --locked'` |
| 把补丁和你后来的改动放在一起检查 | `flash verify ID --current` |
| 比较相同基线上的两份方案 | `flash compare LEFT_ID RIGHT_ID` |
| 从该版本另试一种修法 | `flash fork ID --at N '保留公开接口并简化实现'` |
| 继续暂停的任务并增加五次请求 | `flash resume ID --extra-requests 5` |
| 继续原任务并补充指导 | `flash resume ID --note '只修复解析器，保留原有接口'` |
| 预览应用或撤销时的路径与冲突 | `flash apply ID --dry-run` 或 `flash undo ID --dry-run` |
| 把完成的方案写入工作区 | `flash apply ID` |
| 撤销该次写入 | `flash undo ID` |

`verify` 不请求模型。它产生一个独立的子任务。已有检查命令时可以省略 `--check`。要接受某个历史版本，请对验证通过的**子任务 ID** 执行 `apply`。`fork` 从选定版本开始，保留原始基线和路径限制，使用新目标重新构造模型上下文。

如果你在任务运行期间修改了其他文件，用 `verify ID --current` 检查两份改动能否一起工作。Flash 按原来的排除规则重新创建工作区快照，然后在副本上叠加补丁。如果你也改了补丁涉及的文件，Flash 会报告冲突并停止。可以同时指定 `--at N`。新任务的补丁和撤销操作都只涉及原方案的改动。检查结果对应这次捕获的版本。工作区再次变化后，可以重新复验。

`fork` 默认沿用原模型。可以显式切换模型，例如 `flash fork ID --base-url http://127.0.0.1:8080/v1 --model local --structured '简化修复'`。用 `--structured=false` 切回原生工具调用。新服务会接收新任务，还可能收到文件内容、仓库指导和检查命令。旧对话和原服务的续接数据留在原任务。切换端点前请核对 `FLASH_API_KEY`。`resume` 始终使用原模型配置。

`compare` 显示两方的检查结果、请求次数和从左到右的补丁。它会提示检查命令不同或缺失的情况。要按同一标准验收，请分别执行相同命令的 `verify`，再比较两个子任务 ID。比较只读取已保存的版本，不请求模型。

`resume --note` 可以给暂停的任务补充指导。用 `--note -` 从标准输入读取，最多 4096 字节。最新指导会随上下文保留，旧指导留在本地历史中。指导不能改变工具权限或检查命令。若请求预算已耗尽，需同时增加 `--extra-requests`。有待处理的工具调用或检查时，请先处理原操作，或用 `fork` 另试。

网页会从最近 60 个任务中，列出直接验证当前任务同一份快照的子任务。如果其中有失败，网页会隐藏应用提示。每条检查结果只对应自己的检查命令。原任务保留原有状态。

`--dry-run` 不修改工作文件、暂存区或任务日志。脚本可加 `--json` 查看 `ready` 和 `files`。如有冲突，命令列出冲突路径并返回 2。预检只反映当时的状态。正式操作会重新检查。

没有配置检查的已完成方案会标记为 `unverified`。你仍可手动应用。写入前，Flash 会检查所有涉及的路径。如果文件已有其他改动，它会拒绝写入。撤销时也会检查。两种操作都保留无关改动和 Git 暂存区。替换单个文件是原子操作。多个文件之间没有全局事务。操作中断后可重复同一命令。遇到未知版本时，Flash 会停下。

## 范围和预算

- 重复使用 `--exclude PATH` 可以在读取前排除多个文件或目录。`--allow-write PATH` 把修改限定在指定路径。两项都使用大小写精确匹配的仓库相对路径。目录规则包括后代路径。排除规则优先。不支持通配符。
- `--check-first` 先检查起始版本。若通过，Flash 返回 `no_changes`，不发出模型请求。若失败，模型的第一条请求会带上失败记录。`initial_passed` 和 `passed` 分别表示起始版本和当前版本的检查结果。`fork` 使用新目标时会清除这一选项。
- `--stop-on-pass` 会在每批编辑完成后执行检查。第一次通过就停止。请使用能覆盖目标行为的检查。与 `--structured` 合用时，模型可以明确报告阻塞并暂停。文字声明不能代替已通过的编辑。
- `--max-requests` 默认允许 30 次模型请求，含重试。`--context-kib` 默认允许 96 KiB 的序列化消息，不含工具定义。超限时整组移除较早的工具调用和结果。保留原始目标及最近的完整记录。
- `--max-output-tokens` 或 `FLASH_MAX_OUTPUT_TOKENS` 请求服务限制每次输出。服务报告输出被截断时，Flash 会丢弃该响应中的全部调用。
- `--request-timeout` 默认 300 秒。单次响应超时就暂停。`--check-timeout` 默认 120 秒。按 Ctrl+C 可中断任务。若检查已开始却没有结果，先核对外部影响。仅在决定重试后运行 `flash resume ID --retry-check`。

## 数据边界

Flash 快照包含 Git 跟踪文件和未被忽略的未跟踪文件，使用工作区当前内容。它跳过符号链接、特殊文件、Git 元数据和[常见敏感文件名](src/workspace/mod.rs)。文件名过滤无法识别全部秘密。任务描述、根目录 `AGENTS.md` 的指导内容、检查命令、代码片段和工具输出都可能发往模型。请勿把密钥放入这些内容。

单次快照最多包含 50,000 个文件，每个文件最多 16 MiB，总量最多 512 MiB。编辑对象为不超过 1 MiB 的 UTF-8 文本。一个方案最多涉及 128 个路径，改动后的文件合计最多 8 MiB。

本地状态按顺序使用 `FLASH_HOME`、`$XDG_STATE_HOME/flash` 或 `~/.local/state/flash`。请使用仓库以外的绝对路径。该目录保存明文源文件快照、日志、检查输出和模型续接数据。数据不会自动清理。请保护该目录及只读网页的访问地址。

## 脚本和开发验证

```sh
flash run --json --events --check 'cargo test --locked' - \
  < task.txt > result.json 2> progress.jsonl

cargo fmt --all -- --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
```

`--json` 把最终结果写到标准输出。`--events` 将 JSON Lines 事件写到标准错误。带序号的事件已落盘。文本增量可能中断。任务完成返回 0，暂停或命令用法错误返回 2，其他命令错误返回 1，用户中断返回 130。

如果观察程序断开，可用 `flash watch ID --after N --json --events` 重接。把 `N` 换成上一次收到的最后一个事件编号。Flash 按顺序回放后续完整记录，然后跟随当前写入进程。临时文本增量不会回放。写入进程退出后，观察程序也会退出。对观察程序按 Ctrl+C 只停止观察。

自动化脚本应同时检查 `status` 和 `passed`。`verified` 表示当前方案已通过指定检查。`no_changes` 表示没有文件改动。`uninspected` 表示回答缺少成功的仓库读取记录。任务完成本身不能证明修复有效。

测试使用本地回环服务，无需模型凭据。完整测量方法见[实测记录](docs/measurements.md)。项目使用 [Apache License 2.0](LICENSE)。
