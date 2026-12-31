use std::fmt;

/// 统一错误类型：code 与 Node 版保持一致，便于对照与前端映射。
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct SgError {
    pub code: String,
    pub message: String,
}

impl SgError {
    pub fn new(code: &str, message: impl Into<String>) -> Self {
        Self {
            code: code.to_string(),
            message: message.into(),
        }
    }

    pub fn bad_storage(message: impl Into<String>) -> Self {
        Self::new("BAD_STORAGE_FILE", message)
    }

    pub fn is_code(&self, code: &str) -> bool {
        self.code == code
    }
}

impl fmt::Display for SgError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "[{}] {}", self.code, self.message)
    }
}

impl std::error::Error for SgError {}
