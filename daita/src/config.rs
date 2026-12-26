use anyhow::{Context, Result, anyhow, bail, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use maybenot::Machine;

pub type Key = [u8; 32];

pub type Setting = (&'static str, String);

#[derive(Debug, Default, PartialEq)]
pub struct Config {
    pub interface: Vec<Setting>,
    pub peers: Vec<Peer>,
}

#[derive(Debug, Default, PartialEq)]
pub struct Peer {
    pub public_key: Key,
    pub settings: Vec<Setting>,
    pub daita: Vec<Setting>,
}

enum Section {
    None,
    Interface,
    Peer,
}

pub fn parse(text: &str) -> Result<Config> {
    let mut config = Config::default();
    let mut section = Section::None;
    for (number, line) in text.lines().enumerate() {
        let line = line.split('#').next().unwrap_or_default().trim();
        if line.is_empty() {
            continue;
        }
        parse_line(&mut config, &mut section, line)
            .with_context(|| format!("line {}", number + 1))?;
    }
    ensure!(
        config.peers.iter().all(|peer| peer.public_key != Key::default()),
        "peer without a PublicKey"
    );
    Ok(config)
}

fn parse_line(config: &mut Config, section: &mut Section, line: &str) -> Result<()> {
    if line.eq_ignore_ascii_case("[interface]") {
        *section = Section::Interface;
        return Ok(());
    }
    if line.eq_ignore_ascii_case("[peer]") {
        *section = Section::Peer;
        config.peers.push(Peer::default());
        return Ok(());
    }
    let (key, value) = line.split_once('=').context("expected KEY = VALUE")?;
    let (key, value) = (key.trim().to_ascii_lowercase(), value.trim());
    match (section, config.peers.last_mut()) {
        (Section::Interface, _) => parse_interface(&mut config.interface, &key, value),
        (Section::Peer, Some(peer)) => parse_peer(peer, &key, value),
        _ => bail!("setting outside of a section"),
    }
}

fn parse_interface(settings: &mut Vec<Setting>, key: &str, value: &str) -> Result<()> {
    match key {
        "privatekey" => settings.push(("private_key", encode_hex(&decode_key(value)?))),
        "listenport" => settings.push(("listen_port", value.parse::<u16>()?.to_string())),
        _ => bail!("unknown setting {key}"),
    }
    Ok(())
}

fn parse_peer(peer: &mut Peer, key: &str, value: &str) -> Result<()> {
    match key {
        "publickey" => peer.public_key = decode_key(value)?,
        "presharedkey" => peer.settings.push(("preshared_key", encode_hex(&decode_key(value)?))),
        "allowedips" => {
            let networks = value.split(',').map(|network| network.trim().to_owned());
            peer.settings.extend(networks.map(|network| ("allowed_ip", network)));
        }
        "daitamachine" => {
            value.parse::<Machine>().map_err(|e| anyhow!("invalid DaitaMachine: {e}"))?;
            peer.daita.push(("daita_machine", value.to_owned()));
        }
        "daitamaxdecoyfrac" => {
            peer.daita.push(("daita_max_decoy_frac", parse_fraction(value)?.to_string()));
        }
        _ => bail!("unknown setting {key}"),
    }
    Ok(())
}

pub fn parse_fraction(value: &str) -> Result<f64> {
    let fraction: f64 = value.parse().with_context(|| format!("invalid number {value:?}"))?;
    ensure!((0.0..=1.0).contains(&fraction), "{value} is not between 0 and 1");
    Ok(fraction)
}

pub fn encode_key(key: &Key) -> String {
    STANDARD.encode(key)
}

fn decode_key(value: &str) -> Result<Key> {
    let bytes = STANDARD.decode(value).context("invalid key")?;
    bytes.try_into().map_err(|_| anyhow!("invalid key length"))
}

pub fn encode_hex(key: &Key) -> String {
    key.iter().map(|byte| format!("{byte:02x}")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_a_server_config() {
        let (private, public) = (encode_key(&[1; 32]), encode_key(&[2; 32]));
        let config = parse(&format!(
            "[Interface]\nPrivateKey = {private}\nListenPort = 51820\n\n\
             [Peer]\n# iphone\nPublicKey = {public}\n\
             AllowedIPs = 10.0.0.2/32, fd00::2/128\nDaitaMaxDecoyFrac = 0.5\n"
        ));
        let expected = Config {
            interface: vec![
                ("private_key", "01".repeat(32)),
                ("listen_port", "51820".to_owned()),
            ],
            peers: vec![Peer {
                public_key: [2; 32],
                settings: vec![
                    ("allowed_ip", "10.0.0.2/32".to_owned()),
                    ("allowed_ip", "fd00::2/128".to_owned()),
                ],
                daita: vec![("daita_max_decoy_frac", "0.5".to_owned())],
            }],
        };
        assert_eq!(config.unwrap(), expected);
    }

    #[test]
    fn rejects_invalid_configs() {
        for text in [
            "[Peer]\nAllowedIPs = 10.0.0.2/32",
            "[Peer]\nDaitaMachine = 02nonsense",
            "[Peer]\nDaitaMaxDecoyFrac = 2",
            "[Peer]\nDaitaTypo = 1",
            "ListenPort = 1",
        ] {
            assert!(parse(text).is_err(), "{text}");
        }
    }
}
