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
pub(super) const MAX_HELPERS: usize = 10;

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
            anyhow::ensure!(
                matches!(
                    entry.engine_id.as_str(),
                    "espeak"
                        | "winrt"
                        | "flite"
                        | "rutts"
                        | "tgspeechbox"
                        | "clarus"
                        | "keynote"
                        | "klatter"
                        | "glottis"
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

#[cfg(test)]
mod tests {
    use super::*;
    use omnivox_tts::engine_configuration::{
        EngineOverride, HelperManifest, LaunchEnvironment, LaunchSnapshot, LoadedConfiguration,
        ManifestRegistration, Platform, ResolvedConfiguration,
    };

    #[test]
    fn full_shipped_plan_accepts_all_helpers_but_not_a_local_substitute() {
        let mut startup = crate::emergency::startup("null", None).unwrap();
        let root = std::env::temp_dir().join("guard plan fixture");
        let mut loaded = LoadedConfiguration {
            root: Some(root.clone()),
            ..Default::default()
        };
        loaded.configuration.routing.disabled_engine_ids =
            ["macos", "piper", "mbrola"].map(String::from).into();
        for id in [
            "flite",
            "rutts",
            "tgspeechbox",
            "clarus",
            "keynote",
            "klatter",
            "glottis",
            "eloquence",
            "dectalk",
            "rhvoice",
        ] {
            loaded.configuration.engine_overrides.insert(
                id.into(),
                EngineOverride {
                    program: Some(root.join(format!("{id}.exe")).to_str().unwrap().into()),
                    ..Default::default()
                },
            );
        }
        let snapshot = |config| {
            let resolved = ResolvedConfiguration::resolve(
                config,
                &root.join("omnivox.exe"),
                Platform::Windows,
                LaunchEnvironment::from_variables([]),
                &Default::default(),
            )
            .unwrap();
            LaunchSnapshot::prepare(resolved, None, "espeak".into(), false).unwrap()
        };
        startup.engines = Some(snapshot(loaded.clone()));
        assert_eq!(Plan::prepare(&startup).unwrap().helpers.len(), 10);

        for id in ["keynote", "klatter", "glottis"] {
            let mut local = loaded.clone();
            local.configuration.engine_overrides.remove(id);
            local.external.insert(
                id.into(),
                ManifestRegistration {
                    source: root.join(format!("helpers.d/{id}.json")),
                    manifest: HelperManifest {
                        engine_id: id.into(),
                        enabled: true,
                        program: root.join("local.exe").to_str().unwrap().into(),
                        arguments: Vec::new(),
                        timeouts: Default::default(),
                    },
                },
            );
            startup.engines = Some(snapshot(local));
            let error = Plan::validate(&startup).unwrap_err();
            assert!(error.to_string().ends_with(id), "{error}");
        }
    }
}
