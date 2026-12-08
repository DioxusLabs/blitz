use std::collections::HashMap;
#[cfg(feature = "svg")]
use std::sync::Weak;

use linebender_resource_handle::WeakBlob;

use crate::node::{ImageData, RasterImageData};
#[cfg(feature = "svg")]
use crate::node::{SvgImageData, SvgIntrinsicDimensions};

/// Shares decoded images by URL without keeping them alive after their last user is gone.
#[derive(Default)]
pub(crate) struct ImageCache {
    entries: HashMap<Box<str>, WeakImage>,
    prune_at: usize,
}

impl ImageCache {
    pub(crate) fn get(&self, url: &str) -> Option<ImageData> {
        self.entries.get(url)?.upgrade()
    }

    pub(crate) fn insert(&mut self, url: &str, image: &ImageData) {
        let weak = match image {
            ImageData::Raster(image) => WeakImage::Raster {
                data: image.data.downgrade(),
                width: image.width,
                height: image.height,
            },
            #[cfg(feature = "svg")]
            ImageData::Svg(image) => WeakImage::Svg {
                tree: std::sync::Arc::downgrade(&image.tree),
                intrinsic_dimensions: image.intrinsic_dimensions,
            },
            ImageData::None => return,
        };

        if self.entries.len() >= self.prune_at {
            self.entries.retain(|_, image| image.upgrade().is_some());
            // Bound dead URL entries without scanning the cache on every load.
            self.prune_at = self.entries.len().saturating_mul(2).max(32);
        }
        self.entries.insert(url.into(), weak);
    }
}

enum WeakImage {
    Raster {
        data: WeakBlob<u8>,
        width: u32,
        height: u32,
    },
    #[cfg(feature = "svg")]
    Svg {
        tree: Weak<usvg::Tree>,
        intrinsic_dimensions: SvgIntrinsicDimensions,
    },
}

impl WeakImage {
    fn upgrade(&self) -> Option<ImageData> {
        Some(match self {
            Self::Raster {
                data,
                width,
                height,
            } => ImageData::Raster(RasterImageData {
                width: *width,
                height: *height,
                data: data.upgrade()?,
            }),
            #[cfg(feature = "svg")]
            Self::Svg {
                tree,
                intrinsic_dimensions,
            } => ImageData::Svg(SvgImageData {
                tree: tree.upgrade()?,
                intrinsic_dimensions: *intrinsic_dimensions,
            }),
        })
    }
}
