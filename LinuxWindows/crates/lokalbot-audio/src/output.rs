use std::error::Error as _;
use std::num::NonZero;

use cpal::traits::{DeviceTrait, HostTrait};

fn device_key(device: &cpal::Device) -> Option<String> {
    let id = device.id().map(|id| id.to_string()).unwrap_or_default();
    let name = device
        .description()
        .map(|d| d.name().to_string())
        .unwrap_or_default();
    if id.is_empty() && name.is_empty() {
        None
    } else {
        Some(format!("{id}|{name}"))
    }
}

pub(crate) fn default_output_key() -> Option<String> {
    crate::capture::host()
        .default_output_device()
        .as_ref()
        .and_then(device_key)
}

pub(crate) fn format_sink_error(error: &rodio::DeviceSinkError) -> String {
    let base = error.to_string();
    match error.source() {
        Some(source) => {
            let detail = source.to_string();
            if detail.is_empty() || base.contains(&detail) {
                base
            } else {
                format!("{base}: {detail}")
            }
        }
        None => base,
    }
}

fn watched_output_key(default_key: Option<String>, opened_key: Option<String>) -> Option<String> {
    default_key.or(opened_key)
}

fn is_null_device(device: &cpal::Device) -> bool {
    device
        .description()
        .ok()
        .and_then(|d| d.driver().map(|driver| driver == "null"))
        .unwrap_or(false)
}

pub(crate) fn should_reopen_on_error(error: &cpal::Error) -> bool {
    should_reopen_on_error_kind(error.kind())
}

pub(crate) fn should_reopen_on_error_kind(kind: cpal::ErrorKind) -> bool {
    matches!(
        kind,
        cpal::ErrorKind::StreamInvalidated
            | cpal::ErrorKind::DeviceNotAvailable
            | cpal::ErrorKind::DeviceChanged
    )
}

fn open_device_sink<E>(
    device: &cpal::Device,
    error_callback: E,
) -> Result<rodio::MixerDeviceSink, rodio::DeviceSinkError>
where
    E: FnMut(cpal::Error) + Send + Clone + 'static,
{
    let mut first_err: Option<rodio::DeviceSinkError> = None;

    match rodio::DeviceSinkBuilder::from_device(device.clone()) {
        Ok(builder) => {
            match builder
                .with_buffer_size(cpal::BufferSize::Default)
                .with_error_callback(error_callback.clone())
                .open_stream()
            {
                Ok(sink) => return Ok(sink),
                Err(err) => {
                    first_err.get_or_insert(err);
                    if let Ok(sink) = rodio::DeviceSinkBuilder::from_device(device.clone())
                        .and_then(|b| {
                            b.with_error_callback(error_callback.clone())
                                .open_sink_or_fallback()
                        })
                    {
                        return Ok(sink);
                    }
                }
            }
        }
        Err(err) => {
            first_err.get_or_insert(err);
        }
    }

    if let Ok(ranges) = device.supported_output_configs() {
        for range in ranges {
            let cfg = range
                .try_with_sample_rate(48_000)
                .or_else(|| range.try_with_sample_rate(44_100))
                .unwrap_or_else(|| range.with_max_sample_rate());
            match rodio::DeviceSinkBuilder::default()
                .with_device(device.clone())
                .with_supported_config(&cfg)
                .with_buffer_size(cpal::BufferSize::Default)
                .with_error_callback(error_callback.clone())
                .open_stream()
            {
                Ok(sink) => return Ok(sink),
                Err(err) => {
                    first_err.get_or_insert(err);
                }
            }
        }
    }

    const FALLBACK_MODES: [(u32, u16, cpal::SampleFormat); 4] = [
        (48_000, 2, cpal::SampleFormat::F32),
        (44_100, 2, cpal::SampleFormat::F32),
        (48_000, 2, cpal::SampleFormat::I16),
        (44_100, 2, cpal::SampleFormat::I16),
    ];
    for (rate, channels, format) in FALLBACK_MODES {
        let Some(rate) = NonZero::new(rate) else {
            continue;
        };
        let Some(channels) = NonZero::new(channels) else {
            continue;
        };
        match rodio::DeviceSinkBuilder::default()
            .with_device(device.clone())
            .with_sample_rate(rate)
            .with_channels(channels)
            .with_sample_format(format)
            .with_buffer_size(cpal::BufferSize::Default)
            .with_error_callback(error_callback.clone())
            .open_stream()
        {
            Ok(sink) => return Ok(sink),
            Err(err) => {
                first_err.get_or_insert(err);
            }
        }
    }

    Err(first_err.unwrap_or(rodio::DeviceSinkError::NoDevice))
}

pub(crate) fn open_default_sink<E>(
    error_callback: E,
) -> Result<(rodio::MixerDeviceSink, Option<String>), rodio::DeviceSinkError>
where
    E: FnMut(cpal::Error) + Send + Clone + 'static,
{
    let host = crate::capture::host();
    let default_device = host.default_output_device();
    let default_key = default_device.as_ref().and_then(device_key);
    let default_id = default_device.as_ref().and_then(|d| d.id().ok());

    let mut candidates = Vec::new();
    if let Some(device) = default_device {
        candidates.push(device);
    }

    if let Ok(devices) = host.output_devices() {
        let mut matching = Vec::new();
        let mut others = Vec::new();
        for device in devices {
            if is_null_device(&device) {
                continue;
            }
            let matches_default = match &default_id {
                Some(id) => device.id().ok().as_ref() == Some(id),
                None => default_key.is_some() && device_key(&device) == default_key,
            };
            if matches_default {
                matching.push(device);
            } else {
                others.push(device);
            }
        }
        candidates.extend(matching);
        candidates.extend(others);
    }

    if candidates.is_empty() {
        return Err(rodio::DeviceSinkError::NoDevice);
    }

    let mut first_err: Option<rodio::DeviceSinkError> = None;
    for candidate in candidates {
        match open_device_sink(&candidate, error_callback.clone()) {
            Ok(sink) => {
                let key = watched_output_key(default_key, device_key(&candidate));
                return Ok((sink, key));
            }
            Err(err) => {
                first_err.get_or_insert(err);
            }
        }
    }

    Err(first_err.unwrap_or(rodio::DeviceSinkError::NoDevice))
}

pub(crate) fn open_default_sink_simple() -> Result<rodio::MixerDeviceSink, rodio::DeviceSinkError> {
    open_default_sink(|err| log::debug!("audio output stream error: {err}")).map(|(sink, _)| sink)
}

#[cfg(test)]
mod tests {
    use super::{format_sink_error, should_reopen_on_error_kind, watched_output_key};

    #[test]
    fn reopen_only_on_device_change_or_invalidation_errors() {
        assert!(should_reopen_on_error_kind(
            cpal::ErrorKind::StreamInvalidated
        ));
        assert!(should_reopen_on_error_kind(
            cpal::ErrorKind::DeviceNotAvailable
        ));
        assert!(should_reopen_on_error_kind(cpal::ErrorKind::DeviceChanged));
        assert!(!should_reopen_on_error_kind(cpal::ErrorKind::Xrun));
        assert!(!should_reopen_on_error_kind(
            cpal::ErrorKind::UnsupportedConfig
        ));
    }

    #[test]
    fn format_sink_error_includes_nested_cpal_source() {
        let cpal_err = cpal::Error::with_message(
            cpal::ErrorKind::UnsupportedConfig,
            "Failed to get mix format",
        );
        let sink_err = rodio::DeviceSinkError::DefaultSinkConfigError(cpal_err);
        let formatted = format_sink_error(&sink_err);
        assert!(
            formatted.contains("Failed to get the config for the given device"),
            "{formatted}"
        );
        assert!(formatted.contains("Failed to get mix format"), "{formatted}");
    }

    #[test]
    fn format_sink_error_without_source_keeps_base_message() {
        let formatted = format_sink_error(&rodio::DeviceSinkError::NoDevice);
        assert_eq!(formatted, "Could not find any output device");
    }

    #[test]
    fn watched_output_key_prefers_default_key_over_fallback() {
        assert_eq!(
            watched_output_key(Some("default|Headphones".into()), Some("other|Speakers".into())),
            Some("default|Headphones".into())
        );
        assert_eq!(
            watched_output_key(None, Some("other|Speakers".into())),
            Some("other|Speakers".into())
        );
    }
}
