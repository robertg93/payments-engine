# Payments Engine

Reads a CSV of transactions, applies them in order, and prints the final state of each client account as CSV. The full specification is in [SPEC.md](SPEC.md).

## Usage

```
cargo run -- transactions.csv > accounts.csv
```

Output goes to stdout, sorted by client id. Skipped rows and errors are logged to stderr. Exit code `0` means the file was processed (some rows may have been skipped). Exit code `1` means a fatal error.

## Assumptions

- Only deposits can be disputed. Dispute, resolve and chargeback must name the client that owns the deposit; otherwise they are ignored.
- A dispute can leave available negative (funds already withdrawn). After a chargeback, total can be negative too. The partner has already taken the money back, so the negative balance is what the client owes.
- Dispute lifecycle is `Normal → Disputed → Resolved | ChargedBack`. A resolved deposit cannot be disputed again.
- A locked account rejects deposits and withdrawals (client actions), but dispute/resolve/chargeback on its other deposits still work, because they come from the payment partner and reflect what really happened.
- Duplicate tx ids: the first deposit or withdrawal with an id wins, even if it was rejected. Dispute/resolve/chargeback rows don't use up ids.
- Amounts must be `> 0`, `<= 10^14`, with at most 4 decimal places. Longer amounts are rejected, not rounded.
- Type names are exact lowercase. Whitespace around values and headers is trimmed.
- A valid row creates the client's account even if the engine rejects the transaction. A row that fails parsing or validation creates no account.

## Correctness and testing

- Rows are parsed into `RawRecord` and converted to `Tx` with `TryFrom`, so the engine only gets valid transactions (a deposit always has an amount, a dispute never has one).
- Amounts use `rust_decimal`, not floats. With the `10^14` cap and `u32` tx ids, balances fit in `Decimal` exactly, so sums never round.
- With the amount cap, overflow can't happen from input. Checked arithmetic stays as a safety net (withdrawal uses plain subtraction after the funds check). `total` is always computed as `available + held`.
- Unit tests in `engine.rs` and `transaction.rs` assert exact error variants.
- `tests/cli.rs` runs the binary on every fixture in `tests/fixtures/` (one pair per spec section) and compares stdout byte-for-byte. Separate tests cover the fatal cases and exit codes.
- `cargo test`, `cargo clippy -- -D warnings` and `cargo fmt --check` are clean.

## Error handling

- Row errors (`RowError`: bad CSV, unknown type, bad amount, too many fields, invalid UTF-8) and engine rejections (`TxError`: duplicate, insufficient funds, not found, client mismatch, locked, wrong state) are logged to stderr and the row is skipped.
- Fatal errors: wrong argument count, file can't be opened, missing or wrong header, I/O error while reading. They print to stderr, write nothing to stdout and exit `1`.
- The engine itself never logs; it returns errors and `main` decides what to print.

## Efficiency and memory limits

- The file is streamed row by row and never loaded into memory.
- Memory is O(accounts + deposits + seen tx ids): at most 65,536 accounts, plus one entry per deposit (kept as a possible dispute target) and one id per deposit/withdrawal. Each deposit costs tens of bytes, so millions of deposits fit easily, but the worst case (all 2^32 tx ids used as deposits) would need hundreds of GB.
- In a real system I wouldn't keep all deposits in RAM. They would live in a persistent store (e.g. a database or RocksDB), and deposits older than the dispute window could be dropped from the hot set.

## Scaling to many concurrent streams

Not implemented. The engine is synchronous and owns its state, so it could be reused as follows:

- Shard by client id: each worker owns a set of clients and their accounts (e.g. client_id % number_of_workers), and every transaction for a client goes to the same worker, which keeps per-client order without locks.
- tx-id uniqueness is global, so duplicate checks would need a shared store (or ids partitioned per stream).
- Incoming streams (e.g. TCP connections) would be parsed independently and routed to workers over channels.

## AI usage

See [AI_USAGE.md](AI_USAGE.md).
