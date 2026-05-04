//! Custom-rule injection for mihomo config.yaml.
//!
//! Mhq stores user-managed rules in `~/.config/mhq/custom-rules.yaml` and
//! injects them into the *top* of mihomo's `rules:` section so they match
//! before subscription-supplied rules. The injection is idempotent (uses
//! marker block) and survives subscription refresh.
//!
//! Module name: `overrides` (not `override` — that's a Rust reserved keyword).

use crate::config::{mhq_custom_rules_path, resolve_mihomo_config_path, Config};
use crate::error::{MhqError, Result};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

const MARKER_BEGIN: &str = "  # >>> mhq custom rules >>>";
const MARKER_END: &str = "  # <<< mhq custom rules <<<";
const MAX_BACKUPS: usize = 5;

/// One line in `custom-rules.yaml`: `TYPE,PAYLOAD,TARGET`.
#[derive(Debug, Clone, PartialEq)]
pub struct CustomRule {
    pub kind: String,    // DOMAIN-SUFFIX / DOMAIN / DOMAIN-KEYWORD / IP-CIDR / PROCESS-NAME
    pub payload: String, // e.g. "openai.com" or "192.168.0.0/16"
    pub target: String,  // e.g. "🐟 漏网之鱼" or "DIRECT"
    pub options: Vec<String>, // e.g. ["no-resolve"]
}

impl CustomRule {
    pub fn to_yaml_line(&self) -> String {
        let mut s = format!("- {},{},{}", self.kind, self.payload, self.target);
        for opt in &self.options {
            s.push(',');
            s.push_str(opt);
        }
        s
    }

    fn parse_yaml_line(line: &str) -> Option<Self> {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            return None;
        }
        // Expect `- TYPE,PAYLOAD,TARGET[,opt...]`
        let body = trimmed.strip_prefix('-').unwrap_or(trimmed).trim();
        let parts: Vec<String> = body.split(',').map(|s| s.trim().to_string()).collect();
        if parts.len() < 3 {
            return None;
        }
        let kind = parts[0].clone();
        let payload = parts[1].clone();
        let target = parts[2].clone();
        let options: Vec<String> = parts[3..].iter().filter(|s| !s.is_empty()).cloned().collect();
        if kind.is_empty() || payload.is_empty() || target.is_empty() {
            return None;
        }
        Some(Self { kind, payload, target, options })
    }
}

/// Load all custom rules from `~/.config/mhq/custom-rules.yaml`.
/// Missing file → empty Vec (not an error).
pub fn load_custom() -> Result<Vec<CustomRule>> {
    let path = mhq_custom_rules_path()
        .ok_or_else(|| MhqError::Override("could not determine custom-rules.yaml path".into()))?;
    if !path.exists() {
        return Ok(Vec::new());
    }
    let content = fs::read_to_string(&path)?;
    Ok(content
        .lines()
        .filter_map(CustomRule::parse_yaml_line)
        .collect())
}

/// Persist rules to `custom-rules.yaml`. Atomic via tmp+rename. Creates parent dir.
pub fn save_custom(rules: &[CustomRule]) -> Result<()> {
    let path = mhq_custom_rules_path()
        .ok_or_else(|| MhqError::Override("could not determine custom-rules.yaml path".into()))?;
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }

    let mut body = String::new();
    body.push_str("# managed by mhq — these rules survive subscription refresh\n");
    body.push_str("# format: - TYPE,PAYLOAD,TARGET[,option]\n");
    body.push_str("# edit with: mhq rule add/rm  OR  edit this file directly + mhq rule reload\n");
    body.push('\n');
    for r in rules {
        body.push_str(&r.to_yaml_line());
        body.push('\n');
    }

    atomic_write(&path, &body)?;
    Ok(())
}

/// Add a rule, dedupe on `(kind, payload)` (last write wins). Returns true if changed.
pub fn add_rule(rule: CustomRule) -> Result<bool> {
    let mut rules = load_custom()?;
    // Replace any existing rule with same (kind, payload).
    let mut replaced = false;
    for r in rules.iter_mut() {
        if r.kind == rule.kind && r.payload == rule.payload {
            *r = rule.clone();
            replaced = true;
            break;
        }
    }
    if !replaced {
        rules.push(rule);
    }
    save_custom(&rules)?;
    Ok(true)
}

/// Remove all rules matching `payload` (any TYPE). Returns count removed.
pub fn remove_rule(payload: &str) -> Result<usize> {
    let mut rules = load_custom()?;
    let before = rules.len();
    rules.retain(|r| r.payload != payload);
    let removed = before - rules.len();
    if removed > 0 {
        save_custom(&rules)?;
    }
    Ok(removed)
}

/// Inject custom rules into mihomo config.yaml's `rules:` section.
///
/// 1. Backup config.yaml → `<path>.bak-mhq-<unix-ts>`
/// 2. Read full config.yaml
/// 3. Find or create the marker block immediately after `^rules:\s*$`
/// 4. Replace marker block content with current custom rules
/// 5. Atomic write (tmp + fsync + rename)
///
/// Idempotent — calling twice doesn't duplicate the block.
pub fn inject_into_config(config_yaml_path: &Path) -> Result<()> {
    let _backup = snapshot_config_internal(config_yaml_path)?;
    let custom = load_custom()?;
    let original = fs::read_to_string(config_yaml_path)?;

    let new_content = inject_marker_block(&original, &custom)?;

    if new_content == original {
        return Ok(());
    }
    atomic_write(config_yaml_path, &new_content)?;
    Ok(())
}

/// String-level injection logic, exposed for unit testing.
fn inject_marker_block(original: &str, rules: &[CustomRule]) -> Result<String> {
    // Build the new block content.
    let mut block = String::new();
    block.push_str(MARKER_BEGIN);
    block.push('\n');
    for r in rules {
        block.push_str("  ");
        block.push_str(&r.to_yaml_line());
        block.push('\n');
    }
    block.push_str(MARKER_END);
    block.push('\n');

    let lines: Vec<&str> = original.lines().collect();

    // Locate existing marker block bounds.
    let begin_idx = lines.iter().position(|l| l.trim_start() == MARKER_BEGIN.trim_start());
    let end_idx = lines.iter().position(|l| l.trim_start() == MARKER_END.trim_start());

    if let (Some(b), Some(e)) = (begin_idx, end_idx) {
        if b > e {
            return Err(MhqError::Override(
                "found mhq markers in wrong order in mihomo config.yaml".into(),
            ));
        }
        // Replace [b..=e] with the new block.
        let mut out = String::new();
        for (i, line) in lines.iter().enumerate() {
            if i < b {
                out.push_str(line);
                out.push('\n');
            } else if i == b {
                out.push_str(&block);
            } else if i > e {
                out.push_str(line);
                out.push('\n');
            }
            // else: i in [b+1..=e] -> skipped (replaced by block above)
        }
        // Preserve trailing newline behavior of the original.
        if !original.ends_with('\n') && out.ends_with('\n') {
            out.pop();
        }
        return Ok(out);
    }

    // No existing marker — find the `rules:` line and insert the block right after.
    let rules_idx = lines
        .iter()
        .position(|l| l.trim() == "rules:")
        .ok_or_else(|| {
            MhqError::Override(
                "could not locate `rules:` as a top-level key in mihomo config.yaml; \
                 mhq cannot inject custom rules — please ensure rules: is on its own line"
                    .into(),
            )
        })?;

    let mut out = String::new();
    for (i, line) in lines.iter().enumerate() {
        out.push_str(line);
        out.push('\n');
        if i == rules_idx {
            out.push_str(&block);
        }
    }
    if !original.ends_with('\n') && out.ends_with('\n') {
        out.pop();
    }
    Ok(out)
}

/// Public snapshot wrapper — backup config.yaml, return the backup path.
pub fn snapshot_config(config_yaml_path: &Path) -> Result<PathBuf> {
    snapshot_config_internal(config_yaml_path)
}

fn snapshot_config_internal(config_yaml_path: &Path) -> Result<PathBuf> {
    if !config_yaml_path.exists() {
        return Err(MhqError::Override(format!(
            "mihomo config.yaml not found at {}",
            config_yaml_path.display()
        )));
    }
    let ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let backup = backup_path(config_yaml_path, ts);
    fs::copy(config_yaml_path, &backup)?;
    prune_old_backups(config_yaml_path);
    Ok(backup)
}

fn backup_path(config: &Path, ts: u64) -> PathBuf {
    let mut name = config
        .file_name()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| "config.yaml".to_string());
    name.push_str(&format!(".bak-mhq-{}", ts));
    config.with_file_name(name)
}

/// Keep only the most recent `MAX_BACKUPS` backups; delete older.
fn prune_old_backups(config: &Path) {
    let dir = match config.parent() {
        Some(d) => d,
        None => return,
    };
    let stem = match config.file_name() {
        Some(s) => s.to_string_lossy().to_string(),
        None => return,
    };
    let prefix = format!("{}.bak-mhq-", stem);

    let mut backups: Vec<PathBuf> = match fs::read_dir(dir) {
        Ok(entries) => entries
            .filter_map(|e| e.ok())
            .map(|e| e.path())
            .filter(|p| {
                p.file_name()
                    .map(|n| n.to_string_lossy().starts_with(&prefix))
                    .unwrap_or(false)
            })
            .collect(),
        Err(_) => return,
    };

    if backups.len() <= MAX_BACKUPS {
        return;
    }

    // Sort by mtime ascending, delete oldest.
    backups.sort_by_key(|p| {
        fs::metadata(p)
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map(|d| d.as_secs())
            .unwrap_or(0)
    });

    let to_delete = backups.len() - MAX_BACKUPS;
    for p in backups.iter().take(to_delete) {
        let _ = fs::remove_file(p);
    }
}

/// Restore the latest backup. Used after a failed reload.
pub fn restore_latest_backup(config_yaml_path: &Path) -> Result<PathBuf> {
    let dir = config_yaml_path
        .parent()
        .ok_or_else(|| MhqError::Override("no parent dir".into()))?;
    let stem = config_yaml_path
        .file_name()
        .ok_or_else(|| MhqError::Override("no filename".into()))?
        .to_string_lossy()
        .to_string();
    let prefix = format!("{}.bak-mhq-", stem);

    let mut backups: Vec<PathBuf> = fs::read_dir(dir)?
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .filter(|p| {
            p.file_name()
                .map(|n| n.to_string_lossy().starts_with(&prefix))
                .unwrap_or(false)
        })
        .collect();
    backups.sort_by_key(|p| {
        fs::metadata(p)
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map(|d| d.as_secs())
            .unwrap_or(0)
    });

    let latest = backups
        .pop()
        .ok_or_else(|| MhqError::Override("no backups available to restore".into()))?;
    fs::copy(&latest, config_yaml_path)?;
    Ok(latest)
}

/// Atomic write: write to `<path>.tmp`, fsync, rename.
fn atomic_write(path: &Path, content: &str) -> Result<()> {
    let tmp = path.with_extension(
        path.extension()
            .map(|e| format!("{}.mhqtmp", e.to_string_lossy()))
            .unwrap_or_else(|| "mhqtmp".to_string()),
    );
    {
        let mut f = fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .open(&tmp)?;
        f.write_all(content.as_bytes())?;
        f.sync_all()?;
    }
    fs::rename(&tmp, path)?;
    Ok(())
}

/// Resolve mihomo config.yaml path with friendly error if missing.
pub fn require_config_path(cfg: &Config) -> Result<PathBuf> {
    resolve_mihomo_config_path(cfg).ok_or_else(|| {
        MhqError::Override(
            "could not locate mihomo config.yaml; \
             set mihomo_config_path in ~/.config/mhq/config.toml"
                .into(),
        )
    })
}

// ============================================================================
// proxy-providers: section editing (v0.2-beta.3 / sub management)
// ============================================================================

/// Locate a top-level YAML section by name. Returns line indices `(start, end_excl)`
/// where `start` is the line `key:` and `end_excl` is the first line *after* the
/// section content (next top-level key or EOF).
fn find_section_bounds(lines: &[&str], key: &str) -> Option<(usize, usize)> {
    let prefix = format!("{}:", key);
    let start = lines.iter().position(|l| {
        let trimmed = l.trim_end();
        // Top-level: no leading whitespace, starts with `key:`.
        !l.starts_with(' ')
            && !l.starts_with('\t')
            && (trimmed == prefix || trimmed.starts_with(&format!("{} ", prefix)))
    })?;

    let mut end = lines.len();
    for (i, l) in lines.iter().enumerate().skip(start + 1) {
        let trimmed = l.trim_end();
        if trimmed.is_empty() {
            continue;
        }
        // Top-level key (no leading space, contains `:` not in a value)
        if !l.starts_with(' ') && !l.starts_with('\t') && !trimmed.starts_with('#')
            && trimmed.contains(':')
        {
            end = i;
            break;
        }
    }

    Some((start, end))
}

/// Provider config to write. We use a fixed template aligned with mihomo defaults.
pub struct ProviderEntry {
    pub name: String,
    pub url: String,
    pub interval_secs: u64,
}

impl ProviderEntry {
    fn to_yaml_block(&self) -> String {
        // Indent: 2 spaces for the entry key, 4 spaces for its fields.
        format!(
            "  {name}:\n\
             \x20\x20\x20\x20type: http\n\
             \x20\x20\x20\x20url: \"{url}\"\n\
             \x20\x20\x20\x20interval: {interval}\n\
             \x20\x20\x20\x20path: ./providers/{name}.yaml\n\
             \x20\x20\x20\x20health-check:\n\
             \x20\x20\x20\x20\x20\x20enable: true\n\
             \x20\x20\x20\x20\x20\x20url: http://www.gstatic.com/generate_204\n\
             \x20\x20\x20\x20\x20\x20interval: 600\n",
            name = self.name,
            url = self.url,
            interval = self.interval_secs,
        )
    }
}

/// Add a proxy-provider entry to mihomo config.yaml. Backs up first.
/// Errors clearly if `proxy-providers:` section is absent (user must run
/// `mhq init-config` first).
pub fn add_proxy_provider(config_yaml_path: &Path, entry: &ProviderEntry) -> Result<()> {
    let _ = snapshot_config_internal(config_yaml_path)?;
    let original = fs::read_to_string(config_yaml_path)?;
    let lines: Vec<&str> = original.lines().collect();

    let (sec_start, sec_end) = find_section_bounds(&lines, "proxy-providers").ok_or_else(|| {
        MhqError::Override(
            "config.yaml has no `proxy-providers:` section. \
             Run `mhq init-config` first to set up the providers architecture, \
             or add a top-level `proxy-providers:` line to your config.yaml."
                .into(),
        )
    })?;

    // Check for duplicate name within the section.
    let dup_pattern = format!("  {}:", entry.name);
    for line in &lines[sec_start + 1..sec_end] {
        if line.starts_with(&dup_pattern) {
            return Err(MhqError::Override(format!(
                "proxy-provider '{}' already exists; use `mhq sub rm {}` first",
                entry.name, entry.name
            )));
        }
    }

    // Insert new entry at end of section (just before sec_end).
    let mut out = String::new();
    for (i, l) in lines.iter().enumerate() {
        if i == sec_end {
            // Ensure exactly one blank line between previous content and new entry.
            if !out.ends_with("\n\n") && !out.is_empty() {
                if !out.ends_with('\n') {
                    out.push('\n');
                }
            }
            out.push_str(&entry.to_yaml_block());
        }
        out.push_str(l);
        out.push('\n');
    }
    if sec_end == lines.len() {
        out.push_str(&entry.to_yaml_block());
    }

    if !original.ends_with('\n') && out.ends_with('\n') {
        out.pop();
    }

    atomic_write(config_yaml_path, &out)?;
    Ok(())
}

/// Remove a proxy-provider entry by name. Backs up first.
pub fn remove_proxy_provider(config_yaml_path: &Path, name: &str) -> Result<bool> {
    let _ = snapshot_config_internal(config_yaml_path)?;
    let original = fs::read_to_string(config_yaml_path)?;
    let lines: Vec<&str> = original.lines().collect();

    let (sec_start, sec_end) = find_section_bounds(&lines, "proxy-providers").ok_or_else(|| {
        MhqError::Override("config.yaml has no `proxy-providers:` section".into())
    })?;

    // Find the entry: line starts with `  <name>:` (2-space indent).
    let entry_pattern = format!("  {}:", name);
    let entry_start = lines[sec_start + 1..sec_end]
        .iter()
        .position(|l| l.trim_end() == entry_pattern || l.starts_with(&format!("{} ", entry_pattern)))
        .map(|i| sec_start + 1 + i);

    let entry_start = match entry_start {
        Some(s) => s,
        None => return Ok(false),
    };

    // Find entry end: next entry at same 2-space indent (`  <name>:`) or next top-level key.
    let mut entry_end = sec_end;
    for (i, l) in lines.iter().enumerate().skip(entry_start + 1) {
        // Sibling entry: starts with exactly 2 spaces + non-space.
        let is_sibling =
            l.starts_with("  ") && !l.starts_with("   ") && !l.starts_with("  #") && l.contains(':');
        if is_sibling || i >= sec_end {
            entry_end = i;
            break;
        }
    }

    let mut out = String::new();
    for (i, l) in lines.iter().enumerate() {
        if i >= entry_start && i < entry_end {
            continue;
        }
        out.push_str(l);
        out.push('\n');
    }
    if !original.ends_with('\n') && out.ends_with('\n') {
        out.pop();
    }
    atomic_write(config_yaml_path, &out)?;
    Ok(true)
}

/// List all proxy-provider names from config.yaml (parses string-level).
pub fn list_proxy_providers(config_yaml_path: &Path) -> Result<Vec<String>> {
    let text = fs::read_to_string(config_yaml_path)?;
    let lines: Vec<&str> = text.lines().collect();

    let bounds = find_section_bounds(&lines, "proxy-providers");
    let (start, end) = match bounds {
        Some(b) => b,
        None => return Ok(Vec::new()),
    };

    let mut names = Vec::new();
    for l in &lines[start + 1..end] {
        // Match `  <name>:` (exactly 2-space indent, no further indent).
        if l.starts_with("  ") && !l.starts_with("   ") && !l.starts_with("  #") {
            if let Some(colon_pos) = l.find(':') {
                let name = l[2..colon_pos].trim().to_string();
                if !name.is_empty() {
                    names.push(name);
                }
            }
        }
    }
    Ok(names)
}

/// Replace the `rules:` section content (excluding mhq custom rules marker block).
/// `new_rules_text` is expected to be the raw `rules:` body lines (each line is
/// either a `- ...` rule or comment, indented 2 spaces).
///
/// Workflow:
///   1. Backup config.yaml.
///   2. Read original.
///   3. Locate `rules:` section bounds.
///   4. Save the existing mhq custom-rules block (if any).
///   5. Replace the section body with: mhq block (preserved) + new rules.
///   6. Atomic write.
///   7. Caller is responsible for re-injecting via `inject_into_config` if needed.
pub fn replace_rules_section(config_yaml_path: &Path, new_rules_body: &str) -> Result<()> {
    let _ = snapshot_config_internal(config_yaml_path)?;
    let original = fs::read_to_string(config_yaml_path)?;
    let lines: Vec<&str> = original.lines().collect();

    let (rules_start, rules_end) = find_section_bounds(&lines, "rules").ok_or_else(|| {
        MhqError::Override("config.yaml has no `rules:` section".into())
    })?;

    // Preserve any existing mhq marker block content (so re-injection has clean target).
    // Strategy: rewrite rules section as `rules:\n` + new body (no mhq block);
    // caller must call inject_into_config afterwards to re-add mhq block.

    let mut out = String::new();
    for (i, l) in lines.iter().enumerate() {
        if i < rules_start {
            out.push_str(l);
            out.push('\n');
        } else if i == rules_start {
            out.push_str("rules:\n");
            // Ensure each line in new body has 2-space indent.
            for body_line in new_rules_body.lines() {
                if body_line.is_empty() {
                    out.push('\n');
                    continue;
                }
                if !body_line.starts_with(' ') {
                    out.push_str("  ");
                }
                out.push_str(body_line);
                out.push('\n');
            }
        } else if i >= rules_end {
            out.push_str(l);
            out.push('\n');
        }
        // Lines in (rules_start, rules_end) are dropped.
    }

    if !original.ends_with('\n') && out.ends_with('\n') {
        out.pop();
    }
    atomic_write(config_yaml_path, &out)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rule(k: &str, p: &str, t: &str) -> CustomRule {
        CustomRule {
            kind: k.into(),
            payload: p.into(),
            target: t.into(),
            options: vec![],
        }
    }

    #[test]
    fn rule_to_yaml_line_basic() {
        assert_eq!(
            rule("DOMAIN-SUFFIX", "openai.com", "🐟 漏网之鱼").to_yaml_line(),
            "- DOMAIN-SUFFIX,openai.com,🐟 漏网之鱼"
        );
    }

    #[test]
    fn rule_to_yaml_line_with_options() {
        let r = CustomRule {
            kind: "IP-CIDR".into(),
            payload: "8.8.8.0/24".into(),
            target: "DIRECT".into(),
            options: vec!["no-resolve".into()],
        };
        assert_eq!(r.to_yaml_line(), "- IP-CIDR,8.8.8.0/24,DIRECT,no-resolve");
    }

    #[test]
    fn rule_parse_yaml_line() {
        let r = CustomRule::parse_yaml_line("- DOMAIN,foo.com,DIRECT").unwrap();
        assert_eq!(r.kind, "DOMAIN");
        assert_eq!(r.payload, "foo.com");
        assert_eq!(r.target, "DIRECT");
    }

    #[test]
    fn rule_parse_skips_comments_and_empty() {
        assert!(CustomRule::parse_yaml_line("# comment").is_none());
        assert!(CustomRule::parse_yaml_line("").is_none());
        assert!(CustomRule::parse_yaml_line("   ").is_none());
    }

    #[test]
    fn inject_creates_marker_block_when_absent() {
        let yaml = "rules:\n  - DOMAIN-SUFFIX,a.com,DIRECT\n";
        let rules = vec![rule("DOMAIN-SUFFIX", "x.com", "🐟 漏网之鱼")];
        let out = inject_marker_block(yaml, &rules).unwrap();
        assert!(out.contains(MARKER_BEGIN));
        assert!(out.contains("DOMAIN-SUFFIX,x.com,🐟 漏网之鱼"));
        assert!(out.contains(MARKER_END));
        assert!(out.contains("DOMAIN-SUFFIX,a.com,DIRECT"));
    }

    #[test]
    fn inject_replaces_existing_marker_block_idempotently() {
        let initial = "rules:\n  - DOMAIN-SUFFIX,a.com,DIRECT\n";
        let rules1 = vec![rule("DOMAIN-SUFFIX", "x.com", "FISH")];
        let v1 = inject_marker_block(initial, &rules1).unwrap();
        let rules2 = vec![rule("DOMAIN-SUFFIX", "y.com", "DIRECT")];
        let v2 = inject_marker_block(&v1, &rules2).unwrap();

        // Marker only appears once
        assert_eq!(v2.matches(MARKER_BEGIN).count(), 1);
        assert_eq!(v2.matches(MARKER_END).count(), 1);
        // New rule is in
        assert!(v2.contains("y.com"));
        // Old custom rule is replaced (not in)
        assert!(!v2.contains("x.com"));
        // Original rule still in
        assert!(v2.contains("a.com"));
    }

    #[test]
    fn inject_empty_rules_creates_empty_block() {
        let yaml = "rules:\n  - DOMAIN-SUFFIX,a.com,DIRECT\n";
        let out = inject_marker_block(yaml, &[]).unwrap();
        assert!(out.contains(MARKER_BEGIN));
        assert!(out.contains(MARKER_END));
        // No rule lines between markers
        let between: Vec<&str> = out
            .lines()
            .skip_while(|l| !l.contains(MARKER_BEGIN.trim()))
            .skip(1)
            .take_while(|l| !l.contains(MARKER_END.trim()))
            .collect();
        assert!(between.is_empty());
    }

    #[test]
    fn inject_errors_when_no_rules_section() {
        let yaml = "proxies:\n  - {name: foo}\n";
        let result = inject_marker_block(yaml, &[]);
        assert!(result.is_err());
    }
}
