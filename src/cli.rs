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
    ///
    /// Result is cached so `mhq pick N` can switch to entry N afterwards.
    Test {
        /// Show only the top N fastest nodes
        #[arg(long, default_value_t = 10)]
        top: usize,

        /// Filter nodes by substring (e.g. --filter 万兆)
        #[arg(long)]
        filter: Option<String>,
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

    /// Switch to the Nth entry from the last `--list` or `mhq test` result
    ///
    /// Cache is overwritten on every list/test. Run `mhq <region> --list` first.
    Pick {
        /// 1-based index from the cached list
        index: usize,
    },

    /// Manage custom rules that survive subscription refresh
    Rule {
        #[command(subcommand)]
        action: RuleAction,
    },

    /// Manage proxy subscriptions (multiple supported via mihomo proxy-providers)
    Sub {
        #[command(subcommand)]
        action: SubAction,
    },

    /// Generate a config template at ~/.config/mhq/config.toml
    Init,

    /// Reconstruct mihomo config.yaml into providers architecture (DESTRUCTIVE)
    ///
    /// Backs up original config.yaml, then writes a minimal skeleton with empty
    /// proxy-providers. After running this, all inline nodes are gone — you must
    /// run `mhq sub add <name> <url>` to restore connectivity.
    InitConfig,

    /// Two-letter region shortcuts (sg, hk, jp, us, tw, kr, de, uk, ...)
    ///
    /// `mhq sg` is equivalent to `mhq region 新加坡` for built-in codes.
    /// See README for the full list of built-in codes.
    #[command(external_subcommand)]
    External(Vec<String>),
}

#[derive(Subcommand, Debug)]
pub enum RuleAction {
    /// List currently active rules (queries mihomo /rules)
    List {
        /// Show only the first N rules
        #[arg(long, default_value_t = 50)]
        limit: usize,
        /// Filter rules by target group/alias (substring match)
        #[arg(long)]
        target: Option<String>,
    },

    /// Add a custom rule (writes to custom-rules.yaml; run `mhq rule reload` to apply)
    ///
    /// Built-in target aliases: direct / reject / fishnet / media.
    /// Custom aliases via [rule_aliases] in ~/.config/mhq/config.toml.
    Add {
        /// Pattern (e.g. chatgpt.com / 8.8.8.0/24 / Thunder)
        pattern: String,
        /// Target: alias / group name / DIRECT / REJECT
        target: String,
        /// Rule type
        #[arg(long, value_parser = ["suffix", "exact", "keyword", "ipcidr", "process"], default_value = "suffix")]
        kind: String,
    },

    /// Remove all custom rules matching the given pattern (any TYPE)
    Rm {
        /// Exact pattern as added (e.g. chatgpt.com)
        pattern: String,
    },

    /// Inject custom-rules.yaml into mihomo config.yaml + reload mihomo
    Reload,

    /// Snapshot mihomo config.yaml to a timestamped backup
    Snapshot,
}

#[derive(Subcommand, Debug)]
pub enum SubAction {
    /// Add a proxy-provider subscription
    Add {
        /// Local name for this subscription (used in `sub rm/update` etc)
        name: String,
        /// Subscription URL
        url: String,
        /// Refresh interval in seconds (default 24h)
        #[arg(long, default_value_t = 86400)]
        interval: u64,
    },

    /// List all proxy-providers and their state
    List,

    /// Remove a proxy-provider
    Rm {
        name: String,
    },

    /// Trigger refresh of one or all providers
    Update {
        /// Provider name (omit to refresh all)
        name: Option<String>,
    },

    /// Adopt the rules section from a subscription as the base ruleset
    AdoptRules {
        /// Provider name to pull rules from
        name: String,
    },

    /// Show subscription status and last adopted rules
    Status,
}
