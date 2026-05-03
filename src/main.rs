mod cli;

use clap::Parser;

fn main() {
    let cli = cli::Cli::parse();

    match cli.command {
        None => {
            // default: show current node + outbound IP
            unimplemented!("default action: now + ip");
        }
        Some(cli::Command::Now) => unimplemented!("now"),
        Some(cli::Command::Ip) => unimplemented!("ip"),
        Some(cli::Command::Groups) => unimplemented!("groups"),
        Some(cli::Command::Test { top: _ }) => unimplemented!("test"),
        Some(cli::Command::Switch { node: _ }) => unimplemented!("switch"),
        Some(cli::Command::Region { keyword: _ }) => unimplemented!("region"),
        Some(cli::Command::Init) => unimplemented!("init"),
        Some(cli::Command::External(args)) => {
            // First arg is treated as a region shortcut (sg, hk, jp, ...).
            // If unknown, error out.
            let _abbr = args.first().cloned().unwrap_or_default();
            unimplemented!("region shortcut dispatch");
        }
    }
}
