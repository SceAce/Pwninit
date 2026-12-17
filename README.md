# Pwninit

Rust 编写的 CTF PWN 题目初始化与 glibc 管理工具，仅支持 Linux。

- 初始化：权限、原生 checksec、生成 `exp.py`
- 切换 libc：自动识别 libc 版本并查找/下载匹配的 ld/依赖，支持 ld/libc、依赖目录、deb、Dockerfile、glibc 版本
- glibc 管理：兼容 [glibc-all-in-one](https://github.com/matrix1001/glibc-all-in-one) 的目录与 `list` 格式，支持镜像更新、下载、识别、libc.rip 反查、符号/字符串搜索、diff、源码编译
- 备份恢复、运行时诊断、自更新、交互式菜单与模糊选择

## 前置条件

- Linux
- `patchelf`、`ldd`
- 一个 **glibc-all-in-one 目录**（包含 `list`、`libs/` 或 `glibc_aio/` 等）
- Docker 仅用于 `--dockerfile` 和默认的 `libc build`

`install.sh` 会按 `--glibc-dir` → `GLIBC_AIO_DIR` → 常见路径 → 交互询问的顺序查找；找不到会中止安装。

## 安装

```bash
git clone https://github.com/SceAce/Pwninit.git
cd Pwninit
./install.sh                         # 有 Cargo 时源码编译，否则下载 Release
./install.sh --source
./install.sh --release
./install.sh --binary ./pwninit
./install.sh --glibc-dir ~/glibc-all-in-one
```

默认安装到 `~/.local/bin/pwninit`，配置写入 `~/.config/pwninit/config.toml`。

卸载：

```bash
./uninstall.sh
./uninstall.sh --purge               # 同时删除配置、数据和缓存
```

## 交互模式

```bash
pwninit -i
```

提供带样式的菜单：`init / setup / patch / libc / doctor / backup / config / update`。

普通命令在交互式终端中也会增强：

- `pwninit libc install 2.35` 多个匹配时弹出模糊选择菜单，可输入关键字过滤
- 省略关键参数（版本、binary 等）时提示输入
- `pwninit patch ./chall` 未指定模式时选择 libc 切换方式
- `pwninit libc remove` 删除前确认
- 非交互环境保持确定性，不弹菜单

## 常用命令

```bash
# 初始化
pwninit init ./chall
pwninit init ./chall --no-checksec --no-exp
pwninit init ./chall --template ./exp.py.tpl --remote 127.0.0.1:8080

# 初始化 + 切换 libc
pwninit setup ./chall --libc ./libc.so.6

# 只切换 libc
pwninit patch ./chall --libc ./libc.so.6
pwninit patch ./chall --ld ./ld-linux-x86-64.so.2 --libc ./libc.so.6
pwninit patch ./chall --ld ./ld.so --libc ./libc.so.6 --extra ./libfoo.so --auto-missing
pwninit patch ./chall --libs-dir ./libs
pwninit patch ./chall --deb ./libc6_2.39-0ubuntu8.13_amd64.deb
pwninit patch ./chall --deb https://mirror.tuna.tsinghua.edu.cn/ubuntu/pool/main/g/glibc/libc6_2.39-0ubuntu8.13_amd64.deb
pwninit patch ./chall --dockerfile ./Dockerfile --context .
pwninit patch ./chall --glibc 2.39
pwninit patch ./chall --libc ./libc.so.6 --dry-run
pwninit patch ./chall --libc ./libc.so.6 --no-verify
```

诊断、备份、配置、更新：

```bash
pwninit doctor ./chall
pwninit backup list ./chall
pwninit backup restore ./chall
pwninit config show
pwninit config set glibc_root ~/glibc-all-in-one
pwninit config set proxy http://127.0.0.1:7897
pwninit update --check
pwninit update
```

## glibc 管理

```bash
pwninit libc mirror list
pwninit libc mirror update
pwninit libc list
pwninit libc search 2.39

pwninit libc install 2.39-0ubuntu8.13_amd64
pwninit libc install 2.39 --no-dbg --mirror tuna
pwninit libc installed
pwninit libc info 2.39
pwninit libc remove 2.35

pwninit libc identify ./libc.so.6
pwninit --offline libc identify ./libc.so.6

# 按泄露地址反查版本（libc.rip 默认开启）
pwninit libc search --symbol system=0x58750
pwninit libc search --symbol puts=0x80970 --symbol system=0x4f440 --tol 5
pwninit libc search --buildid 36332baa6d9a6dea0fc8a69c4fabb902da2741ed

# 本地搜索
pwninit libc symbols ./libc.so.6 system
pwninit libc symbols ./libc.so.6 '*exec*' --ends-with fa0
pwninit libc strings ./libc.so.6 '/bin/sh'
pwninit libc diff ./libc-a.so ./libc-b.so

# 编译 glibc
pwninit libc build 2.39 amd64
pwninit libc build 2.27 i686 --no-docker
```

所有命令的参数说明和真实示例都在 `--help` 中，例如：

```bash
pwninit libc search --help
pwninit patch --help
```

## 配置与路径

```text
~/.config/pwninit/config.toml
~/.local/share/pwninit
~/.cache/pwninit
```

常用全局参数：`--json`、`--offline`、`-i/--interactive`、`--debug`、`--quiet`、`--no-color`、`--config`、`--data-dir`、`--glibc-root`。

支持环境变量：`GLIBC_AIO_DIR`、`PWNINIT_PROXY`、`PWNINIT_OFFLINE`、`PWNINIT_DATA_DIR`、`PWNINIT_CACHE_DIR`、`PWNINIT_EXEC_PROBE`。

## 开发与发布

```bash
cargo build --release
cargo test
```

推送 `v*` tag 会触发 GitHub Actions 构建并发布：

```text
pwninit-linux-x86_64
pwninit-linux-x86_64.sha256
pwninit-linux-aarch64
pwninit-linux-aarch64.sha256
```

```bash
git tag v2.0.0
git push origin v2.0.0
```

手动上传 Release 资产示例：

```bash
gh release create v2.0.0 dist/pwninit-linux-x86_64 dist/pwninit-linux-x86_64.sha256 \
  --title "v2.0.0" --notes "pwninit v2.0.0"
```
