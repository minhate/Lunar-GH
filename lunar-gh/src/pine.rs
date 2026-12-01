//! PCSX2 PINE TCP IPC client (`127.0.0.1:28011`) with single-packet batching.
//! Allows Lua 5.4 mods to read and write EE RAM at 30-60 Hz.

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::time::Duration;

pub const DEFAULT_PINE_PORT: u16 = 28011;

const MSG_READ8: u8 = 0x00;
const MSG_READ16: u8 = 0x01;
const MSG_READ32: u8 = 0x02;
const MSG_READ64: u8 = 0x03;
const MSG_WRITE8: u8 = 0x04;
const MSG_WRITE16: u8 = 0x05;
const MSG_WRITE32: u8 = 0x06;
const MSG_WRITE64: u8 = 0x07;
const MSG_STATUS: u8 = 0x0F;

const IPC_OK: u8 = 0x00;

/// One batched PINE command packet (multiple reads/writes in a single TCP round-trip).
#[derive(Default)]
pub struct PineBatch {
    body: Vec<u8>,
    expected_reply_bytes: usize,
}

impl PineBatch {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn is_empty(&self) -> bool {
        self.body.is_empty()
    }

    pub fn read_u8(&mut self, addr: u32) -> usize {
        let off = self.expected_reply_bytes;
        self.body.push(MSG_READ8);
        self.body.extend_from_slice(&addr.to_le_bytes());
        self.expected_reply_bytes += 1;
        off
    }

    pub fn read_u16(&mut self, addr: u32) -> usize {
        let off = self.expected_reply_bytes;
        self.body.push(MSG_READ16);
        self.body.extend_from_slice(&addr.to_le_bytes());
        self.expected_reply_bytes += 2;
        off
    }

    pub fn read_u32(&mut self, addr: u32) -> usize {
        let off = self.expected_reply_bytes;
        self.body.push(MSG_READ32);
        self.body.extend_from_slice(&addr.to_le_bytes());
        self.expected_reply_bytes += 4;
        off
    }

    pub fn read_u64(&mut self, addr: u32) -> usize {
        let off = self.expected_reply_bytes;
        self.body.push(MSG_READ64);
        self.body.extend_from_slice(&addr.to_le_bytes());
        self.expected_reply_bytes += 8;
        off
    }

    pub fn read_bytes(&mut self, addr: u32, len: usize) -> usize {
        let off = self.expected_reply_bytes;
        let mut i = 0usize;
        while i + 8 <= len {
            self.read_u64(addr + i as u32);
            i += 8;
        }
        while i + 4 <= len {
            self.read_u32(addr + i as u32);
            i += 4;
        }
        while i < len {
            self.read_u8(addr + i as u32);
            i += 1;
        }
        off
    }

    pub fn write_u8(&mut self, addr: u32, val: u8) {
        self.body.push(MSG_WRITE8);
        self.body.extend_from_slice(&addr.to_le_bytes());
        self.body.push(val);
    }

    pub fn write_u16(&mut self, addr: u32, val: u16) {
        self.body.push(MSG_WRITE16);
        self.body.extend_from_slice(&addr.to_le_bytes());
        self.body.extend_from_slice(&val.to_le_bytes());
    }

    pub fn write_u32(&mut self, addr: u32, val: u32) {
        self.body.push(MSG_WRITE32);
        self.body.extend_from_slice(&addr.to_le_bytes());
        self.body.extend_from_slice(&val.to_le_bytes());
    }

    pub fn write_u64(&mut self, addr: u32, val: u64) {
        self.body.push(MSG_WRITE64);
        self.body.extend_from_slice(&addr.to_le_bytes());
        self.body.extend_from_slice(&val.to_le_bytes());
    }

    pub fn write_bytes(&mut self, addr: u32, data: &[u8]) {
        let mut i = 0usize;
        while i + 8 <= data.len() {
            let v = u64::from_le_bytes(data[i..i + 8].try_into().unwrap());
            self.write_u64(addr + i as u32, v);
            i += 8;
        }
        while i + 4 <= data.len() {
            let v = u32::from_le_bytes(data[i..i + 4].try_into().unwrap());
            self.write_u32(addr + i as u32, v);
            i += 4;
        }
        while i < data.len() {
            self.write_u8(addr + i as u32, data[i]);
            i += 1;
        }
    }
}

pub struct PineClient {
    port: u16,
    stream: Option<TcpStream>,
}

impl PineClient {
    pub fn new(port: u16) -> Self {
        Self { port, stream: None }
    }

    pub fn is_connected(&self) -> bool {
        self.stream.is_some()
    }

    pub fn disconnect(&mut self) {
        self.stream = None;
    }

    pub fn connect(&mut self) -> Result<(), String> {
        if self.stream.is_some() {
            return Ok(());
        }
        let addr: SocketAddr = ([127, 0, 0, 1], self.port).into();
        let stream = TcpStream::connect_timeout(&addr, Duration::from_millis(50))
            .map_err(|e| format!("PINE connect 127.0.0.1:{}: {}", self.port, e))?;
        let _ = stream.set_nodelay(true);
        let _ = stream.set_read_timeout(Some(Duration::from_millis(120)));
        let _ = stream.set_write_timeout(Some(Duration::from_millis(120)));
        self.stream = Some(stream);
        Ok(())
    }

    pub fn exec(&mut self, batch: &PineBatch) -> Result<Vec<u8>, String> {
        if batch.is_empty() {
            return Ok(Vec::new());
        }
        if self.stream.is_none() {
            self.connect()?;
        }
        let total_len = (4 + batch.body.len()) as u32;
        let mut pkt = Vec::with_capacity(total_len as usize);
        pkt.extend_from_slice(&total_len.to_le_bytes());
        pkt.extend_from_slice(&batch.body);

        let mut drop_conn = false;
        let res = (|| -> Result<Vec<u8>, String> {
            let s = self.stream.as_mut().ok_or("PINE not connected")?;
            if let Err(e) = s.write_all(&pkt) {
                drop_conn = true;
                return Err(e.to_string());
            }

            let mut hdr = [0u8; 5];
            if let Err(e) = s.read_exact(&mut hdr) {
                drop_conn = true;
                return Err(e.to_string());
            }
            let reply_len = u32::from_le_bytes([hdr[0], hdr[1], hdr[2], hdr[3]]) as usize;
            if reply_len < 5 || reply_len > 1024 * 1024 {
                drop_conn = true;
                return Err(format!("invalid PINE reply length {}", reply_len));
            }
            let payload_len = reply_len - 5;
            let mut payload = vec![0u8; payload_len];
            if payload_len > 0 {
                if let Err(e) = s.read_exact(&mut payload) {
                    drop_conn = true;
                    return Err(e.to_string());
                }
            }
            if hdr[4] != IPC_OK {
                // Keep TCP socket intact on valid PINE IPC_FAIL to avoid reconnect storms
                return Err(format!("PINE error status 0x{:02X}", hdr[4]));
            }
            Ok(payload)
        })();

        if drop_conn {
            self.stream = None;
        }
        res
    }

    pub fn emu_status(&mut self) -> Result<u32, String> {
        let mut b = PineBatch::new();
        b.body.push(MSG_STATUS);
        b.expected_reply_bytes = 4;
        let out = self.exec(&b)?;
        if out.len() < 4 {
            return Err("short PINE status reply".into());
        }
        Ok(u32::from_le_bytes([out[0], out[1], out[2], out[3]]))
    }

    pub fn read_u8(&mut self, addr: u32) -> Result<u8, String> {
        let mut b = PineBatch::new();
        b.read_u8(addr);
        let d = self.exec(&b)?;
        d.first().copied().ok_or_else(|| "short read_u8".into())
    }

    pub fn read_u16(&mut self, addr: u32) -> Result<u16, String> {
        let mut b = PineBatch::new();
        b.read_u16(addr);
        let d = self.exec(&b)?;
        Ok(u16::from_le_bytes(d.get(0..2).ok_or("short read_u16")?.try_into().unwrap()))
    }

    pub fn read_u32(&mut self, addr: u32) -> Result<u32, String> {
        let mut b = PineBatch::new();
        b.read_u32(addr);
        let d = self.exec(&b)?;
        Ok(u32::from_le_bytes(d.get(0..4).ok_or("short read_u32")?.try_into().unwrap()))
    }

    pub fn read_f32(&mut self, addr: u32) -> Result<f32, String> {
        Ok(f32::from_bits(self.read_u32(addr)?))
    }

    pub fn read_bytes(&mut self, addr: u32, len: usize) -> Result<Vec<u8>, String> {
        let mut b = PineBatch::new();
        b.read_bytes(addr, len);
        self.exec(&b)
    }

    pub fn write_u8(&mut self, addr: u32, val: u8) -> Result<(), String> {
        let mut b = PineBatch::new();
        b.write_u8(addr, val);
        self.exec(&b).map(|_| ())
    }

    pub fn write_u16(&mut self, addr: u32, val: u16) -> Result<(), String> {
        let mut b = PineBatch::new();
        b.write_u16(addr, val);
        self.exec(&b).map(|_| ())
    }

    pub fn write_u32(&mut self, addr: u32, val: u32) -> Result<(), String> {
        let mut b = PineBatch::new();
        b.write_u32(addr, val);
        self.exec(&b).map(|_| ())
    }

    pub fn write_f32(&mut self, addr: u32, val: f32) -> Result<(), String> {
        self.write_u32(addr, val.to_bits())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pine_batch_encoding() {
        let mut b = PineBatch::new();
        let o1 = b.read_u32(0x0074_7A94);
        let o2 = b.read_bytes(0x0201_0000, 16);
        b.write_u16(0x0056_86F0, 0x1234);
        assert_eq!(o1, 0);
        assert_eq!(o2, 4);
        assert_eq!(b.expected_reply_bytes, 20);
        assert_eq!(b.body[0], MSG_READ32);
    }
}
