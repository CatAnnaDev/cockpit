use std::io::{self, Read, Write};
use std::os::unix::net::UnixStream;

use plist::{Dictionary, Value};

const SOCKET: &str = "/var/run/usbmuxd";
const HEADER: usize = 16;
const PLIST_VERSION: u32 = 1;
const PLIST_MESSAGE: u32 = 8;
const MAX_REPLY: usize = 1 << 20;

fn request(kind: &str) -> Dictionary {
    let mut message = Dictionary::new();
    message.insert("MessageType".into(), kind.into());
    message.insert("ClientVersionString".into(), "cockpit".into());
    message.insert("ProgName".into(), "cockpit".into());
    message
}

fn exchange(stream: &mut UnixStream, message: Dictionary) -> io::Result<Dictionary> {
    let mut packet = vec![0; HEADER];
    Value::Dictionary(message).to_writer_xml(&mut packet).map_err(io::Error::other)?;
    let length = packet.len() as u32;
    for (slot, field) in
        packet.chunks_exact_mut(4).zip([length, PLIST_VERSION, PLIST_MESSAGE, 1])
    {
        slot.copy_from_slice(&field.to_le_bytes());
    }
    stream.write_all(&packet)?;

    let mut header = [0; HEADER];
    stream.read_exact(&mut header)?;
    let length = u32::from_le_bytes([header[0], header[1], header[2], header[3]]) as usize;
    if !(HEADER..=MAX_REPLY).contains(&length) {
        return Err(io::Error::other("invalid usbmuxd reply"));
    }
    let mut body = vec![0; length - HEADER];
    stream.read_exact(&mut body)?;
    plist::from_bytes(&body).map_err(io::Error::other)
}

pub fn devices() -> io::Result<Vec<u64>> {
    let reply = exchange(&mut UnixStream::connect(SOCKET)?, request("ListDevices"))?;
    let devices = reply.get("DeviceList").and_then(Value::as_array);
    Ok(devices
        .into_iter()
        .flatten()
        .filter_map(|device| {
            let properties = device.as_dictionary()?.get("Properties")?.as_dictionary()?;
            let usb = properties.get("ConnectionType")?.as_string()? == "USB";
            usb.then(|| properties.get("DeviceID")?.as_unsigned_integer()).flatten()
        })
        .collect())
}

pub fn connect(device: u64, port: u16) -> io::Result<UnixStream> {
    let mut stream = UnixStream::connect(SOCKET)?;
    let mut message = request("Connect");
    message.insert("DeviceID".into(), device.into());
    message.insert("PortNumber".into(), u64::from(port.to_be()).into());
    let reply = exchange(&mut stream, message)?;
    match reply.get("Number").and_then(Value::as_unsigned_integer) {
        Some(0) => Ok(stream),
        code => Err(io::Error::other(format!("usbmuxd refused the connection: {code:?}"))),
    }
}
