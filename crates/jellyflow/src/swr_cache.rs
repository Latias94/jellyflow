//! Host-driven, stale-while-revalidate raster slots. No clock or executor is required.
use crate::FxHashMap;
use std::hash::Hash;

#[derive(Debug, PartialEq)]
pub enum SwrLookup<'a, V> {
    Exact(&'a V),
    StaleFallback {
        cached: &'a V,
        cached_scale: f32,
        request_bucket: u32,
        generation: u64,
    },
    Empty {
        request_bucket: u32,
        generation: u64,
    },
}

#[derive(Debug)]
struct Slot<V> {
    content_rev: u64,
    cached: Option<(u32, V)>,
    bytes: usize,
    in_flight: Option<(u32, u64)>,
    used: u64,
}

/// One retained raster and at most one outstanding request per key. Pending slots
/// also count toward the entry limit. Generations survive eviction and invalidation.
#[derive(Debug)]
pub struct SwrRasterCache<K, V> {
    slots: FxHashMap<K, Slot<V>>,
    max_entries: usize,
    max_bytes: usize,
    bytes: usize,
    buckets_per_unit: u32,
    sequence: u64,
}
impl<K: Eq + Hash, V> SwrRasterCache<K, V> {
    /// Quantize to 1/64 scale increments by default.
    pub fn new(max_entries: usize, max_bytes: usize) -> Self {
        Self::with_quantization(max_entries, max_bytes, 64)
    }
    pub fn with_quantization(max_entries: usize, max_bytes: usize, buckets_per_unit: u32) -> Self {
        Self {
            slots: FxHashMap::default(),
            max_entries,
            max_bytes,
            bytes: 0,
            buckets_per_unit: buckets_per_unit.max(1),
            sequence: 0,
        }
    }
    pub fn len(&self) -> usize {
        self.slots.len()
    }
    pub fn is_empty(&self) -> bool {
        self.slots.is_empty()
    }
    pub fn byte_size(&self) -> usize {
        self.bytes
    }
    /// Zero is reserved for invalid requests.
    pub fn bucket(&self, scale: f32) -> u32 {
        if !scale.is_finite() || scale <= 0. {
            return 0;
        }
        ((f64::from(scale) * f64::from(self.buckets_per_unit)).round() as u32).max(1)
    }
    pub fn scale_for_bucket(&self, bucket: u32) -> f32 {
        bucket as f32 / self.buckets_per_unit as f32
    }
    fn touch(&mut self) -> u64 {
        self.sequence = self.sequence.wrapping_add(1).max(1);
        self.sequence
    }
    fn evict_oldest(&mut self) {
        if let Some(oldest) = self.slots.values().map(|s| s.used).min() {
            self.remove_matching(|_, s| s.used == oldest);
        }
    }
    fn remove_matching(&mut self, mut matches: impl FnMut(&K, &Slot<V>) -> bool) {
        self.slots.retain(|k, s| {
            if !matches(k, s) {
                return true;
            }
            self.bytes -= s.bytes;
            false
        });
    }
    /// During zoom freeze a previous scale of the same content can remain visible.
    /// A repeated request shares its token. Hosts may defer scheduling until zoom settles.
    /// Generation zero indicates a disabled cache or invalid scale and cannot commit.
    pub fn lookup(
        &mut self,
        key: K,
        content_rev: u64,
        scale: f32,
        zoom_freeze: bool,
    ) -> SwrLookup<'_, V> {
        let request_bucket = self.bucket(scale);
        if request_bucket == 0 || self.max_entries == 0 {
            return SwrLookup::Empty {
                request_bucket,
                generation: 0,
            };
        }
        if self.slots.len() >= self.max_entries && !self.slots.contains_key(&key) {
            self.evict_oldest();
        }
        let used = self.touch();
        let s = self.slots.entry(key).or_insert_with(|| Slot {
            content_rev,
            cached: None,
            bytes: 0,
            in_flight: None,
            used,
        });
        s.used = used;
        if s.content_rev != content_rev {
            self.bytes -= s.bytes;
            s.bytes = 0;
            s.cached = None;
            s.in_flight = None;
            s.content_rev = content_rev;
        }
        if let Some((bucket, ref value)) = s.cached
            && bucket == request_bucket
        {
            s.in_flight = None;
            return SwrLookup::Exact(value);
        }
        let generation = match s.in_flight {
            Some((bucket, id)) if bucket == request_bucket => id,
            _ => used,
        };
        s.in_flight = Some((request_bucket, generation));
        if zoom_freeze && let Some((bucket, ref cached)) = s.cached {
            return SwrLookup::StaleFallback {
                cached,
                cached_scale: bucket as f32 / self.buckets_per_unit as f32,
                request_bucket,
                generation,
            };
        }
        SwrLookup::Empty {
            request_bucket,
            generation,
        }
    }
    /// Accept exactly one completion matching the most recent request. Oversized
    /// results leave the previous raster available and release the request token.
    pub fn commit(
        &mut self,
        key: K,
        content_rev: u64,
        bucket: u32,
        generation: u64,
        value: V,
        byte_size: usize,
    ) -> bool {
        let Some(s) = self.slots.get_mut(&key) else {
            return false;
        };
        if s.content_rev != content_rev || s.in_flight != Some((bucket, generation)) {
            return false;
        }
        s.in_flight = None;
        if byte_size > self.max_bytes {
            return false;
        }
        self.bytes -= s.bytes;
        s.bytes = byte_size;
        s.cached = Some((bucket, value));
        self.sequence = self.sequence.wrapping_add(1).max(1);
        s.used = self.sequence;
        // The newly committed slot is MRU and fits alone. Subtract before adding
        // to avoid overflowing usize even with an unbounded byte budget.
        while self.bytes > self.max_bytes - byte_size {
            self.evict_oldest();
        }
        self.bytes += byte_size;
        true
    }
    pub fn invalidate(&mut self, key: &K) -> bool {
        if let Some(slot) = self.slots.remove(key) {
            self.bytes -= slot.bytes;
            true
        } else {
            false
        }
    }
    pub fn invalidate_where(&mut self, mut matches: impl FnMut(&K) -> bool) {
        self.remove_matching(|key, _| matches(key));
    }
    pub fn invalidate_prefix(&mut self, prefix: &str)
    where
        K: AsRef<str>,
    {
        self.invalidate_where(|key| key.as_ref().starts_with(prefix));
    }
    pub fn clear(&mut self) {
        self.slots.clear();
        self.bytes = 0;
    }
}
