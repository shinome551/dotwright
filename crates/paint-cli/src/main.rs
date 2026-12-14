mod cli;
mod commands;
mod output;

use clap::Parser;

fn main() {
    let args = cli::Cli::parse();
    if args.no_log {
        paint_core::oplog::disable();
    }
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
