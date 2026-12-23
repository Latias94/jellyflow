//! Host-rendered content with a stable logical size across camera and DPI changes.
use crate::{FlowCanvas, backend::RenderImage};
use jellyflow::{GraphCommandTarget, SwrLookup, SwrRasterCache};
use std::{hash::Hash, sync::Arc};

/// One asynchronous render. Keep this ticket with the job and use its quantized
/// scale for rasterization. The key must include every content variant except scale.
#[derive(Debug, Clone)]
pub struct RasterRequest<K> {
    key: K,
    content_rev: u64,
    generation: u64,
    bucket: u32,
    scale: f32,
}
impl<K> RasterRequest<K> {
    pub fn key(&self) -> &K {
        &self.key
    }
    pub fn content_rev(&self) -> u64 {
        self.content_rev
    }
    pub fn scale(&self) -> f32 {
        self.scale
    }
}

/// Per-pane raster cache. Draw the returned image at the current logical bounds,
/// including while a replacement is being rendered. Notify the view on completion.
/// The default value type is GPUI's native image. Other host textures are supported.
pub struct CachedRasterSlot<K, V = RenderImage> {
    cache: SwrRasterCache<K, Arc<V>>,
    pending: rustc_hash::FxHashMap<K, u64>,
    limit: usize,
}
impl<K: Eq + Hash + Clone, V> CachedRasterSlot<K, V> {
    pub fn new(max_entries: usize, max_bytes: usize) -> Self {
        Self::with_quantization(max_entries, max_bytes, 64)
    }
    pub fn with_quantization(max_entries: usize, max_bytes: usize, buckets_per_unit: u32) -> Self {
        Self {
            cache: SwrRasterCache::with_quantization(max_entries, max_bytes, buckets_per_unit),
            pending: Default::default(),
            limit: max_entries,
        }
    }
    /// Schedule a render only for a missing settled bucket. Pass the window scale factor.
    pub fn for_canvas<S: GraphCommandTarget + 'static>(
        &mut self,
        key: K,
        content_rev: u64,
        canvas: &FlowCanvas<S>,
        scale_factor: f32,
        render: impl FnOnce(RasterRequest<K>),
    ) -> Option<Arc<V>> {
        self.request(
            key,
            content_rev,
            canvas.viewport().zoom,
            scale_factor,
            canvas.is_zooming() || canvas.is_camera_active(),
            render,
        )
    }
    /// Explicit camera state for renderers which already have a frame snapshot.
    pub fn request(
        &mut self,
        key: K,
        content_rev: u64,
        zoom: f32,
        scale_factor: f32,
        frozen: bool,
        render: impl FnOnce(RasterRequest<K>),
    ) -> Option<Arc<V>> {
        if zoom <= 0. || scale_factor <= 0. {
            return None;
        }
        // Ask for stale pixels even on the first settled frame, until the job finishes.
        let (cached, bucket, generation) =
            match self
                .cache
                .lookup(key.clone(), content_rev, zoom * scale_factor, true)
            {
                SwrLookup::Exact(image) => {
                    self.pending.remove(&key);
                    return Some(image.clone());
                }
                SwrLookup::StaleFallback {
                    cached,
                    request_bucket,
                    generation,
                    ..
                } => (Some(cached.clone()), request_bucket, generation),
                SwrLookup::Empty {
                    request_bucket,
                    generation,
                } => (None, request_bucket, generation),
            };
        if generation == 0 || frozen || self.pending.get(&key) == Some(&generation) {
            return cached;
        }
        if self.pending.len() >= self.limit && !self.pending.contains_key(&key) {
            // Entries can be evicted before their jobs complete.
            if let Some(oldest) = self
                .pending
                .iter()
                .min_by_key(|(_, g)| **g)
                .map(|(k, _)| k.clone())
            {
                self.pending.remove(&oldest);
            }
        }
        self.pending.insert(key.clone(), generation);
        render(RasterRequest {
            key,
            content_rev,
            generation,
            bucket,
            scale: self.cache.scale_for_bucket(bucket),
        });
        cached
    }
    /// Reject results superseded by a newer revision, bucket or eviction.
    pub fn complete(&mut self, request: RasterRequest<K>, image: Arc<V>, bytes: usize) -> bool {
        if self.pending.get(&request.key) == Some(&request.generation) {
            self.pending.remove(&request.key);
        }
        self.cache.commit(
            request.key,
            request.content_rev,
            request.bucket,
            request.generation,
            image,
            bytes,
        )
    }
    /// Allow a failed job to be retried without discarding the previous image.
    pub fn cancel(&mut self, request: RasterRequest<K>) {
        if self.pending.get(&request.key) == Some(&request.generation) {
            self.pending.remove(&request.key);
        }
    }
    pub fn invalidate(&mut self, key: &K) -> bool {
        self.pending.remove(key);
        self.cache.invalidate(key)
    }
    pub fn clear(&mut self) {
        self.pending.clear();
        self.cache.clear();
    }
    pub fn byte_size(&self) -> usize {
        self.cache.byte_size()
    }
    pub fn len(&self) -> usize {
        self.cache.len()
    }
    pub fn is_empty(&self) -> bool {
        self.cache.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    type Cache = CachedRasterSlot<u8, u8>;
    fn miss(cache: &mut Cache, key: u8, rev: u64, zoom: f32) -> RasterRequest<u8> {
        let mut ticket = None;
        cache.request(key, rev, zoom, 2., false, |t| ticket = Some(t));
        ticket.unwrap()
    }
    #[test]
    fn zoom_freezes_and_settle_schedules_one_replacement() {
        let mut cache = Cache::with_quantization(2, 16, 4);
        assert!(cache.request(1, 1, 1., 2., true, |_| panic!()).is_none());
        let t = miss(&mut cache, 1, 1, 1.01);
        assert_eq!(t.scale(), 2.);
        let image = Arc::new(1);
        assert!(cache.complete(t, image.clone(), 5));
        for zoom in [1.02, 1.3, 1.45] {
            let shown = cache.request(1, 1, zoom, 2., true, |_| panic!()).unwrap();
            assert!(Arc::ptr_eq(&image, &shown));
        }
        let t = miss(&mut cache, 1, 1, 1.45);
        assert_eq!(t.scale(), 3.);
        assert_eq!(
            cache.request(1, 1, 1.45, 2., false, |_| panic!()),
            Some(image)
        );
        assert!(cache.complete(t, Arc::new(2), 6));
        assert_eq!(
            cache.request(1, 1, 1.5, 2., false, |_| panic!()),
            Some(Arc::new(2))
        );
    }
    #[test]
    fn stale_bucket_and_revision_cannot_replace_current_job() {
        let mut cache = Cache::new(2, 16);
        let a = miss(&mut cache, 1, 1, 1.);
        let b = miss(&mut cache, 1, 1, 2.);
        let c = miss(&mut cache, 1, 2, 2.);
        for stale in [a, b] {
            assert!(!cache.complete(stale, Arc::new(1), 5));
        }
        assert!(cache.complete(c, Arc::new(2), 5));
    }
    #[test]
    fn lru_respects_both_limits() {
        for (entries, bytes) in [(2, 100), (5, 10)] {
            let mut cache = Cache::new(entries, bytes);
            for key in [1, 2] {
                let t = miss(&mut cache, key, 1, 1.);
                assert!(cache.complete(t, Arc::new(key), 5));
            }
            cache.request(1, 1, 1., 2., false, |_| panic!());
            let t = miss(&mut cache, 3, 1, 1.);
            assert!(cache.complete(t, Arc::new(3), 5));
            assert_eq!((cache.len(), cache.byte_size()), (2, 10));
            assert!(!cache.invalidate(&2));
            assert!(cache.invalidate(&1));
        }
    }
    #[test]
    fn cancel_allows_retry_while_keeping_stale_fallback_and_eviction_rejects_late_jobs() {
        let mut cache = Cache::with_quantization(2, 16, 4);
        let initial = miss(&mut cache, 1, 1, 1.);
        let v1 = Arc::new(10);
        assert!(cache.complete(initial, v1.clone(), 4));

        // Failed job at a new zoom cancels cleanly and keeps the previous image as fallback.
        let failed = miss(&mut cache, 1, 1, 2.);
        cache.cancel(failed);
        let mut retried = None;
        let fallback = cache.request(1, 1, 2., 2., false, |t| retried = Some(t));
        assert!(Arc::ptr_eq(&v1, &fallback.unwrap()));
        let retried = retried.expect("canceled job must reschedule on next settled request");
        assert!(cache.complete(retried, Arc::new(20), 4));

        // Evicting a pending slot rejects its late completion (capacity is 2: key 1 is cached,
        // key 2 is pending, then key 3 evicts 1 and key 4 evicts pending key 2).
        let pending_a = miss(&mut cache, 2, 1, 1.);
        let _pending_b = miss(&mut cache, 3, 1, 1.);
        let pending_c = miss(&mut cache, 4, 1, 1.);
        assert!(!cache.complete(pending_a, Arc::new(30), 4));
        assert!(cache.complete(pending_c, Arc::new(40), 4));
        cache.clear();
        assert!(cache.is_empty() && cache.byte_size() == 0);
    }
}
