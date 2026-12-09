pub const GAME_PORT: u16 = 32001;

#[derive(Clone, Debug)]
pub struct UdpPacket {
    pub off: usize,
    pub end: usize,
    pub dport: u16,
    pub flow: Vec<u8>,
}

impl UdpPacket {
    pub fn is_c2s(&self) -> bool {
        self.dport == GAME_PORT
    }
}

pub fn parse_ip_udp(pkt: &[u8]) -> Option<UdpPacket> {
    if pkt.len() < 20 {
        return None;
    }
    let version = pkt[0] >> 4;
    let (udp_off, flow_prefix): (usize, &[u8]) = match version {
        4 => {
            let header = ((pkt[0] & 0x0f) as usize) * 4;
            if header < 20 || pkt.len() < header + 8 {
                return None;
            }
            let total = u16::from_be_bytes([pkt[2], pkt[3]]) as usize;
            let fragment = u16::from_be_bytes([pkt[6], pkt[7]]);
            if total != pkt.len() || fragment & 0x3fff != 0 || pkt[9] != 17 {
                return None;
            }
            (header, &pkt[12..20])
        }
        6 => {
            if pkt.len() < 48 {
                return None;
            }
            let payload_len = u16::from_be_bytes([pkt[4], pkt[5]]) as usize;
            if payload_len != pkt.len() - 40 {
                return None;
            }
            let mut next = pkt[6];
            let mut offset = 40usize;
            for _ in 0..16 {
                if next == 17 {
                    break;
                }
                if !matches!(next, 0 | 43 | 60) || offset + 2 > pkt.len() {
                    return None;
                }
                let length = (pkt[offset + 1] as usize + 1) * 8;
                if offset + length > pkt.len() {
                    return None;
                }
                next = pkt[offset];
                offset += length;
            }
            if next != 17 || offset + 8 > pkt.len() {
                return None;
            }
            (offset, &pkt[8..40])
        }
        _ => return None,
    };

    if udp_off + 8 > pkt.len() {
        return None;
    }
    let sport = u16::from_be_bytes([pkt[udp_off], pkt[udp_off + 1]]);
    let dport = u16::from_be_bytes([pkt[udp_off + 2], pkt[udp_off + 3]]);
    let ulen = u16::from_be_bytes([pkt[udp_off + 4], pkt[udp_off + 5]]) as usize;
    if ulen < 8 || udp_off + ulen != pkt.len() {
        return None;
    }

    let mut flow = Vec::with_capacity(1 + flow_prefix.len() + 4);
    flow.push(version);
    flow.extend_from_slice(flow_prefix);
    flow.extend_from_slice(&sport.to_be_bytes());
    flow.extend_from_slice(&dport.to_be_bytes());

    Some(UdpPacket {
        off: udp_off + 8,
        end: udp_off + ulen,
        dport,
        flow,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_ipv4_udp() {
        let mut packet = vec![0u8; 20 + 8 + 4];
        packet[0] = 0x45;
        packet[9] = 17;
        packet[12..16].copy_from_slice(&[192, 0, 2, 1]);
        packet[16..20].copy_from_slice(&[192, 0, 2, 2]);
        let total = packet.len() as u16;
        packet[2..4].copy_from_slice(&total.to_be_bytes());
        packet[20..22].copy_from_slice(&12345u16.to_be_bytes());
        packet[22..24].copy_from_slice(&GAME_PORT.to_be_bytes());
        packet[24..26].copy_from_slice(&12u16.to_be_bytes());
        let parsed = parse_ip_udp(&packet).unwrap();
        assert_eq!(parsed.off, 28);
        assert_eq!(parsed.end, packet.len());
        assert!(parsed.is_c2s());
        assert_eq!(parsed.flow.len(), 1 + 8 + 4);
    }

    #[test]
    fn rejects_bad_udp_length() {
        let mut packet = vec![0u8; 28];
        packet[0] = 0x45;
        packet[9] = 17;
        packet[2..4].copy_from_slice(&28u16.to_be_bytes());
        packet[24..26].copy_from_slice(&7u16.to_be_bytes());
        assert!(parse_ip_udp(&packet).is_none());
    }
}
