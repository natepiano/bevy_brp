//! `brp_extras/click_mouse` tool - Click mouse button

use bevy_brp_mcp_macros::ParamStruct;
use bevy_brp_mcp_macros::ResultStruct;
use schemars::JsonSchema;
use serde::Deserialize;
use serde::Serialize;
use serde_json::Value;

use crate::brp_tools::Port;
use crate::brp_tools::mouse::Modifier;
use crate::brp_tools::mouse::MouseButtonWrapper;

/// Parameters for the `brp_extras/click_mouse` tool
#[derive(Clone, Deserialize, Serialize, JsonSchema, ParamStruct)]
pub struct ClickMouseParams {
    /// Mouse button to click (Left, Right, Middle, Back, Forward)
    pub button: MouseButtonWrapper,

    /// Keyboard modifiers held for the whole click (Shift, Control, Alt, Super)
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub modifiers: Vec<Modifier>,

    /// Optional window entity ID to target (defaults to primary window)
    #[serde(skip_serializing_if = "Option::is_none")]
    pub window: Option<u64>,

    /// The BRP port (default: 15702)
    #[serde(default)]
    pub port: Port,
}

/// Result for the `brp_extras/click_mouse` tool
#[derive(Serialize, ResultStruct)]
#[brp_result]
pub struct ClickMouseResult {
    /// The raw BRP response
    #[serde(skip_serializing_if = "Option::is_none")]
    #[to_result(skip_if_none)]
    pub result: Option<Value>,

    /// Message template for formatting responses
    #[to_message(message_template = "Mouse button clicked successfully")]
    pub message_template: String,
}

#[cfg(test)]
mod tests {
    use std::error::Error;

    use serde_json::json;

    use super::ClickMouseParams;
    use super::ClickMouseResult;
    use crate::brp_tools::mouse;

    #[test]
    fn params_preserve_modifiers_and_omit_empty_modifiers() -> Result<(), Box<dyn Error>> {
        mouse::assert_params_preserve_modifiers::<ClickMouseParams>(&json!({"button": "Left"}))
    }

    #[test]
    fn params_reject_unknown_modifiers() -> Result<(), Box<dyn Error>> {
        mouse::assert_params_reject_unknown_modifiers::<ClickMouseParams>(json!({"button": "Left"}))
    }

    #[test]
    fn result_preserves_modifier_echo() -> Result<(), Box<dyn Error>> {
        mouse::assert_result_preserves_modifier_echo::<ClickMouseResult>()
    }
}
