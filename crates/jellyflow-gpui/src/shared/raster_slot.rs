//! Host-rendered content with a stable logical size across camera and DPI changes.

use crate::{FlowCanvas, backend::RenderImage};
use jellyflow::{GraphCommandTarget, RasterRequest, RasterSlot};
use std::{hash::Hash, sync::Arc};

/// Per-pane raster cache backed directly by [`jellyflow::RasterSlot`]. Draw the returned image
/// at the current logical bounds, including while a replacement is being rendered. Notify the
/// view on completion. The default value type is GPUI's native [`RenderImage`].
#[derive(Debug)]
pub struct CachedRasterSlot<K, V = RenderImage> {
    slot: RasterSlot<K, Arc<V>>,
}

impl<K: Eq + Hash + Clone, V> CachedRasterSlot<K, V> {
    #[must_use]
    pub fn new(max_entries: usize, max_bytes: usize) -> Self {
        Self {
            slot: RasterSlot::new(max_entries, max_bytes),
        }
    }

    #[must_use]
    pub fn with_quantization(max_entries: usize, max_bytes: usize, buckets_per_unit: u32) -> Self {
        Self {
            slot: RasterSlot::with_quantization(max_entries, max_bytes, buckets_per_unit),
        }
    }

    /// Read-only lookup at `zoom * scale_factor`. Never evicts warm entries or mutates in-flight state.
    #[must_use]
    pub fn peek(&self, key: &K, content_rev: u64, zoom: f32, scale_factor: f32) -> Option<Arc<V>> {
        self.slot
            .peek(key, content_rev, zoom, scale_factor)
            .cloned()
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
        self.slot
            .request(key, content_rev, zoom, scale_factor, frozen, render)
            .cloned()
    }

    /// Reject results superseded by a newer revision, bucket, cancellation, or eviction.
    pub fn complete(&mut self, request: RasterRequest<K>, image: Arc<V>, bytes: usize) -> bool {
        self.slot.complete(request, image, bytes)
    }

    /// Allow a failed job to be retried without discarding the previous image.
    /// Invalidates the canceled generation so late completions cannot clobber subsequent retries.
    pub fn cancel(&mut self, request: RasterRequest<K>) -> bool {
        self.slot.cancel(request)
    }

    #[must_use]
    pub fn in_flight(&self, key: &K) -> Option<(u32, u64)> {
        self.slot.in_flight(key)
    }

    pub fn invalidate(&mut self, key: &K) -> bool {
        self.slot.invalidate(key)
    }

    pub fn invalidate_where(&mut self, matches: impl FnMut(&K) -> bool) {
        self.slot.invalidate_where(matches);
    }

    pub fn invalidate_prefix(&mut self, prefix: &str)
    where
        K: AsRef<str>,
    {
        self.slot.invalidate_prefix(prefix);
    }

    pub fn clear(&mut self) {
        self.slot.clear();
    }

    #[must_use]
    pub fn byte_size(&self) -> usize {
        self.slot.byte_size()
    }

    #[must_use]
    pub fn len(&self) -> usize {
        self.slot.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.slot.is_empty()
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
    fn frozen_peek_never_evicts_warm_entries() {
        let mut cache = Cache::with_quantization(2, 16, 4);
        for key in [1u8, 2u8] {
            let t = miss(&mut cache, key, 1, 1.0);
            assert!(cache.complete(t, Arc::new(key * 10), 4));
        }
        assert_eq!((cache.len(), cache.byte_size()), (2, 8));

        // Requesting uncached keys while frozen uses read-only peek and must never evict warm entries.
        for missing in [3u8, 4u8, 5u8] {
            assert!(
                cache
                    .request(missing, 1, 1.0, 2.0, true, |_| panic!("frozen"))
                    .is_none()
            );
            assert!(cache.peek(&missing, 1, 1.0, 2.0).is_none());
        }
        assert_eq!((cache.len(), cache.byte_size()), (2, 8));
        assert_eq!(cache.peek(&1, 1, 1.0, 2.0), Some(Arc::new(10)));
        assert_eq!(cache.peek(&2, 1, 1.0, 2.0), Some(Arc::new(20)));
        assert_eq!(cache.in_flight(&1), None);
        assert_eq!(cache.in_flight(&2), None);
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
    fn cancel_allows_retry_and_rejects_late_stale_commits_without_clobbering() {
        let mut cache = Cache::with_quantization(2, 16, 4);
        let initial = miss(&mut cache, 1, 1, 1.);
        let v1 = Arc::new(10);
        assert!(cache.complete(initial, v1.clone(), 4));

        // Failed job at a new zoom cancels cleanly, keeps stale fallback, and rejects late commits.
        let failed = miss(&mut cache, 1, 1, 2.);
        let late_copy = failed.clone();
        assert!(cache.cancel(failed));
        let mut retried = None;
        let fallback = cache.request(1, 1, 2., 2., false, |t| retried = Some(t));
        assert!(Arc::ptr_eq(&v1, &fallback.unwrap()));
        let retried = retried.expect("canceled job must reschedule on next settled request");
        assert_ne!(late_copy.generation(), retried.generation());
        assert!(
            !cache.complete(late_copy, Arc::new(99), 4),
            "late canceled job must never clobber the retried in-flight slot"
        );
        assert!(cache.complete(retried, Arc::new(20), 4));
        assert_eq!(cache.peek(&1, 1, 2., 2.), Some(Arc::new(20)));

        // Evicting a pending slot rejects its late completion.
        let pending_a = miss(&mut cache, 2, 1, 1.);
        let _pending_b = miss(&mut cache, 3, 1, 1.);
        let pending_c = miss(&mut cache, 4, 1, 1.);
        assert!(!cache.complete(pending_a, Arc::new(30), 4));
        assert!(cache.complete(pending_c, Arc::new(40), 4));
        cache.clear();
        assert!(cache.is_empty() && cache.byte_size() == 0);
    }
}
