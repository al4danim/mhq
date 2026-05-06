mod api;
mod cache;
mod cli;
mod commands;
mod config;
mod error;
mod output;
mod overrides;
mod proxy;
mod region;
mod subscription;

use clap::Parser;
use std::process;

fn main() {
    let cli_args = cli::Cli::parse();

    let exit = match run(cli_args) {
        Ok(()) => 0,
        Err(e) => {
            output::print_error(&e);
            e.exit_code()
        }
    };
    process::exit(exit);
}

fn run(cli_args: cli::Cli) -> error::Result<()> {
    let mut cfg = config::Config::load(&cli_args)?;
    let client = api::MihomoClient::new(cfg.api.clone(), cfg.secret.clone());
    let json = cli_args.json;

    match cli_args.command {
        None => commands::default_action(&client, &mut cfg, json),
        Some(cli::Command::Region { abbr, index, test, filter }) => commands::region(
            &client,
            &mut cfg,
            &abbr,
            index,
            test,
            filter.as_deref(),
            json,
        ),
        Some(cli::Command::Rule { action }) => commands::rule(&client, &mut cfg, action, json),
        Some(cli::Command::Sub { action }) => commands::sub(&client, &mut cfg, action, json),
    }
}
