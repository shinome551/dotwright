mod cli;
mod commands;
mod output;

use clap::Parser;

fn main() {
    let args = cli::Cli::parse();
    let command_name = args.command.name();
    match commands::run(args) {
        Ok(data) => {
            output::print_ok(&command_name, data);
        }
        Err(e) => {
            output::print_error(&e);
            std::process::exit(1);
        }
    }
}
