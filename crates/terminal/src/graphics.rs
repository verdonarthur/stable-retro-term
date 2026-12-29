//! The inline RGBA subset of the kitty graphics protocol.
//!
//! An image occupies one marker cell in the first column of each of its rows. The grid then
//! scrolls, erases, and reflows images like any other text.

use std::collections::VecDeque;
use std::io::{self, Read};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use alacritty_terminal::event::WindowSize;
use base64::Engine;
use base64::alphabet;
use base64::engine::{DecodePaddingMode, GeneralPurpose, GeneralPurposeConfig};

const MAX_SIDE: u32 = 4096;
const MAX_IMAGE_BYTES: usize = 16 << 20;
const MAX_ENCODED_BYTES: usize = 24 << 20;
const MAX_STORED_BYTES: usize = 64 << 20;
/// Bounds the overhead of many tiny images.
const MAX_STORED_IMAGES: usize = 4096;

const MARKER: char = '\u{10EEEE}';
/// Four digits of the image id, then two of the row.
const DIGITS: usize = 6;
/// Variation selectors: zero-width, so the grid attaches them to the marker cell.
const FIRST_DIGIT: u32 = 0xE0100;
const BASE: u32 = 240;
/// Large enough that a marker in scrollback never meets a later image with the same id.
const MARKER_IDS: u32 = BASE.pow(4);

const BASE64: GeneralPurpose = GeneralPurpose::new(
    &alphabet::STANDARD,
    GeneralPurposeConfig::new().with_decode_padding_mode(DecodePaddingMode::Indifferent),
);

static NEXT_IMAGE: AtomicU64 = AtomicU64::new(1);

/// Straight-alpha sRGB pixels, and the cell size in pixels when the program sent them.
#[derive(Debug, PartialEq, Eq)]
pub struct Image {
    /// Unique for the lifetime of the application process.
    pub id: u64,
    pub width: u32,
    pub height: u32,
    pub cell_width: u16,
    pub cell_height: u16,
    pub pixels: Arc<[u8]>,
}

impl Image {
    fn columns(&self) -> u32 {
        self.width.div_ceil(u32::from(self.cell_width))
    }

    fn rows(&self) -> u32 {
        self.height.div_ceil(u32::from(self.cell_height))
    }
}

/// The images of one session. The oldest images make room for new ones.
#[derive(Default)]
pub(crate) struct Images {
    entries: VecDeque<Arc<Image>>,
    /// Marker of the oldest entry. Later entries have consecutive markers.
    first: u32,
    bytes: usize,
}

impl Images {
    fn insert(&mut self, image: Image) -> u32 {
        self.bytes += image.pixels.len();
        self.entries.push_back(Arc::new(image));
        while self.bytes > MAX_STORED_BYTES || self.entries.len() > MAX_STORED_IMAGES {
            let Some(oldest) = self.entries.pop_front() else {
                break;
            };
            self.bytes -= oldest.pixels.len();
            self.first = (self.first + 1) % MARKER_IDS;
        }
        (self.first + self.entries.len() as u32 - 1) % MARKER_IDS
    }

    pub(crate) fn get(&self, marker: u32) -> Option<&Arc<Image>> {
        let index = if marker < self.first {
            marker + (MARKER_IDS - self.first)
        } else {
            marker - self.first
        };
        self.entries.get(index as usize)
    }
}

/// Collects the chunks of one image.
#[derive(Default)]
pub(crate) struct Decoder {
    transfer: Option<Transfer>,
}

struct Transfer {
    width: u32,
    height: u32,
    compressed: bool,
    encoded: Vec<u8>,
}

impl Decoder {
    /// Handle the body of one graphics command, without the leading `G`.
    /// Returns the image when its last chunk arrives. Unsupported commands have no effect.
    pub(crate) fn command(&mut self, body: &[u8], size: WindowSize) -> Option<Image> {
        let split = body.iter().position(|&byte| byte == b';');
        let (keys, data) = split.map_or((body, &[][..]), |at| (&body[..at], &body[at + 1..]));
        let (more, transfer) = match std::str::from_utf8(keys).ok().and_then(parse_keys) {
            Some(Keys::Continue { more }) => (more, self.transfer.take()),
            Some(Keys::Start { more, transfer }) => (more, Some(transfer)),
            None => (false, None),
        };
        self.transfer = None;
        let mut transfer = transfer?;
        if transfer.encoded.len() + data.len() > MAX_ENCODED_BYTES {
            return None;
        }
        transfer.encoded.extend_from_slice(data);
        if more {
            self.transfer = Some(transfer);
            return None;
        }
        transfer.finish(size)
    }

    pub(crate) fn abort(&mut self) {
        self.transfer = None;
    }
}

/// One command cannot hold more than a whole image.
pub(crate) const MAX_COMMAND_BYTES: usize = MAX_ENCODED_BYTES + 1024;

enum Keys {
    Start { more: bool, transfer: Transfer },
    Continue { more: bool },
}

fn parse_keys(keys: &str) -> Option<Keys> {
    let (mut display, mut rgba, mut compressed, mut more) = (false, false, false, false);
    let (mut width, mut height) = (None, None);
    let mut only_more = true;
    for pair in keys.split(',') {
        let (key, value) = pair.split_once('=')?;
        only_more &= key == "m";
        match (key, value) {
            ("a", "T") => display = true,
            ("f", "32") => rgba = true,
            ("o", "z") => compressed = true,
            ("m", "0" | "1") => more = value == "1",
            ("s", _) => width = Some(value.parse().ok()?),
            ("v", _) => height = Some(value.parse().ok()?),
            _ => return None,
        }
    }
    if only_more {
        return Some(Keys::Continue { more });
    }
    let (width, height) = (width?, height?);
    let side = 1..=MAX_SIDE;
    (display && rgba && side.contains(&width) && side.contains(&height)).then_some(())?;
    let transfer = Transfer {
        width,
        height,
        compressed,
        encoded: Vec::new(),
    };
    (transfer.pixel_bytes() <= MAX_IMAGE_BYTES).then_some(Keys::Start { more, transfer })
}

impl Transfer {
    fn pixel_bytes(&self) -> usize {
        self.width as usize * self.height as usize * 4
    }

    fn finish(self, size: WindowSize) -> Option<Image> {
        let expected = self.pixel_bytes();
        let mut pixels = BASE64.decode(&self.encoded).ok()?;
        if self.compressed {
            pixels = inflate(&pixels, expected).ok()?;
        }
        (pixels.len() == expected).then(|| Image {
            id: NEXT_IMAGE.fetch_add(1, Ordering::Relaxed),
            width: self.width,
            height: self.height,
            cell_width: size.cell_width,
            cell_height: size.cell_height,
            pixels: pixels.into(),
        })
    }
}

/// Stops one byte after `expected`, so that oversized data cannot fill the memory.
fn inflate(data: &[u8], expected: usize) -> io::Result<Vec<u8>> {
    let mut pixels = Vec::with_capacity(expected + 1);
    flate2::read::ZlibDecoder::new(data)
        .take(expected as u64 + 1)
        .read_to_end(&mut pixels)?;
    Ok(pixels)
}

/// Store the image and append the text that places it at the cursor. As in kitty, the cursor
/// ends on the last image row, in the column after the image.
///
/// The cursor position is unknown here. When the image starts in the last column, the rows after
/// the first start one column to the left.
pub(crate) fn place(images: &mut Images, image: Image, size: WindowSize, output: &mut Vec<u8>) {
    let columns = image.columns();
    let rows = image.rows().min(u32::from(size.num_lines));
    let marker = images.insert(image);
    let mut text = String::new();
    for row in 0..rows {
        if row > 0 {
            text.push_str("\x1bD");
        }
        text.push(MARKER);
        let id = [3, 2, 1, 0].map(|power| marker / BASE.pow(power) % BASE);
        for digit in id.into_iter().chain([row / BASE, row % BASE]) {
            text.extend(char::from_u32(FIRST_DIGIT + digit));
        }
        text.push('\x08');
    }
    text.push_str(&format!("\x1b[{columns}C"));
    output.extend_from_slice(text.as_bytes());
}

/// The image marker and the image row in a grid cell.
pub(crate) fn marker(character: char, combining: Option<&[char]>) -> Option<(u32, u16)> {
    if character != MARKER {
        return None;
    }
    let digits: &[char; DIGITS] = combining?.try_into().ok()?;
    let number = |digits: &[char]| {
        digits
            .iter()
            .try_fold(0, |number, &next| Some(number * BASE + digit(next)?))
    };
    let (id, row) = digits.split_at(DIGITS - 2);
    Some((number(id)?, number(row)? as u16))
}

fn digit(character: char) -> Option<u32> {
    let value = u32::from(character).checked_sub(FIRST_DIGIT)?;
    (value < BASE).then_some(value)
}

/// Replace each marker in copied text with a space.
pub(crate) fn strip_markers(text: String) -> String {
    if !text.contains(MARKER) {
        return text;
    }
    let mut stripped = String::with_capacity(text.len());
    let mut rest = text.as_str();
    while let Some(at) = rest.find(MARKER) {
        stripped.push_str(&rest[..at]);
        rest = &rest[at + MARKER.len_utf8()..];
        let digits: usize = rest
            .chars()
            .take(DIGITS)
            .map_while(|character| digit(character).map(|_| character.len_utf8()))
            .sum();
        if digits == DIGITS * '\u{E0100}'.len_utf8() {
            stripped.push(' ');
            rest = &rest[digits..];
        } else {
            stripped.push(MARKER);
        }
    }
    stripped + rest
}

#[cfg(test)]
pub(crate) mod tests {
    use std::io::Write;

    use super::*;

    pub(crate) const SIZE: WindowSize = WindowSize {
        num_lines: 24,
        num_cols: 80,
        cell_width: 8,
        cell_height: 16,
    };

    fn zlib(data: &[u8]) -> Vec<u8> {
        let mut encoder = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::fast());
        encoder.write_all(data).unwrap();
        encoder.finish().unwrap()
    }

    fn run(commands: &[String]) -> Option<Image> {
        let mut decoder = Decoder::default();
        let mut images = commands
            .iter()
            .filter_map(|command| decoder.command(command.as_bytes(), SIZE));
        let image = images.next();
        assert!(images.next().is_none(), "one image at most");
        image
    }

    fn image(bytes: usize) -> Image {
        Image {
            id: 0,
            width: 1,
            height: 1,
            cell_width: 8,
            cell_height: 16,
            pixels: vec![0; bytes].into(),
        }
    }

    #[test]
    fn one_command_and_chunked_commands_decode_to_the_same_pixels() {
        let pixels: Vec<u8> = (0..24).collect();
        let raw = BASE64.encode(&pixels);
        let packed = BASE64.encode(zlib(&pixels));
        let (first, rest) = packed.split_at(8);
        let (second, last) = rest.split_at(8);
        for commands in [
            vec![format!("a=T,f=32,s=3,v=2;{raw}")],
            vec![format!("a=T,f=32,s=3,v=2,o=z,m=0;{packed}")],
            vec![
                format!("a=T,f=32,s=3,v=2,o=z,m=1;{first}"),
                format!("m=1;{second}"),
                format!("m=0;{last}"),
            ],
            vec![
                "a=T,f=32,s=3,v=2,o=z,m=1".into(),
                format!("m=1;{packed}"),
                "m=0;".into(),
            ],
        ] {
            let image = run(&commands).unwrap_or_else(|| panic!("no image from {commands:?}"));
            assert_eq!((image.width, image.height), (3, 2));
            assert_eq!((image.cell_width, image.cell_height), (8, 16));
            assert_eq!(&*image.pixels, pixels);
        }
    }

    #[test]
    fn invalid_and_unsupported_commands_have_no_effect() {
        let pixel = BASE64.encode([1, 2, 3, 4]);
        let bomb = BASE64.encode(zlib(&vec![0; 1 << 20]));
        for command in [
            format!("a=T,f=32,s=2,v=1;{pixel}"),
            format!("a=T,f=32,s=1,v=1,o=z;{bomb}"),
            format!("a=T,f=32,s=1,v=1,o=z;{pixel}"),
            "a=T,f=32,s=1,v=1;*".into(),
            format!("a=T,f=32,s=0,v=1;{pixel}"),
            format!("a=T,f=32,s=4097,v=1,m=1;{pixel}"),
            format!("a=T,f=32,s=4096,v=1025,m=1;{pixel}"),
            format!("a=T,f=32,s=1;{pixel}"),
            format!("f=32,s=1,v=1;{pixel}"),
            format!("a=q,f=32,s=1,v=1;{pixel}"),
            format!("a=T,f=24,s=1,v=1;{pixel}"),
            format!("a=T,f=32,t=f,s=1,v=1;{pixel}"),
            format!("a=T,f=32,s=1,v=1,U=1;{pixel}"),
            format!("m=0;{pixel}"),
            String::new(),
        ] {
            assert!(
                run(&[command.clone(), "m=0;".into()]).is_none(),
                "{command}"
            );
        }
    }

    #[test]
    fn a_new_command_replaces_an_unfinished_image() {
        let pixel = BASE64.encode([1, 2, 3, 4]);
        let start = || "a=T,f=32,s=1,v=1,m=1;".to_owned();
        assert!(run(&[start(), "a=d".into(), format!("m=0;{pixel}")]).is_none());
        assert!(run(&[start(), start(), format!("m=0;{pixel}")]).is_some());
    }

    #[test]
    fn encoded_data_is_bounded() {
        let mut decoder = Decoder::default();
        let chunk = [b"m=1;".as_slice(), &vec![b'A'; MAX_ENCODED_BYTES / 2]].concat();
        decoder.command(b"a=T,f=32,s=1,v=1,m=1", SIZE);
        decoder.command(&chunk, SIZE);
        decoder.command(&chunk, SIZE);
        assert!(decoder.transfer.is_some());
        decoder.command(b"m=1;A", SIZE);
        assert!(decoder.transfer.is_none());
    }

    #[test]
    fn the_oldest_images_are_removed_first() {
        let mut images = Images {
            first: MARKER_IDS - 2,
            ..Images::default()
        };
        let markers: Vec<_> = (0..5)
            .map(|_| images.insert(image(MAX_IMAGE_BYTES)))
            .collect();
        assert_eq!(markers, [MARKER_IDS - 2, MARKER_IDS - 1, 0, 1, 2]);
        assert!(images.get(markers[0]).is_none());
        assert!(markers[1..].iter().all(|&at| images.get(at).is_some()));
        assert!(images.get(3).is_none());

        let mut images = Images::default();
        for _ in 0..60_000 {
            images.insert(image(0));
        }
        assert!(images.get(59_999).is_some());
        assert!(images.get(59_999 % 57_600).is_none(), "ids are not reused");

        let mut images = Images::default();
        for _ in 0..=MAX_STORED_IMAGES {
            images.insert(image(4));
        }
        assert_eq!(images.entries.len(), MAX_STORED_IMAGES);
        assert!(images.get(0).is_none() && images.get(1).is_some());
    }

    #[test]
    fn markers_leave_copied_text() {
        let mut output = Vec::new();
        place(&mut Images::default(), image(4), SIZE, &mut output);
        let text = String::from_utf8(output).unwrap();
        let cell: String = text.chars().take(1 + DIGITS).collect();
        let digits: Vec<char> = cell.chars().skip(1).collect();
        assert_eq!(marker(MARKER, Some(&digits)), Some((0, 0)));
        assert_eq!(marker(MARKER, Some(&digits[1..])), None);
        assert_eq!(marker('a', Some(&digits)), None);
        assert_eq!(strip_markers(format!("a{cell}b{cell}")), "a b ");
        let private = format!("x{MARKER}y{MARKER}");
        assert_eq!(strip_markers(private.clone()), private);
    }
}
