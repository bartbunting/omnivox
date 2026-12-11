//! Prepare three corked native streams pinned to the same server and sink.
use super::{Backend, Event, QueueConnection, Signals};
use crate::pulse::{Monitor, PulseSink};
use crate::{AudioError, CancellationToken};
use omnivox_core::audio_device::DeviceSelection;
use std::sync::Arc;

pub(super) struct PulseBackend {
    monitor: Monitor,
    scope: String,
    latency: u32,
    signals: Arc<Signals>,
}

pub(super) struct Connection {
    failed: CancellationToken,
    // Keep the last owner of the native workers outside the admission locks.
    _sinks: [Arc<PulseSink>; 3],
}

impl PulseBackend {
    fn monitor(signals: Arc<Signals>, scope: &str) -> Result<Monitor, AudioError> {
        let monitor = Monitor::connect(Some(Arc::new(move || signals.notify(Event::Rescan))))
            .map_err(AudioError::DeviceNotFound)?;
        if monitor.scope != scope {
            return Err(AudioError::DeviceNotFound(
                "PulseAudio server identity changed".into(),
            ));
        }
        Ok(monitor)
    }
    pub(super) fn new(
        signals: Arc<Signals>,
        latency: u32,
        scope: String,
    ) -> Result<Self, AudioError> {
        let _ = signals.pulse_scope.set(scope.clone());
        Ok(Self {
            monitor: Self::monitor(signals.clone(), &scope)?,
            signals,
            latency,
            scope,
        })
    }
}

impl Backend for PulseBackend {
    type Connection = Connection;
    fn stream_failed(connection: &Connection) -> bool {
        connection.failed.is_cancelled()
    }
    fn default_device(&mut self) -> Result<Option<String>, AudioError> {
        self.resolve(&DeviceSelection::SystemDefault)
    }
    fn resolve(&mut self, selection: &DeviceSelection) -> Result<Option<String>, AudioError> {
        if self.monitor.failed() {
            self.monitor = Self::monitor(self.signals.clone(), &self.scope)?;
        }
        self.monitor
            .resolve(selection)
            .map_err(AudioError::DeviceNotFound)
    }

    fn open(&mut self, id: &str) -> Result<(Connection, [QueueConnection; 3]), AudioError> {
        let name = id
            .strip_prefix("pulse:")
            .ok_or_else(|| AudioError::InvalidFormat("expected PulseAudio sink ID".into()))?;
        let signals = self.signals.clone();
        let wake: Arc<dyn Fn() + Send + Sync> = Arc::new(move || signals.retry());
        let failed = CancellationToken::new();
        let open = |lane| {
            PulseSink::pinned(
                lane,
                self.latency,
                self.scope.clone(),
                name.into(),
                failed.clone(),
                wake.clone(),
            )
        };
        let sinks = [open("speech")?, open("tone")?, open("sound")?];
        let queues = sinks.clone().map(QueueConnection::Pulse);
        Ok((
            Connection {
                failed,
                _sinks: sinks,
            },
            queues,
        ))
    }
}
