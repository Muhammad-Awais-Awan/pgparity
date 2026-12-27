use thiserror::Error;

pub type Result<T> = std::result::Result<T, Error>;

#[derive(Debug, Error)]
pub enum Error {
    #[error("{0}")]
    Message(String),

    #[error("configuration error: {0}")]
    Config(String),

    #[error("oracle driver error: {0}")]
    Oracle(String),

    #[error("postgres driver error: {0}")]
    Postgres(String),

    #[error("unsafe routine `{routine}` refused: {reasons}. Re-run with --allow-unsafe against a disposable clone.")]
    UnsafeRoutine { routine: String, reasons: String },

    #[error("io error: {0}")]
    Io(#[from] std::io::Error),

    #[error("json error: {0}")]
    Json(#[from] serde_json::Error),

    #[error("yaml error: {0}")]
    Yaml(#[from] serde_yaml::Error),

    #[error("toml decode error: {0}")]
    TomlDe(#[from] toml::de::Error),

    #[error("http error: {0}")]
    Http(String),
}

impl Error {
    pub fn msg(msg: impl Into<String>) -> Self {
        Self::Message(msg.into())
    }
}
