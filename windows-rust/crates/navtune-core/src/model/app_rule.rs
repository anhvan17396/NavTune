use serde::{Deserialize, Serialize};

fn default_one() -> f32 {
    1.0
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppRule {
    #[serde(default)]
    pub app_id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub muted: bool,
    #[serde(default = "default_one")]
    pub volume: f32,
}

impl AppRule {
    pub fn is_neutral(&self) -> bool {
        !self.muted && self.volume >= 0.999
    }
}
