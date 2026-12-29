# docker-gotatun

A WireGuard server in a container, with built-in defense against traffic analysis (DAITA).

It generates configs and QR codes for your devices, and disguises traffic in both directions for clients that support DAITA. It runs [gotatun](https://github.com/mullvad/gotatun), Mullvad's userspace WireGuard, so it needs no kernel module.

## Quick start

You need a Linux host with Docker Compose (or Podman), and UDP port 51820 open.

1. In `docker-compose.yml`, set `PEERS` to a name for each of your devices.
2. Start the server.

   ```sh
   docker compose up -d
   ```

3. Add the tunnel to your WireGuard app. Either scan the QR code:

   ```sh
   docker compose exec gotatun show-qr iphone
   ```

   or import `config/peer_iphone/peer_iphone.conf`.

Configs and QR codes contain private keys, so treat them like passwords. They are never written to the container's log.

To build the image yourself, run this before you start the server. It compiles gotatun, which can take over half an hour on a small VPS. On a machine with little memory, add `--build-arg LTO=off --build-arg CODEGEN_UNITS=16`.

```sh
docker build -t ghcr.io/hanselime/gotatun:latest .
```

## Settings

| Variable | Default | Meaning |
|---|---|---|
| `SERVERURL` | `auto` | Public address or domain of the server. `auto` looks up its IPv4 address at startup. |
| `SERVERPORT` | `51820` | Public UDP port. Change the first number under `ports` to match. |
| `PEERS` | `1` | A number, or a list of names such as `iphone,mac`. |
| `PEERDNS` | `1.1.1.1` | DNS server the devices use. |
| `INTERNAL_SUBNET` | `10.13.13.0` | IPv4 range (/24) inside the tunnel. |
| `INTERNAL_SUBNET6` | none | IPv6 range (/64) inside the tunnel, such as `fd13:13:13::`. See [IPv6](#ipv6). |
| `ALLOWEDIPS` | `0.0.0.0/0, ::/0` | What the devices send through the tunnel. |
| `MTU` | `1280` | Tunnel MTU, for the server and the devices. See [MTU](#mtu). |
| `DAITA_PEERS` | `all` | Peers that use DAITA: `all`, a list of names, or empty for none. |
| `DAITA_MACHINES` | `breakpad` | When to send decoys. See [DAITA](#daita). |
| `DAITA_MAX_DECOY_FRAC` | `0.5` | Largest share of packets that may be decoys, from 0 to 1. 0 means no limit. |
| `POSTUP` | none | Commands to run once the tunnel is up. See [Custom commands](#custom-commands). |
| `PUID`, `PGID` | none | Owner of the files in `config/`. |
| `LOG_LEVEL` | `error` | gotatun's log level: `error`, `info`, `debug` or `trace`. |

When a setting changes, all configs are regenerated at the next start. Keys and addresses are kept, but devices need to import their config again.

To replace a device's keys, delete its folder in `config/` and restart. A device that you remove from `PEERS` can no longer connect, but its folder stays.

## DAITA

With DAITA on, every data packet is padded to the same size. `DAITA_MACHINES` chooses when decoy packets are added on top:

| Value | Effect |
|---|---|
| `padding` | No decoys, only constant packet sizes. |
| `breakpad` | Decoys after bursts of traffic. |
| `netflow` | Also a decoy after 1.5–9.5 seconds without traffic. Hides idle periods, but keeps a phone's radio awake and drains its battery. |

Combine them with a comma, as in `breakpad,netflow`. The server and the device each get their own side of a machine.

Peers with DAITA get `Daita…` keys in their config, which WireGuard apps without DAITA support may refuse to import. If you use such an app, list only the peers that support DAITA in `DAITA_PEERS`.

See how much padding and how many decoys each peer has used:

```sh
docker compose exec gotatun daita status
```

DAITA makes traffic analysis harder, not impossible. It does not hide that you use a VPN, and handshakes and keepalives keep their usual size.

## MTU

DAITA pads every packet to the MTU. If the MTU is too large for the network, every packet is affected, not just large ones. 1280 works almost everywhere. A higher value wastes less data on headers, but only use one that works on every network your devices use.

## IPv6

IPv6 is off by default. To turn it on, uncomment the three parts marked `IPv6` in `docker-compose.yml`, then recreate the container and its network:

```sh
docker compose down
docker compose up -d
```

Devices then need to import their config again. This gives you:

- **IPv6 inside the tunnel.** Devices get a private IPv6 address and reach the internet through the server's own. Most apps still prefer IPv4 when a site offers both.
- **IPv6 to the server.** Devices can also connect to the server's IPv6 address. Set `SERVERURL` to a domain with both A and AAAA records, so they can use either. `auto` only finds the IPv4 address.

For IPv6 only to the server, uncomment just part 3.

The host needs working IPv6, and Docker 27 or newer. Older versions need a [subnet](https://docs.docker.com/reference/compose-file/networks/#ipam) for the network as well.

## Custom commands

`POSTUP` runs shell commands inside the container each time it starts, after the tunnel and the default firewall rules are set up. `%i` stands for the tunnel interface. For example, to keep your devices away from the server's local network:

```yaml
environment:
  - POSTUP=iptables -I FORWARD -i %i -d 192.168.0.0/16 -j REJECT
```

- Separate several commands with `;`. If one fails, the server does not start.
- Block traffic with `iptables -I`, not `-A`. The default rules accept everything from the tunnel, so a rule added after them has no effect.
- With [IPv6](#ipv6) on, `iptables` rules only cover IPv4. Add matching `ip6tables` rules.
- In `docker-compose.yml`, write `$` as `$$`.

There is no `POSTDOWN`, because the firewall rules disappear with the container. Changing `POSTUP` does not regenerate any configs.

## Licenses

This repository is licensed under [MIT](LICENSE).

The image also contains gotatun, built from unmodified source, and packages from Alpine Linux, which keep their own licenses. gotatun is under [MPL-2.0](https://github.com/mullvad/gotatun/blob/main/LICENSE), with older parts under [BSD-3-Clause](https://github.com/mullvad/gotatun/blob/main/LICENSE-CLOUDFLARE). Both texts are in the image, in `/usr/share/licenses/gotatun/`.

WireGuard is a registered trademark of Jason A. Donenfeld.
