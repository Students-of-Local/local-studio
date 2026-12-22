use std::io::Cursor;

use image::{ImageFormat, ImageReader};

use crate::model::ImageThumbnail;

const THUMBNAIL_EDGE: u32 = 512;
const BASE64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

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
    let mut out = Vec::with_capacity(encoded.len() / 4 * 3);
    let mut buffer = 0u32;
    let mut bits = 0u32;
    for byte in encoded.bytes() {
        let value = match byte {
            b'=' => break,
            b' ' | b'\n' | b'\r' | b'\t' => continue,
            _ => (0u32..).zip(BASE64).find(|&(_, &candidate)| candidate == byte).map(|(value, _)| value)?,
        };
        buffer = (buffer << 6) | value;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            let [low, ..] = (buffer >> bits).to_le_bytes();
            out.push(low);
        }
    }
    Some(out)
}

pub(crate) fn encode_base64(data: &[u8]) -> String {
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for chunk in data.chunks(3) {
        let byte = |at: usize| u32::from(chunk.get(at).copied().unwrap_or(0));
        let triple = (byte(0) << 16) | (byte(1) << 8) | byte(2);
        for position in 0..4 {
            let index = usize::try_from((triple >> (18 - 6 * position)) & 0x3f).unwrap_or(0);
            out.push(BASE64.get(index).filter(|_| position <= chunk.len()).map_or('=', |symbol| char::from(*symbol)));
        }
    }
    out
}
