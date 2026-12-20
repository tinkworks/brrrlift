//! Builds and installs upstream's Cranelift codegen backend for each pinned Rust toolchain, and runs cargo with it.

use std::process::ExitCode;

use clap::Parser;

#[derive(Parser)]
#[command(name = "brrrlift", version, about)]
struct Cli {}

fn main() -> ExitCode {
    let Cli {} = Cli::parse();
    ExitCode::SUCCESS
}
