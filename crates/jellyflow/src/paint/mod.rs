//! Geometry in pane-local logical pixels. Adapters supply color, clipping and window offsets.
pub mod gradient_bands;
pub mod lasso;
pub mod ribbon_mesh;
pub mod style;
pub mod vignette;

pub use crate::swr_cache::{SwrLookup, SwrRasterCache};
pub use crate::{BackgroundPattern, BackgroundVignette, place_overlay_avoiding_panel};
pub use gradient_bands::{GradientBand, GradientBandBuilder};
pub use lasso::{MAX_SCANLINES, walk_even_odd_scanlines};
pub use ribbon_mesh::{RibbonMeshBuilder, RibbonMeshOptions, RibbonVertex};
pub use style::CanvasChromeStyle;
pub use vignette::{VignetteTrapezoid, build_vignette_trapezoids};
