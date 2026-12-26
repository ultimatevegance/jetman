use jetman_core::{WsDirection, WsFrame, WsOpcode};
use jiff::Timestamp;

const MAX_INLINE_FRAME_TEXT: usize = 16 * 1024;

/// Incremental RFC 6455 WebSocket frame parser used as a non-intrusive passive tap
/// on proxied WS and decrypted WSS streams.
#[derive(Debug, Default)]
pub struct WsFrameParser {
    buf: Vec<u8>,
}

impl WsFrameParser {
    pub fn push_bytes(
        &mut self,
        chunk: &[u8],
        direction: WsDirection,
        next_index: &mut usize,
    ) -> Vec<WsFrame> {
        self.buf.extend_from_slice(chunk);
        let mut out = Vec::new();
        while let Some(frame) = self.try_parse_one(direction, next_index) {
            out.push(frame);
        }
        // Guard against unbounded growth on malformed streams
        if self.buf.len() > 8 * 1024 * 1024 {
            self.buf.clear();
        }
        out
    }

    fn try_parse_one(&mut self, direction: WsDirection, next_index: &mut usize) -> Option<WsFrame> {
        if self.buf.len() < 2 {
            return None;
        }
        let b0 = self.buf[0];
        let b1 = self.buf[1];
        let opcode_raw = b0 & 0x0f;
        let masked = (b1 & 0x80) != 0;
        let len_code = (b1 & 0x7f) as usize;

        let mut offset = 2usize;
        let payload_len: usize = match len_code {
            0..=125 => len_code,
            126 => {
                if self.buf.len() < offset + 2 {
                    return None;
                }
                let len = u16::from_be_bytes([self.buf[offset], self.buf[offset + 1]]) as usize;
                offset += 2;
                len
            }
            _ => {
                if self.buf.len() < offset + 8 {
                    return None;
                }
                let len = u64::from_be_bytes([
                    self.buf[offset],
                    self.buf[offset + 1],
                    self.buf[offset + 2],
                    self.buf[offset + 3],
                    self.buf[offset + 4],
                    self.buf[offset + 5],
                    self.buf[offset + 6],
                    self.buf[offset + 7],
                ]) as usize;
                offset += 8;
                len
            }
        };

        let mask_key = if masked {
            if self.buf.len() < offset + 4 {
                return None;
            }
            let key = [
                self.buf[offset],
                self.buf[offset + 1],
                self.buf[offset + 2],
                self.buf[offset + 3],
            ];
            offset += 4;
            Some(key)
        } else {
            None
        };

        let total_frame = offset.checked_add(payload_len)?;
        if self.buf.len() < total_frame {
            return None;
        }

        let mut payload = self.buf[offset..total_frame].to_vec();
        self.buf.drain(..total_frame);

        if let Some(mask) = mask_key {
            for (i, byte) in payload.iter_mut().enumerate() {
                *byte ^= mask[i % 4];
            }
        }

        let opcode = match opcode_raw {
            0x0 => WsOpcode::Continuation,
            0x1 => WsOpcode::Text,
            0x2 => WsOpcode::Binary,
            0x8 => WsOpcode::Close,
            0x9 => WsOpcode::Ping,
            0xA => WsOpcode::Pong,
            _ => WsOpcode::Binary,
        };

        let payload_text = match opcode {
            WsOpcode::Text | WsOpcode::Continuation => {
                let slice = &payload[..payload.len().min(MAX_INLINE_FRAME_TEXT)];
                Some(String::from_utf8_lossy(slice).into_owned())
            }
            WsOpcode::Close if payload.len() >= 2 => {
                let code = u16::from_be_bytes([payload[0], payload[1]]);
                let reason = String::from_utf8_lossy(&payload[2..]);
                Some(if reason.is_empty() {
                    format!("Close ({code})")
                } else {
                    format!("Close ({code}): {reason}")
                })
            }
            WsOpcode::Ping | WsOpcode::Pong => {
                if payload.is_empty() {
                    None
                } else {
                    Some(String::from_utf8_lossy(&payload).into_owned())
                }
            }
            _ => None,
        };

        let idx = *next_index;
        *next_index += 1;
        Some(WsFrame {
            index: idx,
            timestamp: Timestamp::now(),
            direction,
            opcode,
            size: payload_len,
            payload_text,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_masked_client_and_unmasked_server_frames() {
        let mut parser = WsFrameParser::default();
        let mut next = 1usize;

        // Masked client text frame: "hello"
        let mask = [0x37, 0xfa, 0x21, 0x3d];
        let plain = b"hello";
        let mut raw = vec![0x81, 0x80 | (plain.len() as u8)];
        raw.extend_from_slice(&mask);
        for (i, &b) in plain.iter().enumerate() {
            raw.push(b ^ mask[i % 4]);
        }
        let frames = parser.push_bytes(&raw, WsDirection::ClientToServer, &mut next);
        assert_eq!(frames.len(), 1);
        assert_eq!(frames[0].opcode, WsOpcode::Text);
        assert_eq!(frames[0].payload_text.as_deref(), Some("hello"));
        assert_eq!(frames[0].direction, WsDirection::ClientToServer);

        // Unmasked server text frame split across two TCP reads
        let msg = br#"{"event":"tick"}"#;
        let mut srv = vec![0x81, msg.len() as u8];
        srv.extend_from_slice(msg);
        assert!(
            parser
                .push_bytes(&srv[..5], WsDirection::ServerToClient, &mut next)
                .is_empty()
        );
        let frames2 = parser.push_bytes(&srv[5..], WsDirection::ServerToClient, &mut next);
        assert_eq!(frames2.len(), 1);
        assert_eq!(
            frames2[0].payload_text.as_deref(),
            Some(r#"{"event":"tick"}"#)
        );
        assert_eq!(frames2[0].index, 2);
    }
}
