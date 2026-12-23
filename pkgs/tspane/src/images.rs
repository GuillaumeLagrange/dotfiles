//! The images a Markdown node names: files of this machine, decoded once.

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::Rc;

use stencil_image::Limits;
use stencil_markdown_view::{OnImage, Picture};
use stencil_math::Size;
use stencil_ui::{Document, gfx};

/// Answers with the file a source names, drawn at its size in pixels.
pub fn resolver() -> OnImage {
    let known: RefCell<HashMap<PathBuf, Picture>> = RefCell::default();
    Rc::new(move |doc: &mut Document, src: &str| {
        let path = PathBuf::from(src.strip_prefix("file://").unwrap_or(src));
        let picture = known
            .borrow_mut()
            .entry(path)
            .or_insert_with_key(|path| {
                let bytes = std::fs::read(path).ok();
                bytes
                    .and_then(|bytes| Limits::NONE.decode_premul(&bytes))
                    .map_or(Picture::Missing, |bitmap| {
                        let (width, height) = (bitmap.width, bitmap.height);
                        let data = gfx::ImageData {
                            width,
                            height,
                            format: gfx::ImageFormat::Rgba8Premul,
                            bytes: bytemuck::cast_vec(bitmap.pixels),
                        };
                        let body = doc.body();
                        Picture::Ready {
                            key: doc.add_mipmapped_image_for(body, data),
                            size: Size::new(width as f32, height as f32),
                        }
                    })
            })
            .clone();
        picture.into()
    })
}
