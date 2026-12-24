use super::{Services, XpcObject};
use crate::error::{Result, require};

impl Services {
    pub(super) fn xpc_service(&mut self, name: &str) -> Result<bool> {
        match name {
            "xpcConnectionSendMessageWithReplySync" => {
                let reply = self.xpc_sync_reply.clone();
                let object = self.new_xpc_object(reply);
                self.result(object)?;
            }
            "xpcConnectionCreateMachService"
            | "xpcDictionaryCreateEmpty"
            | "xpcDictionaryCreateReply" => {
                let object = self.new_xpc_object(None);
                self.result(object)?;
            }
            "xpcConnectionSetEventHandler" => {
                let block = self.engine.read(self.argument(1)?, 64)?;
                let address = self.allocate(64, 16)?;
                self.engine.write(address, &block)?;
                self.xpc_event_handler = address;
                self.result(0)?;
            }
            "xpcDictionaryGetAuditToken" => {
                let address = self.argument(1)?;
                if address != 0 {
                    let mut token = [0u8; 32];
                    token[0..4].copy_from_slice(&u32::MAX.to_le_bytes());
                    token[20..24].copy_from_slice(&123u32.to_le_bytes());
                    token[24..28].copy_from_slice(&100_000u32.to_le_bytes());
                    token[28..32].copy_from_slice(&1u32.to_le_bytes());
                    self.engine.write(address, &token)?;
                }
                self.result(0)?;
            }
            "xpcDictionarySendReply" => {
                if let Some(data) = self
                    .xpc_objects
                    .get(&self.argument(0)?)
                    .and_then(|o| o.data.clone())
                {
                    self.xpc_reply = data;
                }
                self.xpc_replied = true;
                self.result(0)?;
            }
            "xpcGetType" => {
                let object = self.argument(0)?;
                let kind = if self.xpc_objects.contains_key(&object) {
                    self.symbols
                        .get("__xpc_type_dictionary")
                        .copied()
                        .unwrap_or(0)
                } else {
                    0
                };
                self.result(kind)?;
            }
            "xpcDictionarySetData" => {
                let object = self.argument(0)?;
                let count = self.argument(3)?;
                require(count <= 1 << 20, "XPC data exceeds limit")?;
                self.xpc_data = self.engine.read(self.argument(2)?, count)?;
                if let Some(mut value) = self.xpc_objects.remove(&object) {
                    self.release_xpc_buffer(&mut value)?;
                    value.data = Some(self.xpc_data.clone());
                    self.xpc_objects.insert(object, value);
                }
                self.result(0)?;
            }
            "xpcDictionaryGetData" => {
                let object = self.argument(0)?;
                let length_address = self.argument(2)?;
                let Some(mut value) = self
                    .xpc_objects
                    .get(&object)
                    .cloned()
                    .filter(|v| v.data.is_some())
                else {
                    if length_address != 0 {
                        self.engine.write_u64(length_address, 0)?;
                    }
                    self.result(0)?;
                    return Ok(true);
                };
                let data = value.data.clone().unwrap_or_default();
                if value.address == 0 {
                    value.address = self.allocate(data.len().max(1) as u64, 16)?;
                    self.engine.write(value.address, &data)?;
                    self.xpc_objects.insert(object, value.clone());
                }
                if length_address != 0 {
                    self.engine.write_u64(length_address, data.len() as u64)?;
                }
                self.result(value.address)?;
            }
            "xpcRetain" => {
                let object = self.argument(0)?;
                if let Some(value) = self.xpc_objects.get_mut(&object) {
                    value.retain_count += 1;
                }
                self.result(object)?;
            }
            "xpcRelease" => {
                self.release_xpc_object(self.argument(0)?)?;
                self.result(0)?;
            }
            "machMsg" => {
                let address = self.argument(0)?;
                let size = u64::from(self.argument32(2)?);
                require(size > 0 && size <= 1 << 20, "Invalid Mach message size")?;
                self.mach_message_reply = self.engine.read(address, size)?;
                self.result(0)?;
            }
            _ => return Ok(false),
        }
        Ok(true)
    }

    pub fn release_xpc_object(&mut self, object: u64) -> Result<()> {
        let Some(mut value) = self.xpc_objects.remove(&object) else {
            return Ok(());
        };
        value.retain_count = value.retain_count.saturating_sub(1);
        if value.retain_count > 0 {
            self.xpc_objects.insert(object, value);
            return Ok(());
        }
        self.release_xpc_buffer(&mut value)
    }

    fn release_xpc_buffer(&mut self, value: &mut XpcObject) -> Result<()> {
        if value.address != 0 && self.allocations.contains_key(&value.address) {
            self.release(value.address)?;
        }
        value.address = 0;
        Ok(())
    }
}
