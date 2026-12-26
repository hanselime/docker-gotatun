mod config;
mod uapi;

use anyhow::{Context, Result, bail, ensure};
use maybenot::Machine;
use maybenot_machines::{break_pad, netflow};

const USAGE: &str = "usage:
  daita gen client|server MACHINES MAX_DECOY_FRAC   print Daita… config lines
  daita setconf INTERFACE CONFIG                    like `wg setconf`, with Daita… keys
  daita status [INTERFACE]                          show DAITA counters for each peer

MACHINES is a comma-separated list of: padding, breakpad, netflow";

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    match args[..] {
        ["gen", side, machines, max_decoy_frac] => {
            print!("{}", generate(side.parse()?, machines, max_decoy_frac)?);
            Ok(())
        }
        ["setconf", interface, path] => setconf(interface, path),
        ["status"] => status("wg0"),
        ["status", interface] => status(interface),
        _ => bail!("{USAGE}"),
    }
}

#[derive(Clone, Copy)]
enum Side {
    Client,
    Server,
}

impl std::str::FromStr for Side {
    type Err = anyhow::Error;

    fn from_str(s: &str) -> Result<Self> {
        match s {
            "client" => Ok(Side::Client),
            "server" => Ok(Side::Server),
            _ => bail!("expected client or server, got {s:?}"),
        }
    }
}

fn generate(side: Side, machines: &str, max_decoy_frac: &str) -> Result<String> {
    config::parse_fraction(max_decoy_frac).context("DAITA_MAX_DECOY_FRAC")?;

    let mut lines = String::new();
    for name in machines.split(',').map(str::trim) {
        for machine in machines_for(side, name)? {
            lines += &format!("DaitaMachine = {}\n", machine.serialize());
        }
    }
    // Never omitted: any Daita key turns on padding, even without machines.
    lines += &format!("DaitaMaxDecoyFrac = {max_decoy_frac}\n");
    Ok(lines)
}

fn machines_for(side: Side, name: &str) -> Result<Vec<Machine>> {
    Ok(match (name, side) {
        ("padding", _) => vec![],
        ("breakpad", Side::Client) => break_pad::break_pad_client(),
        ("breakpad", Side::Server) => break_pad::break_pad_server(),
        ("netflow", _) => vec![netflow::simple_netflow()],
        _ => bail!("unknown DAITA machine {name:?}, expected padding, breakpad or netflow"),
    })
}

fn setconf(interface: &str, path: &str) -> Result<()> {
    let text = std::fs::read_to_string(path).with_context(|| format!("could not read {path}"))?;
    let config = config::parse(&text).with_context(|| format!("invalid config {path}"))?;
    uapi::request(interface, &uapi::set_request(&config))?;

    let active = uapi::parse_status(&uapi::request(interface, "get=1\n\n")?)?;
    for peer in config.peers.iter().filter(|peer| !peer.daita.is_empty()) {
        ensure!(
            active.iter().any(|p| p.public_key == peer.public_key && p.enabled),
            "gotatun did not enable DAITA for peer {}",
            config::encode_key(&peer.public_key)
        );
    }
    Ok(())
}

fn status(interface: &str) -> Result<()> {
    for peer in uapi::parse_status(&uapi::request(interface, "get=1\n\n")?)? {
        println!("peer {}", config::encode_key(&peer.public_key));
        if !peer.enabled {
            println!("  DAITA: off");
            continue;
        }
        println!("  DAITA: on, {} machine(s)", peer.machines);
        println!("  padding: {} B sent, {} B received", peer.tx_padding, peer.rx_padding);
        println!("  decoys:  {} B sent, {} B received", peer.tx_decoy, peer.rx_decoy);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generated_settings_parse_on_both_sides() {
        for (side, machines, count) in [
            (Side::Client, "padding", 0),
            (Side::Client, "breakpad", 1),
            (Side::Server, "breakpad,netflow", 2),
        ] {
            let key = config::encode_key(&[7; 32]);
            let lines = generate(side, machines, "0.5").unwrap();
            let config = config::parse(&format!("[Peer]\nPublicKey = {key}\n{lines}")).unwrap();
            let daita = &config.peers[0].daita;
            assert!(!daita.is_empty());
            assert_eq!(daita.iter().filter(|(k, _)| *k == "daita_machine").count(), count);
        }
    }

    #[test]
    fn rejects_bad_settings() {
        assert!(generate(Side::Client, "nonsense", "0.5").is_err());
        assert!(generate(Side::Client, "breakpad", "1.5").is_err());
        assert!(generate(Side::Client, "breakpad", "NaN").is_err());
    }
}
