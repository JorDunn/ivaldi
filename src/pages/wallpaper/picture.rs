//! Reads an image file, as far as Midgard can draw it. All of it blocks or takes a
//! thread of its own.

use std::fs;
use std::io;
use std::path::Path;
use std::thread;

use iced::Size;
use iced::futures::channel::oneshot;
use image::{DynamicImage, ImageDecoder, ImageError, ImageFormat, ImageReader, Limits};

/// The file names that the picker offers. What a file is, is read from its content.
pub const EXTENSIONS: [&str; 4] = ["png", "jpg", "jpeg", "webp"];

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
    let unreadable = |error: io::Error| format!("it cannot be read: {error}");
    // Before it is opened: to open a pipe would wait for its other end.
    if !fs::metadata(file).map_err(unreadable)?.is_file() {
        return Err("it is not a file".to_owned());
    }
    // Not `ImageReader::open`, which takes the word of the file's name.
    let bytes = io::BufReader::new(fs::File::open(file).map_err(unreadable)?);
    let reader = ImageReader::new(bytes).with_guessed_format();
    let reader = reader.map_err(unreadable)?;
    use ImageFormat::{Jpeg, Png, WebP};
    if !matches!(reader.format(), Some(Jpeg | Png | WebP)) {
        return Err("it is not a JPEG, PNG or WebP image".to_owned());
    }
    let mut image = upright(reader).map_err(|error| match error {
        ImageError::Limits(_) => "it is too large".to_owned(),
        error => format!("it is damaged: {error}"),
    })?;
    if image.width() > within.width || image.height() > within.height {
        image = image.thumbnail(within.width, within.height);
    }
    let size = Size::new(image.width(), image.height());
    Ok((size, image.into_rgba8().into_raw()))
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

/// Reads the whole of the chosen file on a thread of its own, so that a damaged one is
/// refused. Gives the path back, or why it cannot be the wallpaper.
pub async fn check(path: String) -> Result<String, String> {
    let (answer, wait) = oneshot::channel();
    let file = path.clone();
    let started = thread::Builder::new()
        .name("wallpaper".to_owned())
        .spawn(move || {
            let read = decode(Path::new(&file), Size::new(1, 1));
            let _ = answer.send(read.map(drop));
        });
    let read = match started {
        Ok(_) => wait
            .await
            .unwrap_or_else(|_| Err("the program made a mistake while it read it".to_owned())),
        Err(error) => Err(format!("no thread could start to read it: {error}")),
    };
    match read {
        Ok(()) => Ok(path),
        Err(reason) => Err(format!("{path} was not set: {reason}.")),
    }
}
