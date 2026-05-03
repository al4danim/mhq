# mhq

> Shell-friendly mihomo CLI — one-line region switching, no TUI.

```bash
mhq sg          # switch to fastest Singapore node
mhq hk          # switch to fastest Hong Kong node
mhq us          # switch to fastest US node
mhq now         # show current node
mhq ip          # show outbound IP
```

That's it. No interactive menus, no curl-and-jq dance, no shell function library to maintain.

## Why

| | mhq | mihomosh | mihoro | clashctl |
|---|---|---|---|---|
| Region shortcut (`sg`/`hk`/`us`) | ✅ | ❌ | ❌ | ❌ |
| Non-interactive (scriptable) | ✅ | ❌ (TUI) | partial | ❌ |
| Single static binary | ✅ | ✅ | ✅ | ✅ |
| Switch nodes by latency | ✅ | ✅ | ❌ | partial |

mhq is the tool you want when you ssh into a box and need to switch nodes from a script — not a polished UI for browsing 300 proxies.

## Install

### Pre-built binary

```bash
# macOS (Apple Silicon)
curl -L https://github.com/al4danim/mhq/releases/latest/download/mhq-aarch64-apple-darwin.tar.gz | tar xz

# Linux x86_64 (musl, also works on Alpine/Debian/Ubuntu)
curl -L https://github.com/al4danim/mhq/releases/latest/download/mhq-x86_64-unknown-linux-musl.tar.gz | tar xz

# Linux ARM64
curl -L https://github.com/al4danim/mhq/releases/latest/download/mhq-aarch64-unknown-linux-musl.tar.gz | tar xz

# then
mv mhq ~/.local/bin/
```

> macOS Intel (x86_64) is not shipped — Apple has been arm64-only since 2020. Build from source if needed.

### From source

```bash
cargo install --git https://github.com/al4danim/mhq
```

## Configuration

Zero-config if you already use mihomosh — mhq auto-detects its config. Otherwise:

```bash
mhq init                              # generates ~/.config/mhq/config.toml
$EDITOR ~/.config/mhq/config.toml
```

Or use environment variables:

```bash
export MHQ_API="http://127.0.0.1:9090"
export MHQ_SECRET="your-secret"
export MHQ_GROUP="Proxy"              # optional, auto-detected from MATCH rule
```

Or pass per-command flags: `mhq --api ... --secret ... sg`.

Priority: CLI flag > env var > `config.toml` > mihomosh config > built-in defaults.

## Commands

| Command | Description |
|---|---|
| `mhq` | Show current node + outbound IP |
| `mhq now` | Current node of the default group |
| `mhq ip` | Outbound IP via mihomo proxy |
| `mhq sg` / `hk` / `jp` / `us` / `tw` / `kr` | Switch to fastest node in that region |
| `mhq region <中文>` | Generic region switch by Chinese keyword |
| `mhq switch <node>` | Switch to a specific node by exact name |
| `mhq test [--top N]` | Test all nodes in default group, sort by latency |
| `mhq groups` | List all proxy-groups and their current `now` |
| `mhq init` | Generate config template |

Global flags: `--api`, `--secret`, `--group`, `--json`, `--no-color`.

## Region codes

Built-in: `sg hk jp us tw kr de uk au ru fr nl ca tr in vn th my ph mo`

Each code maps to one or more Chinese keywords (e.g. `us` → `美国, 美利坚`). Override or add in `[regions]` section of `config.toml` for airports using English/emoji node names.

## What mhq does NOT do

- Subscription management (use mihomosh / mihoro)
- Service control / launchd / systemd (use mihoro)
- Interactive TUI (use mihomosh)
- Web dashboard

mhq is intentionally narrow: switch nodes, fast, from a shell.

## License

MIT
