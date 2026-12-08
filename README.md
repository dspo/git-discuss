# git-discuss

> 面向本地多 Agent 协同的行内代码讨论协议 —— 让 Coder / Security / Architect 等 Agent 在**未提交的代码行**上展开「批注 → 辩论 → 达成一致」，并在 `git commit` / `git merge` 时充当门禁。

`git-discuss` 是一个单文件 Rust 二进制（放进 `$PATH` 即成为原生子命令 `git discuss`），另提供 `npx @dspo/git-discuss` 包装给 Node 团队零配置接入。

```
$ git discuss add src/pay.rs:18 --agent security --severity blocking --body "禁止硬编码 Stripe 密钥，请改用环境变量读取。"
Created thread [th_3M2NTD] on src/pay.rs:18 (untracked)

$ git commit -m "feat: pay"
❌ Commit Blocked: 存在 1 条未解决的 blocking 批注！

╭─ src/pay.rs:18 [OPEN] [blocking] th_3M2NTD ────────────────────────────────╮
│ 18 │ >     let key = "sk_test_mock_key_for_local_ut";                      │
├────────────────────────────────────────────────────────────────────────────┤
│ 🤖 [security] 禁止硬编码 Stripe 密钥，请改用环境变量读取。                  │
╰────────────────────────────────────────────────────────────────────────────╯
```

## 它解决什么

| 痛点 | git-discuss 的做法 |
| --- | --- |
| 没有锚定代码行的对话载体 | 线程锚定在 `file:start-end` + **文件内容 Blob SHA-1**，支持多楼层回复、关闭（resolved / wontfix）、重开 |
| 提交前的「真空期」无法评审 | 直接支持 Untracked / 工作区文件；`pre-commit` / `pre-merge-commit` 钩子门禁 |
| 代码一改，上下文全乱 | 懒对账（reconcile）：内容未变 → 自动平移行号；目标行被改写 → 自动 `OUTDATED` |
| 多 worktree 互相污染 | 数据全部存放在各自的 `<git-dir>/discuss/`，`git worktree remove` 即物理销毁 |

四个硬指标：**启动 < 5ms**（纯 Rust，只读命令不 spawn git）、**零工作区污染**（一切都在 `.git/` 内）、**兼容未提交文件**、**适配多 worktree 生命周期**。

---

## 安装

### 方式一：npm / npx（零配置）

npm 上的无 scope 名 `git-discuss` 已被另一个项目占用，因此发布为 scope 包 `@dspo/git-discuss`；装进项目后可执行文件名仍是 `git-discuss`，`git discuss` 子命令不受影响。

```bash
npx @dspo/git-discuss init                 # 首次运行自动下载对应平台的二进制并缓存
npx @dspo/git-discuss add src/pay.rs:18 --agent security --severity blocking --body "..."
npm i -D @dspo/git-discuss                 # 或作为 devDependency：node_modules/.bin/git-discuss
```

包装器会按顺序查找原生二进制：`$GIT_DISCUSS_BINARY` → 平台包 `@git-discuss/<os>-<cpu>` → 仓库内 `npm/bin` 或 `target/release` → 缓存目录 → 从 GitHub Releases 下载（校验 sha256 后原子写入缓存）。详见 [npm/README.md](npm/README.md)。

### 方式二：Cargo

```bash
cargo install --git https://github.com/dspo/git-discuss   # 发布到 crates.io 后也可 cargo install git-discuss
```

### 方式三：从源码

```bash
git clone https://github.com/dspo/git-discuss && cd git-discuss
cargo build --release
ln -s "$PWD/target/release/git-discuss" /usr/local/bin/git-discuss   # 之后即可 `git discuss ...`
```

要求：Rust ≥ 1.89（仅从源码构建时）。运行时**不依赖 git**：有 git 时它是 `git discuss` 子命令并自动安装钩子；没有 git 的目录执行 `git discuss init` 会创建 `.git-discuss/` 独立工作区（见下文）。

---

## 快速开始

```bash
cd your-repo
git discuss init            # 安装 pre-commit / post-commit / pre-merge-commit 钩子（幂等，不覆盖已有钩子）

# 1. 发起行内批注（文件可以是 Untracked）
git discuss add src/pay.rs:18 --agent security --severity blocking --body "禁止硬编码 Stripe 密钥，请改用环境变量读取。"

# 2. 回复 / 关闭 / 重开
git discuss reply th_3M2NTD --agent coder --body "这是单元测试专用 mock key，生产环境走 config 注入。"
git discuss close th_3M2NTD --agent security --resolution wontfix --body "确认仅限测试环境，放行。"
git discuss reopen th_3M2NTD --agent human --body "再讨论一下"

# 2b. 修订自己的发言（楼中楼回复用 comment id）
git discuss edit th_3M2NTD --agent security --severity warning --body "修正：仅在未配置 TLS 时有风险，降级为 warning。"
git discuss edit cm_01J9XB --agent coder --body "补充：见 config.rs"

# 3. 评审结论（Verdict + 总评；request-changes 会拦截 commit / merge）
git discuss review --agent security --verdict request-changes --summary "整体支付流程清晰，但存在硬编码密钥（th_3M2NTD）等安全隐患，修复后请通知我复审。"
git discuss review --agent architect --verdict approve --summary "模块解耦合理，接口定义符合领域规范，LGTM！"

# 4. 查看
git discuss status          # 表态墙（Sign-off Matrix）+ 门禁状态 + 行内讨论
git discuss list            # 仅 OPEN；有评审时顶部同样展示表态墙；卡片带代码行
git discuss list --all      # 含 CLOSED / OUTDATED
git discuss list --awaiting-reply-from security   # 轮到 security 回复的线程
git discuss list --json     # 供 Agent 读取
git discuss show th_3M2NTD  # 单条线程 + 上下文 + 对账历史 + 修订轨迹

# 5. 门禁（通常由钩子自动触发）
git discuss gate --mode commit
git discuss gate --mode merge --source ../wt-auth
```

对于 Agent 编排器，推荐流程：**评审 Agent** `add --severity blocking` + `review --verdict request-changes` → **编码 Agent** 读 `list --json`，要么改代码（线程自动 `OUTDATED`），要么 `reply` 解释后由评审方 `close` → 评审 Agent 复审后 `review --verdict approve` → 两道门禁都放行。

---

## CLI 手册

所有命令都支持全局参数 `--json`（程序取字段）、`--markdown`（给 LLM Agent 读的 GitHub 风格 Markdown，与 `--json` 互斥）、`--no-color`，以及 `-C, --worktree <path>`（与 `git -C` 同义：等价于先 `cd` 到该 worktree，相对路径与 git-dir 发现都以它为基准，便于编排器在别的目录操作多个 worktree）。文本语言跟随 `LANG`（中文环境输出中文；`GIT_DISCUSS_LANG=en|zh` 可强制）。

| 命令 | 说明 |
| --- | --- |
| `git discuss init` | 安装钩子（见下文）；创建 `<git-dir>/discuss/`。**没有 git 仓库时**在当前目录创建 `.git-discuss/` 独立工作区（无钩子，门禁手动触发） |
| `git discuss uninstall` | 移除钩子中由本工具管理的块；变空的钩子文件会被删除 |
| `git discuss add <file>:<start>[-<end>] --agent <name> [--severity blocking\|warning\|nitpick] --body "<text>"` | 发起线程。`--body-file <path\|->` 可从文件 / stdin 读。`severity` 默认 `warning` |
| `git discuss reply <thread_id> --agent <name> --body "<text>"` | 回复（楼层 +1），分配评论 id `cm_…`。回复 OUTDATED 线程只会作为脚注保留（状态不变、不阻塞），要续谈请 `reopen` |
| `git discuss edit <thread_id\|comment_id> --agent <name> [--severity …] [--body "<text>"] [--force]` | 原地修订正文 / severity；追加 `edit` 事件，读取时折叠并标 `edited: true`，修订轨迹保留在 `edits`。默认仅作者可改，`--force` 代改 |
| `git discuss review --agent <name> --verdict <approve\|approve-with-comments\|request-changes\|comment> --summary "<text>" [--thread <id>]` | 发表评审结论 + 总评；自动关联该 Agent 的 OPEN 线程。`request-changes` 阻塞 commit / merge，直到同一 Agent 重新给出 `approve` / `approve-with-comments` |
| `git discuss status [--json]` | 评审看板：Sign-off Matrix、门禁状态（blocking 线程 + request-changes）、OPEN 线程 |
| `git discuss close <thread_id> --agent <name> [--resolution resolved\|wontfix] [--body "..."]` | 关闭，默认 `resolved` |
| `git discuss reopen <thread_id> --agent <name> [--body "..."]` | 重开；若线程已 OUTDATED，会按当前文件内容重新锚定 |
| `git discuss list [--all] [--file <path>] [--awaiting-reply-from <agent>] [--json]` | 默认仅 OPEN，按文件 + 行号排序；有评审结论时顶部展示表态墙。`--awaiting-reply-from` 只看「该 Agent 参与且别人最后发言」的线程 |
| `git discuss show <thread_id\|review_id> [--json]` | 线程：3 行上下文 + 全部楼层 + 对账历史 + 修订轨迹。评审（`rv_…`）：完整总评、关联线程及其当前状态、是否已被更新的结论取代、该 Agent 的其他评审 |
| `git discuss gate --mode commit [--strict] [--json]` | 暂存区文件上的 OPEN `blocking` 线程（独立工作区没有暂存区：统计全部），或任一 Agent 最新「决定性」结论为 `request-changes` → 退出码 1；`--strict` 连 warning/nitpick 一起拦 |
| `git discuss gate --mode merge [--source <worktree\|branch>] [--strict] [--json]` | 待合并分支所在 worktree 的 OPEN `blocking` 线程 / `request-changes` 结论 → 退出码 1。默认从 `MERGE_HEAD` / 自动合并树识别来源 |
| `git discuss reconcile` | 立即对账并打印统计（anchored / shifted / outdated） |
| `git discuss sarif [--json]` | SARIF 预览路径 / 文档 |
| `git discuss hook <pre-commit\|post-commit\|pre-merge-commit>` | 钩子内部入口 |

线程 id（`th_…`）与评论 id（`cm_…`）都支持**唯一前缀**匹配（`th_3M2N` → `th_3M2NTD`）。

```
$ git discuss status
=== Review Summary (Worktree: wt-pay) ===
✅ [architect]  APPROVED               "模块解耦合理，接口定义符合领域规范，LGTM！"
❌ [security]   REQUEST_CHANGES        "存在硬编码密钥隐患，修复后请通知我复审。"
💬 [perf-bot]   APPROVE_WITH_COMMENTS  "整体性能达标，有 2 处小优化建议。"

⛔ Gate: BLOCKED — 1 blocking thread(s), 1 agent(s) requesting changes

=== Inline Threads (1 Open) ===
╭─ src/pay.rs:18 [OPEN] [blocking] th_01J9X8 ──────────────────────────────────╮
│ 18 │ > let key = "sk_test_mock_key_for_local_ut";                           │
├──────────────────────────────────────────────────────────────────────────────┤
│ 🤖 [security] (edited) 禁止硬编码 Stripe 密钥，请改用环境变量读取。          │
╰──────────────────────────────────────────────────────────────────────────────╯
```

### `list --json` 形状

```json
{
  "threads": [
    {
      "id": "th_3M2NTD",
      "file": "src/pay.rs",
      "location": "src/pay.rs:18",
      "start": 18, "end": 18,
      "severity": "blocking",
      "status": "OPEN",
      "resolution": null,
      "author": "security",
      "body": "禁止硬编码 Stripe 密钥，请改用环境变量读取。",
      "edited": true,
      "edits": [{ "ts": "…", "agent": "security", "body": "…", "severity": "warning" }],
      "blob": "3b18e512…", "head": "9f1c0a…",
      "created_at": "2026-12-08T04:20:08.368Z", "updated_at": "…",
      "replies": [{ "id": "cm_01J9XB", "agent": "coder", "body": "…", "ts": "…", "kind": "reply", "note": null, "edited": false, "edits": [] }]
    }
  ],
  "reviews": [
    { "id": "rv_01J9XC", "agent": "security", "verdict": "request-changes", "verdict_label": "REQUEST_CHANGES",
      "summary": "…", "ts": "…", "threads": ["th_3M2NTD"] }
  ],
  "worktree": "wt-pay",
  "total": 1, "open": 1
}
```

`gate --json`：`{"mode":"commit","ok":false,"blocking":[…线程…],"blocking_reviews":[…评审…]}`；`status --json`：`{ worktree, gate: { ok, blocking_threads, blocking_reviews }, reviews, threads, open }`。

### `--markdown`：给 Agent 读的输出

结构标签固定为英文（`OPEN` / `REQUEST_CHANGES`…），不随 `LANG` 变化；每个线程是一个 `###` 小节 + 带行号的代码块（被锚定的行以 `>` 标记）+ 逐层嵌套的引用楼层（含可直接用于 `edit` 的 `cm_…` 评论 id）；评审是表格，门禁是「BLOCKED / PASS + 原因 + 解除命令」。

```markdown
$ git discuss status --markdown
## Review Summary — Worktree: wt-pay

| Agent | Verdict | Review | Updated | Threads | Summary |
| --- | --- | --- | --- | --- | --- |
| security | REQUEST_CHANGES | `rv_01J9XC` | 2026-12-08T06:59:32Z | 6 | 存在硬编码密钥隐患，修复后请通知我复审。 |

## Commit gate: BLOCKED

Blocking threads (1):
- `th_01J9X8` · src/pay.rs:18 · blocking · security — _禁止硬编码 Stripe 密钥_
Reviewers still requesting changes (1):
- security (`rv_01J9XC`) — _存在硬编码密钥隐患_
How to unblock:
- `git discuss close th_01J9X8 --agent <name> --resolution resolved|wontfix --body "..."` …
- `git discuss review --agent security --verdict approve|approve-with-comments --summary "..."` …

## Inline Threads (1 open)

### th_01J9X8 · src/pay.rs:18 · OPEN · blocking

- author: **security**

```
   18 > let key = "sk_test_mock_key_for_local_ut";
```

> **🤖 security** · 2026-12-08T04:20:08Z  
> 禁止硬编码 Stripe 密钥，请改用环境变量读取。
> > **🤖 coder** (`cm_01J9XB`) · 2026-12-08T04:25:00Z  
> > 这是单元测试专用 mock key。
```

对 Agent 的建议：**读用 `--markdown`，判断用 `--json`**——需要取字段做流程控制（例如 `gate.ok`、`threads[].location`）时用 `--json`，需要理解上下文并回复时用 `--markdown`。`add` / `reply` / `edit` / `review` 加 `--markdown` 会回显操作后的线程或评审，便于一次调用即拿到下一步所需信息。

---

## 架构

### 存储：锚定 `--git-dir`

```
<git-dir>/discuss/              # 主仓库 .git/discuss/，worktree 则是 .git/worktrees/<name>/discuss/
├── events.jsonl                # Append-Only 事件流：add / reply / close / reopen / reconcile
├── snapshots/<blob-sha1>       # 批注时 / 每次对账后的文件全文，按 git blob id 命名
├── preview.sarif               # 每次状态变更刷新的 SARIF 2.1.0 视图（仅 OPEN 线程）
└── .lock                       # 排他文件锁（std File::lock），多 Agent 并发写串行化
```

- 工作树 100% 干净；所有状态可由 `events.jsonl` 重放得到（事件溯源）。
- 每个 `add`/`reply`/… 是一行 JSON，单次 `O_APPEND` 写入；`reconcile` 事件记录 `from → to` 锚点变化。
- `git worktree remove` 连带删除 `.git/worktrees/<name>/`，讨论记录随 worktree 物理销毁，主仓库不留僵尸数据。

事件示例：

```json
{"type":"add","seq":1,"ts":"…","thread":"th_01J9X8","agent":"security","file":"src/pay.rs","start":18,"end":18,"severity":"blocking","body":"…","blob":"…","head":"…"}
{"type":"reply","seq":2,"ts":"…","thread":"th_01J9X8","agent":"coder","body":"…"}
{"type":"reconcile","seq":3,"ts":"…","thread":"th_54HM9G","outcome":"shifted","from":{"start":9,"end":9,"blob":"548db15…"},"to":{"start":14,"end":14,"blob":"cd26cbd…"}}
{"type":"edit","seq":4,"ts":"…","thread":"th_01J9X8","target":"th_01J9X8","agent":"security","body":"修正：…","severity":"warning"}
{"type":"close","seq":5,"ts":"…","thread":"th_01J9X8","agent":"security","resolution":"wontfix","body":"…"}
{"type":"review","seq":6,"ts":"…","id":"rv_01J9XC","agent":"security","verdict":"request-changes","summary":"…","threads":["th_01J9X8"]}
```

`edit` 永不改写历史行：`target` 指向线程 id 或评论 id（`cm_…`），回放时用最新一次 `edit` 的 `body` / `severity` 覆盖目标消息并标记 `edited: true`，每一次修订都保留在目标的 `edits` 轨迹里。

### 没有 git 时：`.git-discuss/` 独立工作区

git-discuss 首先是 git 扩展，但不以 git 为前提。向上找不到任何 `.git` 时，`git discuss init` 会在当前目录创建一个 `.git-discuss/` 目录作为「虚拟 git-dir」，`events.jsonl`、`snapshots/`、`preview.sarif`、`.lock` 全部在里面；之后在该目录（或任意子目录、或通过 `-C`）运行命令，发现逻辑会像找 `.git` 一样向上找到它。删除该目录即销毁全部讨论，与 `git worktree remove` 的「阅后即焚」语义一致。

没有 git 就没有钩子与暂存区，因此：

- `gate --mode commit` 统计工作区内**全部** OPEN `blocking` 线程 + `request-changes` 结论，由编排器在发布前手动调用；
- `gate --mode merge --source` 只接受工作区路径（分支名需要 git）；
- `add` 输出里的文件状态显示为 `unmanaged`（未受 git 管理）。

```bash
cd plain-project            # 不是 git 仓库
git discuss init            # ✓ standalone workspace <abs>/.git-discuss (no git repository: no hooks installed)
git discuss add docs/notes.md:3 --agent reviewer --severity blocking --body "…"
git discuss review --agent reviewer --verdict request-changes --summary "…"
git discuss gate --mode commit   # 由 CI / 编排器手动调用
```

### 非 git 托管的文件

锚定基于文件内容而非 git 对象，因此仓库里被 `.gitignore` 忽略的文件（状态显示 `ignored`）、仓库外的文件（以 `../…` 相对根目录存储，状态 `unmanaged`）以及已暂存未提交的文件，都可以照常批注、对账与门禁（commit 门禁只看暂存文件）。

### 锚定：基于 Blob Hash 的双模锚定

线程不依赖 commit id（未提交的文件没有 commit），而是记录：

- `file` + `start..end`（1-based 闭区间）
- `blob`：批注 / 上次对账时的文件 **git blob SHA-1**（`sha1("blob <len>\0" + content)`），与 `git hash-object` 完全一致
- 该 blob 的全文快照（`snapshots/<blob>`），用于下次 diff

### 状态机

```
            close(resolved|wontfix)
   OPEN ───────────────────────────▶ CLOSED
   │  ▲                                │
   │  │ reopen                         │ reopen
   │  └────────────────────────────────┘
   │ 目标行被改写 / 文件被删除（系统自动）
   ▼
 OUTDATED ──reopen（按当前内容重新锚定）──▶ OPEN
```

- **OPEN**：活跃讨论。`blocking` 级别会阻塞 commit 与 merge。
- **CLOSED**：多方达成一致，由 Agent 或人类手动关闭（附 `resolved` / `wontfix`）。
- **OUTDATED**：系统检测到被批注的行已被修改 / 删除，自动失效；默认不出现在 `list` 中，也不阻塞门禁。

评审结论（Review）是独立于线程的第二层状态，按 **每个 Agent 最新一条「决定性」结论** 计算：

| Verdict | 含义 | 门禁 |
| --- | --- | --- |
| `approve` | 批准通过 | 放行 |
| `approve-with-comments` | 附带 nitpick / warning 建议，整体可合并 | 放行 |
| `request-changes` | 要求修改 | **拦截** commit / merge，直到同一 Agent 重新给出 approve / approve-with-comments |
| `comment` | 阶段性记录 / 中立总结 | 不改变门禁状态（不会解除已有的 request-changes，也不会覆盖表态墙上的决定性结论） |

### 懒对账（Lazy Reconcile）

每次 `list` / `show` / `gate` / `reply` / `close` / post-commit 钩子都会：

1. 读取磁盘上文件的 Blob SHA；**与锚点一致 → 跳过**（零开销）。
2. 不一致 → 取快照，运行**行级 Myers diff**（`similar`）：
   - 目标行全部落在 `Equal` 块 → 只平移行号（`shifted`，范围内部插入会自然扩展）；
   - 任一目标行落入 `Delete` / `Replace` 块 → OPEN 线程标为 `OUTDATED`（`lines-changed`）；CLOSED 线程保持 CLOSED 仅刷新锚点。
3. 追加 `reconcile` 事件并写入新快照，刷新 `preview.sarif`。

文件被删除 → `OUTDATED`（`file-deleted`）；快照丢失时回退 `git cat-file`，再不行则仅刷新锚点。

### 门禁

| 钩子 | 行为 |
| --- | --- |
| `pre-commit` | `gate --mode commit`：暂存文件上的 OPEN `blocking` 线程 **或** 任一 Agent 最新决定性结论为 `request-changes` → 拦截（退出 1），渲染卡片与表态并给出解除命令；若此时存在 `MERGE_HEAD`（解决冲突后 `git commit` 收尾合并），同时执行合并门禁 |
| `post-commit` | 对账 + 刷新 SARIF（安静） |
| `pre-merge-commit` | `gate --mode merge`：定位待合并来源所在的 worktree，其 OPEN `blocking` 线程或 `request-changes` 结论 → 拦截 |

细节与取舍：

- 钩子是 POSIX sh，带 `# git-discuss:begin … end` 标记块，**幂等**：已存在的钩子只会被追加一块，再次 `init` 原地替换该块。`core.hooksPath`（如 husky）会被尊重。
- 钩子块记录 `init` 时二进制的绝对路径，找不到时回退到 `$PATH` 上的 `git-discuss`；都没有则打印警告并放行（fail-open），**绝不因为工具自身故障弄坏别人的提交**。门禁判定本身（退出 1）自然会被 git 尊重。
- `git merge` 在运行 `pre-merge-commit` 时**尚未写出 `MERGE_HEAD`**，因此合并来源通过内容识别：`AUTO_MERGE`（或索引 `write-tree`）的树 id 必须等于 `git merge-tree --write-tree HEAD <候选 worktree HEAD>`；`GIT_REFLOG_ACTION`（`merge <name>`）用作快速提示。
- 被拦截的合并会停留在「merge in progress」：要么 `git merge --abort`，要么解决线程后 `git commit` 收尾（此时 pre-commit 会再跑一次合并门禁）。
- 跳过：`git commit --no-verify`，或 `GIT_DISCUSS_SKIP=1`。
- 快进合并不触发 `pre-merge-commit`；需要卡点时请用 `--no-ff` 或 `merge.ff=false`。

### 多 Worktree

```
repo/
├── .git/
│   ├── hooks/                       # 共享钩子（common dir）
│   ├── discuss/                     # 主工作树的讨论
│   └── worktrees/
│       ├── wt-auth/discuss/         # 各自独立
│       └── wt-order/discuss/
├── wt-auth/  (branch feat/auth)
└── wt-order/ (branch feat/order)
```

在 `wt-auth` 里的争论不会阻塞 `wt-order` 的提交；`git merge --no-ff feat/auth` 时才会检查 `wt-auth` 的遗留线程；`git worktree remove wt-auth` 后记录全部消失。

讨论空间跟着**当前目录**所在的 worktree 走。在别的目录操作某个 worktree 时用 `git -C`（或二进制自带的 `-C`）：

```bash
git -C ../wt-auth discuss status --json                                   # 看 wt-auth 的看板
git -C ../wt-auth discuss add src/login.rs:12 --agent security --severity blocking --body "…"
git -C ../wt-order discuss list --awaiting-reply-from coder --json
npx @dspo/git-discuss -C /abs/path/to/wt-ui list --json                    # 不经 git 直接调用时
git discuss gate --mode merge --source ../wt-auth                          # 唯一的跨 worktree 命令：在目标 worktree（如主干）里检查来源 worktree
```

### IDE / 编辑器：SARIF 预览

`preview.sarif` 是标准 SARIF 2.1.0：每条 OPEN 线程一个 result（`blocking → error`，`warning → warning`，`nitpick → note`），`message.markdown` 是整条线程的楼层对话，`codeFlows` 把每条回复表达为相关位置，`originalUriBaseIds[%SRCROOT%]` 指向工作树根目录，因此波浪线会落在正确的文件和行上。线程关闭 / 过时后立即从文件中消失。

接入任何「SARIF viewer」类 VS Code 扩展（例如 Microsoft 的 **SARIF Viewer**）时，把它的扫描目标 / 文件监听 glob 指向预览文件即可（具体设置键以扩展文档为准）：

```
**/.git/discuss/preview.sarif
**/.git/worktrees/*/discuss/preview.sarif
```

文件在每次状态变化时被原子重写（写入临时文件后 rename），因此「代码一改，波浪线自动消失」。

---

## 开发

```bash
# 构建 + 测试（Rust 单测 / 集成测试 + Node 包装器测试）
npm install            # 无依赖，仅注册脚本；也可直接运行下面的命令
cargo build --release
npm run build          # cargo release + 拷贝二进制到 npm/bin/git-discuss-<os>-<cpu>
npm test               # = cargo test && node --test npm/test/wrapper.test.js
npm run pack           # 产出可发布的 npm tarball（dist/）
scripts/build-release.sh aarch64-apple-darwin x86_64-unknown-linux-gnu …   # 发布用 tarball + sha256
```

目录结构：

```
src/
├── main.rs            # 入口：颜色/语言/退出码
├── cli.rs             # clap 子命令定义
├── git.rs             # .git 发现（目录 / gitdir 文件 / commondir）、少量 git 调用
├── model.rs           # 事件枚举 + 线程状态 + replay/apply_event
├── store.rs           # events.jsonl / snapshots / preview.sarif / 文件锁
├── anchor.rs          # git blob SHA-1、行拆分、Myers 行号重映射
├── reconcile.rs       # 懒对账
├── render.rs          # 终端卡片（宽度感知、CJK、换行）
├── sarif.rs           # SARIF 2.1.0 生成
├── hooks.rs           # 钩子块安装 / 卸载
└── commands/          # init · thread(add/reply/close/reopen) · list · show · gate · hook · reconcile · sarif
tests/scenarios.rs     # 端到端：真实 git 仓库 + 真实二进制，覆盖设计文档场景 1–4
npm/                   # npx 包装器（bin/git-discuss.js + lib/*），node:test 测试
scripts/               # copy-binary · sync-version · build-release
```

依赖保持精简：`clap` `serde` `serde_json` `similar` `sha1` `unicode-width`。

### 发布（CI / Release）

仓库托管在 `https://github.com/dspo/git-discuss`，npm 包名为 scope 包 `@dspo/git-discuss`（无 scope 的 `git-discuss` 已被另一个项目占用；装进项目后可执行文件名仍是 `git-discuss`）。

- `.github/workflows/ci.yml`：每次 push / PR，在 6 个原生 runner（Linux x64/arm64、macOS x64/arm64、Windows x64/arm64）上 `cargo check` 全部目标；类 Unix runner 跑完整 `npm test`，Windows 跑单测 + npx 启动器测试。
- `.github/workflows/release.yml`：推送 `v<version>` tag（须与 `Cargo.toml` 一致）→ 8 个原生 runner 构建制品（Linux 经 `cargo zigbuild`，glibc 以 2.17 为基线、musl 静态）→ `scripts/smoke-release.mjs` 用启动器自己的 tar 解包器校验 `.sha256` 并执行 `--version` → **先**创建 GitHub Release 上传 `dist/*`（`npx` 首跑要下载它们）→ **再** `npm publish --access public --provenance` → 最后用真实 `npx @dspo/git-discuss@<ver>` 做首跑检查。
- 一次性准备：在 npm 创建 `dspo` 组织以获得 `@dspo` scope，创建 automation token 并配置为仓库 secret `NPM_TOKEN`；本地手工发布等价于 `scripts/build-release.sh <targets…>` → `gh release create v<ver> dist/*` → `cd npm && npm publish --access public`。

### 测试覆盖的场景

- **场景 1** Commit Gate：untracked 文件批注 → 钩子拦截 → 辩论 → close 放行；改代码自动 OUTDATED 放行；仅 blocking 拦截；只看暂存文件
- **场景 2** 行号漂移：插入 5 行后 `50 → 55` 保持 OPEN；重写目标行 → OUTDATED；删除 / 范围内部分编辑 / 文件删除
- **场景 3** Worktree：隔离、commit 互不干扰、`pre-merge-commit` 合并卡点（含 `git commit` 收尾路径）、`worktree remove` 后记录销毁
- **场景 4** SARIF：level / region / codeFlows 随状态变化，`(edited)` 标记进入 hover markdown
- **edit**：正文 + severity 修订折叠、门禁即时反映、审计轨迹、评论 id 编辑、作者校验与 `--force`
- **review**：request-changes 拦截 → 关闭线程不解锁 → comment 不改变状态 → 重新 approve 放行；合并门禁同样拦截；表态墙渲染、`--awaiting-reply-from`
- 钩子幂等与保留既有钩子、`git discuss` 子命令调用、`GIT_DISCUSS_SKIP`、16 进程并发 `add`

---

## 已知限制与路线图

- 只支持文本文件（非 UTF-8 以 lossy 方式 diff，blob 哈希仍基于原始字节）。
- 独立工作区没有钩子：门禁完全依赖编排器 / CI 手动调用 `gate`。
- 合并来源识别依赖 `git merge-tree --write-tree`（git ≥ 2.38）；更老的 git 仅在 `MERGE_HEAD` 存在时生效。
- `events.jsonl` 只追加，暂无压缩；大型长期仓库可后续加入快照式 compaction。
- 评审结论本身不可 `edit`（改结论请重新 `review`），这是刻意的：结论变化本身就是要被审计的事件。
- 计划中：`--markdown` 导出、`prepare-commit-msg` 自动把 unresolved 线程写入提交信息、VS Code 扩展（直接读取 `list --json`）、`@git-discuss/<os>-<cpu>` 平台包发布。

## License

MIT
