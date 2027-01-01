---
name: termux-basics
description: Termux 环境生存手册：关键目录变量、pkg 包管理、后台进程、root 检测、共享存储授权与常见坑。
---

# Termux 环境生存手册

本手册总结在 Termux（Android 原生 Linux 环境）下执行命令、装软件、跑后台任务时必须知道的环境事实与常见坑。普通一次性命令直接用 `bash` 工具即可；只有需要查看或操控交互式界面（vim、ssh、REPL、菜单程序）时才用 `terminal` 工具。

## 1. 关键环境变量与目录

- `$PREFIX`：Termux 软件根目录（包管理器装的二进制、库都在这里），可执行文件通常在 `$PREFIX/bin`。
- `$HOME`：家目录，也是会话默认工作目录。
- `$TMPDIR`：临时目录，对应 `$PREFIX/tmp`。需要落临时文件时写 `$TMPDIR`，不要写 `/tmp`——Termux 里 `/tmp` 不可靠，重启后可能丢失。
- `PATH`、`SHELL`、`TERM=xterm-256color`、`LANG=C.UTF-8` 等由 Termux 登录环境提供。
- 查看当前值：

```bash
echo "$PREFIX" "$HOME" "$TMPDIR" "$PATH"
```

注意：在某个 shell 里 `export` 的变量只对当前 shell 及其子进程有效；新开的 shell 不会继承。需要全局生效就写到 shell 启动脚本里。

## 2. 包管理：pkg

统一用 `pkg`（它是 apt 的前端），不要直接 `apt install`，避免环境变量与源不一致。

```bash
pkg update                  # 更新软件源索引
pkg upgrade                 # 升级已装包（谨慎，可能改动较大）
pkg install -y openjdk-21   # 安装指定包
pkg list-installed          # 列出已安装包
pkg search jadx             # 按关键词找包
```

常用开发包：`openjdk-21`（Java 运行/编译）、`nodejs`、`python`、`git`、`tmux`、`7zip`、`unrar`、`jadx`、`apktool`、`aapt2`、`apksigner`、`rust`。

排障要点：
- 安装失败先 `pkg update` 更新索引再重试。
- 大包（JDK、运行时）下载需要稳定网络，超时后重跑即可。
- 卸载用 `pkg remove <包名>`。

## 3. 后台进程：没有 systemd

Termux 环境**没有** `systemd` / `systemctl`，不要去找系统服务。长驻任务用下面两种方式之一。

### tmux（推荐，可被用户围观）

```bash
tmux new -s work          # 新建名为 work 的会话并进入
# 在里面跑长任务，例如 make / ./server / python app.py
# Ctrl+b 然后 d：脱离会话（任务继续在后台跑）
tmux ls                   # 列出所有会话
tmux attach -t work      # 重新挂回会话
```

### nohup 脱离

```bash
nohup ./server > "$TMPDIR/server.log" 2>&1 &
tail -f "$TMPDIR/server.log"
```

要点：
- 后台子进程不要继承 stdin/stdout 管道，否则启动它的 shell 可能一直挂住等待管道关闭。把输出重定向到文件是最稳妥的做法。
- Android 12 及以上有幻影进程回收策略：避免同时起大量 fork 子进程，重型后台任务放进 tmux。
- 被信号杀掉的进程，退出码通常是 `128 + 信号号`（例如 137 表示 SIGKILL）。

## 4. Root 与 su 检测

先检测再假设，不要默认自己有 root。

```bash
id -u            # 输出 0 表示当前是 root
command -v su   # 有输出说明存在 su 命令
command -v tsu
```

无 root 时：
- 不能读取其他 App 的私有目录 `/data/data/<包名>`。
- 不能修改 `/system` 等只读系统分区。
- 读共享存储也受 Android 分区规则限制。

有 root 时，需要提权的命令用 `su -c "命令"` 执行；命令失败时先检查是不是权限不足，而不是假定命令本身出错。

## 5. 共享存储与文件访问

- 首次访问共享存储前需要授权：运行 `termux-setup-storage`，在系统弹窗里允许文件访问。
- 共享挂载一般在 `/sdcard`（也等价于 `/storage/emulated/0`），常见目录如 `Download`、`Documents`。
- Android 11 及以上，`/sdcard/Android/data/<其他应用包名>` 仍然受限，普通方式读不到，需要 SAF 授权、Root 或 Shizuku 辅助。
- 拷贝大文件用 `cp`；带中文或空格的路径务必加引号。

## 6. 常见坑清单

- 临时文件一律写 `$TMPDIR`，别写 `/tmp`。
- 路径含中文、空格、括号时，用单引号或双引号包起来。
- 不要假设能写 `/system` 或改系统分区；失败是预期行为，不要反复重试。
- 输出包含中文/Emoji 时是合法 UTF-8，不要按字节硬截断，避免多字节字符被截断成乱码。
- 新 shell 的环境变量以 Termux 登录环境为准；之前临时 `export` 的东西不会自动带上。
- 包名、文件路径大小写敏感。
- 命令长时间无输出时，先判断是不是在等待 stdin（交互式程序），这类场景改用 `terminal` 工具操作。

## 7. 和 Agent 工具的对应关系

- 跑普通一次性命令：用 `bash` 工具。
- 查看/操作正在运行的交互式终端（vim、ssh、REPL、菜单界面）：用 `terminal` 工具。
- 读、写、改文件内容：用 `read` / `write` / `edit` 工具，不要为了看文件内容去起终端。
- 只是想在文件管理器界面里高亮某个产物：用 `fm_show` 工具，它不读写文件。

## 8. `terminal` 工具参考

`terminal` 是单工具多动作，通过 `action` 区分动作；除 `list`、`new` 外的动作都要带上 `session_id`（由 `list` 返回获取）。

| action | 作用 | 关键参数 |
|---|---|---|
| `list` | 列出全部活跃终端会话 | 无 |
| `new` | 新建 PTY 会话 | `command`（可选初始命令）、`label`（可选标题） |
| `send` | 向会话标准输入写入原始 UTF-8 文本 | `session_id`、`text`（需要回车时在文本里显式包含换行） |
| `keys` | 依次发送命名功能键 | `session_id`、`keys`（字符串数组） |
| `screen` | 读取当前屏幕文本（可带回滚历史） | `session_id`、`scrollback_lines`（回滚行数，默认 0）、`max_chars`（字符上限，默认 16000） |
| `close` | 结束会话并清理 PTY | `session_id` |

### 可发送的功能键名（`keys` 数组）

| 键名 | 含义 |
|---|---|
| `enter` | 回车 |
| `ctrl+c` | 中断当前前台程序（SIGINT） |
| `ctrl+d` | 输入结束（EOF） |
| `ctrl+z` | 挂起前台任务（SIGTSTP） |
| `esc` | Escape |
| `tab` | 制表键 |
| `up` / `down` / `left` / `right` | 方向键 |
| `home` / `end` | 行首 / 行尾 |
| `pgup` / `pgdn` | 上翻 / 下翻一页 |

### 使用要点

- 发完交互输入后稍等片刻再调用 `screen`，避免程序界面尚未刷新就读到旧内容；需要等待时可先用 `bash` 跑 `sleep`。
- 启动长期驻留的服务或会话时，优先在终端内用 `tmux` 开命名会话（见第 3 节），用户可以切到第 2 屏直接围观。
- `screen` 返回的文本可能被截断（`truncated` 标记），需要更多历史时再加大 `scrollback_lines` 或 `max_chars` 读取。
