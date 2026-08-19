//! Now-playing information from the Windows media session (SMTC).
//!
//! Every call here is a blocking WinRT operation — fetching properties, and
//! especially opening and decoding the thumbnail — so the whole thing lives on
//! a worker thread. The UI only ever reads a snapshot.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::Arc;
use std::time::Duration;

use parking_lot::RwLock;
use windows::Media::Control::{
    GlobalSystemMediaTransportControlsSession as Session,
    GlobalSystemMediaTransportControlsSessionManager as SessionManager,
    GlobalSystemMediaTransportControlsSessionPlaybackStatus as PlaybackStatus,
};
use windows::Storage::Streams::{DataReader, IRandomAccessStreamReference};
use windows::Win32::System::Com::{CoInitializeEx, COINIT_MULTITHREADED};

/// Album art, already decoded to RGBA and shrunk to bar size.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Art {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MediaInfo {
    pub has_session: bool,
    pub playing: bool,
    pub title: String,
    pub artist: String,
    pub art: Option<Art>,
    /// Bumped whenever `art` changes, so the UI knows to re-upload the texture.
    pub art_generation: u64,
}

impl MediaInfo {
    /// One-line label for the bar.
    pub fn label(&self) -> String {
        match (self.title.is_empty(), self.artist.is_empty()) {
            (true, true) => String::new(),
            (false, true) => self.title.clone(),
            (true, false) => self.artist.clone(),
            (false, false) => format!("{} — {}", self.title, self.artist),
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub enum MediaCommand {
    PlayPause,
    Next,
    Previous,
}

/// Longest edge of the decoded thumbnail. The bar never shows it larger.
const ART_SIZE: u32 = 64;
const POLL: Duration = Duration::from_millis(1000);

pub struct MediaWatcher {
    info: Arc<RwLock<MediaInfo>>,
    commands: Sender<MediaCommand>,
    stop: Arc<AtomicBool>,
}

impl MediaWatcher {
    /// Spawn the worker. It runs until `stop` is set or the channel closes.
    pub fn start() -> Self {
        let info = Arc::new(RwLock::new(MediaInfo::default()));
        let stop = Arc::new(AtomicBool::new(false));
        let (commands, inbox) = channel();

        {
            let info = Arc::clone(&info);
            let stop = Arc::clone(&stop);
            std::thread::spawn(move || worker(info, inbox, stop));
        }

        Self { info, commands, stop }
    }

    pub fn info(&self) -> MediaInfo {
        self.info.read().clone()
    }

    pub fn send(&self, command: MediaCommand) {
        let _ = self.commands.send(command);
    }
}

impl Drop for MediaWatcher {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
    }
}

fn worker(info: Arc<RwLock<MediaInfo>>, inbox: Receiver<MediaCommand>, stop: Arc<AtomicBool>) {
    // WinRT needs an initialized apartment on this thread.
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
    }

    let mut generation = 0u64;
    let mut art_key = String::new();

    while !stop.load(Ordering::Relaxed) {
        let session = current_session();

        if let Some(session) = &session {
            // Commands are cheap; apply any that arrived since the last poll.
            while let Ok(command) = inbox.try_recv() {
                apply(session, command);
            }
        }

        match session.as_ref().and_then(|s| read(s).ok()) {
            Some((mut snapshot, key)) => {
                let previous = info.read().clone();
                if key == art_key {
                    // Same track: keep the art we already decoded.
                    snapshot.art = previous.art.clone();
                    snapshot.art_generation = previous.art_generation;
                } else {
                    art_key = key;
                    generation += 1;
                    snapshot.art = session.as_ref().and_then(fetch_art);
                    snapshot.art_generation = generation;
                }
                *info.write() = snapshot;
            }
            None => {
                if info.read().has_session {
                    art_key.clear();
                    *info.write() = MediaInfo::default();
                }
            }
        }

        // Wake early if a command arrives while we are idling.
        if let Ok(command) = inbox.recv_timeout(POLL) {
            if let Some(session) = current_session() {
                apply(&session, command);
            }
        }
    }
}

fn current_session() -> Option<Session> {
    let manager = SessionManager::RequestAsync().ok()?.get().ok()?;
    manager.GetCurrentSession().ok()
}

/// Returns the snapshot plus a key identifying the track, used to decide
/// whether the artwork needs decoding again.
fn read(session: &Session) -> windows::core::Result<(MediaInfo, String)> {
    let properties = session.TryGetMediaPropertiesAsync()?.get()?;
    let title = properties.Title().map(|t| t.to_string_lossy()).unwrap_or_default();
    let artist = properties.Artist().map(|a| a.to_string_lossy()).unwrap_or_default();

    let playing = session
        .GetPlaybackInfo()
        .and_then(|info| info.PlaybackStatus())
        .map(|status| status == PlaybackStatus::Playing)
        .unwrap_or(false);

    let key = format!("{title}\u{1}{artist}");
    let info = MediaInfo {
        has_session: true,
        playing,
        title,
        artist,
        art: None,
        art_generation: 0,
    };
    Ok((info, key))
}

fn fetch_art(session: &Session) -> Option<Art> {
    let properties = session.TryGetMediaPropertiesAsync().ok()?.get().ok()?;
    let bytes = read_stream(&properties.Thumbnail().ok()?)?;
    decode_art(&bytes)
}

fn read_stream(reference: &IRandomAccessStreamReference) -> Option<Vec<u8>> {
    let stream = reference.OpenReadAsync().ok()?.get().ok()?;
    let size = stream.Size().ok()? as u32;
    if size == 0 {
        return None;
    }

    let reader = DataReader::CreateDataReader(&stream).ok()?;
    reader.LoadAsync(size).ok()?.get().ok()?;

    let mut buffer = vec![0u8; size as usize];
    reader.ReadBytes(&mut buffer).ok()?;
    Some(buffer)
}

fn decode_art(bytes: &[u8]) -> Option<Art> {
    let image = image::load_from_memory(bytes)
        .inspect_err(|err| tracing::debug!(%err, "album art decode failed"))
        .ok()?
        .thumbnail(ART_SIZE, ART_SIZE)
        .to_rgba8();

    Some(Art { width: image.width(), height: image.height(), rgba: image.into_raw() })
}

fn apply(session: &Session, command: MediaCommand) {
    let result = match command {
        MediaCommand::PlayPause => session.TryTogglePlayPauseAsync().and_then(|op| op.get()),
        MediaCommand::Next => session.TrySkipNextAsync().and_then(|op| op.get()),
        MediaCommand::Previous => session.TrySkipPreviousAsync().and_then(|op| op.get()),
    };
    if let Err(err) = result {
        tracing::warn!(?command, %err, "media control failed");
    }
}
