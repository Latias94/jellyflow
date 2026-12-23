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

/// Outcome of [`SwrRasterCache::lookup_or_schedule`], pairing the display lookup with whether
/// this call minted a new in-flight generation that the caller should dispatch.
#[derive(Debug, PartialEq)]
pub struct SwrRequest<'a, V> {
    pub lookup: SwrLookup<'a, V>,
    pub should_schedule: bool,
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
    /// Read-only lookup for frozen frames (e.g. active zoom or camera motion). Never evicts
    /// warm entries, never inserts empty slots, and never mutates in-flight generations.
    #[must_use]
    pub fn peek(&self, key: &K, content_rev: u64, scale: f32) -> SwrLookup<'_, V> {
        let request_bucket = self.bucket(scale);
        if request_bucket == 0 || self.max_entries == 0 {
            return SwrLookup::Empty {
                request_bucket,
                generation: 0,
            };
        }
        let Some(s) = self.slots.get(key) else {
            return SwrLookup::Empty {
                request_bucket,
                generation: 0,
            };
        };
        if s.content_rev != content_rev {
            return SwrLookup::Empty {
                request_bucket,
                generation: 0,
            };
        }
        if let Some((bucket, ref value)) = s.cached {
            if bucket == request_bucket {
                return SwrLookup::Exact(value);
            }
            return SwrLookup::StaleFallback {
                cached: value,
                cached_scale: self.scale_for_bucket(bucket),
                request_bucket,
                generation: 0,
            };
        }
        SwrLookup::Empty {
            request_bucket,
            generation: 0,
        }
    }

    /// Returns the `(bucket, generation)` currently in flight for `key`, if any.
    #[must_use]
    pub fn in_flight(&self, key: &K) -> Option<(u32, u64)> {
        self.slots.get(key)?.in_flight
    }

    /// Looks up `key` and marks an in-flight generation when missing or stale, returning a
    /// [`SwrLookup::StaleFallback`] from a previous scale of the same content when `allow_stale`
    /// is `true`.
    ///
    /// Unlike [`Self::peek`], this method still updates LRU state and schedules missing or stale
    /// buckets (sharing the existing token on repeated requests). Zoom-frozen callers should use
    /// [`Self::peek`] or [`RasterSlot::request`] with [`crate::CanvasEngine::is_raster_frozen`]
    /// so warm entries are not evicted and no new jobs are minted while frozen.
    /// Generation zero indicates a disabled cache or invalid scale and cannot commit.
    pub fn lookup(
        &mut self,
        key: K,
        content_rev: u64,
        scale: f32,
        allow_stale: bool,
    ) -> SwrLookup<'_, V> {
        self.lookup_or_schedule(key, content_rev, scale, allow_stale)
            .lookup
    }

    /// Looks up `key` and marks an in-flight generation when missing or stale, returning
    /// `should_schedule = true` only when a fresh generation was minted by this call.
    pub fn lookup_or_schedule(
        &mut self,
        key: K,
        content_rev: u64,
        scale: f32,
        allow_stale: bool,
    ) -> SwrRequest<'_, V> {
        let request_bucket = self.bucket(scale);
        if request_bucket == 0 || self.max_entries == 0 {
            return SwrRequest {
                lookup: SwrLookup::Empty {
                    request_bucket,
                    generation: 0,
                },
                should_schedule: false,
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
            return SwrRequest {
                lookup: SwrLookup::Exact(value),
                should_schedule: false,
            };
        }
        let (generation, should_schedule) = match s.in_flight {
            Some((bucket, id)) if bucket == request_bucket => (id, false),
            _ => (used, true),
        };
        s.in_flight = Some((request_bucket, generation));
        if allow_stale && let Some((bucket, ref cached)) = s.cached {
            return SwrRequest {
                lookup: SwrLookup::StaleFallback {
                    cached,
                    cached_scale: bucket as f32 / self.buckets_per_unit as f32,
                    request_bucket,
                    generation,
                },
                should_schedule,
            };
        }
        SwrRequest {
            lookup: SwrLookup::Empty {
                request_bucket,
                generation,
            },
            should_schedule,
        }
    }

    /// Cancels a matching in-flight generation while retaining any previously cached raster.
    /// A subsequent retry mints a fresh generation so late canceled completions are rejected.
    pub fn cancel(&mut self, key: &K, generation: u64) -> bool {
        let Some(s) = self.slots.get_mut(key) else {
            return false;
        };
        if s.in_flight.is_some_and(|(_, g)| g == generation) {
            s.in_flight = None;
            if s.cached.is_none() {
                self.slots.remove(key);
            }
            true
        } else {
            false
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
            if s.cached.is_none() {
                self.slots.remove(&key);
            }
            return false;
        }
        let old_bytes = s.bytes;
        s.bytes = 0;
        self.bytes -= old_bytes;
        self.sequence = self.sequence.wrapping_add(1).max(1);
        s.used = self.sequence;
        // Evict other cached slots before assigning `s.bytes` so byte accounting can never
        // underflow even if `sequence` wraps around `u64::MAX`, without evicting 0-byte
        // in-flight slots that free no memory.
        while self.bytes > self.max_bytes - byte_size {
            let Some(oldest) = self
                .slots
                .iter()
                .filter(|(k, slot)| *k != &key && slot.bytes > 0)
                .map(|(_, slot)| slot.used)
                .min()
            else {
                break;
            };
            self.remove_matching(|k, slot| k != &key && slot.bytes > 0 && slot.used == oldest);
        }
        if let Some(s) = self.slots.get_mut(&key) {
            s.bytes = byte_size;
            s.cached = Some((bucket, value));
            self.bytes += byte_size;
            true
        } else {
            false
        }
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

/// One asynchronous rasterization job minted by [`RasterSlot::request`].
/// Keep this ticket with the background job and rasterize at [`Self::scale`].
#[derive(Debug, Clone, PartialEq)]
pub struct RasterRequest<K> {
    key: K,
    content_rev: u64,
    generation: u64,
    bucket: u32,
    scale: f32,
}

impl<K> RasterRequest<K> {
    #[must_use]
    pub fn key(&self) -> &K {
        &self.key
    }

    #[must_use]
    pub const fn content_rev(&self) -> u64 {
        self.content_rev
    }

    #[must_use]
    pub const fn generation(&self) -> u64 {
        self.generation
    }

    #[must_use]
    pub const fn bucket(&self) -> u32 {
        self.bucket
    }

    #[must_use]
    pub const fn scale(&self) -> f32 {
        self.scale
    }
}

/// Host-neutral stale-while-revalidate raster slot backed directly by [`SwrRasterCache`]
/// with single-source in-flight tracking (no secondary pending map).
///
/// While `frozen` is `true` (active zoom or camera motion), [`Self::request`] performs a
/// read-only [`SwrRasterCache::peek`] that never evicts warm entries or inserts empty slots.
#[derive(Debug)]
pub struct RasterSlot<K, V> {
    cache: SwrRasterCache<K, V>,
}

impl<K: Eq + Hash + Clone, V> RasterSlot<K, V> {
    /// Quantizes scales to `1/64` increments by default.
    #[must_use]
    pub fn new(max_entries: usize, max_bytes: usize) -> Self {
        Self::with_quantization(max_entries, max_bytes, 64)
    }

    #[must_use]
    pub fn with_quantization(max_entries: usize, max_bytes: usize, buckets_per_unit: u32) -> Self {
        Self {
            cache: SwrRasterCache::with_quantization(max_entries, max_bytes, buckets_per_unit),
        }
    }

    /// Read-only lookup at `zoom * scale_factor`. Never evicts or mutates in-flight state.
    #[must_use]
    pub fn peek(&self, key: &K, content_rev: u64, zoom: f32, scale_factor: f32) -> Option<&V> {
        let scale = valid_raster_scale(zoom, scale_factor)?;
        match self.cache.peek(key, content_rev, scale) {
            SwrLookup::Exact(value) | SwrLookup::StaleFallback { cached: value, .. } => Some(value),
            SwrLookup::Empty { .. } => None,
        }
    }

    /// Looks up the best available raster for `(key, content_rev)` at `zoom * scale_factor`.
    /// When `frozen` is `true`, performs a read-only peek without evicting warm entries or
    /// scheduling work. When settled (`frozen == false`), invokes `render` at most once per
    /// missing or stale quantized bucket.
    pub fn request(
        &mut self,
        key: K,
        content_rev: u64,
        zoom: f32,
        scale_factor: f32,
        frozen: bool,
        render: impl FnOnce(RasterRequest<K>),
    ) -> Option<&V> {
        let scale = valid_raster_scale(zoom, scale_factor)?;
        if frozen {
            return match self.cache.peek(&key, content_rev, scale) {
                SwrLookup::Exact(value) | SwrLookup::StaleFallback { cached: value, .. } => {
                    Some(value)
                }
                SwrLookup::Empty { .. } => None,
            };
        }
        let buckets_per_unit = self.cache.buckets_per_unit;
        let req = self
            .cache
            .lookup_or_schedule(key.clone(), content_rev, scale, true);
        let (cached, ticket) = match req.lookup {
            SwrLookup::Exact(value) => (Some(value), None),
            SwrLookup::StaleFallback {
                cached,
                request_bucket,
                generation,
                ..
            } => (
                Some(cached),
                (req.should_schedule && generation != 0).then_some((request_bucket, generation)),
            ),
            SwrLookup::Empty {
                request_bucket,
                generation,
            } => (
                None,
                (req.should_schedule && generation != 0).then_some((request_bucket, generation)),
            ),
        };
        if let Some((bucket, generation)) = ticket {
            let quantized_scale = bucket as f32 / buckets_per_unit as f32;
            render(RasterRequest {
                key,
                content_rev,
                generation,
                bucket,
                scale: quantized_scale,
            });
        }
        cached
    }

    /// Commits a completed raster, rejecting stale revisions, buckets, canceled generations,
    /// or oversized payloads.
    pub fn complete(&mut self, request: RasterRequest<K>, value: V, byte_size: usize) -> bool {
        self.cache.commit(
            request.key,
            request.content_rev,
            request.bucket,
            request.generation,
            value,
            byte_size,
        )
    }

    /// Cancels an in-flight request while retaining any previously cached raster and invalidating
    /// its generation so late completions cannot clobber subsequent retries.
    pub fn cancel(&mut self, request: RasterRequest<K>) -> bool {
        self.cache.cancel(&request.key, request.generation)
    }

    /// Returns the `(bucket, generation)` currently in flight for `key`, if any.
    #[must_use]
    pub fn in_flight(&self, key: &K) -> Option<(u32, u64)> {
        self.cache.in_flight(key)
    }

    pub fn invalidate(&mut self, key: &K) -> bool {
        self.cache.invalidate(key)
    }

    pub fn invalidate_where(&mut self, matches: impl FnMut(&K) -> bool) {
        self.cache.invalidate_where(matches);
    }

    pub fn invalidate_prefix(&mut self, prefix: &str)
    where
        K: AsRef<str>,
    {
        self.cache.invalidate_prefix(prefix);
    }

    pub fn clear(&mut self) {
        self.cache.clear();
    }

    #[must_use]
    pub fn byte_size(&self) -> usize {
        self.cache.byte_size()
    }

    #[must_use]
    pub fn len(&self) -> usize {
        self.cache.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.cache.is_empty()
    }
}

fn valid_raster_scale(zoom: f32, scale_factor: f32) -> Option<f32> {
    if !zoom.is_finite() || zoom <= 0.0 || !scale_factor.is_finite() || scale_factor <= 0.0 {
        return None;
    }
    let scale = zoom * scale_factor;
    (scale.is_finite() && scale > 0.0).then_some(scale)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn peek_does_not_evict_or_insert_empty_slots_when_frozen() {
        let mut cache: SwrRasterCache<u32, String> = SwrRasterCache::new(2, 1024);
        for k in [1u32, 2u32] {
            let req = cache.lookup_or_schedule(k, 1, 1.0, true);
            assert!(req.should_schedule);
            let SwrLookup::Empty {
                request_bucket,
                generation,
            } = req.lookup
            else {
                panic!("expected empty");
            };
            assert!(cache.commit(k, 1, request_bucket, generation, format!("v{k}"), 100));
        }
        assert_eq!(cache.len(), 2);

        // Peeking a missing key during freeze neither evicts warm keys nor inserts an empty slot.
        assert_eq!(
            cache.peek(&99, 1, 1.0),
            SwrLookup::Empty {
                request_bucket: cache.bucket(1.0),
                generation: 0,
            }
        );
        assert_eq!(cache.len(), 2);
        assert_eq!(cache.peek(&1, 1, 1.0), SwrLookup::Exact(&"v1".to_string()));
        assert_eq!(cache.peek(&2, 1, 1.0), SwrLookup::Exact(&"v2".to_string()));

        // Peeking a different scale returns StaleFallback with generation 0 and leaves in_flight None.
        assert!(matches!(
            cache.peek(&1, 1, 2.0),
            SwrLookup::StaleFallback {
                cached,
                generation: 0,
                ..
            } if cached == "v1"
        ));
        assert_eq!(cache.in_flight(&1), None);
        // Content revision mismatch returns Empty without mutating the warm slot.
        assert!(matches!(
            cache.peek(&1, 2, 1.0),
            SwrLookup::Empty { generation: 0, .. }
        ));
        assert_eq!(cache.peek(&1, 1, 1.0), SwrLookup::Exact(&"v1".to_string()));
    }

    #[test]
    fn cancel_clears_in_flight_retains_cached_and_rejects_late_completion() {
        let mut cache: SwrRasterCache<u32, &'static str> = SwrRasterCache::new(4, 1024);
        let init = cache.lookup_or_schedule(1, 1, 1.0, true);
        let SwrLookup::Empty {
            request_bucket: b1,
            generation: g0,
        } = init.lookup
        else {
            panic!("expected empty");
        };
        assert!(cache.commit(1, 1, b1, g0, "scale1", 64));

        // Request scale 2.0 -> should_schedule = true, repeated lookup -> should_schedule = false.
        let r1 = cache.lookup_or_schedule(1, 1, 2.0, true);
        assert!(r1.should_schedule);
        let SwrLookup::StaleFallback {
            cached: &"scale1",
            request_bucket: b2,
            generation: g1,
            ..
        } = r1.lookup
        else {
            panic!("expected stale fallback");
        };
        let r1_dup = cache.lookup_or_schedule(1, 1, 2.0, true);
        assert!(!r1_dup.should_schedule);
        assert_eq!(cache.in_flight(&1), Some((b2, g1)));

        // Cancel clears in_flight while keeping the scale 1.0 raster intact.
        assert!(!cache.cancel(&1, g1 + 99));
        assert!(cache.cancel(&1, g1));
        assert_eq!(cache.in_flight(&1), None);
        assert_eq!(cache.peek(&1, 1, 1.0), SwrLookup::Exact(&"scale1"));

        // Retry mints a fresh generation; late canceled completion cannot clobber the retry.
        let r2 = cache.lookup_or_schedule(1, 1, 2.0, true);
        assert!(r2.should_schedule);
        let SwrLookup::StaleFallback { generation: g2, .. } = r2.lookup else {
            panic!("expected stale fallback");
        };
        assert_ne!(g2, g1);
        assert!(!cache.commit(1, 1, b2, g1, "stale_late", 64));
        assert!(cache.commit(1, 1, b2, g2, "scale2", 64));
        assert_eq!(cache.peek(&1, 1, 2.0), SwrLookup::Exact(&"scale2"));

        // Canceling an empty slot drops it from the table.
        let empty = cache.lookup_or_schedule(2, 1, 1.0, false);
        let SwrLookup::Empty { generation: ge, .. } = empty.lookup else {
            panic!("expected empty");
        };
        assert_eq!(cache.len(), 2);
        assert!(cache.cancel(&2, ge));
        assert_eq!(cache.len(), 1);
    }

    #[test]
    fn commit_eviction_is_wrap_safe_at_u64_max() {
        let mut cache: SwrRasterCache<u32, u8> = SwrRasterCache::new(4, 150);
        cache.sequence = u64::MAX - 1;
        for (k, bytes) in [(1u32, 80usize), (2, 80), (3, 80)] {
            let req = cache.lookup_or_schedule(k, 1, 1.0, false);
            let SwrLookup::Empty {
                request_bucket,
                generation,
            } = req.lookup
            else {
                panic!("expected empty");
            };
            assert!(cache.commit(k, 1, request_bucket, generation, k as u8, bytes));
            assert!(cache.byte_size() <= 150);
        }
        assert_eq!(cache.byte_size(), 80);
        assert_eq!(cache.peek(&3, 1, 1.0), SwrLookup::Exact(&3));
    }
}
