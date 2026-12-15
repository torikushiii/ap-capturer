use std::{
    collections::{HashMap, VecDeque},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use anyhow::{Context, Result, anyhow, bail};
use rand_core::OsRng;
use serde_json::Number;
use x25519_dalek::{PublicKey, StaticSecret};

use crate::{
    Bag, Export,
    frames::{
        HOME_SYNC as MSG_HOME_SYNC, PLAYER_DATA as MSG_PLAYER_DATA, PLAYER_SYNC as MSG_PLAYER_SYNC,
        decode_pet_info, decode_player_bags, decode_working_pets,
    },
};

use super::{
    kcp,
    packet::{self, GAME_PORT},
    session::{self, GcmFrame},
    windivert::{Address, WinDivert},
};

const MSG_ENTER: u16 = 0x1389;
const MSG_ENTER_RESP: u16 = 0x1396;
const MSG_PET_INFO_SYNC: u16 = 6517;
const MAX_FRAME_SIZE: usize = 16 * 1024 * 1024;
const REPLAY_SEGMENTS: usize = 32768;

const WEAK_TABLE: [u8; 127] = [
    82, 84, 69, 87, 103, 100, 115, 116, 37, 94, 38, 50, 51, 102, 98, 56, 55, 42, 35, 87, 51, 114,
    100, 102, 100, 54, 55, 87, 36, 35, 38, 94, 42, 38, 42, 64, 35, 33, 36, 68, 70, 101, 100, 102,
    116, 121, 36, 94, 37, 84, 87, 35, 35, 69, 35, 64, 37, 36, 100, 115, 84, 72, 94, 42, 38, 42, 38,
    102, 97, 115, 100, 102, 97, 60, 62, 60, 63, 62, 62, 76, 102, 100, 102, 100, 102, 70, 36, 84,
    36, 103, 103, 97, 100, 115, 102, 52, 94, 38, 107, 37, 64, 35, 36, 42, 41, 35, 33, 70, 71, 70,
    68, 71, 115, 36, 35, 37, 37, 38, 37, 68, 71, 70, 101, 97, 119, 101, 102,
];

struct Frame {
    flags: u8,
    msg_id: u16,
    plain: Option<Vec<u8>>,
}

impl Frame {
    fn parse(data: &[u8]) -> Option<Self> {
        if data.len() < 25 {
            return None;
        }
        let length = u32::from_be_bytes(data[..4].try_into().ok()?) as usize;
        if length != data.len() {
            return None;
        }
        let flags = data[4];
        let msg_id = u16::from_be_bytes(data[5..7].try_into().ok()?);
        let plain = if flags & 4 == 0 {
            Some(weak_xor(data)[25..].to_vec())
        } else {
            None
        };
        Some(Self {
            flags,
            msg_id,
            plain,
        })
    }
}

fn weak_xor(data: &[u8]) -> Vec<u8> {
    let mut out = data.to_vec();
    let index = out.len() / 3;
    for i in 7..out.len() {
        out[i] ^= WEAK_TABLE[(index + i - 7) % WEAK_TABLE.len()];
    }
    out
}

fn patch_field(data: &[u8], field_offset: usize, value: &[u8; 32]) -> Result<Vec<u8>> {
    let end = field_offset
        .checked_add(32)
        .filter(|end| *end <= data.len())
        .ok_or_else(|| anyhow!("handshake field outside frame"))?;
    debug_assert_eq!(end, field_offset + 32);
    let mut out = data.to_vec();
    let index = out.len() / 3;
    for (j, byte) in value.iter().enumerate() {
        let offset = field_offset + j;
        out[offset] = *byte ^ WEAK_TABLE[(index + offset - 7) % WEAK_TABLE.len()];
    }
    Ok(out)
}

fn find_pb_field(buffer: &[u8], wanted: u64) -> Option<(usize, usize)> {
    let mut index = 0usize;
    while index < buffer.len() {
        let key = read_varint(buffer, &mut index)?;
        let field = key >> 3;
        let wire = key & 7;
        match wire {
            0 => {
                read_varint(buffer, &mut index)?;
            }
            2 => {
                let length = read_varint(buffer, &mut index)? as usize;
                let end = index.checked_add(length)?;
                if end > buffer.len() {
                    return None;
                }
                if field == wanted {
                    return Some((index, length));
                }
                index = end;
            }
            5 => {
                index = index.checked_add(4)?;
                if index > buffer.len() {
                    return None;
                }
            }
            1 => {
                index = index.checked_add(8)?;
                if index > buffer.len() {
                    return None;
                }
            }
            _ => return None,
        }
    }
    None
}

fn read_varint(buffer: &[u8], index: &mut usize) -> Option<u64> {
    let mut value = 0u64;
    let mut shift = 0u32;
    loop {
        let byte = *buffer.get(*index)?;
        *index += 1;
        value |= u64::from(byte & 0x7f) << shift;
        if byte & 0x80 == 0 {
            return Some(value);
        }
        shift += 7;
        if shift >= 64 {
            return None;
        }
    }
}

struct State {
    secret: StaticSecret,
    public: PublicKey,
    client_pub: Option<PublicKey>,
    server_pub: Option<PublicKey>,
    keys: Option<session::SessionKeys>,
    c2s_seq: u64,
    enter_request: Vec<u8>,
    enter_output: Vec<u8>,
    bag: Bag,
    dirty: bool,
    dump: Option<std::io::BufWriter<std::fs::File>>,
}

fn open_dump() -> Option<std::io::BufWriter<std::fs::File>> {
    let path = std::env::var_os("AP_CAPTURE_DUMP")?;
    std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .ok()
        .map(std::io::BufWriter::new)
}

impl State {
    fn dump_frame(&mut self, c2s: bool, flags: u8, msg_id: u16, plaintext: &[u8]) {
        use std::io::Write;
        if c2s {
            return;
        }
        let Some(dump) = self.dump.as_mut() else {
            return;
        };
        let line = serde_json::json!({
            "ts": now_number(),
            "dir": "s2c",
            "msg_id": msg_id,
            "flags": flags & !4,
            "len": plaintext.len(),
            "pt": hex::encode(plaintext),
        });
        let _ = writeln!(dump, "{line}").and_then(|()| dump.flush());
    }

    fn new() -> Self {
        let secret = StaticSecret::random_from_rng(OsRng);
        let public = PublicKey::from(&secret);
        Self {
            dump: open_dump(),
            secret,
            public,
            client_pub: None,
            server_pub: None,
            keys: None,
            c2s_seq: 0,
            enter_request: Vec::new(),
            enter_output: Vec::new(),
            bag: Bag::default(),
            dirty: false,
        }
    }

    fn new_session(&mut self, request: &[u8], client_pub: PublicKey) {
        self.secret = StaticSecret::random_from_rng(OsRng);
        self.public = PublicKey::from(&self.secret);
        self.client_pub = Some(client_pub);
        self.server_pub = None;
        self.keys = None;
        self.c2s_seq = 0;
        self.enter_request = request.to_vec();
        self.enter_output.clear();
    }

    fn derive(&mut self) -> Result<()> {
        let client = self
            .client_pub
            .ok_or_else(|| anyhow!("client public key missing"))?;
        let server = self
            .server_pub
            .ok_or_else(|| anyhow!("server public key missing"))?;
        let shared_cli = self.secret.diffie_hellman(&client).to_bytes();
        let shared_srv = self.secret.diffie_hellman(&server).to_bytes();
        self.keys = Some(session::derive(
            &shared_cli,
            &shared_srv,
            self.public.as_bytes(),
            client.as_bytes(),
            server.as_bytes(),
        ));
        Ok(())
    }

    fn process_frame(&mut self, c2s: bool, data: &[u8]) -> Result<Option<Vec<u8>>> {
        if c2s
            && !self.enter_request.is_empty()
            && data == self.enter_request.as_slice()
            && !self.enter_output.is_empty()
        {
            return Ok(Some(self.enter_output.clone()));
        }

        let frame = match Frame::parse(data) {
            Some(frame) => frame,
            None => return Ok(None),
        };

        if c2s && frame.msg_id == MSG_ENTER && frame.flags & 4 == 0 {
            if let Some(plain) = &frame.plain
                && let Some((offset, 32)) = find_pb_field(plain, 43)
            {
                let mut public = [0u8; 32];
                public.copy_from_slice(&plain[offset..offset + 32]);
                self.new_session(data, PublicKey::from(public));
                let output = patch_field(data, 25 + offset, self.public.as_bytes())?;
                self.enter_output = output.clone();
                return Ok(Some(output));
            }
            return Ok(None);
        }

        if !c2s && frame.msg_id == MSG_ENTER_RESP && frame.flags & 4 == 0 {
            if let Some(plain) = &frame.plain
                && let Some((offset, 32)) = find_pb_field(plain, 7)
            {
                let mut public = [0u8; 32];
                public.copy_from_slice(&plain[offset..offset + 32]);
                self.server_pub = Some(PublicKey::from(public));
                self.derive()?;
                return Ok(Some(patch_field(
                    data,
                    25 + offset,
                    self.public.as_bytes(),
                )?));
            }
            return Ok(None);
        }

        if frame.flags & 4 != 0 {
            if self.keys.is_none() {
                return Ok(None);
            }
            let (output, plaintext) = self.relay(c2s, data)?;
            self.dump_frame(c2s, frame.flags, frame.msg_id, &plaintext);
            if !c2s {
                self.observe(frame.msg_id, frame.flags, &plaintext);
            }
            return Ok(Some(output));
        }

        if let Some(plain) = &frame.plain {
            self.dump_frame(c2s, frame.flags, frame.msg_id, plain);
            if !c2s {
                self.observe(frame.msg_id, frame.flags, plain);
            }
        }
        Ok(None)
    }

    fn relay(&mut self, c2s: bool, data: &[u8]) -> Result<(Vec<u8>, Vec<u8>)> {
        let keys = self
            .keys
            .as_ref()
            .ok_or_else(|| anyhow!("session keys missing"))?;
        let frame = GcmFrame::split(data).ok_or_else(|| anyhow!("truncated GCM frame"))?;
        let source = if c2s { &keys.cli } else { &keys.srv };
        let destination = if c2s { &keys.srv } else { &keys.cli };
        let source_key = if c2s { source.c2s } else { source.s2c };
        let plaintext = session::decrypt(&source_key, &frame)?;
        let sequence = if c2s {
            let sequence = self.c2s_seq;
            self.c2s_seq = self.c2s_seq.wrapping_add(1);
            sequence
        } else {
            frame.seq
        };
        let destination_key = if c2s {
            destination.c2s
        } else {
            destination.s2c
        };
        let output = session::encrypt(&destination_key, &frame.header, sequence, &plaintext)?;
        Ok((output, plaintext))
    }

    fn observe(&mut self, msg_id: u16, flags: u8, plaintext: &[u8]) {
        match msg_id {
            MSG_PET_INFO_SYNC => {
                let Ok(Some(update)) = decode_pet_info(flags, plaintext) else {
                    return;
                };
                self.bag.apply(update, now_number());
            }
            MSG_HOME_SYNC => {
                let Ok(Some(working)) = decode_working_pets(flags, plaintext) else {
                    return;
                };
                self.bag.set_working(working);
            }
            MSG_PLAYER_DATA | MSG_PLAYER_SYNC => {
                let Ok(Some(bags)) = decode_player_bags(msg_id, flags, plaintext) else {
                    return;
                };
                self.bag
                    .apply_items(bags, msg_id == MSG_PLAYER_DATA, now_number());
            }
            _ => return,
        }
        self.dirty = true;
    }
}

fn now_number() -> Option<Number> {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|duration| Number::from_f64(duration.as_secs_f64()))
}

#[derive(Clone, Hash, PartialEq, Eq)]
struct ConvKey {
    c2s: bool,
    flow: Vec<u8>,
    conv: u32,
}

struct RawPacket {
    raw: Vec<u8>,
    address: Address,
    remaining: usize,
    written: Vec<usize>,
    held_since: Instant,
}

const MAX_HOLD: Duration = Duration::from_secs(5);

#[derive(Clone)]
struct Target {
    packet_id: u64,
    data_offset: usize,
    len: usize,
}

struct Segment {
    packet_id: u64,
    data_offset: usize,
    sn: u32,
    data: Vec<u8>,
}

struct Prov {
    sn: u32,
    len: usize,
    original: Vec<u8>,
    output: Vec<u8>,
}

struct CachedSegment {
    original: Vec<u8>,
    output: Vec<u8>,
}

struct Conv {
    c2s: bool,
    next_sn: Option<u32>,
    waiting: HashMap<u32, Segment>,
    targets: HashMap<u32, Vec<Target>>,
    originals: HashMap<u32, Vec<u8>>,
    buffer: Vec<u8>,
    provenances: VecDeque<Prov>,
    cache: HashMap<u32, CachedSegment>,
    cache_order: VecDeque<u32>,
    passthrough: bool,
    rewritten: bool,
}

fn initial_sn(sn: u32) -> u32 {
    const INITIAL_REORDER_WINDOW: u32 = 128;
    if sn <= INITIAL_REORDER_WINDOW { 0 } else { sn }
}

impl Conv {
    fn new(c2s: bool) -> Self {
        Self {
            c2s,
            next_sn: None,
            waiting: HashMap::new(),
            targets: HashMap::new(),
            originals: HashMap::new(),
            buffer: Vec::new(),
            provenances: VecDeque::new(),
            cache: HashMap::new(),
            cache_order: VecDeque::new(),
            passthrough: false,
            rewritten: false,
        }
    }

    fn check_passthrough(&mut self, sn: u32) -> bool {
        if self.next_sn.is_none() && initial_sn(sn) != 0 {
            self.passthrough = true;
        }
        self.passthrough
    }

    fn degrade(
        &mut self,
        packets: &mut HashMap<u64, RawPacket>,
        send: &mut dyn FnMut(&mut [u8], &Address) -> Result<()>,
    ) -> Result<()> {
        self.passthrough = true;
        if let Some(prov) = self.provenances.front()
            && !prov.output.is_empty()
            && let Some(targets) = self.targets.remove(&prov.sn)
        {
            let mut mixed = prov.output.clone();
            mixed.extend_from_slice(&prov.original[prov.output.len()..]);
            for target in targets {
                if packets.contains_key(&target.packet_id) {
                    write_output(packets, &target, &mixed, send)?;
                }
            }
        }
        for (sn, targets) in std::mem::take(&mut self.targets) {
            let Some(original) = self.originals.get(&sn) else {
                continue;
            };
            for target in targets {
                if packets.contains_key(&target.packet_id) {
                    write_output(packets, &target, original, send)?;
                }
            }
        }
        self.originals.clear();
        self.waiting.clear();
        self.buffer.clear();
        self.provenances.clear();
        Ok(())
    }

    fn holds_any(&self, packet_ids: &[u64]) -> bool {
        self.targets
            .values()
            .flatten()
            .any(|target| packet_ids.contains(&target.packet_id))
    }

    fn accept(
        &mut self,
        segment: Segment,
        packets: &mut HashMap<u64, RawPacket>,
        state: &mut State,
        send: &mut dyn FnMut(&mut [u8], &Address) -> Result<()>,
    ) -> Result<()> {
        let target = Target {
            packet_id: segment.packet_id,
            data_offset: segment.data_offset,
            len: segment.data.len(),
        };
        if self.check_passthrough(segment.sn) {
            let output = match self.cache.get(&segment.sn) {
                Some(cached) if cached.original == segment.data => &cached.output,
                _ => &segment.data,
            };
            return write_output(packets, &target, output, send);
        }
        if let Some(cached) = self.cache.get(&segment.sn) {
            if cached.original != segment.data {
                if cached.output == segment.data {
                    bail!("already-sealed frame re-entered the listener");
                }
                bail!("KCP sequence conflict: same sequence, different payload");
            }
            if cached.output.len() != segment.data.len() {
                bail!("cached KCP segment length changed");
            }
            let output = cached.output.clone();
            return write_output(packets, &target, &output, send);
        }

        if self
            .waiting
            .get(&segment.sn)
            .is_some_and(|waiting| waiting.data.is_empty())
        {
            self.waiting.remove(&segment.sn);
        }

        if let Some(original) = self.originals.get(&segment.sn)
            && original != &segment.data
        {
            bail!("KCP sequence conflict: same sequence, different pending payload");
        }

        if let Some(targets) = self.targets.get_mut(&segment.sn) {
            targets.push(target);
            return Ok(());
        }

        let next = *self.next_sn.get_or_insert(initial_sn(segment.sn));
        let delta = segment.sn.wrapping_sub(next);
        if delta != 0 && delta < 0x8000_0000 {
            self.originals.insert(segment.sn, segment.data.clone());
            self.targets.insert(segment.sn, vec![target]);
            self.waiting.entry(segment.sn).or_insert(segment);
            return Ok(());
        }
        if delta >= 0x8000_0000 {
            return write_output(packets, &target, &segment.data, send);
        }

        self.originals.insert(segment.sn, segment.data.clone());
        self.targets.insert(segment.sn, vec![target]);
        self.append(segment, packets, state, send)?;
        self.next_sn = Some(next.wrapping_add(1));
        self.advance(packets, state, send)
    }

    fn accept_empty(
        &mut self,
        sn: u32,
        packets: &mut HashMap<u64, RawPacket>,
        state: &mut State,
        send: &mut dyn FnMut(&mut [u8], &Address) -> Result<()>,
    ) -> Result<()> {
        if self.check_passthrough(sn) {
            return Ok(());
        }
        if self.cache.contains_key(&sn)
            || self.targets.contains_key(&sn)
            || self.originals.contains_key(&sn)
        {
            return Ok(());
        }
        let next = *self.next_sn.get_or_insert(initial_sn(sn));
        let delta = sn.wrapping_sub(next);
        if delta != 0 && delta < 0x8000_0000 {
            self.waiting.entry(sn).or_insert(Segment {
                packet_id: 0,
                data_offset: 0,
                sn,
                data: Vec::new(),
            });
            return Ok(());
        }
        if delta >= 0x8000_0000 {
            return Ok(());
        }
        self.next_sn = Some(next.wrapping_add(1));
        self.advance(packets, state, send)
    }

    fn advance(
        &mut self,
        packets: &mut HashMap<u64, RawPacket>,
        state: &mut State,
        send: &mut dyn FnMut(&mut [u8], &Address) -> Result<()>,
    ) -> Result<()> {
        loop {
            let expected = self.next_sn.expect("next sequence set");
            let Some(segment) = self.waiting.remove(&expected) else {
                break;
            };
            self.next_sn = Some(expected.wrapping_add(1));
            if segment.data.is_empty() {
                continue;
            }
            self.append(segment, packets, state, send)?;
        }
        Ok(())
    }

    fn append(
        &mut self,
        segment: Segment,
        packets: &mut HashMap<u64, RawPacket>,
        state: &mut State,
        send: &mut dyn FnMut(&mut [u8], &Address) -> Result<()>,
    ) -> Result<()> {
        self.buffer.extend_from_slice(&segment.data);
        self.provenances.push_back(Prov {
            sn: segment.sn,
            len: segment.data.len(),
            original: segment.data.clone(),
            output: Vec::with_capacity(segment.data.len()),
        });
        self.drain(packets, state, send)
    }

    fn drain(
        &mut self,
        packets: &mut HashMap<u64, RawPacket>,
        state: &mut State,
        send: &mut dyn FnMut(&mut [u8], &Address) -> Result<()>,
    ) -> Result<()> {
        while self.buffer.len() >= 4 {
            let size =
                u32::from_be_bytes(self.buffer[..4].try_into().expect("four bytes")) as usize;
            if !(25..=MAX_FRAME_SIZE).contains(&size) {
                bail!("invalid application frame size {size}");
            }
            if self.buffer.len() < size {
                break;
            }
            let frame = self.buffer[..size].to_vec();
            let output = state.process_frame(self.c2s, &frame)?.unwrap_or(frame);
            if output.len() != size {
                bail!("application frame length changed after transform");
            }
            self.write_frame(&output, packets, send)?;
            self.buffer.drain(..size);
        }
        Ok(())
    }

    fn write_frame(
        &mut self,
        output: &[u8],
        packets: &mut HashMap<u64, RawPacket>,
        send: &mut dyn FnMut(&mut [u8], &Address) -> Result<()>,
    ) -> Result<()> {
        let mut position = 0usize;
        while position < output.len() {
            let take = {
                let prov = self
                    .provenances
                    .front_mut()
                    .ok_or_else(|| anyhow!("frame provenance missing"))?;
                let needed = prov.len.saturating_sub(prov.output.len());
                if needed == 0 {
                    bail!("empty KCP provenance");
                }
                let take = needed.min(output.len() - position);
                prov.output
                    .extend_from_slice(&output[position..position + take]);
                take
            };
            position += take;

            let complete = self
                .provenances
                .front()
                .is_some_and(|prov| prov.output.len() == prov.len);
            if complete {
                let prov = self.provenances.pop_front().expect("front exists");
                let targets = self
                    .targets
                    .remove(&prov.sn)
                    .ok_or_else(|| anyhow!("KCP target missing"))?;
                self.originals.remove(&prov.sn);
                self.rewritten |= prov.output != prov.original;
                for target in targets {
                    write_output(packets, &target, &prov.output, send)?;
                }
                self.cache.insert(
                    prov.sn,
                    CachedSegment {
                        original: prov.original,
                        output: prov.output.clone(),
                    },
                );
                self.cache_order.push_back(prov.sn);
                while self.cache.len() > REPLAY_SEGMENTS {
                    if let Some(old) = self.cache_order.pop_front() {
                        self.cache.remove(&old);
                    }
                }
            }
        }
        Ok(())
    }
}

fn write_output(
    packets: &mut HashMap<u64, RawPacket>,
    target: &Target,
    output: &[u8],
    send: &mut dyn FnMut(&mut [u8], &Address) -> Result<()>,
) -> Result<()> {
    if output.len() != target.len {
        bail!(
            "KCP retransmission length changed: expected {}, got {}",
            target.len,
            output.len()
        );
    }
    let end = target
        .data_offset
        .checked_add(target.len)
        .filter(|end| {
            *end <= packets
                .get(&target.packet_id)
                .map_or(0, |packet| packet.raw.len())
        })
        .ok_or_else(|| anyhow!("KCP segment outside packet"))?;
    let packet = packets
        .get_mut(&target.packet_id)
        .ok_or_else(|| anyhow!("packet already released"))?;
    if packet.written.contains(&target.data_offset) {
        return Ok(());
    }
    packet.written.push(target.data_offset);
    packet.raw[target.data_offset..end].copy_from_slice(output);
    packet.remaining = packet.remaining.saturating_sub(target.len);
    if packet.remaining == 0 {
        let mut packet = packets.remove(&target.packet_id).expect("packet exists");
        send(&mut packet.raw, &packet.address)?;
    }
    Ok(())
}

pub struct Collector {
    state: State,
    packets: HashMap<u64, RawPacket>,
    convs: HashMap<ConvKey, Conv>,
    next_packet: u64,
}

fn report_degraded(reason: &str) {
    eprintln!("listener: forwarding a stream unchanged ({reason})");
}

impl Collector {
    pub fn new() -> Self {
        Self {
            state: State::new(),
            packets: HashMap::new(),
            convs: HashMap::new(),
            next_packet: 0,
        }
    }

    pub fn release_stalled(
        &mut self,
        max_hold: Duration,
        send: &mut dyn FnMut(&mut [u8], &Address) -> Result<()>,
    ) -> Result<()> {
        let stale: Vec<u64> = self
            .packets
            .iter()
            .filter(|(_, packet)| packet.held_since.elapsed() > max_hold)
            .map(|(id, _)| *id)
            .collect();
        if stale.is_empty() {
            return Ok(());
        }
        for conv in self.convs.values_mut() {
            if !conv.rewritten && conv.holds_any(&stale) {
                report_degraded("KCP gap not filled in time");
                conv.degrade(&mut self.packets, send)?;
            }
        }
        for id in stale {
            let waited_on = self.convs.values().any(|conv| conv.holds_any(&[id]));
            if !waited_on && let Some(mut packet) = self.packets.remove(&id) {
                send(&mut packet.raw, &packet.address)?;
            }
        }
        Ok(())
    }

    pub fn snapshot(&self) -> Export {
        self.state.bag.snapshot()
    }

    pub fn take_dirty(&mut self) -> bool {
        let dirty = self.state.dirty;
        self.state.dirty = false;
        dirty
    }

    pub fn on_packet(
        &mut self,
        mut raw: Vec<u8>,
        address: Address,
        send: &mut dyn FnMut(&mut [u8], &Address) -> Result<()>,
    ) -> Result<()> {
        let packet = match packet::parse_ip_udp(&raw) {
            Some(packet) => packet,
            None => {
                send(&mut raw, &address)?;
                return Ok(());
            }
        };
        let c2s = packet.is_c2s();
        let prefix = if c2s { 8 } else { 0 };
        if packet.off + prefix > packet.end {
            send(&mut raw, &address)?;
            return Ok(());
        }
        let segments = match kcp::segments(&raw[packet.off + prefix..packet.end]) {
            Some(segments) => segments,
            None => {
                send(&mut raw, &address)?;
                return Ok(());
            }
        };
        let remaining: usize = segments.iter().map(|segment| segment.data.len()).sum();
        if remaining == 0 {
            for segment in &segments {
                if !segment.data.is_empty() {
                    continue;
                }
                let key = ConvKey {
                    c2s,
                    flow: packet.flow.clone(),
                    conv: segment.conv,
                };
                let conv = self.convs.entry(key).or_insert_with(|| Conv::new(c2s));
                if let Err(error) =
                    conv.accept_empty(segment.sn, &mut self.packets, &mut self.state, send)
                {
                    report_degraded(&format!("{error:#}"));
                    conv.degrade(&mut self.packets, send)?;
                }
            }
            send(&mut raw, &address)?;
            return Ok(());
        }

        let packet_id = self.next_packet;
        self.next_packet = self.next_packet.wrapping_add(1);
        self.packets.insert(
            packet_id,
            RawPacket {
                raw,
                address,
                remaining,
                written: Vec::new(),
                held_since: Instant::now(),
            },
        );

        for segment in segments {
            let key = ConvKey {
                c2s,
                flow: packet.flow.clone(),
                conv: segment.conv,
            };
            let conv = self.convs.entry(key).or_insert_with(|| Conv::new(c2s));
            if segment.data.is_empty() {
                if let Err(error) =
                    conv.accept_empty(segment.sn, &mut self.packets, &mut self.state, send)
                {
                    report_degraded(&format!("{error:#}"));
                    conv.degrade(&mut self.packets, send)?;
                }
                continue;
            }
            let data_offset = packet.off + prefix + segment.offset + 24;
            let retry = Segment {
                packet_id,
                data_offset,
                sn: segment.sn,
                data: segment.data.clone(),
            };
            let first = Segment {
                packet_id,
                data_offset,
                sn: segment.sn,
                data: segment.data,
            };
            if let Err(error) = conv.accept(first, &mut self.packets, &mut self.state, send) {
                report_degraded(&format!("{error:#}"));
                conv.degrade(&mut self.packets, send)?;
                if self.packets.contains_key(&packet_id) {
                    conv.accept(retry, &mut self.packets, &mut self.state, send)?;
                }
            }
        }

        if let Some(packet) = self.packets.get(&packet_id)
            && packet.remaining == 0
            && let Some(mut packet) = self.packets.remove(&packet_id)
        {
            send(&mut packet.raw, &packet.address)?;
        }
        Ok(())
    }
}

pub fn run(stop: Arc<AtomicBool>, mut publish: impl FnMut(Export) -> Result<()>) -> Result<()> {
    let divert = Arc::new(WinDivert::open().context("opening WinDivert on UDP 32001")?);
    let collector = Arc::new(Mutex::new(Collector::new()));
    let failure = Arc::new(Mutex::new(None::<anyhow::Error>));
    let monitor = {
        let divert = Arc::clone(&divert);
        let stop = Arc::clone(&stop);
        let collector = Arc::clone(&collector);
        let failure = Arc::clone(&failure);
        thread::spawn(move || {
            while !stop.load(Ordering::Relaxed) {
                let mut send = |packet: &mut [u8], address: &Address| divert.send(packet, address);
                let released = collector
                    .lock()
                    .map_err(|_| anyhow!("listener state poisoned"))
                    .and_then(|mut collector| collector.release_stalled(MAX_HOLD, &mut send));
                if let Err(error) = released {
                    if let Ok(mut failure) = failure.lock() {
                        failure.get_or_insert(error);
                    }
                    stop.store(true, Ordering::Relaxed);
                    break;
                }
                thread::sleep(Duration::from_millis(100));
            }
            divert.shutdown();
        })
    };

    let packets = {
        let divert = Arc::clone(&divert);
        let stop = Arc::clone(&stop);
        let collector = Arc::clone(&collector);
        let failure = Arc::clone(&failure);
        thread::spawn(move || {
            if let Err(error) = run_loop(&divert, &stop, &collector)
                && let Ok(mut failure) = failure.lock()
            {
                failure.get_or_insert(error);
            }
            stop.store(true, Ordering::Relaxed);
            divert.shutdown();
        })
    };

    let mut result = publish_changes(&stop, &collector, &mut publish);
    stop.store(true, Ordering::Relaxed);
    divert.shutdown();
    let _ = packets.join();
    let _ = monitor.join();
    if let Some(error) = failure.lock().ok().and_then(|mut failure| failure.take()) {
        return Err(error);
    }
    if result.is_ok() {
        result = take_snapshot(&collector).and_then(|snapshot| match snapshot {
            Some(snapshot) => publish(snapshot),
            None => Ok(()),
        });
    }
    result
}

const PUBLISH_INTERVAL: Duration = Duration::from_millis(200);

fn take_snapshot(collector: &Mutex<Collector>) -> Result<Option<Export>> {
    let mut collector = collector
        .lock()
        .map_err(|_| anyhow!("listener state poisoned"))?;
    Ok(collector.take_dirty().then(|| collector.snapshot()))
}

fn publish_changes(
    stop: &AtomicBool,
    collector: &Mutex<Collector>,
    publish: &mut impl FnMut(Export) -> Result<()>,
) -> Result<()> {
    while !stop.load(Ordering::Relaxed) {
        if let Some(snapshot) = take_snapshot(collector)? {
            publish(snapshot)?;
        }
        thread::sleep(PUBLISH_INTERVAL);
    }
    Ok(())
}

fn run_loop(divert: &WinDivert, stop: &AtomicBool, collector: &Mutex<Collector>) -> Result<()> {
    let mut buffer = vec![0u8; 65535];
    while !stop.load(Ordering::Relaxed) {
        let mut address = Address::default();
        match divert.recv(&mut buffer, &mut address)? {
            Some(length) => {
                let raw = buffer[..length].to_vec();
                let mut collector = collector
                    .lock()
                    .map_err(|_| anyhow!("listener state poisoned"))?;
                let mut send = |packet: &mut [u8], address: &Address| divert.send(packet, address);
                collector.on_packet(raw, address, &mut send)?;
            }
            None => {
                if stop.load(Ordering::Relaxed) {
                    break;
                }
                thread::sleep(Duration::from_millis(10));
            }
        }
    }
    Ok(())
}

pub fn game_port() -> u16 {
    GAME_PORT
}

#[cfg(test)]
mod tests {
    use super::*;

    static LIVE_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

    #[test]
    fn weak_xor_round_trip() {
        let data = (0..100u8).collect::<Vec<_>>();
        assert_eq!(weak_xor(&weak_xor(&data)), data);
    }

    #[test]
    fn finds_embedded_public_key() {
        let key = [9u8; 32];
        let mut body = vec![0x08, 0x01];
        body.extend_from_slice(&[0xda, 0x02, 32]);
        body.extend_from_slice(&key);
        let (offset, length) = find_pb_field(&body, 43).unwrap();
        assert_eq!(length, 32);
        assert_eq!(&body[offset..offset + 32], &key);
    }

    #[test]
    fn empty_push_advances_the_sequence() {
        let body = sample_body();
        let mut frame = vec![0u8; 25];
        frame[..4].copy_from_slice(&((25 + body.len()) as u32).to_be_bytes());
        frame[5..7].copy_from_slice(&6517u16.to_be_bytes());
        frame.extend_from_slice(&body);
        let frame = weak_xor(&frame);
        let split = frame.len() / 2;

        let mut collector = Collector::new();
        let sent = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let sink = std::rc::Rc::clone(&sent);
        let mut send = move |raw: &mut [u8], _: &Address| {
            sink.borrow_mut().push(raw.to_vec());
            Ok(())
        };
        collector
            .on_packet(
                packet_for_dir(false, &frame[..split], 0),
                Address::default(),
                &mut send,
            )
            .unwrap();
        collector
            .on_packet(packet_for_dir(false, &[], 1), Address::default(), &mut send)
            .unwrap();
        collector
            .on_packet(
                packet_for_dir(false, &frame[split..], 2),
                Address::default(),
                &mut send,
            )
            .unwrap();
        drop(send);
        assert_eq!(sent.borrow().len(), 3);
        assert_eq!(collector.snapshot().promilia.pet_individuals.len(), 1);
    }

    #[test]
    fn reassembles_s2c_6517_into_the_bag() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/frames-6517.jsonl");
        let text = std::fs::read_to_string(path).unwrap();
        let (flags, body) = text
            .lines()
            .filter_map(|line| serde_json::from_str::<serde_json::Value>(line).ok())
            .find(|frame| frame["dir"] == "s2c" && frame["msg_id"] == 6517)
            .map(|frame| {
                (
                    frame["flags"].as_u64().unwrap() as u8,
                    hex::decode(frame["pt"].as_str().unwrap()).unwrap(),
                )
            })
            .expect("sample 6517 frame");
        assert_eq!(flags, 0);

        let mut frame = vec![0u8; 25];
        frame[..4].copy_from_slice(&((25 + body.len()) as u32).to_be_bytes());
        frame[5..7].copy_from_slice(&6517u16.to_be_bytes());
        frame.extend_from_slice(&body);
        let frame = weak_xor(&frame);

        let split = frame.len() / 2;
        let first = packet_for_dir(false, &frame[..split], 0);
        let second = packet_for_dir(false, &frame[split..], 1);
        let mut collector = Collector::new();
        let mut sent = Vec::new();
        let mut send = |raw: &mut [u8], _: &Address| {
            sent.push(raw.to_vec());
            Ok(())
        };
        collector
            .on_packet(first, Address::default(), &mut send)
            .unwrap();
        collector
            .on_packet(second, Address::default(), &mut send)
            .unwrap();
        drop(send);
        assert_eq!(sent.len(), 2);
        assert!(collector.take_dirty());
        let export = collector.snapshot();
        assert_eq!(export.promilia.pet_individuals.len(), 1);
        assert_eq!(export.promilia.pet_individuals[0].pet.config_id, 500098);
    }

    #[test]
    fn empty_placeholder_is_replaced_by_data() {
        let body = sample_body();
        let mut frame = vec![0u8; 25];
        frame[..4].copy_from_slice(&((25 + body.len()) as u32).to_be_bytes());
        frame[5..7].copy_from_slice(&6517u16.to_be_bytes());
        frame.extend_from_slice(&body);
        let frame = weak_xor(&frame);
        let split = frame.len() / 2;

        let mut collector = Collector::new();
        let sent = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let sink = std::rc::Rc::clone(&sent);
        let mut send = move |raw: &mut [u8], _: &Address| {
            sink.borrow_mut().push(raw.to_vec());
            Ok(())
        };
        collector
            .on_packet(packet_for_dir(false, &[], 1), Address::default(), &mut send)
            .unwrap();
        collector
            .on_packet(
                packet_for_dir(false, &frame[split..], 1),
                Address::default(),
                &mut send,
            )
            .unwrap();
        collector
            .on_packet(
                packet_for_dir(false, &frame[..split], 0),
                Address::default(),
                &mut send,
            )
            .unwrap();
        drop(send);
        assert_eq!(collector.snapshot().promilia.pet_individuals.len(), 1);
        assert_eq!(sent.borrow().len(), 3);
    }

    #[test]
    fn mid_session_stream_is_forwarded_untouched() {
        let mut collector = Collector::new();
        let mut sent = Vec::new();
        let mut send = |raw: &mut [u8], _: &Address| {
            sent.push(raw.to_vec());
            Ok(())
        };
        let packets = [
            packet_for_dir(false, b"\xff\xff\xff\xffmid-frame", 500),
            packet_for_dir(false, b"older", 499),
            packet_for_dir(false, &[], 501),
            packet_for_dir(true, b"client", 900),
        ];
        for packet in &packets {
            collector
                .on_packet(packet.clone(), Address::default(), &mut send)
                .unwrap();
        }
        drop(send);
        assert_eq!(sent, packets);
        assert!(collector.packets.is_empty());
    }

    #[test]
    fn old_retransmission_is_forwarded_untouched() {
        let mut collector = Collector::new();
        let mut sent = Vec::new();
        let mut send = |raw: &mut [u8], _: &Address| {
            sent.push(raw.to_vec());
            Ok(())
        };
        let body = sample_body();
        let frame = weak_frame(MSG_PET_INFO_SYNC, 0, &body);
        collector
            .on_packet(
                packet_for_dir(false, &frame, 0),
                Address::default(),
                &mut send,
            )
            .unwrap();
        for conv in collector.convs.values_mut() {
            conv.cache.clear();
        }
        let old = packet_for_dir(false, &frame, 0);
        collector
            .on_packet(old.clone(), Address::default(), &mut send)
            .unwrap();
        drop(send);
        assert_eq!(sent.last(), Some(&old));
        assert_eq!(collector.snapshot().promilia.pet_individuals.len(), 1);
    }

    #[test]
    fn pending_sequence_conflict_degrades_only_that_stream() {
        let mut collector = Collector::new();
        let (sent, mut send) = recording_sink();
        let held = packet_for_dir(false, b"a", 1);
        let conflict = packet_for_dir(false, b"b", 1);
        for packet in [&held, &conflict] {
            collector
                .on_packet(packet.clone(), Address::default(), &mut send)
                .unwrap();
        }
        assert_eq!(*sent.borrow(), [held, conflict]);
        assert!(collector.packets.is_empty());

        let frame = weak_frame(MSG_PET_INFO_SYNC, 0, &sample_body());
        collector
            .on_packet(
                packet_for_dir(true, &frame, 0),
                Address::default(),
                &mut send,
            )
            .unwrap();
    }

    type Sent = std::rc::Rc<std::cell::RefCell<Vec<Vec<u8>>>>;

    fn recording_sink() -> (Sent, impl FnMut(&mut [u8], &Address) -> Result<()>) {
        let sent = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let sink = std::rc::Rc::clone(&sent);
        (sent, move |raw: &mut [u8], _: &Address| {
            sink.borrow_mut().push(raw.to_vec());
            Ok(())
        })
    }

    #[test]
    fn rewritten_stream_keeps_waiting_through_a_stall() {
        use x25519_dalek::{PublicKey, StaticSecret};
        let client = PublicKey::from(&StaticSecret::from([3u8; 32]));
        let enter = weak_frame(MSG_ENTER, 0, &field_bytes(43, client.as_bytes()));
        let mut collector = Collector::new();
        let (sent, mut send) = recording_sink();
        collector
            .on_packet(
                packet_for_dir(true, &enter, 0),
                Address::default(),
                &mut send,
            )
            .unwrap();
        assert_eq!(sent.borrow().len(), 1, "patched enter request forwarded");
        let frame = weak_frame(0x1234, 0, b"payload bytes for the split frame");
        let (head, tail) = frame.split_at(frame.len() / 2);
        collector
            .on_packet(packet_for_dir(true, tail, 2), Address::default(), &mut send)
            .unwrap();
        collector
            .release_stalled(Duration::ZERO, &mut send)
            .unwrap();
        assert_eq!(sent.borrow().len(), 1, "a rewritten stream must not go raw");
        collector
            .on_packet(packet_for_dir(true, head, 1), Address::default(), &mut send)
            .unwrap();
        assert_eq!(sent.borrow().len(), 3);
        assert!(collector.packets.is_empty());
        assert!(collector.convs.values().all(|conv| !conv.passthrough));
    }

    #[test]
    fn failure_mid_buffer_keeps_the_rewritten_prefix() {
        use x25519_dalek::{PublicKey, StaticSecret};
        let client = PublicKey::from(&StaticSecret::from([5u8; 32]));
        let enter = weak_frame(MSG_ENTER, 0, &field_bytes(43, client.as_bytes()));
        let split = enter.len() - 10;
        let garbage = b"\x00\x00\x00\x01junk";
        let mut second = enter[split..].to_vec();
        second.extend_from_slice(garbage);

        let mut collector = Collector::new();
        let (sent, mut send) = recording_sink();
        collector
            .on_packet(
                packet_for_dir(true, &enter[..split], 0),
                Address::default(),
                &mut send,
            )
            .unwrap();
        collector
            .on_packet(
                packet_for_dir(true, &second, 1),
                Address::default(),
                &mut send,
            )
            .unwrap();
        let sent = sent.borrow();
        assert_eq!(sent.len(), 2);
        let mut stream = extract_frame(&sent[0], true);
        stream.extend_from_slice(&extract_frame(&sent[1], true));
        let (patched, rest) = stream.split_at(enter.len());
        assert_eq!(rest, garbage);
        let plain = weak_xor(patched);
        let (offset, length) = find_pb_field(&plain[25..], 43).unwrap();
        assert_eq!(length, 32);
        assert_ne!(&plain[25 + offset..25 + offset + 32], client.as_bytes());
        assert_ne!(patched, &enter[..]);
    }

    #[test]
    fn broken_stream_does_not_stop_the_listener() {
        let mut collector = Collector::new();
        let mut sent = Vec::new();
        let mut send = |raw: &mut [u8], _: &Address| {
            sent.push(raw.to_vec());
            Ok(())
        };
        let bad = packet_for_dir(false, b"\x00\x00\x00\x01garbage", 0);
        collector
            .on_packet(bad.clone(), Address::default(), &mut send)
            .unwrap();
        let later = packet_for_dir(false, b"more", 1);
        collector
            .on_packet(later.clone(), Address::default(), &mut send)
            .unwrap();
        drop(send);
        assert_eq!(sent, [bad, later]);
        assert!(collector.packets.is_empty());
    }

    #[test]
    fn stalled_gap_is_released_instead_of_held() {
        let mut collector = Collector::new();
        let (sent, mut send) = recording_sink();
        let held = packet_for_dir(false, b"held", 5);
        collector
            .on_packet(held.clone(), Address::default(), &mut send)
            .unwrap();
        assert!(sent.borrow().is_empty());
        collector
            .release_stalled(Duration::from_secs(60), &mut send)
            .unwrap();
        assert!(sent.borrow().is_empty(), "released before the hold limit");
        collector
            .release_stalled(Duration::ZERO, &mut send)
            .unwrap();
        assert_eq!(*sent.borrow(), std::slice::from_ref(&held));
        assert!(collector.packets.is_empty());

        let next = packet_for_dir(false, b"next", 6);
        collector
            .on_packet(next.clone(), Address::default(), &mut send)
            .unwrap();
        assert_eq!(*sent.borrow(), [held, next]);
    }

    #[test]
    fn accepts_reordered_initial_segments() {
        let body = sample_body();
        let mut frame = vec![0u8; 25];
        frame[..4].copy_from_slice(&((25 + body.len()) as u32).to_be_bytes());
        frame[5..7].copy_from_slice(&6517u16.to_be_bytes());
        frame.extend_from_slice(&body);
        let frame = weak_xor(&frame);
        let split = frame.len() / 2;

        let mut collector = Collector::new();
        let sent = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let sink = std::rc::Rc::clone(&sent);
        let mut send = move |raw: &mut [u8], _: &Address| {
            sink.borrow_mut().push(raw.to_vec());
            Ok(())
        };
        collector
            .on_packet(
                packet_for_dir(false, &frame[split..], 1),
                Address::default(),
                &mut send,
            )
            .unwrap();
        assert!(sent.borrow().is_empty());
        collector
            .on_packet(
                packet_for_dir(false, &frame[..split], 0),
                Address::default(),
                &mut send,
            )
            .unwrap();
        assert_eq!(sent.borrow().len(), 2);
        assert_eq!(collector.snapshot().promilia.pet_individuals.len(), 1);
    }

    #[test]
    fn handshake_and_gcm_relay_end_to_end() {
        use x25519_dalek::{PublicKey, StaticSecret};

        let client_secret = StaticSecret::from(std::array::from_fn(|i| (i + 100) as u8));
        let server_secret = StaticSecret::from(std::array::from_fn(|i| (i + 140) as u8));
        let client_public = PublicKey::from(&client_secret);
        let server_public = PublicKey::from(&server_secret);

        let mut collector = Collector::new();
        let sent = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let sink = std::rc::Rc::clone(&sent);
        let mut send = move |raw: &mut [u8], _: &Address| {
            sink.borrow_mut().push(raw.to_vec());
            Ok(())
        };

        let enter = weak_frame(MSG_ENTER, 0, &field_bytes(43, client_public.as_bytes()));
        collector
            .on_packet(
                packet_for_dir(true, &enter, 0),
                Address::default(),
                &mut send,
            )
            .unwrap();
        let patched_enter = extract_frame(&sent.borrow_mut().pop().expect("enter output"), true);
        let plain_enter = weak_xor(&patched_enter);
        let (offset, length) = find_pb_field(&plain_enter[25..], 43).unwrap();
        assert_eq!(length, 32);
        let mut collector_public = [0u8; 32];
        collector_public.copy_from_slice(&plain_enter[25 + offset..25 + offset + 32]);
        let collector_public = PublicKey::from(collector_public);

        let enter_response =
            weak_frame(MSG_ENTER_RESP, 0, &field_bytes(7, server_public.as_bytes()));
        collector
            .on_packet(
                packet_for_dir(false, &enter_response, 0),
                Address::default(),
                &mut send,
            )
            .unwrap();
        let patched_response =
            extract_frame(&sent.borrow_mut().pop().expect("response output"), false);
        let plain_response = weak_xor(&patched_response);
        let (offset, length) = find_pb_field(&plain_response[25..], 7).unwrap();
        assert_eq!(length, 32);
        assert_eq!(
            &plain_response[25 + offset..25 + offset + 32],
            collector_public.as_bytes()
        );

        let shared_cli = client_secret.diffie_hellman(&collector_public).to_bytes();
        let shared_srv = server_secret.diffie_hellman(&collector_public).to_bytes();
        let keys = session::derive(
            &shared_cli,
            &shared_srv,
            collector_public.as_bytes(),
            client_public.as_bytes(),
            server_public.as_bytes(),
        );

        let body = sample_body();
        let mut header = vec![0u8; 25];
        header[..4].copy_from_slice(&((25 + 8 + body.len() + 16) as u32).to_be_bytes());
        header[4] = 4;
        header[5..7].copy_from_slice(&MSG_PET_INFO_SYNC.to_be_bytes());
        let header: [u8; 25] = header.try_into().unwrap();
        let encrypted = session::encrypt(&keys.srv.s2c, &header, 1, &body).unwrap();
        sent.borrow_mut().clear();
        collector
            .on_packet(
                packet_for_dir(false, &encrypted, 1),
                Address::default(),
                &mut send,
            )
            .unwrap();
        let forwarded = extract_frame(&sent.borrow_mut().pop().expect("relayed 6517"), false);
        let frame = GcmFrame::split(&forwarded).unwrap();
        assert_eq!(session::decrypt(&keys.cli.s2c, &frame).unwrap(), body);
        assert!(collector.take_dirty());
        let export = collector.snapshot();
        assert_eq!(export.promilia.pet_individuals.len(), 1);
        assert_eq!(export.promilia.pet_individuals[0].pet.config_id, 500098);
    }

    #[test]
    #[ignore = "requires an elevated process, WinDivert, and a local UDP port"]
    fn live_captures_local_udp_6517() {
        let _guard = LIVE_LOCK.lock().unwrap();
        use std::net::UdpSocket;
        use std::sync::mpsc;

        let receiver = UdpSocket::bind("127.0.0.1:50000").unwrap();
        receiver
            .set_read_timeout(Some(Duration::from_secs(2)))
            .unwrap();
        let sender = UdpSocket::bind("127.0.0.1:32001").unwrap();

        let stop = Arc::new(AtomicBool::new(false));
        let (sender_channel, receiver_channel) = mpsc::channel();
        let worker = {
            let stop = Arc::clone(&stop);
            thread::spawn(move || {
                run(stop, |export| {
                    let _ = sender_channel.send(export);
                    Ok(())
                })
            })
        };
        thread::sleep(Duration::from_millis(400));

        let frame = weak_frame(MSG_PET_INFO_SYNC, 0, &sample_body());
        sender
            .send_to(&kcp_payload(&frame, 0), "127.0.0.1:50000")
            .unwrap();

        let export = receiver_channel
            .recv_timeout(Duration::from_secs(5))
            .expect("listener published a bag");
        assert_eq!(export.promilia.pet_individuals.len(), 1);
        stop.store(true, Ordering::Relaxed);
        worker.join().unwrap().unwrap();
    }

    #[test]
    #[ignore = "requires an elevated process, WinDivert, and local UDP ports"]
    fn live_patches_c2s_enter_request() {
        let _guard = LIVE_LOCK.lock().unwrap();
        use std::net::UdpSocket;
        use x25519_dalek::{PublicKey, StaticSecret};

        let server = UdpSocket::bind("127.0.0.1:32001").unwrap();
        server
            .set_read_timeout(Some(Duration::from_secs(3)))
            .unwrap();
        let client = UdpSocket::bind("127.0.0.1:40000").unwrap();
        let client_secret = StaticSecret::from(std::array::from_fn(|i| (i + 7) as u8));
        let client_public = PublicKey::from(&client_secret);

        let stop = Arc::new(AtomicBool::new(false));
        let worker = {
            let stop = Arc::clone(&stop);
            thread::spawn(move || run(stop, |_| Ok(())))
        };
        thread::sleep(Duration::from_millis(400));

        let frame = weak_frame(MSG_ENTER, 0, &field_bytes(43, client_public.as_bytes()));
        let mut payload = vec![0u8; 8];
        payload.extend_from_slice(&kcp_payload(&frame, 0));
        client.send_to(&payload, "127.0.0.1:32001").unwrap();

        let mut buffer = vec![0u8; 4096];
        let (length, _) = server.recv_from(&mut buffer).expect("patched c2s packet");
        let kcp = &buffer[8..length];
        assert_eq!(kcp[4], 81);
        let klen = u32::from_le_bytes(kcp[20..24].try_into().unwrap()) as usize;
        let patched = weak_xor(&kcp[24..24 + klen]);
        let (offset, field_len) = find_pb_field(&patched[25..], 43).unwrap();
        assert_eq!(field_len, 32);
        assert_ne!(
            &patched[25 + offset..25 + offset + 32],
            client_public.as_bytes()
        );

        server
            .set_read_timeout(Some(Duration::from_millis(500)))
            .unwrap();
        let mut extra = 0usize;
        while server.recv_from(&mut buffer).is_ok() {
            extra += 1;
        }
        assert_eq!(extra, 0, "listener re-forwarded its own patched packet");

        stop.store(true, Ordering::Relaxed);
        worker.join().unwrap().unwrap();
    }

    fn kcp_payload(payload: &[u8], sn: u32) -> Vec<u8> {
        let mut kcp = vec![0u8; 24 + payload.len()];
        kcp[..4].copy_from_slice(&7u32.to_le_bytes());
        kcp[4] = 81;
        kcp[6..8].copy_from_slice(&128u16.to_le_bytes());
        kcp[8..12].copy_from_slice(&1u32.to_le_bytes());
        kcp[12..16].copy_from_slice(&sn.to_le_bytes());
        kcp[20..24].copy_from_slice(&(payload.len() as u32).to_le_bytes());
        kcp[24..].copy_from_slice(payload);
        kcp
    }

    fn packet_for_dir(c2s: bool, payload: &[u8], sn: u32) -> Vec<u8> {
        let prefix = if c2s { 8 } else { 0 };
        let kcp_len = 24 + payload.len();
        let udp_len = 8 + prefix + kcp_len;
        let total = 20 + udp_len;
        let mut packet = vec![0u8; total];
        packet[0] = 0x45;
        packet[2..4].copy_from_slice(&(total as u16).to_be_bytes());
        packet[8] = 64;
        packet[9] = 17;
        packet[12..16].copy_from_slice(&[192, 0, 2, 1]);
        packet[16..20].copy_from_slice(&[192, 0, 2, 2]);
        let (sport, dport) = if c2s {
            (50000u16, 32001u16)
        } else {
            (32001u16, 50000u16)
        };
        packet[20..22].copy_from_slice(&sport.to_be_bytes());
        packet[22..24].copy_from_slice(&dport.to_be_bytes());
        packet[24..26].copy_from_slice(&(udp_len as u16).to_be_bytes());
        let kcp = &mut packet[28 + prefix..];
        kcp[..4].copy_from_slice(&7u32.to_le_bytes());
        kcp[4] = 81;
        kcp[6..8].copy_from_slice(&128u16.to_le_bytes());
        kcp[8..12].copy_from_slice(&1u32.to_le_bytes());
        kcp[12..16].copy_from_slice(&sn.to_le_bytes());
        kcp[20..24].copy_from_slice(&(payload.len() as u32).to_le_bytes());
        kcp[24..].copy_from_slice(payload);
        packet
    }

    fn extract_frame(packet: &[u8], c2s: bool) -> Vec<u8> {
        let offset = if c2s { 60 } else { 52 };
        packet[offset..].to_vec()
    }

    fn weak_frame(msg: u16, flags: u8, body: &[u8]) -> Vec<u8> {
        let mut frame = vec![0u8; 25];
        frame[..4].copy_from_slice(&((25 + body.len()) as u32).to_be_bytes());
        frame[4] = flags;
        frame[5..7].copy_from_slice(&msg.to_be_bytes());
        frame.extend_from_slice(body);
        if flags & 4 == 0 {
            weak_xor(&frame)
        } else {
            frame
        }
    }

    fn field_bytes(field: u64, value: &[u8]) -> Vec<u8> {
        let key = (field << 3) | 2;
        let mut out = Vec::new();
        let mut v = key;
        while v >= 0x80 {
            out.push((v as u8) | 0x80);
            v >>= 7;
        }
        out.push(v as u8);
        let mut length = value.len() as u64;
        while length >= 0x80 {
            out.push((length as u8) | 0x80);
            length >>= 7;
        }
        out.push(length as u8);
        out.extend_from_slice(value);
        out
    }

    fn sample_body() -> Vec<u8> {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/frames-6517.jsonl");
        let text = std::fs::read_to_string(path).unwrap();
        text.lines()
            .filter_map(|line| serde_json::from_str::<serde_json::Value>(line).ok())
            .find(|frame| frame["dir"] == "s2c" && frame["msg_id"] == 6517)
            .map(|frame| hex::decode(frame["pt"].as_str().unwrap()).unwrap())
            .expect("sample 6517 frame")
    }
}
