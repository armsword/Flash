# Flash

[English](README.md) · [产品目标](docs/product.md) · [设计](docs/design.md) · [实测记录](docs/measurements.md)

Flash 是一个用 Rust 编写的编程智能体运行时。你可以把未提交的工作交给它，然后继续写代码。Flash 在独立快照上修改文件。每次编辑都有版本，每次检查都指向受测版本。你可以先看补丁和检查结果，再决定是否应用。

## 先看一次完整修复

在当前 Git 仓库中运行以下命令。需要 Rust 1.89 及以上版本和 Git。首次构建需要下载锁定的依赖。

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

## 在项目中使用

用 `cargo install --locked --path .` 安装命令。在目标仓库中运行 `flash`，也可以用 `flash -C /path/to/repo` 指定仓库。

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
