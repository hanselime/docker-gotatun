#!/bin/bash
set -euo pipefail
umask 077

readonly IFACE=wg0
readonly LISTEN_PORT=51820
readonly SOCKET="/var/run/wireguard/$IFACE.sock"

log() { echo "[gotatun] $*"; }
die() { echo "[gotatun] ERROR: $*" >&2; exit 1; }

PEERS=${PEERS:-1}
SERVERURL=${SERVERURL:-auto}
SERVERPORT=${SERVERPORT:-51820}
PEERDNS=${PEERDNS:-1.1.1.1}
INTERNAL_SUBNET=${INTERNAL_SUBNET:-10.13.13.0}
INTERNAL_SUBNET6=${INTERNAL_SUBNET6:-}
ALLOWEDIPS=${ALLOWEDIPS:-0.0.0.0/0, ::/0}
MTU=${MTU:-1280}
DAITA_PEERS=${DAITA_PEERS-all}
DAITA_MACHINES=${DAITA_MACHINES:-breakpad}
DAITA_MAX_DECOY_FRAC=${DAITA_MAX_DECOY_FRAC:-0.5}

check_environment() {
    [[ -c /dev/net/tun ]] || die "/dev/net/tun is missing. Add 'devices: [/dev/net/tun]'."
    ip link add gotatun-test type dummy 2>/dev/null || ip tuntap add dev gotatun-test mode tun 2>/dev/null \
        || die "Cannot create network interfaces. Add 'cap_add: [NET_ADMIN]'."
    ip link del gotatun-test

    [[ $(< /proc/sys/net/ipv4/ip_forward) == 1 ]] \
        || die "IPv4 forwarding is off. Add 'sysctls: [net.ipv4.ip_forward=1]'."
    if [[ -n $INTERNAL_SUBNET6 ]]; then
        [[ -n $(ip -6 route show default 2>/dev/null) ]] \
            || die "INTERNAL_SUBNET6 is set but the container has no IPv6 network. Set 'enable_ipv6: true' on its network."
        [[ $(< /proc/sys/net/ipv6/conf/all/forwarding) == 1 ]] \
            || die "INTERNAL_SUBNET6 is set but IPv6 forwarding is off. Add the sysctl 'net.ipv6.conf.all.forwarding=1'."
    fi

    [[ $INTERNAL_SUBNET =~ ^([0-9]+\.[0-9]+\.[0-9]+)\.0$ ]] || die "INTERNAL_SUBNET must look like 10.13.13.0."
    NET4=${BASH_REMATCH[1]}
    [[ -z $INTERNAL_SUBNET6 || $INTERNAL_SUBNET6 =~ ^[0-9a-fA-F:]+::$ ]] \
        || die "INTERNAL_SUBNET6 must look like fd13:13:13::."
    [[ $SERVERURL =~ ^[A-Za-z0-9.-]+$ || $SERVERURL =~ ^\[?[0-9a-fA-F:]+\]?$ ]] \
        || die "SERVERURL must be a domain name or an IP address, without a port."
    [[ $SERVERPORT =~ ^[0-9]+$ ]] && (( SERVERPORT >= 1 && SERVERPORT <= 65535 )) || die "SERVERPORT must be a port number."
    [[ $MTU =~ ^[0-9]+$ ]] && (( MTU >= 1280 && MTU <= 1500 )) || die "MTU must be between 1280 and 1500."
}

parse_peers() {
    if [[ $PEERS =~ ^[0-9]+$ ]]; then
        mapfile -t PEER_NAMES < <(seq 1 "$PEERS")
    else
        IFS=', ' read -ra PEER_NAMES <<< "$PEERS"
    fi
    (( ${#PEER_NAMES[@]} >= 1 && ${#PEER_NAMES[@]} <= 253 )) || die "PEERS must name between 1 and 253 peers."
    local name
    for name in "${PEER_NAMES[@]}"; do
        [[ $name =~ ^[A-Za-z0-9_-]+$ ]] || die "Peer name '$name' may only contain letters, digits, '-' and '_'."
    done

    IFS=', ' read -ra DAITA_NAMES <<< "$DAITA_PEERS"
    for name in "${DAITA_NAMES[@]}"; do
        [[ $name == all || " ${PEER_NAMES[*]} " == *" $name "* ]] || die "DAITA_PEERS names unknown peer '$name'."
    done
}

peer_id() { [[ $1 =~ ^[0-9]+$ ]] && echo "peer$1" || echo "peer_$1"; }

uses_daita() { [[ " ${DAITA_NAMES[*]} " == *" all "* || " ${DAITA_NAMES[*]} " == *" $1 "* ]]; }

make_keys() {
    local dir=$1
    mkdir -p "$dir"
    [[ -s $dir/privatekey ]] || wg genkey > "$dir/privatekey"
    wg pubkey < "$dir/privatekey" > "$dir/publickey"
}

assign_host_number() {
    local dir=$1 n
    [[ -s $dir/host ]] && return
    for n in {2..254}; do
        if ! grep -qsx "$n" /config/peer*/host; then
            echo "$n" > "$dir/host"
            return
        fi
    done
    die "No free addresses left in $INTERNAL_SUBNET/24. Delete unused peer folders from /config."
}

generate_peer() {
    local name=$1 id dir host address
    id=$(peer_id "$name")
    dir=/config/$id
    make_keys "$dir"
    [[ -s $dir/presharedkey ]] || wg genpsk > "$dir/presharedkey"
    assign_host_number "$dir"

    host=$(< "$dir/host")
    address="$NET4.$host/32"
    [[ -z $INTERNAL_SUBNET6 ]] || address+=", $INTERNAL_SUBNET6$host/128"

    local client_daita="" server_daita=""
    if uses_daita "$name"; then
        client_daita=$(daita gen client "$DAITA_MACHINES" "$DAITA_MAX_DECOY_FRAC")
        server_daita=$(daita gen server "$DAITA_MACHINES" "$DAITA_MAX_DECOY_FRAC")
    fi

    {
        echo "[Interface]"
        echo "PrivateKey = $(< "$dir/privatekey")"
        echo "Address = $address"
        echo "DNS = $PEERDNS"
        echo "MTU = $MTU"
        echo
        echo "[Peer]"
        echo "PublicKey = $(< /config/server/publickey)"
        echo "PresharedKey = $(< "$dir/presharedkey")"
        echo "AllowedIPs = $ALLOWEDIPS"
        echo "Endpoint = $SERVERURL:$SERVERPORT"
        [[ -z $client_daita ]] || echo "$client_daita"
    } > "$dir/$id.conf"

    {
        echo
        echo "[Peer]"
        echo "# $name"
        echo "PublicKey = $(< "$dir/publickey")"
        echo "PresharedKey = $(< "$dir/presharedkey")"
        echo "AllowedIPs = $address"
        [[ -z $server_daita ]] || echo "$server_daita"
    } >> /config/wg0.conf.tmp
}

generate_configs() {
    if [[ $SERVERURL == auto ]]; then
        # Line 2 of the saved settings is the last known address.
        SERVERURL=$(wget -qO- -T 10 https://ipv4.icanhazip.com) \
            || SERVERURL=$(sed -n 2p /config/.settings 2>/dev/null) \
            || die "Could not look up the public address. Set SERVERURL."
        log "Using public address $SERVERURL"
    fi
    [[ $SERVERURL != *:* || $SERVERURL == \[*\] ]] || SERVERURL="[$SERVERURL]"

    local settings name id stale=""
    settings=$(printf '%s\n' "$PEERS" "$SERVERURL" "$SERVERPORT" "$PEERDNS" "$INTERNAL_SUBNET" "$INTERNAL_SUBNET6" \
        "$ALLOWEDIPS" "$MTU" "$DAITA_PEERS" "$DAITA_MACHINES" "$DAITA_MAX_DECOY_FRAC")
    [[ -f /config/wg0.conf && -f /config/.settings && $(< /config/.settings) == "$settings" ]] || stale=1
    for name in "${PEER_NAMES[@]}"; do
        id=$(peer_id "$name")
        [[ -f /config/$id/$id.conf ]] || stale=1
    done
    if [[ -z $stale ]]; then
        log "Settings unchanged, using the existing configs"
        return
    fi

    log "Generating configs for: ${PEER_NAMES[*]}"
    make_keys /config/server
    {
        echo "[Interface]"
        echo "PrivateKey = $(< /config/server/privatekey)"
        echo "ListenPort = $LISTEN_PORT"
    } > /config/wg0.conf.tmp
    for name in "${PEER_NAMES[@]}"; do
        generate_peer "$name"
    done
    mv /config/wg0.conf.tmp /config/wg0.conf
    echo "$settings" > /config/.settings
}

start_gotatun() {
    # DAITA pads to the MTU, so set it before gotatun starts.
    ip tuntap add dev "$IFACE" mode tun
    ip link set dev "$IFACE" mtu "$MTU"

    # The old socket survives a container restart.
    rm -f "$SOCKET"

    # Dropping privileges needs a login user, which containers lack.
    WG_LOG_LEVEL=${LOG_LEVEL:-error} gotatun --foreground --disable-drop-privileges "$IFACE" &
    GOTATUN_PID=$!
    trap 'STOPPING=1; kill -TERM "$GOTATUN_PID" 2>/dev/null || true' TERM INT

    local i
    for i in {1..100}; do
        [[ ! -S $SOCKET ]] || return 0
        kill -0 "$GOTATUN_PID" 2>/dev/null || break
        sleep 0.1
    done
    die "gotatun did not start. Set LOG_LEVEL=debug for details."
}

configure_tunnel() {
    # Before the interface comes up, so no peer is served without DAITA.
    daita setconf "$IFACE" /config/wg0.conf || die "Could not configure gotatun."

    ip address add "$NET4.1/24" dev "$IFACE"
    [[ -z $INTERNAL_SUBNET6 ]] || ip -6 address add "${INTERNAL_SUBNET6}1/64" dev "$IFACE"
    ip link set dev "$IFACE" up

    add_firewall_rules iptables "$NET4.0/24"
    [[ -z $INTERNAL_SUBNET6 ]] || add_firewall_rules ip6tables "$INTERNAL_SUBNET6/64"

    # Like wg-quick, replace %i with the interface name.
    [[ -z ${POSTUP:-} ]] || bash -euo pipefail -c "${POSTUP//%i/$IFACE}" || die "POSTUP failed."
}

add_firewall_rules() {
    local cmd=$1 subnet=$2
    "$cmd" -A FORWARD -i "$IFACE" -j ACCEPT
    "$cmd" -A FORWARD -o "$IFACE" -j ACCEPT
    "$cmd" -t nat -A POSTROUTING -s "$subnet" ! -o "$IFACE" -j MASQUERADE
    "$cmd" -t mangle -A FORWARD -i "$IFACE" -p tcp --tcp-flags SYN,RST SYN -j TCPMSS --clamp-mss-to-pmtu
    "$cmd" -t mangle -A FORWARD -o "$IFACE" -p tcp --tcp-flags SYN,RST SYN -j TCPMSS --clamp-mss-to-pmtu
}

STOPPING=""
check_environment
parse_peers
mkdir -p /config
generate_configs
[[ -z ${PUID:-} ]] || chown -R "$PUID:${PGID:-$PUID}" /config
start_gotatun
configure_tunnel
log "Ready on UDP port $SERVERPORT"

status=0
wait "$GOTATUN_PID" || status=$?
if [[ -n $STOPPING ]]; then
    wait "$GOTATUN_PID" 2>/dev/null || true
    log "Stopped"
    exit 0
fi
die "gotatun exited unexpectedly (status $status)"
