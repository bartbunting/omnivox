//! Replaceable local device output. Native calls stay on one owned thread;
//! admission uses short queue locks and never waits for a device to consume PCM.

#[cfg(target_os = "macos")]
mod macos;
#[cfg(any(target_os = "macos", test))]
mod notifications;
#[cfg(target_os = "linux")]
mod pulse;
mod selection;
#[cfg(windows)]
mod windows;

use crate::cancellation::OutputLifetime;
use crate::output::AudioControl;
use crate::AudioError;
#[cfg(any(windows, target_os = "macos", test))]
use crate::CancellationToken;
use omnivox_core::audio_device::{DeviceSelection, DeviceState};
use rodio::Source;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

const EVENT_CAPACITY: usize = 32;
const RETRY_DELAY: Duration = Duration::from_millis(250);
const AUTOMATIC_ATTEMPTS: usize = 4;

#[derive(Debug)]
enum Event {
    #[cfg(any(windows, target_os = "macos", test))]
    DefaultChanged,
    #[cfg(any(windows, target_os = "macos", test))]
    EndpointChanged(String),
    Rescan,
    Retry,
    Apply,
    Shutdown,
}

struct Signals {
    sender: mpsc::SyncSender<Event>,
    revision: AtomicU64,
    overflow: AtomicBool,
    retry_requested: AtomicBool,
    closed: AtomicBool,
    routing: Mutex<DeviceState>,
    #[cfg(target_os = "linux")]
    pulse_scope: std::sync::OnceLock<String>,
}

impl Signals {
    fn notify(&self, event: Event) {
        if self.closed.load(Ordering::Acquire) {
            return;
        }
        self.revision.fetch_add(1, Ordering::AcqRel);
        if let Err(mpsc::TrySendError::Full(_)) = self.sender.try_send(event) {
            self.overflow.store(true, Ordering::Release);
        }
    }

    fn retry(&self) {
        if !self.closed.load(Ordering::Acquire)
            && !self.retry_requested.swap(true, Ordering::AcqRel)
        {
            // A full channel already guarantees that the owner will wake.
            let _ = self.sender.try_send(Event::Retry);
        }
    }
}

#[cfg(any(windows, target_os = "macos", test))]
mod rodio_queue {
    use super::*;
    use crate::rodio_output::CanonicalQueue;
    use rodio::queue::SourcesQueueInput;
    use rodio::{ChannelCount, SampleRate};
    use std::sync::Condvar;
    #[derive(Default)]
    pub(super) struct Pending {
        count: Mutex<usize>,
        changed: Condvar,
    }

    impl Pending {
        pub(super) fn wait(&self) {
            let mut count = self.count.lock().unwrap();
            while *count != 0 {
                count = self.changed.wait(count).unwrap();
            }
        }
    }

    struct CountedSource {
        inner: Box<dyn Source<Item = f32> + Send>,
        lifetime: OutputLifetime,
        pending: Arc<Pending>,
    }

    impl Iterator for CountedSource {
        type Item = f32;
        fn next(&mut self) -> Option<f32> {
            if self.lifetime.is_cancelled() {
                return None;
            }
            let sample = self.inner.next();
            if self.lifetime.is_cancelled() {
                None
            } else {
                sample
            }
        }
    }

    impl Source for CountedSource {
        fn current_span_len(&self) -> Option<usize> {
            self.inner.current_span_len()
        }
        fn channels(&self) -> ChannelCount {
            self.inner.channels()
        }
        fn sample_rate(&self) -> SampleRate {
            self.inner.sample_rate()
        }
        fn total_duration(&self) -> Option<Duration> {
            self.inner.total_duration()
        }
    }

    impl Drop for CountedSource {
        fn drop(&mut self) {
            // Source Drop publishes its playback ticket before drain is released.
            let source = std::mem::replace(&mut self.inner, Box::new(rodio::source::Empty::new()));
            drop(source);
            let mut count = self.pending.count.lock().unwrap();
            *count -= 1;
            self.pending.changed.notify_all();
        }
    }

    pub(super) struct RodioQueue {
        input: Arc<SourcesQueueInput>,
        generation: Arc<AtomicU64>,
        closed: CancellationToken,
        pending: Arc<Pending>,
    }

    impl RodioQueue {
        pub(super) fn new() -> (Self, CanonicalQueue) {
            let (input, output) = rodio::queue::queue(true);
            (
                Self {
                    input,
                    generation: Arc::new(AtomicU64::new(0)),
                    closed: CancellationToken::new(),
                    pending: Arc::new(Pending::default()),
                },
                CanonicalQueue::new(output),
            )
        }

        pub(super) fn append(
            &self,
            make_source: impl FnOnce(OutputLifetime) -> Box<dyn Source<Item = f32> + Send>,
        ) {
            let lifetime = self.lifetime();
            let source = make_source(lifetime.clone());
            *self.pending.count.lock().unwrap() += 1;
            self.input.append(CountedSource {
                inner: source,
                lifetime,
                pending: self.pending.clone(),
            });
        }
        pub(super) fn len(&self) -> usize {
            *self.pending.count.lock().unwrap()
        }
        pub(super) fn drain(&self) -> Arc<Pending> {
            self.pending.clone()
        }
        fn lifetime(&self) -> OutputLifetime {
            OutputLifetime {
                generation: self.generation.clone(),
                expected: self.generation.load(Ordering::Acquire),
                closed: self.closed.clone(),
            }
        }

        pub(super) fn clear(&mut self) {
            self.generation.fetch_add(1, Ordering::AcqRel);
            self.input.clear();
            self.pending = Arc::new(Pending::default());
        }
    }

    impl Drop for RodioQueue {
        fn drop(&mut self) {
            self.closed.cancel();
            self.input.set_keep_alive_if_empty(false);
            self.input.clear();
        }
    }
}

enum QueueConnection {
    #[cfg(any(windows, target_os = "macos", test))]
    Rodio(rodio_queue::RodioQueue),
    #[cfg(target_os = "linux")]
    Pulse(Arc<crate::pulse::PulseSink>),
}

#[cfg(any(windows, target_os = "macos", test))]
impl QueueConnection {
    fn new() -> (Self, crate::rodio_output::CanonicalQueue) {
        let (queue, source) = rodio_queue::RodioQueue::new();
        (Self::Rodio(queue), source)
    }
}

pub(crate) struct DeviceSink {
    connection: Mutex<Option<QueueConnection>>,
    signals: Arc<Signals>,
}

impl DeviceSink {
    #[cfg(target_os = "linux")]
    pub(crate) fn pulse_scope(&self) -> Option<&str> {
        self.signals.pulse_scope.get().map(String::as_str)
    }
    pub(crate) fn append<S: Source<Item = f32> + Send + 'static>(
        &self,
        source: S,
    ) -> Result<(), AudioError> {
        self.append_with(|_| Box::new(source))
    }

    pub(crate) fn append_with<F>(&self, make_source: F) -> Result<(), AudioError>
    where
        F: FnOnce(OutputLifetime) -> Box<dyn Source<Item = f32> + Send>,
    {
        let connection = self.connection.lock().unwrap();
        let Some(queue) = connection
            .as_ref()
            .filter(|_| !self.signals.closed.load(Ordering::Acquire))
        else {
            self.signals.retry();
            return Err(AudioError::PlaybackError(
                "selected output is unavailable; this audio was discarded".into(),
            ));
        };
        match queue {
            #[cfg(any(windows, target_os = "macos", test))]
            QueueConnection::Rodio(queue) => {
                queue.append(make_source);
                Ok(())
            }
            #[cfg(target_os = "linux")]
            QueueConnection::Pulse(sink) => sink.append(make_source(sink.lifetime())),
        }
    }

    pub(crate) fn clear(&self) {
        match self.connection.lock().unwrap().as_mut() {
            #[cfg(any(windows, target_os = "macos", test))]
            Some(QueueConnection::Rodio(queue)) => queue.clear(),
            #[cfg(target_os = "linux")]
            Some(QueueConnection::Pulse(sink)) => sink.clear(),
            None => {}
        }
    }

    pub(crate) fn len(&self) -> usize {
        match self.connection.lock().unwrap().as_ref() {
            #[cfg(any(windows, target_os = "macos", test))]
            Some(QueueConnection::Rodio(queue)) => queue.len(),
            #[cfg(target_os = "linux")]
            Some(QueueConnection::Pulse(sink)) => sink.len(),
            None => 0,
        }
    }

    pub(crate) fn drain(&self) {
        let slot = self.connection.lock().unwrap();
        match slot.as_ref() {
            #[cfg(any(windows, target_os = "macos", test))]
            Some(QueueConnection::Rodio(queue)) => {
                let pending = queue.drain();
                drop(slot);
                pending.wait();
            }
            #[cfg(target_os = "linux")]
            Some(QueueConnection::Pulse(sink)) => {
                let sink = sink.clone();
                drop(slot);
                sink.drain();
            }
            None => {}
        }
    }

    fn replace(&self, connection: Option<QueueConnection>) {
        let old = std::mem::replace(&mut *self.connection.lock().unwrap(), connection);
        #[cfg(target_os = "linux")]
        if let Some(QueueConnection::Pulse(sink)) = &old {
            sink.begin_shutdown();
        }
        drop(old);
    }
}

trait Backend {
    type Connection;
    /// A stream can stop consuming PCM while the selected endpoint still exists.
    fn stream_failed(_connection: &Self::Connection) -> bool {
        false
    }
    fn default_device(&mut self) -> Result<Option<String>, AudioError>;
    fn resolve(&mut self, selection: &DeviceSelection) -> Result<Option<String>, AudioError> {
        match selection {
            DeviceSelection::SystemDefault => self.default_device(),
            DeviceSelection::Device { id } => Ok(Some(id.clone())),
        }
    }
    fn open(&mut self, id: &str) -> Result<(Self::Connection, [QueueConnection; 3]), AudioError>;
}

struct Owner<B: Backend> {
    backend: B,
    connection: Option<B::Connection>,
    device: Option<String>,
    selection: DeviceSelection,
    sinks: [Arc<DeviceSink>; 3],
    control: Arc<AudioControl>,
    signals: Arc<Signals>,
}

impl<B: Backend> Owner<B> {
    fn has_healthy_stream(&self) -> bool {
        self.connection
            .as_ref()
            .is_some_and(|stream| !B::stream_failed(stream))
    }

    fn retire(&mut self) {
        self.control.interrupt_output(|| {
            for sink in &self.sinks {
                sink.replace(None);
            }
        });
        self.device = None;
        self.signals.routing.lock().unwrap().connected = None;
        // Never hold an admission gate across native teardown.
        self.connection = None;
    }

    fn reconcile(&mut self, force: bool) -> Result<bool, AudioError> {
        let revision = self.signals.revision.load(Ordering::Acquire);
        let target = self.backend.resolve(&self.selection);
        if !force && self.has_healthy_stream() && target.as_ref().ok() == Some(&self.device) {
            return Ok(true);
        }
        self.retire();
        let target = target?.ok_or_else(|| {
            AudioError::DeviceNotFound("selected playback endpoint is unavailable".into())
        })?;
        let (connection, queues) = self.backend.open(&target)?;
        if self.signals.closed.load(Ordering::Acquire)
            || self.signals.revision.load(Ordering::Acquire) != revision
            || self.backend.resolve(&self.selection)?.as_deref() != Some(target.as_str())
        {
            // Queues have never admitted samples, and this candidate cannot
            // overwrite a newer device choice or survive shutdown.
            drop(queues);
            drop(connection);
            return Ok(false);
        }
        let published = self.control.interrupt_output_if(
            || {
                !self.signals.closed.load(Ordering::Acquire)
                    && self.signals.revision.load(Ordering::Acquire) == revision
                    && !B::stream_failed(&connection)
            },
            || {
                for (sink, queue) in self.sinks.iter().zip(queues) {
                    sink.replace(Some(queue));
                }
            },
        );
        if !published {
            if B::stream_failed(&connection) {
                return Err(AudioError::PlaybackError(
                    "selected output stream failed while opening".into(),
                ));
            }
            return Ok(false);
        }
        self.connection = Some(connection);
        self.device = Some(target);
        self.signals.routing.lock().unwrap().connected = self.device.clone();
        tracing::info!(lifecycle_stage = "output_device_ready", device_id = ?self.device,
            "Selected audio output ready");
        Ok(true)
    }

    fn run(&mut self, receiver: mpsc::Receiver<Event>) {
        let mut retries = 0;
        let mut force = false;
        let mut next_attempt = Instant::now();
        while !self.signals.closed.load(Ordering::Acquire) {
            let event = if retries > 0 {
                match receiver.recv_timeout(next_attempt.saturating_duration_since(Instant::now()))
                {
                    Ok(event) => event,
                    Err(mpsc::RecvTimeoutError::Timeout) => Event::Retry,
                    Err(mpsc::RecvTimeoutError::Disconnected) => break,
                }
            } else {
                match receiver.recv() {
                    Ok(event) => event,
                    Err(_) => break,
                }
            };
            force |= self.signals.overflow.swap(false, Ordering::AcqRel);
            let mut fresh = false;
            for event in std::iter::once(event).chain(receiver.try_iter().take(EVENT_CAPACITY)) {
                match event {
                    Event::Shutdown => return,
                    #[cfg(any(windows, target_os = "macos", test))]
                    Event::DefaultChanged => fresh = true,
                    Event::Rescan => fresh = true,
                    #[cfg(any(windows, target_os = "macos", test))]
                    Event::EndpointChanged(id) => {
                        force |= self.device.as_ref() == Some(&id);
                        fresh = true;
                    }
                    Event::Retry | Event::Apply => {}
                }
            }
            fresh |= self.signals.retry_requested.swap(false, Ordering::AcqRel);
            // A stream callback only wakes the owner. A late callback from an
            // old connection must never force a healthy replacement to reopen.
            fresh |= self.connection.as_ref().is_some_and(B::stream_failed);
            if fresh {
                retries = AUTOMATIC_ATTEMPTS;
            }
            if self.signals.closed.load(Ordering::Acquire) {
                break;
            }
            if Instant::now() < next_attempt {
                self.apply_pending();
                continue;
            }
            if fresh || force || retries > 0 {
                match self.reconcile(force) {
                    Ok(true) => retries = 0,
                    Ok(false) => retries = retries.max(1),
                    Err(error) => {
                        tracing::warn!(lifecycle_stage = "output_device_unavailable", %error,
                            "Output unavailable; interrupted audio will not be replayed");
                        retries = retries.saturating_sub(1);
                    }
                }
            }
            self.apply_pending();
            force = false;
            next_attempt = Instant::now() + RETRY_DELAY;
        }
    }
}

impl<B: Backend> Drop for Owner<B> {
    fn drop(&mut self) {
        self.signals.closed.store(true, Ordering::Release);
        self.retire();
    }
}

pub(crate) struct DeviceRuntime {
    signals: Arc<Signals>,
    worker: Option<JoinHandle<()>>,
}

impl DeviceRuntime {
    #[cfg(target_os = "linux")]
    pub(crate) fn pulse(
        depths: [usize; 3],
        selection: DeviceSelection,
        latency: u32,
        scope: String,
    ) -> Result<(Self, Arc<AudioControl>), AudioError> {
        Self::start_with_selection(depths, selection, move |signals| {
            pulse::PulseBackend::new(signals, latency, scope)
        })
    }

    #[cfg(target_os = "macos")]
    pub(crate) fn new(
        depths: [usize; 3],
        selection: DeviceSelection,
    ) -> Result<(Self, Arc<AudioControl>), AudioError> {
        Self::start_with_selection(depths, selection, macos::MacBackend::new)
    }

    #[cfg(windows)]
    pub(crate) fn new(
        depths: [usize; 3],
        selection: DeviceSelection,
    ) -> Result<(Self, Arc<AudioControl>), AudioError> {
        Self::start_with_selection(depths, selection, windows::WindowsBackend::new)
    }

    #[cfg(test)]
    fn start<B, F>(depths: [usize; 3], factory: F) -> Result<(Self, Arc<AudioControl>), AudioError>
    where
        B: Backend + 'static,
        F: FnOnce(Arc<Signals>) -> Result<B, AudioError> + Send + 'static,
    {
        Self::start_with_selection(depths, DeviceSelection::SystemDefault, factory)
    }

    fn start_with_selection<B, F>(
        depths: [usize; 3],
        selection: DeviceSelection,
        factory: F,
    ) -> Result<(Self, Arc<AudioControl>), AudioError>
    where
        B: Backend + 'static,
        F: FnOnce(Arc<Signals>) -> Result<B, AudioError> + Send + 'static,
    {
        let (sender, receiver) = mpsc::sync_channel(EVENT_CAPACITY);
        let signals = Arc::new(Signals {
            sender,
            revision: AtomicU64::new(0),
            overflow: AtomicBool::new(false),
            retry_requested: AtomicBool::new(false),
            closed: AtomicBool::new(false),
            routing: Mutex::new(DeviceState::new(selection.clone())),
            #[cfg(target_os = "linux")]
            pulse_scope: Default::default(),
        });
        let sinks = std::array::from_fn(|_| {
            Arc::new(DeviceSink {
                connection: Mutex::new(None),
                signals: signals.clone(),
            })
        });
        let control = AudioControl::following_device(sinks.clone(), depths);
        let owner_control = control.clone();
        let owner_signals = signals.clone();
        let (started, startup) = mpsc::sync_channel(1);
        let worker = std::thread::Builder::new()
            .name("omnivox-device-output".into())
            .spawn(move || {
                let backend = match factory(owner_signals.clone()) {
                    Ok(backend) => backend,
                    Err(error) => {
                        let _ = started.send(Err(error));
                        return;
                    }
                };
                let mut owner = Owner {
                    backend,
                    connection: None,
                    device: None,
                    selection,
                    sinks,
                    control: owner_control,
                    signals: owner_signals,
                };
                for _ in 0..AUTOMATIC_ATTEMPTS {
                    match owner.reconcile(true) {
                        Ok(true) => {
                            if started.send(Ok(())).is_ok() {
                                owner.run(receiver);
                            }
                            return;
                        }
                        Ok(false) => continue,
                        Err(error) => {
                            let _ = started.send(Err(error));
                            return;
                        }
                    }
                }
                let _ = started.send(Err(AudioError::DeviceNotFound(
                    "default output kept changing during startup".into(),
                )));
            })
            .map_err(|error| AudioError::PlaybackError(format!("device output thread: {error}")))?;
        let runtime = Self {
            signals,
            worker: Some(worker),
        };
        startup.recv().map_err(|_| {
            AudioError::PlaybackError("device output thread exited during startup".into())
        })??;
        Ok((runtime, control))
    }
}

impl Drop for DeviceRuntime {
    fn drop(&mut self) {
        self.signals.closed.store(true, Ordering::Release);
        let _ = self.signals.sender.try_send(Event::Shutdown);
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

#[cfg(test)]
mod tests;
