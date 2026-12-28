//! Reads an image file, as far as Midgard can draw it. All of it blocks or takes a
//! thread of its own.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::thread;

use iced::Size;
use iced::futures::channel::oneshot;
use image::{DynamicImage, ImageDecoder, ImageError, ImageFormat, ImageReader, Limits};

/// The file names that the picker offers. What a file is, is read from its content.
pub const EXTENSIONS: [&str; 4] = ["png", "jpg", "jpeg", "webp"];

/// The most bytes and the most pixels on a side that the login screen takes: the limits
/// of Modgud, which shows the image. A file or a side of exactly this size is taken.
const LOGIN_MAX_MIB: u64 = 16;
const LOGIN_MAX_BYTES: u64 = LOGIN_MAX_MIB * 1024 * 1024;
const LOGIN_MAX_SIDE: u32 = 7680;

/// The pixels of the image in `file`, upright, in RGBA, scaled down to fit in `within`.
///
/// Only JPEG, PNG and WebP: all of Midgard reads these, the login screen too. The memory
/// for the pixels has the limit of [`Limits::default`], 512 MiB, which is also the one of
/// the lock screen.
///
/// # Errors
///
/// Why the file is not such an image.
pub fn decode(file: &Path, within: Size<u32>) -> Result<(Size<u32>, Vec<u8>), String> {
    size_of_file(file)?;
    let mut image = upright(open(file)?).map_err(damaged)?;
    if image.width() > within.width || image.height() > within.height {
        image = image.thumbnail(within.width, within.height);
    }
    let size = Size::new(image.width(), image.height());
    Ok((size, image.into_rgba8().into_raw()))
}

/// The number of bytes in `file`, which must be a file. Asked before it is opened: to
/// open a pipe would wait for its other end.
fn size_of_file(file: &Path) -> Result<u64, String> {
    let found = fs::metadata(file).map_err(unreadable)?;
    match found.is_file() {
        true => Ok(found.len()),
        false => Err("it is not a file".to_owned()),
    }
}

/// A reader of the image in `file`, in one of the formats that Midgard reads.
fn open(file: &Path) -> Result<ImageReader<io::BufReader<fs::File>>, String> {
    // Not `ImageReader::open`, which takes the word of the file's name.
    let bytes = io::BufReader::new(fs::File::open(file).map_err(unreadable)?);
    let reader = ImageReader::new(bytes).with_guessed_format();
    let reader = reader.map_err(unreadable)?;
    use ImageFormat::{Jpeg, Png, WebP};
    match reader.format() {
        Some(Jpeg | Png | WebP) => Ok(reader),
        _ => Err("it is not a JPEG, PNG or WebP image".to_owned()),
    }
}

fn unreadable(error: io::Error) -> String {
    format!("it cannot be read: {error}")
}

fn damaged(error: ImageError) -> String {
    match error {
        ImageError::Limits(_) => "it is too large".to_owned(),
        error => format!("it is damaged: {error}"),
    }
}

/// Why the login screen does not take an image as it is.
#[derive(Clone, Debug)]
pub enum Refusal {
    /// It is over a limit. The session app may still make a smaller copy of it.
    Large(String),
    /// It cannot be read as an image of a format that Midgard reads, so no copy is made.
    Unusable(String),
}

impl From<String> for Refusal {
    fn from(reason: String) -> Self {
        Self::Unusable(reason)
    }
}

/// Whether the login screen takes the image in `file`. Reads the size of the file and the
/// dimensions, not the pixels.
fn login_limits(file: &Path) -> Result<(), Refusal> {
    // First, because the reader of a JPEG takes the whole file into memory.
    if size_of_file(file)? > LOGIN_MAX_BYTES {
        return Err(Refusal::Large(format!("it is over {LOGIN_MAX_MIB} MiB")));
    }
    let (width, height) = open(file)?.into_dimensions().map_err(damaged)?;
    match width.max(height) <= LOGIN_MAX_SIDE {
        true => Ok(()),
        false => Err(Refusal::Large(format!(
            "it is over {LOGIN_MAX_SIDE} pixels on a side"
        ))),
    }
}

fn upright<R: io::BufRead + io::Seek>(reader: ImageReader<R>) -> Result<DynamicImage, ImageError> {
    let mut decoder = reader.into_decoder()?;
    // The decoder does not count the pixels that it is going to give.
    Limits::default().reserve(decoder.total_bytes())?;
    // As `swaybg` shows a photo.
    let orientation = decoder.orientation()?;
    let mut image = DynamicImage::from_decoder(decoder)?;
    image.apply_orientation(orientation);
    Ok(image)
}

/// Reads the whole of the chosen file, so that a damaged one is refused. Gives the path
/// back, or why it cannot be the wallpaper.
pub async fn check(path: String) -> Result<String, String> {
    let read = |file: &Path| decode(file, Size::new(1, 1)).map(drop);
    match apart(PathBuf::from(&path), read).await {
        Ok(()) => Ok(path),
        Err(reason) => Err(format!("{path} was not set: {reason}.")),
    }
}

/// As [`check`], for an image that is chosen for the login screen.
pub async fn check_login(path: String) -> Result<String, String> {
    match login_refusal(PathBuf::from(&path)).await {
        None => Ok(path),
        Some(Refusal::Large(reason) | Refusal::Unusable(reason)) => {
            Err(format!("{path} was not set as the login image: {reason}."))
        }
    }
}

/// Why the login screen does not take the image in `file` as it is, if it does not.
pub async fn login_refusal(file: PathBuf) -> Option<Refusal> {
    apart(file, login_limits).await.err()
}

/// Runs `read` on `file`, on a thread of its own.
async fn apart<E: From<String> + Send + 'static>(
    file: PathBuf,
    read: impl FnOnce(&Path) -> Result<(), E> + Send + 'static,
) -> Result<(), E> {
    let (answer, wait) = oneshot::channel();
    let started = thread::Builder::new()
        .name("wallpaper".to_owned())
        .spawn(move || {
            let _ = answer.send(read(&file));
        });
    match started {
        Ok(_) => wait.await.unwrap_or_else(|_| {
            Err("the program made a mistake while it read it"
                .to_owned()
                .into())
        }),
        Err(error) => Err(format!("no thread could start to read it: {error}").into()),
    }
}
