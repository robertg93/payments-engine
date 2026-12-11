use std::collections::{BTreeMap, HashMap, HashSet};

use rust_decimal::Decimal;

use crate::transaction::Tx;

#[derive(Default)]
pub struct Engine {
    accounts: BTreeMap<u16, Account>,
    deposits: HashMap<u32, Deposit>,
    seen_tx: HashSet<u32>,
}

#[derive(Default, Debug, PartialEq)]
pub struct Account {
    pub available: Decimal,
    pub held: Decimal,
    pub locked: bool,
}

impl Account {
    pub fn total(&self) -> Decimal {
        self.available + self.held
    }
}

struct Deposit {
    client: u16,
    amount: Decimal,
    state: DepositState,
}

#[derive(PartialEq)]
enum DepositState {
    Normal,
    Disputed,
    Resolved,
    ChargedBack,
}

#[derive(thiserror::Error, Debug, PartialEq)]
pub enum TxError {
    #[error("duplicate tx {0}")]
    Duplicate(u32),
    #[error("insufficient funds for client {client}, tx {tx}")]
    InsufficientFunds { client: u16, tx: u32 },
    #[error("tx {0} not found")]
    NotFound(u32),
    #[error("tx {tx} does not belong to client {client}")]
    ClientMismatch { tx: u32, client: u16 },
    #[error("account {0} is locked")]
    Locked(u16),
    #[error("tx {tx} is in the wrong state")]
    InvalidState { tx: u32 },
    #[error("overflow on tx {tx}")]
    Overflow { tx: u32 },
}

impl Engine {
    pub fn accounts(&self) -> impl Iterator<Item = (u16, &Account)> {
        self.accounts
            .iter()
            .map(|(&client, account)| (client, account))
    }

    pub fn process(&mut self, tx: Tx) -> Result<(), TxError> {
        match tx {
            Tx::Deposit { client, tx, amount } => self.deposit(client, tx, amount),
            Tx::Withdrawal { client, tx, amount } => self.withdraw(client, tx, amount),
            Tx::Dispute { client, tx } => self.dispute(client, tx),
            Tx::Resolve { client, tx } => self.resolve(client, tx),
            Tx::Chargeback { client, tx } => self.chargeback(client, tx),
        }
    }

    fn deposit(&mut self, client: u16, tx: u32, amount: Decimal) -> Result<(), TxError> {
        let account = self.accounts.entry(client).or_default();
        if !self.seen_tx.insert(tx) {
            return Err(TxError::Duplicate(tx));
        }
        if account.locked {
            return Err(TxError::Locked(client));
        }
        let available = account
            .available
            .checked_add(amount)
            .ok_or(TxError::Overflow { tx })?;
        // Checked only so that total() (available + held) can never overflow.
        available
            .checked_add(account.held)
            .ok_or(TxError::Overflow { tx })?;
        account.available = available;
        self.deposits.insert(
            tx,
            Deposit {
                client,
                amount,
                state: DepositState::Normal,
            },
        );
        Ok(())
    }

    fn withdraw(&mut self, client: u16, tx: u32, amount: Decimal) -> Result<(), TxError> {
        let account = self.accounts.entry(client).or_default();
        if !self.seen_tx.insert(tx) {
            return Err(TxError::Duplicate(tx));
        }
        if account.locked {
            return Err(TxError::Locked(client));
        }
        if account.available < amount {
            return Err(TxError::InsufficientFunds { client, tx });
        }
        account.available -= amount;
        Ok(())
    }

    fn dispute(&mut self, client: u16, tx: u32) -> Result<(), TxError> {
        let account = self.accounts.entry(client).or_default();
        let deposit = find_deposit(&mut self.deposits, client, tx, DepositState::Normal)?;
        let available = account.available.checked_sub(deposit.amount);
        let held = account.held.checked_add(deposit.amount);
        let (Some(available), Some(held)) = (available, held) else {
            return Err(TxError::Overflow { tx });
        };
        account.available = available;
        account.held = held;
        deposit.state = DepositState::Disputed;
        Ok(())
    }

    fn resolve(&mut self, client: u16, tx: u32) -> Result<(), TxError> {
        let account = self.accounts.entry(client).or_default();
        let deposit = find_deposit(&mut self.deposits, client, tx, DepositState::Disputed)?;
        let held = account.held.checked_sub(deposit.amount);
        let available = account.available.checked_add(deposit.amount);
        let (Some(available), Some(held)) = (available, held) else {
            return Err(TxError::Overflow { tx });
        };
        account.available = available;
        account.held = held;
        deposit.state = DepositState::Resolved;
        Ok(())
    }

    fn chargeback(&mut self, client: u16, tx: u32) -> Result<(), TxError> {
        let account = self.accounts.entry(client).or_default();
        let deposit = find_deposit(&mut self.deposits, client, tx, DepositState::Disputed)?;
        account.held = account
            .held
            .checked_sub(deposit.amount)
            .ok_or(TxError::Overflow { tx })?;
        account.locked = true;
        deposit.state = DepositState::ChargedBack;
        Ok(())
    }
}

fn find_deposit(
    deposits: &mut HashMap<u32, Deposit>,
    client: u16,
    tx: u32,
    expected: DepositState,
) -> Result<&mut Deposit, TxError> {
    let deposit = deposits.get_mut(&tx).ok_or(TxError::NotFound(tx))?;
    if deposit.client != client {
        return Err(TxError::ClientMismatch { tx, client });
    }
    if deposit.state != expected {
        return Err(TxError::InvalidState { tx });
    }
    Ok(deposit)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dec(n: i64) -> Decimal {
        Decimal::from(n)
    }

    fn deposit(client: u16, tx: u32, amount: i64) -> Tx {
        Tx::Deposit {
            client,
            tx,
            amount: dec(amount),
        }
    }

    fn withdrawal(client: u16, tx: u32, amount: i64) -> Tx {
        Tx::Withdrawal {
            client,
            tx,
            amount: dec(amount),
        }
    }

    fn account(engine: &Engine, client: u16) -> &Account {
        &engine.accounts[&client]
    }

    fn balances(engine: &Engine, client: u16) -> (Decimal, Decimal, Decimal, bool) {
        let a = account(engine, client);
        (a.available, a.held, a.total(), a.locked)
    }

    fn engine_with(txs: Vec<Tx>) -> Engine {
        let mut engine = Engine::default();
        for tx in txs {
            let _ = engine.process(tx);
        }
        engine
    }

    #[test]
    fn deposit_and_withdrawal() {
        let mut engine = Engine::default();
        assert_eq!(engine.process(deposit(1, 1, 10)), Ok(()));
        assert_eq!(engine.process(withdrawal(1, 2, 4)), Ok(()));
        assert_eq!(balances(&engine, 1), (dec(6), dec(0), dec(6), false));
    }

    #[test]
    fn insufficient_funds() {
        let mut engine = engine_with(vec![deposit(1, 1, 10)]);
        assert_eq!(
            engine.process(withdrawal(1, 2, 15)),
            Err(TxError::InsufficientFunds { client: 1, tx: 2 })
        );
        assert_eq!(balances(&engine, 1), (dec(10), dec(0), dec(10), false));
    }

    #[test]
    fn duplicate_even_if_first_was_rejected() {
        let mut engine = engine_with(vec![withdrawal(1, 1, 5)]);
        assert_eq!(
            engine.process(deposit(1, 1, 10)),
            Err(TxError::Duplicate(1))
        );
        assert_eq!(
            engine.process(deposit(2, 1, 10)),
            Err(TxError::Duplicate(1))
        );
        assert_eq!(balances(&engine, 1), (dec(0), dec(0), dec(0), false));
        assert_eq!(balances(&engine, 2), (dec(0), dec(0), dec(0), false));
    }

    #[test]
    fn withdrawal_reusing_deposit_id_is_duplicate() {
        let mut engine = engine_with(vec![deposit(1, 1, 10)]);
        assert_eq!(
            engine.process(withdrawal(1, 1, 5)),
            Err(TxError::Duplicate(1))
        );
        assert_eq!(balances(&engine, 1), (dec(10), dec(0), dec(10), false));
    }

    #[test]
    fn dispute_moves_funds_to_held() {
        let mut engine = engine_with(vec![deposit(1, 1, 10), deposit(1, 2, 5)]);
        assert_eq!(engine.process(Tx::Dispute { client: 1, tx: 1 }), Ok(()));
        assert_eq!(balances(&engine, 1), (dec(5), dec(10), dec(15), false));
    }

    #[test]
    fn dispute_on_missing_or_withdrawal_is_not_found() {
        let mut engine = engine_with(vec![deposit(1, 1, 10), withdrawal(1, 2, 4)]);
        assert_eq!(
            engine.process(Tx::Dispute { client: 1, tx: 99 }),
            Err(TxError::NotFound(99))
        );
        assert_eq!(
            engine.process(Tx::Dispute { client: 1, tx: 2 }),
            Err(TxError::NotFound(2))
        );
    }

    #[test]
    fn deposit_rejected_by_lock_is_not_found() {
        let mut engine = engine_with(vec![
            deposit(1, 1, 10),
            Tx::Dispute { client: 1, tx: 1 },
            Tx::Chargeback { client: 1, tx: 1 },
        ]);
        assert_eq!(engine.process(deposit(1, 2, 5)), Err(TxError::Locked(1)));
        assert_eq!(
            engine.process(Tx::Dispute { client: 1, tx: 2 }),
            Err(TxError::NotFound(2))
        );
    }

    #[test]
    fn client_mismatch() {
        let mut engine = engine_with(vec![deposit(1, 1, 10)]);
        assert_eq!(
            engine.process(Tx::Dispute { client: 2, tx: 1 }),
            Err(TxError::ClientMismatch { tx: 1, client: 2 })
        );
        engine.process(Tx::Dispute { client: 1, tx: 1 }).unwrap();
        assert_eq!(
            engine.process(Tx::Resolve { client: 2, tx: 1 }),
            Err(TxError::ClientMismatch { tx: 1, client: 2 })
        );
        assert_eq!(
            engine.process(Tx::Chargeback { client: 2, tx: 1 }),
            Err(TxError::ClientMismatch { tx: 1, client: 2 })
        );
        assert_eq!(balances(&engine, 2), (dec(0), dec(0), dec(0), false));
    }

    #[test]
    fn invalid_state_transitions() {
        let mut engine = engine_with(vec![deposit(1, 1, 10), deposit(1, 2, 5)]);
        assert_eq!(
            engine.process(Tx::Resolve { client: 1, tx: 1 }),
            Err(TxError::InvalidState { tx: 1 })
        );
        assert_eq!(
            engine.process(Tx::Chargeback { client: 1, tx: 1 }),
            Err(TxError::InvalidState { tx: 1 })
        );
        engine.process(Tx::Dispute { client: 1, tx: 1 }).unwrap();
        assert_eq!(
            engine.process(Tx::Dispute { client: 1, tx: 1 }),
            Err(TxError::InvalidState { tx: 1 })
        );
        engine.process(Tx::Resolve { client: 1, tx: 1 }).unwrap();
        assert_eq!(
            engine.process(Tx::Dispute { client: 1, tx: 1 }),
            Err(TxError::InvalidState { tx: 1 })
        );
        engine.process(Tx::Dispute { client: 1, tx: 2 }).unwrap();
        engine.process(Tx::Chargeback { client: 1, tx: 2 }).unwrap();
        assert_eq!(
            engine.process(Tx::Dispute { client: 1, tx: 2 }),
            Err(TxError::InvalidState { tx: 2 })
        );
    }

    #[test]
    fn resolve_returns_funds() {
        let engine = engine_with(vec![
            deposit(1, 1, 10),
            Tx::Dispute { client: 1, tx: 1 },
            Tx::Resolve { client: 1, tx: 1 },
        ]);
        assert_eq!(balances(&engine, 1), (dec(10), dec(0), dec(10), false));
    }

    #[test]
    fn chargeback_after_spending_goes_negative_and_locks() {
        let mut engine = engine_with(vec![deposit(1, 1, 10), withdrawal(1, 2, 8)]);
        engine.process(Tx::Dispute { client: 1, tx: 1 }).unwrap();
        assert_eq!(balances(&engine, 1), (dec(-8), dec(10), dec(2), false));
        engine.process(Tx::Chargeback { client: 1, tx: 1 }).unwrap();
        assert_eq!(balances(&engine, 1), (dec(-8), dec(0), dec(-8), true));
    }

    #[test]
    fn locked_account_rejects_deposit_and_withdrawal() {
        let mut engine = engine_with(vec![
            deposit(1, 1, 10),
            deposit(1, 2, 5),
            Tx::Dispute { client: 1, tx: 1 },
            Tx::Chargeback { client: 1, tx: 1 },
        ]);
        assert_eq!(engine.process(deposit(1, 3, 100)), Err(TxError::Locked(1)));
        assert_eq!(engine.process(withdrawal(1, 4, 1)), Err(TxError::Locked(1)));
        assert_eq!(engine.process(Tx::Dispute { client: 1, tx: 2 }), Ok(()));
        assert_eq!(engine.process(Tx::Resolve { client: 1, tx: 2 }), Ok(()));
        assert_eq!(balances(&engine, 1), (dec(5), dec(0), dec(5), true));
    }

    #[test]
    fn overflow_leaves_balance_unchanged() {
        let mut engine = Engine::default();
        engine
            .process(Tx::Deposit {
                client: 1,
                tx: 1,
                amount: Decimal::MAX,
            })
            .unwrap();
        assert_eq!(
            engine.process(deposit(1, 2, 1)),
            Err(TxError::Overflow { tx: 2 })
        );
        assert_eq!(account(&engine, 1).available, Decimal::MAX);
    }
}
