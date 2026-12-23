//! How a run's images reach the model: each labelled with the path its caller
//! named it by ([`image_label`]), and each over its harness's measured unscaled
//! limit ([`ImageCapacity`], declared in that harness's `images` translation)
//! cut into full-resolution parts that a harness never resamples.
//!
//! Pure: the bytes are read at the `io` boundary and handed in. Decoding,
//! cropping and PNG encoding work on those bytes in memory alone.

use std::io::Cursor;

use serde_json::Value;

use super::{translation, Knob, Setting, CODEX};
use crate::domain::harness::HarnessIdentity;

/// How far each part overlaps its neighbour, in pixels, so text crossing a
/// seam is whole in at least one part. Beside the limits it serves: the cut
/// spike-judge-image-delivery's long-set trial read in full.
pub const IMAGE_PART_OVERLAP: u32 = 256;

/// The largest image a harness takes without resampling it, and how many
/// images one turn may carry: measured, and declared once in the harness's
/// `images` translation ([`super::Translation::image_capacity`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ImageCapacity {
    /// The widest image delivered unscaled, in pixels.
    pub max_width: u32,
    /// The tallest image delivered unscaled, in pixels.
    pub max_height: u32,
    /// The most pixels (width × height) an image delivered unscaled holds.
    pub max_area: u64,
    /// How many images one turn may carry.
    pub per_turn: ImageCount,
}

/// What bounds how many images one turn carries.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImageCount {
    /// At most this many images, whatever their pixels.
    Images(usize),
    /// A message's content array, capped at `max_items`, holds
    /// `items_per_image` items per image and `fixed_items` beside them (the
    /// prompt).
    ContentItems {
        max_items: usize,
        items_per_image: usize,
        fixed_items: usize,
    },
}

impl ImageCount {
    /// The most images one turn carries on the input oneharness drives, where
    /// every label rides the prompt.
    #[must_use]
    pub fn cap(self) -> usize {
        self.cap_with(0)
    }

    /// The most images one turn carries on an input that adds one label item
    /// before each image (codex app-server `turn/start`): what the content
    /// array leaves once each image takes one item more.
    #[must_use]
    pub fn cap_with_label_items(self) -> usize {
        self.cap_with(1)
    }

    fn cap_with(self, extra_per_image: usize) -> usize {
        match self {
            ImageCount::Images(most) => most,
            ImageCount::ContentItems {
                max_items,
                items_per_image,
                fixed_items,
            } => max_items
                .saturating_sub(fixed_items)
                .checked_div(items_per_image + extra_per_image)
                // An image that takes no item is never what bounds the turn.
                .unwrap_or(usize::MAX),
        }
    }
}

/// Harness `id`'s measured image capacity, or `None` when it has no measured
/// limit (its images are sent uncut and uncounted) or no image input.
#[must_use]
pub fn image_capacity(id: &str) -> Option<ImageCapacity> {
    translation(id, Setting::Images).image_capacity
}

/// One harness refused a run's images because, counted after cutting, they
/// are more than it carries in one turn.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImageCountRefusal {
    /// The registry harness that refused them.
    pub harness: HarnessIdentity,
    /// How many images the run's images make for it, once cut.
    pub count: usize,
    /// How many it carries in one turn ([`ImageCount::cap`]).
    pub cap: usize,
}

impl std::fmt::Display for ImageCountRefusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "`{}` carries at most {} images in one turn, and this run's images make {} once cut",
            self.harness.as_str(),
            self.cap,
            self.count
        )
    }
}

/// Whether harness `id` refuses `images` for their count: `None` when it
/// carries them all in one turn, has no measured count, or takes no images.
#[must_use]
pub fn image_count_refusal(id: &str, images: &[ImageInput]) -> Option<ImageCountRefusal> {
    if images.is_empty() || !super::supports(id, Setting::Images) {
        return None;
    }
    let capacity = image_capacity(id)?;
    let count = images
        .iter()
        .map(|image| image.part_count(Some(&capacity)))
        .fold(0, usize::saturating_add);
    let cap = capacity.per_turn.cap();
    let harness = id.parse::<HarnessIdentity>().ok()?;
    (count > cap).then_some(ImageCountRefusal {
        harness,
        count,
        cap,
    })
}

/// A rectangle of an image's pixels: columns `x0..x1` and rows `y0..y1`, each
/// end exclusive.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ImageRegion {
    pub x0: u32,
    pub x1: u32,
    pub y0: u32,
    pub y1: u32,
}

impl ImageRegion {
    #[must_use]
    pub fn width(&self) -> u32 {
        self.x1 - self.x0
    }

    #[must_use]
    pub fn height(&self) -> u32 {
        self.y1 - self.y0
    }
}

/// Where one part sits in the image it was cut from, as its label states it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PartPosition {
    /// This part's place in reading order, counting from 1.
    pub index: usize,
    /// How many parts the image was cut into.
    pub count: usize,
    /// The pixels of the original this part shows.
    pub region: ImageRegion,
    /// The original's width, in pixels.
    pub width: u32,
    /// The original's height, in pixels.
    pub height: u32,
}

/// The label a delivered image carries: `Image: <path>` for a whole image, and
/// for a part `Image: <path> (part <i> of <n>: x <x0>-<x1>, y <y0>-<y1> of
/// <W>x<H> px)`. `path` is the path exactly as the caller named it. The one
/// source of this text: every delivery and every test reads it from here.
#[must_use]
pub fn image_label(path: &str, part: Option<&PartPosition>) -> String {
    match part {
        None => format!("Image: {path}"),
        Some(p) => format!(
            "Image: {path} (part {} of {}: x {}-{}, y {}-{} of {}x{} px)",
            p.index, p.count, p.region.x0, p.region.x1, p.region.y0, p.region.y1, p.width, p.height
        ),
    }
}

/// Spans covering `0..len`, each at most `max` long and overlapping its
/// neighbour by exactly `overlap`, as evenly sized as that allows (the last may
/// be shorter). One span when `len` fits. Held as arithmetic, never as a list,
/// so an image file whose header declares an enormous size costs nothing to
/// count.
#[derive(Debug, Clone, Copy)]
struct Spans {
    len: u32,
    count: u32,
    size: u32,
    step: u32,
}

impl Spans {
    fn new(len: u32, max: u32, overlap: u32) -> Spans {
        // One no longer than the overlap has nothing to cut at: only a limit
        // under the overlap, which no declared capacity has, would ask for it.
        if len <= max.max(overlap) {
            return Spans {
                len,
                count: 1,
                size: len,
                step: len,
            };
        }
        let (wide, max, overlap) = (u64::from(len), u64::from(max), u64::from(overlap));
        // A limit no wider than the overlap could never advance; one pixel past
        // it always does. No declared capacity comes near it
        // (`every_declared_capacity_cuts_into_parts_within_it_that_cover_the_image`).
        let max = max.max(overlap + 1);
        let count = (wide - overlap).div_ceil(max - overlap);
        let even = (wide + (count - 1) * overlap).div_ceil(count);
        // Rounding up once per span can carry a very long run past the end
        // before its last span; spans of `max` never do, by the choice of
        // `count`.
        let size = if (count - 1) * (even - overlap) < wide - overlap {
            even
        } else {
            max
        };
        // Each is at most `len`, which came from a u32.
        Spans {
            len,
            count: count as u32,
            size: size as u32,
            step: (size - overlap) as u32,
        }
    }

    fn iter(self) -> impl Iterator<Item = (u32, u32)> {
        (0..self.count).map(move |i| {
            let start = i * self.step;
            let end = if i + 1 == self.count {
                self.len
            } else {
                start + self.size
            };
            (start, end)
        })
    }
}

/// The columns and rows a `width`×`height` image is cut into under `capacity`:
/// the one cutting rule, which [`image_regions`] lists and
/// [`ImageInput::part_count`] counts.
fn image_grid(width: u32, height: u32, capacity: Option<&ImageCapacity>) -> (Spans, Spans) {
    let whole = |len| Spans::new(len, len, IMAGE_PART_OVERLAP);
    let Some(cap) = capacity.filter(|_| width > 0 && height > 0) else {
        return (whole(width), whole(height));
    };
    if width <= cap.max_width
        && height <= cap.max_height
        && u64::from(width) * u64::from(height) <= cap.max_area
    {
        return (whole(width), whole(height));
    }
    let columns = Spans::new(width, cap.max_width, IMAGE_PART_OVERLAP);
    // The first column is the widest, so its height bound holds every column
    // within the area.
    let tallest = u32::try_from(cap.max_area / u64::from(columns.size)).unwrap_or(u32::MAX);
    let rows = Spans::new(height, cap.max_height.min(tallest), IMAGE_PART_OVERLAP);
    (columns, rows)
}

/// The regions a `width`×`height` image is delivered as under `capacity`, in
/// reading order (left to right, then top to bottom): the whole image when it
/// is within every limit, or when there is no measured limit; else parts each
/// within every limit, overlapping each neighbour by [`IMAGE_PART_OVERLAP`],
/// together covering every pixel.
#[must_use]
pub fn image_regions(
    width: u32,
    height: u32,
    capacity: Option<&ImageCapacity>,
) -> Vec<ImageRegion> {
    let (columns, rows) = image_grid(width, height, capacity);
    rows.iter()
        .flat_map(|(y0, y1)| {
            columns
                .iter()
                .map(move |(x0, x1)| ImageRegion { x0, x1, y0, y1 })
        })
        .collect()
}

/// The image formats a run may attach, recognized by their leading bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImageFormat {
    Png,
    Jpeg,
    Gif,
    Webp,
}

impl ImageFormat {
    /// The format `bytes` begin as, or `None` for anything else.
    #[must_use]
    pub fn sniff(bytes: &[u8]) -> Option<ImageFormat> {
        if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
            Some(ImageFormat::Png)
        } else if bytes.starts_with(&[0xff, 0xd8, 0xff]) {
            Some(ImageFormat::Jpeg)
        } else if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
            Some(ImageFormat::Gif)
        } else if bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
            Some(ImageFormat::Webp)
        } else {
            None
        }
    }

    #[must_use]
    pub fn media_type(self) -> &'static str {
        match self {
            ImageFormat::Png => "image/png",
            ImageFormat::Jpeg => "image/jpeg",
            ImageFormat::Gif => "image/gif",
            ImageFormat::Webp => "image/webp",
        }
    }

    fn codec(self) -> image::ImageFormat {
        match self {
            ImageFormat::Png => image::ImageFormat::Png,
            ImageFormat::Jpeg => image::ImageFormat::Jpeg,
            ImageFormat::Gif => image::ImageFormat::Gif,
            ImageFormat::Webp => image::ImageFormat::WebP,
        }
    }
}

/// An image file's checked content: built only from the bytes it was read
/// as, so its format, size and bytes always agree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImageInput {
    named: String,
    path: String,
    format: ImageFormat,
    bytes: Vec<u8>,
    width: u32,
    height: u32,
}

impl ImageInput {
    /// The image the caller `named`, read from `path`, whose content is
    /// `bytes`; `None` when those bytes are not a PNG, JPEG, GIF or WebP image
    /// whose size can be read. Both are strings, not `Path`s, so a path a
    /// harness could not be handed unchanged (one that is not UTF-8) is
    /// refused where it is read rather than rewritten here.
    #[must_use]
    pub fn from_bytes(named: &str, path: &str, bytes: &[u8]) -> Option<ImageInput> {
        let format = ImageFormat::sniff(bytes)?;
        let (width, height) = image::ImageReader::with_format(Cursor::new(bytes), format.codec())
            .into_dimensions()
            .ok()?;
        Some(ImageInput {
            named: named.to_string(),
            path: path.to_string(),
            format,
            bytes: bytes.to_vec(),
            width,
            height,
        })
    }

    /// The path exactly as the caller named it: what its label says.
    #[must_use]
    pub fn named(&self) -> &str {
        &self.named
    }

    /// The path a path-taking harness receives (absolute, as `io::lean`
    /// resolves it).
    #[must_use]
    pub fn path(&self) -> &str {
        &self.path
    }

    #[must_use]
    pub fn format(&self) -> ImageFormat {
        self.format
    }

    /// `(width, height)` in pixels.
    #[must_use]
    pub fn dimensions(&self) -> (u32, u32) {
        (self.width, self.height)
    }

    /// How many images this one is delivered as under `capacity`. Computed
    /// from its size alone, without listing the parts: a small file can declare
    /// a size that makes billions, which the count refusal must meet first.
    #[must_use]
    pub fn part_count(&self, capacity: Option<&ImageCapacity>) -> usize {
        let (columns, rows) = image_grid(self.width, self.height, capacity);
        let count = u64::from(columns.count) * u64::from(rows.count);
        usize::try_from(count).unwrap_or(usize::MAX)
    }
}

/// Where a delivered image's bytes live.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PartOrigin {
    /// The whole file, unchanged, at this path.
    File(String),
    /// A part cut from it, held in memory until it is written.
    Cut,
}

/// One image as the model receives it: its label and its bytes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImagePart {
    label: String,
    format: ImageFormat,
    bytes: Vec<u8>,
    origin: PartOrigin,
}

impl ImagePart {
    #[must_use]
    pub fn label(&self) -> &str {
        &self.label
    }

    #[must_use]
    pub fn format(&self) -> ImageFormat {
        self.format
    }

    #[must_use]
    pub fn bytes(&self) -> &[u8] {
        &self.bytes
    }

    #[must_use]
    pub fn origin(&self) -> &PartOrigin {
        &self.origin
    }
}

/// `image` as it is delivered under `capacity`, in reading order: the file
/// itself, unchanged, when it fits (or there is no measured limit), else each
/// region of [`image_regions`] cropped from its pixels and encoded losslessly
/// as PNG, never resampled.
///
/// # Errors
///
/// Why the image's pixels could not be decoded or a part encoded.
pub fn cut_image(
    image: &ImageInput,
    capacity: Option<&ImageCapacity>,
) -> Result<Vec<ImagePart>, String> {
    let regions = image_regions(image.width, image.height, capacity);
    if regions.len() == 1 {
        return Ok(vec![ImagePart {
            label: image_label(&image.named, None),
            format: image.format,
            bytes: image.bytes.clone(),
            origin: PartOrigin::File(image.path.clone()),
        }]);
    }
    let pixels = image::load_from_memory_with_format(&image.bytes, image.format.codec())
        .map_err(|e| format!("its pixels could not be decoded to cut it into parts: {e}"))?;
    let count = regions.len();
    regions
        .iter()
        .enumerate()
        .map(|(i, region)| {
            let crop = pixels.crop_imm(region.x0, region.y0, region.width(), region.height());
            let mut bytes = Vec::new();
            let encoder = image::codecs::png::PngEncoder::new_with_quality(
                &mut bytes,
                image::codecs::png::CompressionType::Fast,
                image::codecs::png::FilterType::Adaptive,
            );
            crop.write_with_encoder(encoder)
                .map_err(|e| format!("part {} of {count} could not be encoded: {e}", i + 1))?;
            let position = PartPosition {
                index: i + 1,
                count,
                region: *region,
                width: image.width,
                height: image.height,
            };
            Ok(ImagePart {
                label: image_label(&image.named, Some(&position)),
                format: ImageFormat::Png,
                bytes,
                origin: PartOrigin::Cut,
            })
        })
        .collect()
}

/// An image a path-taking harness is handed: its label and the file it reads.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AttachedImage {
    label: String,
    path: String,
}

impl AttachedImage {
    /// `part`, read by the harness from `path`: its own file, or the file a
    /// cut part was written to.
    #[must_use]
    pub fn new(part: &ImagePart, path: String) -> AttachedImage {
        AttachedImage {
            label: part.label.clone(),
            path,
        }
    }

    #[must_use]
    pub fn label(&self) -> &str {
        &self.label
    }

    #[must_use]
    pub fn path(&self) -> &str {
        &self.path
    }
}

/// Standard base64 (RFC 4648, padded) of `bytes`, for an image's frame block.
#[must_use]
pub fn base64_encode(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let n = (u32::from(chunk[0]) << 16)
            | (u32::from(*chunk.get(1).unwrap_or(&0)) << 8)
            | u32::from(*chunk.get(2).unwrap_or(&0));
        for (i, shift) in [18, 12, 6, 0].into_iter().enumerate() {
            if i <= chunk.len() {
                out.push(char::from(ALPHABET[((n >> shift) & 63) as usize]));
            } else {
                out.push('=');
            }
        }
    }
    out
}

/// Whether harness `id` takes images inside its stdin frame (claude-code),
/// rather than as file paths on the argv.
#[must_use]
pub fn images_ride_stdin_frame(id: &str) -> bool {
    matches!(
        translation(id, Setting::Images)
            .knobs
            .first()
            .map(|k| k.knob),
        Some(Knob::StdinFrame(_))
    )
}

/// The argv a path-taking harness adds for `images` (codex, opencode,
/// copilot), one file per image or part in order; empty for claude-code,
/// whose images ride its stdin frame.
#[must_use]
pub fn image_args(id: &str, images: &[AttachedImage]) -> Vec<String> {
    let t = translation(id, Setting::Images);
    let Some(Knob::Flag(flag)) = t.knobs.first().map(|k| k.knob) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for image in images {
        if id == CODEX {
            out.push(format!("{flag}={}", image.path()));
        } else {
            out.push(flag.to_string());
            out.push(image.path().to_string());
        }
    }
    out
}

/// `prompt` opened by every attached image's label, one numbered line each in
/// attachment order (the n-th line names the n-th image), for a harness whose
/// input admits no text between its images. `prompt` alone when there are
/// none.
#[must_use]
pub fn labelled_prompt(images: &[AttachedImage], prompt: &str) -> String {
    if images.is_empty() {
        return prompt.to_string();
    }
    let mut out = String::new();
    for (i, image) in images.iter().enumerate() {
        out.push_str(&format!("{}. {}\n", i + 1, image.label));
    }
    out.push('\n');
    out.push_str(prompt);
    out
}

/// The one stream-json user frame that carries `images` and then `prompt` to
/// claude-code, newline-terminated: each image's label as a text block
/// immediately before its image block, in order, then the prompt's text.
#[must_use]
pub fn claude_image_frame(prompt: &str, images: &[ImagePart]) -> String {
    let mut content: Vec<Value> = Vec::with_capacity(images.len() * 2 + 1);
    for image in images {
        content.push(serde_json::json!({"type": "text", "text": image.label}));
        content.push(serde_json::json!({
            "type": "image",
            "source": {
                "type": "base64",
                "media_type": image.format.media_type(),
                "data": base64_encode(&image.bytes),
            },
        }));
    }
    content.push(serde_json::json!({"type": "text", "text": prompt}));
    let frame = serde_json::json!({
        "type": "user",
        "message": {"role": "user", "content": content},
    });
    format!("{frame}\n")
}

#[cfg(test)]
mod tests {
    use super::super::{CLAUDE, TRANSLATIONS};
    use super::*;

    fn png(width: u32, height: u32) -> Vec<u8> {
        let pixels = image::RgbImage::from_fn(width, height, |x, y| {
            image::Rgb([(x % 251) as u8, (y % 241) as u8, ((x ^ y) % 256) as u8])
        });
        let mut bytes = Vec::new();
        image::DynamicImage::ImageRgb8(pixels)
            .write_to(&mut Cursor::new(&mut bytes), image::ImageFormat::Png)
            .unwrap();
        bytes
    }

    #[test]
    fn images_are_sniffed_and_delivered_per_harness() {
        assert_eq!(
            ImageFormat::sniff(b"\x89PNG\r\n\x1a\nxx"),
            Some(ImageFormat::Png)
        );
        assert_eq!(ImageFormat::sniff(b"plain"), None);
        assert_eq!(base64_encode(b"ABC"), "QUJD");
        assert_eq!(base64_encode(b"AB"), "QUI=");
        assert_eq!(base64_encode(b"A"), "QQ==");
        assert_eq!(base64_encode(b""), "");
        assert!(ImageInput::from_bytes("a.txt", "/p/a.txt", b"ABC").is_none());
        assert!(
            ImageInput::from_bytes("a.png", "/p/a.png", b"\x89PNG\r\n\x1a\n").is_none(),
            "a PNG signature with no readable size is no image"
        );
        let bytes = png(4, 3);
        let img = ImageInput::from_bytes("./a.png", "/p/a.png", &bytes).expect("a png");
        assert_eq!(img.dimensions(), (4, 3));
        let parts = cut_image(&img, image_capacity(CLAUDE).as_ref()).unwrap();
        assert_eq!(parts.len(), 1);
        assert_eq!(parts[0].label(), "Image: ./a.png");
        assert_eq!(
            parts[0].bytes(),
            bytes.as_slice(),
            "a fitting image is its own bytes"
        );
        let one = [AttachedImage::new(&parts[0], "/p/a.png".to_string())];
        assert_eq!(image_args(CODEX, &one), vec!["--image=/p/a.png"]);
        assert_eq!(image_args("opencode", &one), vec!["-f", "/p/a.png"]);
        assert_eq!(
            image_args("copilot", &one),
            vec!["--attachment", "/p/a.png"]
        );
        assert!(image_args(CLAUDE, &one).is_empty());
        assert_eq!(labelled_prompt(&one, "hi"), "1. Image: ./a.png\n\nhi");
        assert_eq!(labelled_prompt(&[], "hi"), "hi");
        let frame: Value = serde_json::from_str(&claude_image_frame("hi", &parts)).unwrap();
        let content = &frame["message"]["content"];
        assert_eq!(content[0]["text"], "Image: ./a.png");
        assert_eq!(content[1]["source"]["data"], base64_encode(&bytes));
        assert_eq!(content[1]["source"]["media_type"], "image/png");
        assert_eq!(content[2]["text"], "hi");
    }

    #[test]
    fn a_part_label_names_its_region_of_the_original() {
        let position = PartPosition {
            index: 2,
            count: 3,
            region: ImageRegion {
                x0: 0,
                x1: 1280,
                y0: 1315,
                y1: 2886,
            },
            width: 1280,
            height: 4200,
        };
        assert_eq!(
            image_label("./page.png", Some(&position)),
            "Image: ./page.png (part 2 of 3: x 0-1280, y 1315-2886 of 1280x4200 px)"
        );
    }

    #[test]
    fn regions_reproduce_the_spikes_cuts() {
        let claude = image_capacity(CLAUDE).unwrap();
        let codex = image_capacity(CODEX).unwrap();
        // The spike's labelled prototype: 1280x4200 as three 1280x1571 parts,
        // 3200x800 as two 1728x800, and the long set as 3, 5, 7 and 10 parts on
        // Claude Code and 1, 2, 3 and 3 on Codex.
        let tall = image_regions(1280, 4200, Some(&claude));
        assert_eq!(tall.len(), 3);
        assert_eq!(
            tall.iter()
                .map(|r| (r.y0, r.y1, r.width()))
                .collect::<Vec<_>>(),
            vec![(0, 1571, 1280), (1315, 2886, 1280), (2630, 4200, 1280)],
            "each overlapping its neighbour by exactly 256 px"
        );
        let wide = image_regions(3200, 800, Some(&claude));
        assert_eq!(
            wide.iter()
                .map(|r| (r.width(), r.height()))
                .collect::<Vec<_>>(),
            vec![(1728, 800), (1728, 800)]
        );
        for (height, on_claude, on_codex) in
            [(4200, 3, 1), (8000, 5, 2), (12000, 7, 3), (16000, 10, 3)]
        {
            assert_eq!(image_regions(1280, height, Some(&claude)).len(), on_claude);
            assert_eq!(image_regions(1280, height, Some(&codex)).len(), on_codex);
        }
        assert_eq!(image_regions(9000, 9000, None).len(), 1, "no limit, no cut");
    }

    #[test]
    fn every_declared_capacity_cuts_into_parts_within_it_that_cover_the_image() {
        for cap in TRANSLATIONS
            .iter()
            .flatten()
            .filter_map(|t| t.image_capacity)
        {
            assert!(
                cap.max_width > IMAGE_PART_OVERLAP && cap.max_height > IMAGE_PART_OVERLAP,
                "{cap:?}"
            );
            assert!(
                cap.max_area / u64::from(cap.max_width) > u64::from(IMAGE_PART_OVERLAP),
                "the widest part's height bound still advances: {cap:?}"
            );
            for (w, h) in [
                (1, 1),
                (cap.max_width, cap.max_height),
                (cap.max_width + 1, 10),
                (10, cap.max_height * 5 + 3),
                (cap.max_width * 3 + 7, cap.max_height * 2 + 1),
                (cap.max_width - 1, cap.max_width - 1),
            ] {
                let regions = image_regions(w, h, Some(&cap));
                let (columns, rows) = image_grid(w, h, Some(&cap));
                assert_eq!(regions.len(), (columns.count * rows.count) as usize);
                let mut covered = 0u64;
                for r in &regions {
                    assert!(r.width() <= cap.max_width && r.height() <= cap.max_height);
                    assert!(u64::from(r.width()) * u64::from(r.height()) <= cap.max_area);
                    covered += u64::from(r.width()) * u64::from(r.height());
                }
                assert!(covered >= u64::from(w) * u64::from(h), "{w}x{h}");
                assert_eq!(regions.first().map(|r| (r.x0, r.y0)), Some((0, 0)));
                assert_eq!(regions.last().map(|r| (r.x1, r.y1)), Some((w, h)));
            }
        }
    }

    #[test]
    fn spans_too_many_to_size_evenly_still_overlap_and_end_at_the_edge() {
        let max = image_capacity(CLAUDE).unwrap().max_height;
        for len in [5_000_003, 40_000_001] {
            let spans: Vec<_> = Spans::new(len, max, IMAGE_PART_OVERLAP).iter().collect();
            assert_eq!(spans.first().map(|s| s.0), Some(0));
            assert_eq!(spans.last().map(|s| s.1), Some(len));
            assert!(spans.iter().all(|(a, b)| a < b && b - a <= max));
            assert!(spans
                .windows(2)
                .all(|pair| pair[0].1 - pair[1].0 == IMAGE_PART_OVERLAP));
        }
    }

    #[test]
    fn each_count_cap_is_the_measured_one() {
        let claude = image_capacity(CLAUDE).unwrap().per_turn;
        let codex = image_capacity(CODEX).unwrap().per_turn;
        assert_eq!(claude.cap(), 478);
        assert_eq!(claude.cap_with_label_items(), 478);
        assert_eq!(codex.cap(), 5461);
        assert_eq!(codex.cap_with_label_items(), 4095);
        assert_eq!(image_capacity("opencode"), None);
        assert_eq!(image_capacity("goose"), None);
    }

    /// Every value or label shape this README states of image delivery,
    /// derived here from its one source, so the prose cannot drift from it.
    #[test]
    fn the_readme_states_each_label_limit_and_count_as_declared() {
        let readme = include_str!("../../../../../README.md").replace("\r\n", "\n");
        let thousands = |n: u64| {
            let digits = n.to_string();
            let mut out = String::new();
            for (i, c) in digits.chars().enumerate() {
                if i > 0 && (digits.len() - i) % 3 == 0 {
                    out.push(',');
                }
                out.push(c);
            }
            out
        };
        let whole = format!("labelled `{}`", image_label("<path>", None));
        assert!(readme.contains(&whole), "README.md must state {whole}");
        let template = "`Image: <path> (part <i> of <n>: x <x0>-<x1>, y <y0>-<y1> of <W>x<H> px)`";
        assert!(readme.contains(template), "README.md must state {template}");
        let position = PartPosition {
            index: 2,
            count: 3,
            region: ImageRegion {
                x0: 4,
                x1: 5,
                y0: 6,
                y1: 7,
            },
            width: 8,
            height: 9,
        };
        let rendered = [
            ("<path>", "p"),
            ("<i>", "2"),
            ("<n>", "3"),
            ("<x0>", "4"),
            ("<x1>", "5"),
            ("<y0>", "6"),
            ("<y1>", "7"),
            ("<W>", "8"),
            ("<H>", "9"),
        ]
        .iter()
        .fold(
            template.trim_matches('`').to_string(),
            |text, (from, to)| text.replace(from, to),
        );
        assert_eq!(rendered, image_label("p", Some(&position)));
        let overlap = format!("overlapping\nits neighbour by {IMAGE_PART_OVERLAP} px");
        assert!(readme.contains(&overlap), "README.md must state {overlap}");
        for (id, name) in [(CLAUDE, "Claude Code"), (CODEX, "Codex")] {
            let cap = image_capacity(id).unwrap();
            assert_eq!(cap.max_width, cap.max_height, "{id}: one limit per edge");
            // The parenthetical that says why the count is what it is, derived
            // from the same declaration as the count itself.
            let why = match cap.per_turn {
                ImageCount::Images(most) => {
                    format!("(its client refuses {} before any request)", most + 1)
                }
                ImageCount::ContentItems {
                    max_items,
                    items_per_image,
                    fixed_items,
                } => {
                    let per_image = ["zero", "one", "two", "three", "four"]
                        .get(items_per_image)
                        .expect("the README spells items per image as a word");
                    assert_eq!(fixed_items, 1, "{id}: the README names one prompt item");
                    format!(
                        "on `exec --image` (its provider caps a message at {} content items, \
                         {per_image} per image plus the prompt)",
                        thousands(max_items as u64)
                    )
                }
            };
            let limits = format!(
                "- {name}: {} px per edge and {} px of area; at most {} images per turn {why}.",
                cap.max_width,
                thousands(cap.max_area),
                cap.per_turn.cap()
            );
            assert!(readme.contains(&limits), "README.md must state {limits}");
            let cell = format!(
                "cut past {} px per edge or {} px of area; at most {} images per turn |",
                cap.max_width,
                thousands(cap.max_area),
                cap.per_turn.cap()
            );
            assert!(
                readme.contains(&cell),
                "README.md's table must state {cell}"
            );
        }
    }

    #[test]
    fn a_degenerate_capacity_or_size_never_divides_by_zero() {
        let free = ImageCount::ContentItems {
            max_items: 10,
            items_per_image: 0,
            fixed_items: 1,
        };
        assert_eq!(free.cap(), usize::MAX);
        assert_eq!(free.cap_with_label_items(), 9);
        let cap = image_capacity(CLAUDE).unwrap();
        assert_eq!(image_regions(0, 9000, Some(&cap)).len(), 1);
        assert_eq!(image_regions(9000, 0, Some(&cap)).len(), 1);
    }

    #[test]
    fn an_image_whose_pixels_cannot_be_decoded_is_not_cut() {
        // A valid header over truncated pixel data reads its size but not its
        // pixels.
        let mut bytes = png(3000, 10);
        bytes.truncate(bytes.len() / 2);
        let img = ImageInput::from_bytes("x.png", "/x.png", &bytes).expect("its size reads");
        let err = cut_image(&img, image_capacity(CLAUDE).as_ref()).unwrap_err();
        assert!(err.contains("could not be decoded"), "{err}");
    }
}
