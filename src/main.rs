use std::process::ExitCode;

use clap::Parser;
use image_optimizer::{app, cli::Cli};

fn main() -> ExitCode {
    if std::env::args_os().len() <= 1 {
        print!("{}", app::intro_text());
        return ExitCode::from(app::EXIT_OK as u8);
    }
    let cli = Cli::parse();
    // Return ExitCode instead of std::process::exit so CRT atexit hooks (e.g. LLVM PGO flush) run.
    ExitCode::from(app::run(&cli) as u8)
}
