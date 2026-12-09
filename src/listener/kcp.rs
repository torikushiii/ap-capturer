#[derive(Clone, Debug, PartialEq)]
pub struct KcpSegment {
    pub offset: usize,
    pub conv: u32,
    pub cmd: u8,
    pub sn: u32,
    pub data: Vec<u8>,
}

pub fn segments(payload: &[u8]) -> Option<Vec<KcpSegment>> {
    let mut offset = 0usize;
    let mut out = Vec::new();
    while offset + 24 <= payload.len() {
        let conv = u32::from_le_bytes(payload[offset..offset + 4].try_into().ok()?);
        let cmd = payload[offset + 4];
        let _frg = payload[offset + 5];
        let _wnd = u16::from_le_bytes(payload[offset + 6..offset + 8].try_into().ok()?);
        let _ts = u32::from_le_bytes(payload[offset + 8..offset + 12].try_into().ok()?);
        let sn = u32::from_le_bytes(payload[offset + 12..offset + 16].try_into().ok()?);
        let _una = u32::from_le_bytes(payload[offset + 16..offset + 20].try_into().ok()?);
        let len = u32::from_le_bytes(payload[offset + 20..offset + 24].try_into().ok()?) as usize;
        if !matches!(cmd, 81..=84) || len > payload.len() - offset - 24 {
            return None;
        }
        if cmd != 81 && len != 0 {
            return None;
        }
        if cmd == 81 {
            out.push(KcpSegment {
                offset,
                conv,
                cmd,
                sn,
                data: payload[offset + 24..offset + 24 + len].to_vec(),
            });
        }
        offset += 24 + len;
    }
    (offset == payload.len()).then_some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_one_push() {
        let mut kcp = Vec::new();
        kcp.extend_from_slice(&7u32.to_le_bytes());
        kcp.push(81);
        kcp.push(0);
        kcp.extend_from_slice(&128u16.to_le_bytes());
        kcp.extend_from_slice(&1u32.to_le_bytes());
        kcp.extend_from_slice(&9u32.to_le_bytes());
        kcp.extend_from_slice(&0u32.to_le_bytes());
        kcp.extend_from_slice(&3u32.to_le_bytes());
        kcp.extend_from_slice(b"abc");
        let parsed = segments(&kcp).unwrap();
        assert_eq!(parsed.len(), 1);
        assert_eq!(parsed[0].sn, 9);
        assert_eq!(parsed[0].data, b"abc");
        assert_eq!(segments(&kcp[..kcp.len() - 1]), None);
    }
}
