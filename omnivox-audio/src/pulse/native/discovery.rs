//! Introspection uses only the stable leading fields of the public libpulse structs.
use super::*;
use omnivox_core::audio_device::{
    DeviceCatalogue, DeviceSelection, OutputDevice, MAX_DEVICES, MAX_DEVICE_NAME_BYTES,
};
use std::sync::Arc;

#[repr(C)]
pub(super) struct ServerPrefix {
    user: *const c_char,
    host: *const c_char,
    version: *const c_char,
    name: *const c_char,
    sample_spec: SampleSpec,
    default_sink: *const c_char,
}

#[repr(C)]
pub(super) struct SinkPrefix {
    name: *const c_char,
    index: u32,
    description: *const c_char,
}

pub(super) type ServerCallback = unsafe extern "C" fn(Ptr, *const ServerPrefix, Ptr);
pub(super) type SinkCallback = unsafe extern "C" fn(Ptr, *const SinkPrefix, c_int, Ptr);
pub(super) type SubscriptionCallback = Option<unsafe extern "C" fn(Ptr, c_int, u32, Ptr)>;

unsafe fn string<'a>(value: *const c_char) -> Option<&'a str> {
    if value.is_null() {
        return None;
    }
    unsafe { CStr::from_ptr(value) }.to_str().ok()
}

type ServerReply = Option<(String, String, Option<String>)>;
unsafe extern "C" fn server_reply(_: Ptr, info: *const ServerPrefix, data: Ptr) {
    let Some(info) = (unsafe { info.as_ref() }) else {
        return;
    };
    if let (Some(host), Some(user)) = (unsafe { string(info.host) }, unsafe { string(info.user) }) {
        let default = unsafe { string(info.default_sink) }.map(str::to_owned);
        unsafe { *data.cast::<ServerReply>() = Some((host.into(), user.into(), default)) };
    }
}

#[derive(Default)]
struct Sinks {
    devices: Vec<OutputDevice>,
    complete: bool,
    truncated: bool,
    invalid: bool,
}

unsafe extern "C" fn sink_reply(_: Ptr, info: *const SinkPrefix, end: c_int, data: Ptr) {
    let result = unsafe { &mut *data.cast::<Sinks>() };
    if end != 0 {
        result.complete = end > 0;
        return;
    }
    if result.devices.len() == MAX_DEVICES {
        result.truncated = true;
        return;
    }
    let Some(info) = (unsafe { info.as_ref() }) else {
        result.invalid = true;
        return;
    };
    let Some(name) = (unsafe { string(info.name) }) else {
        result.invalid = true;
        return;
    };
    let id = format!("pulse:{name}");
    if DeviceSelection::parse(&id).is_err() {
        result.invalid = true;
        return;
    }
    let label = unsafe { string(info.description) }
        .filter(|s| !s.is_empty())
        .unwrap_or(name);
    let mut end = label.len().min(MAX_DEVICE_NAME_BYTES);
    while !label.is_char_boundary(end) {
        end -= 1;
    }
    result.devices.push(OutputDevice {
        id,
        name: label[..end].into(),
    });
}

unsafe extern "C" fn changed(_: Ptr, kind: c_int, _: u32, data: Ptr) {
    // Ignore volume and cork/idle changes. Creating streams must not invalidate
    // their own route preparation.
    if matches!(kind, 0 | 0x20 | 0x17) {
        let state = unsafe { &*data.cast::<Callbacks>() };
        if let Some(wake) = &state.wake {
            wake();
        }
    }
}

impl Client {
    // On every exit the operation has stopped referencing the caller's reply.
    // Callbacks and the cancellation barrier are serialised by the mainloop.
    fn query(&self, start: impl FnOnce() -> Ptr) -> Result<(), String> {
        let op = {
            let _lock = self.lock();
            self.check()?;
            start()
        };
        if op.is_null() {
            return Err(self.error("introspection request"));
        }
        let deadline = Instant::now() + TIMEOUT;
        loop {
            {
                let _lock = self.lock();
                let state = unsafe { (self.api.pa_operation_get_state)(op) };
                if state != 0 || self.callbacks.closed.is_cancelled() || Instant::now() >= deadline
                {
                    unsafe {
                        (self.api.pa_operation_cancel)(op);
                        (self.api.pa_operation_unref)(op);
                    }
                    return if state == 1 {
                        Ok(())
                    } else {
                        Err(self.error("introspection interrupted"))
                    };
                }
            }
            std::thread::sleep(POLL);
        }
    }

    pub(super) fn server_info(&self) -> Result<(String, Option<String>), String> {
        let mut reply: ServerReply = None;
        self.query(|| unsafe {
            (self.api.pa_context_get_server_info)(
                self.context,
                server_reply,
                (&raw mut reply).cast(),
            )
        })?;
        let (host, user, default) = reply.ok_or("PulseAudio server identity unavailable")?;
        let _lock = self.lock();
        let address = unsafe { string((self.api.pa_context_get_server)(self.context)) }
            .ok_or("PulseAudio server address unavailable")?;
        let scope = format!(
            "linux:pulse:{}:{host}{}:{user}{address}",
            host.len(),
            user.len()
        );
        if host.is_empty()
            || user.is_empty()
            || address.is_empty()
            || scope.len() > 512
            || scope.chars().any(char::is_control)
        {
            return Err("invalid PulseAudio server identity".into());
        }
        Ok((scope, default))
    }

    fn sinks(&self, name: Option<&str>) -> Result<Sinks, String> {
        let name = name
            .map(CString::new)
            .transpose()
            .map_err(|_| "invalid sink name")?;
        let mut result = Sinks::default();
        self.query(|| unsafe {
            let data = (&raw mut result).cast();
            match &name {
                None => (self.api.pa_context_get_sink_info_list)(self.context, sink_reply, data),
                Some(name) => (self.api.pa_context_get_sink_info_by_name)(
                    self.context,
                    name.as_ptr(),
                    sink_reply,
                    data,
                ),
            }
        })?;
        // PA_ERR_NOENTITY is the ordinary result for an unplugged named sink.
        if !result.complete && name.is_some() && {
            let _lock = self.lock();
            unsafe { (self.api.pa_context_errno)(self.context) == 5 }
        } {
            return Ok(Sinks::default());
        }
        if !result.complete || result.invalid {
            return Err(self.error("sink discovery"));
        }
        Ok(result)
    }
}

pub(crate) struct Monitor {
    client: Client,
    pub(crate) scope: String,
}

impl Monitor {
    pub(crate) fn connect(wake: Option<Arc<dyn Fn() + Send + Sync>>) -> Result<Self, String> {
        let subscribe = wake.is_some();
        let mut client = Client::connect("output discovery", CancellationToken::new(), wake)?;
        if subscribe {
            let data = (&raw mut *client.callbacks).cast();
            let mut ok: Option<bool> = None;
            client.query(|| unsafe {
                (client.api.pa_context_set_subscribe_callback)(client.context, Some(changed), data);
                (client.api.pa_context_subscribe)(
                    client.context,
                    0x81,
                    Some(success),
                    (&raw mut ok).cast(),
                )
            })?;
            if ok != Some(true) {
                return Err(client.error("subscribe"));
            }
        }
        let (scope, _) = client.server_info()?;
        Ok(Self { client, scope })
    }

    pub(crate) fn failed(&self) -> bool {
        self.client.callbacks.closed.is_cancelled()
    }

    pub(crate) fn resolve(&self, selection: &DeviceSelection) -> Result<Option<String>, String> {
        match selection {
            DeviceSelection::SystemDefault => Ok(self
                .client
                .server_info()?
                .1
                .map(|name| format!("pulse:{name}"))),
            DeviceSelection::Device { id } => {
                let name = id
                    .strip_prefix("pulse:")
                    .ok_or("expected a PulseAudio sink ID")?;
                Ok(self
                    .client
                    .sinks(Some(name))?
                    .devices
                    .into_iter()
                    .find(|sink| sink.id == *id)
                    .map(|sink| sink.id))
            }
        }
    }

    pub(crate) fn catalogue(&self) -> Result<DeviceCatalogue, String> {
        let (scope, default) = self.client.server_info()?;
        let mut sinks = self.client.sinks(None)?;
        sinks
            .devices
            .sort_by(|a, b| a.name.cmp(&b.name).then(a.id.cmp(&b.id)));
        Ok(DeviceCatalogue {
            host_scope: scope,
            backend: "pulse".into(),
            supported: true,
            default_device: default.map(|name| format!("pulse:{name}")),
            devices: sinks.devices,
            truncated: sinks.truncated,
        })
    }
}
