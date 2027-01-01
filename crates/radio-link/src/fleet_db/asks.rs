//! Who may let computers into this network, and refusing one that asked here. A refusal is this
//! computer's own row: no record of it is made, so another admitter can still let that computer in, and
//! so can this one later. What puts a computer out for good is a moderator's removal.
use super::*;

const NOT_WAITING: &str = "that computer is not waiting to join here";

impl FleetDb {
    /// Whether this computer lets others in, by the newest record here.
    pub fn admits(&self) -> Result<bool, &'static str> {
        let fleet = load_fleet(&self.conn)?.ok_or("not in a fleet")?;
        Ok(participants::may_vouch(&fleet, &own_key(&self.conn)?))
    }

    /// Answers no to a computer that waits here: its next ask is refused, whatever code it brings.
    /// Doing it again changes nothing.
    pub fn refuse_join(&mut self, target: &str) -> Result<Computer, &'static str> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|_| WRITE)?;
        if !network_store(&tx)? {
            return Err("not a network store");
        }
        let mut computer = resolve(&tx, target)?;
        // One a moderator put out reads as removed, whatever its row says.
        if !matches!(computer.state, State::Pending | State::Blocked)
            || !asked_and_not_in(&tx, &computer.key)?
        {
            return Err(NOT_WAITING);
        }
        // Only after a recovery does the founder wait here. While its row said no, the removals it signed
        // would count for the other members and not here.
        if load_fleet(&tx)?.is_some_and(|fleet| fleet.body.founder == computer.key) {
            return Err("the founder can't be refused");
        }
        tx.execute(
            "UPDATE computers SET state = 'blocked' WHERE key = ?1",
            [&computer.key],
        )
        .map_err(|_| WRITE)?;
        computer.state = State::Blocked;
        tx.commit().map_err(|_| WRITE)?;
        Ok(computer)
    }
}

/// Whether a computer asked to join here and nobody has let it in, refused here or not. This is its row
/// alone: a moderator may have put it out too.
pub(super) fn asked_and_not_in(conn: &Connection, key: &str) -> Result<bool, &'static str> {
    conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM join_requests JOIN computers USING (key)
             WHERE key = ?1 AND state IN ('pending', 'blocked'))",
        [key],
        |row| row.get(0),
    )
    .map_err(|_| READ)
}
