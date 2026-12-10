use std::{
    borrow::Cow,
    fs::File,
    io::{BufRead, BufReader},
    path::Path,
    sync::atomic::{AtomicBool, Ordering},
    thread,
    time::{Duration, Instant},
};

use anyhow::{Context, Result, ensure};
use lz4_flex::block::{self, DecompressError};
use prost::Message;
use same_file::Handle;
use serde::Deserialize;
use serde_json::Number;

use crate::{
    Bag, Export,
    proto::{HomeSync, PetBagInfo, PetInfoSync, PlayerBags, PlayerData},
};

const PET_INFO_SYNC: u16 = 6517;
pub(crate) const HOME_SYNC: u16 = 6102;
pub(crate) const PLAYER_DATA: u16 = 5001;
pub(crate) const PLAYER_SYNC: u16 = 5008;
const LZ4_COMPRESSED: u8 = 1;
const MAX_DECOMPRESSED_BYTES: usize = 64 * 1024 * 1024;
const POLL_INTERVAL: Duration = Duration::from_millis(150);

#[derive(Deserialize)]
struct Frame<'a> {
    #[serde(borrow)]
    dir: Cow<'a, str>,
    msg_id: u16,
    #[serde(default)]
    flags: u8,
    #[serde(borrow)]
    pt: Option<Cow<'a, str>>,
    ts: Option<Number>,
}

#[derive(Default)]
struct Input {
    bag: Bag,
    line: usize,
}

impl Input {
    fn apply(&mut self, bytes: &[u8]) -> Result<bool> {
        self.line += 1;
        let bytes = if self.line == 1 {
            bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes)
        } else {
            bytes
        };
        self.apply_frame(bytes)
            .with_context(|| format!("frames.jsonl line {}", self.line))
    }

    fn apply_frame(&mut self, line: &[u8]) -> Result<bool> {
        if line.iter().all(u8::is_ascii_whitespace) {
            return Ok(false);
        }
        let frame: Frame<'_> = serde_json::from_slice(line).context("invalid JSONL frame")?;
        if frame.dir != "s2c"
            || !matches!(
                frame.msg_id,
                PET_INFO_SYNC | HOME_SYNC | PLAYER_DATA | PLAYER_SYNC
            )
        {
            return Ok(false);
        }
        let Some(plaintext) = frame.pt else {
            return Ok(false);
        };
        if matches!(frame.msg_id, PLAYER_DATA | PLAYER_SYNC) {
            let Ok(body) = hex::decode(plaintext.trim()) else {
                return Ok(false);
            };
            let Ok(Some(bags)) = decode_player_bags(frame.msg_id, frame.flags, &body) else {
                return Ok(false);
            };
            self.bag
                .apply_items(bags, frame.msg_id == PLAYER_DATA, frame.ts);
            return Ok(true);
        }
        let body = hex::decode(plaintext.trim())
            .with_context(|| format!("{} plaintext is not hex", frame.msg_id))?;
        if frame.msg_id == HOME_SYNC {
            let Ok(Some(working)) = decode_working_pets(frame.flags, &body) else {
                return Ok(false);
            };
            self.bag.set_working(working);
            return Ok(true);
        }
        let Some(update) = decode_pet_info(frame.flags, &body)? else {
            return Ok(false);
        };
        self.bag.apply(update, frame.ts);
        Ok(true)
    }
}

pub fn replay_file(path: &Path) -> Result<Export> {
    let mut reader = open_frames(path)?;
    let mut input = Input::default();
    let mut line = Vec::new();
    while reader.read_until(b'\n', &mut line)? != 0 {
        input.apply(&line)?;
        line.clear();
    }
    Ok(input.bag.snapshot())
}

pub fn follow_file(
    path: &Path,
    stop: &AtomicBool,
    mut publish: impl FnMut(Export) -> Result<()>,
) -> Result<()> {
    let mut reader = open_frames(path)?;
    let source = Handle::from_file(reader.get_ref().try_clone()?)?;
    let mut input = Input::default();
    let mut line = Vec::new();
    let mut bytes_read = 0;
    let mut changed = true;
    let mut last_publish = Instant::now();
    while !stop.load(Ordering::Relaxed) {
        let read = reader.read_until(b'\n', &mut line)?;
        bytes_read += read as u64;
        if read == 0 {
            let current = Handle::from_path(path)
                .with_context(|| format!("checking the live source {}", path.display()))?;
            ensure!(
                current == source && reader.get_ref().metadata()?.len() >= bytes_read,
                "the live frame file was replaced or truncated. Open it again to start a new bag"
            );
        } else if line.ends_with(b"\n") {
            changed |= input.apply(&line)?;
            line.clear();
        }
        if changed && (read == 0 || last_publish.elapsed() >= POLL_INTERVAL) {
            publish(input.bag.snapshot())?;
            changed = false;
            last_publish = Instant::now();
        }
        if read == 0 {
            thread::sleep(POLL_INTERVAL);
        }
    }
    Ok(())
}

pub(crate) fn decode_pet_info(flags: u8, body: &[u8]) -> Result<Option<PetBagInfo>> {
    let body = maybe_decompress(flags, body)?;
    let message = PetInfoSync::decode(body.as_ref()).context("invalid SCPetInfoSync")?;
    Ok(message.bag)
}

pub(crate) fn decode_working_pets(flags: u8, body: &[u8]) -> Result<Option<Vec<u64>>> {
    let body = maybe_decompress(flags, body)?;
    let message = HomeSync::decode(body.as_ref()).context("invalid 6102 SCHomeSync")?;
    Ok(message
        .home_hub
        .map(|hub| hub.station_pets)
        .filter(|guids| !guids.is_empty()))
}

pub(crate) fn decode_player_bags(
    msg_id: u16,
    flags: u8,
    body: &[u8],
) -> Result<Option<PlayerBags>> {
    let body = maybe_decompress(flags, body)?;
    let bags = if msg_id == PLAYER_DATA {
        PlayerData::decode(body.as_ref())
            .context("invalid 5001 player data")?
            .player
    } else {
        Some(PlayerBags::decode(body.as_ref()).context("invalid 5008 player update")?)
    };
    Ok(bags.filter(|bags| bags.items.is_some() || bags.currencies.is_some()))
}

fn maybe_decompress(flags: u8, body: &[u8]) -> Result<Cow<'_, [u8]>> {
    Ok(if flags & LZ4_COMPRESSED != 0 {
        Cow::Owned(decompress(body)?)
    } else {
        Cow::Borrowed(body)
    })
}

fn open_frames(path: &Path) -> Result<BufReader<File>> {
    let file = File::open(path).with_context(|| format!("opening {}", path.display()))?;
    ensure!(
        file.metadata()?.is_file(),
        "{} is not a file",
        path.display()
    );
    Ok(BufReader::new(file))
}

fn decompress(body: &[u8]) -> Result<Vec<u8>> {
    let mut size = body
        .len()
        .saturating_mul(4)
        .clamp(1024, MAX_DECOMPRESSED_BYTES);
    loop {
        match block::decompress(body, size) {
            Ok(plaintext) => return Ok(plaintext),
            Err(DecompressError::OutputTooSmall { expected, .. })
                if size < MAX_DECOMPRESSED_BYTES =>
            {
                size = (size * 2).max(expected).min(MAX_DECOMPRESSED_BYTES);
            }
            Err(error) => return Err(error).context("invalid or oversized LZ4 block"),
        }
    }
}

#[cfg(test)]
mod tests;
