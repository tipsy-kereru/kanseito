#![cfg_attr(windows, windows_subsystem = "windows")]

mod ui;

use clap::Parser;
use seal_timer::cli::Cli;

fn main() {
    // clap 기본 exit code(2) 대신 입력 오류 = 1(`cli` 모듈 문서).
    let cli = Cli::try_parse();
    #[cfg(windows)]
    if !matches!(&cli, Ok(Cli { cmd: None, .. })) {
        use windows::Win32::System::Console::{ATTACH_PARENT_PROCESS, AttachConsole};
        // SAFETY: 명령·도움말만 부모 콘솔에 연결한다. 새 창을 만들지 않고, 부모가 없으면 파이프를 유지한다.
        unsafe {
            let _ = AttachConsole(ATTACH_PARENT_PROCESS);
        }
    }
    let cli = cli.unwrap_or_else(|e| {
        let code = if e.use_stderr() { 1 } else { 0 };
        let _ = e.print();
        std::process::exit(code)
    });
    match cli.cmd {
        None => ui::run(cli.hidden, cli.toast),
        Some(_) if cli.hidden || cli.toast => {
            eprintln!("--hidden은 서브커맨드 없이만 쓸 수 있음");
            std::process::exit(1);
        }
        Some(cmd) => std::process::exit(seal_timer::cli::run(cmd)),
    }
}
