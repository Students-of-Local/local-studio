use std::io::Cursor;

use base64::alphabet::STANDARD;
use base64::engine::{DecodePaddingMode, GeneralPurpose, GeneralPurposeConfig};
use base64::Engine as _;
use image::{ImageFormat, ImageReader};

use crate::model::ImageThumbnail;

const THUMBNAIL_EDGE: u32 = 512;
const BASE64: GeneralPurpose = GeneralPurpose::new(
    &STANDARD,
    GeneralPurposeConfig::new()
        .with_decode_allow_trailing_bits(true)
        .with_decode_padding_mode(DecodePaddingMode::Indifferent),
);

pub(crate) fn thumbnail(mime_type: &str, encoded: &str) -> Option<ImageThumbnail> {
    let bytes = decode_base64(encoded)?;
    let reader = ImageReader::new(Cursor::new(&bytes)).with_guessed_format().ok()?;
    let format = reader.format();
    let image = reader.decode().ok()?;
    let (width, height) = (image.width(), image.height());
    if width <= THUMBNAIL_EDGE && height <= THUMBNAIL_EDGE {
        return Some(ImageThumbnail { mime_type: mime_type.to_string(), data: bytes, width, height });
    }
    let small = image.thumbnail(THUMBNAIL_EDGE, THUMBNAIL_EDGE);
    let (small, out_format, out_mime) = if format == Some(ImageFormat::Jpeg) {
        (image::DynamicImage::ImageRgb8(small.to_rgb8()), ImageFormat::Jpeg, "image/jpeg")
    } else {
        (small, ImageFormat::Png, "image/png")
    };
    let mut data = Vec::new();
    small.write_to(&mut Cursor::new(&mut data), out_format).ok()?;
    Some(ImageThumbnail { mime_type: out_mime.to_string(), data, width: small.width(), height: small.height() })
}

pub(crate) fn decode_base64(encoded: &str) -> Option<Vec<u8>> {
    BASE64
        .decode(encoded)
        .or_else(|_| BASE64.decode(encoded.split_ascii_whitespace().flat_map(str::bytes).collect::<Vec<u8>>()))
        .ok()
}
