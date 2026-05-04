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
    output::setup(cli_args.no_color);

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
        Some(cli::Command::Now) => commands::now(&client, &mut cfg, json),
        Some(cli::Command::Ip) => commands::ip(&client, json),
        Some(cli::Command::Groups) => commands::groups(&client, json),
        Some(cli::Command::Test { top, filter }) => {
            commands::test(&client, &mut cfg, top, filter.as_deref(), json)
        }
        Some(cli::Command::Switch { node }) => commands::switch(&client, &mut cfg, &node, json),
        Some(cli::Command::Region { keyword }) => {
            commands::region_keyword(&client, &mut cfg, &keyword, json)
        }
        Some(cli::Command::Pick { index }) => commands::pick(&client, &mut cfg, index, json),
        Some(cli::Command::Rule { action }) => commands::rule(&client, &mut cfg, action, json),
        Some(cli::Command::Sub { action }) => commands::sub(&client, &mut cfg, action, json),
        Some(cli::Command::Init) => commands::init(),
        Some(cli::Command::InitConfig) => commands::init_config(&client, &cfg, json),
        Some(cli::Command::External(args)) => {
            let abbr = args
                .first()
                .ok_or_else(|| error::MhqError::Config("missing region shortcut".into()))?;
            commands::region_dispatch(&client, &mut cfg, abbr, &args[1..], json)
        }
    }
}
