//! WASAPI audio input & output device enumeration and resolution via cpal.

use cpal::traits::{DeviceTrait, HostTrait};
use serde::{Deserialize, Serialize};
use std::str::FromStr;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AudioDeviceInfo {
    pub id: String,
    pub name: String,
    pub is_default: bool,
    pub sample_rate: u32,
    pub channels: u16,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct AudioDeviceList {
    pub inputs: Vec<AudioDeviceInfo>,
    pub outputs: Vec<AudioDeviceInfo>,
    pub default_input_id: String,
    pub default_output_id: String,
}

pub fn enumerate_devices() -> AudioDeviceList {
    let host = cpal::default_host();
    let default_in = host
        .default_input_device()
        .and_then(|d| d.id().ok())
        .map(|id| id.to_string())
        .unwrap_or_default();
    let default_out = host
        .default_output_device()
        .and_then(|d| d.id().ok())
        .map(|id| id.to_string())
        .unwrap_or_default();

    let mut inputs = Vec::new();
    if let Ok(devs) = host.input_devices() {
        for dev in devs {
            let Ok(id) = dev.id() else { continue };
            let id_str = id.to_string();
            let name = dev
                .description()
                .map(|d| d.name().to_string())
                .unwrap_or_else(|_| id_str.clone());
            let (sr, ch) = dev
                .default_input_config()
                .map(|c| (c.sample_rate(), c.channels()))
                .unwrap_or((48_000, 1));
            inputs.push(AudioDeviceInfo {
                is_default: id_str == default_in,
                id: id_str,
                name,
                sample_rate: sr,
                channels: ch,
            });
        }
    }

    let mut outputs = Vec::new();
    if let Ok(devs) = host.output_devices() {
        for dev in devs {
            let Ok(id) = dev.id() else { continue };
            let id_str = id.to_string();
            let name = dev
                .description()
                .map(|d| d.name().to_string())
                .unwrap_or_else(|_| id_str.clone());
            let (sr, ch) = dev
                .default_output_config()
                .map(|c| (c.sample_rate(), c.channels()))
                .unwrap_or((48_000, 2));
            outputs.push(AudioDeviceInfo {
                is_default: id_str == default_out,
                id: id_str,
                name,
                sample_rate: sr,
                channels: ch,
            });
        }
    }

    AudioDeviceList {
        inputs,
        outputs,
        default_input_id: default_in,
        default_output_id: default_out,
    }
}

pub fn resolve_input_device(host: &cpal::Host, id_or_name: &str) -> Option<cpal::Device> {
    let trimmed = id_or_name.trim();
    if !trimmed.is_empty() {
        if let Ok(id) = cpal::DeviceId::from_str(trimmed) {
            if let Some(dev) = host.device_by_id(&id) {
                return Some(dev);
            }
        }
        let low = trimmed.to_ascii_lowercase();
        if let Ok(mut devs) = host.input_devices() {
            if let Some(dev) = devs.find(|d| {
                d.description()
                    .map(|desc| desc.name().to_ascii_lowercase().contains(&low))
                    .unwrap_or(false)
            }) {
                return Some(dev);
            }
        }
    }
    host.default_input_device()
}

pub fn resolve_output_device(host: &cpal::Host, id_or_name: &str) -> Option<cpal::Device> {
    let trimmed = id_or_name.trim();
    if !trimmed.is_empty() {
        if let Ok(id) = cpal::DeviceId::from_str(trimmed) {
            if let Some(dev) = host.device_by_id(&id) {
                return Some(dev);
            }
        }
        let low = trimmed.to_ascii_lowercase();
        if let Ok(mut devs) = host.output_devices() {
            if let Some(dev) = devs.find(|d| {
                d.description()
                    .map(|desc| desc.name().to_ascii_lowercase().contains(&low))
                    .unwrap_or(false)
            }) {
                return Some(dev);
            }
        }
    }
    host.default_output_device()
}

pub fn device_display_name(dev: &cpal::Device) -> String {
    dev.description()
        .map(|d| d.name().to_string())
        .or_else(|_| dev.id().map(|i| i.to_string()))
        .unwrap_or_else(|_| "Unknown Audio Device".into())
}
