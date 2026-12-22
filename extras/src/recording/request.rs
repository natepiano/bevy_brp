//! Validate the recording destination and timing before starting a worker.

use std::num::NonZeroU32;
use std::path::PathBuf;

use bevy_remote::BrpError;
use bevy_remote::BrpResult;
use serde::Deserialize;
use serde_json::Value;

use super::constants::MAX_FPS;
use super::constants::MAX_SECONDS;
use super::constants::sixty;
use crate::brp_request;
use crate::brp_request::EmptyParamsPolicy;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Request {
    pub(super) path:        PathBuf,
    #[serde(default = "sixty")]
    pub(super) fps:         NonZeroU32,
    #[serde(default = "sixty")]
    pub(super) max_seconds: NonZeroU32,
}

impl Request {
    pub(super) fn parse(params: Option<Value>) -> BrpResult<Self> {
        let mut request: Self = brp_request::parse_request(params, EmptyParamsPolicy::Reject)?;
        for (field, value, limit) in [
            ("fps", request.fps.get(), MAX_FPS),
            ("max_seconds", request.max_seconds.get(), MAX_SECONDS),
        ] {
            if value > limit {
                return Err(brp_request::invalid_params(format!(
                    "{field} must be from 1 to {limit}. Got {value}"
                )));
            }
        }
        if request
            .path
            .as_os_str()
            .as_encoded_bytes()
            .last()
            .is_some_and(|&byte| std::path::is_separator(char::from(byte)))
            || request.path.extension().is_none_or(|ext| ext != "mp4")
        {
            return Err(brp_request::invalid_params(
                "The recording path must end in .mp4".into(),
            ));
        }
        request.path = std::path::absolute(request.path).map_err(BrpError::internal)?;
        if request.path.parent().is_none_or(|folder| !folder.is_dir()) || request.path.is_dir() {
            return Err(brp_request::invalid_params(format!(
                "Specify a file in an existing folder for {}",
                request.path.display()
            )));
        }
        Ok(request)
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    #[test]
    fn refuses_invalid_recording_requests() {
        for (field, limit, positional) in [
            ("fps", 120, json!(["clip.mp4", 121, 60])),
            ("max_seconds", 600, json!(["clip.mp4", 60, 601])),
        ] {
            let named = |value| json!({"path":"clip.mp4", (field):value});
            assert!(Request::parse(Some(named(limit))).is_ok());
            let value = limit + 1;
            for params in [named(value), positional] {
                let result = Request::parse(Some(params));
                assert!(
                    matches!(&result, Err(error) if error.code == bevy_remote::error_codes::INVALID_PARAMS
                    && error.message == format!("{field} must be from 1 to {limit}. Got {value}")),
                    "{field} = {value}: {:?}",
                    result.err()
                );
            }
        }
        for params in [
            json!({}),
            json!({"path":"clip.mov"}),
            json!({"path":"clip.mp4/"}),
            json!({"path":"clip.mp4", "fps":0}),
            json!({"path":"clip.mp4", "max_seconds":0}),
            json!({"path":"clip.mp4", "encoder":"other"}),
        ] {
            assert!(Request::parse(Some(params)).is_err());
        }
    }
}
