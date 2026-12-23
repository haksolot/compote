//! pbzx, the stream inside a xip's `Content`: `pbzx`, a big-endian u64 chunk size, then chunks
//! of a big-endian u64 uncompressed size, a u64 stored size and the data, an xz stream, or the
//! bytes themselves when they did not compress.
//!
//! [`Decoder`] decompresses the chunks on a few threads and reads them back in order, with a
//! bounded number in flight so that memory stays flat whatever the reader's pace.

use std::collections::BTreeMap;
use std::io::{self, Read};
use std::sync::mpsc::{Receiver, SyncSender, sync_channel};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;

use anyhow::{Context, Result, bail, ensure};

const MAGIC: &[u8; 4] = b"pbzx";
const XZ_MAGIC: &[u8; 6] = b"\xfd7zXZ\x00";
/// Larger chunks than this are refused rather than allocated.
const MAX_CHUNK: u64 = 256 << 20;

/// One chunk as stored.
#[derive(Debug)]
pub struct Chunk {
    pub uncompressed_size: u64,
    pub data: Vec<u8>,
}

/// Reads the chunks of a pbzx stream one by one, without decompressing them.
pub struct ChunkReader<R> {
    input: R,
}

impl<R: Read> ChunkReader<R> {
    pub fn new(mut input: R) -> Result<Self> {
        let mut header = [0u8; 12];
        input
            .read_exact(&mut header)
            .context("The xip Content is too short")?;
        ensure!(
            &header[..4] == MAGIC,
            "The xip Content is not a pbzx stream"
        );
        Ok(Self { input })
    }

    /// The next chunk, or `None` at the end of the stream.
    pub fn next_chunk(&mut self) -> Result<Option<Chunk>> {
        let mut sizes = [0u8; 16];
        let mut filled = 0;
        while filled < sizes.len() {
            let n = self.input.read(&mut sizes[filled..])?;
            if n == 0 {
                ensure!(filled == 0, "Truncated pbzx chunk header");
                return Ok(None);
            }
            filled += n;
        }
        let uncompressed_size = u64::from_be_bytes(sizes[..8].try_into().unwrap());
        let stored = u64::from_be_bytes(sizes[8..].try_into().unwrap());
        ensure!(
            uncompressed_size <= MAX_CHUNK && stored <= MAX_CHUNK,
            "Implausible pbzx chunk ({stored} bytes for {uncompressed_size})"
        );
        let mut data = vec![0u8; stored as usize];
        self.input
            .read_exact(&mut data)
            .context("Truncated pbzx chunk")?;
        Ok(Some(Chunk {
            uncompressed_size,
            data,
        }))
    }
}

/// Decompresses one chunk.
pub fn decode_chunk(chunk: &Chunk) -> Result<Vec<u8>> {
    if !chunk.data.starts_with(XZ_MAGIC) {
        ensure!(
            chunk.data.len() as u64 == chunk.uncompressed_size,
            "A stored pbzx chunk has {} bytes for {}",
            chunk.data.len(),
            chunk.uncompressed_size
        );
        return Ok(chunk.data.clone());
    }
    let mut out = Vec::with_capacity(chunk.uncompressed_size as usize);
    xz2::read::XzDecoder::new(&chunk.data[..])
        // One byte more than it said is enough to refuse it.
        .take(chunk.uncompressed_size + 1)
        .read_to_end(&mut out)
        .context("Corrupt xz chunk in the xip")?;
    ensure!(
        out.len() as u64 == chunk.uncompressed_size,
        "An xz chunk of the xip gave {} bytes instead of {}",
        out.len(),
        chunk.uncompressed_size
    );
    Ok(out)
}

type Decoded = (u64, Result<Vec<u8>>);

/// The decompressed bytes of a pbzx stream, decoded on `threads` threads with at most
/// `in_flight` chunks held at once (read, queued, decoding or decoded and waiting).
pub struct Decoder {
    results: Receiver<Decoded>,
    /// Gives a permit back each time a chunk is consumed.
    permits: SyncSender<()>,
    pending: BTreeMap<u64, Result<Vec<u8>>>,
    next: u64,
    current: Vec<u8>,
    position: usize,
    threads: Vec<JoinHandle<()>>,
    done: bool,
}

impl Decoder {
    pub fn new<R: Read + Send + 'static>(
        input: R,
        threads: usize,
        in_flight: usize,
    ) -> Result<Self> {
        let threads = threads.max(1);
        let in_flight = in_flight.max(threads);
        let mut chunks = ChunkReader::new(input)?;

        let (permit_tx, permit_rx) = sync_channel::<()>(in_flight);
        for _ in 0..in_flight {
            permit_tx.send(()).unwrap();
        }
        let (work_tx, work_rx) = sync_channel::<(u64, Chunk)>(threads);
        let (result_tx, result_rx) = sync_channel::<Decoded>(in_flight + 1);
        let work_rx = Arc::new(Mutex::new(work_rx));

        let mut handles = Vec::new();
        let reader_results = result_tx.clone();
        handles.push(std::thread::spawn(move || {
            let mut index = 0u64;
            loop {
                // Stops when the decoder is dropped and the permits channel closes.
                if permit_rx.recv().is_err() {
                    return;
                }
                match chunks.next_chunk() {
                    Ok(Some(chunk)) => {
                        if work_tx.send((index, chunk)).is_err() {
                            return;
                        }
                    }
                    Ok(None) => return,
                    Err(error) => {
                        let _ = reader_results.send((index, Err(error)));
                        return;
                    }
                }
                index += 1;
            }
        }));
        for _ in 0..threads {
            let work_rx = Arc::clone(&work_rx);
            let result_tx = result_tx.clone();
            handles.push(std::thread::spawn(move || {
                loop {
                    let job = work_rx.lock().unwrap().recv();
                    let Ok((index, chunk)) = job else { return };
                    if result_tx.send((index, decode_chunk(&chunk))).is_err() {
                        return;
                    }
                }
            }));
        }
        drop(result_tx);

        Ok(Self {
            results: result_rx,
            permits: permit_tx,
            pending: BTreeMap::new(),
            next: 0,
            current: Vec::new(),
            position: 0,
            threads: handles,
            done: false,
        })
    }

    /// Moves to the next decoded chunk; false at the end of the stream.
    fn advance(&mut self) -> Result<bool> {
        loop {
            if let Some(result) = self.pending.remove(&self.next) {
                self.next += 1;
                self.current = result?;
                self.position = 0;
                let _ = self.permits.try_send(());
                return Ok(true);
            }
            match self.results.recv() {
                Ok((index, result)) => {
                    if index < self.next {
                        bail!("pbzx chunk {index} decoded twice");
                    }
                    self.pending.insert(index, result);
                }
                // Every thread is gone: the stream ended, unless chunks are missing.
                Err(_) => {
                    ensure!(
                        self.pending.is_empty(),
                        "pbzx chunk {} is missing",
                        self.next
                    );
                    return Ok(false);
                }
            }
        }
    }
}

impl Read for Decoder {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        while self.position == self.current.len() {
            if self.done {
                return Ok(0);
            }
            match self.advance() {
                Ok(true) => {}
                Ok(false) => {
                    self.done = true;
                    return Ok(0);
                }
                Err(error) => return Err(io::Error::other(format!("{error:#}"))),
            }
        }
        let n = buf.len().min(self.current.len() - self.position);
        buf[..n].copy_from_slice(&self.current[self.position..self.position + n]);
        self.position += n;
        Ok(n)
    }
}

impl Drop for Decoder {
    fn drop(&mut self) {
        // Closing the receivers unblocks every thread.
        let (_, closed) = sync_channel(0);
        self.results = closed;
        let (open, _) = sync_channel(0);
        self.permits = open;
        for handle in self.threads.drain(..) {
            let _ = handle.join();
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::io::{Cursor, Write};

    /// A pbzx stream of `data` cut in chunks of `chunk` bytes, every other one left stored.
    pub fn pbzx(data: &[u8], chunk: usize) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(MAGIC);
        out.extend_from_slice(&(chunk as u64).to_be_bytes());
        for (i, part) in data.chunks(chunk).enumerate() {
            let stored = if i % 2 == 1 {
                part.to_vec()
            } else {
                let mut e = xz2::write::XzEncoder::new(Vec::new(), 1);
                e.write_all(part).unwrap();
                e.finish().unwrap()
            };
            out.extend_from_slice(&(part.len() as u64).to_be_bytes());
            out.extend_from_slice(&(stored.len() as u64).to_be_bytes());
            out.extend_from_slice(&stored);
        }
        out
    }

    fn sample(len: usize) -> Vec<u8> {
        (0..len).map(|i| (i * 31 % 251) as u8).collect()
    }

    #[test]
    fn reads_chunks_in_order() {
        let data = sample(10_000);
        let stream = pbzx(&data, 3000);
        let mut reader = ChunkReader::new(Cursor::new(stream)).unwrap();
        let mut out = Vec::new();
        let mut count = 0;
        while let Some(chunk) = reader.next_chunk().unwrap() {
            out.extend(decode_chunk(&chunk).unwrap());
            count += 1;
        }
        assert_eq!(count, 4);
        assert_eq!(out, data);
    }

    #[test]
    fn decodes_in_parallel_in_order() {
        let data = sample(1_000_000);
        for (threads, in_flight) in [(1, 1), (4, 4), (3, 8)] {
            let mut decoder =
                Decoder::new(Cursor::new(pbzx(&data, 7_777)), threads, in_flight).unwrap();
            let mut out = Vec::new();
            decoder.read_to_end(&mut out).unwrap();
            assert_eq!(out, data);
        }
    }

    #[test]
    fn dropping_early_stops_the_threads() {
        let data = sample(500_000);
        let mut decoder = Decoder::new(Cursor::new(pbzx(&data, 1000)), 4, 4).unwrap();
        let mut first = [0u8; 10];
        decoder.read_exact(&mut first).unwrap();
        drop(decoder);
    }

    #[test]
    fn reports_corrupt_chunks() {
        let data = sample(20_000);
        let mut stream = pbzx(&data, 5000);
        // The first chunk is xz; flip a byte in its payload.
        stream[12 + 16 + 40] ^= 0xff;
        let mut decoder = Decoder::new(Cursor::new(stream), 2, 2).unwrap();
        let mut out = Vec::new();
        assert!(decoder.read_to_end(&mut out).is_err());
    }

    #[test]
    fn rejects_truncated_streams() {
        let data = sample(20_000);
        let stream = pbzx(&data, 5000);
        let mut reader = ChunkReader::new(Cursor::new(&stream[..stream.len() - 3])).unwrap();
        let mut result = Ok(None);
        for _ in 0..5 {
            result = reader.next_chunk();
            if result.is_err() {
                break;
            }
        }
        assert!(result.is_err());
        assert!(ChunkReader::new(Cursor::new(b"bzip2 data..")).is_err());
    }
}
