use super::{STATE_PATH, Services};
use crate::error::{Result, guest_add, require};

const O_CREAT: i32 = 0x200;
const O_TRUNC: i32 = 0x400;
const STAT_SIZE: usize = 144;
const STAT_MODE: u64 = 4;
const STAT_FILE_SIZE: u64 = 96;
const FILE_MODE: u16 = 0x8180;
const DIR_MODE: u16 = 0x41ed;
/// Descriptor of `CoreFP.icxs`, read-only.
const ICXS_FD: i32 = 3;
/// Descriptor of the ADI state file, the one file the guest writes.
const STATE_FD: i32 = 5;

fn file_bytes(data: &[u8], offset: usize, count: usize) -> Result<&[u8]> {
    require(offset <= data.len(), "Invalid virtual file offset")?;
    let length = count.min(data.len() - offset);
    Ok(&data[offset..offset + length])
}

impl Services {
    pub(super) fn file_service(&mut self, name: &str) -> Result<bool> {
        match name {
            "open" => {
                let path = self.string(self.argument(0)?)?;
                let flags = self.signed_argument32(1)?;
                if path == "/var/db" || path == "/var/setup" {
                    self.result(4)?;
                } else if path == STATE_PATH {
                    if !self.files.contains_key(&path) && flags & O_CREAT == 0 {
                        self.result(u64::MAX)?;
                        return Ok(true);
                    }
                    if !self.files.contains_key(&path) || flags & O_TRUNC != 0 {
                        self.files.insert(path.clone(), vec![]);
                    }
                    self.file_path = path;
                    self.file_offset = 0;
                    self.result(STATE_FD as u64)?;
                } else if path == "./../CoreFP.icxs" {
                    self.icxs_offset = 0;
                    self.result(ICXS_FD as u64)?;
                } else {
                    self.result(u64::MAX)?;
                }
            }
            "lstat" => {
                let path = self.string(self.argument(0)?)?;
                let is_file = path == STATE_PATH && self.files.contains_key(&path);
                if !is_file
                    && !["/var/db/fpsd/adi", "/var/db", "/var/setup"].contains(&path.as_str())
                {
                    self.result(u64::MAX)?;
                    return Ok(true);
                }
                let mode = if is_file { FILE_MODE } else { DIR_MODE };
                self.engine
                    .write_u16(guest_add(self.argument(1)?, STAT_MODE)?, mode)?;
                self.result(0)?;
            }
            "fstat" => {
                if self.signed_argument32(0)? != STATE_FD {
                    self.result(u64::MAX)?;
                    return Ok(true);
                }
                let address = self.argument(1)?;
                self.engine.write(address, &[0; STAT_SIZE])?;
                self.engine
                    .write_u16(guest_add(address, STAT_MODE)?, FILE_MODE)?;
                let size = self.files.get(&self.file_path).map_or(0, Vec::len) as u64;
                self.engine
                    .write_u64(guest_add(address, STAT_FILE_SIZE)?, size)?;
                self.result(0)?;
            }
            "ftruncate" => {
                if self.signed_argument32(0)? != STATE_FD || self.argument(1)? > 1 << 20 {
                    self.result(u64::MAX)?;
                    return Ok(true);
                }
                let length = self.argument(1)? as usize;
                let file = self.files.entry(self.file_path.clone()).or_default();
                file.resize(length, 0);
                self.file_offset = self.file_offset.min(length);
                self.result(0)?;
            }
            "read" => {
                let descriptor = self.signed_argument32(0)?;
                let address = self.argument(1)?;
                let count = self.argument(2)?;
                require(count <= 64 << 20, "Guest file read exceeds limit")?;
                if descriptor != ICXS_FD && descriptor != STATE_FD {
                    self.result(u64::MAX)?;
                    return Ok(true);
                }
                let size = if descriptor == ICXS_FD {
                    let bytes =
                        file_bytes(&self.mac.tables.icxs, self.icxs_offset, count as usize)?;
                    self.engine.write(address, bytes)?;
                    bytes.len()
                } else {
                    let empty = vec![];
                    let data = self.files.get(&self.file_path).unwrap_or(&empty);
                    let bytes = file_bytes(data, self.file_offset, count as usize)?;
                    self.engine.write(address, bytes)?;
                    bytes.len()
                };
                if descriptor == ICXS_FD {
                    self.icxs_offset += size;
                } else {
                    self.file_offset += size;
                }
                self.result(size as u64)?;
            }
            "write" => {
                if self.signed_argument32(0)? != STATE_FD {
                    self.result(u64::MAX)?;
                    return Ok(true);
                }
                let count = self.argument(2)?;
                require(
                    count <= 1 << 20 && self.file_offset as u64 <= (1 << 20) - count,
                    "ADI state exceeds limit",
                )?;
                let data = self.engine.read(self.argument(1)?, count)?;
                let offset = self.file_offset;
                let file = self.files.entry(self.file_path.clone()).or_default();
                let end = offset + data.len();
                if end > file.len() {
                    file.resize(end, 0);
                }
                file[offset..end].copy_from_slice(&data);
                self.file_offset = end;
                self.result(count)?;
            }
            "unlink" => {
                let path = self.string(self.argument(0)?)?;
                if path == STATE_PATH {
                    self.files.remove(&path);
                    self.file_offset = 0;
                    self.result(0)?;
                } else {
                    self.result(u64::MAX)?;
                }
            }
            "basename" => {
                let address = self.argument(0)?;
                let mut path = self.string(address)?;
                while path.ends_with('/') {
                    path.pop();
                }
                match path.rfind('/') {
                    Some(slash) => self.result(guest_add(address, slash as u64 + 1)?)?,
                    None => self.result(address)?,
                }
            }
            "procPIDPath" => {
                let path = b"/System/Library/PrivateFrameworks/CommerceKit.framework/Versions/A/Resources/commerce\0";
                if self.argument(1)? == 0 || (self.argument32(2)? as usize) < path.len() {
                    self.result(u64::MAX)?;
                    return Ok(true);
                }
                self.engine.write(self.argument(1)?, path)?;
                self.result(path.len() as u64 - 1)?;
            }
            _ => return Ok(false),
        }
        Ok(true)
    }
}
