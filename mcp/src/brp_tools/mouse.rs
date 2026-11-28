//! Mouse input wrappers used by the `brp_extras/*_mouse` tools.

use schemars::JsonSchema;
use serde::Deserialize;
use serde::Serialize;
#[cfg(test)]
pub(super) use tests::assert_params_preserve_modifiers;
#[cfg(test)]
pub(super) use tests::assert_params_reject_unknown_modifiers;
#[cfg(test)]
pub(super) use tests::assert_result_preserves_modifier_echo;

/// A keyboard modifier held for a whole click or drag.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, JsonSchema)]
pub enum Modifier {
    /// The left Shift key.
    Shift,
    /// The left Control key.
    Control,
    /// The left Alt key.
    Alt,
    /// The left Super key.
    Super,
}

/// Mouse button for BRP operations
#[derive(Debug, Clone, Copy, Serialize, Deserialize, JsonSchema)]
pub enum MouseButtonWrapper {
    /// Left mouse button
    Left,
    /// Right mouse button
    Right,
    /// Middle mouse button (wheel click)
    Middle,
    /// Back navigation button
    Back,
    /// Forward navigation button
    Forward,
}

/// Scroll unit for BRP scroll operations
#[derive(Debug, Clone, Copy, Serialize, Deserialize, JsonSchema)]
pub enum ScrollUnitWrapper {
    /// Line-based scrolling
    Line,
    /// Pixel-based scrolling
    Pixel,
}

/// Shared assertions for mouse tool modifier tests.
#[cfg(test)]
mod tests {
    use std::error::Error;

    use serde::Serialize;
    use serde::de::DeserializeOwned;
    use serde_json::Value;
    use serde_json::json;

    use crate::brp_tools::FormatCorrectionStatus;
    use crate::brp_tools::Port;
    use crate::brp_tools::ResultStructBrpExt;

    /// Check modifier serialization, including empty lists and duplicate values.
    pub(in crate::brp_tools) fn assert_params_preserve_modifiers<P>(
        base_request: &Value,
    ) -> Result<(), Box<dyn Error>>
    where
        P: DeserializeOwned + Serialize,
    {
        for modifiers in [
            None,
            Some(json!([])),
            Some(json!(["Shift", "Control", "Alt", "Super"])),
            Some(json!(["Control", "Shift", "Control"])),
        ] {
            let mut request = base_request.clone();
            if let Some(values) = &modifiers {
                request["modifiers"] = values.clone();
            }
            let params: P = serde_json::from_value(request.clone())?;
            let serialized = serde_json::to_value(params)?;
            request["port"] = json!(Port::default());
            if modifiers
                .as_ref()
                .is_some_and(|values| values == &json!([]))
            {
                request
                    .as_object_mut()
                    .ok_or("Expected a request object")?
                    .remove("modifiers");
            }
            assert_eq!(serialized, request);
        }
        Ok(())
    }

    /// Check that an unknown modifier error names all valid modifiers.
    pub(in crate::brp_tools) fn assert_params_reject_unknown_modifiers<P>(
        mut request: Value,
    ) -> Result<(), Box<dyn Error>>
    where
        P: DeserializeOwned,
    {
        request["modifiers"] = json!(["Hyper"]);
        let error = serde_json::from_value::<P>(request)
            .err()
            .ok_or("Expected an invalid modifier error")?
            .to_string();
        for name in ["Hyper", "Shift", "Control", "Alt", "Super"] {
            assert!(error.contains(name), "Missing {name} in {error}");
        }
        Ok(())
    }

    /// Check that a tool result preserves the extras modifier echo.
    pub(in crate::brp_tools) fn assert_result_preserves_modifier_echo<R>()
    -> Result<(), Box<dyn Error>>
    where
        R: ResultStructBrpExt<
                Args = (
                    Option<Value>,
                    Option<Vec<Value>>,
                    Option<FormatCorrectionStatus>,
                ),
            > + Serialize,
    {
        let response = json!({
            "button": "Left",
            "modifiers": ["Control", "Shift"]
        });
        let result = R::from_brp_client_response((Some(response.clone()), None, None))?;
        let serialized = serde_json::to_value(result)?;
        assert_eq!(serialized["result"], response);
        Ok(())
    }
}
