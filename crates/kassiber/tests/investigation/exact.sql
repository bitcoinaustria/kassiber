-- 240 independent observations on opposite sides of 120 provider swaps.
DELETE FROM transactions;
UPDATE wallets SET kind='descriptor', config_json='{"network":"main"}';
WITH RECURSIVE seq(i) AS (SELECT 1 UNION ALL SELECT i+1 FROM seq WHERE i<120),
legs(direction,prefix,wallet) AS (VALUES ('outbound','send-','source-wallet'),('inbound','receive-','sink-wallet'))
INSERT INTO transactions(id,workspace_id,profile_id,wallet_id,fingerprint,external_id,occurred_at,direction,asset,amount,fee,raw_json,created_at)
SELECT prefix||i,'ws','profile',wallet,prefix||i,printf('%064x',2*i+(direction='inbound')),
'2025-03-10T09:00:00Z',direction,'BTC',100000000+i,0,
json_object('provider','boltz','swap_id','swap-'||i,'flow','chain','network','main','chain','bitcoin',
'txid',printf('%064x',2*i+(direction='inbound')),'send_txid',printf('%064x',2*i),'receive_txid',printf('%064x',2*i+1),
'send_amount_msat',100000000+i,'receive_amount_msat',100000000+i),'2025-03-10'
FROM seq CROSS JOIN legs;
