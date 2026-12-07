//! The `as65c816` command line.

use std::process::ExitCode;

use clap::{Parser, Subcommand};

#[derive(Parser)]
#[command(version, about = "A fully featured assembler for the 65C816")]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Assemble a source file into an executable (not implemented yet).
    Build {
        input: std::path::PathBuf,
        #[arg(short, long)]
        output: Option<std::path::PathBuf>,
    },
}

fn main() -> ExitCode {
    match Cli::parse().command {
        Command::Build { input, .. } => {
            eprintln!(
                "error: `build` is not implemented yet ({})",
                input.display()
            );
            ExitCode::from(2)
        }
    }
}
