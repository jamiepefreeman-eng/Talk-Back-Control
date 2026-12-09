//! Minimal OSC-over-UDP sender, so a FOH call can poke a console, Companion, etc.

use std::net::UdpSocket;

fn pad(buf: &mut Vec<u8>) {
    buf.push(0);
    while buf.len() % 4 != 0 {
        buf.push(0);
    }
}

fn osc_string(buf: &mut Vec<u8>, s: &str) {
    buf.extend_from_slice(s.as_bytes());
    pad(buf);
}

/// Build an OSC message with string arguments.
pub fn encode(address: &str, args: &[&str]) -> Vec<u8> {
    let mut b = Vec::new();
    osc_string(&mut b, address);
    let tags: String = std::iter::once(',').chain(args.iter().map(|_| 's')).collect();
    osc_string(&mut b, &tags);
    for a in args {
        osc_string(&mut b, a);
    }
    b
}

pub fn send(host: &str, port: u16, address: &str, args: &[&str]) -> anyhow::Result<()> {
    let sock = UdpSocket::bind("0.0.0.0:0")?;
    sock.send_to(&encode(address, args), (host, port))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    #[test]
    fn encodes_aligned() {
        let m = super::encode("/talkback/foh", &["MD", "hey FOH"]);
        assert_eq!(m.len() % 4, 0);
        assert!(m.starts_with(b"/talkback/foh\0\0\0,ss\0"));
    }
}
