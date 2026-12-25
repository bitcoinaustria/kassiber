//! SQL projection rules mirrored from core/ui_snapshot.py; no journal computation.
pub(super) const GROUP: &str = r#"COALESCE(
          (
            SELECT 'decision:' || first_decision.decision_id
            FROM (
              SELECT decision.decision_id AS decision_id,
                     decision.occurred_at AS occurred_at
              FROM journal_custody_decisions decision
              WHERE decision.profile_id = t.profile_id
                AND decision.source_transaction_id = t.id
              UNION ALL
              SELECT decision.decision_id, decision.occurred_at
              FROM journal_custody_decisions decision
              WHERE decision.profile_id = t.profile_id
                AND decision.target_transaction_id = t.id
            ) first_decision
            ORDER BY first_decision.occurred_at, first_decision.decision_id
            LIMIT 1
          ),
          (
            SELECT 'relation:' || first_relation.relation_id
            FROM (
              SELECT relation.relation_id AS relation_id,
                     relation.occurred_at AS occurred_at
              FROM journal_custody_economic_relations relation
              WHERE relation.profile_id = t.profile_id
                AND relation.source_transaction_id = t.id
                AND relation.relation_kind = 'conversion'
                AND relation.target_transaction_id IS NOT NULL
              UNION ALL
              SELECT relation.relation_id, relation.occurred_at
              FROM journal_custody_economic_relations relation
              WHERE relation.profile_id = t.profile_id
                AND relation.target_transaction_id = t.id
                AND relation.relation_kind = 'conversion'
            ) first_relation
            ORDER BY first_relation.occurred_at, first_relation.relation_id
            LIMIT 1
          ),
          'tx:' || t.id
        )"#;

pub(super) const TRANSFER: &str = r#"
        EXISTS (
          SELECT 1
          FROM journal_custody_decisions decision
          WHERE decision.profile_id = t.profile_id
            AND decision.source_asset = decision.target_asset
            AND (
              decision.source_transaction_id = t.id
              OR decision.target_transaction_id = t.id
            )
        )
        "#;

pub(super) const SWAP: &str = r#"
        EXISTS (
          SELECT 1
          FROM journal_custody_economic_relations relation
          WHERE relation.profile_id = t.profile_id
            AND relation.relation_kind = 'conversion'
            AND relation.target_transaction_id IS NOT NULL
            AND (
              relation.source_transaction_id = t.id
              OR relation.target_transaction_id = t.id
            )
        )
        "#;

pub(super) const PAYMENT: &str = r#"CASE
          WHEN lower(t.asset) = 'lbtc'
            OR lower(w.kind) IN ('liquid')
            OR lower(w.config_json) LIKE '%"chain"%liquid%'
            THEN 'Liquid'
          WHEN lower(w.kind) IN ('lnd', 'core-ln', 'coreln', 'nwc', 'phoenix')
            THEN 'Lightning'
          WHEN lower(w.kind) IN (
              'kraken', 'bitstamp', 'coinbase', 'bitpanda', 'bitvavo', 'bitfinex', 'bitcoinde', 'river', 'binance',
              'bullbitcoin', 'coinfinity', 'strike', 'exchange', '21bitcoin', 'pocketbitcoin', 'relai', 'traderepublic',
              'bisq'
            )
            THEN 'Exchange'
          WHEN lower(w.kind) IN (
              'address', 'descriptor', 'xpub', 'samourai', 'wasabi',
              'silent-payment', 'ledgerlive'
            )
            THEN 'On-chain'
          WHEN lower(w.kind) = 'coinosv3' AND json_valid(t.raw_json)
            AND json_extract(t.raw_json, '$.source') = 'coinosv3_csv'
            THEN CASE json_extract(t.raw_json, '$.rail')
              WHEN 'ark' THEN 'Ark'
              WHEN 'lightning' THEN 'Lightning'
              ELSE 'On-chain'
            END
          WHEN lower(w.kind) = 'custom' AND json_valid(t.raw_json)
            AND json_extract(t.raw_json, '$.source') = 'btcpay_bark_wallet'
            THEN CASE
              WHEN lower(COALESCE(json_extract(t.raw_json, '$.kind'), '')) LIKE 'lightning%'
                THEN 'Lightning'
              WHEN lower(COALESCE(json_extract(t.raw_json, '$.kind'), '')) LIKE '%onchain%'
                OR lower(COALESCE(json_extract(t.raw_json, '$.kind'), '')) IN ('offboard', 'board', 'exit', 'exit-fee', 'exit-claim')
                THEN 'On-chain'
              ELSE 'Ark'
            END
          WHEN lower(w.kind) = 'custom' AND json_valid(t.raw_json)
            AND json_extract(t.raw_json, '$.source') = 'btcpay_payment_ledger'
            THEN CASE
              WHEN upper(COALESCE(json_extract(t.raw_json, '$.payment_method_id'), '')) LIKE '%-LN%'
                OR upper(COALESCE(json_extract(t.raw_json, '$.payment_method_id'), '')) LIKE '%LIGHTNING%'
                THEN 'Lightning'
              WHEN upper(COALESCE(json_extract(t.raw_json, '$.payment_method_id'), '')) LIKE '%ARK%'
                THEN 'Ark'
              WHEN upper(COALESCE(json_extract(t.raw_json, '$.payment_method_id'), '')) LIKE '%CASHU%'
                THEN 'Ecash'
              ELSE 'On-chain'
            END
          WHEN lower(w.kind) = 'custom' AND json_valid(w.config_json)
            AND json_extract(w.config_json, '$.sync_source') = 'btcpay'
            THEN CASE
              WHEN upper(COALESCE(json_extract(w.config_json, '$.payment_method_id'), '')) LIKE '%ARK%'
                THEN 'Ark'
              WHEN upper(COALESCE(json_extract(w.config_json, '$.payment_method_id'), '')) LIKE '%-LN%'
                THEN 'Lightning'
              ELSE 'On-chain'
            END
          WHEN lower(w.label) LIKE '%liquid%' OR lower(w.label) LIKE '%lbtc%'
            THEN 'Liquid'
          WHEN lower(w.label) LIKE '%lightning%' OR lower(w.label) LIKE '%phoenix%'
            OR lower(w.label) LIKE '% ln%' OR lower(w.label) LIKE 'ln %'
            OR lower(w.label) LIKE '%(ln)%'
            THEN 'Lightning'
          WHEN lower(w.label) LIKE '%exchange%' THEN 'Exchange'
          ELSE 'On-chain'
        END"#;

pub(super) const STATUS: &str = r#"CASE
          WHEN lower(COALESCE(t.review_status, '')) IN
               ('review', 'needs_review', 'needs-review', 'blocked', 'quarantined')
            OR jq.reason IS NOT NULL
            THEN 'review'
          WHEN lower(COALESCE(t.review_status, '')) IN ('failed', 'error')
            THEN 'failed'
          WHEN lower(COALESCE(t.review_status, '')) IN ('completed', 'complete')
            THEN 'completed'
          WHEN lower(COALESCE(t.review_status, '')) = 'pending'
            THEN 'pending'
          WHEN t.confirmed_at IS NULL
            THEN 'pending'
          ELSE 'completed'
        END"#;
pub(super) const AMOUNT: &str = r#"(CASE
      WHEN t.direction = 'outbound'
       AND lower(COALESCE(t.kind, '')) NOT IN (
         'chain-swap', 'consolidation', 'peg-in', 'peg-out', 'rebalance',
         'reverse-submarine-swap', 'submarine-swap', 'swap', 'swap-refund',
         'transfer'
       )
        THEN -1
      ELSE 1
    END) * (CASE
      WHEN t.direction = 'outbound'
       AND COALESCE(t.amount, 0) = 0
       AND COALESCE(t.fee, 0) > 0
        THEN ABS(t.fee)
      ELSE ABS(COALESCE(t.amount, 0))
    END)"#;

pub(super) const FIAT_VALUE: &str = r#"(CASE
      WHEN t.direction = 'outbound'
       AND lower(COALESCE(t.kind, '')) NOT IN (
         'chain-swap', 'consolidation', 'peg-in', 'peg-out', 'rebalance',
         'reverse-submarine-swap', 'submarine-swap', 'swap', 'swap-refund',
         'transfer'
       )
        THEN -1
      ELSE 1
    END) * (COALESCE(
      CASE
        WHEN CAST(t.fiat_value AS REAL) > 0
          THEN ABS(CAST(t.fiat_value AS REAL))
      END,
      CASE
        WHEN CAST(t.fiat_rate AS REAL) > 0
          THEN CAST((CASE
      WHEN t.direction = 'outbound'
       AND COALESCE(t.amount, 0) = 0
       AND COALESCE(t.fee, 0) > 0
        THEN ABS(t.fee)
      ELSE ABS(COALESCE(t.amount, 0))
    END) AS REAL)
               / 100000000000.0 * CAST(t.fiat_rate AS REAL)
      END
    ))"#;

pub(super) const FEE: &str = r#"COALESCE(t.fee, 0)"#;

/// A payment nobody has explained yet. The desktop asks about exactly these.
/// Any name, note, tag, classification, loan mark or commercial link counts
/// as an explanation. A quarantined row already has its own review question.
/// No index leads with a commercial link's transaction, so read them once.
pub(super) const QUESTION: &str = r#"(CASE
          WHEN t.excluded=0 AND jq.reason IS NULL AND COALESCE(t.amount,0)>0
            AND trim(COALESCE(t.kind_override,''))=''
            AND lower(trim(COALESCE(t.kind,''))) IN
                ('','deposit','withdrawal','receive','received','send','sent')
            AND t.taxability_override IS NULL
            AND trim(COALESCE(t.at_regime_override,''))='' AND trim(COALESCE(t.at_category_override,''))=''
            AND trim(COALESCE(t.counterparty,''))='' AND trim(COALESCE(t.note,''))=''
            AND (trim(COALESCE(t.description,''))=''
              OR t.description GLOB 'Synced from *'
              OR t.description GLOB 'Silent Payment sync from *')
            AND NOT EXISTS(SELECT 1 FROM transaction_tags x WHERE x.transaction_id=t.id)
            AND NOT EXISTS(SELECT 1 FROM loan_legs x WHERE x.profile_id=t.profile_id AND x.transaction_id=t.id AND x.deleted_at IS NULL)
            AND t.id NOT IN (SELECT x.transaction_id FROM commercial_links x WHERE x.transaction_id IS NOT NULL AND x.state!='rejected')
            THEN 1 ELSE 0
        END)"#;

/// Paid out by an exchange, with nothing in the book that received it. The
/// importer's own wording is no explanation here: it names the exchange.
/// Bisq's payouts leave a trade escrow and are matched by its import.
pub(super) const UNARRIVED: &str = r#"(CASE
          WHEN t.excluded=0 AND jq.reason IS NULL AND COALESCE(t.amount,0)>0
            AND t.direction='outbound' AND lower(trim(COALESCE(t.kind,'')))='withdrawal'
            AND lower(w.kind) IN (
              'kraken', 'bitstamp', 'coinbase', 'bitpanda', 'bitvavo', 'bitfinex', 'bitcoinde', 'river', 'binance',
              'bullbitcoin', 'coinfinity', 'strike', 'exchange', '21bitcoin', 'pocketbitcoin', 'relai', 'traderepublic')
            AND trim(COALESCE(t.kind_override,''))=''
            AND t.taxability_override IS NULL
            AND trim(COALESCE(t.at_regime_override,''))='' AND trim(COALESCE(t.at_category_override,''))=''
            AND trim(COALESCE(t.note,''))=''
            AND NOT EXISTS(SELECT 1 FROM transaction_tags x WHERE x.transaction_id=t.id)
            AND NOT EXISTS(SELECT 1 FROM loan_legs x WHERE x.profile_id=t.profile_id AND x.transaction_id=t.id AND x.deleted_at IS NULL)
            AND t.id NOT IN (SELECT x.transaction_id FROM commercial_links x WHERE x.transaction_id IS NOT NULL AND x.state!='rejected')
            THEN 1 ELSE 0
        END)"#;
