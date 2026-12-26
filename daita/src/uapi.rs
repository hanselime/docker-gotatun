//! <https://github.com/mullvad/gotatun/blob/main/UAPI.md>

use crate::config::{Config, Key, encode_hex};
use anyhow::{Context, Result, bail};
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::time::Duration;

pub fn request(interface: &str, request: &str) -> Result<String> {
    let path = format!("/var/run/wireguard/{interface}.sock");
    let mut stream =
        UnixStream::connect(&path).with_context(|| format!("could not connect to {path}"))?;
    stream.set_read_timeout(Some(Duration::from_secs(10)))?;
    stream.write_all(request.as_bytes())?;

    let mut response = String::new();
    for line in BufReader::new(stream).lines() {
        let line = line.context("could not read gotatun's response")?;
        match line.strip_prefix("errno=") {
            Some("0") => return Ok(response),
            Some(errno) => bail!("gotatun returned error {errno}"),
            None => response += &format!("{line}\n"),
        }
    }
    bail!("gotatun rejected the request; its log has the reason")
}

/// One request, because enabling DAITA later makes gotatun rebind its UDP port, which can fail.
pub fn set_request(config: &Config) -> String {
    let mut request = String::from("set=1\n");
    let mut add = |key: &str, value: &str| request += &format!("{key}={value}\n");

    for (key, value) in &config.interface {
        add(key, value);
    }
    add("replace_peers", "true");
    for peer in &config.peers {
        add("public_key", &encode_hex(&peer.public_key));
        for (key, value) in &peer.settings {
            add(key, value);
        }
        if !peer.daita.is_empty() {
            add("daita_enable", "1");
        }
        for (key, value) in &peer.daita {
            add(key, value);
        }
    }
    request + "\n"
}

#[derive(Debug, Default, PartialEq)]
pub struct Status {
    pub public_key: Key,
    pub enabled: bool,
    pub machines: usize,
    pub tx_padding: u64,
    pub rx_padding: u64,
    pub tx_decoy: u64,
    pub rx_decoy: u64,
}

pub fn parse_status(response: &str) -> Result<Vec<Status>> {
    let mut peers: Vec<Status> = vec![];
    for (key, value) in response.lines().filter_map(|line| line.split_once('=')) {
        if key == "public_key" {
            peers.push(Status { public_key: decode_hex(value)?, ..Status::default() });
            continue;
        }
        let Some(peer) = peers.last_mut() else { continue };
        match key {
            "daita_enable" => peer.enabled = value == "1",
            "daita_machine" => peer.machines += 1,
            "daita_tx_padding_bytes" => peer.tx_padding = value.parse()?,
            "daita_rx_padding_bytes" => peer.rx_padding = value.parse()?,
            "daita_tx_decoy_packet_bytes" => peer.tx_decoy = value.parse()?,
            "daita_rx_decoy_packet_bytes" => peer.rx_decoy = value.parse()?,
            _ => {}
        }
    }
    Ok(peers)
}

fn decode_hex(value: &str) -> Result<Key> {
    let mut key = Key::default();
    if value.len() != 64 || !value.is_ascii() {
        bail!("invalid public key in gotatun's response");
    }
    for (i, byte) in key.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&value[2 * i..2 * i + 2], 16)?;
    }
    Ok(key)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Peer;

    #[test]
    fn set_request_enables_daita_before_its_settings() {
        let config = Config {
            interface: vec![("listen_port", "1".to_owned())],
            peers: vec![
                Peer {
                    public_key: [0xab; 32],
                    settings: vec![("allowed_ip", "10.0.0.2/32".to_owned())],
                    daita: vec![("daita_max_decoy_frac", "0.5".to_owned())],
                },
                Peer { public_key: [0xcd; 32], ..Peer::default() },
            ],
        };
        let expected = format!(
            "set=1\nlisten_port=1\nreplace_peers=true\n\
             public_key={}\nallowed_ip=10.0.0.2/32\ndaita_enable=1\ndaita_max_decoy_frac=0.5\n\
             public_key={}\n\n",
            "ab".repeat(32),
            "cd".repeat(32)
        );
        assert_eq!(set_request(&config), expected);
    }

    #[test]
    fn status_is_per_peer() {
        let (a, b) = ("01".repeat(32), "02".repeat(32));
        let response = format!(
            "private_key=00\npublic_key={a}\ndaita_enable=1\ndaita_machine=x\n\
             daita_tx_decoy_packet_bytes=9\npublic_key={b}\nrx_bytes=1\n"
        );
        let expected = [
            Status { public_key: [1; 32], enabled: true, machines: 1, tx_decoy: 9, ..Status::default() },
            Status { public_key: [2; 32], ..Status::default() },
        ];
        assert_eq!(parse_status(&response).unwrap(), expected);
    }
}
