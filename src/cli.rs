use crate::backup;
use crate::config::Config;
use crate::doctor::{doctor, DoctorOptions};
use crate::elf;
use crate::glibc_aio::{self, build, InstallOptions};
use crate::init::{init_binary, setup, InitOptions};
use crate::interact;
use crate::interactive;
use crate::libc;
use crate::output::Ui;
use crate::patch::{patch_binary, PatchOptions};
use crate::update;
use anyhow::{anyhow, bail, Result};
use clap::{Args, CommandFactory, Parser, Subcommand};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

#[derive(Parser, Debug)]
#[command(
    name = "pwninit",
    version,
    about = "CTF pwn challenge initializer and glibc toolkit",
    after_help = r#"常用示例:
  pwninit -i                                      # 进入交互式菜单
  pwninit init ./chall                            # 初始化题目
  pwninit patch ./chall --libc ./libc.so.6        # 只切换 libc
  pwninit setup ./chall --libc ./libc.so.6        # 初始化 + 切换 libc
  pwninit libc search 2.39                        # 搜索可用 glibc 版本
  pwninit libc install 2.39                       # 下载 glibc（多候选时交互选择）
  pwninit libc search --symbol system=0x58750     # 按符号地址反查版本
  pwninit doctor ./chall                          # 诊断 patch 后的二进制
  pwninit --json libc installed                   # JSON 输出

全局选项可放在子命令前后:
  pwninit --offline libc identify ./libc.so.6
  pwninit libc list --json --glibc-root ~/glibc-all-in-one

提示:
  在交互式终端中省略关键参数（如 version、BINARY）会进入提示/选择模式；
  管道或脚本环境中不会弹出菜单，请显式提供参数或使用 --select N。"#
)]
pub struct Cli {
    /// 以 JSON 格式输出（查询类命令支持）
    #[arg(long, global = true)]
    pub json: bool,
    /// 离线模式：不访问 libc.rip 和下载镜像
    #[arg(long, global = true)]
    pub offline: bool,
    /// 进入交互式菜单模式（TUI/CLI 风格，支持模糊过滤）
    #[arg(short = 'i', long, global = true)]
    pub interactive: bool,
    /// 增加日志详细度（可重复使用 -vv）
    #[arg(short = 'v', long, global = true, action = clap::ArgAction::Count)]
    pub verbose: u8,
    /// 输出调试日志
    #[arg(long, global = true)]
    pub debug: bool,
    /// 静默模式，只输出必要信息
    #[arg(long, global = true)]
    pub quiet: bool,
    /// 禁用彩色输出
    #[arg(long, global = true)]
    pub no_color: bool,
    /// 指定配置文件路径（默认 ~/.config/pwninit/config.toml）
    #[arg(long, global = true, value_name = "PATH")]
    pub config: Option<PathBuf>,
    /// 指定数据目录（默认 ~/.local/share/pwninit）
    #[arg(long, global = true, value_name = "DIR")]
    pub data_dir: Option<PathBuf>,
    /// 指定 glibc-all-in-one 目录（覆盖配置文件）
    #[arg(long = "glibc-root", global = true, value_name = "DIR")]
    pub glibc_root: Option<PathBuf>,

    #[command(subcommand)]
    pub command: Option<Commands>,
}

#[derive(Subcommand, Debug)]
pub enum Commands {
    /// 初始化二进制：权限、checksec、exp.py
    Init(InitArgs),
    /// 切换 ld/libc/依赖库并验证
    Patch(PatchArgs),
    /// init + patch 一键完成
    Setup(SetupArgs),
    /// glibc 管理：镜像、下载、搜索、识别、比对、编译
    #[command(after_help = r#"示例:
  pwninit libc mirror list
  pwninit libc mirror update
  pwninit libc list
  pwninit libc search 2.39
  pwninit libc install 2.39-0ubuntu8.13_amd64
  pwninit libc installed
  pwninit libc info 2.39
  pwninit libc identify ./libc.so.6
  pwninit libc symbols 2.39 system
  pwninit libc strings 2.39 '/bin/sh'
  pwninit libc diff ./libc-a.so ./libc-b.so
  pwninit libc build 2.39 amd64
  pwninit libc remove 2.35

每个子命令还有更详细的示例，例如:
  pwninit libc search --help
  pwninit libc install --help"#)]
    Libc {
        #[command(subcommand)]
        command: LibcCommands,
    },
    /// 诊断 patch 后的二进制
    Doctor(DoctorArgs),
    /// 备份列表与恢复
    #[command(after_help = r#"示例:
  pwninit backup list ./chall
  pwninit backup restore ./chall
  pwninit backup restore ./chall --backup chall.20261218-000328-3353130.bak
  pwninit --json backup list ./chall"#)]
    Backup {
        #[command(subcommand)]
        command: BackupCommands,
    },
    /// 查看/修改配置
    #[command(after_help = r#"示例:
  pwninit config show
  pwninit config path
  pwninit config set glibc_root ~/glibc-all-in-one
  pwninit config set proxy http://127.0.0.1:7897
  pwninit --json config show"#)]
    Config {
        #[command(subcommand)]
        command: ConfigCommands,
    },
    /// 检查或执行自更新
    Update(UpdateArgs),
    /// 显示版本和路径信息
    #[command(after_help = r#"示例:
  pwninit version
  pwninit --json version
  pwninit version --config ./my-config.toml"#)]
    Version,
}

#[derive(Args, Debug, Clone)]
pub struct InitFlags {
    /// 跳过 checksec 检查
    #[arg(long)]
    pub no_checksec: bool,
    /// 不生成 exp.py
    #[arg(long)]
    pub no_exp: bool,
    /// 如果 exp.py 已存在则覆盖
    #[arg(long)]
    pub force_exp: bool,
    /// 指定自定义 exp.py 模板路径
    #[arg(long, value_name = "TEMPLATE")]
    pub template: Option<PathBuf>,
    /// 写入 exp.py 的远程地址，格式 host:port
    #[arg(long, value_name = "HOST:PORT")]
    pub remote: Option<String>,
}

impl InitFlags {
    fn to_options(&self) -> InitOptions {
        InitOptions {
            no_checksec: self.no_checksec,
            no_exp: self.no_exp,
            force_exp: self.force_exp,
            template: self.template.clone(),
            remote: self.remote.clone(),
        }
    }
}

#[derive(Args, Debug)]
#[command(after_help = r#"示例:
  pwninit init ./chall
  pwninit init ./chall --no-checksec
  pwninit init ./chall --no-exp
  pwninit init ./chall --force-exp
  pwninit init ./chall --template ./exp_template.py
  pwninit init ./chall --remote 127.0.0.1:8080
  pwninit --json init ./chall
  pwninit init                      # 交互式终端中提示输入 binary 路径"#)]
pub struct InitArgs {
    /// 目标二进制文件路径（交互式终端中可省略）
    #[arg(value_name = "BINARY")]
    pub binary: Option<PathBuf>,
    #[command(flatten)]
    pub flags: InitFlags,
}

#[derive(Args, Debug, Clone)]
pub struct PatchFlags {
    /// 手动指定动态解释器 ld 文件（必须配合 --libc）
    #[arg(long, value_name = "LD")]
    pub ld: Option<PathBuf>,
    /// 指定 libc 文件；只给 --libc 时自动识别版本并查找/下载匹配的 ld 和依赖
    #[arg(long, value_name = "LIBC")]
    pub libc: Option<PathBuf>,
    /// 额外复制到 libs/ 的共享库（可重复指定）
    #[arg(long = "extra", value_name = "LIB")]
    pub extra: Vec<PathBuf>,
    /// 扫描并复制整个依赖目录到题目 libs/
    #[arg(long = "libs-dir", value_name = "DIR")]
    pub libs_dir: Option<PathBuf>,
    /// 从 .deb 文件路径或 URL 解包 libc/ld
    #[arg(long, value_name = "PATH_OR_URL")]
    pub deb: Option<String>,
    /// 从 Dockerfile 构建的镜像中提取依赖库
    #[arg(long, value_name = "DOCKERFILE")]
    pub dockerfile: Option<PathBuf>,
    /// Docker build context（默认使用 Dockerfile 所在目录）
    #[arg(long, value_name = "DIR")]
    pub context: Option<PathBuf>,
    /// 使用 glibc-aio 版本 ID 或模糊版本；未安装时自动下载
    #[arg(long, value_name = "VERSION_OR_ID")]
    pub glibc: Option<String>,
    /// 匹配到多个候选时选择第 N 个（从 1 开始）
    #[arg(long, value_name = "N")]
    pub select: Option<usize>,
    /// 在多个候选目录中按关键字筛选
    #[arg(long = "match", value_name = "KEYWORD")]
    pub r#match: Option<String>,
    /// 自动补齐 ELF 缺失的依赖库
    #[arg(long)]
    pub auto_missing: bool,
    /// 关闭配置中默认开启的自动补齐
    #[arg(long)]
    pub no_auto_missing: bool,
    /// patch 前不创建备份
    #[arg(long)]
    pub no_backup: bool,
    /// 只预览计划，不修改文件
    #[arg(long)]
    pub dry_run: bool,
    /// 跳过 ldd 和 2 秒执行探针验证
    #[arg(long)]
    pub no_verify: bool,
    /// 自定义 RPATH（覆盖默认的 $ORIGIN/libs...）
    #[arg(long, value_name = "RPATH")]
    pub rpath: Option<String>,
}

impl PatchFlags {
    fn to_options(&self, cfg: &Config) -> PatchOptions {
        let auto_missing = if self.no_auto_missing {
            false
        } else if self.auto_missing {
            true
        } else {
            cfg.auto_missing
        };
        PatchOptions {
            ld: self.ld.clone(),
            libc: self.libc.clone(),
            extra: self.extra.clone(),
            libs_dir: self.libs_dir.clone(),
            deb: self.deb.clone(),
            dockerfile: self.dockerfile.clone(),
            context: self.context.clone(),
            glibc: self.glibc.clone(),
            select: self.select,
            r#match: self.r#match.clone(),
            auto_missing,
            backup: !self.no_backup,
            dry_run: self.dry_run,
            verify: !self.no_verify,
            rpath: self.rpath.clone(),
        }
    }
}

#[derive(Args, Debug)]
#[command(after_help = r#"示例:
  pwninit patch ./chall --libc ./libc.so.6
  pwninit patch ./chall --ld ./ld-linux-x86-64.so.2 --libc ./libc.so.6
  pwninit patch ./chall --ld ./ld.so --libc ./libc.so.6 --extra ./libfoo.so --auto-missing
  pwninit patch ./chall --libs-dir ./libs
  pwninit patch ./chall --deb ./libc6_2.39-0ubuntu8.13_amd64.deb
  pwninit patch ./chall --deb https://mirror.tuna.tsinghua.edu.cn/ubuntu/pool/main/g/glibc/libc6_2.39-0ubuntu8.13_amd64.deb
  pwninit patch ./chall --dockerfile ./Dockerfile --context .
  pwninit patch ./chall --glibc 2.39
  pwninit patch ./chall --glibc 2.39-0ubuntu8.13_amd64 --select 1
  pwninit patch ./chall --libc ./libc.so.6 --auto-missing
  pwninit patch ./chall --libc ./libc.so.6 --dry-run
  pwninit patch ./chall --libc ./libc.so.6 --no-verify

说明:
  1. 一次只能在 --ld/--libc、--libs-dir、--deb、--dockerfile、--glibc 中选一种模式。
  2. 只写 --libc 时会先识别 libc 版本，再在本地或镜像中查找/下载对应 glibc。
  3. 交互式终端中执行 `pwninit patch ./chall` 会弹出模式选择菜单。"#)]
pub struct PatchArgs {
    /// 目标二进制文件路径（交互式终端中可省略）
    #[arg(value_name = "BINARY")]
    pub binary: Option<PathBuf>,
    #[command(flatten)]
    pub flags: PatchFlags,
}

#[derive(Args, Debug)]
#[command(after_help = r#"示例:
  pwninit setup ./chall --libc ./libc.so.6
  pwninit setup ./chall --ld ./ld-linux-x86-64.so.2 --libc ./libc.so.6
  pwninit setup ./chall --libs-dir ./libs --no-checksec
  pwninit setup ./chall --glibc 2.39
  pwninit setup ./chall --dockerfile ./Dockerfile --context .
  pwninit setup ./chall --libc ./libc.so.6 --no-exp --force-exp
  pwninit setup ./chall                    # 只初始化；交互式终端会询问是否切换 libc

等价于依次执行 `pwninit init` 和 `pwninit patch`，参数分别与两个子命令一致。"#)]
pub struct SetupArgs {
    /// 目标二进制文件路径（交互式终端中可省略）
    #[arg(value_name = "BINARY")]
    pub binary: Option<PathBuf>,
    #[command(flatten)]
    pub init: InitFlags,
    #[command(flatten)]
    pub patch: PatchFlags,
}

#[derive(Subcommand, Debug)]
pub enum LibcCommands {
    /// 镜像源管理：列出或更新可用 glibc 包列表
    #[command(after_help = r#"示例:
  pwninit libc mirror list
  pwninit --json libc mirror list
  pwninit libc mirror update
  pwninit --glibc-root ~/glibc-all-in-one libc mirror update"#)]
    Mirror {
        #[command(subcommand)]
        action: MirrorCommands,
    },
    /// 显示可用 glibc 版本
    #[command(after_help = r#"示例:
  pwninit libc list
  pwninit libc list --installed
  pwninit --json libc list | jq '.[0:5]'
  pwninit libc list --glibc-root ~/glibc-all-in-one"#)]
    List {
        /// 显示本地已安装版本，而不是远程列表
        #[arg(long)]
        installed: bool,
    },
    /// 搜索版本 / 在线符号反查 / 本地符号或字符串搜索
    #[command(
        long_about = r#"搜索版本 / 在线符号反查 / 本地符号或字符串搜索

三种使用模式:
  1. 版本搜索:   pwninit libc search <QUERY>
     从 glibc-all-in-one 的 list 中按精确/子串/模糊匹配查找版本。
  2. 在线反查:   pwninit libc search --symbol <NAME=0xADDR> ... [--tol N]
                 pwninit libc search --buildid <BUILDID>
     默认查询 libc.rip；同时也会查询本地 symdb（下载过的 libc 自动建索引）。
     加 --offline 可只查本地。
  3. 本地搜索:   pwninit libc search --libc <FILE_OR_ID> --symbol <PATTERN>
                 pwninit libc search --libc <FILE_OR_ID> --str <REGEX>
     直接在指定 libc 文件或已安装版本中搜索符号、字符串或地址末位。"#,
        after_help = r#"示例:
  # 1) 搜索可用版本（支持模糊匹配）
  pwninit libc search 2.39
  pwninit libc search 235
  pwninit --json libc search 2.39

  # 2) 按泄露地址在线反查 glibc 版本（libc.rip 默认开启）
  pwninit libc search --symbol system=0x58750
  pwninit libc search --symbol puts=0x80970 --symbol system=0x4f440 --tol 5
  pwninit libc search --buildid 36332baa6d9a6dea0fc8a69c4fabb902da2741ed
  pwninit --offline libc search --symbol system=0x58750

  # 3) 在本地 libc 文件中搜索符号 / 字符串
  pwninit libc search --libc ./libc.so.6 --symbol system
  pwninit libc search --libc ./libc.so.6 --symbol '*exec*'
  pwninit libc search --libc ./libc.so.6 --symbol '*exec*' --ends-with fa0
  pwninit libc search --libc ./libc.so.6 --symbol system --ends-with 750
  pwninit libc search --libc ./libc.so.6 --str '/bin/sh'
  pwninit libc search --libc 2.39 --symbol system
  pwninit --json libc search --libc ./libc.so.6 --symbol system

参数说明:
  --symbol 在线模式格式: NAME=0xADDR，可重复指定多个符号（AND 查询）
  --symbol 本地模式格式: 符号名或 glob（如 system、*exec*），可重复
  --ends-with: 十六进制末位过滤，例如 fa0 匹配末 12 位，80 匹配末 1 字节
  --tol: 仅用于本地 symdb 的地址容差（字节）"#
    )]
    Search {
        /// 版本关键字（如 2.39、2.35-i386），支持模糊匹配
        #[arg(value_name = "QUERY")]
        query: Option<String>,
        /// 本地搜索目标：libc 文件路径，或已安装版本 ID / 关键字
        #[arg(long, value_name = "FILE_OR_ID")]
        libc: Option<String>,
        /// 在线反查符号：NAME=0xADDR；本地搜索：符号名或 glob（可重复）
        #[arg(long, value_name = "NAME=0xADDR|PATTERN")]
        symbol: Vec<String>,
        /// 按 BuildID 在线查询 libc.rip
        #[arg(long, value_name = "BUILDID")]
        buildid: Option<String>,
        /// 本地符号索引匹配的地址容差（字节，默认 0）
        #[arg(long, default_value_t = 0, value_name = "BYTES")]
        tol: u64,
        /// 地址末位过滤（十六进制，如 fa0 或 750）
        #[arg(long = "ends-with", value_name = "HEX")]
        ends_with: Option<String>,
        /// 本地搜索字符串的正则表达式（在 .rodata/.data 中搜索，如 /bin/sh）
        #[arg(long = "str", value_name = "REGEX")]
        str_pattern: Option<String>,
        /// 匹配多个已安装候选时选择第 N 个（从 1 开始）
        #[arg(long, value_name = "N")]
        select: Option<usize>,
    },
    /// 安装 glibc 版本（含 debug symbols）
    #[command(after_help = r#"示例:
  pwninit libc install 2.39-0ubuntu8.13_amd64
  pwninit libc install 2.39                    # 多个候选时交互选择
  pwninit libc install 2.35 --no-dbg
  pwninit libc install 2.39 --mirror tuna
  pwninit libc install 2.39 --no-dbg --keep-deb
  pwninit libc install 2.39 --select 2
  pwninit libc install                         # 交互式输入版本/选择

说明:
  下载后解包到 <glibc-root>/libs/<ID>/，并自动建立符号索引与指纹索引。
  交互式终端中匹配到多个包时会显示可输入关键字过滤的选择菜单。"#)]
    Install {
        /// glibc 版本 ID、模糊版本或关键字（交互式终端中可省略）
        #[arg(value_name = "ID_OR_QUERY")]
        id: Option<String>,
        /// 只从指定镜像下载：tuna / ustc / ubuntu-archive / old-releases
        #[arg(long, value_name = "MIRROR")]
        mirror: Option<String>,
        /// 不下载 libc6-dbg 调试符号包
        #[arg(long)]
        no_dbg: bool,
        /// 保留下载的 .deb 文件到 <glibc-root>/debs
        #[arg(long)]
        keep_deb: bool,
        /// 匹配多个版本时选择第 N 个（从 1 开始）
        #[arg(long, value_name = "N")]
        select: Option<usize>,
    },
    /// 列出本地已安装 glibc
    #[command(after_help = r#"示例:
  pwninit libc installed
  pwninit --json libc installed | jq -r '.[]'
  pwninit libc list --installed"#)]
    Installed,
    /// 查看已安装 glibc 信息（文件路径、ld、libc、架构、占用空间）
    #[command(after_help = r#"示例:
  pwninit libc info 2.39-0ubuntu8.13_amd64
  pwninit libc info 2.39
  pwninit libc info 2.3 --select 2
  pwninit --json libc info 2.39"#)]
    Info {
        /// 已安装版本 ID 或关键字（交互式终端中可省略）
        #[arg(value_name = "TARGET")]
        target: Option<String>,
        /// 匹配多个已安装版本时选择第 N 个（从 1 开始）
        #[arg(long, value_name = "N")]
        select: Option<usize>,
    },
    /// 删除本地已安装 glibc
    #[command(after_help = r#"示例:
  pwninit libc remove 2.39-0ubuntu8.13_amd64
  pwninit libc remove 2.35
  pwninit libc remove 2.3 --select 2

说明:
  交互式终端中删除前会要求确认；非交互环境直接执行删除。"#)]
    Remove {
        /// 已安装版本 ID 或关键字（交互式终端中可省略）
        #[arg(value_name = "TARGET")]
        target: Option<String>,
        /// 匹配多个已安装版本时选择第 N 个（从 1 开始）
        #[arg(long, value_name = "N")]
        select: Option<usize>,
    },
    /// 导入已有 glibc-all-in-one 目录并建立本地索引
    #[command(after_help = r#"示例:
  pwninit libc import ~/glibc-all-in-one
  pwninit libc import /opt/glibc-all-in-one
  pwninit --json libc import ~/glibc-all-in-one"#)]
    Import {
        /// glibc-all-in-one 安装目录（交互式终端中可省略）
        #[arg(value_name = "ROOT")]
        root: Option<PathBuf>,
    },
    /// 识别未知 libc 版本（默认启用 libc.rip）
    #[command(after_help = r#"示例:
  pwninit libc identify ./libc.so.6
  pwninit --offline libc identify ./libc.so.6
  pwninit --json libc identify ./libc.so.6
  pwninit libc identify ./chall_libs/libc.so.6

说明:
  默认先用 BuildID 查询 libc.rip；失败后查本地指纹库；
  再失败则扫描本地已安装的 glibc 目录。"#)]
    Identify {
        /// libc 文件路径（交互式终端中可省略）
        #[arg(value_name = "LIBC")]
        libc: Option<PathBuf>,
        /// 跳过 libc.rip 在线查询，只使用本地指纹/扫描
        #[arg(long)]
        offline: bool,
    },
    /// 查找 libc 符号（支持 glob 和地址末位过滤）
    #[command(after_help = r#"示例:
  pwninit libc symbols ./libc.so.6 system
  pwninit libc symbols ./libc.so.6 '*exec*'
  pwninit libc symbols 2.39 system
  pwninit libc symbols 2.39 '*exec*' --ends-with fa0
  pwninit --json libc symbols ./libc.so.6 system

参数说明:
  TARGET 可以是 libc 文件路径，也可以是已安装版本 ID / 关键字
  PATTERN 省略时列出所有符号；支持 * 和 ? 通配符
  --ends-with 按地址末位十六进制过滤，例如 fa0 匹配末 12 位"#)]
    Symbols {
        /// libc 文件路径或已安装版本 ID / 关键字（交互式终端中可省略）
        #[arg(value_name = "TARGET")]
        target: Option<String>,
        /// 符号名或 glob 通配符（如 system 或 *exec*）
        #[arg(value_name = "PATTERN")]
        pattern: Option<String>,
        /// 地址末位过滤（十六进制，如 fa0）
        #[arg(long = "ends-with", value_name = "HEX")]
        ends_with: Option<String>,
        /// 匹配多个已安装版本时选择第 N 个（从 1 开始）
        #[arg(long, value_name = "N")]
        select: Option<usize>,
    },
    /// 搜索 libc 字符串（.rodata/.data 正则匹配）
    #[command(after_help = r#"示例:
  pwninit libc strings ./libc.so.6 '/bin/sh'
  pwninit libc strings 2.39 '/bin/sh'
  pwninit libc strings ./libc.so.6 '^/bin/.*sh$'
  pwninit --json libc strings ./libc.so.6 '/bin/sh'

参数说明:
  TARGET 可以是 libc 文件路径，也可以是已安装版本 ID / 关键字
  PATTERN 是正则表达式，在 .rodata 和 .data 段中匹配"#)]
    Strings {
        /// libc 文件路径或已安装版本 ID / 关键字（交互式终端中可省略）
        #[arg(value_name = "TARGET")]
        target: Option<String>,
        /// 字符串正则表达式（如 /bin/sh）
        #[arg(value_name = "REGEX")]
        pattern: Option<String>,
        /// 匹配多个已安装版本时选择第 N 个（从 1 开始）
        #[arg(long, value_name = "N")]
        select: Option<usize>,
    },
    /// 比对两个 libc：符号增删、偏移变化、安全属性差异
    #[command(after_help = r#"示例:
  pwninit libc diff ./libc-a.so ./libc-b.so
  pwninit libc diff 2.31 2.35
  pwninit --json libc diff ./libc-a.so ./libc-b.so

参数说明:
  每个参数可以是 libc 文件路径，也可以是已安装版本 ID / 关键字"#)]
    Diff {
        /// 第一个 libc 文件路径或已安装版本（交互式终端中可省略）
        #[arg(value_name = "A")]
        a: Option<String>,
        /// 第二个 libc 文件路径或已安装版本（交互式终端中可省略）
        #[arg(value_name = "B")]
        b: Option<String>,
    },
    /// 从源码编译 glibc（Docker 或宿主机）
    #[command(after_help = r#"示例:
  pwninit libc build 2.39 amd64
  pwninit libc build 2.27 i686
  pwninit libc build 2.39 amd64 --image ubuntu:22.04
  pwninit libc build 2.39 amd64 --prefix /tmp/glibc-out
  pwninit libc build 2.29 amd64 --no-docker

参数说明:
  VERSION 例如 2.27、2.29、2.39；ARCH 支持 amd64 / i686
  默认根据版本自动选择 Ubuntu Docker 镜像；无 Docker 时回退宿主机编译
  默认输出目录: ~/.local/share/pwninit/build/<VERSION>/<ARCH>"#)]
    Build {
        /// glibc 版本（如 2.39；交互式终端中可省略）
        #[arg(value_name = "VERSION")]
        version: Option<String>,
        /// 目标架构：amd64 或 i686（交互式终端中可省略）
        #[arg(value_name = "ARCH")]
        arch: Option<String>,
        /// 指定 Docker 镜像（覆盖自动映射，例如 ubuntu:22.04）
        #[arg(long, value_name = "IMAGE")]
        image: Option<String>,
        /// 指定编译输出目录（默认 ~/.local/share/pwninit/build/<VER>/<ARCH>）
        #[arg(long, value_name = "DIR")]
        prefix: Option<PathBuf>,
        /// 强制在宿主机编译，不使用 Docker
        #[arg(long)]
        no_docker: bool,
    },
}

#[derive(Subcommand, Debug)]
pub enum MirrorCommands {
    /// 列出所有镜像源及其类型（regular / fallback）
    #[command(after_help = r#"示例:
  pwninit libc mirror list
  pwninit --json libc mirror list"#)]
    List,
    /// 从镜像源拉取可用 glibc 包列表并写入 <glibc-root>/list
    #[command(after_help = r#"示例:
  pwninit libc mirror update
  pwninit libc mirror update --glibc-root ~/glibc-all-in-one"#)]
    Update,
}

#[derive(Args, Debug)]
#[command(after_help = r#"示例:
  pwninit doctor ./chall
  pwninit doctor ./chall --no-probe
  pwninit doctor ./chall --probe-timeout 5
  pwninit --json doctor ./chall

诊断内容:
  解释器是否存在及可执行、RPATH/RUNPATH、noexec 挂载、ldd 缺失依赖、运行探针"#)]
pub struct DoctorArgs {
    /// 要诊断的二进制文件路径（交互式终端中可省略）
    #[arg(value_name = "BINARY")]
    pub binary: Option<PathBuf>,
    /// 跳过 2 秒执行探针
    #[arg(long)]
    pub no_probe: bool,
    /// 执行探针超时时间（秒，默认 2）
    #[arg(long, value_name = "SECONDS")]
    pub probe_timeout: Option<u64>,
}

#[derive(Subcommand, Debug)]
pub enum BackupCommands {
    /// 列出某个二进制的所有备份
    #[command(after_help = r#"示例:
  pwninit backup list ./chall
  pwninit --json backup list ./chall"#)]
    List {
        /// 目标二进制文件路径（交互式终端中可省略）
        #[arg(value_name = "BINARY")]
        binary: Option<PathBuf>,
    },
    /// 恢复二进制备份（默认恢复最近一次）
    #[command(after_help = r#"示例:
  pwninit backup restore ./chall
  pwninit backup restore ./chall --backup chall.20261218-000328-3353130.bak
  pwninit backup restore ./chall --backup /path/to/custom.bak

说明:
  备份默认位于二进制目录的 .pwninit-backups/ 下；
  交互式菜单 `pwninit -i` 中可从备份列表里选择。"#)]
    Restore {
        /// 目标二进制文件路径（交互式终端中可省略）
        #[arg(value_name = "BINARY")]
        binary: Option<PathBuf>,
        /// 指定备份文件名或路径（省略则恢复最近一次）
        #[arg(long, value_name = "FILE")]
        backup: Option<String>,
    },
}

#[derive(Subcommand, Debug)]
pub enum ConfigCommands {
    /// 显示当前配置、路径和运行选项
    #[command(after_help = r#"示例:
  pwninit config show
  pwninit --json config show
  pwninit config show --config ./my-config.toml"#)]
    Show,
    /// 显示配置文件路径
    #[command(after_help = r#"示例:
  pwninit config path
  pwninit --json config path"#)]
    Path,
    /// 修改配置项并写回 ~/.config/pwninit/config.toml
    #[command(after_help = r#"示例:
  pwninit config set glibc_root ~/glibc-all-in-one
  pwninit config set proxy http://127.0.0.1:7897
  pwninit config set offline true
  pwninit config set auto_missing true
  pwninit config set exec_probe false
  pwninit config set probe_timeout 5
  pwninit config set mirror tuna
  pwninit config set update_repo SceAce/Pwninit

可用 KEY:
  glibc_root, proxy, mirror, offline, auto_missing,
  exec_probe, probe_timeout, update_repo"#)]
    Set {
        /// 配置项名称（如 glibc_root、proxy、offline、auto_missing）
        #[arg(value_name = "KEY")]
        key: String,
        /// 配置项值（布尔值可用 true/false/1/0/yes/no）
        #[arg(value_name = "VALUE")]
        value: String,
    },
}

#[derive(Args, Debug)]
#[command(after_help = r#"示例:
  pwninit update --check
  pwninit update
  pwninit --json update --check

说明:
  默认检查/下载 update_repo（默认 SceAce/Pwninit）的 GitHub Latest Release，
  根据当前架构选择 pwninit-linux-x86_64 或 pwninit-linux-aarch64，
  若 Release 提供 .sha256 会先校验再原子替换当前二进制。"#)]
pub struct UpdateArgs {
    /// 只检查是否有新版本，不执行更新
    #[arg(long)]
    pub check: bool,
}

pub(crate) fn parse_symbol_addr(arg: &str) -> Result<(String, u64)> {
    let Some((name, addr)) = arg.split_once('=') else {
        bail!("符号格式错误: {}（应为 name=0xADDR）", arg);
    };
    let raw = addr
        .trim()
        .trim_start_matches("0x")
        .trim_start_matches("0X");
    let value = u64::from_str_radix(raw, 16).with_context(|| format!("无效地址: {}", addr))?;
    Ok((name.trim().to_string(), value))
}

use anyhow::Context;

fn parse_hex(raw: &str) -> Result<(u64, u32)> {
    let value_str = raw.trim().trim_start_matches("0x").trim_start_matches("0X");
    if value_str.is_empty() || !value_str.chars().all(|c| c.is_ascii_hexdigit()) {
        bail!("无效的十六进制地址末位: {}", raw);
    }
    let value = u64::from_str_radix(value_str, 16)?;
    Ok((value, (value_str.len() as u32) * 4))
}

pub(crate) fn filter_symbols(
    syms: Vec<elf::SymbolInfo>,
    pattern: Option<&str>,
    ends_with: Option<&str>,
) -> Result<Vec<elf::SymbolInfo>> {
    let mut out = syms;
    if let Some(pat) = pattern {
        let matcher = if pat.contains('*') || pat.contains('?') {
            Some(glob::Pattern::new(pat).with_context(|| format!("无效 glob: {}", pat))?)
        } else {
            None
        };
        out.retain(|s| match &matcher {
            Some(m) => m.matches(&s.name),
            None => s.name == pat,
        });
    }
    if let Some(ew) = ends_with {
        let (value, bits) = parse_hex(ew)?;
        let mask = if bits >= 64 {
            u64::MAX
        } else {
            (1u64 << bits) - 1
        };
        out.retain(|s| (s.addr & mask) == (value & mask));
    }
    Ok(out)
}

pub(crate) fn target_libc_path(
    cfg: &Config,
    target: &str,
    select: Option<usize>,
) -> Result<PathBuf> {
    let p = Path::new(target);
    if p.is_file() {
        return Ok(p.to_path_buf());
    }
    let dir = glibc_aio::find_installed(cfg, target, select)?;
    glibc_aio::deb::find_libc(&dir)
        .ok_or_else(|| anyhow!("已安装目录中找不到 libc: {}", dir.display()))
}

pub(crate) fn print_symbols(ui: &Ui, syms: &[elf::SymbolInfo]) -> Result<()> {
    if ui.json {
        println!("{}", serde_json::to_string_pretty(syms)?);
    } else {
        for s in syms {
            ui.plain(&format!("{:016x}  {:<8}  {}", s.addr, s.sym_type, s.name));
        }
        ui.plain(&format!("[*] {} symbol(s)", syms.len()));
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn libc_search(
    cfg: &Config,
    ui: &Ui,
    query: Option<&str>,
    local_target: Option<&str>,
    symbol_args: &[String],
    buildid: Option<&str>,
    tol: u64,
    ends_with: Option<&str>,
    str_pattern: Option<&str>,
    select: Option<usize>,
) -> Result<()> {
    if let Some(target) = local_target {
        let path = target_libc_path(cfg, target, select)?;
        if let Some(pattern) = str_pattern {
            let matches = elf::search_strings(&path, pattern)?;
            if ui.json {
                println!("{}", serde_json::to_string_pretty(&matches)?);
            } else {
                for m in &matches {
                    ui.plain(&format!("  {:#010x}  {}", m.offset, m.value));
                }
                ui.plain(&format!("[*] {} match(es)", matches.len()));
            }
            return Ok(());
        }
        let syms = elf::symbols(&path)?;
        let filtered = filter_symbols(syms, None, ends_with)?;
        let filtered = if symbol_args.is_empty() {
            filtered
        } else {
            let mut out = Vec::new();
            for arg in symbol_args {
                let pat = arg.trim();
                if pat.contains('*') || pat.contains('?') {
                    let matcher = glob::Pattern::new(pat)?;
                    out.extend(
                        filtered
                            .iter()
                            .filter(|s| matcher.matches(&s.name))
                            .cloned(),
                    );
                } else {
                    out.extend(filtered.iter().filter(|s| s.name == pat).cloned());
                }
            }
            out.sort_by_key(|s| s.addr);
            out.dedup_by(|a, b| a.name == b.name && a.addr == b.addr);
            out
        };
        return print_symbols(ui, &filtered);
    }

    if !symbol_args.is_empty() || buildid.is_some() {
        let mut symbols = BTreeMap::new();
        for arg in symbol_args {
            let (name, addr) = parse_symbol_addr(arg)?;
            symbols.insert(name, addr);
        }
        let mut online_ids: Vec<String> = Vec::new();
        if !cfg.offline {
            if let Some(bid) = buildid {
                match libc::lookup_buildid(cfg, bid) {
                    Ok(Some(id)) => online_ids.push(id),
                    Ok(None) => {}
                    Err(e) => ui.warn(&format!("libc.rip BuildID 查询失败: {}", e)),
                }
            } else if !symbols.is_empty() {
                match libc::libc_rip_find_symbols(cfg, &symbols) {
                    Ok(ids) => online_ids = ids,
                    Err(e) => ui.warn(&format!("libc.rip 查询失败: {}", e)),
                }
            }
        }
        let local = if symbols.is_empty() {
            Vec::new()
        } else {
            libc::search_local_symbols(cfg, &symbols, tol)?
        };
        if ui.json {
            println!(
                "{}",
                serde_json::to_string_pretty(&serde_json::json!({
                    "online": online_ids,
                    "local": local,
                }))?
            );
        } else {
            if !online_ids.is_empty() {
                ui.plain("[Online (libc.rip)]");
                for id in &online_ids {
                    ui.plain(&format!("  {}", id));
                }
            }
            if !local.is_empty() {
                ui.plain("[Local symdb]");
                for m in &local {
                    ui.plain(&format!(
                        "  {}  ({} symbol(s) matched)",
                        m.id, m.match_count
                    ));
                }
            }
            if online_ids.is_empty() && local.is_empty() {
                ui.plain("[*] No matches found");
            }
        }
        return Ok(());
    }

    let Some(query) = query else {
        bail!("libc search 需要版本查询、--libc 或 --symbol/--buildid");
    };
    let ids = glibc_aio::search_versions(cfg, query)?;
    if ui.json {
        println!("{}", serde_json::to_string_pretty(&ids)?);
    } else {
        for id in &ids {
            ui.plain(id);
        }
        ui.plain(&format!("[*] {} result(s)", ids.len()));
    }
    Ok(())
}

fn config_set(cfg: &mut Config, key: &str, value: &str) -> Result<()> {
    cfg.set_value(key, value)
}

fn binary_or_prompt(arg: Option<PathBuf>, default: &str) -> Result<PathBuf> {
    if let Some(p) = arg {
        Ok(p)
    } else if interact::can_prompt() {
        interact::prompt_binary("二进制路径", default)
    } else {
        bail!("需要提供 <BINARY>")
    }
}

fn run_command(cfg: &Config, ui: &Ui, command: Commands) -> Result<()> {
    match command {
        Commands::Init(args) => {
            let binary = binary_or_prompt(args.binary, "./chall")?;
            init_binary(cfg, ui, &binary, &args.flags.to_options())?;
        }
        Commands::Patch(args) => {
            let binary = binary_or_prompt(args.binary, "./chall")?;
            let mut opts = args.flags.to_options(cfg);
            if opts.mode_count() == 0 && interact::can_prompt() {
                ui.info("未指定 libc 切换方式，进入交互选择...");
                opts = interactive::prompt_patch_options(cfg)?;
            }
            patch_binary(cfg, ui, &binary, &opts)?;
        }
        Commands::Setup(args) => {
            let binary = binary_or_prompt(args.binary, "./chall")?;
            let init_opts = args.init.to_options();
            let mut patch_opts = args.patch.to_options(cfg);
            if patch_opts.mode_count() == 0
                && interact::can_prompt()
                && interact::confirm("是否进行 libc 切换?", false)?
            {
                patch_opts = interactive::prompt_patch_options(cfg)?;
            }
            let patch_ref = if patch_opts.mode_count() > 0 {
                Some(&patch_opts)
            } else {
                None
            };
            setup(cfg, ui, &binary, &init_opts, patch_ref)?;
        }
        Commands::Doctor(args) => {
            let binary = binary_or_prompt(args.binary, "./chall")?;
            let opts = DoctorOptions {
                no_probe: args.no_probe,
                probe_timeout: args.probe_timeout,
            };
            doctor(cfg, ui, &binary, &opts)?;
        }
        Commands::Backup { command } => match command {
            BackupCommands::List { binary } => {
                let binary = binary_or_prompt(binary, "./chall")?;
                let backups = backup::list_backups(&binary)?;
                if ui.json {
                    let items: Vec<String> =
                        backups.iter().map(|p| p.display().to_string()).collect();
                    println!("{}", serde_json::to_string_pretty(&items)?);
                } else if backups.is_empty() {
                    ui.warn(&format!(
                        "没有找到备份: {}",
                        backup::backup_dir(&binary)?.display()
                    ));
                } else {
                    for b in backups {
                        ui.plain(&b.display().to_string());
                    }
                }
            }
            BackupCommands::Restore { binary, backup } => {
                let binary = binary_or_prompt(binary, "./chall")?;
                if let Some(name) = backup {
                    backup::restore_named(ui, &binary, &name)?;
                } else {
                    backup::restore_latest(ui, &binary)?;
                }
            }
        },
        Commands::Config { command } => match command {
            ConfigCommands::Path => {
                if ui.json {
                    println!(
                        "{}",
                        serde_json::to_string_pretty(&serde_json::json!({
                            "config": cfg.config_path,
                            "data_dir": cfg.data_dir,
                            "cache_dir": cfg.cache_dir,
                        }))?
                    );
                } else {
                    ui.plain(&cfg.config_path.display().to_string());
                }
            }
            ConfigCommands::Show => {
                if ui.json {
                    println!(
                        "{}",
                        serde_json::to_string_pretty(&serde_json::json!({
                            "config_path": cfg.config_path,
                            "data_dir": cfg.data_dir,
                            "cache_dir": cfg.cache_dir,
                            "glibc_root": cfg.glibc_root,
                            "proxy": cfg.proxy,
                            "offline": cfg.offline,
                            "auto_missing": cfg.auto_missing,
                            "exec_probe": cfg.exec_probe,
                            "probe_timeout": cfg.probe_timeout,
                            "update_repo": cfg.update_repo,
                            "raw": cfg.raw,
                        }))?
                    );
                } else {
                    ui.plain(&format!("配置文件: {}", cfg.config_path.display()));
                    ui.plain(&format!("数据目录: {}", cfg.data_dir.display()));
                    ui.plain(&format!("缓存目录: {}", cfg.cache_dir.display()));
                    ui.plain(&format!(
                        "glibc-all-in-one: {}",
                        cfg.glibc_root
                            .as_ref()
                            .map(|p| p.display().to_string())
                            .unwrap_or_else(|| "<未配置>".to_string())
                    ));
                    ui.plain(&format!(
                        "代理: {}",
                        cfg.proxy.as_deref().unwrap_or("<未配置>")
                    ));
                    ui.plain(&format!("offline: {}", cfg.offline));
                    ui.plain(&format!("auto_missing: {}", cfg.auto_missing));
                    ui.plain(&format!("exec_probe: {}", cfg.exec_probe));
                    ui.plain(&format!("probe_timeout: {}", cfg.probe_timeout));
                    ui.plain(&format!("update_repo: {}", cfg.update_repo));
                }
            }
            ConfigCommands::Set { key, value } => {
                let mut cfg_mut = cfg.clone();
                config_set(&mut cfg_mut, &key, &value)?;
                if ui.json {
                    println!(
                        "{}",
                        serde_json::to_string_pretty(&serde_json::json!({
                            "config": cfg_mut.config_path,
                            "key": key,
                            "value": value,
                        }))?
                    );
                } else {
                    ui.ok(&format!("已设置 {} = {}", key, value));
                }
            }
        },
        Commands::Update(args) => update::update(cfg, ui, args.check)?,
        Commands::Version => {
            let info = serde_json::json!({
                "version": env!("CARGO_PKG_VERSION"),
                "config": cfg.config_path,
                "data_dir": cfg.data_dir,
                "cache_dir": cfg.cache_dir,
                "glibc_root": cfg.glibc_root,
            });
            if ui.json {
                println!("{}", serde_json::to_string_pretty(&info)?);
            } else {
                ui.plain(&format!("pwninit {}", env!("CARGO_PKG_VERSION")));
                ui.plain(&format!("配置文件: {}", cfg.config_path.display()));
                ui.plain(&format!("数据目录: {}", cfg.data_dir.display()));
                ui.plain(&format!("缓存目录: {}", cfg.cache_dir.display()));
                ui.plain(&format!(
                    "glibc-all-in-one: {}",
                    cfg.glibc_root
                        .as_ref()
                        .map(|p| p.display().to_string())
                        .unwrap_or_else(|| "<未配置>".to_string())
                ));
            }
        }
        Commands::Libc { command } => match command {
            LibcCommands::Mirror { action } => match action {
                MirrorCommands::List => glibc_aio::mirror_list(ui, ui.json)?,
                MirrorCommands::Update => glibc_aio::mirror_update(cfg, ui)?,
            },
            LibcCommands::List { installed } => {
                let ids = if installed {
                    glibc_aio::installed(cfg)?
                } else {
                    glibc_aio::load_list(cfg)?
                };
                if ui.json {
                    println!("{}", serde_json::to_string_pretty(&ids)?);
                } else {
                    for id in &ids {
                        ui.plain(id);
                    }
                    ui.plain(&format!("[*] {} package(s)", ids.len()));
                }
            }
            LibcCommands::Search {
                query,
                libc,
                symbol,
                buildid,
                tol,
                ends_with,
                str_pattern,
                select,
            } => {
                let query = if query.is_none()
                    && libc.is_none()
                    && symbol.is_empty()
                    && buildid.is_none()
                    && str_pattern.is_none()
                    && interact::can_prompt()
                {
                    Some(interact::input_required("版本关键字（支持模糊匹配）", "")?)
                } else {
                    query
                };
                libc_search(
                    cfg,
                    ui,
                    query.as_deref(),
                    libc.as_deref(),
                    &symbol,
                    buildid.as_deref(),
                    tol,
                    ends_with.as_deref(),
                    str_pattern.as_deref(),
                    select,
                )?;
            }
            LibcCommands::Install {
                id,
                mirror,
                no_dbg,
                keep_deb,
                select,
            } => {
                let id = match id {
                    Some(id) => id,
                    None if interact::can_prompt() => interactive::choose_glibc_any(
                        cfg,
                        "要安装的 glibc 版本（支持模糊匹配）",
                        "",
                    )?,
                    None => bail!("libc install 需要 <ID>"),
                };
                let opts = InstallOptions {
                    mirror: mirror.as_deref().or(cfg.mirror.as_deref()),
                    no_dbg,
                    keep_deb,
                    select,
                };
                let path = glibc_aio::install(cfg, ui, &id, &opts)?;
                if ui.json {
                    println!(
                        "{}",
                        serde_json::to_string_pretty(&serde_json::json!({
                            "status": "ok",
                            "path": path,
                        }))?
                    );
                }
            }
            LibcCommands::Installed => {
                let ids = glibc_aio::installed(cfg)?;
                if ui.json {
                    println!("{}", serde_json::to_string_pretty(&ids)?);
                } else if ids.is_empty() {
                    ui.plain("[*] 本地还没有安装 glibc");
                } else {
                    for id in &ids {
                        ui.plain(id);
                    }
                    ui.plain(&format!("[*] {} installed", ids.len()));
                }
            }
            LibcCommands::Info { target, select } => {
                let target = match target {
                    Some(t) => t,
                    None if interact::can_prompt() => {
                        interactive::choose_installed(cfg, "选择要查看的 glibc")?
                    }
                    None => bail!("libc info 需要 <TARGET>"),
                };
                let dir = glibc_aio::find_installed(cfg, &target, select)?;
                let libc_path = glibc_aio::deb::find_libc(&dir);
                let arch = libc_path
                    .as_deref()
                    .and_then(|p| elf::arch_of(p).ok())
                    .unwrap_or_default();
                let ld_path = libc_path
                    .as_deref()
                    .and_then(|_p| glibc_aio::deb::find_ld(&dir, elf::default_ld_name(&arch)));
                let size = walkdir::WalkDir::new(&dir)
                    .into_iter()
                    .filter_map(|e| e.ok())
                    .filter_map(|e| e.metadata().ok())
                    .filter(|m| m.is_file())
                    .map(|m| m.len())
                    .sum::<u64>();
                let info = serde_json::json!({
                    "id": dir.file_name().and_then(|s| s.to_str()).unwrap_or(""),
                    "path": dir,
                    "libc": libc_path,
                    "ld": ld_path,
                    "arch": arch,
                    "size_bytes": size,
                });
                if ui.json {
                    println!("{}", serde_json::to_string_pretty(&info)?);
                } else {
                    ui.plain(&format!("ID: {}", info["id"].as_str().unwrap_or("")));
                    ui.plain(&format!("路径: {}", dir.display()));
                    ui.plain(&format!(
                        "libc: {}",
                        libc_path
                            .as_ref()
                            .map(|p| p.display().to_string())
                            .unwrap_or_else(|| "<未找到>".to_string())
                    ));
                    ui.plain(&format!(
                        "ld: {}",
                        ld_path
                            .as_ref()
                            .map(|p| p.display().to_string())
                            .unwrap_or_else(|| "<未找到>".to_string())
                    ));
                    ui.plain(&format!("架构: {}", arch));
                    ui.plain(&format!("占用: {:.1} MB", size as f64 / 1024.0 / 1024.0));
                }
            }
            LibcCommands::Remove { target, select } => {
                let target = match target {
                    Some(t) => t,
                    None if interact::can_prompt() => {
                        interactive::choose_installed(cfg, "选择要删除的 glibc")?
                    }
                    None => bail!("libc remove 需要 <TARGET>"),
                };
                glibc_aio::remove(cfg, &target, select)?;
                ui.ok(&format!("已删除: {}", target));
            }
            LibcCommands::Import { root } => {
                let root = match root {
                    Some(r) => r,
                    None if interact::can_prompt() => {
                        PathBuf::from(interact::input_required("glibc-all-in-one 目录", "")?)
                    }
                    None => bail!("libc import 需要 <ROOT>"),
                };
                let count = glibc_aio::index_existing_root(cfg, ui, &root)?;
                if ui.json {
                    println!(
                        "{}",
                        serde_json::to_string_pretty(&serde_json::json!({
                            "status": "ok",
                            "root": root,
                            "indexed": count,
                        }))?
                    );
                } else {
                    ui.ok(&format!("已索引 {} 个 glibc 版本", count));
                }
            }
            LibcCommands::Identify {
                libc: path,
                offline,
            } => {
                let path = binary_or_prompt(path, "./libc.so.6")?;
                let result = libc::identify(cfg, &path, offline)?;
                if let Some(result) = result {
                    if ui.json {
                        println!("{}", serde_json::to_string_pretty(&result)?);
                    } else {
                        ui.plain(&format!("Method:    {}", result.method));
                        ui.plain(&format!("Version:   {}", result.id));
                        if let Some(bid) = &result.buildid {
                            ui.plain(&format!("BuildID:   {}", bid));
                        }
                    }
                } else {
                    if ui.json {
                        println!(
                            "{}",
                            serde_json::to_string_pretty(&serde_json::json!({
                                "status": "not_found",
                            }))?
                        );
                    } else {
                        ui.warn("无法识别该 libc 版本");
                    }
                    bail!("无法识别该 libc 版本");
                }
            }
            LibcCommands::Symbols {
                target,
                pattern,
                ends_with,
                select,
            } => {
                let target = match target {
                    Some(t) => t,
                    None if interact::can_prompt() => {
                        interact::input_required("libc 文件路径或已安装版本", "./libc.so.6")?
                    }
                    None => bail!("libc symbols 需要 <TARGET>"),
                };
                let (_, syms) = libc::load_symbols_from_target(cfg, &target, select)?;
                let filtered = filter_symbols(syms, pattern.as_deref(), ends_with.as_deref())?;
                print_symbols(ui, &filtered)?;
            }
            LibcCommands::Strings {
                target,
                pattern,
                select,
            } => {
                let target = match target {
                    Some(t) => t,
                    None if interact::can_prompt() => {
                        interact::input_required("libc 文件路径或已安装版本", "./libc.so.6")?
                    }
                    None => bail!("libc strings 需要 <TARGET>"),
                };
                let pattern = match pattern {
                    Some(p) => p,
                    None if interact::can_prompt() => {
                        interact::input_required("字符串正则", "/bin/sh")?
                    }
                    None => bail!("libc strings 需要 <PATTERN>"),
                };
                let path = target_libc_path(cfg, &target, select)?;
                let matches = elf::search_strings(&path, &pattern)?;
                if ui.json {
                    println!("{}", serde_json::to_string_pretty(&matches)?);
                } else {
                    for m in &matches {
                        ui.plain(&format!("  {:#010x}  {}", m.offset, m.value));
                    }
                    ui.plain(&format!("[*] {} match(es)", matches.len()));
                }
            }
            LibcCommands::Diff { a, b } => {
                let a = match a {
                    Some(v) => v,
                    None if interact::can_prompt() => {
                        interact::input_required("第一个 libc 路径或已安装版本", "")?
                    }
                    None => bail!("libc diff 需要两个 libc"),
                };
                let b = match b {
                    Some(v) => v,
                    None if interact::can_prompt() => {
                        interact::input_required("第二个 libc 路径或已安装版本", "")?
                    }
                    None => bail!("libc diff 需要两个 libc"),
                };
                let a_path = target_libc_path(cfg, &a, None)?;
                let b_path = target_libc_path(cfg, &b, None)?;
                let report = libc::diff(&a_path, &b_path)?;
                if ui.json {
                    println!("{}", serde_json::to_string_pretty(&report)?);
                } else {
                    ui.plain(&format!("--- {}", report.a));
                    ui.plain(&format!("+++ {}", report.b));
                    for s in &report.added {
                        ui.plain(&format!("+ {:016x} {} {}", s.addr, s.sym_type, s.name));
                    }
                    for s in &report.removed {
                        ui.plain(&format!("- {:016x} {} {}", s.addr, s.sym_type, s.name));
                    }
                    for c in &report.changed {
                        ui.plain(&format!("~ {}: {:#x} -> {:#x}", c.name, c.old, c.new));
                    }
                    for sd in &report.security_diff {
                        ui.plain(&format!("! {}", sd));
                    }
                }
            }
            LibcCommands::Build {
                version,
                arch,
                image,
                prefix,
                no_docker,
            } => {
                let version = match version {
                    Some(v) => v,
                    None if interact::can_prompt() => {
                        interact::input_required("glibc 版本（如 2.39）", "")?
                    }
                    None => bail!("libc build 需要 <VERSION>"),
                };
                let arch = match arch {
                    Some(a) => a,
                    None if interact::can_prompt() => {
                        let archs = vec!["amd64".to_string(), "i686".to_string()];
                        let idx = interact::select("目标架构", &archs)?;
                        archs[idx].clone()
                    }
                    None => bail!("libc build 需要 <ARCH>"),
                };
                let out = build::build(
                    cfg,
                    ui,
                    &version,
                    &arch,
                    image.as_deref(),
                    prefix.as_deref().and_then(|p| p.to_str()),
                    no_docker,
                )?;
                if ui.json {
                    println!(
                        "{}",
                        serde_json::to_string_pretty(&serde_json::json!({
                            "status": "ok",
                            "output": out,
                        }))?
                    );
                } else {
                    ui.ok(&format!("编译完成: {}", out));
                }
            }
        },
    }
    Ok(())
}

pub fn run(cli: Cli) -> Result<()> {
    let Cli {
        json,
        offline,
        interactive: interactive_flag,
        verbose,
        debug,
        quiet,
        no_color,
        config,
        data_dir,
        glibc_root,
        command,
    } = cli;
    let ui = Ui::new(json, quiet, debug || verbose > 0, verbose, no_color);
    let mut cfg = Config::load(
        config.as_deref(),
        data_dir.as_deref(),
        glibc_root.as_deref(),
    )?;
    cfg.interactive = interactive_flag;
    if offline {
        cfg.offline = true;
    }
    match command {
        Some(command) => run_command(&cfg, &ui, command),
        None => {
            if interactive_flag {
                crate::interactive::run_interactive(&mut cfg, &ui)
            } else {
                Cli::command().print_help()?;
                println!();
                println!("提示: 使用 `pwninit -i` 进入交互式模式");
                Ok(())
            }
        }
    }
}
