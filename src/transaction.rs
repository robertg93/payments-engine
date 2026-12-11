use rust_decimal::Decimal;
use serde::Deserialize;

/// Largest accepted deposit or withdrawal amount: 10^14.
///
/// Each deposit has its own `u32` tx id, so every balance stays within
/// 2^32 * 10^14 (about 4.3 * 10^23). With 4 decimals that needs at most
/// 28 digits, which `Decimal` holds exactly, so sums never round.
const MAX_AMOUNT: u64 = 100_000_000_000_000;

#[derive(Deserialize)]
pub struct RawRecord {
    #[serde(rename = "type")]
    tx_type: String,
    client: u16,
    tx: u32,
    #[serde(default)]
    amount: Option<Decimal>,
}

#[derive(Debug, PartialEq)]
pub enum Tx {
    Deposit {
        client: u16,
        tx: u32,
        amount: Decimal,
    },
    Withdrawal {
        client: u16,
        tx: u32,
        amount: Decimal,
    },
    Dispute {
        client: u16,
        tx: u32,
    },
    Resolve {
        client: u16,
        tx: u32,
    },
    Chargeback {
        client: u16,
        tx: u32,
    },
}

#[derive(thiserror::Error, Debug)]
pub enum RowError {
    #[error("{0}")]
    Csv(csv::Error),
    #[error("too many fields: {0}")]
    TooManyFields(usize),
    #[error("unknown type: {0}")]
    UnknownType(String),
    #[error("missing amount")]
    MissingAmount,
    #[error("amount must be positive: {0}")]
    NonPositiveAmount(Decimal),
    #[error("more than 4 decimal places: {0}")]
    TooManyDecimals(Decimal),
    #[error("amount above {MAX_AMOUNT}: {0}")]
    AmountTooLarge(Decimal),
}

impl TryFrom<RawRecord> for Tx {
    type Error = RowError;

    fn try_from(raw: RawRecord) -> Result<Self, RowError> {
        let RawRecord {
            tx_type,
            client,
            tx,
            amount,
        } = raw;
        match tx_type.as_str() {
            "deposit" => Ok(Tx::Deposit {
                client,
                tx,
                amount: valid_amount(amount)?,
            }),
            "withdrawal" => Ok(Tx::Withdrawal {
                client,
                tx,
                amount: valid_amount(amount)?,
            }),
            "dispute" => Ok(Tx::Dispute { client, tx }),
            "resolve" => Ok(Tx::Resolve { client, tx }),
            "chargeback" => Ok(Tx::Chargeback { client, tx }),
            _ => Err(RowError::UnknownType(tx_type)),
        }
    }
}

fn valid_amount(amount: Option<Decimal>) -> Result<Decimal, RowError> {
    let amount = amount.ok_or(RowError::MissingAmount)?;
    if amount <= Decimal::ZERO {
        return Err(RowError::NonPositiveAmount(amount));
    }
    if amount > Decimal::from(MAX_AMOUNT) {
        return Err(RowError::AmountTooLarge(amount));
    }
    if amount.scale() > 4 {
        return Err(RowError::TooManyDecimals(amount));
    }
    Ok(amount)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::str::FromStr;

    fn raw(tx_type: &str, amount: Option<&str>) -> RawRecord {
        RawRecord {
            tx_type: tx_type.to_string(),
            client: 1,
            tx: 1,
            amount: amount.map(dec),
        }
    }

    fn dec(s: &str) -> Decimal {
        Decimal::from_str(s).unwrap()
    }

    #[test]
    fn valid_deposit_and_withdrawal() {
        assert_eq!(
            Tx::try_from(raw("deposit", Some("1.5"))).unwrap(),
            Tx::Deposit {
                client: 1,
                tx: 1,
                amount: dec("1.5")
            }
        );
        assert_eq!(
            Tx::try_from(raw("withdrawal", Some("0.0001"))).unwrap(),
            Tx::Withdrawal {
                client: 1,
                tx: 1,
                amount: dec("0.0001")
            }
        );
    }

    #[test]
    fn unknown_type_and_wrong_case() {
        assert!(matches!(
            Tx::try_from(raw("transfer", Some("1"))),
            Err(RowError::UnknownType(k)) if k == "transfer"
        ));
        assert!(matches!(
            Tx::try_from(raw("Deposit", Some("1"))),
            Err(RowError::UnknownType(k)) if k == "Deposit"
        ));
    }

    #[test]
    fn missing_amount() {
        assert!(matches!(
            Tx::try_from(raw("deposit", None)),
            Err(RowError::MissingAmount)
        ));
        assert!(matches!(
            Tx::try_from(raw("withdrawal", None)),
            Err(RowError::MissingAmount)
        ));
    }

    #[test]
    fn non_positive_amount() {
        assert!(matches!(
            Tx::try_from(raw("deposit", Some("0"))),
            Err(RowError::NonPositiveAmount(_))
        ));
        assert!(matches!(
            Tx::try_from(raw("withdrawal", Some("-5"))),
            Err(RowError::NonPositiveAmount(_))
        ));
    }

    #[test]
    fn too_many_decimals() {
        assert!(matches!(
            Tx::try_from(raw("deposit", Some("1.12345"))),
            Err(RowError::TooManyDecimals(_))
        ));
        assert!(matches!(
            Tx::try_from(raw("deposit", Some("1.00000"))),
            Err(RowError::TooManyDecimals(_))
        ));
    }

    #[test]
    fn amount_above_max() {
        assert!(Tx::try_from(raw("deposit", Some("100000000000000"))).is_ok());
        assert!(Tx::try_from(raw("withdrawal", Some("100000000000000"))).is_ok());
        assert!(matches!(
            Tx::try_from(raw("deposit", Some("100000000000000.0001"))),
            Err(RowError::AmountTooLarge(_))
        ));
        assert!(matches!(
            Tx::try_from(raw("withdrawal", Some("100000000000001"))),
            Err(RowError::AmountTooLarge(_))
        ));
        // Parsing rounds this to scale 0, so only the max check rejects it.
        assert!(matches!(
            Tx::try_from(raw("deposit", Some("79228162514264337593543950335.4"))),
            Err(RowError::AmountTooLarge(_))
        ));
    }

    #[test]
    fn amount_on_dispute_rows_is_dropped() {
        assert_eq!(
            Tx::try_from(raw("dispute", Some("3"))).unwrap(),
            Tx::Dispute { client: 1, tx: 1 }
        );
        assert_eq!(
            Tx::try_from(raw("resolve", None)).unwrap(),
            Tx::Resolve { client: 1, tx: 1 }
        );
        assert_eq!(
            Tx::try_from(raw("chargeback", Some("-1"))).unwrap(),
            Tx::Chargeback { client: 1, tx: 1 }
        );
    }
}
