use serde::{Deserialize, Serialize};
use structdesc::FieldNames;

#[derive(FieldNames, Debug, Clone, Deserialize, Serialize, Default)]
#[serde(rename_all = "kebab-case")]
pub struct UIConfig {
    #[field_names(desc = "Set the UI scale. Defaults to 1.0")]
    scale: f64,

    #[field_names(
        desc = "Set the UI font family. If empty, it uses system default."
    )]
    pub font_family: String,

    #[field_names(desc = "Set the UI base font size")]
    font_size: usize,

    #[field_names(desc = "Trim whitespace from search results")]
    pub trim_search_results_whitespace: bool,
}

impl UIConfig {
    pub fn scale(&self) -> f64 {
        self.scale.clamp(0.1, 4.0)
    }

    pub fn font_size(&self) -> usize {
        self.font_size.clamp(6, 32)
    }
}
