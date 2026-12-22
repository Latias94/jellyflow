// Recover contiguous, independently indexed runs without relying on paint-item
// boundaries. Each run must contain complete triangles in original draw order.
pub(crate) fn mesh_runs(mesh: &egui::Mesh) -> Vec<egui::Mesh> {
    assert!(mesh.is_valid());
    let mut ends: Vec<_> = (0..mesh.vertices.len()).collect();
    for tri in mesh.indices.as_chunks::<3>().0 {
        let min = *tri.iter().min().unwrap() as usize;
        ends[min] = ends[min].max(*tri.iter().max().unwrap() as usize);
    }
    let mut runs = Vec::new();
    let (mut start, mut end) = (0, 0);
    let mut indices = mesh.indices.iter().copied().peekable();
    for (i, last) in ends.into_iter().enumerate() {
        end = end.max(last);
        if i == end {
            let mut part = egui::Mesh::default();
            part.vertices.extend_from_slice(&mesh.vertices[start..=i]);
            while indices.peek().is_some_and(|&idx| idx as usize <= i) {
                part.indices.push(indices.next().unwrap() - start as u32);
            }
            assert!(part.is_valid() && !part.indices.is_empty());
            runs.push(part);
            start = i + 1;
        }
    }
    assert_eq!(indices.next(), None);
    runs
}
