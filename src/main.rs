mod backup;
mod cli;
mod config;
mod doctor;
mod elf;
mod glibc_aio;
mod init;
mod interact;
mod interactive;
mod libc;
mod net;
mod output;
mod patch;
mod resolve;
mod update;

use clap::Parser;

fn main() {
    // Rust 默认忽略 SIGPIPE，`pwninit ... | head` 会在 println! 时 panic。
    // 捕获 BrokenPipe 并安静退出，符合常见 CLI 工具行为。
    std::panic::set_hook(Box::new(|info| {
        let msg = info.to_string();
        if msg.contains("Broken pipe") {
            std::process::exit(0);
        }
        eprintln!("{}", msg);
    }));
    let cli = cli::Cli::parse();
    if let Err(e) = cli::run(cli) {
        eprintln!("[-] {:#}", e);
        std::process::exit(1);
    }
}
