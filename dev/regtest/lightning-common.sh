#!/usr/bin/env bash
# Shared helpers for the opt-in Core Lightning regtest business lane.

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
PROJECT="${KASSIBER_REGTEST_COMPOSE_PROJECT:-}"
if [ -z "$PROJECT" ]; then
  PROJECT="$(cd "$ROOT" && python3 -I -c 'import hashlib, os; print("kassiber-regtest-" + hashlib.sha256(os.getcwd().encode()).hexdigest()[:12])')"
fi
PROJECT="${PROJECT:-kassiber-regtest}"

COMPOSE_FILES=(
  -f "$ROOT/dev/regtest/compose.bitcoin.yml"
  -f "$ROOT/dev/regtest/compose.lightning.yml"
)

FAUCET_WALLET="${KASSIBER_REGTEST_LIGHTNING_FAUCET_WALLET:-kassiber-ln-faucet}"

docker_compose() {
  if docker info >/dev/null 2>&1 && docker compose version >/dev/null 2>&1; then
    docker compose "$@"
  elif sudo -n docker info >/dev/null 2>&1 && sudo -n docker compose version >/dev/null 2>&1; then
    sudo -n --preserve-env=KASSIBER_REGTEST_RPC_USER,KASSIBER_REGTEST_RPC_PASSWORD,KASSIBER_REGTEST_RPC_AUTH,KASSIBER_REGTEST_CLN_IMAGE,KASSIBER_REGTEST_LND_IMAGE,KASSIBER_REGTEST_LND_BACKUP_P2P_PORT,KASSIBER_REGTEST_LND_BACKUP_REST_PORT,KASSIBER_REGTEST_LND_BACKUP_RPC_PORT docker compose "$@"
  elif docker info >/dev/null 2>&1 && command -v docker-compose >/dev/null 2>&1; then
    docker-compose "$@"
  elif sudo -n docker info >/dev/null 2>&1 && sudo -n docker-compose version >/dev/null 2>&1; then
    sudo -n env \
      KASSIBER_REGTEST_RPC_USER="${KASSIBER_REGTEST_RPC_USER:-}" \
      KASSIBER_REGTEST_RPC_PASSWORD="${KASSIBER_REGTEST_RPC_PASSWORD:-}" \
      KASSIBER_REGTEST_RPC_AUTH="${KASSIBER_REGTEST_RPC_AUTH:-}" \
      KASSIBER_REGTEST_CLN_IMAGE="${KASSIBER_REGTEST_CLN_IMAGE:-}" \
      KASSIBER_REGTEST_LND_IMAGE="${KASSIBER_REGTEST_LND_IMAGE:-}" \
      KASSIBER_REGTEST_LND_BACKUP_P2P_PORT="${KASSIBER_REGTEST_LND_BACKUP_P2P_PORT:-}" \
      KASSIBER_REGTEST_LND_BACKUP_REST_PORT="${KASSIBER_REGTEST_LND_BACKUP_REST_PORT:-}" \
      KASSIBER_REGTEST_LND_BACKUP_RPC_PORT="${KASSIBER_REGTEST_LND_BACKUP_RPC_PORT:-}" \
      docker-compose "$@"
  else
    echo "Docker Compose is required for the Lightning regtest lane." >&2
    exit 2
  fi
}

compose() {
  docker_compose -p "$PROJECT" "${COMPOSE_FILES[@]}" "$@"
}

btc() {
  compose exec -T bitcoind bitcoin-cli \
    -regtest \
    -rpcuser="${KASSIBER_REGTEST_RPC_USER:?KASSIBER_REGTEST_RPC_USER is required}" \
    -rpcpassword="${KASSIBER_REGTEST_RPC_PASSWORD:?KASSIBER_REGTEST_RPC_PASSWORD is required}" \
    "$@" </dev/null
}

ensure_core_wallet() {
  local wallet="$1"
  if btc -rpcwallet="$wallet" getwalletinfo >/dev/null 2>&1; then
    return 0
  fi
  if btc loadwallet "$wallet" >/dev/null 2>&1; then
    return 0
  fi
  btc createwallet "$wallet" false false "" false true true >/dev/null
}

faucet_balance_ok() {
  local balance="$1"
  python3 -I -c 'import sys; sys.exit(0 if float(sys.argv[1]) >= 20 else 1)' "$balance"
}

mine_to_faucet() {
  local blocks="$1"
  local address
  address="$(btc -rpcwallet="$FAUCET_WALLET" getnewaddress "kassiber lightning faucet" bech32)"
  btc generatetoaddress "$blocks" "$address" >/dev/null
}

ensure_faucet_wallet() {
  ensure_core_wallet "$FAUCET_WALLET"
}

ensure_faucet_funds() {
  local blocks balance
  ensure_faucet_wallet
  blocks="$(btc getblockcount)"
  if [ "$blocks" -lt 120 ]; then
    mine_to_faucet "$((120 - blocks))"
  fi
  balance="$(btc -rpcwallet="$FAUCET_WALLET" getbalance)"
  if ! faucet_balance_ok "$balance"; then
    # Historical regtest demos can be many subsidy halvings old. Their known
    # external actor retains early coinbase funds; never guess another wallet.
    local funding_wallet="${KASSIBER_REGTEST_LIGHTNING_FUNDING_WALLET:-}"
    if [ -n "$funding_wallet" ]; then
      local address
      address="$(btc -rpcwallet="$FAUCET_WALLET" getnewaddress "lightning faucet seed" bech32)" || return 1
      if ! btc -rpcwallet="$funding_wallet" sendtoaddress "$address" 20 >/dev/null; then
        echo "Could not seed the Lightning faucet from the configured regtest funding wallet." >&2
        return 1
      fi
      mine_to_faucet 1 || return 1
    else
      mine_to_faucet 120 || return 1
    fi
    balance="$(btc -rpcwallet="$FAUCET_WALLET" getbalance)" || return 1
    if ! faucet_balance_ok "$balance"; then
      echo "Lightning faucet needs at least 20 regtest BTC. Configure KASSIBER_REGTEST_LIGHTNING_FUNDING_WALLET for a chain past its early subsidy eras." >&2
      return 1
    fi
  fi
}

sat_to_btc() {
  python3 -I -c 'from decimal import Decimal; import sys
sat = Decimal(int(sys.argv[1]))
print(f"{sat / Decimal(100000000):.8f}")' "$1"
}

wallet_balance_sat() {
  local wallet="$1"
  btc -rpcwallet="$wallet" getbalance | python3 -I -c 'from decimal import Decimal; import sys
print(int(Decimal(sys.stdin.read().strip() or "0") * Decimal(100000000)))'
}

cln() {
  local service="$1"
  shift
  compose exec -T "$service" lightning-cli --network=regtest "$@" </dev/null
}

lnd() {
  compose exec -T lnd_merchant_backup \
    lncli --network=regtest --rpcserver=localhost:10009 "$@" </dev/null
}

json_get() {
  local key="$1"
  python3 -I -c 'import json, sys
data = json.load(sys.stdin)
value = data
for part in sys.argv[1].split("."):
    if isinstance(value, dict):
        value = value.get(part)
    else:
        value = None
        break
if value is None:
    print("")
elif isinstance(value, bool):
    print("true" if value else "false")
else:
    print(value)' "$key"
}

json_msat_to_sat() {
  python3 -I -c 'import json, sys
allowed_statuses = set(sys.argv[1:] or ["confirmed", "unconfirmed"])
def parse_msat(value):
    if value in (None, ""):
        return 0
    if isinstance(value, dict):
        for key in ("msat", "millisatoshis", "millisatoshi"):
            if key in value:
                return parse_msat(value[key])
        return 0
    if isinstance(value, int):
        return value
    text = str(value).strip().lower().replace(",", "")
    if text.endswith("msat"):
        return int(float(text[:-4] or "0"))
    if text.endswith("sat"):
        return int(float(text[:-3] or "0") * 1000)
    if text.endswith("btc"):
        return int(float(text[:-3] or "0") * 100_000_000_000)
    return int(float(text or "0"))
data = json.load(sys.stdin)
total = 0
for output in data.get("outputs", []):
    if output.get("reserved_to_block"):
        continue
    status = output.get("status")
    if status not in allowed_statuses:
        continue
    total += parse_msat(output.get("amount_msat"))
print(total // 1000)' "$@"
}

cln_id() {
  cln "$1" getinfo | python3 -I -c 'import json, sys; print(json.load(sys.stdin).get("id") or "")'
}

lnd_id() {
  lnd getinfo | python3 -I -c 'import json, sys; print(json.load(sys.stdin).get("identity_pubkey") or "")'
}

cln_alias() {
  cln "$1" getinfo | python3 -I -c 'import json, sys; print(json.load(sys.stdin).get("alias") or "")'
}

cln_new_address() {
  cln "$1" newaddr bech32 | python3 -I -c 'import json, sys; data=json.load(sys.stdin); print(data.get("bech32") or data.get("p2tr") or data.get("address") or "")'
}

lnd_new_address() {
  lnd newaddress p2wkh | python3 -I -c 'import json, sys; print(json.load(sys.stdin).get("address") or "")'
}

cln_onchain_sat() {
  cln "$1" listfunds | json_msat_to_sat confirmed
}

cln_any_onchain_sat() {
  cln "$1" listfunds | json_msat_to_sat confirmed unconfirmed
}

lnd_onchain_sat() {
  lnd walletbalance | python3 -I -c 'import json, sys
data = json.load(sys.stdin)
print(int(data.get("confirmed_balance") or 0))'
}

lnd_any_onchain_sat() {
  lnd walletbalance | python3 -I -c 'import json, sys
data = json.load(sys.stdin)
print(int(data.get("total_balance") or 0))'
}

cln_has_channel_with_peer() {
  local service="$1"
  local peer_id="$2"
  cln "$service" listpeerchannels | python3 -I -c 'import json, sys
peer_id = sys.argv[1]
data = json.load(sys.stdin)
for channel in data.get("channels", []):
    if channel.get("peer_id") != peer_id:
        continue
    state = str(channel.get("state") or "").lower()
    if "closing" in state or "closed" in state or "onchain" in state:
        continue
    sys.exit(0)
sys.exit(1)' "$peer_id"
}

cln_has_normal_channel_with_peer() {
  local service="$1"
  local peer_id="$2"
  cln "$service" listpeerchannels | python3 -I -c 'import json, sys
peer_id = sys.argv[1]
data = json.load(sys.stdin)
for channel in data.get("channels", []):
    if channel.get("peer_id") != peer_id:
        continue
    if str(channel.get("state") or "").lower() == "channeld_normal":
        sys.exit(0)
sys.exit(1)' "$peer_id"
}

cln_channel_count_normal() {
  cln "$1" listpeerchannels | python3 -I -c 'import json, sys
data = json.load(sys.stdin)
count = 0
for channel in data.get("channels", []):
    if str(channel.get("state") or "").lower() == "channeld_normal":
        count += 1
print(count)'
}

lnd_channel_count_active() {
  lnd listchannels | python3 -I -c 'import json, sys
data = json.load(sys.stdin)
count = 0
for channel in data.get("channels", []):
    if channel.get("active"):
        count += 1
print(count)'
}

lnd_has_channel_with_peer() {
  local peer_id="$1"
  lnd listchannels | python3 -I -c 'import json, sys
peer_id = sys.argv[1]
data = json.load(sys.stdin)
for channel in data.get("channels", []):
    if channel.get("remote_pubkey") == peer_id:
        sys.exit(0)
sys.exit(1)' "$peer_id"
}

lnd_has_pending_channel_with_peer() {
  local peer_id="$1"
  lnd pendingchannels | python3 -I -c 'import json, sys
peer_id = sys.argv[1]
data = json.load(sys.stdin)
for key in ("pending_open_channels", "waiting_close_channels", "pending_closing_channels"):
    for entry in data.get(key, []) or []:
        channel = entry.get("channel") or entry
        if channel.get("remote_node_pub") == peer_id or channel.get("remote_pubkey") == peer_id:
            sys.exit(0)
sys.exit(1)' "$peer_id"
}

lnd_readonly_macaroon_hex() {
  compose exec -T lnd_merchant_backup \
    cat /root/.lnd/data/chain/bitcoin/regtest/readonly.macaroon \
    | od -An -tx1 -v | tr -d ' \n'
  printf '\n'
}
