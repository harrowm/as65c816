//! Assemble a file many times and report the time: for profiling (scripts/profile.sh) and for
//! comparing before and after a change.
//!
//!     cargo run --release --example bench -- path/to/file.s [--runs 20]

use std::time::Instant;

use as65c816::diag::Diagnostics;
use as65c816::output::{OutputFormat, RawBinary};
use as65c816::source::FsLoader;
use as65c816::{Options, assemble};

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let Some(file) = args.first() else {
        eprintln!("usage: bench FILE [--runs N]");
        std::process::exit(2);
    };
    let runs: usize = args
        .iter()
        .position(|a| a == "--runs")
        .and_then(|i| args.get(i + 1))
        .and_then(|n| n.parse().ok())
        .unwrap_or(20);
    let loader = FsLoader::default();
    let mut times = Vec::new();
    let mut size = 0;
    for _ in 0..runs {
        let start = Instant::now();
        let mut diagnostics = Diagnostics::new();
        let assembly = assemble(file, &loader, &mut diagnostics, &Options::default());
        let mut out = Vec::new();
        RawBinary { fill: 0xFF }
            .write(&assembly.image, &mut out)
            .expect("write");
        times.push(start.elapsed());
        assert!(assembly.succeeded(), "{file} did not assemble");
        size = out.len();
    }
    times.sort();
    println!(
        "{file}: {size} bytes; {runs} runs: best {:.1?}, median {:.1?}, worst {:.1?}",
        times[0],
        times[times.len() / 2],
        times[times.len() - 1]
    );
}
