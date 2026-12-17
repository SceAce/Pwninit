# Pwninit

`pwninit` 是一个面向 CTF PWN 题目的初始化工具和 glibc 管理工具，使用 Rust 实现，仅支持 Linux。

它覆盖：

- 二进制初始化：执行权限、原生 checksec、生成 `exp.py`
- ld/libc/依赖库切换与自动补齐
- 备份、恢复、运行时诊断
- glibc-all-in-one 兼容的版本列表、镜像下载、deb 解包与本地缓存
- libc 识别、libc.rip 在线反查、符号/字符串搜索、版本 diff
- Docker 或宿主机编译 glibc
- 自更新

Shell 只用于安装、卸载和发布脚本，核心逻辑全部由 `pwninit` 二进制完成。

---

## 依赖与前置条件

运行时依赖：

- Linux
- `patchelf`
- `ldd`（通常由 libc 提供）
- 使用 Dockerfile 模式时需要 `docker`

libc 下载、检索、版本管理等能力直接兼容
[glibc-all-in-one](https://github.com/matrix1001/glibc-all-in-one)，因此安装前需要先准备一个 **glibc-all-in-one 目录**（包含 `list`、`libs/` 或 `glibc_aio/` 等标志）。

安装脚本会按以下顺序寻找：

1. `--glibc-dir` 参数
2. 环境变量 `GLIBC_AIO_DIR` / `PWNINIT_GLIBC_ROOT`
3. 常见路径（如 `~/CTF_PWN/tools/glibc-all-in-one`、`~/glibc-all-in-one`）
4. 交互式询问用户输入目录

**如果找不到有效目录，安装会直接中止**，不会安装一个无法管理 libc 的 `pwninit`。

---

## 安装

### 从源码编译

```bash
git clone https://github.com/SceAce/Pwninit.git
cd Pwninit
./install.sh
```

默认行为：如果仓库中存在 `Cargo.toml` 且系统有 `cargo`，会执行 `cargo build --release` 并把二进制安装到 `~/.local/bin/pwninit`。

也可以显式指定：

```bash
./install.sh --source --glibc-dir ~/CTF_PWN/tools/glibc-all-in-one
```

### 安装 Release 预编译包

```bash
./install.sh --release
./install.sh --release --version v2.0.0
```

Release 资源命名：

```text
pwninit-linux-x86_64
pwninit-linux-x86_64.sha256
pwninit-linux-aarch64
pwninit-linux-aarch64.sha256
```

### 安装本地已有二进制

```bash
./install.sh --binary ./target/release/pwninit --glibc-dir ~/glibc-all-in-one
```

安装脚本还会自动创建：

```text
~/.local/share/pwninit
~/.cache/pwninit
```

并把 glibc-all-in-one 目录路径写入 `~/.config/pwninit/config.toml`。

### 卸载

```bash
./uninstall.sh
./uninstall.sh --purge   # 同时删除配置、数据目录和缓存
```

`glibc-all-in-one` 目录本身不会被修改。

---

## 交互模式

直接运行 `pwninit -i` 可以进入交互式菜单（TUI/CLI 风格，支持方向键选择和模糊过滤）：

```bash
pwninit -i
```

交互模式中提供：

- 初始化题目（init）
- 一键初始化 + 切换 libc（setup）
- 切换 libc（patch），逐步询问 binary、libc/ld/libs/deb/Dockerfile/glibc 版本
- glibc 管理：更新镜像列表、搜索/安装/删除、识别、地址反查、符号/字符串搜索、diff、编译、导入
- 诊断、备份恢复、配置修改、检查更新

除 `-i` 外，普通命令在交互式终端中也会自动增强：

- `pwninit libc install 2.35` 匹配到多个版本时会弹出模糊选择菜单，可直接输入关键字过滤并回车选择
- `pwninit libc install` 缺少 ID 时会提示输入版本
- `pwninit patch ./chall` 未指定模式时会询问 libc 切换方式
- `pwninit init` / `patch` / `setup` / `doctor` 缺少 binary 时会提示输入路径
- `pwninit libc remove` 删除前会确认
- 版本/已安装 libc 匹配支持精确 → 子串 → 字符子序列模糊匹配
- 非交互环境（管道/脚本）仍保持确定性行为：不会弹出菜单，匹配多个时返回错误并提示 `--select N`

## 快速使用

### 初始化题目

```bash
pwninit init ./chall
pwninit init ./chall --no-checksec
pwninit init ./chall --no-exp --force-exp
pwninit init ./chall --template ./my_exp.py --remote 127.0.0.1:8080
```

- 给二进制添加可执行权限
- 使用 Rust ELF 解析实现 checksec（RELRO / Canary / NX / PIE）
- 在当前目录生成 `exp.py`

### 切换 libc

```bash
# 只给 libc：自动识别版本，查找/下载匹配的 ld 和依赖
pwninit patch ./chall --libc ./libc.so.6

# 手动指定 ld + libc
pwninit patch ./chall --ld ./ld-linux-x86-64.so.2 --libc ./libc.so.6

# 附加其他库
pwninit patch ./chall --ld ./ld.so --libc ./libc.so.6 --extra ./libfoo.so

# 扫描整个依赖目录
pwninit patch ./chall --libs-dir ./libs

# Ubuntu deb 包或 URL
pwninit patch ./chall --deb ./libc6_2.39.deb
pwninit patch ./chall --deb https://archive.ubuntu.com/ubuntu/...

# Dockerfile
pwninit patch ./chall --dockerfile ./Dockerfile --context .

# 直接指定 glibc-aio 版本
pwninit patch ./chall --glibc 2.39-0ubuntu8.6_amd64
```

常用开关：

```text
--auto-missing / --no-auto-missing
--no-backup
--dry-run
--no-verify
--select <N>
--match <substr>
--rpath <path>
```

### 一键完成

```bash
pwninit setup ./chall --libc ./libc.so.6
pwninit setup ./chall --no-checksec --glibc 2.39-0ubuntu8.6_amd64
```

### 诊断

```bash
pwninit doctor ./chall
pwninit doctor ./chall --no-probe
```

检查解释器、RPATH/RUNPATH、`noexec` 挂载、`ldd` 缺失依赖和 2 秒执行探针。

### 备份与恢复

```bash
pwninit backup list ./chall
pwninit backup restore ./chall
pwninit backup restore ./chall --backup chall.20260101-120000-1234.bak
```

每次 `patch` 前默认会在二进制目录的 `.pwninit-backups/` 下创建时间戳备份。

---

## glibc 管理

### 镜像与版本列表

```bash
pwninit libc mirror list
pwninit libc mirror update
pwninit libc list
pwninit libc search 2.39
```

`mirror update` 会按 `tuna` → `ustc` → `ubuntu-archive` → `old-releases` 聚合包列表，写入兼容 glibc-aio 的 `list` 文件（含 `[old]` 分段）。

### 下载与安装

```bash
pwninit libc install 2.39-0ubuntu8.13_amd64
pwninit libc install 2.39 --mirror tuna --no-dbg --keep-deb
pwninit libc installed
pwninit libc info 2.39-0ubuntu8.13_amd64
pwninit libc remove 2.39-0ubuntu8.13_amd64
```

- 下载 `libc6`，默认同时下载 `libc6-dbg`
- 支持 xz / gz / zstd 的 `.deb` 解包
- 失败自动尝试下一个镜像
- 解包后自动建立符号索引和符号指纹索引

### 兼容已有 glibc-all-in-one 目录

```bash
pwninit libc import /path/to/glibc-all-in-one
```

会扫描该目录的 `libs/<id>/` 并为本地建立符号/指纹索引；数据布局与 glibc-aio v2 保持兼容。

### 识别未知 libc

```bash
pwninit libc identify ./libc.so.6
pwninit --offline libc identify ./libc.so.6
```

默认先用 BuildID 查询 libc.rip；失败后使用本地符号指纹库；再失败则扫描本地已安装的 glibc 目录。

### 符号与字符串搜索

```bash
pwninit libc symbols ./libc.so.6 system
pwninit libc symbols ./libc.so.6 '*exec*'
pwninit libc symbols ./libc.so.6 '*exec*' --ends-with fa0
pwninit libc strings ./libc.so.6 '/bin/sh'
pwninit libc search --libc ./libc.so.6 --symbol system --ends-with 440
```

### 地址反查 glibc 版本（libc.rip 默认开启）

```bash
pwninit libc search --symbol system=0x4f440
pwninit libc search --symbol puts=0x80970 --symbol system=0x4f440 --tol 5
pwninit libc search --buildid 4176c5eec6b8c6e04aa1eae2cd4b76b1
```

同时查询 libc.rip 和本地 symdb。离线时使用 `--offline` 或配置 `offline = true`。

### diff

```bash
pwninit libc diff ./libc-a.so ./libc-b.so
```

比较符号增删、地址变化和安全属性差异。

### 编译 glibc

```bash
pwninit libc build 2.29 amd64
pwninit libc build 2.35 amd64 --image ubuntu:22.04
pwninit libc build 2.27 i686 --no-docker
```

默认使用 Docker（自动根据版本映射 Ubuntu 镜像），Docker 不可用或指定 `--no-docker` 时在宿主机编译。

---

## 配置

配置文件：`~/.config/pwninit/config.toml`

```toml
glibc_root = "/home/user/glibc-all-in-one"
proxy = "http://127.0.0.1:7897"
mirror = "tuna"
offline = false
auto_missing = false
exec_probe = true
probe_timeout = 2
update_repo = "SceAce/Pwninit"
```

管理命令：

```bash
pwninit config show
pwninit config path
pwninit config set glibc_root /path/to/glibc-all-in-one
pwninit config set proxy http://127.0.0.1:7897
```

环境变量：

```text
GLIBC_AIO_DIR / PWNINIT_GLIBC_ROOT
PWNINIT_DATA_DIR / PWNINIT_CACHE_DIR
PWNINIT_PROXY / HTTPS_PROXY / HTTP_PROXY
PWNINIT_OFFLINE=1
PWNINIT_EXEC_PROBE=0
PWNINIT_UPDATE_REPO
```

数据目录：

```text
~/.local/share/pwninit    # 本地数据（build 产物等）
~/.cache/pwninit          # symdb / hashdb / Ubuntu 索引 / deb 缓存
```

---

## 自更新

```bash
pwninit update --check
pwninit update
```

`pwninit update` 会从 `update_repo`（默认 `SceAce/Pwninit`）的 GitHub Latest Release 下载对应架构二进制；如果 Release 提供 `.sha256` 文件会校验 SHA256，然后原子替换当前可执行文件。

---

## 全局参数

```text
--json          以 JSON 输出（所有查询类命令支持）
--offline       禁用网络（libc.rip、镜像下载等）
-v, --verbose   增加日志详细度
--debug         调试日志
--quiet         静默模式
--no-color      禁用颜色
--config <path> 指定配置文件
--data-dir <dir> 指定数据目录
--glibc-root <dir> 指定 glibc-all-in-one 目录
```

---

## 开发与发布

```bash
cargo build --release
cargo test
```

推送到 `v*` tag 时，GitHub Actions 会构建 x86_64 和 aarch64 的
`pwninit-linux-*` 二进制及对应 `.sha256` 文件并附加到 Release。

项目结构：

```text
src/
├── main.rs
├── cli.rs              # clap CLI
├── config.rs           # 配置与路径
├── elf.rs              # ELF 解析 / checksec / symbols / strings
├── init.rs             # init 与 exp.py
├── patch.rs            # patch 工作流
├── resolve.rs          # 缺失依赖自动补齐
├── backup.rs           # 备份恢复
├── doctor.rs           # 运行时诊断
├── libc.rs             # identify / symdb / hashdb / libc.rip / diff
├── update.rs           # 自更新
├── net.rs              # HTTP 客户端
└── glibc_aio/          # glibc-aio 兼容层
    ├── mod.rs          # 镜像、list、安装、store
    ├── deb.rs          # .deb 解包
    └── build.rs        # glibc 源码编译
```
