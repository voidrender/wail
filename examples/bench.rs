//! Times `decode_file` plus `generate` and prints the median per file.
//!
//! Usage: `cargo run --release --example bench -- <files...>`

use std::path::Path;
use std::time::Instant;
use wail::{Options, decode_file, generate};

const RUNS: usize = 20;

fn main() {
    let files: Vec<String> = std::env::args().skip(1).collect();
    if files.is_empty() {
        eprintln!("usage: bench <files...>");
        std::process::exit(2);
    }
    for file in files {
        let mut times = Vec::with_capacity(RUNS);
        for _ in 0..RUNS {
            let start = Instant::now();
            let img = match decode_file(Path::new(&file), 256) {
                Ok(img) => img,
                Err(e) => {
                    eprintln!("{file}: {e:?}");
                    std::process::exit(1);
                }
            };
            std::hint::black_box(generate(&img, &Options::default()));
            times.push(start.elapsed().as_secs_f64() * 1000.0);
        }
        times.sort_by(|a, b| a.total_cmp(b));
        println!("{file}: median {:.1} ms", times[RUNS / 2]);
    }
}
