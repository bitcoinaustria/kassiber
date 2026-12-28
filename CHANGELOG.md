# Changelog

## Unreleased

- **Desktop updates** show verified release notes and suggest a package for your computer. Click **Download & verify** to follow its progress and check the file against the signed release. Opening the installer takes a separate click.
- **Upgrade restore points** save all books locally before a database migration. Unencrypted books stay unencrypted. Review storage, preview a restore or delete older copies in **Settings → Data & storage**.
- **Release verification** covers the signed Git tag, exact source revision, changelog, proof archive and all packages. Each release uses the same authorized key for the tag and manifest.
- **Updates on hold:** Kassiber no longer offers a release that the maintainers have put on hold on GitHub.
- **Release signers** include a second key, `hasch`, which can sign releases after the first one that ships it.

## 1.0.0-alpha.8

### Breaking changes

- Confirmed BTCPay sales are now revenue of the business (`customer_payment`) instead of income from crypto assets, so an Austrian report no longer states them in KZ 172. Opening a book changes the sales recorded so far ([`f9f3a6a15`](https://github.com/bitcoinaustria/kassiber/commit/f9f3a6a151edc1909cb3c0ddec2ceaa83652cd72)).
- A BTCPay store's coins now appear after every sync. Once such a wallet has synced with this version, alpha.7 and older can no longer open the project. Back up your books before you upgrade ([`7316783bc`](https://github.com/bitcoinaustria/kassiber/commit/7316783bce493ab7d0055f4efa26e1682fa02c21)).
- Trades from Strike, Coinfinity, Pocket, and Bull Bitcoin now count their fee, and a sale's total applies to the amount without the network fee. Tax figures of such trades change: affected books ask once to be processed again, and alpha.7 and older then refuse them ([#1236](https://github.com/bitcoinaustria/kassiber/pull/1236), [#1237](https://github.com/bitcoinaustria/kassiber/pull/1237)).
- The Austrian tax report PDF shows current holdings only on request, with `--include-snapshot` or **Show current balances** ([#1211](https://github.com/bitcoinaustria/kassiber/pull/1211)).

### Added

- **Kassiber Proof:** export a tax report or a source of funds with a zero-knowledge proof. The recipient sees offline that an approved program computed its figures, without seeing your entries ([#1189](https://github.com/bitcoinaustria/kassiber/pull/1189)).
- **Kassiber Proof:** prove the figures of the Austrian E 1kv and the German Anlage SO, and that all coins of a deposit were in your own wallets before a day ([#1232](https://github.com/bitcoinaustria/kassiber/pull/1232), [#1233](https://github.com/bitcoinaustria/kassiber/pull/1233), [#1235](https://github.com/bitcoinaustria/kassiber/pull/1235)).
- **Trades between two people:** compare bank payments with the Bitcoin movements around their date, and book the trade with its exact price ([#1214](https://github.com/bitcoinaustria/kassiber/pull/1214), [#1216](https://github.com/bitcoinaustria/kassiber/pull/1216), [#1218](https://github.com/bitcoinaustria/kassiber/pull/1218)).
- **Refunds:** link a customer's refund to its sale. An Austrian book with the moving average takes the coins out at the value of the sale. If less cost is left there, it takes that, and the difference is a gain ([`256f86374`](https://github.com/bitcoinaustria/kassiber/commit/256f863745c749029b8b7196e3bb4913fadb8551)).
- **Wallets:** turn on live updates to sync a wallet as soon as its own Electrum server reports a change ([#1203](https://github.com/bitcoinaustria/kassiber/pull/1203), [#1220](https://github.com/bitcoinaustria/kassiber/pull/1220)).
- **Wallets:** import a public account from animated QR codes (BC-UR and BBQR) or over USB from a Trezor, Jade, or Specter DIY. The USB support for these three has not been tested on real devices yet ([#1195](https://github.com/bitcoinaustria/kassiber/pull/1195), [#1215](https://github.com/bitcoinaustria/kassiber/pull/1215), [#1198](https://github.com/bitcoinaustria/kassiber/pull/1198)).
- **Wallets:** pick a picture and color for each wallet, and start new wallets on the server the book's other wallets use ([#1197](https://github.com/bitcoinaustria/kassiber/pull/1197), [#1210](https://github.com/bitcoinaustria/kassiber/pull/1210)).
- **Addresses:** read and paste them in groups of four, and check a signed message for an address ([#1194](https://github.com/bitcoinaustria/kassiber/pull/1194), [#1204](https://github.com/bitcoinaustria/kassiber/pull/1204)).
- **Imports:** read exports from Bitpanda, Relai, and Trade Republic (Bitcoin rows only), and find each exchange listed once ([#1224](https://github.com/bitcoinaustria/kassiber/pull/1224), [#1226](https://github.com/bitcoinaustria/kassiber/pull/1226), [#1228](https://github.com/bitcoinaustria/kassiber/pull/1228)).
- **Imports:** open bank statements and public wallet exports from Smart Import in their own review ([#1205](https://github.com/bitcoinaustria/kassiber/pull/1205)).
- **Reports:** compare a CoinTracking or Blockpit export with the book in every crypto asset ([#1199](https://github.com/bitcoinaustria/kassiber/pull/1199)).
- **Tax tab:** see in place which acquisitions a gain came from ([`72f71e90f`](https://github.com/bitcoinaustria/kassiber/commit/72f71e90fab514c479fbcb46584b09cb46a85f0e)).
- **Transfers:** preview up to 250 exact transfers with their tax effect and link them in one step ([#1217](https://github.com/bitcoinaustria/kassiber/pull/1217)).
- **Loans:** mark collateral and borrowed bitcoin in the label list, next to every page. Switching **Taxable** off and on no longer changes the tax category ([#1227](https://github.com/bitcoinaustria/kassiber/pull/1227), [`4da4e7447`](https://github.com/bitcoinaustria/kassiber/commit/4da4e74471c355cbee090cbb74b05a1f0b55b826)).
- **Books:** delete a single book with its files, and move a book by deleting its chats first ([`f675c5307`](https://github.com/bitcoinaustria/kassiber/commit/f675c5307d8b12544927476c6f5641ddec31ccca), [`6974c01c0`](https://github.com/bitcoinaustria/kassiber/commit/6974c01c0391f51bf8dba3a84329e3f77e01013c)).

### Fixed

- **Tax:** price a sale by the amount sold, without the network fee. Part of the proceeds was missing before ([#1212](https://github.com/bitcoinaustria/kassiber/pull/1212)).
- **Imports:** refuse a decimal comma instead of reading `0,01` BTC as a whole bitcoin ([#1223](https://github.com/bitcoinaustria/kassiber/pull/1223)).
- **Imports:** count the first of two equal rows in a CoinTracking or Blockpit export ([#1229](https://github.com/bitcoinaustria/kassiber/pull/1229)).
- **Other assets:** keep them out of Bitcoin totals and show each coin under its own name ([#1193](https://github.com/bitcoinaustria/kassiber/pull/1193), [#1225](https://github.com/bitcoinaustria/kassiber/pull/1225)).
- **Prices:** treat a stored price of 0 as missing, and stop asking for prices of linked transfers between your own wallets ([#1238](https://github.com/bitcoinaustria/kassiber/pull/1238)).
- **Review:** ask once for the price that explains all later sales ([#1213](https://github.com/bitcoinaustria/kassiber/pull/1213)).
- **Transactions:** load missing details from your own server or the one you chose ([`56afc73eb`](https://github.com/bitcoinaustria/kassiber/commit/56afc73eba64c58c0d4798758276d45f6670f78e)).
- **macOS:** let the QR scanner ask for the camera ([`44fb56ea9`](https://github.com/bitcoinaustria/kassiber/commit/44fb56ea97f05b3fc7072fedd8378d3c71bc66f9)).
- **Command line:** resolve relative paths in the current folder when the desktop app provides `kassiber` on macOS and Linux ([#1221](https://github.com/bitcoinaustria/kassiber/pull/1221)).
- **USB:** name a request that is still open on a device ([#1209](https://github.com/bitcoinaustria/kassiber/pull/1209)).
- **Books:** wait for a busy project instead of failing to open it ([`d6f079c13`](https://github.com/bitcoinaustria/kassiber/commit/d6f079c13fd547b7cd44fcc0dfdce3a2335411e6)).
- **Display:** scale every page with the zoom setting, and draw cards, spacing, columns, and transfers the same way everywhere ([`58447b956`](https://github.com/bitcoinaustria/kassiber/commit/58447b956bff3341db1c5c6da5714c490a03886e), [`efae8383a`](https://github.com/bitcoinaustria/kassiber/commit/efae8383ad319fdb9c414eb94a23536d6023cf75), [`2b48a0a8b`](https://github.com/bitcoinaustria/kassiber/commit/2b48a0a8b5154c749988778897d47e61570120ca), [`0a55803c6`](https://github.com/bitcoinaustria/kassiber/commit/0a55803c6a9099271afcd642f18ebd1a777629ad), [`b2aa1cec4`](https://github.com/bitcoinaustria/kassiber/commit/b2aa1cec48f6a7a5ad82aa9e5976e073f8a01a0a), [`d1503ec12`](https://github.com/bitcoinaustria/kassiber/commit/d1503ec1224648353a28e551129a6aa3e658897b), [`4f6477432`](https://github.com/bitcoinaustria/kassiber/commit/4f6477432718851bbd389f842575abdd0506fe3f), [`a241f0bb6`](https://github.com/bitcoinaustria/kassiber/commit/a241f0bb6b414f3587e07159d58fa66639969c4e), [`8499511f8`](https://github.com/bitcoinaustria/kassiber/commit/8499511f85e6756ab0c2eba847fc46cf31807dfc), [`ace0cfa9b`](https://github.com/bitcoinaustria/kassiber/commit/ace0cfa9bda0f24efce0f8b80aad310a5c9c6c21)).
- **Releases:** build faster, retry the macOS disk image, and keep a draft's tag while publishing ([#1230](https://github.com/bitcoinaustria/kassiber/pull/1230), [#1231](https://github.com/bitcoinaustria/kassiber/pull/1231), [#1219](https://github.com/bitcoinaustria/kassiber/pull/1219), [#1222](https://github.com/bitcoinaustria/kassiber/pull/1222)).
- **Tests:** keep test servers off the port of the app's own Bitcoin node ([`4bd4f592c`](https://github.com/bitcoinaustria/kassiber/commit/4bd4f592c1b2aa40065ca143d7337efdd7c5bc70)).

## 1.0.0-alpha.7

### Breaking changes

- Require macOS 13 (Ventura) or later for the desktop app ([#1077](https://github.com/bitcoinaustria/kassiber/pull/1077)).
- Some new features change the project database so that alpha.6 and older can no longer open it: Bitcoin account groups, saved signer names and signature checks, several public keys in one wallet, Kraken movements awaiting classification, and Ledger Live movements that share an operation ID. Back up your books before you upgrade.
- Refuse mainnet servers that follow the other side of the 2026 Bitcoin chain split before anything is stored ([#1150](https://github.com/bitcoinaustria/kassiber/pull/1150)).

### Added

- **Reports:** see country-specific annual figures with their sources, follow Austrian tax figures to the transactions behind them, and choose exports by task beside a PDF preview ([#1046](https://github.com/bitcoinaustria/kassiber/pull/1046), [#1053](https://github.com/bitcoinaustria/kassiber/pull/1053), [#1095](https://github.com/bitcoinaustria/kassiber/pull/1095)).
- **Reports:** review, save, and reopen PDFs in a shared viewer. PDF and XLSX reports share one layout and name the Kassiber build that made them ([#1047](https://github.com/bitcoinaustria/kassiber/pull/1047), [#1048](https://github.com/bitcoinaustria/kassiber/pull/1048), [#1081](https://github.com/bitcoinaustria/kassiber/pull/1081)).
- **Plan a sale:** see the indicative tax and what remains before you sell, from search, Reports, or the assistant ([#1173](https://github.com/bitcoinaustria/kassiber/pull/1173), [#1174](https://github.com/bitcoinaustria/kassiber/pull/1174), [#1171](https://github.com/bitcoinaustria/kassiber/pull/1171)).
- **Tax rules:** compare them on books with loans and mixed transfers ([#1172](https://github.com/bitcoinaustria/kassiber/pull/1172)).
- **Source of funds:** choose payments, answer evidence questions, and decide what the PDF discloses in one guided flow, with the payment path in view ([#1049](https://github.com/bitcoinaustria/kassiber/pull/1049), [#1082](https://github.com/bitcoinaustria/kassiber/pull/1082)).
- **Payments:** save a one-page A4 confirmation of a confirmed payment ([#1084](https://github.com/bitcoinaustria/kassiber/pull/1084)).
- **Transactions:** browse them on a timeline, inspect transfer matches, and answer unexplained payments, own transfers, and gaps there ([#1114](https://github.com/bitcoinaustria/kassiber/pull/1114), [#1149](https://github.com/bitcoinaustria/kassiber/pull/1149)).
- **Transactions:** keep review, evidence, and payment flow together in the detail panel, and read a transaction's raw bytes with each field explained ([#1107](https://github.com/bitcoinaustria/kassiber/pull/1107), [#1134](https://github.com/bitcoinaustria/kassiber/pull/1134)).
- **Signatures:** check which keys signed a Bitcoin payment and name them. The assistant and MCP can read saved checks ([#1135](https://github.com/bitcoinaustria/kassiber/pull/1135), [#1138](https://github.com/bitcoinaustria/kassiber/pull/1138), [#1144](https://github.com/bitcoinaustria/kassiber/pull/1144)).
- **Wallets:** add a public account from a Ledger, BitBox02, or COLDCARD over USB, and review public wallet exports before saving them ([#1141](https://github.com/bitcoinaustria/kassiber/pull/1141), [#1118](https://github.com/bitcoinaustria/kassiber/pull/1118)).
- **Wallets:** connect to the Wasabi on this computer, take over its public keys, and keep several public keys in one wallet beside its imported history ([#1142](https://github.com/bitcoinaustria/kassiber/pull/1142), [#1157](https://github.com/bitcoinaustria/kassiber/pull/1157), [#1160](https://github.com/bitcoinaustria/kassiber/pull/1160)).
- **Wallets:** browse addresses offline, view and export public descriptors, and see balance history and recent activity for each wallet ([#1100](https://github.com/bitcoinaustria/kassiber/pull/1100), [#1089](https://github.com/bitcoinaustria/kassiber/pull/1089), [#1097](https://github.com/bitcoinaustria/kassiber/pull/1097)).
- **Wallets:** group Bitcoin accounts without counting balances twice, and browse each group's activity ([#1096](https://github.com/bitcoinaustria/kassiber/pull/1096), [#1119](https://github.com/bitcoinaustria/kassiber/pull/1119)).
- **Labels:** show imported address and coin labels and find them in search ([#1180](https://github.com/bitcoinaustria/kassiber/pull/1180)).
- **Navigation:** switch wallets from the sidebar, search wallets and transactions from the command palette, and use a native Wallet menu on macOS ([#1098](https://github.com/bitcoinaustria/kassiber/pull/1098), [#1090](https://github.com/bitcoinaustria/kassiber/pull/1090), [#1101](https://github.com/bitcoinaustria/kassiber/pull/1101)).
- **Imports:** review local transaction exports together, with duplicates and conflicts marked before anything is saved ([#1105](https://github.com/bitcoinaustria/kassiber/pull/1105)).
- **Lightning:** compute a node's result from the book instead of asking the node, follow it over time, and see balances and channels on a rebuilt node page ([#1183](https://github.com/bitcoinaustria/kassiber/pull/1183), [#1184](https://github.com/bitcoinaustria/kassiber/pull/1184), [#1185](https://github.com/bitcoinaustria/kassiber/pull/1185)).
- **Prices:** load missing prices for any coin from Kraken's archive, and approximate prices for coins Kraken does not have ([#1163](https://github.com/bitcoinaustria/kassiber/pull/1163), [#1175](https://github.com/bitcoinaustria/kassiber/pull/1175)).
- **Overview:** show your receipts and payments on the BTC price, with calmer charts and hover cards ([#1166](https://github.com/bitcoinaustria/kassiber/pull/1166), [#1168](https://github.com/bitcoinaustria/kassiber/pull/1168)).
- **Bitcoin Core:** find it in its default folder on macOS and Windows, run the managed node on an existing data folder, and control it with `kassiber node` ([#1154](https://github.com/bitcoinaustria/kassiber/pull/1154), [#1153](https://github.com/bitcoinaustria/kassiber/pull/1153), [#1155](https://github.com/bitcoinaustria/kassiber/pull/1155)).
- **Privacy:** see which addresses have exposed their public keys, follow observed paths from Privacy Mirror into Chain Analysis, and compare the histories of unspent outputs offline ([#1103](https://github.com/bitcoinaustria/kassiber/pull/1103), [#1147](https://github.com/bitcoinaustria/kassiber/pull/1147), [#1104](https://github.com/bitcoinaustria/kassiber/pull/1104), [#1113](https://github.com/bitcoinaustria/kassiber/pull/1113)).
- **Setup:** use a reworked setup wizard and lock screen, keep book sets separate, and see which books share a passphrase ([#1040](https://github.com/bitcoinaustria/kassiber/pull/1040), [#1128](https://github.com/bitcoinaustria/kassiber/pull/1128)).
- **Setup:** start an empty book by choosing where its transactions are ([#1170](https://github.com/bitcoinaustria/kassiber/pull/1170)).
- **Connections:** list them by kind and mark servers run by someone else ([#1162](https://github.com/bitcoinaustria/kassiber/pull/1162)).
- **Linux:** rebuild the Linux x86-64 release binaries in a pinned container and compare them with the download ([#1042](https://github.com/bitcoinaustria/kassiber/pull/1042), [#1043](https://github.com/bitcoinaustria/kassiber/pull/1043)).

### Fixed

- **Austrian tax report:** state section 1.1 net of losses, and separate headline amounts from FinanzOnline codes. The Kennzahlen themselves were right before ([#1187](https://github.com/bitcoinaustria/kassiber/pull/1187), [#1080](https://github.com/bitcoinaustria/kassiber/pull/1080)).
- **CoinTracking:** stop counting fees twice on import and export ([#1179](https://github.com/bitcoinaustria/kassiber/pull/1179)).
- **BTCPay:** stop counting Lightning receipts, Bark sweeps, and Cashu sales twice, and keep ecash tokens out of the book ([#1055](https://github.com/bitcoinaustria/kassiber/pull/1055), [#1176](https://github.com/bitcoinaustria/kassiber/pull/1176)).
- **Lightning:** book a node's own rebalance as a transfer and count a force close once ([#1182](https://github.com/bitcoinaustria/kassiber/pull/1182)).
- **Kraken:** import transfers without guessing their tax treatment ([#1151](https://github.com/bitcoinaustria/kassiber/pull/1151)).
- **Wallets:** count a wallet once when it reaches the book twice ([#1158](https://github.com/bitcoinaustria/kassiber/pull/1158)).
- **Wasabi:** accept history timestamps and prevent duplicate bookings from misread exports ([#1127](https://github.com/bitcoinaustria/kassiber/pull/1127)).
- **Exchanges:** retry interrupted reads, skip proven duplicates on reimport, and keep setup responsive ([#1122](https://github.com/bitcoinaustria/kassiber/pull/1122), [#1123](https://github.com/bitcoinaustria/kassiber/pull/1123)).
- **Reports:** refresh stale journals before opening a report, show booked cost basis while payments await confirmation, and explain what blocks a report ([#1045](https://github.com/bitcoinaustria/kassiber/pull/1045), [#1050](https://github.com/bitcoinaustria/kassiber/pull/1050), [#1094](https://github.com/bitcoinaustria/kassiber/pull/1094)).
- **Reports:** keep portfolio and wealth exports within the selected wallets, also when the assistant or MCP starts them ([#1052](https://github.com/bitcoinaustria/kassiber/pull/1052), [#1086](https://github.com/bitcoinaustria/kassiber/pull/1086)).
- **Reports:** leave notes out of tax reports without names, and open source-of-funds reports with a picture ([#1178](https://github.com/bitcoinaustria/kassiber/pull/1178)).
- **Backups:** keep a restore preview current when the book was only read ([#1186](https://github.com/bitcoinaustria/kassiber/pull/1186)).
- **Security:** update SQLCipher to 4.21.0 with SQLite 3.54.1, and refuse deeply nested server JSON instead of crashing ([#1188](https://github.com/bitcoinaustria/kassiber/pull/1188), [#1181](https://github.com/bitcoinaustria/kassiber/pull/1181)).
- **Security:** read PDFs and run OCR in an isolated process, also with Homebrew libraries on macOS ([#1044](https://github.com/bitcoinaustria/kassiber/pull/1044), [#1085](https://github.com/bitcoinaustria/kassiber/pull/1085)).
- **Privacy:** mask hidden amounts before drawing them, and keep book names and tax preferences out of the desktop's own settings ([#1073](https://github.com/bitcoinaustria/kassiber/pull/1073), [#1087](https://github.com/bitcoinaustria/kassiber/pull/1087)).
- **Privacy:** honor offline and assistant choices when creating books, and ask before the assistant reads other books ([#1072](https://github.com/bitcoinaustria/kassiber/pull/1072), [#1088](https://github.com/bitcoinaustria/kassiber/pull/1088)).
- **Prices:** ask your own mempool server for prices with the certificate you confirmed ([#1152](https://github.com/bitcoinaustria/kassiber/pull/1152)).
- **Performance:** reduce desktop stutter, and open the Business demo and transaction graphs faster ([#1041](https://github.com/bitcoinaustria/kassiber/pull/1041), [#1125](https://github.com/bitcoinaustria/kassiber/pull/1125), [#1108](https://github.com/bitcoinaustria/kassiber/pull/1108)).
- **Demo:** keep the Business demo's refresh local, preserve its sample history, and reconcile its records ([#1054](https://github.com/bitcoinaustria/kassiber/pull/1054), [#1102](https://github.com/bitcoinaustria/kassiber/pull/1102)).
- **Chain Analysis:** keep the graph in view while panning and zooming, and make payment paths easier to trace ([#1074](https://github.com/bitcoinaustria/kassiber/pull/1074), [#1109](https://github.com/bitcoinaustria/kassiber/pull/1109)).
- **Layout:** keep Overview, Wallets, Transactions, chat, and Settings usable beside open panels and at larger text sizes ([#1075](https://github.com/bitcoinaustria/kassiber/pull/1075), [#1092](https://github.com/bitcoinaustria/kassiber/pull/1092), [#1093](https://github.com/bitcoinaustria/kassiber/pull/1093), [#1051](https://github.com/bitcoinaustria/kassiber/pull/1051), [#1112](https://github.com/bitcoinaustria/kassiber/pull/1112), [#1126](https://github.com/bitcoinaustria/kassiber/pull/1126), [#1091](https://github.com/bitcoinaustria/kassiber/pull/1091)).
- **Display:** show what a transfer moved in search, draw Ark payments, exchanges, and transfers consistently, and tidy menus, themes, and the notification count ([#1167](https://github.com/bitcoinaustria/kassiber/pull/1167), [#1164](https://github.com/bitcoinaustria/kassiber/pull/1164), [#1165](https://github.com/bitcoinaustria/kassiber/pull/1165), [#1083](https://github.com/bitcoinaustria/kassiber/pull/1083), [#1137](https://github.com/bitcoinaustria/kassiber/pull/1137), [#1148](https://github.com/bitcoinaustria/kassiber/pull/1148)).
- **Assistant:** stop idle desktop helpers after access ends ([#1076](https://github.com/bitcoinaustria/kassiber/pull/1076)).
- **Dependencies:** drop the unused `rsa` crate from the lockfile ([`c781d7ff5`](https://github.com/bitcoinaustria/kassiber/commit/c781d7ff57666519d0cd469b21312349f39b3404)).
- **Tests:** verify accounting rules with proofs and generated books, repair the nightly integration lane, and remove random failures ([#1079](https://github.com/bitcoinaustria/kassiber/pull/1079), [`abd6c8ed5`](https://github.com/bitcoinaustria/kassiber/commit/abd6c8ed57ea4e743076d49168509880444b5611), [#1115](https://github.com/bitcoinaustria/kassiber/pull/1115), [#1145](https://github.com/bitcoinaustria/kassiber/pull/1145), [#1177](https://github.com/bitcoinaustria/kassiber/pull/1177)).

## 1.0.0-alpha.6

### Added

- Review, recover, and erase encrypted extension histories, with previews for records and journal exports ([#1033](https://github.com/bitcoinaustria/kassiber/pull/1033)).
- Review and manage local extensions in Desktop, and prepare prompts for coding agents from chat, the CLI, or MCP ([#1034](https://github.com/bitcoinaustria/kassiber/pull/1034)).

### Fixed

- Open encrypted books with the cached-rate-age migration without showing an unsupported storage layout error ([`c87d4de73`](https://github.com/bitcoinaustria/kassiber/commit/c87d4de735a07e34533cb481c629a3c52b2ddcfd)).
- Keep Overview charts responsive when hovering the legend or viewing long date ranges ([`fa69c9d59`](https://github.com/bitcoinaustria/kassiber/commit/fa69c9d59d467a4d5652aeb590d99ebca29c2925)).

## 1.0.0-alpha.5

### Added

- Run local WebAssembly extensions from the CLI for file processing, portfolio previews, import drafts, and scoped wallet reports. Build extensions with the Rust SDK ([#1032](https://github.com/bitcoinaustria/kassiber/pull/1032)).
- Connect an existing Bitcoin node or install and manage Bitcoin Core 32.1 from desktop setup ([#1035](https://github.com/bitcoinaustria/kassiber/pull/1035)).
- Trace deposits through CoinJoin and Payjoin and export a minimal source-of-funds statement with optional payment-path detail ([#1008](https://github.com/bitcoinaustria/kassiber/pull/1008)).
- Compare book-wide and per-wallet cost basis without changing the active tax profile. Journals now apply a configurable cached-rate age limit, which defaults to 24 hours and may require affected journals to be rebuilt ([#1029](https://github.com/bitcoinaustria/kassiber/pull/1029)).
- Review Bitcoin collateral in transaction details and match partial returns to the right loan ([#1028](https://github.com/bitcoinaustria/kassiber/pull/1028)).
- Import selected BTCPay stores in bulk, manage their wallets from the Wallets list, and try separate offline Private and Business demos ([#1023](https://github.com/bitcoinaustria/kassiber/pull/1023)).
- Automatically save a restore point before the first assistant write in each turn in an encrypted project. Resume paused answers and review and reconcile staged Excel workbooks locally ([#1026](https://github.com/bitcoinaustria/kassiber/pull/1026)).
- Add a book set to an existing data folder from desktop setup ([#1020](https://github.com/bitcoinaustria/kassiber/pull/1020)).
- Choose a public Bitcoin server during setup while keeping servers already configured in the folder ([#1018](https://github.com/bitcoinaustria/kassiber/pull/1018)).
- Choose no tax residence for informational gains reports. Exit-tax estimates are unavailable for these books ([#1021](https://github.com/bitcoinaustria/kassiber/pull/1021)).
- Find the Donate sats link under Support in the desktop sidebar ([#1019](https://github.com/bitcoinaustria/kassiber/pull/1019)).

### Fixed

- Discover Bark wallets when Ark checkout is disabled, keep existing Lightning entries in their ledger until a conversion is reviewed, and correct the closed-loan collateral return in the full accounting demo ([#1036](https://github.com/bitcoinaustria/kassiber/pull/1036)).
- Reduce duplicate requests and local work when syncing wallets through Esplora, Bitcoin Core, and Electrum ([#1030](https://github.com/bitcoinaustria/kassiber/pull/1030)).
- Reduce expensive desktop effects on software rendering and keep masked fields editable through accessibility tools without exposing their values ([#1022](https://github.com/bitcoinaustria/kassiber/pull/1022)).
- Update the Rune desktop framework and reject its agent flags in shipped builds ([#1016](https://github.com/bitcoinaustria/kassiber/pull/1016)).
- Run focused wallet freshness replays in CI and retire the old nightly recorded-session replay ([#1017](https://github.com/bitcoinaustria/kassiber/pull/1017)).

## 1.0.0-alpha.4

### Added

- Use Maple's Local API as a desktop assistant provider and pair Maple Work with Kassiber from External agents ([#1011](https://github.com/bitcoinaustria/kassiber/pull/1011)).
- Select and copy a full assistant reply at once ([`c727d647`](https://github.com/bitcoinaustria/kassiber/commit/c727d64780ffb7b4995b85ee44def8c51ae151c7)).

### Fixed

- Keep assistant providers you set up in the demo when you reset or leave it ([#1010](https://github.com/bitcoinaustria/kassiber/pull/1010)).
- Prevent a Windows stack overflow when the desktop opens a window ([#1012](https://github.com/bitcoinaustria/kassiber/pull/1012)).
- Keep the title bar clear of the minimize, maximize, and close buttons on Windows ([#1013](https://github.com/bitcoinaustria/kassiber/pull/1013)).
- Keep the assistant conversation steady while a reply streams ([`44399516`](https://github.com/bitcoinaustria/kassiber/commit/443995162c57921f27c3f048580afafeb3b44bc5)).
- Size assistant tables to fit their content ([`941f41ab`](https://github.com/bitcoinaustria/kassiber/commit/941f41abd4bfbbf186791f000eccc91d2cfbbe02)).

## 1.0.0-alpha.3

The fourth 1.0 pre-release. Expect breaking changes and verify accounting and
tax output.

### Added

- Add Coinos: a read-only sync of a coinos.io account with its API token, coinos v3 history imports, links to your own Lightning wallets by payment hash, and its invoices kept as merchant evidence, all set up from one Coinos entry in the desktop ([#968](https://github.com/bitcoinaustria/kassiber/pull/968), [#969](https://github.com/bitcoinaustria/kassiber/pull/969), [#978](https://github.com/bitcoinaustria/kassiber/pull/978), [#979](https://github.com/bitcoinaustria/kassiber/pull/979), [#980](https://github.com/bitcoinaustria/kassiber/pull/980)).
- Check for signed releases on GitHub and verify a download against the release key built into the app, with a guided update dialog. Setup offers update checks switched on and contacts nothing until you finish it; Check for Updates works with automatic checks off ([#995](https://github.com/bitcoinaustria/kassiber/pull/995), [#996](https://github.com/bitcoinaustria/kassiber/pull/996), [#997](https://github.com/bitcoinaustria/kassiber/pull/997)).
- Make Touch ID a per-book choice offered once, with its errors in your language ([#989](https://github.com/bitcoinaustria/kassiber/pull/989), [#993](https://github.com/bitcoinaustria/kassiber/pull/993), [#994](https://github.com/bitcoinaustria/kassiber/pull/994)).
- Link, unlink and remove BTCPay stores from the Wallets list, say which wallet a store's Lightning settles in, and rename or archive a wallet from its row menu ([#1000](https://github.com/bitcoinaustria/kassiber/pull/1000), [#1002](https://github.com/bitcoinaustria/kassiber/pull/1002)).
- Rework the Exit tax page and add a what-if BTC price ([#992](https://github.com/bitcoinaustria/kassiber/pull/992)).
- Gather a wallet page's coverage, sync, balance check and review notices in one Status card, and archive a wallet from it ([#999](https://github.com/bitcoinaustria/kassiber/pull/999), [#1003](https://github.com/bitcoinaustria/kassiber/pull/1003)).
- Make the transaction detail panel less tall: a compact graph area and transfer card, a calmer header, one-line quarantine and exclusion banners with Include again, and only filled-in detail fields ([#1004](https://github.com/bitcoinaustria/kassiber/pull/1004), [#1005](https://github.com/bitcoinaustria/kassiber/pull/1005), [#1006](https://github.com/bitcoinaustria/kassiber/pull/1006)).
- Load long lists, including a wallet's transactions, as they scroll instead of behind Show more buttons ([`86dda583`](https://github.com/bitcoinaustria/kassiber/commit/86dda58312494dce07ae3ad7560dec77eda31e5b), [`b1bf1c50`](https://github.com/bitcoinaustria/kassiber/commit/b1bf1c50ded5713499a366acb515663fe9ef6cb5)).

### Fixed

- Enroll and unlock with Touch ID on macOS again, following the saved credential instead of leftover markers ([#985](https://github.com/bitcoinaustria/kassiber/pull/985)).
- Recognise the signed release at runtime, so new AI provider keys go to the Keychain by default, and keep re-entered keys in place ([#991](https://github.com/bitcoinaustria/kassiber/pull/991)).
- Prefill an outgoing row's manual price with its magnitude, so saving it no longer fails with a negative-value error ([#1005](https://github.com/bitcoinaustria/kassiber/pull/1005)).
- Refuse to send exchange keys over plain `http://` to another machine ([#990](https://github.com/bitcoinaustria/kassiber/pull/990)).
- Show BTCPay transactions as Ark, Lightning or On-chain instead of always On-chain ([#1001](https://github.com/bitcoinaustria/kassiber/pull/1001)).
- Show and change the offline-mode preference in the connections switch when `KASSIBER_NO_EGRESS` blocks connections ([#988](https://github.com/bitcoinaustria/kassiber/pull/988)).
- End a refresh failure's sentence before the journal note ([#987](https://github.com/bitcoinaustria/kassiber/pull/987)).
- Give every dialog and sheet one backdrop, blur and placement, centred and below the macOS title bar ([`55d72648`](https://github.com/bitcoinaustria/kassiber/commit/55d72648040f41dec9bef227efc06f0a3eaa4bf2), [`f09f89de`](https://github.com/bitcoinaustria/kassiber/commit/f09f89de72f027440d528537823d8c3f4e0929a9), [`321741ee`](https://github.com/bitcoinaustria/kassiber/commit/321741eed76b294bc2558a89bb1a11a43fc68dc1)).

## 1.0.0-alpha.2

The third 1.0 pre-release. Expect breaking changes and verify accounting and
tax output.

### Added

- Ask one of your Bitcoin backends (Bitcoin Core, Esplora or Electrum) about the network: tip, sync status, fees, mempool, a block, a transaction's status and fee-bump advice, from the assistant, MCP, the CLI and the desktop ([#981](https://github.com/bitcoinaustria/kassiber/pull/981)).
- Check a wallet's coins against your own node, and let the assistant estimate what spending them would cost ([#982](https://github.com/bitcoinaustria/kassiber/pull/982)).
- Show balance checks on wallet connection and Lightning node pages, with a mark in the wallets list, a Needs attention row and a Reports readiness notice ([#869](https://github.com/bitcoinaustria/kassiber/pull/869)).
- Group the Wallets list by BTCPay store, with each store's payment methods underneath ([#874](https://github.com/bitcoinaustria/kassiber/pull/874)).
- Let the assistant and MCP agents read the key exposure report, redacted ([#956](https://github.com/bitcoinaustria/kassiber/pull/956)).
- Polish the Austrian German translation, add German and Swiss German variants, and format currencies, months and large amounts by language ([#976](https://github.com/bitcoinaustria/kassiber/pull/976)).

### Fixed

- Never book one exchange account twice when its API sync and its export, or the same export, land in two wallets ([#877](https://github.com/bitcoinaustria/kassiber/pull/877)).
- Sync descriptor and xpub wallets from Esplora and mempool servers, which came back empty ([#872](https://github.com/bitcoinaustria/kassiber/pull/872)).
- Keep Strike and River Lightning rows off chain, and link Lightning payments between your own wallets by payment hash ([#960](https://github.com/bitcoinaustria/kassiber/pull/960), [#964](https://github.com/bitcoinaustria/kassiber/pull/964), [#965](https://github.com/bitcoinaustria/kassiber/pull/965)).
- Link Bark on-chain movements to your own wallets, exchanges and file-imported wallets, keep their link after a switch from the payment ledger, and wait for pending Bark sends ([#958](https://github.com/bitcoinaustria/kassiber/pull/958), [#959](https://github.com/bitcoinaustria/kassiber/pull/959), [#961](https://github.com/bitcoinaustria/kassiber/pull/961)).
- Pair a Bitcoin Core watch-only receipt with another wallet's send by valuing its inputs ([#957](https://github.com/bitcoinaustria/kassiber/pull/957)).

## 1.0.0-alpha.1

The second 1.0 pre-release. Expect breaking changes and verify accounting and
tax output.

### Added

- Add testnet4 as its own Bitcoin network ([#932](https://github.com/bitcoinaustria/kassiber/pull/932)).
- Speed up wallet sync, set how many wallets sync at once per backend, and tidy the backend settings ([#870](https://github.com/bitcoinaustria/kassiber/pull/870)).
- Offer public Electrum servers per book network and check the server's chain ([#930](https://github.com/bitcoinaustria/kassiber/pull/930)).
- Trust a new backend's self-signed certificate before saving it ([#931](https://github.com/bitcoinaustria/kassiber/pull/931)).
- Add a key exposure report for address reuse and public keys on chain, with its own desktop page ([#927](https://github.com/bitcoinaustria/kassiber/pull/927), [#928](https://github.com/bitcoinaustria/kassiber/pull/928)).
- Give the lock, unlock, setup and start screens the dawn light, use one assistant setup everywhere, and adopt the website's app icon ([#910](https://github.com/bitcoinaustria/kassiber/pull/910), [#914](https://github.com/bitcoinaustria/kassiber/pull/914)).
- Offer the demo book on Welcome and the lock screen without developer tools, with sample connections in its network dropdown ([#913](https://github.com/bitcoinaustria/kassiber/pull/913), [#929](https://github.com/bitcoinaustria/kassiber/pull/929)).
- Make buttons soft pills and move every screen onto the shared buttons ([#944](https://github.com/bitcoinaustria/kassiber/pull/944), [#945](https://github.com/bitcoinaustria/kassiber/pull/945), [#946](https://github.com/bitcoinaustria/kassiber/pull/946), [#947](https://github.com/bitcoinaustria/kassiber/pull/947), [#948](https://github.com/bitcoinaustria/kassiber/pull/948), [#949](https://github.com/bitcoinaustria/kassiber/pull/949), [#950](https://github.com/bitcoinaustria/kassiber/pull/950), [#951](https://github.com/bitcoinaustria/kassiber/pull/951)).
- Book a pair's or gap's shortfall, such as a Lightning channel close swept on chain, as an owner-attested network fee, with a `channel_close` review intent that pairs the close and books its fee in one step ([#937](https://github.com/bitcoinaustria/kassiber/pull/937), [#941](https://github.com/bitcoinaustria/kassiber/pull/941)).
- Record the assistant's failed tool calls in the RAM log with a trace id, and let it read them back ([#938](https://github.com/bitcoinaustria/kassiber/pull/938), [#939](https://github.com/bitcoinaustria/kassiber/pull/939)).
- Explain one quarantined row and trace a wallet's computed balance, for the assistant and the CLI ([#940](https://github.com/bitcoinaustria/kassiber/pull/940), [#942](https://github.com/bitcoinaustria/kassiber/pull/942)).
- Lay the Imports page out as a grid of source tiles ([#952](https://github.com/bitcoinaustria/kassiber/pull/952)).
- Draw progress as square cells and give the refresh card the same look ([`d76e1b42`](https://github.com/bitcoinaustria/kassiber/commit/d76e1b423a311f6d692799f7d0670ae98275f3ca)).
- Show every loading state with the assistant's reading dots and drop the running job's name from the title bar ([`f36517eb`](https://github.com/bitcoinaustria/kassiber/commit/f36517eb58976a0e7e85916d7518956564561e98)).

### Fixed

- Say why a reviewed custody component does not compile, and name the failure when a review supersedes one component and creates another ([#943](https://github.com/bitcoinaustria/kassiber/pull/943)).
- Make generic CSV, JSON, ledger and document imports state whether a send's amount includes its fee instead of guessing ([#953](https://github.com/bitcoinaustria/kassiber/pull/953)).
- Hold BTCPay wallet sends that another of your wallets names instead of treating them as disposals, and link them to that wallet when the chain proves it ([#962](https://github.com/bitcoinaustria/kassiber/pull/962), [#963](https://github.com/bitcoinaustria/kassiber/pull/963), [#966](https://github.com/bitcoinaustria/kassiber/pull/966)).
- Read Strike's current activity export: month-first dates, target orders and fees inside the BTC amount ([#935](https://github.com/bitcoinaustria/kassiber/pull/935)).
- Keep each book's assistant model its own, offer removed apps again and center confirmations ([#915](https://github.com/bitcoinaustria/kassiber/pull/915)).
- Fix the assistant's cash-flow chart and largest-transactions list, and keep its labels whole in narrow charts ([#916](https://github.com/bitcoinaustria/kassiber/pull/916), [#917](https://github.com/bitcoinaustria/kassiber/pull/917)).
- Stop a finished assistant answer from keeping the progress line on ([#936](https://github.com/bitcoinaustria/kassiber/pull/936)).
- Find Poppler from the Finder-started app ([#918](https://github.com/bitcoinaustria/kassiber/pull/918)).
- Cut long text instead of overflowing across the desktop ([#919](https://github.com/bitcoinaustria/kassiber/pull/919), [#920](https://github.com/bitcoinaustria/kassiber/pull/920), [#922](https://github.com/bitcoinaustria/kassiber/pull/922), [#923](https://github.com/bitcoinaustria/kassiber/pull/923), [#924](https://github.com/bitcoinaustria/kassiber/pull/924)).
- Keep overview rows at least 1 pt tall behind the maximized side panel ([#921](https://github.com/bitcoinaustria/kassiber/pull/921)).
- Fit dropdown and menu lists to their labels ([#933](https://github.com/bitcoinaustria/kassiber/pull/933)).
- Keep the chart's hover card off the date pill and land navigator track clicks under the pointer ([`5a59f0be`](https://github.com/bitcoinaustria/kassiber/commit/5a59f0beaba70cc65cef3f6ef2bdafa3e454112a)).
- Mark bound custom wallets' rows and reclaim Binance legacy ids after a reset ([#904](https://github.com/bitcoinaustria/kassiber/pull/904)).
- Keep the platform values custody compares in replay bundles ([#905](https://github.com/bitcoinaustria/kassiber/pull/905)).
- Keep the WiX debug database out of release assets ([#912](https://github.com/bitcoinaustria/kassiber/pull/912)).

## 1.0.0-alpha.0

The first 1.0 pre-release, and the release where Kassiber becomes fully Rust.
The desktop app is now native and GPU-rendered, built on
[Rune](https://github.com/anomalyco/rune), Anomaly's UI framework: no webview
and no browser engine. In testing it drew a frame in 2–7 ms, fast enough for
120 Hz displays, used about 190 MB of memory where the old webview app took
1.5 GB, and draws nothing while idle. Behind it, one `kassiber` binary runs the
CLI, the desktop app's daemon, the MCP server and the operator broker, with no
Python or Node runtime.

### Highlights

- **Rebuilt desktop screens.** Overview, Review, Reports, Transfers and Wallets were rebuilt, with a notification center and an offline switch that blocks every outbound connection.
- **Kassiber's own tax engine.** It replaces RP2 and matched it on every compared calculation apart from documented differences. Austrian books can choose the disposal order, and generic books can pool cost basis per wallet.
- **An assistant that can act.** Use Claude, Codex, GitHub Copilot or any OpenAI-compatible key. Its proposals appear as cards you can approve or undo, and it can read attached images and PDFs. External agents can connect over MCP within a grant you choose.
- **More sources.** Bisq trade history, CAMT.053, MT940 and CSV bank statements, exchange balance checkpoints, and automatic links between exchange withdrawals and your wallets.
- **Exports for others.** A year handoff for bookkeepers, cross-checks against CoinTracking and Blockpit exports, a point-in-time wealth statement, and encrypted replay bundles for support.
- **MIT License.**

### Upgrading from 0.22.x

- **Back up first.** Run `kassiber backup export` with 0.22.78 before upgrading. Older versions may refuse a book this release has opened.
- **Journals rebuild once.** The first open marks processed books stale, and the next rebuild runs on the new engine. Saved and filed reports keep their contents. Compare a recent report with what 0.22.78 produced.
- **Installs upgrade in place.** The macOS app keeps its identity, the Windows MSI replaces the earlier install, and Homebrew and Linux packages upgrade as usual. The terminal command is still `kassiber`.
- **Assistant access changed.** Every AI provider now gets full agent access unless you restrict it in Settings › Assistant. Changes still need your plan approval and consent.
- **Python is gone.** If you ran Kassiber from a source checkout, build it with Cargo as [Contributing](https://github.com/bitcoinaustria/kassiber/blob/main/CONTRIBUTING.md) describes.

### Alpha caveats

- Expect breaking changes before 1.0.0. Verify accounting and tax output before relying on it, and don't use Kassiber as the sole basis for filings.
- Only the generic rules and Austria are reviewed. Other tax countries are labelled preview.

### Breaking Changes

- Replace the Python backend with one Rust `kassiber` binary that serves the CLI, the desktop daemon, the MCP server and the operator broker; Python is removed ([#723](https://github.com/bitcoinaustria/kassiber/pull/723), [#724](https://github.com/bitcoinaustria/kassiber/pull/724), [#725](https://github.com/bitcoinaustria/kassiber/pull/725), [#726](https://github.com/bitcoinaustria/kassiber/pull/726), [#727](https://github.com/bitcoinaustria/kassiber/pull/727), [#728](https://github.com/bitcoinaustria/kassiber/pull/728), [#729](https://github.com/bitcoinaustria/kassiber/pull/729), [#730](https://github.com/bitcoinaustria/kassiber/pull/730), [#732](https://github.com/bitcoinaustria/kassiber/pull/732)).
- Replace RP2 with Kassiber's own Rust tax engine and run journals on its whole-ledger operation ([#649](https://github.com/bitcoinaustria/kassiber/pull/649), [#671](https://github.com/bitcoinaustria/kassiber/pull/671)).
- Replace the Tauri desktop with the native Rune app ([#773](https://github.com/bitcoinaustria/kassiber/pull/773), [#862](https://github.com/bitcoinaustria/kassiber/pull/862)).
- Relicense Kassiber under the MIT License ([#716](https://github.com/bitcoinaustria/kassiber/pull/716)).
- Move to the 1.0 version line ([#777](https://github.com/bitcoinaustria/kassiber/pull/777)).

### Added

- Redesign setup around what it connects to, with a live Bitcoin chain and one pixel wordmark across desktop and CLI ([#654](https://github.com/bitcoinaustria/kassiber/pull/654), [#672](https://github.com/bitcoinaustria/kassiber/pull/672)).
- Add book settings, a Bull Bitcoin import and a demo book ([#774](https://github.com/bitcoinaustria/kassiber/pull/774)).
- Mark the demo with a title-bar tag ([#780](https://github.com/bitcoinaustria/kassiber/pull/780)).
- Rebuild the demo as an Austrian business with a complete offline book and processed journals ([`4eed94d1`](https://github.com/bitcoinaustria/kassiber/commit/4eed94d1fef5a926091f12f52e5b397b272974f3), [`3a186330`](https://github.com/bitcoinaustria/kassiber/commit/3a186330614f48df9d5d9ba81aacb38c5afddb7e)).
- Rebuild Overview around the chart, its transactions and the holdings ([#713](https://github.com/bitcoinaustria/kassiber/pull/713)).
- Collect every decision on one Review screen, accept coarse prices in one step, and enter prices on its cause cards ([#707](https://github.com/bitcoinaustria/kassiber/pull/707), [#708](https://github.com/bitcoinaustria/kassiber/pull/708), [#710](https://github.com/bitcoinaustria/kassiber/pull/710), [#711](https://github.com/bitcoinaustria/kassiber/pull/711), [#712](https://github.com/bitcoinaustria/kassiber/pull/712)).
- Rebuild the Reports screen around the tax year, with one readiness pill shared with Overview ([#706](https://github.com/bitcoinaustria/kassiber/pull/706), [#739](https://github.com/bitcoinaustria/kassiber/pull/739), [#778](https://github.com/bitcoinaustria/kassiber/pull/778)).
- Add a point-in-time wealth statement, watermarked draft exports, a privacy mode and a scalable Reports calendar ([#865](https://github.com/bitcoinaustria/kassiber/pull/865)).
- Rebuild the wallet detail page around the wallet, show each wallet's provider logo, and call the page Wallets & sources everywhere ([#703](https://github.com/bitcoinaustria/kassiber/pull/703), [#875](https://github.com/bitcoinaustria/kassiber/pull/875), [#876](https://github.com/bitcoinaustria/kassiber/pull/876)).
- Turn Transfers & Custody into one Transfers screen ([#747](https://github.com/bitcoinaustria/kassiber/pull/747)).
- Rework Books and move the open book's settings into Settings ([`66ef3ff6`](https://github.com/bitcoinaustria/kassiber/commit/66ef3ff66c8a8accd181ff0f84ee2653af86e15c)).
- Adopt a Settings modal and a docked right panel with review, changes and logs ([#673](https://github.com/bitcoinaustria/kassiber/pull/673), [#690](https://github.com/bitcoinaustria/kassiber/pull/690), [#694](https://github.com/bitcoinaustria/kassiber/pull/694)).
- Add a notification center, opt-in private desktop notifications, and details and next steps for sync and journal failures ([#734](https://github.com/bitcoinaustria/kassiber/pull/734), [#735](https://github.com/bitcoinaustria/kassiber/pull/735), [#736](https://github.com/bitcoinaustria/kassiber/pull/736), [`ef27fffd`](https://github.com/bitcoinaustria/kassiber/commit/ef27fffdfe24662f767cf0a3c2c93e3232bace2a)).
- Add one switch that blocks every outbound connection, in the header row ([`ca971cc1`](https://github.com/bitcoinaustria/kassiber/commit/ca971cc1314f9c6c503723c0d637dbe9bc8ff812), [`84c97f7f`](https://github.com/bitcoinaustria/kassiber/commit/84c97f7fad2d296bad9ad4ca3ea548f1a4a1b496)).
- Capture a backend's TLS certificate, name untrusted and changed ones, and trust one from the CLI or desktop ([#749](https://github.com/bitcoinaustria/kassiber/pull/749), [#750](https://github.com/bitcoinaustria/kassiber/pull/750), [#751](https://github.com/bitcoinaustria/kassiber/pull/751), [#753](https://github.com/bitcoinaustria/kassiber/pull/753)).
- Turn the transaction Export button into an export workspace with calendar periods ([#659](https://github.com/bitcoinaustria/kassiber/pull/659), [#662](https://github.com/bitcoinaustria/kassiber/pull/662)).
- Hand a year of Bitcoin rows to bookkeeping and other tax tools ([#658](https://github.com/bitcoinaustria/kassiber/pull/658)).
- Check a CoinTracking or Blockpit export against the book ([#660](https://github.com/bitcoinaustria/kassiber/pull/660)).
- Import Bisq trade history as a per-trade escrow ledger ([#783](https://github.com/bitcoinaustria/kassiber/pull/783), [#784](https://github.com/bitcoinaustria/kassiber/pull/784), [#785](https://github.com/bitcoinaustria/kassiber/pull/785), [#786](https://github.com/bitcoinaustria/kassiber/pull/786)).
- Import CAMT.053, MT940 and CSV bank statements and match their lines to purchases ([#787](https://github.com/bitcoinaustria/kassiber/pull/787), [#788](https://github.com/bitcoinaustria/kassiber/pull/788), [#789](https://github.com/bitcoinaustria/kassiber/pull/789), [#790](https://github.com/bitcoinaustria/kassiber/pull/790), [#791](https://github.com/bitcoinaustria/kassiber/pull/791)).
- Tell Bitcoin from other crypto assets on exchanges, store an exchange's reported BTC balance as a checkpoint, and show honest re-import results ([#833](https://github.com/bitcoinaustria/kassiber/pull/833), [#858](https://github.com/bitcoinaustria/kassiber/pull/858), [#863](https://github.com/bitcoinaustria/kassiber/pull/863), [#867](https://github.com/bitcoinaustria/kassiber/pull/867), [#868](https://github.com/bitcoinaustria/kassiber/pull/868)).
- Link exchange deposits and withdrawals, and BTCPay Bark on-chain sweeps, to the owner's wallets ([#879](https://github.com/bitcoinaustria/kassiber/pull/879), [#864](https://github.com/bitcoinaustria/kassiber/pull/864)).
- Sync BTCPay 2.4 wallets and Bark through BTCPay ([#722](https://github.com/bitcoinaustria/kassiber/pull/722)).
- Export and verify encrypted replay bundles from the CLI, the daemon and the desktop's Logs screen ([#792](https://github.com/bitcoinaustria/kassiber/pull/792), [#793](https://github.com/bitcoinaustria/kassiber/pull/793), [#794](https://github.com/bitcoinaustria/kassiber/pull/794), [#795](https://github.com/bitcoinaustria/kassiber/pull/795), [#796](https://github.com/bitcoinaustria/kassiber/pull/796), [#797](https://github.com/bitcoinaustria/kassiber/pull/797)).
- Check whether stored journals are reproducible ([#752](https://github.com/bitcoinaustria/kassiber/pull/752)).
- Document the tax policy choices that differ from other tools ([#801](https://github.com/bitcoinaustria/kassiber/pull/801)).
- Ask once for a GitHub star from the desktop ([#881](https://github.com/bitcoinaustria/kassiber/pull/881)).
- Review the Austrian regime, carry reviewed taxability onto country forms and report exact E 1kv amounts ([#779](https://github.com/bitcoinaustria/kassiber/pull/779)).
- Let Austrian books choose the disposal order and split a disposal across a wallet's Neu and Alt holdings; offer generic books per-wallet pools ([`6cb6d2e9`](https://github.com/bitcoinaustria/kassiber/commit/6cb6d2e9fd23f962cc1f4dd4ddd6932b42df569f), [`a7b28a20`](https://github.com/bitcoinaustria/kassiber/commit/a7b28a204ca8ca5a834873eb606d8a58f34e61fb)).
- Open the assistant beside the page and let it count what the page counts ([#668](https://github.com/bitcoinaustria/kassiber/pull/668)).
- Bring a model picker and composer to the chat, with fast mode for Codex and Claude Opus and one permission-mode control ([#653](https://github.com/bitcoinaustria/kassiber/pull/653), [#655](https://github.com/bitcoinaustria/kassiber/pull/655), [#709](https://github.com/bitcoinaustria/kassiber/pull/709), [#700](https://github.com/bitcoinaustria/kassiber/pull/700)).
- Add AI providers through a wizard, with a card, an off switch and a default effort for each ([#666](https://github.com/bitcoinaustria/kassiber/pull/666), [#674](https://github.com/bitcoinaustria/kassiber/pull/674), [#675](https://github.com/bitcoinaustria/kassiber/pull/675)).
- Use an OpenRouter, OpenAI or other OpenAI-compatible key, or GitHub Copilot through a generic ACP adapter, with the assistant ([#670](https://github.com/bitcoinaustria/kassiber/pull/670), [#652](https://github.com/bitcoinaustria/kassiber/pull/652)).
- Give every AI provider full agent access unless the user restricts it, with permission modes, inline tool approvals and undo ([#678](https://github.com/bitcoinaustria/kassiber/pull/678), [#684](https://github.com/bitcoinaustria/kassiber/pull/684), [#685](https://github.com/bitcoinaustria/kassiber/pull/685)).
- Let the assistant draw charts from the local books and show them as Overview widgets ([#676](https://github.com/bitcoinaustria/kassiber/pull/676), [`0d7369ee`](https://github.com/bitcoinaustria/kassiber/commit/0d7369ee14199482cd802315ed38157aa66b2c30)).
- Let the assistant revise custody components, carry journal writes with their per-year tax delta, and import an attached file as a consented plan ([#679](https://github.com/bitcoinaustria/kassiber/pull/679), [#680](https://github.com/bitcoinaustria/kassiber/pull/680), [#682](https://github.com/bitcoinaustria/kassiber/pull/682)).
- Attach files to the chat by dropping or pasting them, and read images and PDFs through the on-device reader ([#689](https://github.com/bitcoinaustria/kassiber/pull/689), [#693](https://github.com/bitcoinaustria/kassiber/pull/693), [#697](https://github.com/bitcoinaustria/kassiber/pull/697), [#698](https://github.com/bitcoinaustria/kassiber/pull/698)).
- Show the assistant's links, edits and decisions as the app's own cards with Undo, and show what it sees in a context tray ([#810](https://github.com/bitcoinaustria/kassiber/pull/810), [#815](https://github.com/bitcoinaustria/kassiber/pull/815), [#812](https://github.com/bitcoinaustria/kassiber/pull/812)).
- Show the assistant's work as one timeline and its consent requests as Allow / Deny cards ([`8ff66374`](https://github.com/bitcoinaustria/kassiber/commit/8ff66374c60c720bd545f54cdca87910250ae500), [`a787fba5`](https://github.com/bitcoinaustria/kassiber/commit/a787fba5a6f8ed791541619f72a827fa28bd213d)).
- Let external agents act within a user-chosen grant over MCP, and set up Kassiber MCP in any major agent host ([#686](https://github.com/bitcoinaustria/kassiber/pull/686), [#878](https://github.com/bitcoinaustria/kassiber/pull/878)).
- Serve the AI provider broker from the `kassiber` binary ([#741](https://github.com/bitcoinaustria/kassiber/pull/741)).
- Give small models a tool-area index, `load_tools` and core tax figures, and teach the assistant evidence rules ([#677](https://github.com/bitcoinaustria/kassiber/pull/677), [#683](https://github.com/bitcoinaustria/kassiber/pull/683)).
- Roll quarantine up by root cause, verify rows and report wallet completeness ([#681](https://github.com/bitcoinaustria/kassiber/pull/681)).

### Fixed

- Lead the Quarantine page with what needs the user, and fix its scopes, badge and errors ([#643](https://github.com/bitcoinaustria/kassiber/pull/643), [#644](https://github.com/bitcoinaustria/kassiber/pull/644), [#646](https://github.com/bitcoinaustria/kassiber/pull/646), [#647](https://github.com/bitcoinaustria/kassiber/pull/647), [#656](https://github.com/bitcoinaustria/kassiber/pull/656)).
- Keep credentials out of errors, logs and the book ([#717](https://github.com/bitcoinaustria/kassiber/pull/717)).
- Correct exit tax, prices, pair fees, import identities and lot order ([#719](https://github.com/bitcoinaustria/kassiber/pull/719)).
- Wait for the writer, roll back cleanly and publish files atomically on every write ([#720](https://github.com/bitcoinaustria/kassiber/pull/720), [#824](https://github.com/bitcoinaustria/kassiber/pull/824)).
- Fix wallet sync, import and crash bugs ([#721](https://github.com/bitcoinaustria/kassiber/pull/721), [#860](https://github.com/bitcoinaustria/kassiber/pull/860)).
- Store custody and journal data on shared groundwork ([#718](https://github.com/bitcoinaustria/kassiber/pull/718)).
- Settle spends a confirmed conflicting spend replaced ([#807](https://github.com/bitcoinaustria/kassiber/pull/807)).
- Resolve a received Payjoin through its acquisition kind ([#808](https://github.com/bitcoinaustria/kassiber/pull/808)).
- Show "unconfirmed" instead of the 1970 placeholder transaction time ([#813](https://github.com/bitcoinaustria/kassiber/pull/813)).
- Retry a refused Bitcoin Core descriptor import over Core's own range ([#873](https://github.com/bitcoinaustria/kassiber/pull/873)).
- Read Binance withdrawal times as the UTC text Binance sends ([#884](https://github.com/bitcoinaustria/kassiber/pull/884)).
- Extend the bundled Kraken BTC history through Q3 2026 ([#897](https://github.com/bitcoinaustria/kassiber/pull/897)).
- State January and February 2022 under the new Austrian rules, and keep an Austrian summary PDF whose range starts before 2022 ([#906](https://github.com/bitcoinaustria/kassiber/pull/906), [`82395a63`](https://github.com/bitcoinaustria/kassiber/commit/82395a636bbe866aaa5e8276860df9f9d70e7443)).
- Make the review, summary PDF and country forms agree ([#782](https://github.com/bitcoinaustria/kassiber/pull/782)).
- Show income basis in the Tax panel and omitted years in link previews ([#781](https://github.com/bitcoinaustria/kassiber/pull/781)).
- Stop review workflows panicking for registry tax countries ([#740](https://github.com/bitcoinaustria/kassiber/pull/740)).
- Probe only acknowledged AI providers and keep Incognito chats off the CLIs' disks ([#669](https://github.com/bitcoinaustria/kassiber/pull/669)).
- Fix assistant provider compatibility and saved model inventories ([#714](https://github.com/bitcoinaustria/kassiber/pull/714)).
- Make the assistant read the item pinned with "Ask about this" and the custody gap under review ([#809](https://github.com/bitcoinaustria/kassiber/pull/809), [#814](https://github.com/bitcoinaustria/kassiber/pull/814)).
- Keep data on screen while the book refreshes and swap it as one revision ([#738](https://github.com/bitcoinaustria/kassiber/pull/738)).
- Deliver desktop answers only to callers that still hold their ticket ([#823](https://github.com/bitcoinaustria/kassiber/pull/823)).
- Keep the app responsive while a save dialog is open ([#664](https://github.com/bitcoinaustria/kassiber/pull/664)).
- Refuse two silent Bisq and bank CSV edge cases, and keep replay exports faithful under pseudonyms ([#803](https://github.com/bitcoinaustria/kassiber/pull/803), [#804](https://github.com/bitcoinaustria/kassiber/pull/804), [#802](https://github.com/bitcoinaustria/kassiber/pull/802)).
- Fix the SQLCipher initialization race ([#805](https://github.com/bitcoinaustria/kassiber/pull/805)).
- Repair unreleased development schema leftovers when a book opens ([`22afc52d`](https://github.com/bitcoinaustria/kassiber/commit/22afc52db308f49d591786c0ebe2ce5952c14869)).
- Bind external MCP agents to the desktop session ([#907](https://github.com/bitcoinaustria/kassiber/pull/907)).
- Fix the glass transaction graph's view and fold big transactions ([`d31b8b00`](https://github.com/bitcoinaustria/kassiber/commit/d31b8b009080dd82cc4c8f9b25337b11a8ae0f67), [#637](https://github.com/bitcoinaustria/kassiber/pull/637), [#638](https://github.com/bitcoinaustria/kassiber/pull/638), [#639](https://github.com/bitcoinaustria/kassiber/pull/639)).
- Polish the transaction sheet: tab layout, bitcoin/fiat amounts, the docked panel and the period picker ([#636](https://github.com/bitcoinaustria/kassiber/pull/636), [#640](https://github.com/bitcoinaustria/kassiber/pull/640), [#688](https://github.com/bitcoinaustria/kassiber/pull/688), [#699](https://github.com/bitcoinaustria/kassiber/pull/699), [#701](https://github.com/bitcoinaustria/kassiber/pull/701)).
- Fix Review recounts, privacy masking and per-asset price labels ([`bd162cac`](https://github.com/bitcoinaustria/kassiber/commit/bd162caca7a507e4c42e94a4078e9b489d0264ce)).
- Make desktop toasts one consistent, private stack with translated error titles ([#882](https://github.com/bitcoinaustria/kassiber/pull/882), [#898](https://github.com/bitcoinaustria/kassiber/pull/898)).
- Simplify the lock screen to the wordmark and passphrase ([#704](https://github.com/bitcoinaustria/kassiber/pull/704), [#705](https://github.com/bitcoinaustria/kassiber/pull/705), [#896](https://github.com/bitcoinaustria/kassiber/pull/896)).
- Wire three dead desktop buttons ([#806](https://github.com/bitcoinaustria/kassiber/pull/806)).
- Make the title bar readable in narrow windows and draw the chart without a rate ([#871](https://github.com/bitcoinaustria/kassiber/pull/871)).
- Rebuild the light theme, calm the chain artwork and quiet the surfaces ([#695](https://github.com/bitcoinaustria/kassiber/pull/695), [#775](https://github.com/bitcoinaustria/kassiber/pull/775)).
- Fit a full txid on one line in Reconcile's address list ([#635](https://github.com/bitcoinaustria/kassiber/pull/635)).
- Keep a synced row's typed txid in the transfer matcher ([#642](https://github.com/bitcoinaustria/kassiber/pull/642)).
- Explain the chart's incomplete cost basis where it starts ([#651](https://github.com/bitcoinaustria/kassiber/pull/651)).
- Update BDK to 3.2.1 and LWK to 0.20.0, and drop unused TLS, tar and dev dependencies ([#903](https://github.com/bitcoinaustria/kassiber/pull/903), [#743](https://github.com/bitcoinaustria/kassiber/pull/743)).
- Allow macOS signing in the protected notarization workflow and look up the release draft by id ([#633](https://github.com/bitcoinaustria/kassiber/pull/633), [#634](https://github.com/bitcoinaustria/kassiber/pull/634)).
- Build the local macOS app as Kassiber Dev with an ad-hoc seal ([`d3baa825`](https://github.com/bitcoinaustria/kassiber/commit/d3baa825fd80cb36685b91753175d759247a75eb), [`69ad01ca`](https://github.com/bitcoinaustria/kassiber/commit/69ad01cacfca399007103513ea89d53ad9c1c60a)).

## 0.22.78

### Breaking Changes

- Remove device sync; older books drop their replication tables on open while keeping every authored record ([#628](https://github.com/bitcoinaustria/kassiber/pull/628)).
- Remove the general ledger; books with archived ledger rows keep them until an explicit purge ([#629](https://github.com/bitcoinaustria/kassiber/pull/629)).

### Added

- Add native encrypted backup and safe desktop restore ([#563](https://github.com/bitcoinaustria/kassiber/pull/563)).
- Track chain changes affecting saved and filed reports ([#564](https://github.com/bitcoinaustria/kassiber/pull/564)).
- Preview and confirm acquisition classifications with exact accounting effects ([#565](https://github.com/bitcoinaustria/kassiber/pull/565)).
- Explain capital-gains results from retained engine and source evidence ([#566](https://github.com/bitcoinaustria/kassiber/pull/566)).
- Restore intra-wallet chain lineage for source-of-funds and let it assemble itself ([#569](https://github.com/bitcoinaustria/kassiber/pull/569)).
- Explain quarantine causes, roots and next actions ([#576](https://github.com/bitcoinaustria/kassiber/pull/576)).
- Show why transactions are quarantined and what to provide ([#579](https://github.com/bitcoinaustria/kassiber/pull/579)).
- Unify the macOS title bar with the shell and size the window to the screen ([#581](https://github.com/bitcoinaustria/kassiber/pull/581)).
- Remember the side nav, fold it in narrow windows, and add history shortcuts ([#582](https://github.com/bitcoinaustria/kassiber/pull/582)).
- Open the command palette as a launcher, and keep it closed while locked ([#583](https://github.com/bitcoinaustria/kassiber/pull/583)).
- Run brokered commands in the caller's context and make agent outcomes machine-readable ([#588](https://github.com/bitcoinaustria/kassiber/pull/588)).
- Add `kassiber mcp`, a stateless, read-only MCP server for external agents ([#589](https://github.com/bitcoinaustria/kassiber/pull/589)).
- Add an off-by-default desktop switch for external agents (MCP) ([#593](https://github.com/bitcoinaustria/kassiber/pull/593)).
- Let the desktop unlock its encrypted book for the agents you allow ([#596](https://github.com/bitcoinaustria/kassiber/pull/596)).
- Switch books from a picker on the title-bar crumb ([#602](https://github.com/bitcoinaustria/kassiber/pull/602)).
- Rebuild Reconcile as an input-and-results workbench ([#603](https://github.com/bitcoinaustria/kassiber/pull/603)).
- Name unsupported formats in Reconcile and match Lightning invoices ([#604](https://github.com/bitcoinaustria/kassiber/pull/604)).
- Match silent-payment addresses in Reconcile ([#605](https://github.com/bitcoinaustria/kassiber/pull/605)).
- Stream Reconcile's on-chain verify with progress and stop ([#606](https://github.com/bitcoinaustria/kassiber/pull/606)).
- Add a glass ribbon 3D view to the expanded transaction graph ([#609](https://github.com/bitcoinaustria/kassiber/pull/609)).
- Add an offline mode that blocks every outbound connection ([#614](https://github.com/bitcoinaustria/kassiber/pull/614)).
- Cache connection checks and offer an opt-in automatic check ([#615](https://github.com/bitcoinaustria/kassiber/pull/615)).
- Draw the transaction graph as mempool's bowtie in glass ([#617](https://github.com/bitcoinaustria/kassiber/pull/617)).
- Show a wallet's coins as glass blocks above its UTXO table ([#618](https://github.com/bitcoinaustria/kassiber/pull/618)).
- Fill a synced wallet's transaction graphs after the sync ([#619](https://github.com/bitcoinaustria/kassiber/pull/619)).
- Walk the book's history from the graph and list coins below it ([#620](https://github.com/bitcoinaustria/kassiber/pull/620)).
- Give the transaction sheet a wide workspace and a back trail ([#621](https://github.com/bitcoinaustria/kassiber/pull/621)).
- Measure one large wallet's sync and journal step on regtest ([#623](https://github.com/bitcoinaustria/kassiber/pull/623)).
- Make BTCPay a first-class, multi-store balance source ([#626](https://github.com/bitcoinaustria/kassiber/pull/626)).
- Plan extensions and treat outside pull requests as suggestions ([#627](https://github.com/bitcoinaustria/kassiber/pull/627)).
- Sign release manifests with an OpenSSH release key ([#631](https://github.com/bitcoinaustria/kassiber/pull/631)).

### Fixed

- Fix cross-book caches, transaction detail edits, and sync edge cases ([#560](https://github.com/bitcoinaustria/kassiber/pull/560)).
- Fix custody evidence consistency and book initialization ([#561](https://github.com/bitcoinaustria/kassiber/pull/561)).
- Fix LND payment settlement dates and refresh existing imports ([#562](https://github.com/bitcoinaustria/kassiber/pull/562)).
- Preserve native evidence and stop overstating source-of-funds claims ([#567](https://github.com/bitcoinaustria/kassiber/pull/567)).
- Trim agent guidance and repository docs ([#568](https://github.com/bitcoinaustria/kassiber/pull/568)).
- Mount UI tests for source-of-funds auto-assembly, and re-arm it when a draft clears ([#571](https://github.com/bitcoinaustria/kassiber/pull/571)).
- Load assembly inputs once per history assembly ([#572](https://github.com/bitcoinaustria/kassiber/pull/572)).
- Give the attested-refresh fixture an asset ([#573](https://github.com/bitcoinaustria/kassiber/pull/573)).
- Restore fail-closed custody holds and fix the RP2 carry lookup ([#575](https://github.com/bitcoinaustria/kassiber/pull/575)).
- Rebuild journals after every user-triggered sync and import ([#577](https://github.com/bitcoinaustria/kassiber/pull/577)).
- Stop presenting incomplete cost basis as final ([#578](https://github.com/bitcoinaustria/kassiber/pull/578)).
- Keep the dev bridge on the preview's launch book when an import is cleared ([#585](https://github.com/bitcoinaustria/kassiber/pull/585)).
- Frame the lock and setup screens like the shell, and drop the block-field art ([#586](https://github.com/bitcoinaustria/kassiber/pull/586)).
- Fix encrypted-book agent paths: credential migration, lock contention, unlock guidance ([#587](https://github.com/bitcoinaustria/kassiber/pull/587)).
- Give every modal the command palette's treatment ([#592](https://github.com/bitcoinaustria/kassiber/pull/592)).
- Show own Liquid amounts and size confidential strands honestly in the transaction graph ([#594](https://github.com/bitcoinaustria/kassiber/pull/594)).
- Bind the operator broker to its build so several Kassiber builds can share a machine ([#595](https://github.com/bitcoinaustria/kassiber/pull/595)).
- Put page spacing and surface corners on shared layout tokens ([#597](https://github.com/bitcoinaustria/kassiber/pull/597)).
- Stop repeating the page name below the title bar ([#598](https://github.com/bitcoinaustria/kassiber/pull/598)).
- Draw every page card with the shared surfaces ([#599](https://github.com/bitcoinaustria/kassiber/pull/599)).
- Lay out settings as rows and use the app's own controls ([#600](https://github.com/bitcoinaustria/kassiber/pull/600)).
- Rebalance light mode and make focus rings ink ([#601](https://github.com/bitcoinaustria/kassiber/pull/601)).
- Frost the overview chart where cost basis is incomplete ([#611](https://github.com/bitcoinaustria/kassiber/pull/611)).
- Remove the Live data row from the side nav ([#612](https://github.com/bitcoinaustria/kassiber/pull/612)).
- Rebuild the book switcher as grouped book lists ([#613](https://github.com/bitcoinaustria/kassiber/pull/613)).
- Stop re-emitting unchanged BDK transactions and repeating the wallet's scripts in every row ([#624](https://github.com/bitcoinaustria/kassiber/pull/624)).
- Preserve Apple notarization progress ([`2a3eeb89`](https://github.com/bitcoinaustria/kassiber/commit/2a3eeb8985479d91b48db22feed6dda574325aa3)).
- Move macOS release signing into protected CI ([`d85e0dd6`](https://github.com/bitcoinaustria/kassiber/commit/d85e0dd6ea77f311b0dbb57623d72a8211b70ab8)).
- Resume pending macOS notarization without resubmitting ([`8835b221`](https://github.com/bitcoinaustria/kassiber/commit/8835b22113672607040789a691d717814bd2adf9)).
- Use reviewed changelog sections for release notes ([`ef0c3ffb`](https://github.com/bitcoinaustria/kassiber/commit/ef0c3ffb26bff18135ecf152aa4e590da6c0483a)).
- Show one line per source in Add connection ([`1c66d396`](https://github.com/bitcoinaustria/kassiber/commit/1c66d3965c6df9d7d62db01f9ea59cdb25a12b0d)).
- Stop the app's scroll panes from rubber-banding ([`55e1ce1b`](https://github.com/bitcoinaustria/kassiber/commit/55e1ce1bc9288b48090bcc9f7448439e3078f6e9)).
- Stop dialogs, swap sheets and onboarding from rubber-banding ([`12d9bb1f`](https://github.com/bitcoinaustria/kassiber/commit/12d9bb1f9655471e85fddb17de9160c525f2b8a4)).

## 0.22.77

0.22.77 was never published; its changes first shipped in 0.22.78, except the
general-ledger entries (#545, #546, #550), which were removed before publication
([#629](https://github.com/bitcoinaustria/kassiber/pull/629)).

### Added

- Import CoinTracking and Blockpit history with automatic reconciliation ([#527](https://github.com/bitcoinaustria/kassiber/pull/527)).
- Encrypted general accounting and Austrian workpapers through the CLI ([#545](https://github.com/bitcoinaustria/kassiber/pull/545)).
- Accounting tasks through agents with explicit local consent ([#546](https://github.com/bitcoinaustria/kassiber/pull/546)).
- Selected financial AI assistance with explicit disclosure grants ([#550](https://github.com/bitcoinaustria/kassiber/pull/550)).
- Local chain investigations and guided source-of-funds reports ([#551](https://github.com/bitcoinaustria/kassiber/pull/551)).
- Incremental local chain observation index ([#553](https://github.com/bitcoinaustria/kassiber/pull/553)).
- Encrypted local evidence watches and a change inbox ([#554](https://github.com/bitcoinaustria/kassiber/pull/554)).
- Bounded recurring Bitcoin Core acquisition and resumable block history ([#555](https://github.com/bitcoinaustria/kassiber/pull/555)).
- Developer ID signing and automated macOS notarization tooling ([#547](https://github.com/bitcoinaustria/kassiber/pull/547)).
- Unpublished macOS notarization candidates ([#557](https://github.com/bitcoinaustria/kassiber/pull/557)).

### Fixed

- Unify custody and source-of-funds review across agents, CLI and desktop ([#543](https://github.com/bitcoinaustria/kassiber/pull/543)).
- Reject non-fiat cash legs in generic Bitcoin ledger imports ([#544](https://github.com/bitcoinaustria/kassiber/pull/544)).
- Book compensation as acquisitions with configurable basis pools ([#542](https://github.com/bitcoinaustria/kassiber/pull/542)).
- Update cryptography and frontend dependencies ([#548](https://github.com/bitcoinaustria/kassiber/pull/548)).
- Update the RP2 dependency ([#549](https://github.com/bitcoinaustria/kassiber/pull/549)).
- Bind books to immutable chain networks and safely split mixed history ([#552](https://github.com/bitcoinaustria/kassiber/pull/552)).
- Fix Linux repository publishing on Bash 3.2 ([#556](https://github.com/bitcoinaustria/kassiber/pull/556)).
- Create new book schemas in one transaction ([#558](https://github.com/bitcoinaustria/kassiber/pull/558)).
- Serialize refresh execution and preserve failure diagnostics ([#559](https://github.com/bitcoinaustria/kassiber/pull/559)).
- Reject negative fees before tax normalization ([`4f198208`](https://github.com/bitcoinaustria/kassiber/commit/4f198208c325bfd1dd8a7b0c3e37f653cb2aba57)).
- Cover negative fee evidence rows by anchor ([`4956f76b`](https://github.com/bitcoinaustria/kassiber/commit/4956f76bb34b78632d1a2394161e1912d25d1a0d)).
- Keep transaction details in one sheet while resolving ([`3714fbd5`](https://github.com/bitcoinaustria/kassiber/commit/3714fbd5973688f4bdce8fc811aa21f8a172027a)).
- Update package versions to 0.22.77 ([`0ba2eb6c`](https://github.com/bitcoinaustria/kassiber/commit/0ba2eb6c9a360a4f5ef821b093981e343dd3a780)).
