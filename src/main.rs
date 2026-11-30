mod cli;

fn main() {
    std::process::exit(cli::main(std::env::args_os().skip(1)));
}
