#!/usr/bin/env bash
# Exercise the source-to-proof connection on disposable copies. This is a
# maintenance check, separate from the fast local gate.
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/../.."
work="$(mktemp -d "${TMPDIR:-/tmp}/kassiber-proof-tests.XXXXXXXX")"
trap 'rm -rf "$work"' EXIT
engine=tax-engine/core/src
calendar=crates/tax-countries/src/calendar.rs
custody=crates/custody/src/interpretation
for file in rust-toolchain.toml scripts/verify.sh dev/verus/releases.sha256 dev/verus/*.rs \
  "$engine"/{ledger/walk,ledger/regimes,ledger/normalize,time,austria,cursor,methods,pool,wallets}.rs "$calendar" \
  "$custody"/{amount_time,shared_transaction,fifo}.rs \
  crates/custody/src/quantity/{allocation,arbitration,runtime}.rs crates/custody/src/finalized_projection/composition.rs \
  crates/reports/src/{lib,year_handoff,export_request}.rs crates/journals/src/report_blockers.rs; do
  mkdir -p "$work/$(dirname "$file")"
  cp "$file" "$work/$file"
done
verify="$work/scripts/verify.sh"
"$verify"

# A shared data directory opts in only the installed OS and architecture.
(
  export XDG_DATA_HOME="$work/data"
  base="$XDG_DATA_HOME/kassiber-verus"
  mkdir -p "$work/bin" "$base/old/verus-arm64-linux" "$base/old/verus-x86-macos"
  printf '%s\n' '#!/bin/sh' 'case "$1" in -s) echo Linux ;; -m) echo x86_64 ;; esac' > "$work/bin/uname"
  chmod +x "$work/bin/uname"
  export PATH="$work/bin:$PATH"
  "$verify" --if-installed
  mkdir -p "$base/old/verus-x86-linux"
  if "$verify" --if-installed > "$work/output" 2>&1 || ! grep -Fq 'is missing' "$work/output"; then
    echo "A stale Verus install for this platform must require an upgrade" >&2
    exit 1
  fi
)

reject() {
  local suite=$1 file=$2 edit=$3 reason=$4
  sed "$edit" "$file" > "$work/$file"
  if cmp -s "$file" "$work/$file"; then
    echo "Mutation did not change $file after $edit" >&2
    exit 1
  fi
  if "$verify" "$suite" > "$work/output" 2>&1 || ! grep -Fq "$reason" "$work/output"; then
    cat "$work/output" >&2
    echo "Expected '$reason' for $file after $edit" >&2
    exit 1
  fi
  cp "$file" "$work/$file"
  echo "Rejected $edit in $file"
}

wrong='error: postcondition not satisfied'
reject tax "$engine/ledger/walk.rs" 's|first \* total_fee / gross|(first * total_fee + gross / 2) / gross|' "$wrong"
reject tax "$engine/ledger/walk.rs" 's|\.div_ceil(gross)| / gross|' "$wrong"
reject tax "$engine/time.rs" 's/i128::from(later.us) - i128::from(earlier.us)/i128::from(later.us - earlier.us)/' 'possible arithmetic underflow/overflow'
reject tax "$engine/austria.rs" 's/1_614_553_200_000_000/1_614_553_200_000_001/' "$wrong"
reject tax "$engine/ledger/regimes.rs" 's/instant.us < NEU_CUTOFF_US/instant.us <= NEU_CUTOFF_US/' "$wrong"
reject tax "$calendar" 's/2 if is_leap(year) => 29/2 if is_leap(year) => 28/' "$wrong"
reject custody "$custody/amount_time.rs" 's/gross \/ 100/gross \/ 99/' "$wrong"
reject custody "$custody/shared_transaction.rs" 's/payment -= cut - start;/payment = 0;/' "$wrong"
reject custody "$custody/shared_transaction.rs" 's/push(hash, start, \*end, kind)/push(hash, *end, *end, kind)/' "$wrong"
reject custody "$custody/amount_time.rs" 's/fn fee_ceiling(/fn renamed(/' 'missing verification anchor'

# Tax lots, transfers and Austrian pools.
reject tax "$engine/methods.rs" 's/self.partial\[lot\] = Some(zero());/self.partial[lot] = None;/' "$wrong"
reject tax "$engine/methods.rs" 's/Ok(Some(state.take(lots, lot, amount)?))/Ok(None)/' "$wrong"
reject tax "$engine/methods.rs" 's/Ok(Selection {/self.partial[lot] = None; Ok(Selection {/' "$wrong"
reject tax "$engine/methods.rs" 's/None => self.from_index += 1/None => self.from_index += 0/' 'invariant not satisfied'
reject tax "$engine/cursor.rs" 's/self.state.partial\[\*lot\] = Some(amount.clone());/self.state.partial[*lot] = None;/' "$wrong"
reject tax "$engine/cursor.rs" 's/sub(\&selection.amount, \&needed)?/selection.amount.clone()/' "$wrong"
reject tax "$engine/wallets.rs" 's/portion.amount = add(\&portion.amount, \&amount)?/portion.amount = amount/' "$wrong"
reject tax "$engine/wallets.rs" 's/\*cost = add(cost, \&moved)?;/*cost = sub(cost, \&moved)?;/' "$wrong"
reject tax "$engine/wallets.rs" 's/mul(unit, amount)?/mul(unit, unit)?/' "$wrong"
reject tax "$engine/pool.rs" 's/div(\&self.cost, \&self.qty)/div(\&self.qty, \&self.cost)/' "$wrong"
reject tax "$engine/pool.rs" 's/mul(amount, average)/mul(amount, amount)/' "$wrong"
reject tax "$engine/pool.rs" 's/remaining)?, \&view.crypto_in/remaining)?, remaining/' "$wrong"
reject tax "$engine/pool.rs" 's/gt13(\&mul(\&unit, \&taken)?, cost)?/gt13(cost, \&mul(\&unit, \&taken)?)?/' "$wrong"
reject tax "$engine/pool.rs" 's/div(cost, \&taken)?/div(\&taken, cost)?/' "$wrong"
reject tax "$engine/pool.rs" 's/map_err(Clone::clone)? == pool/map_err(Clone::clone)? != pool/' "$wrong"
reject tax "$engine/pool.rs" 's/lt13(needed, available)/lt13(available, needed)/' "$wrong"
reject tax "$engine/pool.rs" 's/Regime::Neu, Some(\&pool))?/Regime::Neu, None)?/' 'missing verification anchor'

# Admission, partial allocations, holds, and same-time siblings.
quantity=crates/custody/src/quantity
projection=crates/custody/src/finalized_projection/composition.rs
reject custody "$quantity/allocation.rs" 's/requested > sink_total/requested >= sink_total/' 'assertion failed'
reject custody "$custody/fifo.rs" 's/remaining -= amount/remaining -= amount + 1/' 'review divergence'
reject custody "$quantity/runtime.rs" 's/if direct.contains/if !direct.contains/' "$wrong"
reject custody "$quantity/runtime.rs" 's/o\[0\] < b\[0\]/o[0] <= b[0]/' "$wrong"
reject custody "$projection" 's/if !eligible.contains/if eligible.contains/' "$wrong"
reject custody "$projection" 's/quarantines.basis(source, standalone)?;/quarantines.basis(source, false)?;/' 'missing verification anchor'
reject custody "$projection" 's/|| target.is_some_and/\&\& target.is_some_and/' "$wrong"
reject custody "$projection" 's/|| blocked_anchors.contains/\&\& blocked_anchors.contains/' "$wrong"
reject custody "$engine/ledger/normalize.rs" 's/|| rows\[pair.inbound\]/\&\& rows[pair.inbound]/' "$wrong"

# Draft access must never bypass the strict branch of a final report.
reports=crates/reports/src
reject reports "$reports/lib.rs" 's/if !issues.is_empty()/if issues.is_empty()/' "$wrong"
reject reports "$reports/lib.rs" 's/return Err(AppError::new("custody_quantity_unresolved"/if !issues.is_empty() { return Ok(()); } return Err(AppError::new("custody_quantity_unresolved"/' "$wrong"
reject reports "$reports/lib.rs" 's/if draft {/if !draft {/' "$wrong"
reject reports "$reports/lib.rs" 's/!= int(profile, "last_processed_input_version")/!= int(profile, "journal_input_version")/' "$wrong"
reject reports "$reports/export_request.rs" 's/if scans.is_empty()/if !scans.is_empty()/' "$wrong"
reject reports "$reports/export_request.rs" 's/if count == 0/if count <= 1/' "$wrong"
reject reports "$reports/year_handoff.rs" 's/)? <= 0 {/)? < 0 {/' "$wrong"
reject reports crates/journals/src/report_blockers.rs 's/Value::Bool(blockers.is_empty())/Value::Bool(true)/' "$wrong"
reject tax "$engine/pool.rs" 's/if alt \&\& neu {/if alt \&\& !neu {/' "$wrong"
reject tax "$engine/wallets.rs" 's/holdings.put(to, \*lot/holdings.put(from, *lot/' 'missing verification anchor'
reject custody "$quantity/arbitration.rs" 's/if winners.len() != 1/if winners.len() > 2/' "$wrong"
reject custody "$quantity/arbitration.rs" 's/if suspense {/if !suspense {/' "$wrong"

# A defect shared by both allocators must fail the proof itself, even
# though the source comparison still agrees.
sed 's/remaining -= amount;/remaining -= amount + 1;/' "$custody/fifo.rs" > "$work/$custody/fifo.rs"
reject custody "$quantity/allocation.rs" 's/remaining -= amount;/remaining -= amount + 1;/' 'precondition not satisfied'
cp "$custody/fifo.rs" "$work/$custody/fifo.rs"
