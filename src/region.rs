use std::collections::HashMap;

/// Built-in region abbreviation -> Chinese keyword list.
/// A node name is matched if it `contains` any of the keywords.
pub fn builtin() -> HashMap<&'static str, Vec<&'static str>> {
    HashMap::from([
        ("sg", vec!["新加坡"]),
        ("hk", vec!["香港"]),
        ("jp", vec!["日本"]),
        ("us", vec!["美国", "美利坚"]),
        ("tw", vec!["台湾"]),
        ("kr", vec!["韩国"]),
        ("de", vec!["德国"]),
        ("uk", vec!["英国"]),
        ("au", vec!["澳大利亚", "澳洲"]),
        ("ru", vec!["俄罗斯", "俄国"]),
        ("fr", vec!["法国"]),
        ("nl", vec!["荷兰"]),
        ("ca", vec!["加拿大"]),
        ("tr", vec!["土耳其"]),
        ("in", vec!["印度"]),
        ("vn", vec!["越南"]),
        ("th", vec!["泰国"]),
        ("my", vec!["马来西亚", "马来"]),
        ("ph", vec!["菲律宾"]),
        ("mo", vec!["澳门"]),
    ])
}

/// Resolve an abbreviation (sg/hk/...) to the list of keywords used for matching.
/// User-defined regions in config.toml override built-ins.
pub fn resolve(abbr: &str, custom: &HashMap<String, Vec<String>>) -> Option<Vec<String>> {
    let key = abbr.to_lowercase();
    if let Some(kws) = custom.get(&key) {
        return Some(kws.clone());
    }
    builtin()
        .get(key.as_str())
        .map(|v| v.iter().map(|s| s.to_string()).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builtin_resolves() {
        let custom = HashMap::new();
        assert_eq!(resolve("sg", &custom), Some(vec!["新加坡".to_string()]));
        assert_eq!(
            resolve("us", &custom),
            Some(vec!["美国".to_string(), "美利坚".to_string()])
        );
    }

    #[test]
    fn case_insensitive() {
        let custom = HashMap::new();
        assert_eq!(resolve("SG", &custom), Some(vec!["新加坡".to_string()]));
    }

    #[test]
    fn custom_overrides_builtin() {
        let mut custom = HashMap::new();
        custom.insert("sg".to_string(), vec!["Singapore".to_string()]);
        assert_eq!(
            resolve("sg", &custom),
            Some(vec!["Singapore".to_string()])
        );
    }

    #[test]
    fn unknown_abbr_returns_none() {
        let custom = HashMap::new();
        assert_eq!(resolve("zz", &custom), None);
    }
}
