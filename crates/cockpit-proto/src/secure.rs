use std::io::{self, Read, Write};
use std::net::TcpStream;
use std::sync::Arc;

use snow::{Builder, HandshakeState, StatelessTransportState};

pub type Key = [u8; 32];

const PATTERN: &str = "Noise_NNpsk0_25519_ChaChaPoly_BLAKE2s";
const PROLOGUE: &[u8] = b"cockpit wireless 1";
const TAG: usize = 16;
const MAX_PACKET: usize = 65_535;
const MAX_CHUNK: usize = MAX_PACKET - TAG;
const HEADER: usize = 2;

fn protocol(error: snow::Error) -> io::Error {
    io::Error::new(io::ErrorKind::PermissionDenied, error)
}

fn builder(key: &Key) -> Result<Builder<'_>, snow::Error> {
    let parameters = PATTERN.parse().expect("valid Noise pattern");
    Builder::new(parameters).prologue(PROLOGUE)?.psk(0, key)
}

fn read_packet(stream: &mut impl Read, packet: &mut Vec<u8>) -> io::Result<()> {
    let mut header = [0; HEADER];
    stream.read_exact(&mut header)?;
    packet.resize(usize::from(u16::from_be_bytes(header)), 0);
    stream.read_exact(packet)
}

fn send_handshake(stream: &mut TcpStream, state: &mut HandshakeState) -> io::Result<()> {
    let mut packet = [0; 256];
    let length = state.write_message(&[], &mut packet[HEADER..]).map_err(protocol)?;
    packet[..HEADER].copy_from_slice(&(length as u16).to_be_bytes());
    stream.write_all(&packet[..HEADER + length])
}

fn receive_handshake(stream: &mut TcpStream, state: &mut HandshakeState) -> io::Result<()> {
    let mut packet = Vec::new();
    read_packet(stream, &mut packet)?;
    state.read_message(&packet, &mut [0; 256]).map_err(protocol)?;
    Ok(())
}

fn split(stream: TcpStream, state: HandshakeState) -> io::Result<(SecureReader, SecureWriter)> {
    let transport = Arc::new(state.into_stateless_transport_mode().map_err(protocol)?);
    let reader = SecureReader {
        stream: stream.try_clone()?,
        transport: transport.clone(),
        nonce: 0,
        packet: Vec::new(),
        plain: Vec::new(),
        consumed: 0,
    };
    Ok((reader, SecureWriter { stream, transport, nonce: 0, packet: Vec::new() }))
}

pub fn connect(mut stream: TcpStream, key: &Key) -> io::Result<(SecureReader, SecureWriter)> {
    let mut state = builder(key).and_then(Builder::build_initiator).map_err(protocol)?;
    send_handshake(&mut stream, &mut state)?;
    receive_handshake(&mut stream, &mut state)?;
    split(stream, state)
}

pub fn accept(mut stream: TcpStream, key: &Key) -> io::Result<(SecureReader, SecureWriter)> {
    let mut state = builder(key).and_then(Builder::build_responder).map_err(protocol)?;
    receive_handshake(&mut stream, &mut state)?;
    send_handshake(&mut stream, &mut state)?;
    split(stream, state)
}

pub struct SecureReader {
    stream: TcpStream,
    transport: Arc<StatelessTransportState>,
    nonce: u64,
    packet: Vec<u8>,
    plain: Vec<u8>,
    consumed: usize,
}

impl Read for SecureReader {
    fn read(&mut self, output: &mut [u8]) -> io::Result<usize> {
        if output.is_empty() {
            return Ok(0);
        }
        while self.consumed == self.plain.len() {
            read_packet(&mut self.stream, &mut self.packet)?;
            self.plain.resize(self.packet.len(), 0);
            let length = self
                .transport
                .read_message(self.nonce, &self.packet, &mut self.plain)
                .map_err(protocol)?;
            self.plain.truncate(length);
            self.nonce += 1;
            self.consumed = 0;
        }
        let count = output.len().min(self.plain.len() - self.consumed);
        output[..count].copy_from_slice(&self.plain[self.consumed..self.consumed + count]);
        self.consumed += count;
        Ok(count)
    }
}

pub struct SecureWriter {
    stream: TcpStream,
    transport: Arc<StatelessTransportState>,
    nonce: u64,
    packet: Vec<u8>,
}

impl Write for SecureWriter {
    fn write(&mut self, input: &[u8]) -> io::Result<usize> {
        if input.is_empty() {
            return Ok(0);
        }
        let chunk = &input[..input.len().min(MAX_CHUNK)];
        self.packet.resize(HEADER + chunk.len() + TAG, 0);
        let length = self
            .transport
            .write_message(self.nonce, chunk, &mut self.packet[HEADER..])
            .map_err(protocol)?;
        self.nonce += 1;
        self.packet[..HEADER].copy_from_slice(&(length as u16).to_be_bytes());
        self.stream.write_all(&self.packet[..HEADER + length])?;
        Ok(chunk.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        self.stream.flush()
    }
}

#[cfg(test)]
mod tests {
    use std::net::TcpListener;
    use std::thread;

    use super::*;

    fn pair() -> (TcpStream, TcpStream) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let client = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        (client, listener.accept().unwrap().0)
    }

    #[test]
    fn large_messages_survive_both_directions() {
        let (client, server) = pair();
        let phone = thread::spawn(move || {
            let (mut reader, mut writer) = accept(server, &[7; 32]).unwrap();
            let mut received = vec![0; 300_000];
            reader.read_exact(&mut received).unwrap();
            writer.write_all(&received).unwrap();
        });
        let (mut reader, mut writer) = connect(client, &[7; 32]).unwrap();
        let sent: Vec<u8> = (0..300_000).map(|i| (i % 251) as u8).collect();
        writer.write_all(&sent).unwrap();
        let mut echoed = vec![0; sent.len()];
        reader.read_exact(&mut echoed).unwrap();
        assert!(sent == echoed);
        phone.join().unwrap();
    }

    #[test]
    fn a_wrong_key_is_rejected_by_both_sides() {
        let (client, server) = pair();
        let phone = thread::spawn(move || accept(server, &[1; 32]).is_err());
        assert!(connect(client, &[2; 32]).is_err());
        assert!(phone.join().unwrap());
    }

    #[test]
    fn traffic_is_not_readable_on_the_wire() {
        let (client, mut relay_in) = pair();
        let (mut relay_out, server) = pair();
        thread::spawn(move || {
            let (mut reader, _writer) = accept(server, &[3; 32]).unwrap();
            let _ = reader.read(&mut [0; 64]);
        });
        let tap = thread::spawn(move || {
            let mut seen = Vec::new();
            let mut packet = Vec::new();
            read_packet(&mut relay_in, &mut packet).unwrap();
            relay_out.write_all(&(packet.len() as u16).to_be_bytes()).unwrap();
            relay_out.write_all(&packet).unwrap();
            read_packet(&mut relay_out, &mut packet).unwrap();
            relay_in.write_all(&(packet.len() as u16).to_be_bytes()).unwrap();
            relay_in.write_all(&packet).unwrap();
            read_packet(&mut relay_in, &mut packet).unwrap();
            seen.extend_from_slice(&packet);
            seen
        });
        let (_reader, mut writer) = connect(client, &[3; 32]).unwrap();
        writer.write_all(b"a private message").unwrap();
        let seen = tap.join().unwrap();
        assert!(!seen.windows(7).any(|window| window == b"private"));
    }
}
