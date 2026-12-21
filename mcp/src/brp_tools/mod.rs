mod brp_client;
mod brp_type_guide;
mod constants;
mod gamepad;
mod mouse;
mod port;
mod tools;
mod watch_tools;

// Public exports
//
// We export `JSON_RPC_ERROR_METHOD_NOT_FOUND` so that the `brp_shutdown` tool can determine if
// `brp_mcp_extras` is available, and `HTTP_REQUEST_TIMEOUT` so it can name that budget when it
// reports an unresponsive app
pub use brp_client::BrpClient;
pub use brp_client::BrpToolConfig;
pub use brp_client::FormatCorrectionStatus;
pub use brp_client::HTTP_REQUEST_TIMEOUT;
pub use brp_client::JSON_RPC_ERROR_METHOD_NOT_FOUND;
pub use brp_client::ResponseStatus;
pub use brp_client::ResultStructBrpExt;
pub(crate) use brp_client::method_not_found_message;
//
// Export brp_type_guide tools
pub use brp_type_guide::AllTypeGuidesParams;
pub use brp_type_guide::BrpAllTypeGuides;
pub use brp_type_guide::BrpTypeGuide;
pub use brp_type_guide::BrpTypeName;
pub use brp_type_guide::TypeGuideParams;
pub use constants::BRP_EXTRAS_PORT_ENV_VAR;
pub use constants::MAX_VALID_PORT;
pub use port::Port;
//
// Export all tool parameter and result structs via the tools facade
pub use tools::BrpExecute;
pub use tools::BrpExtrasScreenshot;
pub use tools::BrpListAgentTools;
pub use tools::ClickMouseParams;
pub use tools::ClickMouseResult;
pub use tools::ConnectGamepadParams;
pub use tools::ConnectGamepadResult;
pub use tools::DespawnEntityParams;
pub use tools::DespawnEntityResult;
pub use tools::DisconnectGamepadParams;
pub use tools::DisconnectGamepadResult;
pub use tools::DoubleClickMouseParams;
pub use tools::DoubleClickMouseResult;
pub use tools::DoubleTapGestureParams;
pub use tools::DoubleTapGestureResult;
pub use tools::DragMouseParams;
pub use tools::DragMouseResult;
pub use tools::ExecuteParams;
pub use tools::FindEntitiesByNameParams;
pub use tools::GetComponentsParams;
pub use tools::GetComponentsResult;
pub use tools::GetDiagnosticsParams;
pub use tools::GetDiagnosticsResult;
pub use tools::GetResourcesParams;
pub use tools::GetResourcesResult;
pub use tools::InsertComponentsParams;
pub use tools::InsertComponentsResult;
pub use tools::InsertResourcesParams;
pub use tools::InsertResourcesResult;
pub use tools::ListAgentToolsParams;
pub use tools::ListComponentsParams;
pub use tools::ListComponentsResult;
pub use tools::ListResourcesParams;
pub use tools::ListResourcesResult;
pub use tools::MoveMouseParams;
pub use tools::MoveMouseResult;
pub use tools::MutateComponentsParams;
pub use tools::MutateComponentsResult;
pub use tools::MutateResourcesParams;
pub use tools::MutateResourcesResult;
pub use tools::PinchGestureParams;
pub use tools::PinchGestureResult;
pub use tools::QueryParams;
pub use tools::QueryResult;
pub use tools::RegistrySchemaParams;
pub use tools::RegistrySchemaResult;
pub use tools::RemoveComponentsParams;
pub use tools::RemoveComponentsResult;
pub use tools::RemoveResourcesParams;
pub use tools::RemoveResourcesResult;
pub use tools::ReparentEntitiesParams;
pub use tools::ReparentEntitiesResult;
pub use tools::RotationGestureParams;
pub use tools::RotationGestureResult;
pub use tools::RpcDiscoverParams;
pub use tools::RpcDiscoverResult;
pub use tools::ScreenshotParams;
pub use tools::ScrollMouseParams;
pub use tools::ScrollMouseResult;
pub use tools::SendGamepadButtonParams;
pub use tools::SendGamepadButtonResult;
pub use tools::SendKeysParams;
pub use tools::SendKeysResult;
pub use tools::SendMouseButtonParams;
pub use tools::SendMouseButtonResult;
pub use tools::SetGamepadAxisParams;
pub use tools::SetGamepadAxisResult;
pub use tools::SetGamepadButtonParams;
pub use tools::SetGamepadButtonResult;
pub use tools::SetWindowTitleParams;
pub use tools::SetWindowTitleResult;
pub use tools::SpawnEntityParams;
pub use tools::SpawnEntityResult;
pub use tools::StartRecordingParams;
pub use tools::StartRecordingResult;
pub use tools::StopRecordingParams;
pub use tools::StopRecordingResult;
pub use tools::TriggerEventParams;
pub use tools::TriggerEventResult;
pub use tools::TypeTextParams;
pub use tools::TypeTextResult;
pub use tools::WorldFindEntitiesByName;
//
// Export watch tools
pub use watch_tools::BevyListWatch;
pub use watch_tools::BrpListActiveWatches;
pub use watch_tools::BrpStopWatch;
pub use watch_tools::GetComponentsWatchParams;
pub use watch_tools::ListComponentsWatchParams;
pub use watch_tools::StopWatchParams;
pub use watch_tools::WorldGetComponentsWatch;
