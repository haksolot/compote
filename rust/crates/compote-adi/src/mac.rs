//! The virtual Mac, as compote describes it.

use std::rc::Rc;

use compote_adi_protocol::{Image, Mac as Tables};

use crate::Host;
use crate::error::{Error, Result, guest_align, require};

pub(crate) struct Mac {
    pub tables: Tables,
    pub entries: Entries,
    images: Vec<Image>,
    pub host: Rc<dyn Host>,
}

/// Guest addresses the runtime calls or checks.
#[derive(Clone)]
pub(crate) struct Entries {
    pub start_provisioning: u64,
    pub end_provisioning: u64,
    pub request_otp: u64,
    pub daemon_main: u64,
    pub fair_play_daemon_main: u64,
    pub kernel_start: u64,
    pub kernel_setup: u64,
    pub kernel_init: u64,
    pub kernel_message: u64,
    pub kernel_stack_probe: u64,
    pub kernel_stack_probe_value: u64,
}

impl Mac {
    pub fn new(tables: Tables, images: Vec<Image>, host: Rc<dyn Host>) -> Result<Self> {
        let entry = |name: &str| {
            let value = tables.entries.get(name).copied();
            value.ok_or_else(|| Error::new(format!("Missing entry point {name}")))
        };
        let entries = Entries {
            start_provisioning: entry("startProvisioning")?,
            end_provisioning: entry("endProvisioning")?,
            request_otp: entry("requestOTP")?,
            daemon_main: entry("daemonMain")?,
            fair_play_daemon_main: entry("fairPlayDaemonMain")?,
            kernel_start: entry("kernelStart")?,
            kernel_setup: entry("kernelSetup")?,
            kernel_init: entry("kernelInit")?,
            kernel_message: entry("kernelMessage")?,
            kernel_stack_probe: entry("kernelStackProbe")?,
            kernel_stack_probe_value: entry("kernelStackProbeValue")?,
        };
        Ok(Self {
            tables,
            entries,
            images,
            host,
        })
    }

    pub fn image(&self, name: &str) -> Result<&Image> {
        let image = self.images.iter().find(|image| image.name == name);
        image.ok_or_else(|| Error::new(format!("Missing Apple image {name}")))
    }
}

/// The ranges of pages to map for an image, merged.
pub(crate) fn pages(image: &Image) -> Result<Vec<(u64, u64)>> {
    let mut pages = vec![];
    for segment in image.segments.iter().filter(|s| s.size != 0) {
        require(
            segment.size <= 1 << 30 && segment.address <= u64::MAX - segment.size,
            "Invalid image segment",
        )?;
        pages.push((
            segment.address & !4095,
            guest_align(segment.address + segment.size, 4096)?,
        ));
    }
    pages.sort_by_key(|p| p.0);
    let mut merged: Vec<(u64, u64)> = vec![];
    for page in pages {
        match merged.last_mut() {
            Some(last) if page.0 <= last.1 => last.1 = last.1.max(page.1),
            _ => merged.push(page),
        }
    }
    Ok(merged)
}
