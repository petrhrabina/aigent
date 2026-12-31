//! What a plugin says of itself in its `volt.toml`.

use std::{collections::HashMap, path::PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use lsp::VoltID;

#[derive(Deserialize, Clone, Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub struct VoltActivation {
    pub language: Option<Vec<String>>,
    pub workspace_contains: Option<Vec<String>>,
}

#[derive(Deserialize, Clone, Debug, Serialize, PartialEq, Eq)]
pub struct VoltConfig {
    pub default: Value,
    pub description: String,
}

#[derive(Deserialize, Clone, Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub struct VoltMetadata {
    pub name: String,
    pub version: String,
    pub display_name: String,
    pub author: String,
    pub description: String,
    pub icon: Option<String>,
    pub repository: Option<String>,
    pub wasm: Option<String>,
    pub color_themes: Option<Vec<String>>,
    pub icon_themes: Option<Vec<String>>,
    pub dir: Option<PathBuf>,
    pub activation: Option<VoltActivation>,
    pub config: Option<HashMap<String, VoltConfig>>,
}

impl VoltMetadata {
    #[must_use]
    pub fn id(&self) -> VoltID {
        VoltID::from(self)
    }
}

impl From<VoltMetadata> for VoltID {
    fn from(volt: VoltMetadata) -> Self {
        Self {
            author: volt.author,
            name: volt.name,
        }
    }
}

impl From<&VoltMetadata> for VoltID {
    fn from(volt: &VoltMetadata) -> Self {
        Self {
            author: volt.author.clone(),
            name: volt.name.clone(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{VoltID, VoltMetadata};

    #[test]
    fn test_volt_metadata_id() {
        let volt_metadata = VoltMetadata {
            name: "plugin".to_string(),
            version: "0.1".to_string(),
            display_name: "Plugin".to_string(),
            author: "Author".to_string(),
            description: "Useful plugin".to_string(),
            icon: None,
            repository: None,
            wasm: None,
            color_themes: None,
            icon_themes: None,
            dir: std::env::current_dir().unwrap().canonicalize().ok(),
            activation: None,
            config: None,
        };
        let volt_id = VoltID {
            author: "Author".to_string(),
            name: "plugin".to_string(),
        };

        assert_eq!(volt_metadata.id(), volt_id);
        assert_eq!(
            <VoltID as From<&VoltMetadata>>::from(&volt_metadata),
            volt_id
        );
        assert_eq!(
            <VoltID as From<VoltMetadata>>::from(volt_metadata.clone()),
            volt_id
        );
        assert_eq!(
            <&VoltMetadata as Into<VoltID>>::into(&volt_metadata),
            volt_id
        );
        assert_eq!(<VoltMetadata as Into<VoltID>>::into(volt_metadata), volt_id);
    }
}
