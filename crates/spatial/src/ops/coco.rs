//! Reads the boxes of a COCO annotation file as the reference for [`super::metrics`].

use super::metrics::Truth;
use crate::invalid;
use cfa4_geom::Rect;
use cfa4_objtrack::is_valid_box;
use cfa4_spatial_model::{MAX_ITEMS, MAX_JSON_BYTES, SpatialError};
use serde::Deserialize;
use std::collections::BTreeMap;

#[derive(Clone, Debug, PartialEq)]
pub struct CocoTruth {
    /// Image id → file name.
    pub images: BTreeMap<u64, String>,
    /// Class id → name.
    pub classes: BTreeMap<u32, String>,
    pub boxes: Vec<Truth>,
    /// Annotations without a usable box; such entries occur in real files.
    pub skipped: usize,
}

#[derive(Deserialize)]
struct File {
    images: Vec<Image>,
    annotations: Vec<Annotation>,
    categories: Vec<Category>,
}

#[derive(Deserialize)]
struct Image {
    id: u64,
    file_name: String,
}

#[derive(Deserialize)]
struct Category {
    id: u32,
    name: String,
}

#[derive(Deserialize)]
struct Annotation {
    image_id: u64,
    category_id: u32,
    #[serde(default)]
    bbox: Option<[f64; 4]>,
    #[serde(default)]
    iscrowd: u8,
}

/// Reads images, categories and boxes; everything else in the file is ignored. File names are
/// returned as text and never opened.
pub fn read(json: &[u8]) -> Result<CocoTruth, SpatialError> {
    if json.len() > MAX_JSON_BYTES {
        return Err(SpatialError::TooLarge);
    }
    let file: File = serde_json::from_slice(json).map_err(|e| SpatialError::Malformed(e.to_string()))?;
    for (name, len) in [("images", file.images.len()), ("annotations", file.annotations.len()), ("categories", file.categories.len())] {
        if len > MAX_ITEMS {
            return Err(invalid(name, "too many entries"));
        }
    }
    let mut images = BTreeMap::new();
    for i in file.images {
        if images.insert(i.id, i.file_name).is_some() {
            return Err(invalid("images", "an id is used twice"));
        }
    }
    let mut classes = BTreeMap::new();
    for c in file.categories {
        if classes.insert(c.id, c.name).is_some() {
            return Err(invalid("categories", "an id is used twice"));
        }
    }

    let (mut boxes, mut skipped) = (Vec::with_capacity(file.annotations.len()), 0);
    for (i, a) in file.annotations.into_iter().enumerate() {
        if !images.contains_key(&a.image_id) || !classes.contains_key(&a.category_id) {
            return Err(invalid(format!("annotations[{i}]"), "names an image or a category that is not in the file"));
        }
        match a.bbox.map(|[x, y, w, h]| Rect::new(x, y, w, h)).filter(is_valid_box) {
            Some(rect) => boxes.push(Truth { image: a.image_id, class_id: a.category_id, rect, crowd: a.iscrowd != 0 }),
            None => skipped += 1,
        }
    }
    Ok(CocoTruth { images, classes, boxes, skipped })
}
