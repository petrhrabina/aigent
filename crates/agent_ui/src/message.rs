//! What the user sends: a text and images.

use std::{io::Cursor, path::Path, rc::Rc};

use base64::{Engine, engine::general_purpose::STANDARD};
use bridge::session::{ContentBlock, MediaContent};
use image::{DynamicImage, ImageFormat, imageops::FilterType};

use crate::mention;

/// The most bytes of an image: the service takes 5 MB of its Base64.
const MAX_BYTES: usize = 3_750_000;
/// The most bytes of a file that is read as an image.
const MAX_SOURCE: usize = 50_000_000;
/// The longest side the service takes.
const MAX_SIDE: u32 = 8000;
/// The longest side of an image that is made smaller. The model sees less than that anyway.
const SMALLER_SIDE: u32 = 2048;
/// The most images of a message.
pub(crate) const MAX_IMAGES: usize = 20;

/// An image that can be sent.
#[derive(Clone)]
pub struct PromptImage {
    /// Such as `image/png`.
    pub(crate) mime: String,
    /// The encoded file.
    pub(crate) bytes: Rc<[u8]>,
}

impl std::fmt::Debug for PromptImage {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "PromptImage({}, {} bytes)", self.mime, self.bytes.len())
    }
}

impl PartialEq for PromptImage {
    fn eq(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.bytes, &other.bytes)
    }
}

impl PromptImage {
    /// The image [`prepare_image`] made.
    pub fn new(prepared: PreparedImage) -> Self {
        Self {
            mime: prepared.mime.to_string(),
            bytes: prepared.bytes.into(),
        }
    }

    /// An image of a message in the history.
    pub(crate) fn received(media: &MediaContent) -> Option<Self> {
        let bytes = STANDARD.decode(&media.data);
        let bytes = bytes.inspect_err(|err| {
            tracing::warn!("agent_ui: an image of a message cannot be read: {err}");
        });
        Some(Self {
            mime: media.mime_type.clone(),
            bytes: bytes.ok()?.into(),
        })
    }

    /// Its width and height; of a broken one those of a point.
    pub(crate) fn size(&self) -> (f32, f32) {
        let reader = image::io::Reader::new(Cursor::new(&self.bytes));
        let size = reader
            .with_guessed_format()
            .ok()
            .and_then(|reader| reader.into_dimensions().ok());
        let (width, height) = size.unwrap_or((1, 1));
        (width.max(1) as f32, height.max(1) as f32)
    }

    fn block(&self) -> ContentBlock {
        ContentBlock::Image(MediaContent {
            data: STANDARD.encode(&self.bytes),
            mime_type: self.mime.clone(),
            ..MediaContent::default()
        })
    }
}

/// An image the service takes. It can be made on any thread.
#[derive(Debug, Clone, PartialEq)]
pub struct PreparedImage {
    mime: &'static str,
    bytes: Vec<u8>,
}

/// Makes the image file `bytes` one the service takes: another format than PNG, JPEG, GIF or WebP
/// is converted and an image that is too large is made smaller. The error is for the user.
pub fn prepare_image(bytes: Vec<u8>) -> Result<PreparedImage, String> {
    if bytes.len() > MAX_SOURCE {
        return Err("The image is larger than 50 MB".to_string());
    }
    let unreadable = |err| format!("The image cannot be read: {err}");
    let format = image::guess_format(&bytes).map_err(unreadable)?;
    let mime = match format {
        ImageFormat::Png => Some("image/png"),
        ImageFormat::Jpeg => Some("image/jpeg"),
        ImageFormat::Gif => Some("image/gif"),
        ImageFormat::WebP => Some("image/webp"),
        _ => None,
    };
    if let Some(mime) = mime
        && bytes.len() <= MAX_BYTES
    {
        let reader = image::io::Reader::with_format(Cursor::new(&bytes), format);
        let (width, height) = reader.into_dimensions().map_err(unreadable)?;
        if width <= MAX_SIDE && height <= MAX_SIDE {
            return Ok(PreparedImage { mime, bytes });
        }
    }
    let image =
        image::load_from_memory_with_format(&bytes, format).map_err(unreadable)?;
    encode_image(image)
}

/// The pixels of an image from the clipboard, four bytes for each, as [`prepare_image`] makes a
/// file.
pub fn prepare_pixels(
    width: usize,
    height: usize,
    pixels: Vec<u8>,
) -> Result<PreparedImage, String> {
    let size = u32::try_from(width).ok().zip(u32::try_from(height).ok());
    let image = size.and_then(|(width, height)| {
        image::RgbaImage::from_raw(width, height, pixels)
    });
    let image = image.ok_or("The image in the clipboard cannot be read")?;
    encode_image(DynamicImage::ImageRgba8(image))
}

fn encode_image(image: DynamicImage) -> Result<PreparedImage, String> {
    let is_large = image.width().max(image.height()) > SMALLER_SIDE;
    let image = if is_large {
        image.resize(SMALLER_SIDE, SMALLER_SIDE, FilterType::Triangle)
    } else {
        image
    };
    let encode = |image: &DynamicImage, format| {
        let mut bytes = Vec::new();
        let written = image.write_to(&mut Cursor::new(&mut bytes), format);
        written.map_err(|err| format!("The image cannot be converted: {err}"))?;
        Ok::<_, String>(bytes)
    };
    let bytes = encode(&image, ImageFormat::Png)?;
    if bytes.len() <= MAX_BYTES {
        let mime = "image/png";
        return Ok(PreparedImage { mime, bytes });
    }
    // A photo. JPEG has no transparency.
    let opaque = DynamicImage::ImageRgb8(image.to_rgb8());
    let bytes = encode(&opaque, ImageFormat::Jpeg)?;
    if bytes.len() > MAX_BYTES {
        return Err("The image is too large".to_string());
    }
    let mime = "image/jpeg";
    Ok(PreparedImage { mime, bytes })
}

/// A message of the user before it is sent.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct Message {
    /// As it was written.
    pub(crate) text: String,
    pub(crate) images: Vec<PromptImage>,
}

impl Message {
    pub(crate) fn is_empty(&self) -> bool {
        self.text.trim().is_empty() && self.images.is_empty()
    }

    /// What is sent to an agent that works in `cwd`.
    pub(crate) fn blocks(&self, cwd: &Path) -> Vec<ContentBlock> {
        let images = self.images.iter().map(PromptImage::block);
        let text = mention::blocks(self.text.trim(), cwd, Path::exists);
        images.chain(text).collect()
    }
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use image::{DynamicImage, ImageFormat, RgbaImage};

    use super::{prepare_image, prepare_pixels};

    fn encoded(width: u32, height: u32, format: ImageFormat) -> Vec<u8> {
        let image = DynamicImage::ImageRgba8(RgbaImage::new(width, height));
        let image = DynamicImage::ImageRgb8(image.to_rgb8());
        let mut bytes = Vec::new();
        image
            .write_to(&mut Cursor::new(&mut bytes), format)
            .unwrap();
        bytes
    }

    #[test]
    fn an_image_the_service_takes_stays_as_it_is() {
        for (format, mime) in [
            (ImageFormat::Png, "image/png"),
            (ImageFormat::Jpeg, "image/jpeg"),
        ] {
            let bytes = encoded(4, 3, format);
            let image = prepare_image(bytes.clone()).unwrap();
            assert_eq!((image.mime, image.bytes), (mime, bytes));
        }
    }

    #[test]
    fn a_large_image_is_made_smaller() {
        let image = prepare_image(encoded(9000, 90, ImageFormat::Png)).unwrap();
        let image = image::load_from_memory(&image.bytes).unwrap();
        assert_eq!((image.width(), image.height()), (2048, 20));
    }

    #[test]
    fn pixels_become_a_file_and_other_things_are_refused() {
        let image = prepare_pixels(2, 1, vec![0; 8]).unwrap();
        assert_eq!(image.mime, "image/png");
        assert!(prepare_pixels(2, 1, vec![0; 7]).is_err());
        assert!(prepare_image(b"no image".to_vec()).is_err());
        let mut broken = encoded(4, 3, ImageFormat::Png);
        broken.truncate(12);
        assert!(prepare_image(broken).is_err());
    }
}
