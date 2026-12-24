use aes::Aes128;
use aes::cipher::{BlockDecrypt, BlockEncrypt, KeyInit, generic_array::GenericArray};
use sha2::{Digest, Sha256};

use super::Services;
use crate::bytes::{put_u64, u32_at, u64_at};
use crate::error::{Result, bail, guest_add, require};

/// An `IOConnectCallStructMethod` waiting for the virtual FairPlay kernel's answer.
pub(crate) struct IoConnect {
    selector: u32,
    input: Vec<u8>,
    capacity: u64,
    size_address: u64,
    output_address: u64,
    pub indirect: Vec<u8>,
    indirect_address: u64,
}

impl Services {
    pub(super) fn kernel_service(&mut self, name: &str) -> Result<bool> {
        match name {
            "waitForKernelService" => {
                if self.string(self.argument(0)?)? != "IOAESAccelerator" {
                    self.result(0)?;
                    return Ok(true);
                }
                if self.aes_service == 0 {
                    let unhandled = self.add_function("$IOAES.unhandled", "returnZero")?;
                    let retain = self.add_function("$IOAES.retain", "returnUnchanged")?;
                    let perform = self.add_function("$IOAES.perform", "ioAESPerform")?;
                    let mut vtable = unhandled.to_le_bytes().repeat(0x120);
                    put_u64(&mut vtable, 0x20, retain)?;
                    put_u64(&mut vtable, 0x550, perform)?;
                    put_u64(&mut vtable, 0x890, perform)?;
                    let table = self.add_data("kernel.ioaes.vtable", &vtable)?;
                    self.aes_service = self.allocate(16, 16)?;
                    self.engine.write_u64(self.aes_service, table)?;
                }
                self.result(self.aes_service)?;
            }
            "newKernelBufferDescriptor" | "newKernelBufferDescriptorAt" => {
                let owned = name == "newKernelBufferDescriptor";
                let capacity = self.argument(if owned { 2 } else { 1 })?;
                if capacity == 0 || capacity > 64 << 20 {
                    self.result(0)?;
                    return Ok(true);
                }
                let address = if owned {
                    let address = self.allocate(capacity, 16)?;
                    self.engine.write(address, &vec![0; capacity as usize])?;
                    address
                } else {
                    self.argument(0)?
                };
                self.create_kernel_buffer(address, capacity)?;
            }
            "kernelBufferPrepare"
            | "kernelBufferAddress"
            | "kernelBufferRead"
            | "kernelBufferWrite" => {
                let descriptor = self.argument(0)?;
                let buffer = self.engine.read_u64(guest_add(descriptor, 8)?)?;
                let capacity = self.engine.read_u64(guest_add(descriptor, 16)?)?;
                match name {
                    "kernelBufferPrepare" => {
                        let invalid = buffer == 0 || capacity == 0 || capacity > 64 << 20;
                        self.result(if invalid { 3 } else { 0 })?;
                    }
                    "kernelBufferAddress" => self.result(buffer)?,
                    _ => {
                        let offset = self.argument(1)?;
                        let address = self.argument(2)?;
                        let length = self.argument(3)?;
                        if offset > capacity || length > capacity - offset || length > 64 << 20 {
                            self.result(0)?;
                            return Ok(true);
                        }
                        let in_buffer = guest_add(buffer, offset)?;
                        let (source, destination) = if name == "kernelBufferRead" {
                            (in_buffer, address)
                        } else {
                            (address, in_buffer)
                        };
                        let bytes = self.engine.read(source, length)?;
                        self.engine.write(destination, &bytes)?;
                        self.result(length)?;
                    }
                }
            }
            "ioAESPerform" => self.perform_aes()?,
            "unsupportedKernelBufferMethod" => bail!("Unsupported kernel buffer method"),
            _ => return Ok(false),
        }
        Ok(true)
    }

    fn create_kernel_buffer(&mut self, address: u64, capacity: u64) -> Result<()> {
        if self.buffer_vtable == 0 {
            let unhandled =
                self.add_function("$IOBuffer.unhandled", "unsupportedKernelBufferMethod")?;
            let prepare = self.add_function("$IOBuffer.prepare", "kernelBufferPrepare")?;
            let complete = self.add_function("$IOBuffer.complete", "returnZero")?;
            let get_address = self.add_function("$IOBuffer.address", "kernelBufferAddress")?;
            let read = self.add_function("$IOBuffer.read", "kernelBufferRead")?;
            let write = self.add_function("$IOBuffer.write", "kernelBufferWrite")?;
            let mut table = unhandled.to_le_bytes().repeat(0x200);
            for (offset, value) in [
                (0x28, complete),
                (0xc8, read),
                (0xd0, write),
                (0xd8, prepare),
                (0xe0, complete),
                (0x148, get_address),
                (0x218, prepare),
                (0x220, complete),
                (0x308, get_address),
            ] {
                put_u64(&mut table, offset, value)?;
            }
            self.buffer_vtable = self.add_data("kernel.buffer.vtable", &table)?;
        }
        let descriptor = self.allocate(24, 16)?;
        self.engine.write_u64(descriptor, self.buffer_vtable)?;
        self.engine.write_u64(guest_add(descriptor, 8)?, address)?;
        self.engine
            .write_u64(guest_add(descriptor, 16)?, capacity)?;
        self.result(descriptor)
    }

    fn perform_aes(&mut self) -> Result<()> {
        let arguments = (0..9)
            .map(|i| self.argument(i))
            .collect::<Result<Vec<_>>>()?;
        let length = arguments[3];
        if length == 0 || length > 64 << 20 || length % 16 != 0 {
            return self.result(3);
        }
        let source_base = self.engine.read_u64(guest_add(arguments[1], 8)?)?;
        let source_capacity = self.engine.read_u64(guest_add(arguments[1], 16)?)?;
        let destination_base = self.engine.read_u64(guest_add(arguments[2], 8)?)?;
        let destination_capacity = self.engine.read_u64(guest_add(arguments[2], 16)?)?;
        if arguments[7] > source_capacity
            || length > source_capacity - arguments[7]
            || arguments[8] > destination_capacity
            || length > destination_capacity - arguments[8]
        {
            return self.result(3);
        }
        let source = self
            .engine
            .read(guest_add(source_base, arguments[7])?, length)?;
        let iv = self.engine.read(arguments[4], 16)?;
        let key_data = self.engine.read(arguments[6], 40)?;
        let (destination, next_iv) = io_aes(&source, &iv, self.argument32(5)?, &key_data)?;
        self.engine
            .write(guest_add(destination_base, arguments[8])?, &destination)?;
        self.engine.write(arguments[4], &next_iv)?;
        self.result(0)
    }

    pub fn io_connect_begin(&mut self) -> Result<IoConnect> {
        let selector = self.argument32(1)?;
        let count = self.argument(3)?;
        let size_address = self.argument(5)?;
        let capacity = if size_address == 0 {
            0
        } else {
            self.engine.read_u64(size_address)?
        };
        require(
            count <= 1 << 20 && capacity <= 1 << 20,
            "IOKit buffer exceeds limit",
        )?;
        let input = self.engine.read(self.argument(2)?, count)?;
        let mut indirect = vec![];
        let mut indirect_address = 0;
        if selector == 26 && input.len() == 16 {
            indirect_address = u64_at(&input, 0)?;
            let length = u64_at(&input, 8)?;
            require(
                length > 0 && length <= 1 << 20,
                "Invalid indirect IOKit buffer",
            )?;
            indirect = self.engine.read(indirect_address, length)?;
        }
        Ok(IoConnect {
            selector,
            input,
            capacity,
            size_address,
            output_address: self.argument(4)?,
            indirect,
            indirect_address,
        })
    }

    pub fn io_connect_finish(
        &mut self,
        call: IoConnect,
        updated: Vec<u8>,
        status: i32,
    ) -> Result<()> {
        let mut output = call.input[..call.input.len().min(call.capacity as usize)].to_vec();
        let (mut updated, mut status) = (updated, status);
        if status != 0
            && call.selector == 26
            && call.indirect.len() >= 16
            && call.input.len() as u64 == call.capacity
        {
            updated = call.indirect.clone();
            let end = updated.len();
            let digest = Sha256::digest(&call.indirect[..end - 16]);
            updated[end - 16..].copy_from_slice(&digest[..16]);
            output = call.input.clone();
            status = 0;
        }
        if !updated.is_empty() {
            require(
                updated.len() <= call.indirect.len(),
                "FairPlay response exceeds indirect buffer",
            )?;
            self.engine.write(call.indirect_address, &updated)?;
            if output.len() >= 8 {
                put_u64(&mut output, 0, call.indirect_address)?;
            }
        }
        require(
            output.len() as u64 <= call.capacity,
            "FairPlay response exceeds output buffer",
        )?;
        self.engine.write(call.output_address, &output)?;
        if call.size_address != 0 {
            self.engine
                .write_u64(call.size_address, output.len() as u64)?;
        }
        self.result(u64::from(status as u32))
    }
}

/// The IOAESAccelerator operations FairPlay uses: AES-128-CBC with the zero key behind
/// handle 0x89c, without padding.
pub(crate) fn io_aes(
    source: &[u8],
    iv: &[u8],
    operation: u32,
    key_data: &[u8],
) -> Result<(Vec<u8>, Vec<u8>)> {
    require(
        !source.is_empty()
            && source.len().is_multiple_of(16)
            && iv.len() == 16
            && key_data.len() == 40,
        "Invalid IOAES parameters",
    )?;
    require(
        u32_at(key_data, 36)? == 0x89c,
        "Unsupported IOAES key handle",
    )?;
    let cipher = Aes128::new(&GenericArray::from([0u8; 16]));
    let mut previous: [u8; 16] = iv.try_into().unwrap();
    let mut output = Vec::with_capacity(source.len());
    match operation {
        0 => {
            for chunk in source.as_chunks::<16>().0 {
                let mut block = [0u8; 16];
                for i in 0..16 {
                    block[i] = chunk[i] ^ previous[i];
                }
                let mut block = GenericArray::from(block);
                cipher.encrypt_block(&mut block);
                previous = block.into();
                output.extend_from_slice(&previous);
            }
            Ok((output, previous.to_vec()))
        }
        1 => {
            for chunk in source.as_chunks::<16>().0 {
                let mut block = GenericArray::clone_from_slice(chunk);
                cipher.decrypt_block(&mut block);
                for i in 0..16 {
                    output.push(block[i] ^ previous[i]);
                }
                previous = *chunk;
            }
            Ok((output, source[source.len() - 16..].to_vec()))
        }
        _ => bail!("Unsupported IOAES operation"),
    }
}

#[cfg(test)]
mod tests {
    use super::io_aes;

    fn key_data() -> Vec<u8> {
        let mut key = vec![0u8; 40];
        key[36..40].copy_from_slice(&0x89cu32.to_le_bytes());
        key
    }

    #[test]
    fn ioaes_matches_aes128_cbc_with_zero_key() {
        // AES-128 of the zero block under the zero key (FIPS-197 derived, well known).
        let (encrypted, iv) = io_aes(&[0; 16], &[0; 16], 0, &key_data()).unwrap();
        assert_eq!(hex(&encrypted), "66e94bd4ef8a2c3b884cfa59ca342b2e");
        assert_eq!(iv, encrypted);
        let plain: Vec<u8> = (0u8..48).collect();
        let iv = [7u8; 16];
        let (cipher, _) = io_aes(&plain, &iv, 0, &key_data()).unwrap();
        let (decrypted, next) = io_aes(&cipher, &iv, 1, &key_data()).unwrap();
        assert_eq!(decrypted, plain);
        assert_eq!(next, cipher[32..].to_vec());
    }

    #[test]
    fn ioaes_rejects_other_key_handles() {
        assert!(io_aes(&[0; 16], &[0; 16], 0, &[0; 40]).is_err());
    }

    fn hex(data: &[u8]) -> String {
        data.iter().map(|b| format!("{b:02x}")).collect()
    }
}
