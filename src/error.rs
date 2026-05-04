use thiserror::Error;

#[derive(Error, Debug)]
pub enum MhqError {
    #[error("network error: {0}")]
    Network(String),

    #[error("authentication failed: secret may be wrong or missing")]
    Auth,

    #[error("config error: {0}")]
    Config(String),

    #[error("no nodes match: {0}")]
    NoNodesFound(String),

    #[error("switch failed: {0}")]
    SwitchFailed(String),

    #[error("cache error: {0}")]
    Cache(String),

    #[error("rule/config edit failed: {0}")]
    Override(String),

    #[error("io error: {0}")]
    Io(#[from] std::io::Error),

    #[error("json error: {0}")]
    Json(#[from] serde_json::Error),

    #[error("yaml error: {0}")]
    Yaml(#[from] serde_yaml::Error),

    #[error("toml parse error: {0}")]
    TomlDe(#[from] toml::de::Error),
}

pub type Result<T> = std::result::Result<T, MhqError>;

impl MhqError {
    /// Exit code mapping: 0=ok, 1=generic, 2=config/auth, 3=no matching nodes,
    /// 4=cache invalid / picker out of range.
    pub fn exit_code(&self) -> i32 {
        match self {
            MhqError::Auth
            | MhqError::Config(_)
            | MhqError::Io(_)
            | MhqError::TomlDe(_)
            | MhqError::Yaml(_) => 2,
            MhqError::NoNodesFound(_) => 3,
            MhqError::Cache(_) => 4,
            MhqError::Override(_) => 5,
            _ => 1,
        }
    }
}

impl From<ureq::Error> for MhqError {
    fn from(err: ureq::Error) -> Self {
        match err {
            ureq::Error::Status(401, _) | ureq::Error::Status(403, _) => MhqError::Auth,
            ureq::Error::Status(code, resp) => {
                let body = resp.into_string().unwrap_or_default();
                MhqError::Network(format!("HTTP {} {}", code, body.lines().next().unwrap_or("")))
            }
            ureq::Error::Transport(t) => MhqError::Network(t.to_string()),
        }
    }
}
