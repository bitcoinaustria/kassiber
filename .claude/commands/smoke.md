Run the CLI smoke checks only — faster than the full gate, covers the behavior pin.

Run the binary's own black-box tests against this checkout. Some read locked
test data, so fetch it first if the lock changed.

```bash
./scripts/fetch-test-data.sh
cargo test --locked -p kassiber --features test-harness --test binary --test black_box
```
