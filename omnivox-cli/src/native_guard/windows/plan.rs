//! Private launch authority captured before the owner can retire old speech.
//! The identity covers the resolved invocation, not executable bytes. Existing
//! payload verification, worker managed-asset checks and helper handshake remain
//! in place. Plan preparation does no filesystem I/O on the guard control thread.
use super::helper_wire;
use anyhow::{Context, Result};
use omnivox_tts::engine_configuration::EngineOrigin;
use omnivox_tts::helper_engine::HelperEngineConfig;
use omnivox_tts::voice_library::local::Startup;

#[derive(Clone)]
pub(super) struct Helper {
    pub config: HelperEngineConfig,
    pub identity: String,
}
#[derive(Clone)]
pub(super) struct Plan {
    pub helpers: Vec<Helper>,
}

// Below the native wait-set limit, including control I/O and the worker.
pub(super) const MAX_HELPERS: usize = 8;

impl Plan {
    pub fn validate(startup: &Startup) -> Result<()> {
        let snapshot = startup
            .engines
            .as_ref()
            .context("guard requires an engine snapshot")?;
        for entry in snapshot
            .resolved()
            .registrations()
            .filter(|entry| entry.enabled)
        {
            // A reserved OpenEVV ID without a runtime has no launch plan.
            // Configured OpenEVV remains outside the qualified guard profile.
            if entry.engine_id == "openevv"
                && entry.origin == EngineOrigin::ShippedHelper
                && entry.helper.is_none()
                && entry.unavailable.is_some()
            {
                continue;
            }
            anyhow::ensure!(
                matches!(
                    entry.engine_id.as_str(),
                    "espeak"
                        | "winrt"
                        | "flite"
                        | "rutts"
                        | "tgspeechbox"
                        | "clarus"
                        | "eloquence"
                        | "dectalk"
                        | "rhvoice"
                ) && entry.origin != EngineOrigin::ExternalHelper,
                "Windows guarded startup does not yet support this engine: {}",
                entry.engine_id
            );
        }
        Ok(())
    }
    pub fn prepare(startup: &Startup) -> Result<Self> {
        Self::validate(startup)?;
        let helpers = startup
            .engines
            .as_ref()
            .unwrap()
            .resolved()
            .registrations()
            .filter(|entry| entry.enabled && entry.unavailable.is_none())
            .filter_map(|entry| entry.helper.clone())
            .map(Helper::capture)
            .collect::<Result<Vec<_>>>()?;
        anyhow::ensure!(
            helpers.len() <= MAX_HELPERS,
            "guard helper capacity exceeded"
        );
        Ok(Self { helpers })
    }
}

impl Helper {
    pub(super) fn capture(config: HelperEngineConfig) -> Result<Self> {
        let identity = helper_wire::identity(
            &config.engine_id,
            &config.program,
            &config.arguments,
            &config.environment,
        )?;
        anyhow::ensure!(
            config.program.is_absolute(),
            "guard helper requires an absolute program"
        );
        Ok(Self { config, identity })
    }
}
