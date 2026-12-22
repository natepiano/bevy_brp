//! Record the primary window through the native extras recorder.

use std::num::NonZeroU32;

use bevy_brp_mcp_macros::ParamStruct;
use bevy_brp_mcp_macros::ResultStruct;
use schemars::JsonSchema;
use serde::Deserialize;
use serde::Serialize;
use serde_json::Value;

use crate::brp_tools::Port;

const fn sixty() -> NonZeroU32 {
    match NonZeroU32::new(60) {
        Some(value) => value,
        None => NonZeroU32::MIN,
    }
}

/// Parameters for `brp_extras/start_recording`.
#[derive(Clone, Deserialize, Serialize, JsonSchema, ParamStruct)]
#[serde(deny_unknown_fields)]
pub struct StartRecordingParams {
    /// Choose a file with the extension `.mp4` in an existing folder on the app host.
    pub path:        String,
    /// Frames per second. Use an integer from 1 to 120. The default is 60.
    #[serde(default = "sixty")]
    pub fps:         NonZeroU32,
    /// Maximum duration in seconds. Use an integer from 1 to 600. The default is 60.
    #[serde(default = "sixty")]
    pub max_seconds: NonZeroU32,
    /// The BRP port defaults to 15702.
    #[serde(default)]
    pub port:        Port,
}

/// Parameters for `brp_extras/stop_recording`.
#[derive(Clone, Deserialize, Serialize, JsonSchema, ParamStruct)]
#[serde(deny_unknown_fields)]
pub struct StopRecordingParams {
    /// The BRP port defaults to 15702.
    #[serde(default)]
    pub port: Port,
}

/// The app reports the destination and video settings when recording starts.
#[derive(Serialize, ResultStruct)]
#[brp_result]
pub struct StartRecordingResult {
    /// The original BRP result.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[to_result(skip_if_none)]
    pub result:           Option<Value>,
    /// The message includes the requested path.
    #[to_message(message_template = "Recording to {path}")]
    pub message_template: String,
}

/// The app reports the file details and stop reason when the MP4 is complete.
#[derive(Serialize, ResultStruct)]
#[brp_result]
pub struct StopRecordingResult {
    /// The original BRP result.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[to_result(skip_if_none)]
    pub result:           Option<Value>,
    /// The message confirms that the app saved the recording.
    #[to_message(message_template = "Recording saved")]
    pub message_template: String,
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::tool;
    use crate::tool::ToolName;

    const PATH: &str = "clip.mp4";

    #[test]
    fn recording_start_requires_only_path_in_the_client_schema() -> Result<(), &'static str> {
        let tool = tool::get_all_tool_definitions()
            .into_iter()
            .find(|definition| definition.tool_name == ToolName::BrpExtrasStartRecording)
            .ok_or("missing start recording tool")?
            .to_tool();
        assert_eq!(tool.input_schema["required"], json!(["path"]));
        let properties = &tool.input_schema["properties"];
        assert_eq!(properties["path"]["type"], "string");
        for key in ["fps", "max_seconds", "port"] {
            assert!(properties[key].is_object(), "missing parameter {key}");
        }
        Ok(())
    }

    #[test]
    fn recording_start_schema_and_wire_keep_defaults_and_overrides() -> serde_json::Result<()> {
        let schema = serde_json::to_value(schemars::schema_for!(StartRecordingParams))?;
        assert_eq!(schema["required"], json!(["path"]));
        assert_eq!(schema["properties"]["path"]["type"], "string");
        for key in ["fps", "max_seconds"] {
            assert_eq!(schema["properties"][key]["default"], 60);
            assert_eq!(schema["properties"][key]["type"], "integer");
        }
        assert_eq!(schema["properties"]["port"]["default"], 15_702);
        let defaults: StartRecordingParams = serde_json::from_value(json!({"path": PATH}))?;
        assert_eq!(
            serde_json::to_value(defaults)?,
            json!({"path": PATH, "fps": 60, "max_seconds": 60, "port": 15_702})
        );
        let request = json!({"path": PATH, "fps": 24, "max_seconds": 10, "port": 15_703});
        let params: StartRecordingParams = serde_json::from_value(request.clone())?;
        assert_eq!(serde_json::to_value(params)?, request);
        Ok(())
    }

    #[test]
    fn recording_rejects_zero_and_unknown_parameters() {
        for request in [
            json!({"path": PATH, "fps": 0}),
            json!({"path": PATH, "max_seconds": 0}),
            json!({"path": PATH, "encoder": "other"}),
        ] {
            assert!(serde_json::from_value::<StartRecordingParams>(request).is_err());
        }
        assert!(serde_json::from_value::<StopRecordingParams>(json!({"path": PATH})).is_err());
    }

    #[test]
    fn registry_contains_only_start_and_stop_recording() {
        let mut names = tool::get_all_tool_definitions()
            .into_iter()
            .map(|definition| definition.tool_name.to_string())
            .filter(|name| name.contains("recording"))
            .collect::<Vec<_>>();
        names.sort_unstable();
        assert_eq!(
            names,
            ["brp_extras_start_recording", "brp_extras_stop_recording"]
        );
    }
}
