//! The pinned Apple build (`profile.json`, copied from swift-anisette) and the
//! guest images prepared from its assets.

use std::collections::HashMap;
use std::sync::OnceLock;

use serde::Deserialize;

use crate::error::{Error, Result, guest_add, guest_align, require};
use crate::macho::MachO;
use crate::services::SERVICES_BASE;

/// One extracted Apple file: what it must weigh and hash to.
#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
pub struct PinnedAsset {
    pub name: String,
    pub size: u64,
    pub hash: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct PinnedBuild {
    pub cache_name: String,
    pub assets: Vec<PinnedAsset>,
    pub kernel_collection_base: u64,
    pub prepared_image_hashes: HashMap<String, String>,
}

/// The virtual Mac's versions, from the pinned restore image.
#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct SystemInfo {
    pub product_version: String,
    pub build_version: String,
    pub darwin_version: String,
    pub cf_network_version: String,
    pub auth_kit_version: String,
    pub akd_version: String,
    /// The virtual Mac's hardware model, independent of the host.
    #[serde(default = "default_model")]
    pub model: String,
}

/// A Mac that runs the pinned macOS: Apple refuses a login (-29004) from one that can't.
pub const MODEL: &str = "MacBookPro17,1";

/// The model of the identities made before [`MODEL`] was a Mac with Apple silicon.
pub const FORMER_MODEL: &str = "MacBookPro13,3";

fn default_model() -> String {
    MODEL.to_owned()
}

impl SystemInfo {
    /// The virtual Mac's versions for the pinned macOS build.
    pub fn current() -> &'static SystemInfo {
        &Configuration::get().system
    }

    /// The `X-MMe-Client-Info` header value.
    pub fn client_info(&self) -> String {
        format!(
            "<{}> <Mac OS X;{};{}> <com.apple.AuthKit/{} (com.apple.akd/{})>",
            self.model,
            self.product_version,
            self.build_version,
            self.auth_kit_version,
            self.akd_version
        )
    }

    /// The `User-Agent` `akd` sends on this virtual Mac.
    pub fn akd_user_agent(&self) -> String {
        format!(
            "akd/{} CFNetwork/{} Darwin/{}",
            self.akd_version, self.cf_network_version, self.darwin_version
        )
    }

    pub(crate) fn sysctl_value(&self, name: &str) -> Option<&str> {
        match name {
            "hw.model" => Some(&self.model),
            "kern.osversion" => Some(&self.build_version),
            "kern.osrelease" => Some(&self.darwin_version),
            "kern.osproductversion" => Some(&self.product_version),
            "kern.ostype" => Some("Darwin"),
            _ => None,
        }
    }
}

/// Absolute guest addresses the runtime calls or checks.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Entries {
    pub start_provisioning: u64,
    pub end_provisioning: u64,
    #[serde(rename = "requestOTP")]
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

#[derive(Debug, Deserialize)]
pub(crate) struct Configuration {
    pub build: PinnedBuild,
    pub system: SystemInfo,
    pub entries: Entries,
    pub functions: HashMap<String, String>,
    pub slots: HashMap<String, String>,
}

impl Configuration {
    pub fn get() -> &'static Configuration {
        static CONFIGURATION: OnceLock<Configuration> = OnceLock::new();
        CONFIGURATION.get_or_init(|| {
            serde_json::from_str(include_str!("profile.json")).expect("profile.json is valid")
        })
    }
}

#[derive(Debug, Clone)]
pub(crate) struct Segment {
    pub address: u64,
    pub size: u64,
    pub offset: usize,
    pub length: usize,
}

#[derive(Clone)]
pub(crate) struct Image {
    pub name: &'static str,
    pub segments: Vec<Segment>,
    pub data: Vec<u8>,
}

impl Image {
    /// Page ranges to map, merged, then the file-backed bytes to write.
    pub fn pages(&self) -> Result<Vec<(u64, u64)>> {
        let mut pages = vec![];
        for segment in self.segments.iter().filter(|s| s.size != 0) {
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
}

/// Rewrites pointer-authentication instructions into their unauthenticated forms.
pub(crate) fn without_pointer_authentication(value: u32) -> u32 {
    match value & 0xffff_fc00 {
        0xd71f_0800 | 0xd71f_0c00 | 0xd61f_0800 | 0xd61f_0c00 => {
            return 0xd61f_0000 | (value & 0x3e0);
        }
        0xd73f_0800 | 0xd73f_0c00 | 0xd63f_0800 | 0xd63f_0c00 => {
            return 0xd63f_0000 | (value & 0x3e0);
        }
        0xdac1_0000 | 0xdac1_0400 | 0xdac1_0800 | 0xdac1_0c00 | 0xdac1_1000 | 0xdac1_1400
        | 0xdac1_1800 | 0xdac1_1c00 => return 0xd503_201f,
        _ => {}
    }
    match value {
        0xd65f_0bff | 0xd65f_0fff => return 0xd65f_03c0,
        0xd503_211f | 0xd503_215f | 0xd503_219f | 0xd503_21df | 0xd503_233f | 0xd503_237f
        | 0xd503_23bf | 0xd503_23ff | 0xd503_20ff => return 0xd503_201f,
        _ => {}
    }
    match value & 0xffff_ffe0 {
        0xdac1_23e0 | 0xdac1_27e0 | 0xdac1_2be0 | 0xdac1_2fe0 | 0xdac1_33e0 | 0xdac1_37e0
        | 0xdac1_3be0 | 0xdac1_3fe0 | 0xdac1_43e0 | 0xdac1_47e0 => 0xd503_201f,
        _ => value,
    }
}

/// Guest load region of each image, in load order.
pub(crate) const BASES: [(&str, u64); 6] = [
    ("CoreFP", 0x1000_0000_0000),
    ("AppleMediaServices", 0),
    ("commerce", 0x1000_c000_0000),
    ("adid", 0x2000_0000_0000),
    ("fairplayd", 0x6000_0000_0000),
    ("FairPlayIOKit", 0x7000_0000_0000),
];

/// AppleMediaServices stays at its shared-cache address, where its prelinked
/// pointers already point; FairPlayIOKit keeps its `__TEXT` page offset.
fn base_of(name: &str, image: &MachO) -> Result<u64> {
    let address = BASES
        .iter()
        .find(|b| b.0 == name)
        .map(|b| b.1)
        .ok_or_else(|| Error::new(format!("No guest base for {name}")))?;
    Ok(match name {
        "AppleMediaServices" => image.base,
        "FairPlayIOKit" => address | (image.base & 4095),
        _ => address,
    })
}

#[derive(Clone)]
pub(crate) struct Profile {
    pub system: SystemInfo,
    pub images: Vec<Image>,
    pub entries: Entries,
    pub imports: HashMap<String, u64>,
    pub exports: HashMap<String, u64>,
    /// Guest address of each prelinked shared-cache function stub, and its target.
    pub functions: HashMap<u64, u64>,
    /// Guest address of each prelinked shared-cache pointer slot, and its target.
    pub slots: HashMap<u64, u64>,
    pub icxs: Vec<u8>,
}

impl Profile {
    pub fn load(assets: &HashMap<String, Vec<u8>>) -> Result<Profile> {
        let configuration = Configuration::get();
        let mut originals: HashMap<&str, MachO> = HashMap::new();
        for (name, _) in BASES {
            let bytes = assets
                .get(name)
                .ok_or_else(|| Error::new(format!("Missing Apple image {name}")))?;
            originals.insert(name, MachO::parse(bytes)?);
        }
        let mut exports = HashMap::new();
        let exported: [(&str, u64, &[&str]); 2] = [
            (
                "CoreFP",
                0x1000_0000_0000,
                &[
                    "_WIn9UJ86JKdV4dM",
                    "_X46O5IeS",
                    "_YlCJ3lg",
                    "_dku592fbFAj",
                    "_fdjkDSAFjklaf2s",
                    "_lxpgvVMLd0S7uRl",
                ],
            ),
            (
                "AppleMediaServices",
                originals["AppleMediaServices"].base,
                &[
                    "_cp2g1b9ro",
                    "_Mib5yocT",
                    "_Fc3vhtJDvr",
                    "_IPaI1oem5iL",
                    "_jEHf8Xzsv8K",
                ],
            ),
        ];
        for (image_name, base, names) in exported {
            let image = &originals[image_name];
            let symbols = image.exports()?;
            for &name in names {
                let value = symbols
                    .get(name)
                    .copied()
                    .filter(|&v| v >= image.base)
                    .ok_or_else(|| Error::new(format!("Missing Apple export {name}")))?;
                exports.insert(name.to_string(), guest_add(base, value - image.base)?);
            }
        }

        let mut imports: HashMap<String, u64> = HashMap::new();
        let mut resolve = |name: &str| -> Result<u64> {
            if let Some(&value) = exports.get(name).or_else(|| imports.get(name)) {
                return Ok(value);
            }
            require(imports.len() < 0x7000, "Too many guest imports")?;
            let value = SERVICES_BASE + imports.len() as u64 * 16;
            imports.insert(name.to_string(), value);
            Ok(value)
        };
        let resolve_table = |table: &HashMap<String, String>,
                             resolve: &mut dyn FnMut(&str) -> Result<u64>|
         -> Result<HashMap<u64, u64>> {
            let mut entries = table
                .iter()
                .map(|(key, name)| {
                    key.parse::<u64>()
                        .map(|address| (address, name.as_str()))
                        .map_err(|_| Error::new("Invalid shared-cache symbol"))
                })
                .collect::<Result<Vec<_>>>()?;
            entries.sort_by_key(|e| e.0);
            entries
                .into_iter()
                .map(|(address, name)| Ok((address, resolve(name)?)))
                .collect()
        };
        let functions = resolve_table(&configuration.functions, &mut resolve)?;
        let slots = resolve_table(&configuration.slots, &mut resolve)?;

        let mut images = vec![];
        for (name, _) in BASES {
            let mut image = originals[name].clone();
            let base = base_of(name, &image)?;
            if name == "AppleMediaServices" {
                image.prelink(&functions)?;
            } else {
                image.relocate(base, &mut resolve)?;
            }
            if name == "FairPlayIOKit" {
                image.relocate_kernel(
                    base,
                    configuration.build.kernel_collection_base,
                    &mut resolve,
                )?;
            }
            let sections = image.sections.clone();
            for section in sections.iter().filter(|s| s.flags & 0x8000_0400 != 0) {
                crate::bytes::check_range(&image.data, section.offset, section.size)?;
                let bytes = &mut image.data[section.offset..section.offset + section.size];
                for word in bytes.as_chunks_mut::<4>().0 {
                    let instruction = u32::from_le_bytes(*word);
                    let stripped = without_pointer_authentication(instruction);
                    if stripped != instruction {
                        word.copy_from_slice(&stripped.to_le_bytes());
                    }
                }
            }
            let segments = image
                .segments
                .iter()
                .filter(|s| s.name != "__PAGEZERO")
                .map(|s| {
                    require(s.address >= image.base, "Segment precedes image base")?;
                    Ok(Segment {
                        address: guest_add(base, s.address - image.base)?,
                        size: s.size,
                        offset: s.offset,
                        length: s.length,
                    })
                })
                .collect::<Result<Vec<_>>>()?;
            images.push(Image {
                name,
                segments,
                data: image.data,
            });
        }
        drop(resolve);
        let icxs = assets
            .get("CoreFP.icxs")
            .ok_or_else(|| Error::new("Missing Apple image CoreFP.icxs"))?
            .clone();
        Ok(Profile {
            system: configuration.system.clone(),
            images,
            entries: configuration.entries.clone(),
            imports,
            exports,
            functions,
            slots,
            icxs,
        })
    }
}
