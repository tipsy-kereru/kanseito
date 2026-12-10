mod ui;

use clap::Parser;
use seal_timer::cli::Cli;

fn main() {
    // clap 기본 exit code(2) 대신 입력 오류 = 1(`cli` 모듈 문서).
    let cli = Cli::try_parse().unwrap_or_else(|e| {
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
