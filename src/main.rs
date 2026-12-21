#![cfg_attr(windows, windows_subsystem = "windows")]

mod ui;

use clap::Parser;
use kanseito::cli::Cli;

fn main() {
    // 딥 링크 실행(`"<exe>" "<url>"`)은 clap·콘솔 연결 전에 가로챈다. 거부한 URL은 아무것도 하지 않는다.
    if let Some(invite) = ui::deep_link::from_args(std::env::args_os()) {
        match invite {
            Some(t) => return ui::run(false, false, Some(t)),
            None => std::process::exit(1),
        }
    }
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
        None => ui::run(cli.hidden, cli.toast, None),
        Some(_) if cli.hidden || cli.toast => {
            eprintln!("--hidden은 서브커맨드 없이만 쓸 수 있음");
            std::process::exit(1);
        }
        Some(cmd) => std::process::exit(kanseito::cli::run(cmd)),
    }
}
