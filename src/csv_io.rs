use std::error::Error;
use std::io::{Read, Write};

use csv::{ReaderBuilder, Trim, WriterBuilder};
use rust_decimal::Decimal;
use serde::Serialize;

use crate::engine::Account;
use crate::transaction::{RawRecord, RowError, Tx};

type Row = Result<Result<Tx, RowError>, Box<dyn Error>>;

const HEADER: [&str; 4] = ["type", "client", "tx", "amount"];
const OUTPUT_HEADER: [&str; 5] = ["client", "available", "held", "total", "locked"];

#[derive(Serialize)]
struct OutputRow {
    client: u16,
    available: Decimal,
    held: Decimal,
    total: Decimal,
    locked: bool,
}

impl OutputRow {
    fn new(client: u16, account: &Account) -> Self {
        OutputRow {
            client,
            available: account.available.normalize(),
            held: account.held.normalize(),
            total: account.total().normalize(),
            locked: account.locked,
        }
    }
}

pub fn read(r: impl Read) -> Result<impl Iterator<Item = Row>, Box<dyn Error>> {
    let mut reader = ReaderBuilder::new()
        .trim(Trim::All)
        .flexible(true)
        .from_reader(r);

    let headers = reader.headers()?.clone();
    if headers.is_empty() {
        return Err("missing header".into());
    }
    if headers.iter().ne(HEADER) {
        return Err(format!(
            "invalid header: {}",
            headers.iter().collect::<Vec<_>>().join(",")
        )
        .into());
    }

    Ok(reader.into_records().map(move |result| {
        let record = match result {
            Ok(record) => record,
            Err(e) if e.is_io_error() => return Err(e.into()),
            Err(e) => return Ok(Err(RowError::Csv(e))),
        };
        if record.len() > 4 {
            return Ok(Err(RowError::TooManyFields(record.len())));
        }
        Ok(record
            .deserialize::<RawRecord>(Some(&headers))
            .map_err(RowError::Csv)
            .and_then(Tx::try_from))
    }))
}

pub fn write<'a>(
    w: impl Write,
    accounts: impl Iterator<Item = (u16, &'a Account)>,
) -> Result<(), Box<dyn Error>> {
    let mut writer = WriterBuilder::new().has_headers(false).from_writer(w);
    writer.write_record(OUTPUT_HEADER)?;
    for (client, account) in accounts {
        writer.serialize(OutputRow::new(client, account))?;
    }
    writer.flush()?;
    Ok(())
}
