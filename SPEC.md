# Payments Engine — Specification

A Rust CLI that reads a CSV file of client transactions, processes them in order, and writes the final state of every client account to stdout as CSV.

---

## 1. Requirements

### 1.1 CLI

```
cargo run -- transactions.csv > accounts.csv
```

- The program takes exactly one argument: the path to the input CSV. The path doesn't have to be valid UTF-8.
- The output CSV goes to **stdout**. Errors and logs go to **stderr**.
- Exit code `0` means the file was processed, even if some rows were skipped. Exit code `1` means a fatal error.

### 1.2 Input format

```
type, client, tx, amount
deposit, 1, 1, 1.0
deposit, 2, 2, 2.0
deposit, 1, 3, 2.0
withdrawal, 1, 4, 1.5
withdrawal, 2, 5, 3.0
```

| Column   | Type              | Notes                                                       |
|----------|-------------------|-------------------------------------------------------------|
| `type`   | string            | `deposit`, `withdrawal`, `dispute`, `resolve`, `chargeback` |
| `client` | `u16`             | client id                                                   |
| `tx`     | `u32`             | transaction id, unique                                      |
| `amount` | decimal, ≤ 4 dp, ≤ 10^14 | required for deposit/withdrawal; empty or missing otherwise |

- Values and headers may have whitespace around them.
- Rows are in chronological order. Client ids are not in any order.

### 1.3 Output format

```
client,available,held,total,locked
1,1.5,0,1.5,false
2,2,0,2,false
```

| Column      | Meaning                                    |
|-------------|--------------------------------------------|
| `available` | funds available to use: `total - held`     |
| `held`      | funds held by a dispute: `total - available` |
| `total`     | `available + held`                         |
| `locked`    | `true` after a chargeback                  |

### 1.4 Transaction types

| Type         | Effect                                                                                  | Refers to          |
|--------------|-----------------------------------------------------------------------------------------|--------------------|
| `deposit`    | `available += amount`, `total += amount`                                                | own tx id          |
| `withdrawal` | `available -= amount`, `total -= amount`; only if `amount <= available`                 | own tx id          |
| `dispute`    | `available -= deposit.amount`, `held += deposit.amount`; total unchanged                | a deposit's tx id  |
| `resolve`    | `held -= deposit.amount`, `available += deposit.amount`; total unchanged                | a disputed deposit |
| `chargeback` | `held -= deposit.amount`, `total -= deposit.amount`; account becomes **locked**         | a disputed deposit |

Dispute, resolve and chargeback rows that refer to a tx that doesn't exist, or that is in the wrong state, are ignored.

---

## 2. Assumptions

### Transaction rules
1. **Locked accounts**: deposits and withdrawals are rejected. Dispute, resolve and chargeback on the account's other deposits are still processed.
2. **Disputing spent funds is allowed.** `available` (and `total`, after a chargeback) may go negative. Example: deposit 10, withdraw 8, dispute → available `-8`, held `10`, total `2`.
3. **Only deposits can be disputed.** A dispute that refers to a withdrawal is treated as "tx not found".
4. **Client must match.** A dispute, resolve or chargeback whose `client` differs from the deposit's owner is ignored.
5. **Dispute lifecycle**: `Normal → Disputed → Resolved | ChargedBack`. `Resolved` and `ChargedBack` are final, so a resolved deposit cannot be disputed again.
6. **Duplicate tx ids**: the first deposit or withdrawal with a given id wins, **even if it was rejected** (insufficient funds, locked account). Later deposits or withdrawals with that id are ignored, whatever their client.
7. **Dispute, resolve and chargeback rows don't use up tx ids.** They only refer to ids.
8. An **amount on a dispute, resolve or chargeback row is ignored**. The original deposit's amount is always used.

### Input validation
9. A malformed row is **logged to stderr and skipped**. Processing continues.
10. Amounts must be `> 0` and have **at most 4 decimal places**. Longer amounts are **rejected, not rounded**. The check uses the scale as written, so `1.00000` is rejected.
    Amounts must also be **at most `10^14`** (`MAX_AMOUNT`). A larger amount is a malformed row. Each deposit has its own `u32` tx id, so every balance stays within `2^32 × 10^14 ≈ 4.3 × 10^23`. With 4 decimals that needs at most 28 digits, which `Decimal` holds exactly, so sums never round. The cap also catches amounts that `Decimal` parsing would round, such as `79228162514264337593543950335.4`.
11. Type names must be **exact lowercase**. `Deposit` is an unknown type.
12. A row with **more than 4 fields** is malformed. A row with fewer than 3 fields fails to parse and is malformed.
13. A `client` outside `u16`, or a `tx` outside `u32`, negative or non-numeric, makes the row malformed.
14. **Account creation**: a well-formed row creates its client's account (zero balances), even if the engine then rejects the transaction. A row that fails to parse creates no account.

### File-level / fatal
15. The header must be exactly `type,client,tx,amount` after trimming. Otherwise it's a fatal error.
16. An empty file (no header) is a fatal error. A file with only the header is valid, and the output is only the header.
17. Fatal errors are: wrong argument count, file can't be opened, bad or missing header, and an I/O error partway through the file. They print a message to stderr, write **nothing to stdout**, and exit `1`.
18. A row that isn't valid UTF-8 is a malformed row, not a fatal error.

### Output
19. Rows are **sorted by client id**.
20. Amounts are printed after `Decimal::normalize()`: trailing zeros removed, no padding, at most 4 decimals. For example `1.0 → 1`, `1.5000 → 1.5`, `0.00 → 0`.
21. There are no spaces after the commas, and `locked` is `true`/`false`.

---

## 3. Design

### 3.1 Modules

```
src/
  main.rs         main() + run() only
  transaction.rs  RawRecord, Tx, RowError, TryFrom<RawRecord> for Tx
  engine.rs       Engine state, Account, Deposit, TxError, process()
  csv_io.rs       read(impl Read) / write(impl Write, accounts iterator)
tests/
  cli.rs          fixture-driven and exit-code tests against the binary
  fixtures/       X.input.csv + X.expected.csv, one pair per section of 4.2–4.7 plus the 4.8 fixtures
  fatal/          inputs for the exit-code tests (empty.csv, wrong_header.csv)
```

There is no `lib.rs`. Integration tests run the compiled binary.

### 3.2 Data flow

```
File ──csv::Reader──► RawRecord ──TryFrom──► Tx ──Engine::process()──► state
                         │                    │            │
                    csv io error          RowError      TxError
                      (fatal)          (log, skip)   (log, skip)

after the last row: Engine::accounts() (BTreeMap order) ──csv::Writer──► stdout
```

- `main()` calls `run()`. On `Err`, it prints the error to stderr and exits `1`.
- `run() -> Result<(), Box<dyn Error>>`:
  1. Check the arguments with `env::args_os()`, so a non-UTF-8 path doesn't panic: there must be exactly one. Otherwise return a usage message.
  2. Open the file. If that fails, the error message includes the file path (`Path::display`).
  3. Loop over `csv_io::read(file)`:
     ```rust
     for item in csv_io::read(file)? {
         match item? {                                  // outer Err = fatal
             Ok(tx) => if let Err(e) = engine.process(tx) {
                 eprintln!("rejected: {e}");
             },
             Err(e) => eprintln!("bad row: {e}"),       // inner Err = RowError
         }
     }
     ```
  4. `csv_io::write(io::stdout(), engine.accounts())`.

### 3.3 `transaction.rs`

```rust
#[derive(Deserialize)]
struct RawRecord {
    #[serde(rename = "type")]
    tx_type: String,
    client: u16,
    tx: u32,
    #[serde(default)]
    amount: Option<Decimal>,
}

enum Tx {
    Deposit    { client: u16, tx: u32, amount: Decimal },
    Withdrawal { client: u16, tx: u32, amount: Decimal },
    Dispute    { client: u16, tx: u32 },
    Resolve    { client: u16, tx: u32 },
    Chargeback { client: u16, tx: u32 },
}

#[derive(thiserror::Error, Debug)]
enum RowError {
    Csv(csv::Error),          // deserialize / UTF-8 / field-count error on one record
    TooManyFields(usize),
    UnknownType(String),
    MissingAmount,
    NonPositiveAmount(Decimal),
    TooManyDecimals(Decimal),
    AmountTooLarge(Decimal),
}

const MAX_AMOUNT: u64 = 100_000_000_000_000;   // compared as Decimal::from(MAX_AMOUNT)
```

`TryFrom<RawRecord> for Tx` does the following:
- It matches `tx_type` exactly against the 5 type names.
- For deposit and withdrawal, the amount must be `Some`, `> 0`, `<= MAX_AMOUNT`, and `scale() <= 4`, checked in that order.
- For dispute, resolve and chargeback, the amount is dropped.

### 3.4 `csv_io.rs`

**`read(r: impl Read) -> Result<impl Iterator<Item = Row>, Box<dyn Error>>`**, where `type Row = Result<Result<Tx, RowError>, Box<dyn Error>>`.
- `ReaderBuilder::new().trim(Trim::All).flexible(true)`. Headers are on by default.
- Before streaming, it checks the header: if it's empty, it's `missing header` (fatal). If it isn't exactly `HEADER = ["type", "client", "tx", "amount"]`, it's `invalid header` (fatal).
- It streams with `into_records()`, which reuses nothing across rows and never collects.
  - If `record.len() > 4`, the row gets `RowError::TooManyFields`.
  - Otherwise it calls `record.deserialize::<RawRecord>(Some(&headers))` and then `Tx::try_from`.
- csv errors are sorted with `err.is_io_error()`. An I/O error is fatal and goes in the outer `Err`. Everything else (deserialize, UTF-8, unequal lengths) becomes `RowError::Csv` in the inner `Err`.

**`write<'a>(w: impl Write, accounts: impl Iterator<Item = (u16, &'a Account)>) -> Result<(), Box<dyn Error>>`**
- Uses `WriterBuilder::new().has_headers(false).from_writer(w)`. The writer buffers internally, so no `BufWriter` is needed. Automatic headers are off: `write_record` doesn't stop `serialize` from writing its own header, so leaving them on would print the header twice.
- It writes `OUTPUT_HEADER = ["client", "available", "held", "total", "locked"]` **explicitly** with `write_record`, so a run with no accounts still prints the header.
- It serializes one row per account, in the iterator's order (client id order):
  ```rust
  struct OutputRow { client: u16, available: Decimal, held: Decimal, total: Decimal, locked: bool }
  impl OutputRow { fn new(client: u16, account: &Account) -> Self }
  ```
  `OutputRow::new` passes each amount through `.normalize()`.
- It ends with an explicit `writer.flush()?`, so write errors aren't hidden by `Drop`.

### 3.5 `engine.rs`

```rust
struct Engine {
    accounts: BTreeMap<u16, Account>,   // private; sorted output for free
    deposits: HashMap<u32, Deposit>,    // successful deposits only (dispute targets)
    seen_tx:  HashSet<u32>,             // every deposit/withdrawal id ever seen
}

struct Account { available: Decimal, held: Decimal, locked: bool }
impl Account { fn total(&self) -> Decimal { self.available + self.held } }

struct Deposit { client: u16, amount: Decimal, state: DepositState }
enum DepositState { Normal, Disputed, Resolved, ChargedBack }

#[derive(thiserror::Error, Debug)]
enum TxError {
    Duplicate(u32),
    InsufficientFunds { client: u16, tx: u32 },
    NotFound(u32),
    ClientMismatch { tx: u32, client: u16 },
    Locked(u16),
    InvalidState { tx: u32 },
    Overflow { tx: u32 },
}
```

**`accounts(&self) -> impl Iterator<Item = (u16, &Account)>`** iterates the accounts in client id order.

**`process(&mut self, tx: Tx) -> Result<(), TxError>`** only dispatches to one private method per type:
```rust
match tx {
    Tx::Deposit { client, tx, amount } => self.deposit(client, tx, amount),
    Tx::Withdrawal { client, tx, amount } => self.withdraw(client, tx, amount),
    Tx::Dispute { client, tx } => self.dispute(client, tx),
    Tx::Resolve { client, tx } => self.resolve(client, tx),
    Tx::Chargeback { client, tx } => self.chargeback(client, tx),
}
```
The engine never logs. Every method first runs `accounts.entry(client).or_default()`. Dispute, resolve and chargeback look up the deposit with a shared `find_deposit` helper (`NotFound` → `ClientMismatch` → `InvalidState`).

| Tx           | Checks, in order                                                                              | On success                                           |
|--------------|-----------------------------------------------------------------------------------------------|------------------------------------------------------|
| `Deposit`    | id already in `seen_tx` → `Duplicate`; add id to `seen_tx`; locked → `Locked`; `available + amt` or `available + amt + held` overflows → `Overflow` | `available += amt`; store `Deposit{state: Normal}`   |
| `Withdrawal` | id already in `seen_tx` → `Duplicate`; add id to `seen_tx`; locked → `Locked`; `available < amt` → `InsufficientFunds` | `available -= amt`                                   |
| `Dispute`    | not in `deposits` → `NotFound`; client ≠ owner → `ClientMismatch`; state ≠ `Normal` → `InvalidState`; overflow | `available -= amt`, `held += amt`, state `Disputed`  |
| `Resolve`    | `NotFound`; `ClientMismatch`; state ≠ `Disputed` → `InvalidState`; overflow                    | `held -= amt`, `available += amt`, state `Resolved`  |
| `Chargeback` | `NotFound`; `ClientMismatch`; state ≠ `Disputed` → `InvalidState`; overflow                    | `held -= amt`, `locked = true`, state `ChargedBack`  |

- All arithmetic uses `checked_add` and `checked_sub`, computed before anything is changed, so on overflow the account is left unchanged. The exception is the withdrawal: it uses plain `available -= amt`, which can't overflow because the `available >= amt` check just passed.
- The deposit's second check (`+ held`) makes sure `total()`, a plain addition, can never overflow.
- With `MAX_AMOUNT` (rule 10), overflow and rounding can't happen for any input file. The checked arithmetic and `TxError::Overflow` stay as a defensive guard for `Tx` values built directly, as in the P6 unit test.
- **Invariants**: `total == available + held` holds by construction. `held >= 0` always holds, because held only grows by a deposit's amount and only shrinks by that same amount.
- **Memory**: the program streams the file, so memory is O(accounts + deposits + seen ids). The input file itself is never held in memory.

### 3.6 Crates

```toml
[package]
edition = "2024"
rust-version = "1.85"    # minimum for edition 2024

[dependencies]
csv = "1"
serde = { version = "1", features = ["derive"] }
rust_decimal = { version = "1", features = ["serde-str"] }
thiserror = "2"

[dev-dependencies]
# none — tests use std::process::Command and std::fs
```

---

## 4. Test cases

### 4.1 Test layout

- **Unit tests** go in `engine.rs`, built directly from `Tx` values, and in `transaction.rs`, testing `TryFrom` validation. They assert on the exact `TxError` and `RowError` variants.
- **Fixture tests** are in `tests/cli.rs`. There is one fixture pair per section 4.2–4.7: `deposit_withdrawal`, `dispute`, `resolve_chargeback`, `locked`, `precision` and `validation`. Each pair holds all of its section's cases. Each case uses its own client ids and its own tx id range (case k uses tx `k*100+…`), because tx ids are global across a file. "header only" cases add no row to the expected output. The 4.8 fixtures are `header_only` (C5), `basic` (C6) and `mixed` (C7). There is a single test that loops over `tests/fixtures/*.input.csv`. It counts the fixtures it ran and fails if there were none. For each file it runs the binary via `Command::new(env!("CARGO_BIN_EXE_payments-engine"))`, checks that the exit code is `0`, and compares stdout byte-for-byte with the matching `X.expected.csv`. It collects every mismatch and fails once, naming each failing fixture.
- **Exit-code tests** are in `tests/cli.rs` and cover the cases with a non-zero exit (C1–C4), with their inputs in `tests/fatal/`. Each checks the exit code, that stdout is empty, and the expected text on stderr. A separate test runs the `mixed` fixture and checks that stderr isn't empty (C7).

In the cases below, the header row is left out of the inputs. Expected rows are `client,available,held,total,locked`. "header only" means the output is just the header line.

### 4.2 Deposit / Withdrawal

| ID   | Scenario                                       | Input                                                                    | Expected                                   |
|------|------------------------------------------------|--------------------------------------------------------------------------|--------------------------------------------|
| DW1  | deposit increases available and total          | `deposit,1,1,10`                                                         | `1,10,0,10,false`                          |
| DW2  | withdrawal decreases available and total       | `deposit,1,1,10` · `withdrawal,1,2,4`                                    | `1,6,0,6,false`                            |
| DW3  | insufficient funds → rejected, unchanged       | `deposit,1,1,10` · `withdrawal,1,2,15`                                   | `1,10,0,10,false`                          |
| DW4  | withdraw exactly available                     | `deposit,1,1,10` · `withdrawal,1,2,10`                                   | `1,0,0,0,false`                            |
| DW5  | zero / negative amounts rejected               | `deposit,1,1,0` · `deposit,1,2,-5` · `withdrawal,1,3,0`                  | header only                                |
| DW6  | duplicate id ignored, even if first failed     | `withdrawal,1,1,5` · `deposit,1,1,10` · `deposit,1,2,10` · `deposit,1,2,10` | `1,10,0,10,false`                       |
| DW7  | same id from another client is a duplicate     | `deposit,1,1,10` · `deposit,2,1,5`                                       | `1,10,0,10,false` · `2,0,0,0,false`        |
| DW8  | interleaved clients are independent            | `deposit,1,1,10` · `deposit,2,2,20` · `withdrawal,1,3,3` · `withdrawal,2,4,5` · `deposit,1,5,1` | `1,8,0,8,false` · `2,15,0,15,false` |
| DW9  | withdrawal blocked by held funds               | `deposit,1,1,10` · `dispute,1,1,` · `withdrawal,1,2,5`                   | `1,0,10,10,false`                          |
| DW10 | withdrawal reusing a deposit's id is a duplicate | `deposit,1,1,10` · `withdrawal,1,1,5`                                  | `1,10,0,10,false`                          |

### 4.3 Dispute

| ID   | Scenario                                       | Input                                                                    | Expected                                   |
|------|------------------------------------------------|--------------------------------------------------------------------------|--------------------------------------------|
| D1   | available ↓, held ↑, total unchanged           | `deposit,1,1,10` · `deposit,1,2,5` · `dispute,1,1,`                      | `1,5,10,15,false`                          |
| D2   | non-existent tx ignored                        | `deposit,1,1,10` · `dispute,1,99,`                                       | `1,10,0,10,false`                          |
| D3   | dispute on a withdrawal ignored                | `deposit,1,1,10` · `withdrawal,1,2,4` · `dispute,1,2,`                   | `1,6,0,6,false`                            |
| D4   | dispute on a failed withdrawal ignored         | `deposit,1,1,10` · `withdrawal,1,2,50` · `dispute,1,2,`                  | `1,10,0,10,false`                          |
| D5   | dispute on a deposit rejected by lock → not found | `deposit,1,1,10` · `dispute,1,1,` · `chargeback,1,1,` · `deposit,1,2,5` · `dispute,1,2,` | `1,0,0,0,true`        |
| D6   | client mismatch ignored                        | `deposit,1,1,10` · `dispute,2,1,`                                        | `1,10,0,10,false` · `2,0,0,0,false`        |
| D7   | double dispute ignored                         | `deposit,1,1,10` · `dispute,1,1,` · `dispute,1,1,`                       | `1,0,10,10,false`                          |
| D8   | dispute after withdrawal → negative available  | `deposit,1,1,10` · `withdrawal,1,2,8` · `dispute,1,1,`                   | `1,-8,10,2,false`                          |
| D9   | amount on dispute row ignored                  | `deposit,1,1,10` · `dispute,1,1,3`                                       | `1,0,10,10,false`                          |
| D10  | dispute does not use up tx id                  | `dispute,1,5,` · `deposit,1,5,10`                                        | `1,10,0,10,false`                          |

### 4.4 Resolve / Chargeback

| ID   | Scenario                                       | Input                                                                    | Expected                                   |
|------|------------------------------------------------|--------------------------------------------------------------------------|--------------------------------------------|
| R1   | resolve: held ↓, available ↑, total unchanged  | `deposit,1,1,10` · `dispute,1,1,` · `resolve,1,1,`                       | `1,10,0,10,false`                          |
| R2   | chargeback: held ↓, total ↓, locked            | `deposit,1,1,10` · `deposit,1,2,5` · `dispute,1,1,` · `chargeback,1,1,`  | `1,5,0,5,true`                             |
| R3   | resolve / chargeback when not disputed ignored | `deposit,1,1,10` · `resolve,1,1,` · `chargeback,1,1,`                    | `1,10,0,10,false`                          |
| R4   | resolve / chargeback client mismatch ignored   | `deposit,1,1,10` · `dispute,1,1,` · `resolve,2,1,` · `chargeback,2,1,`   | `1,0,10,10,false` · `2,0,0,0,false`        |
| R5   | re-dispute after resolve ignored               | `deposit,1,1,10` · `dispute,1,1,` · `resolve,1,1,` · `dispute,1,1,`      | `1,10,0,10,false`                          |
| R6   | dispute after chargeback ignored               | `deposit,1,1,10` · `deposit,1,2,5` · `dispute,1,1,` · `chargeback,1,1,` · `dispute,1,1,` | `1,5,0,5,true`             |
| R7   | chargeback after funds spent → negative total  | `deposit,1,1,10` · `withdrawal,1,2,8` · `dispute,1,1,` · `chargeback,1,1,` | `1,-8,0,-8,true`                         |
| R8   | two open disputes, one resolved, one charged back | `deposit,1,1,10` · `deposit,1,2,5` · `dispute,1,1,` · `dispute,1,2,` · `resolve,1,1,` · `chargeback,1,2,` | `1,10,0,10,true` |

### 4.5 Locked account

| ID   | Scenario                                       | Input                                                                    | Expected                                   |
|------|------------------------------------------------|--------------------------------------------------------------------------|--------------------------------------------|
| L1   | deposit / withdrawal rejected when locked      | `deposit,1,1,10` · `deposit,1,2,5` · `dispute,1,1,` · `chargeback,1,1,` · `deposit,1,3,100` · `withdrawal,1,4,1` | `1,5,0,5,true` |
| L2   | disputes on other deposits still processed     | `deposit,1,1,10` · `deposit,1,2,5` · `dispute,1,1,` · `dispute,1,2,` · `chargeback,1,1,` · `resolve,1,2,` | `1,5,0,5,true` |

### 4.6 Precision / Output

| ID   | Scenario                                       | Input                                                                    | Expected                                   |
|------|------------------------------------------------|--------------------------------------------------------------------------|--------------------------------------------|
| P1   | exact decimal sums                             | `deposit,1,1,0.1` · `deposit,1,2,0.2`                                    | `1,0.3,0,0.3,false`                        |
| P2   | smallest unit                                  | `deposit,1,1,0.0001` ×4 (tx 1–4)                                         | `1,0.0004,0,0.0004,false`                  |
| P3   | normalization                                  | `deposit,1,1,1.0` · `deposit,2,2,1.5000` · `deposit,3,3,1.50` · `withdrawal,3,4,1.5` · `dispute,4,99,` | `1,1,0,1,false` · `2,1.5,0,1.5,false` · `3,0,0,0,false` · `4,0,0,0,false` |
| P4   | scale 5 rejected even with trailing zero       | `deposit,1,1,1.00000`                                                    | header only                                |
| P5   | unordered clients → sorted output              | `deposit,3,1,1` · `deposit,1,2,1` · `deposit,2,3,1`                      | `1,1,0,1,false` · `2,…` · `3,…`            |
| P6   | overflow (unit test)                           | deposit `Decimal::MAX`, then deposit `1`                                  | `TxError::Overflow`, balance stays `MAX`   |

### 4.7 Input validation

| ID   | Scenario                                       | Input                                                                    | Expected                                   |
|------|------------------------------------------------|--------------------------------------------------------------------------|--------------------------------------------|
| V1   | whitespace in header and values                | header `type, client, tx, amount` · ` deposit , 1 , 1 , 1.5 `            | `1,1.5,0,1.5,false`                        |
| V2   | missing / empty amount on dispute accepted     | `deposit,1,1,10` · `deposit,1,2,5` · `dispute,1,1` · `dispute,1,2,`      | `1,0,15,15,false`                          |
| V3   | more than 4 decimals rejected                  | `deposit,1,1,1.12345`                                                    | header only                                |
| V4   | id out of range / negative / non-numeric       | `deposit,70000,1,10` · `deposit,1,4294967296,10` · `deposit,-1,2,10` · `deposit,abc,3,10` | header only               |
| V5   | unknown type and wrong case                    | `transfer,1,1,10` · `Deposit,1,2,10`                                     | header only                                |
| V6   | missing amount on deposit / withdrawal         | `deposit,1,1,` · `withdrawal,1,2`                                        | header only                                |
| V7   | extra column rejected                          | `deposit,1,1,10,foo`                                                     | header only                                |
| V8   | invalid UTF-8 row skipped, processing continues | row containing byte `0xFF` · `deposit,1,2,10`                           | `1,10,0,10,false`                          |
| V9   | engine-rejected row creates the account        | `withdrawal,1,1,5`                                                       | `1,0,0,0,false`                            |
| V10  | parse-failed row creates no account            | `deposit,1,1,-5`                                                         | header only                                |
| V11  | amount above `10^14` rejected, `10^14` accepted | `deposit,1,1,100000000000000` · `deposit,1,2,100000000000000.0001` · `withdrawal,1,3,100000000000001` · `deposit,1,4,79228162514264337593543950335.4` | `1,100000000000000,0,100000000000000,false` |
| V12  | trailing comma makes 5 fields → rejected       | `deposit,1,1,10,`                                                        | header only                                |
| V13  | CRLF line endings accepted                     | `deposit,1,1,10\r\n` · `withdrawal,1,2,4\r\n`                          | `1,6,0,6,false`                            |

### 4.8 CLI

| ID   | Scenario                                       | Expected                                                     |
|------|------------------------------------------------|--------------------------------------------------------------|
| C1   | no argument                                    | exit `1`, usage on stderr, stdout empty                      |
| C2   | non-existent file                              | exit `1`, file path on stderr, stdout empty                  |
| C3   | empty file (0 bytes)                           | exit `1`, "missing header", stdout empty                     |
| C4   | wrong header (`kind,client,tx,amount`)         | exit `1`, "invalid header", stdout empty                     |
| C5   | header-only file (fixture)                     | exit `0`, stdout = `client,available,held,total,locked`      |
| C6   | the basic example from 1.2 (fixture)           | exit `0`, `1,1.5,0,1.5,false` · `2,2,0,2,false`              |
| C7   | valid and bad rows mixed (fixture)             | exit `0`, stdout is exactly the expected CSV, stderr not empty |

### 4.9 Checks

- `cargo test` passes.
- `cargo clippy -- -D warnings` reports no warnings.
- `cargo fmt --check` is clean.
