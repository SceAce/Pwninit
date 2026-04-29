# Pwninit

`pwninit` 是一个面向 CTF PWN 题目的初始化工具。它只提供一个命令：`pwninit`。

它主要解决这些事情：

- 给题目二进制添加执行权限。
- 运行 `checksec`，并在常见环境里自动 fallback。
- 生成可直接改的 `exp.py`。
- 把题目切换到指定 `ld/libc` 或指定依赖目录。
- 自动补齐部分缺失依赖库。
- 提供中文诊断、备份恢复和运行时验证。

## 安装

```bash
git clone <repo-url>
cd Pwninit
./install
```

安装脚本会询问：

- `pwninit` 安装目录，默认 `~/.local/bin`
- `glibc-all-in-one` 路径
- Ubuntu/Docker 缓存目录
- 默认代理
- 是否默认开启调试
- 是否自动写入 `PATH`

安装完成后检查：

```bash
pwninit --version
pwninit --help
```

`install` 默认使用符号链接安装：

```text
~/.local/bin/pwninit -> <repo>/bin/pwninit
```

因此仓库里的代码更新后，命令会立即使用新版本。安装脚本会删除历史 `~/.local/bin/clibc` 符号链接；如果它不是符号链接，会保守地保留并提示。

## 快速使用

### 只初始化题目

```bash
pwninit ./chall
```

会执行：

- `chmod +x ./chall`
- `checksec ./chall`
- 生成 `exp.py`

### 初始化并切换 libc

```bash
pwninit ./chall -W ./ld-linux-x86-64.so.2 ./libc.so.6
```

如果不想运行初始化步骤，只想 patch libc：

```bash
pwninit --only-libc ./chall -W ./ld-linux-x86-64.so.2 ./libc.so.6
```

### 交互式向导

如果不想记完整参数，可以使用向导：

```bash
pwninit --wizard ./chall
```

或短参数：

```bash
pwninit -i ./chall
```

向导会让你选择：

- 跳过 libc 切换
- 只给 libc，自动查找 ld
- 手动指定 ld + libc
- 扫描整个依赖目录
- Ubuntu 版本 / deb / libc 文件
- Dockerfile / libc 文件
- glibc-all-in-one 版本号

只想做 libc patch，也可以这样：

```bash
pwninit --only-libc ./chall
```

在真实终端里直接运行 `pwninit ./chall` 时，初始化结束后会询问是否进入 libc 切换向导；默认选择是不进入，避免脚本环境被意外卡住。

## 推荐模式

### 1. 题目给了完整 libs 目录

推荐用目录扫描模式：

```bash
pwninit ./chall -M ./libs
```

这个模式会：

- 复制整个依赖目录到题目旁边的 `./libs`
- 自动寻找目录里的 `ld` 和 `libc`
- 把 `RPATH` 设置为覆盖 `libs` 下所有包含 `.so*` 的子目录
- 自动补齐常见 SONAME 链接，例如 `libseccomp.so.2`

这适合依赖库很多、目录层级复杂的题目。

### 2. 题目只给了 ld 和 libc

```bash
pwninit ./chall -W ./ld-linux-x86-64.so.2 ./libc.so.6
```

如果顺序写反，例如：

```bash
pwninit ./chall -W ./libc.so.6 ./ld-linux-x86-64.so.2
```

工具会自动识别并修正为 `<ld> <libc>`，同时给出中文提示。

### 3. 题目只给了 libc

```bash
pwninit ./chall --libc ./libc.so.6
```

或者直接传 libc 文件：

```bash
pwninit ./chall ./libc-2.35.so
```

工具会从 `glibc-all-in-one/libs` 中按 libc 版本和架构查找对应 `ld`，然后复制 `ld/libc` 到当前题目的 `./libs` 并完成 patch。

如果同一个 libc 版本匹配到多个目录，交互终端会列出候选让你选择。脚本或非交互环境下会默认选择第一个，并提示你如何显式指定。

按序号选择第二个候选：

```bash
pwninit ./chall --libc ./libc.so.6 --libc-index 2
```

按版本或目录片段选择：

```bash
pwninit ./chall --libc ./libc.so.6 --libc-version 2.35-0ubuntu3.8
```

直接传 libc 文件时也可以指定：

```bash
pwninit ./chall ./libc.so.6 --libc-index 3
```

### 4. 需要自动补齐缺失库

```bash
pwninit ./chall -W --auto-missing ./ld-linux-x86-64.so.2 ./libc.so.6
```

自动补齐策略：

- 先根据当前 libc 推断 glibc 版本和架构。
- 优先在 `glibc-all-in-one/libs/<version>_<arch>` 中查找缺失库。
- 找到后直接复制到当前题目的 `./libs`。
- 找不到时，再走 Ubuntu 索引、包名猜测、apt Docker fallback。
- 下载成功后，会尝试把新库写回对应的 `glibc-all-in-one` libc 目录，后续同版本题目可复用。

### 5. 使用 Ubuntu 包

```bash
pwninit ./chall -U 2.39
```

也可以直接传本地 deb、官方 deb URL，或传一个本地 `libc/ld` ELF 文件让工具自动识别版本：

```bash
pwninit ./chall -U ./libc.so.6
```

### 6. 使用 Dockerfile

```bash
pwninit ./chall -D ./Dockerfile
```

也可以传本地 `libc/ld` ELF 文件，让工具推断 Ubuntu suite 并生成临时 Dockerfile：

```bash
pwninit ./chall -D ./libc.so.6
```

## 备份与恢复

每次执行 libc patch 前，工具都会创建时间戳备份：

```text
.pwninit-backups/chall.<time>.bak
.pwninit-backups/chall.<time>.meta
```

列出备份：

```bash
pwninit --list-backups ./chall
```

恢复最近一次备份：

```bash
pwninit --restore ./chall
```

当前版本不会在每次 patch 前自动恢复旧 `chall.bak`，避免多次运行时把状态回滚到意外版本。

## 诊断

如果 patch 后不能运行：

```bash
pwninit --doctor ./chall
```

诊断输出为中文，会检查：

- 当前 `pwninit` 路径
- ELF 解释器
- `RPATH`
- 挂载选项，例如 `noexec`
- `ldd` 结果
- 2 秒执行探针

执行探针会识别常见问题：

- 解释器不存在
- 解释器没有执行权限
- 当前文件系统禁止执行
- 依赖库缺失
- 程序启动后段错误

如果题目程序本来就会立即崩溃、等待输入或有副作用，可以关闭探针：

```bash
PWNINIT_EXEC_PROBE=0 pwninit ./chall -W ./ld-linux-x86-64.so.2 ./libc.so.6
```

## 配置

配置读取优先级：

1. `etc/pwninit.conf`
2. 历史兼容配置：`etc/clibc.conf`、`~/.config/clibc/config`
3. `~/.config/pwninit/config`
4. `PWNINIT_CONF` 指定的配置文件

配置文件只支持安全的 `KEY=VALUE` 格式，不会执行 shell 代码。未知配置项会被忽略。

常用配置项：

```bash
GLIBC_AIO_DIR=/home/source/CTF_PWN/tools/glibc-all-in-one
PWNINIT_UBUNTU_CACHE_DIR=/home/source/CTF_PWN/tools/glibc-all-in-one/Ubuntu_Download
PWNINIT_DOCKER_CACHE_DIR=/home/source/CTF_PWN/tools/glibc-all-in-one/Docker_Download
PWNINIT_PROXY=http://127.0.0.1:7897
PWNINIT_DEBUG=0
PWNINIT_EXEC_PROBE=1
PWNINIT_TWO_AUTO_RESOLVE=0
```

旧的 `CLIBC_*` 配置名仍会读取，方便已有环境过渡；新配置请统一使用 `PWNINIT_*`。

## 环境变量

调试输出：

```bash
PWNINIT_DEBUG=1 pwninit ./chall -W ./ld-linux-x86-64.so.2 ./libc.so.6
```

代理：

```bash
PWNINIT_PROXY=http://127.0.0.1:7897 pwninit ./chall -U 2.39
```

关闭执行探针：

```bash
PWNINIT_EXEC_PROBE=0 pwninit ./chall -W ./ld-linux-x86-64.so.2 ./libc.so.6
```

让 `-W` 默认自动补齐缺失库：

```bash
PWNINIT_TWO_AUTO_RESOLVE=1 pwninit ./chall -W ./ld-linux-x86-64.so.2 ./libc.so.6
```

## 依赖

基础依赖：

- `bash`
- `file`
- `patchelf`
- `ldd`
- `realpath`
- `readelf`
- `strings`
- `find`
- `timeout`

按模式额外依赖：

- Ubuntu 模式：`dpkg-deb`，以及 `curl` 或 `wget`
- Docker 模式：`docker`
- checksec 输出：`checksec`、`pwn checksec` 或 Python `pwnlib`

## 常见问题

### `-W` 的 ld/libc 顺序写反了怎么办？

现在会自动识别并修正。推荐仍然按标准顺序写：

```bash
pwninit ./chall -W ./ld-linux-x86-64.so.2 ./libc.so.6
```

如果你写成：

```bash
pwninit ./chall -W ./libc.so.6 ./ld-linux-x86-64.so.2
```

工具会提示顺序疑似写反，并自动调整。

### `ldd` 正常，但直接运行 `Permission denied`

常见原因：

- patch 后的解释器没有执行权限
- 题目目录所在文件系统以 `noexec` 挂载
- 解释器路径不存在

先运行：

```bash
pwninit --doctor ./chall
```

### patch 后程序段错误

如果 `pwninit` 提示执行探针发现程序异常退出，通常不是权限问题，而是：

- 题目本身会崩溃
- libc 和题目需求不匹配
- 缺少额外依赖库
- `DT_NEEDED` 中带路径，绕过了 `RPATH`

可以先检查：

```bash
ldd ./chall
readelf -d ./chall | grep NEEDED
```

如果 `NEEDED` 中出现 `./libc.so.6` 这类带路径条目，可以修正为普通 soname：

```bash
patchelf --replace-needed ./libc.so.6 libc.so.6 ./chall
```

### `checksec` 命令不存在

`pwninit` 会按顺序尝试：

1. `checksec`
2. `pwn checksec`
3. `python -m pwnlib.commandline.checksec`
4. Python `pwnlib.ELF(...).checksec()`

如果都不可用，只会跳过 checksec，不影响后续初始化。

### Ubuntu 下载慢

配置代理：

```bash
PWNINIT_PROXY=http://127.0.0.1:7897 pwninit ./chall -U 2.39
```

下载后的包会缓存到 `PWNINIT_UBUNTU_CACHE_DIR`，同版本后续可复用。

### Docker 构建中断

如果 Docker 报 `Canceled: context canceled`，通常是构建过程中被中断。可以加调试输出重跑：

```bash
pwninit --debug --only-libc ./chall -D ./Dockerfile
```

## 自测

运行 smoke 测试：

```bash
tests/smoke.sh
```

包含 Docker 测试：

```bash
PWNINIT_TEST_DOCKER=1 tests/smoke.sh
```

当前测试覆盖：

- `--help` 和 `--version`
- 安全配置解析
- `-W` 两文件模式
- `-W` 参数顺序写反自动纠正
- 交互式向导
- 非交互初始化不会被向导卡住
- 旧错误软链接修复
- loader 权限修复
- 单 libc 模式
- 单 libc 多候选时按序号/版本选择
- 目录扫描模式
- 多层依赖目录 RPATH
- 自动补齐缺失库
- Ubuntu 包模式
- glibc-all-in-one 模式
- 备份恢复
- `--doctor`
- 执行探针识别段错误

## 卸载

```bash
./uninstall
```

卸载脚本会移除 `pwninit` 符号链接和 pwninit 配置，并清理历史 clibc 配置路径。
