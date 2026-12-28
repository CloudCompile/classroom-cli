use clap::Parser;
use classroom::backend::LiveBackend;
use classroom::cli::{run_cli, Cli};

fn main() {
    let cli = Cli::parse();
    let mut backend = LiveBackend::new();
    let stdout = std::io::stdout();
    let stderr = std::io::stderr();
    let mut out = stdout.lock();
    let mut err = stderr.lock();
    let code = run_cli(cli, &mut backend, &mut out, &mut err);
    std::process::exit(code);
}
