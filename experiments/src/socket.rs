use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use sha1::{Digest, Sha1};
use rbx_dom_weak::{InstanceBuilder, WeakDom};
use std::collections::HashMap;
use std::io::{self, Read, Write};
use std::sync::{Arc, Mutex, mpsc};
use std::thread;
use std::time::{Duration, Instant};

const HANDSHAKE_GUID: &str = "258EAFA5-E914-47DA-95CA-C5AB0DC85B11";

const CONTINUATION: u8 = 0x0;
const TEXT: u8 = 0x1;
const BINARY: u8 = 0x2;
const CLOSE: u8 = 0x8;
const PING: u8 = 0x9;
const PONG: u8 = 0xA;

struct Frame {
    last: bool,
    opcode: u8,
    payload: Vec<u8>,
}

pub fn accept_key(key: &str) -> String {
    let mut hasher = Sha1::new();
    hasher.update(key.as_bytes());
    hasher.update(HANDSHAKE_GUID.as_bytes());
    STANDARD.encode(hasher.finalize())
}

pub fn echo<S: Read + Write>(stream: &mut S) -> io::Result<()> {
    let mut kind = b'?';
    let mut message = Vec::new();
    loop {
        let frame = read_frame(stream)?;
        match frame.opcode {
            TEXT => kind = b't',
            BINARY => kind = b'b',
            CONTINUATION => {}
            CLOSE => return write_frame(stream, CLOSE, &[]),
            PING => {
                write_frame(stream, PONG, &frame.payload)?;
                continue;
            }
            _ => continue,
        }

        message.extend_from_slice(&frame.payload);
        if frame.last {
            let mut reply = vec![kind];
            reply.append(&mut message);
            write_frame(stream, BINARY, &reply)?;
        }
    }
}

pub fn drop<S: Read + Write>(stream: &mut S) -> io::Result<()> {
    let workers = thread::available_parallelism().map_or(4, |count| count.get());
    let (sender, receiver) = mpsc::channel::<Vec<u8>>();
    let receiver = Arc::new(Mutex::new(receiver));
    let mut handles = Vec::new();
    for _ in 0..workers {
        let receiver = Arc::clone(&receiver);
        handles.push(thread::spawn(move || {
            let mut read = Vec::new();
            let mut busy = Duration::ZERO;
            loop {
                let next = receiver.lock().unwrap().recv();
                let Ok(bytes) = next else { break };
                let started = Instant::now();
                read.push(rbx_binary::from_reader(bytes.as_slice()).map_err(|error| error.to_string()));
                busy += started.elapsed();
            }
            (read, busy)
        }));
    }

    let mut sender = Some(sender);
    let mut message = Vec::new();
    let mut first: Option<Instant> = None;
    let mut last = Instant::now();
    let mut segments = 0;
    let mut bytes = 0;
    loop {
        let frame = read_frame(stream)?;
        match frame.opcode {
            TEXT | BINARY | CONTINUATION => {}
            CLOSE => return write_frame(stream, CLOSE, &[]),
            PING => {
                write_frame(stream, PONG, &frame.payload)?;
                continue;
            }
            _ => continue,
        }
        message.extend_from_slice(&frame.payload);
        if !frame.last {
            continue;
        }
        if message != b"done" {
            first.get_or_insert_with(Instant::now);
            last = Instant::now();
            segments += 1;
            bytes += message.len();
            if let Some(sender) = &sender {
                sender.send(std::mem::take(&mut message)).unwrap();
            }
            continue;
        }
        message.clear();

        let finished = Instant::now();
        sender.take();
        let mut doms = Vec::new();
        let mut busy = Duration::ZERO;
        let mut problem = None;
        for handle in handles.drain(..) {
            let (read, spent) = handle.join().unwrap();
            busy += spent;
            for dom in read {
                match dom {
                    Ok(dom) => doms.push(dom),
                    Err(error) => problem = Some(error),
                }
            }
        }
        let read_after = finished.elapsed();

        let stitching = Instant::now();
        let mut whole = WeakDom::new(InstanceBuilder::new("Folder"));
        let root = whole.root_ref();
        for mut dom in doms {
            for child in dom.root().children().to_vec() {
                dom.transfer(child, &mut whole, root);
            }
        }
        let stitched = stitching.elapsed();

        let numbering = Instant::now();
        let mut ids = HashMap::new();
        for (place, instance) in whole.descendants().enumerate() {
            ids.insert(instance.referent(), place as u64);
        }
        let numbered = numbering.elapsed();

        let ms = |duration: Duration| duration.as_secs_f64() * 1000.0;
        let reply = format!(
            "tether side: {segments} segments, {:.1} MB, {} instances{}; arrived over {:.0} ms; reading took {:.0} ms of work on {workers} threads and finished {:.0} ms after the last segment; one tree in {:.0} ms; an id for each in {:.0} ms",
            bytes as f64 / 1e6,
            ids.len() - 1,
            problem.map_or(String::new(), |error| format!(" (a segment failed: {error})")),
            ms(last - first.unwrap_or(last)),
            ms(busy),
            ms(read_after),
            ms(stitched),
            ms(numbered),
        );
        write_frame(stream, TEXT, reply.as_bytes())?;
    }
}

fn read_frame<S: Read>(stream: &mut S) -> io::Result<Frame> {
    let mut start = [0; 2];
    stream.read_exact(&mut start)?;

    let length = match start[1] & 0x7f {
        126 => {
            let mut bytes = [0; 2];
            stream.read_exact(&mut bytes)?;
            u16::from_be_bytes(bytes) as usize
        }
        127 => {
            let mut bytes = [0; 8];
            stream.read_exact(&mut bytes)?;
            u64::from_be_bytes(bytes) as usize
        }
        short => short as usize,
    };

    let mut mask = [0; 4];
    let masked = start[1] & 0x80 != 0;
    if masked {
        stream.read_exact(&mut mask)?;
    }

    let mut payload = vec![0; length];
    stream.read_exact(&mut payload)?;
    if masked {
        for (index, byte) in payload.iter_mut().enumerate() {
            *byte ^= mask[index % 4];
        }
    }

    Ok(Frame {
        last: start[0] & 0x80 != 0,
        opcode: start[0] & 0x0f,
        payload,
    })
}

fn write_frame<S: Write>(stream: &mut S, opcode: u8, payload: &[u8]) -> io::Result<()> {
    let mut frame = vec![0x80 | opcode];
    match payload.len() {
        length if length < 126 => frame.push(length as u8),
        length if length <= u16::MAX as usize => {
            frame.push(126);
            frame.extend_from_slice(&(length as u16).to_be_bytes());
        }
        length => {
            frame.push(127);
            frame.extend_from_slice(&(length as u64).to_be_bytes());
        }
    }
    frame.extend_from_slice(payload);
    stream.write_all(&frame)?;
    stream.flush()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    struct Wire {
        incoming: Cursor<Vec<u8>>,
        outgoing: Vec<u8>,
    }

    impl Read for Wire {
        fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
            self.incoming.read(buffer)
        }
    }

    impl Write for Wire {
        fn write(&mut self, buffer: &[u8]) -> io::Result<usize> {
            self.outgoing.write(buffer)
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    fn masked(first: u8, payload: &[u8]) -> Vec<u8> {
        let mask = [1, 2, 3, 4];
        let mut frame = vec![first, 0x80 | payload.len() as u8];
        frame.extend_from_slice(&mask);
        frame.extend(
            payload
                .iter()
                .enumerate()
                .map(|(index, byte)| byte ^ mask[index % 4]),
        );
        frame
    }

    fn echoed(incoming: Vec<u8>) -> Vec<u8> {
        let mut wire = Wire {
            incoming: Cursor::new(incoming),
            outgoing: Vec::new(),
        };
        echo(&mut wire).unwrap();
        wire.outgoing
    }

    #[test]
    fn the_accept_key_is_the_one_the_standard_gives() {
        assert_eq!(
            accept_key("dGhlIHNhbXBsZSBub25jZQ=="),
            "s3pPLMBiTxaQ9kYGzzhZRbK+xOo="
        );
    }

    #[test]
    fn a_text_message_comes_back_as_bytes_marked_text() {
        let mut incoming = masked(0x80 | TEXT, b"hi");
        incoming.extend(masked(0x80 | CLOSE, b""));

        assert_eq!(
            echoed(incoming),
            [0x80 | BINARY, 3, b't', b'h', b'i', 0x80 | CLOSE, 0]
        );
    }

    #[test]
    fn a_message_split_over_frames_comes_back_whole() {
        let mut incoming = masked(BINARY, &[0, 255]);
        incoming.extend(masked(0x80 | CONTINUATION, &[7]));
        incoming.extend(masked(0x80 | CLOSE, b""));

        assert_eq!(
            echoed(incoming),
            [0x80 | BINARY, 4, b'b', 0, 255, 7, 0x80 | CLOSE, 0]
        );
    }
}
