use clap::{Parser, Subcommand};

#[derive(Parser, Debug)]
#[command(
    name = "mhq",
    version,
    disable_help_flag = true,
    about = "Shell-friendly mihomo CLI: one-line region switching",
    long_about = "mhq is a shell-friendly wrapper around mihomo's external-controller API.\n\
                  \n\
                  The core workflow is `mhq region <abbr>` (alias: `mhq rg <abbr>`)\n\
                  to list candidates in a region, optionally `--test` to measure\n\
                  latency, then `mhq region <abbr> <N>` to switch to candidate #N.",
    after_help = "EXAMPLES:\n\
        \x20 mhq                                show current node + outbound IP\n\
        \x20 mhq region sg                      list SG candidates (no latency)\n\
        \x20 mhq rg sg                          same as above (rg = region alias)\n\
        \x20 mhq region sg --test               list + measure latency, sorted\n\
        \x20 mhq region sg --filter 万兆        list, filtered by node-name substring\n\
        \x20 mhq region sg 2                    switch to candidate #2 from last list\n\
        \n\
        REGION SHORTCUTS:\n\
        \x20 sg hk jp us tw kr de uk au ru fr nl ca tr in vn th my ph mo\n\
        \x20 (custom mappings via [regions] in ~/.config/mhq/config.toml)\n\
        \n\
        SEE ALSO:\n\
        \x20 mhq rule --help    manage custom rules (survive subscription refresh)\n\
        \x20 mhq sub --help     manage proxy subscriptions"
)]
pub struct Cli {
    /// mihomo external-controller URL (e.g. http://127.0.0.1:9090)
    #[arg(long, global = true, env = "MHQ_API", hide_env = true)]
    pub api: Option<String>,

    /// mihomo API secret
    #[arg(long, global = true, env = "MHQ_SECRET", hide_env = true)]
    pub secret: Option<String>,

    /// proxy-group to switch within (auto-detected from MATCH rule by default)
    #[arg(long, short = 'g', global = true, env = "MHQ_GROUP", hide_env = true)]
    pub group: Option<String>,

    /// JSON output mode
    #[arg(long, global = true)]
    pub json: bool,

    /// Print help
    #[arg(short = 'h', long = "help", global = true, action = clap::ArgAction::HelpShort)]
    help: Option<bool>,

    #[command(subcommand)]
    pub command: Option<Command>,
}

#[derive(Subcommand, Debug)]
pub enum Command {
    /// List nodes in a region (and optionally measure latency / pick one)
    ///
    /// `mhq region sg` lists Singapore candidates without testing.
    /// `mhq region sg --test` measures latency and sorts ascending.
    /// `mhq region sg 2` switches to candidate #2 from the last list cache.
    #[command(alias = "rg")]
    Region {
        /// Region abbreviation: sg / hk / jp / us / tw / kr / ...
        abbr: String,

        /// Switch to candidate #N from the last list (1-based)
        #[arg(conflicts_with_all = ["test", "filter"])]
        index: Option<usize>,

        /// Measure latency and sort by it
        #[arg(long)]
        test: bool,

        /// Filter by node-name substring (e.g. --filter 万兆)
        #[arg(long, short = 'f')]
        filter: Option<String>,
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
    /// Target: DIRECT / REJECT (case-insensitive), or a full group name.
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

    /// List proxy-provider subscriptions
    List {
        /// Show all providers including mihomo's internal Compatible groups
        #[arg(long)]
        all: bool,
    },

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
