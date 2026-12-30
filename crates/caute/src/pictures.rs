//! Pictures whose file is on this device, read and scaled down away from
//! the window's thread, so that a message can show the picture itself
//! instead of the small thumbnail that came with it.
//!
//! The bytes come through the presenter's [`FileReader`], which decrypts an
//! encrypted file in memory: no plain copy is written for showing it.

use std::path::PathBuf;
use std::sync::mpsc::{channel, Sender};
use std::sync::{Arc, Mutex};

use caute_domain::{FileTransfer, MessageId};
use caute_presentation::files::FileReader;
use caute_ui::draw::{decode_image, encode_png, fit_size, image_size, Fit};

/// Gave the path at which a message's file could be read. No longer used:
/// pictures are read through [`FileReader`]; kept while `main.rs` sets
/// [`crate::shell::Options::readable`].
pub type Readable = Arc<dyn Fn(&FileTransfer) -> Option<PathBuf> + Send + Sync>;

/// Larger files than this stay thumbnails: reading them is not worth the wait.
const MAX_FILE: u64 = 24 * 1024 * 1024;
/// The size pictures are kept at: what a bubble shows on a display of twice the density.
const KEPT: (u32, u32) = (680, 520);

/// Larger files than this are not shown whole: the preview stays.
const MAX_WHOLE: u64 = 64 * 1024 * 1024;

type Finished = Arc<Mutex<Vec<(MessageId, Vec<u8>)>>>;

/// What the thread is asked: a picture scaled for a bubble, or the whole file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Wanted {
    Scaled,
    Whole,
}

pub struct Pictures {
    requests: Sender<(MessageId, FileTransfer, Wanted)>,
    finished: Finished,
    whole: Finished,
}

impl std::fmt::Debug for Pictures {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Pictures")
    }
}

/// The picture scaled to what is shown, as a PNG; `None` when it is no picture.
fn scaled(encoded: &[u8]) -> Option<Vec<u8>> {
    let (width, height) = fit_size(image_size(encoded)?, KEPT);
    let bitmap = decode_image(encoded, width, height, Fit::Contain)?;
    let pixels: Vec<u32> = bitmap
        .rgba()
        .as_chunks::<4>()
        .0
        .iter()
        .map(|p| {
            // On white, as a bubble would show what is behind a transparent picture.
            let over = |c: u8| (u32::from(c) * u32::from(p[3]) + 255 * (255 - u32::from(p[3]))) / 255;
            (over(p[0]) << 16) | (over(p[1]) << 8) | over(p[2])
        })
        .collect();
    encode_png(&pixels, bitmap.width(), bitmap.height())
}

impl Pictures {
    /// Starts the thread that reads pictures. `wake` is called when one is ready.
    pub fn start(reader: FileReader, wake: Arc<dyn Fn() + Send + Sync>) -> Self {
        let (requests, inbox) = channel::<(MessageId, FileTransfer, Wanted)>();
        let (finished, whole) = (Finished::default(), Finished::default());
        let (results, whole_results) = (Arc::clone(&finished), Arc::clone(&whole));
        let spawned = std::thread::Builder::new().name("pictures".to_owned()).spawn(move || {
            for (message, file, wanted) in inbox {
                let (picture, into) = match wanted {
                    Wanted::Scaled => (reader.read(&file).and_then(|bytes| scaled(&bytes)), &results),
                    // Kept encoded: the window decodes it at the size it shows it.
                    Wanted::Whole => (reader.read(&file).filter(|bytes| image_size(bytes).is_some()), &whole_results),
                };
                if let Some(picture) = picture {
                    into.lock().unwrap_or_else(|p| p.into_inner()).push((message, picture));
                    wake();
                }
            }
        });
        // Without the thread the thumbnails stay, which is what there was before.
        drop(spawned);
        Self { requests, finished, whole }
    }

    /// Asks for the whole picture of a message, to show it over the window.
    pub fn request_whole(&self, message: MessageId, file: &FileTransfer) {
        if file.size <= MAX_WHOLE {
            let _ = self.requests.send((message, file.clone(), Wanted::Whole));
        }
    }

    /// The whole pictures that were read since the last call, as their files hold them.
    pub fn take_whole(&self) -> Vec<(MessageId, Vec<u8>)> {
        std::mem::take(&mut *self.whole.lock().unwrap_or_else(|p| p.into_inner()))
    }

    /// Asks for the picture of a message whose file is here.
    pub fn request(&self, message: MessageId, file: &FileTransfer) {
        if file.size <= MAX_FILE {
            let _ = self.requests.send((message, file.clone(), Wanted::Scaled));
        }
    }

    /// The pictures that became ready since the last call.
    pub fn take(&self) -> Vec<(MessageId, Vec<u8>)> {
        std::mem::take(&mut *self.finished.lock().unwrap_or_else(|p| p.into_inner()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_large_picture_is_kept_small_and_a_text_file_is_no_picture() {
        let pixels = vec![0x00336699u32; 1600 * 1000];
        let large = encode_png(&pixels, 1600, 1000).unwrap();
        let kept = scaled(&large).unwrap();
        let size = image_size(&kept).unwrap();
        assert!(size.0 <= KEPT.0 && size.1 <= KEPT.1 && size.0 >= 600, "{size:?}");
        assert!(scaled(b"just text").is_none());
    }
}
