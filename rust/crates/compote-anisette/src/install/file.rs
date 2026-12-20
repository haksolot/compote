//! Bounded random-access views that compose without downloading their parent
//! (swift-anisette's `AssetFile` and `AssetDataCache`).

use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex};

use crate::error::{Result, require};

type Reader = dyn Fn(u64, usize) -> Result<Vec<u8>> + Send + Sync;

/// A file of `size` bytes read through a closure. Reads are bounds-checked here,
/// so a reader only ever sees ranges inside the file.
#[derive(Clone)]
pub(crate) struct AssetFile {
    pub size: u64,
    reader: Arc<Reader>,
}

impl AssetFile {
    pub fn new(
        size: u64,
        reader: impl Fn(u64, usize) -> Result<Vec<u8>> + Send + Sync + 'static,
    ) -> Self {
        Self {
            size,
            reader: Arc::new(reader),
        }
    }

    pub fn read(&self, offset: u64, count: usize) -> Result<Vec<u8>> {
        require(
            count <= 256 << 20 && offset <= self.size && count as u64 <= self.size - offset,
            "Asset read exceeds file bounds",
        )?;
        if count == 0 {
            return Ok(vec![]);
        }
        let bytes = (self.reader)(offset, count)?;
        require(bytes.len() == count, "Truncated asset read")?;
        Ok(bytes)
    }

    pub fn section(&self, offset: u64, length: u64) -> Result<Self> {
        require(
            offset <= self.size && length <= self.size - offset,
            "Asset section exceeds file bounds",
        )?;
        let parent = self.clone();
        Ok(Self::new(length, move |position, count| {
            parent.read(offset + position, count)
        }))
    }

    pub fn memory(data: Vec<u8>) -> Self {
        let data = Arc::new(data);
        Self::new(data.len() as u64, move |offset, count| {
            Ok(data[offset as usize..offset as usize + count].to_vec())
        })
    }
}

/// Thread-safe bounded FIFO cache owned by each reader; nothing survives an installation.
pub(crate) struct DataCache {
    maximum: usize,
    state: Mutex<CacheState>,
}

#[derive(Default)]
struct CacheState {
    bytes: usize,
    values: HashMap<u64, Arc<Vec<u8>>>,
    order: VecDeque<u64>,
}

impl DataCache {
    pub fn new(maximum: usize) -> Self {
        Self {
            maximum,
            state: Mutex::default(),
        }
    }

    pub fn get(&self, key: u64) -> Option<Arc<Vec<u8>>> {
        self.state.lock().unwrap().values.get(&key).cloned()
    }

    pub fn insert(&self, key: u64, data: Arc<Vec<u8>>) {
        if data.len() > self.maximum {
            return;
        }
        let mut state = self.state.lock().unwrap();
        if let Some(old) = state.values.remove(&key) {
            state.bytes -= old.len();
            state.order.retain(|k| *k != key);
        }
        while state.bytes + data.len() > self.maximum {
            let Some(oldest) = state.order.pop_front() else {
                break;
            };
            if let Some(old) = state.values.remove(&oldest) {
                state.bytes -= old.len();
            }
        }
        state.bytes += data.len();
        state.values.insert(key, data);
        state.order.push_back(key);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sections_compose_and_reads_stay_in_bounds() {
        let file = AssetFile::memory((0u8..100).collect());
        let section = file.section(10, 50).unwrap();
        assert_eq!(section.read(5, 3).unwrap(), vec![15, 16, 17]);
        let inner = section.section(40, 10).unwrap();
        assert_eq!(inner.read(9, 1).unwrap(), vec![59]);
        assert!(inner.read(9, 2).is_err());
        assert!(file.section(90, 11).is_err());
        assert!(section.read(51, 0).is_err());
        assert_eq!(section.read(50, 0).unwrap(), Vec::<u8>::new());
    }

    #[test]
    fn the_cache_evicts_oldest_first_within_its_budget() {
        let cache = DataCache::new(10);
        cache.insert(1, Arc::new(vec![0; 4]));
        cache.insert(2, Arc::new(vec![0; 4]));
        cache.insert(3, Arc::new(vec![0; 4]));
        assert!(cache.get(1).is_none());
        assert!(cache.get(2).is_some() && cache.get(3).is_some());
        cache.insert(4, Arc::new(vec![0; 11]));
        assert!(cache.get(4).is_none());
    }
}
