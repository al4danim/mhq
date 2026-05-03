use clap::{Parser, Subcommand};

#[derive(Parser, Debug)]
#[command(
    name = "mhq",
    version,
    about = "Shell-friendly mihomo CLI: one-line region switching",
    long_about = "mhq lets you switch mihomo nodes from a shell with one command:\n\
                  \n  mhq sg          switch to fastest Singapore node\
                  \n  mhq now         show current node\
                  \n  mhq ip          show outbound IP\
                  \n\nNon-interactive, scriptable, single binary."
)]
pub struct Cli {
    /// mihomo external-controller URL (e.g. http://127.0.0.1:9090)
    #[arg(long, global = true, env = "MHQ_API")]
    pub api: Option<String>,

    /// mihomo API secret
    #[arg(long, global = true, env = "MHQ_SECRET")]
    pub secret: Option<String>,

    /// proxy-group to switch within (auto-detected from MATCH rule by default)
    #[arg(long, short = 'g', global = true, env = "MHQ_GROUP")]
    pub group: Option<String>,

    /// JSON output mode
    #[arg(long, global = true)]
    pub json: bool,

    /// disable color output
    #[arg(long, global = true)]
    pub no_color: bool,

    #[command(subcommand)]
    pub command: Option<Command>,
}

#[derive(Subcommand, Debug)]
pub enum Command {
    /// Show current node of the default group
    Now,

    /// Show outbound IP via mihomo proxy
    Ip,

    /// List all proxy-groups and their current node
    Groups,

    /// Test all nodes in the default group, sorted by latency
    Test {
        /// Show only the top N fastest nodes
        #[arg(long, default_value_t = 10)]
        top: usize,
    },

    /// Switch to a specific node by exact name
    Switch {
        /// Exact node name (use mhq groups to inspect)
        node: String,
    },

    /// Switch to the fastest node matching a Chinese region keyword
    ///
    /// Example: mhq region 新加坡
    Region {
        /// Chinese region keyword (新加坡, 香港, 美国, ...)
        keyword: String,
    },

    /// Generate a config template at ~/.config/mhq/config.toml
    Init,

    /// Two-letter region shortcuts (sg, hk, jp, us, tw, kr, de, uk, ...)
    ///
    /// `mhq sg` is equivalent to `mhq region 新加坡` for built-in codes.
    /// See README for the full list of built-in codes.
    #[command(external_subcommand)]
    External(Vec<String>),
}
